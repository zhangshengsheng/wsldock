//! 系统类命令：WSL 发行版、引擎启停、环境体检、诊断、版本与更新
//!
//! 这些命令底层会调用 wsl.exe / apt / 网络请求，耗时从数百毫秒到数分钟不等。
//! 全部改为 async + spawn_blocking，避免占用 Tauri 主线程导致界面卡死。

use super::run_blocking;
use crate::backend::{docker as docker_backend, versions, wsl};
use crate::models::{ok, ApiError, ApiResponse};
use crate::state::AppState;
use serde::Serialize;
use tauri::State;

#[derive(Debug, Clone, Serialize)]
pub struct HealthReport {
    pub distro_installed: bool,
    pub docker_installed: bool,
    pub engine_running: bool,
    pub user_in_group: bool,
    pub tcp_ready: bool,
    pub docker_version: String,
    pub api_online: bool,
}

/// 检测 Docker Desktop 引擎是否可用。
///
/// Docker Desktop 默认只通过 Windows 命名管道（\\.\pipe\docker_engine）暴露引擎，
/// 不监听 TCP；勾选 Settings → General → "Expose daemon on tcp://localhost:2375
/// without TLS" 后 wsldock 即可用 http://127.0.0.1:2375 直连。
#[tauri::command]
pub async fn docker_desktop_detect(state: State<'_, AppState>) -> ApiResponse<serde_json::Value> {
    let current_endpoint = state.endpoint();
    match run_blocking(move || {
        // 1. 命名管道存在 = Docker Desktop 引擎在运行（最可靠的判定）
        let pipe_exists = std::fs::metadata(r"\\.\pipe\docker_engine").is_ok();
        // 2. Docker Desktop 应用进程
        let dd_process = std::process::Command::new("tasklist.exe")
            .args(["/FI", "IMAGENAME eq Docker Desktop.exe", "/FO", "CSV", "/NH"])
            .output()
            .map(|out| String::from_utf8_lossy(&out.stdout).contains("Docker Desktop.exe"))
            .unwrap_or(false);
        // 3. Docker Desktop 的 TCP 端点是否已暴露（勾选 Expose daemon 后）
        let probe = crate::docker::client::DockerClient::new(docker_backend::ENGINE_HTTP);
        let tcp_reachable = probe.ping().unwrap_or(false);
        // TCP 可达时区分是 DD 还是 WSL 引擎：看 ServerVersion / OperatingSystem 不可靠，
        // 用命名管道 + DD 进程做归因提示即可。
        Ok(serde_json::json!({
            "pipe_exists": pipe_exists,
            "dd_process": dd_process,
            "tcp_reachable": tcp_reachable,
            "current_endpoint": current_endpoint,
        }))
    })
    .await
    {
        Ok(v) => ok(v),
        Err(e) => crate::models::err(ApiError::new("DD_DETECT_FAILED", "检测 Docker Desktop 失败").with_detail(e)),
    }
}

/// 切换引擎端点（连接 Docker Desktop 引擎 / 恢复 WSL 引擎）。
#[tauri::command]
pub async fn engine_set_endpoint(endpoint: String, state: State<'_, AppState>) -> ApiResponse<serde_json::Value> {
    let ep = endpoint.trim().trim_end_matches('/').to_string();
    if ep.is_empty() {
        return crate::models::err(ApiError::new("INVALID_ENDPOINT", "端点不能为空"));
    }
    let prefix = state.client().prefix_template.clone();
    let ep2 = ep.clone();
    // 闭包只持有 'static 数据；State 的 Mutex 提交放闭包外即时完成
    let verified = run_blocking(move || AppState::probe_endpoint(&ep2)).await;
    match verified {
        Ok(version) => {
            state.commit_endpoint(&ep, &prefix);
            ok(serde_json::json!({ "endpoint": ep, "version": version }))
        }
        Err(e) => crate::models::err(ApiError::new("ENDPOINT_FAILED", format!("连接 {} 失败", ep)).with_detail(e)),
    }
}

#[tauri::command]
pub async fn wsl_list_distros() -> ApiResponse<Vec<wsl::Distro>> {
    match run_blocking(|| Ok(wsl::list_distros())).await {
        Ok(v) => ok(v),
        Err(e) => crate::models::err(ApiError::new("WSL_LIST_FAILED", "读取发行版列表失败").with_detail(e)),
    }
}

#[tauri::command]
pub async fn wsl_get_status() -> ApiResponse<serde_json::Value> {
    match run_blocking(|| {
        Ok(serde_json::json!({
            "installed": wsl::is_wsl_installed(),
            "version": wsl::wsl_version_text(),
            "install_path": wsl::wsl_install_path(),
            "distros": wsl::list_distros(),
        }))
    })
    .await
    {
        Ok(v) => ok(v),
        Err(e) => crate::models::err(ApiError::new("WSL_STATUS_FAILED", "读取 WSL 状态失败").with_detail(e)),
    }
}

#[tauri::command]
pub async fn wsl_install(ubuntu: bool, location: Option<String>) -> ApiResponse<serde_json::Value> {
    let out = run_blocking(move || {
        Ok(match (ubuntu, &location) {
            (true, Some(loc)) if !loc.is_empty() => {
                crate::backend::migration::install_wsl_at_location("Ubuntu", loc)
            }
            (true, _) => wsl::install_wsl_with_ubuntu(),
            (false, _) => wsl::install_wsl_core(),
        })
    })
    .await;

    match out {
        Ok(o) if o.success => ok(serde_json::json!({ "success": true, "output": o.combined() })),
        Ok(o) => crate::models::err(
            ApiError::new("WSL_INSTALL_FAILED", "安装 WSL 失败").with_detail(o.combined()),
        ),
        Err(e) => crate::models::err(ApiError::new("WSL_INSTALL_FAILED", "安装 WSL 失败").with_detail(e)),
    }
}

#[tauri::command]
pub async fn wsl_shutdown(distro: String) -> ApiResponse<serde_json::Value> {
    match run_blocking(move || Ok(wsl::shutdown_distro(&distro))).await {
        Ok(out) => ok(serde_json::json!({ "success": out.success, "output": out.combined() })),
        Err(e) => crate::models::err(ApiError::new("WSL_SHUTDOWN_FAILED", "关闭发行版失败").with_detail(e)),
    }
}

/// 重启 WSL：`wsl --shutdown` 后重新启动目标发行版内的 Docker 引擎并恢复保活会话。
/// 注意会终止机器上所有 WSL 发行版，前端必须二次确认。
#[tauri::command]
pub async fn wsl_restart(state: State<'_, AppState>) -> ApiResponse<serde_json::Value> {
    let distro = state.distro();
    if distro.is_empty() {
        return crate::models::err(ApiError::new("NO_DISTRO", "尚未选择 WSL 发行版"));
    }
    state.keepalive_stop();
    let d = distro.clone();
    match run_blocking(move || {
        let shutdown = crate::backend::command::run_program("wsl.exe", &["--shutdown"]);
        std::thread::sleep(std::time::Duration::from_secs(2));
        let started = docker_backend::start_engine(&d);
        Ok(serde_json::json!({
            "shutdown_success": shutdown.success,
            "engine_started": started.success,
            "output": started.combined(),
        }))
    })
    .await
    {
        Ok(v) => {
            state.keepalive_start(&distro);
            ok(v)
        }
        Err(e) => crate::models::err(ApiError::new("WSL_RESTART_FAILED", "重启 WSL 失败").with_detail(e)),
    }
}

#[tauri::command]
pub async fn wsl_update() -> ApiResponse<serde_json::Value> {
    match run_blocking(|| Ok(wsl::update_wsl())).await {
        Ok(out) => ok(serde_json::json!({ "success": out.success, "output": out.combined() })),
        Err(e) => crate::models::err(ApiError::new("WSL_UPDATE_FAILED", "更新 WSL 失败").with_detail(e)),
    }
}
/// 检测 Docker / WSL 当前版本与最新版本，返回是否需要更新。
/// 检查失败不会抛异常，而是通过 check_error 字段如实反馈。
#[tauri::command]
pub async fn versions_check(state: State<'_, AppState>) -> ApiResponse<versions::VersionsReport> {
    let distro = state.distro();
    match run_blocking(move || Ok(versions::check_versions(&distro))).await {
        Ok(v) => ok(v),
        Err(e) => crate::models::err(ApiError::new("VERSION_CHECK_FAILED", "版本检查失败").with_detail(e)),
    }
}

/// 升级 Docker（apt --only-upgrade）。会重启 dockerd，调用方须二次确认。
#[tauri::command]
pub async fn versions_update_docker(state: State<'_, AppState>) -> ApiResponse<serde_json::Value> {
    let distro = state.distro();
    let out = run_blocking(move || {
        let out = versions::update_docker(&distro);
        let report = versions::check_versions(&distro);
        Ok((out, report))
    })
    .await;

    match out {
        Ok((o, report)) => ok(serde_json::json!({
            "success": o.success,
            "output": o.combined(),
            "versions": report,
        })),
        Err(e) => crate::models::err(ApiError::new("DOCKER_UPDATE_FAILED", "升级 Docker 失败").with_detail(e)),
    }
}

/// 升级 WSL 内核（wsl --update）。不自动 shutdown，避免打断运行中的发行版。
#[tauri::command]
pub async fn versions_update_wsl(state: State<'_, AppState>) -> ApiResponse<serde_json::Value> {
    let distro = state.distro();
    let out = run_blocking(move || {
        let out = versions::update_wsl();
        let report = versions::check_versions(&distro);
        Ok((out, report))
    })
    .await;

    match out {
        Ok((o, report)) => ok(serde_json::json!({
            "success": o.success,
            "output": o.combined(),
            "versions": report,
        })),
        Err(e) => crate::models::err(ApiError::new("WSL_UPDATE_FAILED", "升级 WSL 失败").with_detail(e)),
    }
}

#[tauri::command]
pub async fn set_distro(distro: String, state: State<'_, AppState>) -> ApiResponse<serde_json::Value> {
    state.set_distro(&distro);
    // 切换目标发行版后，保活会话也要跟着切到新发行版
    state.keepalive_start(&distro);
    ok(serde_json::json!({ "distro": distro }))
}

#[tauri::command]
pub async fn engine_status(state: State<'_, AppState>) -> ApiResponse<serde_json::Value> {
    let distro = state.distro();
    let user = state.user();
    let client = state.client();
    // 维护模式（移动 vhdx 等）下跳过 wsl -d 探测：任何一次 wsl -d 都会把
    // 刚停止的发行版重新拉起，锁住 vhdx 导致移动失败（SHARING_VIOLATION）。
    // TCP ping 不经过 wsl.exe，可以保留。
    let in_maintenance = state.in_maintenance();
    match run_blocking(move || {
        let api_online = client.ping().unwrap_or(false);
        if in_maintenance {
            return Ok(serde_json::json!({
                "distro": distro,
                "api_online": api_online,
                "docker_installed": null,
                "engine_running": api_online,
                "user_in_group": null,
                "tcp_ready": null,
                "docker_version": null,
                "maintenance": true,
                "endpoint": docker_backend::ENGINE_HTTP,
            }));
        }
        let h = docker_backend::health_check(&distro, &user);
        Ok(serde_json::json!({
            "distro": distro,
            "api_online": api_online,
            "docker_installed": h.docker_installed,
            "engine_running": h.engine_running || api_online,
            "user_in_group": h.user_in_group || api_online,
            "tcp_ready": h.tcp_ready || api_online,
            "docker_version": h.docker_version,
            "endpoint": docker_backend::ENGINE_HTTP,
        }))
    })
    .await
    {
        Ok(v) => ok(v),
        Err(e) => crate::models::err(ApiError::new("ENGINE_STATUS_FAILED", "读取引擎状态失败").with_detail(e)),
    }
}

#[tauri::command]
pub async fn engine_control(action: String, state: State<'_, AppState>) -> ApiResponse<serde_json::Value> {
    let distro = state.distro();
    let act = action.clone();
    let out = run_blocking(move || {
        let out = match act.as_str() {
            "start" => docker_backend::start_engine(&distro),
            "stop" => docker_backend::stop_engine(&distro),
            "restart" => docker_backend::restart_engine(&distro),
            "configure" => docker_backend::configure_daemon(&distro),
            _ => return Err("无效的引擎操作".to_string()),
        };
        Ok(out)
    })
    .await;

    match out {
        Ok(o) => ok(serde_json::json!({ "success": o.success, "output": o.combined() })),
        Err(e) => crate::models::err(ApiError::new("INVALID_ACTION", e)),
    }
}

#[tauri::command]
pub async fn health_check(state: State<'_, AppState>) -> ApiResponse<HealthReport> {
    let distro = state.distro();
    let user = state.user();
    let client = state.client();
    // 维护模式下跳过 wsl -d 探测，避免拉起发行版（与 engine_status 同理）
    let in_maintenance = state.in_maintenance();
    match run_blocking(move || {
        let api_online = client.ping().unwrap_or(false);
        if in_maintenance {
            return Ok(HealthReport {
                distro_installed: false,
                docker_installed: api_online,
                engine_running: api_online,
                user_in_group: api_online,
                tcp_ready: api_online,
                docker_version: String::new(),
                api_online,
            });
        }
        let h = docker_backend::health_check(&distro, &user);
        Ok(HealthReport {
            distro_installed: h.distro_installed,
            docker_installed: h.docker_installed || api_online,
            engine_running: h.engine_running || api_online,
            user_in_group: h.user_in_group || api_online,
            tcp_ready: h.tcp_ready || api_online,
            docker_version: h.docker_version,
            api_online,
        })
    })
    .await
    {
        Ok(v) => ok(v),
        Err(e) => crate::models::err(ApiError::new("HEALTH_CHECK_FAILED", "环境体检失败").with_detail(e)),
    }
}

#[tauri::command]
pub async fn install_docker(state: State<'_, AppState>) -> ApiResponse<serde_json::Value> {
    let distro = state.distro();
    let user = state.user();
    let out = run_blocking(move || {
        let out = docker_backend::install_docker(&distro, |_| {});
        if out.success {
            docker_backend::add_user_to_docker_group(&distro, &user);
        }
        Ok(out)
    })
    .await;

    match out {
        Ok(o) if o.success => ok(serde_json::json!({ "success": true, "output": o.combined() })),
        Ok(o) => crate::models::err(
            ApiError::new("DOCKER_INSTALL_FAILED", "安装 Docker 失败").with_detail(o.combined()),
        ),
        Err(e) => crate::models::err(ApiError::new("DOCKER_INSTALL_FAILED", "安装 Docker 失败").with_detail(e)),
    }
}

#[tauri::command]
pub async fn fix_permission(state: State<'_, AppState>) -> ApiResponse<serde_json::Value> {
    let distro = state.distro();
    let user = state.user();
    match run_blocking(move || Ok(docker_backend::fix_permission(&distro, &user))).await {
        Ok(out) => ok(serde_json::json!({ "success": out.success, "output": out.combined() })),
        Err(e) => crate::models::err(ApiError::new("FIX_PERMISSION_FAILED", "修复权限失败").with_detail(e)),
    }
}

#[tauri::command]
pub async fn configure_daemon(state: State<'_, AppState>) -> ApiResponse<serde_json::Value> {
    let distro = state.distro();
    match run_blocking(move || Ok(docker_backend::configure_daemon(&distro))).await {
        Ok(out) => ok(serde_json::json!({ "success": out.success, "output": out.combined() })),
        Err(e) => crate::models::err(ApiError::new("CONFIGURE_FAILED", "配置 daemon 失败").with_detail(e)),
    }
}

#[tauri::command]
pub async fn create_context() -> ApiResponse<serde_json::Value> {
    match run_blocking(|| Ok(docker_backend::create_windows_context())).await {
        Ok(out) => ok(serde_json::json!({ "success": out.success, "output": out.combined() })),
        Err(e) => crate::models::err(ApiError::new("CONTEXT_FAILED", "创建 context 失败").with_detail(e)),
    }
}

/// 一键诊断报告（敏感信息脱敏）
#[tauri::command]
pub async fn diagnostics_run(state: State<'_, AppState>) -> ApiResponse<serde_json::Value> {
    let distro = state.distro();
    let user = state.user();
    let client = state.client();
    match run_blocking(move || {
        let api_online = client.ping().unwrap_or(false);
        let info = client.info().ok();
        let h = docker_backend::health_check(&distro, &user);
        Ok(serde_json::json!({
            "app_version": env!("CARGO_PKG_VERSION"),
            "windows": "Windows (see WSL status)",
            "wsl_version": wsl::wsl_version_text(),
            "distros": wsl::list_distros(),
            "distro": distro,
            "user": user,
            "systemd": "detected via health check",
            "docker_cli_version": h.docker_version,
            "engine_version": info.as_ref().map(|i| i.server_version.clone()).unwrap_or_default(),
            "api_endpoint": docker_backend::ENGINE_HTTP,
            "api_ping": api_online,
            "docker_root_dir": info.as_ref().map(|_| "/var/lib/docker").unwrap_or(""),
            "health": {
                "docker_installed": h.docker_installed,
                "engine_running": h.engine_running,
                "user_in_group": h.user_in_group,
                "tcp_ready": h.tcp_ready,
            }
        }))
    })
    .await
    {
        Ok(v) => ok(v),
        Err(e) => crate::models::err(ApiError::new("DIAGNOSTICS_FAILED", "生成诊断报告失败").with_detail(e)),
    }
}
