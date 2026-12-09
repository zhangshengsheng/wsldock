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
}

/// 检测 WSL 是否已安装：尝试 `wsl.exe --status`。
pub fn is_wsl_installed() -> bool {
    let out = run_program("wsl.exe", &["--status"]);
    out.success || (!out.stdout.is_empty() && !out.stderr.contains("not recognized"))
}

/// 列出所有已安装的 WSL 发行版，解析 `wsl.exe -l -v` 输出。
pub fn list_distros() -> Vec<Distro> {
    let out = run_program("wsl.exe", &["-l", "-v"]);
    let text = out.stdout.clone();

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
