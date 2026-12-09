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
    match run_blocking(move || {
        let api_online = client.ping().unwrap_or(false);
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
    match run_blocking(move || {
        let api_online = client.ping().unwrap_or(false);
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
