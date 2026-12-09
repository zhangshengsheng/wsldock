//! 镜像代理命令：国内镜像加速源管理
//!
//! proxy_get_mirrors / proxy_set_mirrors / proxy_test 都会执行 WSL 子进程
//! （设置镜像源还要重启引擎、测试要真实拉镜像），因此统一走后台线程。

use super::run_blocking;
use crate::backend::proxy;
use crate::models::{ok, ApiError, ApiResponse};
use crate::state::AppState;
use tauri::State;

#[tauri::command]
pub async fn proxy_presets() -> ApiResponse<serde_json::Value> {
    ok(serde_json::json!({
        "mirrors": proxy::presets(),
        "prefixes": proxy::prefix_presets(),
    }))
}

#[tauri::command]
pub async fn proxy_get_mirrors(state: State<'_, AppState>) -> ApiResponse<Vec<String>> {
    let distro = state.distro();
    match run_blocking(move || Ok(proxy::get_mirrors(&distro))).await {
        Ok(v) => ok(v),
        Err(e) => crate::models::err(ApiError::new("GET_MIRRORS_FAILED", "读取镜像源配置失败").with_detail(e)),
    }
}

#[tauri::command]
pub async fn proxy_set_mirrors(mirrors: Vec<String>, state: State<'_, AppState>) -> ApiResponse<serde_json::Value> {
    let distro = state.distro();
    match run_blocking(move || Ok(proxy::set_mirrors(&distro, &mirrors))).await {
        Ok(out) => ok(serde_json::json!({ "success": out.success, "output": out.combined() })),
        Err(e) => crate::models::err(ApiError::new("SET_MIRRORS_FAILED", "配置镜像源失败").with_detail(e)),
    }
}

/// 设置拉取前缀（应用级代理）
#[tauri::command]
pub async fn proxy_set_prefix(template: String, state: State<'_, AppState>) -> ApiResponse<serde_json::Value> {
    state.set_prefix(&template);
    ok(serde_json::json!({ "template": template }))
}

#[tauri::command]
pub async fn proxy_get_prefix(state: State<'_, AppState>) -> ApiResponse<String> {
    ok(state.client().prefix_template)
}

/// 测试代理：拉取一个极小镜像（最长 60 秒，必须后台执行）
#[tauri::command]
pub async fn proxy_test(image: String, state: State<'_, AppState>) -> ApiResponse<serde_json::Value> {
    let distro = state.distro();
    match run_blocking(move || Ok(proxy::test_mirror(&distro, &image))).await {
        Ok(out) => ok(serde_json::json!({ "success": out.success, "output": out.combined() })),
        Err(e) => crate::models::err(ApiError::new("PROXY_TEST_FAILED", "代理测试失败").with_detail(e)),
    }
}

/// 预览镜像名经过前缀代理后的结果
#[tauri::command]
pub async fn proxy_preview(image: String, template: String) -> ApiResponse<String> {
    ok(proxy::apply_prefix(&image, &template))
}
