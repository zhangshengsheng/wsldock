//! 迁移命令：Docker Desktop 检测 / 迁移 / 卸载 / WSL 指定盘安装与重装

use super::run_blocking;
use crate::backend::migration;
use crate::models::{err, ok, ApiError, ApiResponse};
use crate::state::AppState;
use tauri::{Emitter, State};

#[tauri::command]
pub async fn dd_detect() -> ApiResponse<serde_json::Value> {
    match run_blocking(|| {
        let s = migration::detect_docker_desktop();
        let inv = migration::inspect_dd_data();
        Ok(serde_json::json!({
            "app_installed": s.app_installed,
            "data_distro_exists": s.data_distro_exists,
            "engine_distro_exists": s.engine_distro_exists,
            "data_size_hint": s.data_size_hint,
            "images": inv.images,
            "containers": inv.containers,
            "volumes": inv.volumes,
        }))
    })
    .await
    {
        Ok(v) => ok(v),
        Err(e) => err(ApiError::new("DD_DETECT_FAILED", "检测 Docker Desktop 失败").with_detail(e)),
    }
}

/// 迁移数据，带进度事件推送（task:log / task:completed）
#[tauri::command]
pub async fn dd_migrate(
    app: tauri::AppHandle,
    target_distro: String,
    tar_path: String,
    task_id: Option<String>,
) -> ApiResponse<serde_json::Value> {
    migrate_docker_common(app, migration::DD_DATA_DISTRO.to_string(), target_distro, tar_path, "migrate", task_id.unwrap_or_default()).await
}

/// 通用发行版间无损迁移（无需注销/重装 WSL）：source 任意发行版 → target 任意发行版。
#[tauri::command]
pub async fn wsl_migrate_docker(
    app: tauri::AppHandle,
    source: String,
    target: String,
    task_id: Option<String>,
) -> ApiResponse<serde_json::Value> {
    // 临时归档放当前用户隔离的临时目录，随机文件名避免可预测路径（TOCTOU）
    let tar_path = std::env::temp_dir()
        .join(format!("wsldock-migrate-{}.tar.gz", uuid::Uuid::new_v4()))
        .to_string_lossy()
        .into_owned();
    migrate_docker_common(app, source, target, tar_path, "distro_migrate", task_id.unwrap_or_default()).await
}

async fn migrate_docker_common(
    app: tauri::AppHandle,
    source: String,
    target_distro: String,
    tar_path: String,
    task_name: &'static str,
    task_id: String,
) -> ApiResponse<serde_json::Value> {
    let app2 = app.clone();
    let log_task_id = task_id.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        let emit = |line: &str| {
            let _ = app2.emit("task:log", serde_json::json!({ "task": task_name, "taskId": log_task_id, "line": line }));
        };
        migration::migrate_docker_data(&source, &target_distro, &tar_path, emit)
    })
    .await;

    match result {
        Ok(out) => {
            let _ = app.emit("task:completed", serde_json::json!({ "task": task_name, "taskId": task_id, "success": out.success }));
            if out.success {
                ok(serde_json::json!({ "success": true, "output": out.combined() }))
            } else {
                err(ApiError::new("MIGRATE_FAILED", "数据迁移失败").with_detail(out.combined()))
            }
        }
        Err(e) => err(ApiError::new("MIGRATE_TASK_FAILED", "迁移任务异常").with_detail(e.to_string())),
    }
}

#[tauri::command]
pub async fn dd_uninstall(app: tauri::AppHandle, task_id: Option<String>) -> ApiResponse<serde_json::Value> {
    let app2 = app.clone();
    let task_id = task_id.unwrap_or_default();
    let result = tauri::async_runtime::spawn_blocking(move || {
        let emit = |line: &str| {
            let _ = app2.emit("task:log", serde_json::json!({ "task": "uninstall", "taskId": task_id, "line": line }));
        };
        migration::uninstall_docker_desktop(emit)
    })
    .await;
    match result {
        Ok(out) => ok(serde_json::json!({ "success": out.success, "output": out.combined() })),
        Err(e) => err(ApiError::new("UNINSTALL_FAILED", "卸载任务异常").with_detail(e.to_string())),
    }
}

#[tauri::command]
pub async fn wsl_install_at_location(distro: String, location: String) -> ApiResponse<serde_json::Value> {
    match run_blocking(move || Ok(migration::install_wsl_at_location(&distro, &location))).await {
        Ok(out) => ok(serde_json::json!({ "success": out.success, "output": out.combined() })),
        Err(e) => err(ApiError::new("WSL_INSTALL_FAILED", "安装 WSL 失败").with_detail(e)),
    }
}

/// 重装 WSL（二次确认由前端负责），带进度事件
#[tauri::command]
pub async fn wsl_reinstall(
    app: tauri::AppHandle,
    distro: String,
    location: Option<String>,
    task_id: Option<String>,
) -> ApiResponse<serde_json::Value> {
    let app2 = app.clone();
    let d = distro.clone();
    let loc = location.unwrap_or_default();
    let task_id = task_id.unwrap_or_default();
    let result = tauri::async_runtime::spawn_blocking(move || {
        let emit = |line: &str| {
            let _ = app2.emit("task:log", serde_json::json!({ "task": "reinstall", "taskId": task_id, "line": line }));
        };
        migration::reinstall_wsl(&d, &loc, emit)
    })
    .await;
    match result {
        Ok(out) => ok(serde_json::json!({ "success": out.success, "output": out.combined() })),
        Err(e) => err(ApiError::new("REINSTALL_FAILED", "重装任务异常").with_detail(e.to_string())),
    }
}

/// 查询发行版虚拟硬盘（ext4.vhdx）路径与大小。
#[tauri::command]
pub async fn wsl_vhdx_info(distro: String) -> ApiResponse<crate::backend::wsl::VhdxInfo> {
    match crate::backend::wsl::vhdx_info(&distro) {
        Ok(info) => ok(info),
        Err(e) => err(ApiError::new("VHDX_INFO_FAILED", "读取虚拟硬盘信息失败").with_detail(e)),
    }
}

/// 移动发行版虚拟硬盘到新位置（wsl --manage <d> --move），带进度事件。
///
/// 移动期间进入「维护模式」：健康轮询暂停 wsl -d 探测、keepalive 会话挂起，
/// 否则轮询会把刚停止的发行版重新拉起，vhdx 再次被锁（ERROR_SHARING_VIOLATION）。
#[tauri::command]
pub async fn wsl_move_vhdx(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    distro: String,
    target_dir: String,
    task_id: Option<String>,
) -> ApiResponse<serde_json::Value> {
    let app2 = app.clone();
    let d = distro.clone();
    let dir = target_dir.clone();
    let task_id = task_id.unwrap_or_default();
    let log_task_id = task_id.clone();
    // 进入维护模式：暂停轮询探测与保活会话
    state.begin_maintenance();
    state.keepalive_stop();
    let result = tauri::async_runtime::spawn_blocking(move || {
        let emit = |line: &str| {
            let _ = app2.emit("task:log", serde_json::json!({ "task": "move_vhdx", "taskId": log_task_id, "line": line }));
        };
        crate::backend::wsl::move_distro_vhdx(&d, &dir, emit)
    })
    .await;
    // 无论成败都退出维护模式；成功移动后发行版已停止，重新拉起保活会话
    state.end_maintenance();
    if result.as_ref().map(|o| o.success).unwrap_or(false) {
        state.keepalive_start(&distro);
    }
    match result {
        Ok(out) => {
            let _ = app.emit("task:completed", serde_json::json!({ "task": "move_vhdx", "taskId": task_id, "success": out.success }));
            if out.success {
                ok(serde_json::json!({ "success": true, "output": out.combined() }))
            } else {
                err(ApiError::new("MOVE_VHDX_FAILED", "移动虚拟硬盘失败").with_detail(out.combined()))
            }
        }
        Err(e) => err(ApiError::new("MOVE_VHDX_TASK_FAILED", "移动任务异常").with_detail(e.to_string())),
    }
}
