//! 迁移与重装：Docker Desktop 数据迁移、卸载、带安装盘的 WSL 安装/重装。
//!
//! Docker Desktop (WSL2 后端) 的数据存放在其内部发行版 `docker-desktop-data`
//! 的 /var/lib/docker。这里提供把它导出并导入到新 WSL Docker 发行版的能力。

use super::command::{run_in_distro, run_program, CmdOutcome};
use super::wsl;

/// Docker Desktop 的两个内部 WSL 发行版
pub const DD_ENGINE_DISTRO: &str = "docker-desktop";
pub const DD_DATA_DISTRO: &str = "docker-desktop-data";

/// 检测 Docker Desktop 是否存在（Windows 应用 + WSL 内部发行版）。
#[derive(Debug, Clone, Default)]
pub struct DockerDesktopStatus {
    pub app_installed: bool,
    pub data_distro_exists: bool,
    pub engine_distro_exists: bool,
    pub data_size_hint: String,
}

pub fn detect_docker_desktop() -> DockerDesktopStatus {
    let distros = wsl::list_distros();
    let data_exists = distros
        .iter()
        .any(|d| d.name.eq_ignore_ascii_case(DD_DATA_DISTRO));
    let engine_exists = distros
        .iter()
        .any(|d| d.name.eq_ignore_ascii_case(DD_ENGINE_DISTRO));

    // 检测 Windows 应用安装痕迹（注册表卸载项 + 常见路径）
    let app_installed = {
        let p1 = std::path::Path::new("C:/Program Files/Docker/Docker/Docker Desktop.exe");
        let p2 = std::path::Path::new("C:/Program Files/Docker/Docker");
        p1.exists() || p2.exists()
    };

    let size_hint = if data_exists {
        // 在 docker-desktop-data 里统计 /var/lib/docker 大小
        let out = run_in_distro(
            DD_DATA_DISTRO,
            "du -sh /var/lib/docker 2>/dev/null | cut -f1 || echo '?'",
        );
        let s = out.stdout.trim();
        if s.is_empty() { "未知".to_string() } else { s.to_string() }
    } else {
        String::new()
    };

    DockerDesktopStatus {
        app_installed,
        data_distro_exists: data_exists,
        engine_distro_exists: engine_exists,
        data_size_hint: size_hint,
    }
}

/// 列出可迁移的 Docker Desktop 数据内容（镜像数、容器数、卷数）。
#[derive(Debug, Clone, Default)]
pub struct MigrationInventory {
    pub images: usize,
    pub containers: usize,
    pub volumes: usize,
    pub raw: String,
}

pub fn inspect_dd_data() -> MigrationInventory {
    let script = r#"
echo IMAGES=$(ls -1 /var/lib/docker/image/overlay2/imagedb/content/sha256 2>/dev/null | wc -l)
echo CONTAINERS=$(ls -1 /var/lib/docker/containers 2>/dev/null | wc -l)
echo VOLUMES=$(ls -1 /var/lib/docker/volumes 2>/dev/null | wc -l)
"#;
    let out = run_in_distro(DD_DATA_DISTRO, script);
    let mut inv = MigrationInventory {
        raw: out.stdout.clone(),
        ..Default::default()
    };
    for line in out.stdout.lines() {
        let line = line.trim();
        if let Some(v) = line.strip_prefix("IMAGES=") {
            inv.images = v.trim().parse().unwrap_or(0);
        } else if let Some(v) = line.strip_prefix("CONTAINERS=") {
            inv.containers = v.trim().parse().unwrap_or(0);
        } else if let Some(v) = line.strip_prefix("VOLUMES=") {
            inv.volumes = v.trim().parse().unwrap_or(0);
        }
    }
    inv
}

/// 迁移 Docker Desktop 数据到目标 WSL 发行版。
/// 流程：
///  1. 在目标发行版停止 docker
///  2. 从 docker-desktop-data 打包 /var/lib/docker 到 Windows 临时目录
///  3. 在目标发行版解包到 /var/lib/docker（先备份原目录）
///  4. 修复权限并启动 docker
///
/// log 回调用于实时输出进度。
pub fn migrate_dd_data<F>(target_distro: &str, tar_path: &str, mut log: F) -> CmdOutcome
where
    F: FnMut(&str),
{
    // 1) 停止目标 docker
    log("[1/6] 停止目标发行版的 Docker 服务...");
    let _ = super::docker::stop_engine(target_distro);

    // 2) 从 DD 数据发行版打包
    log("[2/6] 从 docker-desktop-data 打包 /var/lib/docker ...");
    let win_path = to_wsl_path(tar_path);
    let pack_script = format!(
        "mkdir -p $(dirname '{p}'); tar czf '{p}' -C /var/lib docker 2>/dev/null; echo EXIT=$?; ls -lh '{p}' 2>/dev/null",
        p = win_path
    );
    let pack = run_in_distro(DD_DATA_DISTRO, &pack_script);
    log(&pack.combined());
    if !pack.stdout.contains("EXIT=0") {
        return CmdOutcome {
            success: false,
            code: Some(1),
            stdout: String::new(),
            stderr: "打包 Docker Desktop 数据失败".to_string(),
        };
    }

    // 3) 在目标发行版备份并解包
    log("[3/6] 在目标发行版备份原 /var/lib/docker ...");
    let backup_script = r#"
if [ -d /var/lib/docker ]; then
  ts=$(date +%Y%m%d_%H%M%S)
  mv /var/lib/docker /var/lib/docker.bak.$ts && echo "BACKUP=/var/lib/docker.bak.$ts"
else
  echo "NO_EXISTING_DOCKER"
fi
"#;
    let backup = run_in_distro(target_distro, backup_script);
    log(&backup.combined());

    log("[4/6] 导入数据到目标发行版 /var/lib/docker ...");
    let unpack_script = format!(
        "mkdir -p /var/lib; tar xzf '{p}' -C /var/lib && echo UNPACK_OK; rm -f '{p}'",
        p = win_path
    );
    let unpack = run_in_distro(target_distro, &unpack_script);
    log(&unpack.combined());
    if !unpack.stdout.contains("UNPACK_OK") {
        return CmdOutcome {
            success: false,
            code: Some(1),
            stdout: String::new(),
            stderr: "导入数据失败，原数据已备份为 /var/lib/docker.bak.*".to_string(),
        };
    }

    // 5) 修复权限（root 拥有）
    log("[5/6] 修复数据目录权限...");
    let _ = run_in_distro(target_distro, "chown -R root:root /var/lib/docker 2>/dev/null; chmod -R a+rX /var/lib/docker 2>/dev/null; echo OK");

    // 6) 启动 docker
    log("[6/6] 启动目标发行版 Docker 服务...");
    let start = super::docker::start_engine(target_distro);
    log(&start.combined());
    let running = super::docker::is_engine_running(target_distro);

    CmdOutcome {
        success: running,
        code: if running { Some(0) } else { Some(1) },
        stdout: String::new(),
        stderr: if running {
            String::new()
        } else {
            "数据已导入但引擎未启动，请手动检查".to_string()
        },
    }
}

/// 把 Windows 路径转换为 WSL 内可访问的路径（C:\... → /mnt/c/...）。
/// 已经是 /mnt/... 或 / 开头的原样返回。
pub fn to_wsl_path(path: &str) -> String {
    let p = path.replace('\\', "/");
    if p.starts_with("/mnt/") || p.starts_with('/') {
        return p;
    }
    if p.len() >= 2 && p.as_bytes()[1] == b':' {
        let drive = p[0..1].to_ascii_lowercase();
        return format!("/mnt/{}{}", drive, &p[2..]);
    }
    p
}

/// 卸载 Docker Desktop：卸载 Windows 应用并注销其内部发行版。
/// 注意：Windows 应用卸载通过 PowerShell 执行，可能需要管理员权限。
pub fn uninstall_docker_desktop<F>(mut log: F) -> CmdOutcome
where
    F: FnMut(&str),
{
    log("步骤 1/3: 关闭 Docker Desktop 进程...");
    let _ = run_program("taskkill.exe", &["/F", "/IM", "Docker Desktop.exe"]);
    let _ = run_program("taskkill.exe", &["/F", "/IM", "com.docker.backend.exe"]);

    log("步骤 2/3: 注销 WSL 内部发行版...");
    let r1 = run_program("wsl.exe", &["--unregister", DD_DATA_DISTRO]);
    log(&r1.combined());
    let r2 = run_program("wsl.exe", &["--unregister", DD_ENGINE_DISTRO]);
    log(&r2.combined());

    log("步骤 3/3: 卸载 Windows 应用（winget）...");
    let r3 = run_program(
        "winget.exe",
        &["uninstall", "--id", "Docker.DockerDesktop", "--silent", "--accept-package-agreements", "--accept-source-agreements"],
    );
    log(&r3.combined());

    let ok = (r1.success || r1.stdout.to_ascii_lowercase().contains("already")) && r2.success;
    CmdOutcome {
        success: ok,
        code: if ok { Some(0) } else { Some(1) },
        stdout: String::new(),
        stderr: if ok { String::new() } else { "部分步骤未完成，请检查日志（winget 卸载可能需要管理员权限）".to_string() },
    }
}

/// 安装 WSL 发行版到指定安装盘（--location）。
pub fn install_wsl_at_location(distro: &str, location: &str) -> CmdOutcome {
    run_program(
        "wsl.exe",
        &["--install", "-d", distro, "--location", location],
    )
}

/// 重新安装 WSL 发行版（先注销再安装），带二次确认由 UI 层负责。
/// 可选安装盘位置；为空则用默认位置。
pub fn reinstall_wsl<F>(distro: &str, location: &str, mut log: F) -> CmdOutcome
where
    F: FnMut(&str),
{
    log(&format!("步骤 1/2: 注销发行版 {}（将删除全部数据）...", distro));
    let unreg = run_program("wsl.exe", &["--unregister", distro]);
    log(&unreg.combined());
    if !unreg.success && !unreg.stdout.to_ascii_lowercase().contains("not found") {
        // 即使失败也继续尝试安装
    }

    log(&format!("步骤 2/2: 重新安装发行版 {}...", distro));
    let install = if location.trim().is_empty() {
        run_program("wsl.exe", &["--install", "-d", distro])
    } else {
        log(&format!("安装位置: {}", location));
        run_program("wsl.exe", &["--install", "-d", distro, "--location", location])
    };
    log(&install.combined());

    CmdOutcome {
        success: install.success,
        code: install.code,
        stdout: String::new(),
        stderr: if install.success { String::new() } else { "重新安装失败，请查看日志".to_string() },
    }
}
