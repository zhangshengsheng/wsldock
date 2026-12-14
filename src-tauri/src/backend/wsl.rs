//! WSL 检测、安装与发行版管理

use super::command::{run_program, silent_command, CmdOutcome};
use serde::Serialize;
use std::process::{Child, Stdio};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum DistroState {
    Running,
    Stopped,
    Unknown(String),
}

impl DistroState {
    pub fn label(&self) -> &str {
        match self {
            DistroState::Running => "Running",
            DistroState::Stopped => "Stopped",
            DistroState::Unknown(_) => "Unknown",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Distro {
    pub name: String,
    pub state: DistroState,
    pub wsl_version: String,
    pub is_default: bool,
    /// 安装路径（vhdx 所在目录，来自注册表 BasePath；未知时为空）
    pub install_path: String,
}

/// 检测 WSL 是否已安装：尝试 `wsl.exe --status`。
pub fn is_wsl_installed() -> bool {
    let out = run_program("wsl.exe", &["--status"]);
    out.success || (!out.stdout.is_empty() && !out.stderr.contains("not recognized"))
}

/// WSL 本体安装路径（wsl.exe 所在目录，如 C:\Program Files\WSL）。
pub fn wsl_install_path() -> String {
    let out = run_program("where.exe", &["wsl.exe"]);
    let first = out.stdout.lines().next().unwrap_or("").trim();
    if first.is_empty() {
        return String::new();
    }
    std::path::Path::new(first)
        .parent()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| first.to_string())
}

/// 从注册表 Lxss 读取各发行版的 BasePath（vhdx 所在目录）。
fn lxss_base_paths() -> std::collections::HashMap<String, String> {
    let out = run_program(
        "reg.exe",
        &["query", r"HKCU\Software\Microsoft\Windows\CurrentVersion\Lxss", "/s"],
    );
    let mut map = std::collections::HashMap::new();
    let mut current = String::new();
    for line in out.stdout.lines() {
        let t = line.trim();
        if t.starts_with("HKEY_") {
            current.clear();
            continue;
        }
        // 值行形如 "BasePath    REG_SZ    \\?\C:\Users\...\Ubuntu"，路径可含空格
        if let Some(idx) = t.find("REG_SZ") {
            let name = t[..idx].trim();
            let value = t[idx + 6..].trim();
            match name {
                "DistributionName" => current = value.to_string(),
                "BasePath" if !current.is_empty() => {
                    let p = value.trim_start_matches(r"\\?\").trim().to_string();
                    if !p.is_empty() {
                        map.insert(current.to_lowercase(), p);
                    }
                    current.clear();
                }
                _ => {}
            }
        }
    }
    map
}

/// 列出所有已安装的 WSL 发行版，解析 `wsl.exe -l -v` 输出。
pub fn list_distros() -> Vec<Distro> {
    let out = run_program("wsl.exe", &["-l", "-v"]);
    let text = out.stdout.clone();
    let paths = lxss_base_paths();

    let mut distros = Vec::new();
    for raw in text.lines() {
        // 去掉行首的 "*" 标记和多余空白
        let line = raw.trim().trim_start_matches('*').trim();
        if line.is_empty() {
            continue;
        }
        // 标题行形如 "NAME STATE VERSION"，跳过
        let lower = line.to_ascii_lowercase();
        if lower.starts_with("name") && lower.contains("state") {
            continue;
        }
        // 兼容某些 locale 下 "NAME    STATE   VERSION" 的本地化提示行
        if lower.starts_with("windows subsystem") || lower.starts_with("适用于") {
            continue;
        }

        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 3 {
            continue;
        }
        let is_default = raw.trim_start().starts_with('*');
        let name = cols[0].to_string();
        let state = match cols[1].to_ascii_lowercase().as_str() {
            "running" => DistroState::Running,
            "stopped" => DistroState::Stopped,
            other => DistroState::Unknown(other.to_string()),
        };
        let version = cols[2].to_string();
        distros.push(Distro {
            name,
            state,
            wsl_version: version,
            is_default,
            install_path: paths.get(&cols[0].to_lowercase()).cloned().unwrap_or_default(),
        });
    }
    distros
}

/// 获取默认的 Ubuntu/Debian 系发行版名（优先选 running 的，其次默认，再次第一个）。
pub fn pick_preferred_distro() -> Option<String> {
    let distros = list_distros();
    if distros.is_empty() {
        return None;
    }
    // 优先选正在运行的 ubuntu 系
    if let Some(d) = distros.iter().find(|d| {
        d.state == DistroState::Running && d.name.to_ascii_lowercase().contains("ubuntu")
    }) {
        return Some(d.name.clone());
    }
    if let Some(d) = distros.iter().find(|d| d.is_default) {
        return Some(d.name.clone());
    }
    Some(distros[0].name.clone())
}

/// 安装 WSL（带 Ubuntu 发行版）。实际执行 `wsl.exe --install -d Ubuntu`。
/// 注意：该命令会触发 UAC 提权，需要用户在弹窗中确认。
/// 安装完成后立即禁用 OOBE —— 新发行版默认 RunOOBE=1（等待用户在控制台里
/// 交互式创建账号），无人完成时后续所有 `wsl -d` 命令会永久阻塞。
pub fn install_wsl_with_ubuntu() -> CmdOutcome {
    let out = run_program("wsl.exe", &["--install", "-d", "Ubuntu"]);
    if out.success {
        // 尽力而为：失败不阻塞安装结果
        let _ = disable_oobe("Ubuntu");
    }
    out
}

/// 关闭发行版首次启动的 OOBE 交互初始化（RunOOBE 注册表值置 0）。
///
/// `wsl --install` 注册的新发行版默认 RunOOBE=1：WSL 在等待发行版内
/// 「创建默认用户」的交互流程完成；本应用以 GUI 方式运行，该流程永远
/// 不会有人交互，导致所有 `wsl -d <distro> -- ...` 命令卡死在
/// 「正在等待 OOBE 命令完成」。应用统一以 root 操作（DefaultUid=0），
/// 无需 OOBE 创建普通用户，安装/重装后应立即调用本方法。
pub fn disable_oobe(distro: &str) -> Result<(), String> {
    let root = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Lxss";
    let listing = run_program("reg.exe", &["query", root]);
    let mut target: Option<String> = None;
    for line in listing.stdout.lines() {
        let line = line.trim();
        if !line.starts_with("HKEY_CURRENT_USER") {
            continue;
        }
        let q = run_program("reg.exe", &["query", line, "/v", "DistributionName"]);
        let name = q
            .stdout
            .lines()
            .find_map(|l| {
                let l = l.trim();
                if l.starts_with("DistributionName") {
                    Some(l.split_whitespace().last().unwrap_or("").to_string())
                } else {
                    None
                }
            })
            .unwrap_or_default();
        if name.eq_ignore_ascii_case(distro) {
            target = Some(line.to_string());
            break;
        }
    }
    let key = target.ok_or_else(|| format!("注册表中未找到发行版 {}", distro))?;
    let set = run_program(
        "reg.exe",
        &["add", &key, "/v", "RunOOBE", "/t", "REG_DWORD", "/d", "0", "/f"],
    );
    if set.success {
        Ok(())
    } else {
        Err(set.combined())
    }
}

/// 仅安装 WSL 核心（不带发行版）。
pub fn install_wsl_core() -> CmdOutcome {
    run_program("wsl.exe", &["--install", "--no-distribution"])
}

/// 关闭某个发行版。
pub fn shutdown_distro(distro: &str) -> CmdOutcome {
    run_program("wsl.exe", &["-t", distro])
}

/// 启动一个常驻会话，避免 WSL2 因空闲（默认 vmIdleTimeout 60 秒）关掉整个 VM
/// 导致引擎"莫名掉线"。返回的 Child 需要由调用方持有，进程结束即失效。
pub fn spawn_keepalive(distro: &str) -> Option<Child> {
    if distro.is_empty() {
        return None;
    }
    silent_command("wsl.exe")
        .args(["-d", distro, "-u", "root", "--", "sleep", "infinity"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .ok()
}

/// 检查指定发行版是否在运行（通过 wsl -l -v 解析）。
pub fn is_distro_running(distro: &str) -> bool {
    list_distros()
        .iter()
        .any(|d| d.name.eq_ignore_ascii_case(distro) && d.state == DistroState::Running)
}

/// 升级 WSL 内核。
pub fn update_wsl() -> CmdOutcome {
    run_program("wsl.exe", &["--update"])
}

/// 取 WSL 版本信息文本，供 UI 展示。
pub fn wsl_version_text() -> String {
    let out = run_program("wsl.exe", &["--version"]);
    out.stdout.trim().to_string()
}

/// 发行版虚拟硬盘信息。
#[derive(Debug, Clone, Serialize)]
pub struct VhdxInfo {
    pub distro: String,
    /// ext4.vhdx 完整路径
    pub path: String,
    /// 文件大小（字节），查询失败为 0
    pub size: u64,
}

/// 在 Lxss 注册表中定位发行版对应的键，返回（键路径, BasePath, VhdFileName）。
fn find_distro_registry(distro: &str) -> Result<(String, String, String), String> {
    let root = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Lxss";
    let listing = run_program("reg.exe", &["query", root]);
    for line in listing.stdout.lines() {
        let line = line.trim();
        if !line.starts_with("HKEY_CURRENT_USER") {
            continue;
        }
        let q = run_program("reg.exe", &["query", line, "/v", "DistributionName"]);
        let name = q
            .stdout
            .lines()
            .find_map(|l| {
                let l = l.trim();
                if l.starts_with("DistributionName") {
                    Some(l.split_whitespace().last().unwrap_or("").to_string())
                } else {
                    None
                }
            })
            .unwrap_or_default();
        if name.eq_ignore_ascii_case(distro) {
            let kv = run_program("reg.exe", &["query", line]);
            let mut base = String::new();
            let mut vhd = String::new();
            for l in kv.stdout.lines() {
                let t = l.trim();
                if t.starts_with("BasePath") {
                    base = t.split_whitespace().last().unwrap_or("").to_string();
                } else if t.starts_with("VhdFileName") {
                    vhd = t.split_whitespace().last().unwrap_or("").to_string();
                }
            }
            if base.is_empty() {
                return Err(format!("发行版 {} 的注册表缺少 BasePath", distro));
            }
            return Ok((line.to_string(), base, vhd));
        }
    }
    Err(format!("注册表中未找到发行版 {}", distro))
}

/// 查询发行版虚拟硬盘（ext4.vhdx）的完整路径与大小。
pub fn vhdx_info(distro: &str) -> Result<VhdxInfo, String> {
    let (_, base, vhd) = find_distro_registry(distro)?;
    let path = if vhd.is_empty() {
        base
    } else {
        format!("{}\\{}", base, vhd)
    };
    let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    Ok(VhdxInfo { distro: distro.to_string(), path, size })
}

/// 把发行版的虚拟硬盘移动到新的目录（wsl --manage <d> --move <path>）。
///
/// 适用于 WSL 2.x 较新版本；数据完整保留，注册表 BasePath 由 WSL 自动更新。
/// 移动前会先停止发行版；目标目录不存在时自动创建。
pub fn move_distro_vhdx<F>(distro: &str, target_dir: &str, mut log: F) -> CmdOutcome
where
    F: FnMut(&str),
{
    let target = target_dir.trim().trim_end_matches('\\').to_string();
    if target.is_empty() {
        return CmdOutcome {
            success: false,
            code: Some(2),
            stdout: String::new(),
            stderr: "目标目录不能为空".to_string(),
        };
    }

    // 预检：当前 vhdx 状态
    log("[预检] 读取当前虚拟硬盘信息...");
    match vhdx_info(distro) {
        Ok(info) => log(&format!(
            "当前路径: {}\n当前大小: {:.2} GB",
            info.path,
            info.size as f64 / 1073741824.0
        )),
        Err(e) => {
            return CmdOutcome {
                success: false,
                code: Some(2),
                stdout: String::new(),
                stderr: e,
            }
        }
    }

    // 发行版必须停止才能安全移动。
    // 注意：wsl -t 之后 WSL 服务端释放 vhdx 句柄有 1~3 秒延迟，且任何一次
    // wsl -d 调用都会把发行版重新拉起——所以除了 terminate，还要轮询等待
    // 状态变 Stopped，并用「独占打开 vhdx」探测句柄确实已释放。
    let vhdx_path = vhdx_info(distro).ok().map(|i| i.path);
    if is_distro_running(distro) {
        log("[预检] 发行版正在运行，先停止...");
        let stop = shutdown_distro(distro);
        log(&stop.combined());
    }
    let mut stopped = false;
    for i in 1..=10 {
        if !is_distro_running(distro) {
            stopped = true;
            break;
        }
        log(&format!("[预检] 等待发行版停止...（{}s）", i));
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
    if !stopped {
        log("[预检] 发行版迟迟未停止，执行 wsl --shutdown 强制停机...");
        let sd = run_program("wsl.exe", &["--shutdown"]);
        log(&sd.combined());
        std::thread::sleep(std::time::Duration::from_secs(3));
    }
    // 探测 vhdx 文件句柄是否已释放：尝试以写模式打开（WSL 持锁时打开会报
    // ERROR_SHARING_VIOLATION）。wslservice 释放句柄最长可能要几十秒，
    // 而外部程序（VS Code Remote、常驻终端等）还可能在 terminate 之后把
    // 发行版重新拉起——所以循环里要持续监控运行状态：被拉起就再次停止，
    // 等待超过 10 秒仍占用则升级 wsl --shutdown 强制停机。最多等 60 秒。
    if let Some(p) = &vhdx_path {
        // 给 wslservice 一个短暂宽限期再开始探测
        std::thread::sleep(std::time::Duration::from_secs(2));
        let mut shutdown_used = false;
        let mut restarted = 0u32;
        for i in 1..=60u32 {
            // 发行版可能被外部客户端重新拉起（vhdx 会再次被锁）
            if is_distro_running(distro) {
                restarted += 1;
                if restarted >= 2 && !shutdown_used {
                    log("[预检] 发行版被其他程序反复拉起，执行 wsl --shutdown 强制停机（会同时停止其他发行版）...");
                    let sd = run_program("wsl.exe", &["--shutdown"]);
                    log(&sd.combined());
                    shutdown_used = true;
                } else {
                    log(&format!(
                        "[预检] 发行版被其他程序重新拉起（第 {} 次，可能是 VS Code Remote / 常驻终端），再次停止...",
                        restarted
                    ));
                    let stop = shutdown_distro(distro);
                    log(&stop.combined());
                }
                std::thread::sleep(std::time::Duration::from_secs(3));
                continue;
            }
            match std::fs::OpenOptions::new().read(true).write(true).open(p) {
                Ok(_) => {
                    log("[预检] vhdx 文件句柄已释放 ✓");
                    break;
                }
                Err(e) if i == 60 => {
                    return CmdOutcome {
                        success: false,
                        code: Some(2),
                        stdout: String::new(),
                        stderr: format!(
                            "虚拟硬盘文件仍被占用（已等待 60s，{}）。\n请确认：①本应用其他页面没有正在执行的发行版操作；\
                             ②VS Code Remote-WSL、常驻终端等没有连着该发行版（它们会自动把发行版重新拉起）。\
                             可手动执行 wsl --shutdown 后等 10 秒再试。",
                            e
                        ),
                    };
                }
                Err(_) => {
                    if i == 10 && !shutdown_used {
                        log("[预检] 等待 10s 仍被占用，执行 wsl --shutdown 强制停机...");
                        let sd = run_program("wsl.exe", &["--shutdown"]);
                        log(&sd.combined());
                        shutdown_used = true;
                    } else {
                        log(&format!("[预检] vhdx 仍被占用，等待释放...（{}s）", i));
                    }
                    std::thread::sleep(std::time::Duration::from_secs(1));
                }
            }
        }
    }

    // 目标目录不存在则创建
    if let Err(e) = std::fs::create_dir_all(&target) {
        return CmdOutcome {
            success: false,
            code: Some(2),
            stdout: String::new(),
            stderr: format!("无法创建目标目录 {}: {}", target, e),
        };
    }

    log(&format!("开始移动到 {}（耗时取决于 vhdx 大小与磁盘速度）...", target));
    let mv = run_program("wsl.exe", &["--manage", distro, "--move", &target]);
    log(&mv.combined());
    if mv.success {
        if let Ok(info) = vhdx_info(distro) {
            log(&format!("移动完成，新路径: {}", info.path));
        }
        return mv;
    }
    let combined = mv.combined();
    if combined.contains("--move") || combined.to_lowercase().contains("invalid command") {
        return CmdOutcome {
            success: false,
            code: mv.code,
            stdout: mv.stdout,
            stderr: format!(
                "{}\n当前 WSL 版本不支持 --move（需要较新的 WSL 2.x）。可执行 wsl --update 升级，\
                 或用「导出 tar → 注销 → 导入到新位置」的方式迁移。",
                combined
            ),
        };
    }
    mv
}
