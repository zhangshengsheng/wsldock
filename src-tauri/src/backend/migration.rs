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
    parse_inventory(&out.stdout, true)
}

/// 发行版间无损迁移：把 source 发行版的 /var/lib/docker 完整迁到 target 发行版。
///
/// **不需要注销/重装任何发行版**——两侧都是已有 WSL 发行版，数据用 tar 打包经 /mnt 传输。
/// source 可以是 docker-desktop-data（Docker Desktop 数据盘），也可以是任意装有 Docker 的普通发行版。
///
/// 安全保护（继承自 DD 迁移）：
///  1. source 为 DD 数据盘时，Docker Desktop 应用进程必须已退出
///  2. 源引擎 dockerd 必须已停止（热拷贝 overlay2 会得到不一致快照）
///  3. tar 路径不允许包含引号/分号
///  4. 打包后计算 SHA-256，解包前在目标侧复核
///  5. 解包用 --numeric-owner 保留属主，不执行 chown
///  6. 目标端原 /var/lib/docker 先备份为 /var/lib/docker.bak.*，可手动恢复
pub fn migrate_docker_data<F>(source: &str, target: &str, tar_path: &str, mut log: F) -> CmdOutcome
where
    F: FnMut(&str),
{
    // ── 预检 0：参数合法性 ──
    if source.eq_ignore_ascii_case(target) {
        return CmdOutcome {
            success: false,
            code: Some(2),
            stdout: String::new(),
            stderr: "源发行版与目标发行版相同，无需迁移。".to_string(),
        };
    }
    let target_exists = wsl::list_distros()
        .iter()
        .any(|d| d.name.eq_ignore_ascii_case(target));
    if !target_exists {
        return CmdOutcome {
            success: false,
            code: Some(2),
            stdout: String::new(),
            stderr: format!("目标发行版 {} 不存在，请先安装。", target),
        };
    }

    // ── 预检 1：Docker Desktop 数据盘时，应用进程不得在运行 ──
    let is_dd_source = source.eq_ignore_ascii_case(DD_DATA_DISTRO);
    if is_dd_source {
        log("[预检] 检查 Docker Desktop 是否已完全退出...");
        let tasklist = run_program("tasklist.exe", &["/FI", "IMAGENAME eq Docker Desktop.exe", "/FO", "CSV", "/NH"]);
        if tasklist.stdout.contains("Docker Desktop.exe") {
            return CmdOutcome {
                success: false,
                code: Some(2),
                stdout: String::new(),
                stderr: "Docker Desktop 正在运行。请先完全退出 Docker Desktop（托盘图标 → Quit Docker Desktop），\
                         源引擎运行时拷贝数据目录会得到损坏的快照。"
                    .to_string(),
            };
        }
    }

    // ── 预检 2：源引擎 dockerd 必须已停止（先尝试自动停止）──
    log(&format!("[预检] 停止源发行版 {} 的 Docker 服务...", source));
    let _ = super::docker::stop_engine(source);
    let src_probe = run_in_distro(
        source,
        "if pgrep -x dockerd >/dev/null 2>&1; then echo SRC_RUNNING; else echo SRC_STOPPED; fi",
    );
    if src_probe.stdout.contains("SRC_RUNNING") {
        return CmdOutcome {
            success: false,
            code: Some(2),
            stdout: String::new(),
            stderr: format!(
                "{} 发行版内 dockerd 仍在运行，无法安全拷贝数据。\
                 可执行 wsl --shutdown 后等 10 秒再试。",
                source
            ),
        };
    }

    // ── 预检 3：路径安全（引号/分号会破坏脚本参数化）──
    if tar_path.contains('\'') || tar_path.contains('"') || tar_path.contains(';') {
        return CmdOutcome {
            success: false,
            code: Some(2),
            stdout: String::new(),
            stderr: "目标路径包含非法字符（引号/分号），请更换备份目录。".to_string(),
        };
    }

    // 1) 停止目标 docker
    log("[1/7] 停止目标发行版的 Docker 服务...");
    let _ = super::docker::stop_engine(target);

    // 2) 从 DD 数据发行版打包，并计算 SHA-256
    log("[2/7] 从 docker-desktop-data 打包 /var/lib/docker（可能需要数分钟）...");
    let win_path = to_wsl_path(tar_path);
    let pack_script = format!(
        "mkdir -p $(dirname '{p}'); tar czf '{p}' --numeric-owner -C /var/lib docker 2>/dev/null; \
         echo EXIT=$?; sha256sum '{p}' 2>/dev/null | cut -d' ' -f1; ls -lh '{p}' 2>/dev/null",
        p = win_path
    );
    let pack = run_in_distro(source, &pack_script);
    log(&pack.combined());
    if !pack.stdout.contains("EXIT=0") {
        return CmdOutcome {
            success: false,
            code: Some(1),
            stdout: String::new(),
            stderr: "打包 Docker Desktop 数据失败".to_string(),
        };
    }
    // 打包输出中 64 位十六进制行即 SHA-256
    let src_hash = pack
        .stdout
        .lines()
        .map(str::trim)
        .find(|l| l.len() == 64 && l.chars().all(|c| c.is_ascii_hexdigit()))
        .unwrap_or("")
        .to_string();
    if src_hash.is_empty() {
        return CmdOutcome {
            success: false,
            code: Some(1),
            stdout: String::new(),
            stderr: "未能计算打包文件 SHA-256，为安全起见中止迁移。".to_string(),
        };
    }
    log(&format!("[2/7] 打包完成，SHA-256: {}", &src_hash[..16.min(src_hash.len())]));

    // 3) 在目标发行版侧复核哈希（验证 /mnt 传输路径完整性）
    log("[3/7] 校验备份文件完整性...");
    let verify_script = format!("sha256sum '{p}' 2>/dev/null | cut -d' ' -f1", p = win_path);
    let verify = run_in_distro(target, &verify_script);
    let dst_hash = verify.stdout.trim().to_string();
    if dst_hash != src_hash {
        let dst_short = if dst_hash.is_empty() {
            "无".to_string()
        } else {
            dst_hash[..16.min(dst_hash.len())].to_string()
        };
        return CmdOutcome {
            success: false,
            code: Some(1),
            stdout: String::new(),
            stderr: format!(
                "备份文件校验失败：源 {} ≠ 目标 {}。/mnt 路径传输可能不完整，已中止（源数据未动）。",
                &src_hash[..16.min(src_hash.len())],
                dst_short
            ),
        };
    }

    // 4) 目标端备份原 /var/lib/docker
    log("[4/7] 在目标发行版备份原 /var/lib/docker ...");
    let backup_script = r#"
if [ -d /var/lib/docker ]; then
  ts=$(date +%Y%m%d_%H%M%S)
  mv /var/lib/docker /var/lib/docker.bak.$ts && echo "BACKUP=/var/lib/docker.bak.$ts"
else
  echo "NO_EXISTING_DOCKER"
fi
"#;
    let backup = run_in_distro(target, backup_script);
    log(&backup.combined());

    // 5) 解包（--numeric-owner 保留属主，不再 chown）
    log("[5/7] 导入数据到目标发行版 /var/lib/docker ...");
    let unpack_script = format!(
        "mkdir -p /var/lib; tar xzf '{p}' --numeric-owner -C /var/lib && echo UNPACK_OK; \
         test -d /var/lib/docker/image && echo IMAGE_DIR_OK",
        p = win_path
    );
    let unpack = run_in_distro(target, &unpack_script);
    log(&unpack.combined());
    if !unpack.stdout.contains("UNPACK_OK") {
        return CmdOutcome {
            success: false,
            code: Some(1),
            stdout: String::new(),
            stderr: "导入数据失败。原数据已备份为 /var/lib/docker.bak.*，\
                     可手动恢复：停止目标 docker → rm -rf /var/lib/docker → mv 备份目录回 /var/lib/docker"
                .to_string(),
        };
    }
    if !unpack.stdout.contains("IMAGE_DIR_OK") {
        log("⚠ 未检测到 /var/lib/docker/image 目录，导入内容可能不完整，请检查备份。");
    }
    let _ = run_in_distro(target, &format!("rm -f '{p}'", p = win_path));

    // 6) 权限保持：tar --numeric-owner 已保留原属主，不再 chown/chmod
    //    （原实现的 chown -R root:root 会破坏 UID/GID，导致数据库卷无法启动）

    // 7) 启动 docker 并验证
    log("[6/7] 启动目标发行版 Docker 服务...");
    let start = super::docker::start_engine(target);
    log(&start.combined());

    log("[7/7] 验证引擎与数据...");
    let running = super::docker::is_engine_running(target);
    if running {
        let inv = inspect_target_data(target);
        log(&format!(
            "引擎已启动。目标端数据：{} 镜像 / {} 容器 / {} 卷",
            inv.images, inv.containers, inv.volumes
        ));
    }

    CmdOutcome {
        success: running,
        code: if running { Some(0) } else { Some(1) },
        stdout: String::new(),
        stderr: if running {
            String::new()
        } else {
            "数据已导入但引擎未启动。常见原因：存储驱动不兼容或数据布局差异。\
             原数据保留在 /var/lib/docker.bak.*，可按上述说明恢复。"
                .to_string()
        },
    }
}

/// 统计指定发行版 /var/lib/docker 内的对象数量（迁移后验证用）。
fn inspect_target_data(distro: &str) -> MigrationInventory {
    let script = r#"
echo IMAGES=$(ls -1 /var/lib/docker/image/overlay2/imagedb/content/sha256 2>/dev/null | wc -l)
echo CONTAINERS=$(ls -1 /var/lib/docker/containers 2>/dev/null | wc -l)
echo VOLUMES=$(ls -1 /var/lib/docker/volumes 2>/dev/null | wc -l)
"#;
    let out = run_in_distro(distro, script);
    parse_inventory(&out.stdout, true)
}

/// 解析 KEY=NUMBER 形式的清单输出。
fn parse_inventory(text: &str, keep_raw: bool) -> MigrationInventory {
    let mut inv = MigrationInventory {
        raw: if keep_raw { text.to_string() } else { String::new() },
        ..Default::default()
    };
    for line in text.lines() {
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

    // 关键：新装发行版 RunOOBE=1 会让后续所有 wsl 命令永久阻塞在
    // 「正在等待 OOBE 命令完成」，必须立即禁用（root 为默认用户，无需交互建号）
    if install.success {
        match super::wsl::disable_oobe(distro) {
            Ok(_) => log("已禁用 OOBE（跳过交互式初始化）"),
            Err(e) => log(&format!("禁用 OOBE 失败（可手动重试）: {}", e)),
        }
    }
    log(&install.combined());

    CmdOutcome {
        success: install.success,
        code: install.code,
        stdout: String::new(),
        stderr: if install.success { String::new() } else { "重新安装失败，请查看日志".to_string() },
    }
}
