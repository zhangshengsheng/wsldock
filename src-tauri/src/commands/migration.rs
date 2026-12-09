//! 迁移命令：Docker Desktop 检测 / 迁移 / 卸载 / WSL 指定盘安装与重装

use super::run_blocking;
use crate::backend::migration;
use crate::models::{err, ok, ApiError, ApiResponse};
use tauri::Emitter;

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
) -> ApiResponse<serde_json::Value> {
    migrate_docker_common(app, migration::DD_DATA_DISTRO.to_string(), target_distro, tar_path, "migrate").await
}

/// 通用发行版间无损迁移（无需注销/重装 WSL）：source 任意发行版 → target 任意发行版。
#[tauri::command]
pub async fn wsl_migrate_docker(
    app: tauri::AppHandle,
    source: String,
    target: String,
) -> ApiResponse<serde_json::Value> {
    // 临时归档放 Windows 临时目录
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let tar_path = format!("C:/Windows/Temp/wsldock-migrate-{}.tar.gz", ts);
    migrate_docker_common(app, source, target, tar_path, "distro_migrate").await
}

async fn migrate_docker_common(
    app: tauri::AppHandle,
    source: String,
    target_distro: String,
    tar_path: String,
    task_name: &'static str,
) -> ApiResponse<serde_json::Value> {
    let app2 = app.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        let emit = |line: &str| {
            let _ = app2.emit("task:log", serde_json::json!({ "task": task_name, "line": line }));
        };
        migration::migrate_docker_data(&source, &target_distro, &tar_path, emit)
    })
    .await;

    match result {
        Ok(out) => {
            let _ = app.emit("task:completed", serde_json::json!({ "task": task_name, "success": out.success }));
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
pub async fn dd_uninstall(app: tauri::AppHandle) -> ApiResponse<serde_json::Value> {
    let app2 = app.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        let emit = |line: &str| {
            let _ = app2.emit("task:log", serde_json::json!({ "task": "uninstall", "line": line }));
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
) -> ApiResponse<serde_json::Value> {    let app2 = app.clone();
    let d = distro.clone();
    let loc = location.unwrap_or_default();
    let result = tauri::async_runtime::spawn_blocking(move || {
        let emit = |line: &str| {
            let _ = app2.emit("task:log", serde_json::json!({ "task": "reinstall", "line": line }));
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
#[tauri::command]
pub async fn wsl_move_vhdx(
    app: tauri::AppHandle,
    distro: String,
    target_dir: String,
) -> ApiResponse<serde_json::Value> {
    let app2 = app.clone();
    let d = distro.clone();
    let dir = target_dir.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        let emit = |line: &str| {
            let _ = app2.emit("task:log", serde_json::json!({ "task": "move_vhdx", "line": line }));
        };
        crate::backend::wsl::move_distro_vhdx(&d, &dir, emit)
    })
    .await;
    match result {
        Ok(out) => {
            let _ = app.emit("task:completed", serde_json::json!({ "task": "move_vhdx", "success": out.success }));
            if out.success {
                ok(serde_json::json!({ "success": true, "output": out.combined() }))
            } else {
                err(ApiError::new("MOVE_VHDX_FAILED", "移动虚拟硬盘失败").with_detail(out.combined()))
            }
        }
        Err(e) => err(ApiError::new("MOVE_VHDX_TASK_FAILED", "移动任务异常").with_detail(e.to_string())),
    }
}
