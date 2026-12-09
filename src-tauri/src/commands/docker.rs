//! Docker 资源管理命令：容器 / 镜像 / 网络 / 卷 / 日志 / compose
//!
//! 所有命令都是 async + spawn_blocking：底层用 blocking reqwest 访问 Engine API，
//! 若直接在同步命令里执行会占用 Tauri 主线程导致整个窗口卡死（拉取镜像时尤其明显）。

use super::run_blocking;
use crate::docker::client::DockerClient;
use crate::models::{err, ok, ApiError, ApiResponse};
use crate::state::AppState;
use tauri::State;

#[derive(Debug, serde::Serialize)]
pub struct ContainerSummary {
    pub id: String,
    pub name: String,
    pub image: String,
    pub state: String,
    pub status: String,
    pub ports: String,
    pub created: i64,
    pub compose_project: Option<String>,
}

#[derive(Debug, serde::Serialize)]
pub struct ImageSummary {
    pub id: String,
    pub name: String,
    pub size: i64,
    pub size_text: String,
    pub created: i64,
    pub containers: i64,
}

#[tauri::command]
pub async fn docker_ping(state: State<'_, AppState>) -> ApiResponse<serde_json::Value> {
    let client = state.client();
    match run_blocking(move || client.ping()).await {
        Ok(v) => ok(serde_json::json!({ "online": v })),
        Err(e) => err(ApiError::new("PING_FAILED", "无法连接 Docker Engine").with_detail(e)),
    }
}

#[tauri::command]
pub async fn docker_get_info(state: State<'_, AppState>) -> ApiResponse<serde_json::Value> {
    let client = state.client();
    match run_blocking(move || client.info()).await {
        Ok(i) => ok(serde_json::json!({
            "server_version": i.server_version,
            "api_version": i.api_version,
            "operating_system": i.operating_system,
            "kernel_version": i.kernel_version,
            "ncpu": i.ncpu,
            "mem_total": i.mem_total,
            "driver": i.driver,
            "containers": i.containers,
            "images": i.images,
        })),
        Err(e) => err(ApiError::new("INFO_FAILED", "获取引擎信息失败").with_detail(e).retryable(true)),
    }
}

#[tauri::command]
pub async fn docker_list_containers(all: bool, state: State<'_, AppState>) -> ApiResponse<Vec<ContainerSummary>> {
    let client = state.client();
    match run_blocking(move || client.list_containers(all)).await {
        Ok(list) => {
            let mut out: Vec<ContainerSummary> = list.into_iter().map(|c| {
                // 先调用借用方法，再逐字段 move，避免 partial move 编译错误
                let name = c.display_name();
                let ports = c.ports_text();
                let project = c.compose_project().map(|s| s.to_string());
                ContainerSummary {
                    id: c.id,
                    name,
                    image: c.image,
                    state: c.state,
                    status: c.status,
                    ports,
                    created: c.created,
                    compose_project: project,
                }
            }).collect();
            out.sort_by(|a, b| b.created.cmp(&a.created));
            ok(out)
        }
        Err(e) => err(ApiError::new("LIST_CONTAINERS_FAILED", "获取容器列表失败").with_detail(e).retryable(true)),
    }
}

fn run_container_action(client: DockerClient, id: String, action: &'static str) -> Result<(), String> {
    match action {
        "start" => client.start_container(&id),
        "stop" => client.stop_container(&id),
        "restart" => client.restart_container(&id),
        "pause" => client.pause_container(&id),
        "unpause" => client.unpause_container(&id),
        _ => Err("无效操作".to_string()),
    }
}

async fn container_action(id: String, action: &'static str, state: &AppState) -> ApiResponse<serde_json::Value> {
    let client = state.client();
    match run_blocking(move || run_container_action(client, id, action)).await {
        Ok(_) => ok(serde_json::json!({ "success": true, "action": action })),
        Err(e) => err(ApiError::new("CONTAINER_ACTION_FAILED", format!("容器操作失败: {}", action)).with_detail(e).retryable(true)),
    }
}

#[tauri::command]
pub async fn docker_start_container(id: String, state: State<'_, AppState>) -> ApiResponse<serde_json::Value> {
    container_action(id, "start", &state).await
}
#[tauri::command]
pub async fn docker_stop_container(id: String, state: State<'_, AppState>) -> ApiResponse<serde_json::Value> {
    container_action(id, "stop", &state).await
}
#[tauri::command]
pub async fn docker_restart_container(id: String, state: State<'_, AppState>) -> ApiResponse<serde_json::Value> {
    container_action(id, "restart", &state).await
}
#[tauri::command]
pub async fn docker_pause_container(id: String, state: State<'_, AppState>) -> ApiResponse<serde_json::Value> {
    container_action(id, "pause", &state).await
}
#[tauri::command]
pub async fn docker_unpause_container(id: String, state: State<'_, AppState>) -> ApiResponse<serde_json::Value> {
    container_action(id, "unpause", &state).await
}

#[tauri::command]
pub async fn docker_remove_container(id: String, force: bool, state: State<'_, AppState>) -> ApiResponse<serde_json::Value> {
    let client = state.client();
    match run_blocking(move || client.remove_container(&id, force)).await {
        Ok(_) => ok(serde_json::json!({ "success": true })),
        Err(e) => err(ApiError::new("REMOVE_CONTAINER_FAILED", "删除容器失败").with_detail(e).retryable(false)),
    }
}

#[tauri::command]
pub async fn docker_get_logs(id: String, tail: u32, timestamps: bool, state: State<'_, AppState>) -> ApiResponse<String> {
    let client = state.client();
    match run_blocking(move || client.container_logs(&id, tail, timestamps)).await {
        Ok(logs) => ok(logs),
        Err(e) => err(ApiError::new("LOGS_FAILED", "获取日志失败").with_detail(e).retryable(true)),
    }
}

#[tauri::command]
pub async fn docker_exec_container(
    id: String,
    cmd: Vec<String>,
    workdir: Option<String>,
    user: Option<String>,
    state: State<'_, AppState>,
) -> ApiResponse<String> {
    let client = state.client();
    match run_blocking(move || client.exec_in_container(&id, cmd, workdir.as_deref(), user.as_deref())).await {
        Ok(out) => ok(out),
        Err(e) => err(ApiError::new("EXEC_FAILED", "容器内执行命令失败").with_detail(e).retryable(false)),
    }
}

#[tauri::command]
pub async fn docker_list_images(state: State<'_, AppState>) -> ApiResponse<Vec<ImageSummary>> {
    let client = state.client();
    match run_blocking(move || client.list_images()).await {
        Ok(list) => {
            let mut out: Vec<ImageSummary> = list.into_iter().map(|i| ImageSummary {
                id: i.short_id(),
                name: i.display_name(),
                size: i.size,
                size_text: i.size_text(),
                created: i.created,
                containers: i.containers,
            }).collect();
            out.sort_by(|a, b| b.created.cmp(&a.created));
            ok(out)
        }
        Err(e) => err(ApiError::new("LIST_IMAGES_FAILED", "获取镜像列表失败").with_detail(e).retryable(true)),
    }
}

/// 拉取镜像。可能持续数分钟，必须在后台线程执行，否则窗口会假死。
#[tauri::command]
pub async fn docker_pull_image(image: String, state: State<'_, AppState>) -> ApiResponse<Vec<String>> {
    if image.trim().is_empty() {
        return err(ApiError::new("INVALID_IMAGE", "镜像名不能为空"));
    }
    let client = state.client();
    match run_blocking(move || client.pull_image(&image)).await {
        Ok(lines) => ok(lines),
        Err(e) => err(ApiError::new("PULL_FAILED", "拉取镜像失败").with_detail(e).retryable(true)),
    }
}

#[tauri::command]
pub async fn docker_remove_image(id: String, force: bool, state: State<'_, AppState>) -> ApiResponse<serde_json::Value> {
    let client = state.client();
    match run_blocking(move || client.remove_image(&id, force)).await {
        Ok(_) => ok(serde_json::json!({ "success": true })),
        Err(e) => err(ApiError::new("REMOVE_IMAGE_FAILED", "删除镜像失败").with_detail(e)),
    }
}

/// 用镜像创建并启动容器（等价于 docker run -d + 常用选项）。
#[tauri::command]
pub async fn docker_run_container(
    spec: crate::docker::client::RunSpec,
    start: bool,
    state: State<'_, AppState>,
) -> ApiResponse<serde_json::Value> {
    if spec.image.trim().is_empty() {
        return err(ApiError::new("INVALID_IMAGE", "镜像不能为空"));
    }
    let client = state.client();
    match run_blocking(move || client.create_container(&spec, start)).await {
        Ok((id, name)) => ok(serde_json::json!({ "id": id, "name": name, "started": start })),
        Err(e) => err(ApiError::new("RUN_CONTAINER_FAILED", "创建容器失败").with_detail(e)),
    }
}

#[tauri::command]
pub async fn docker_list_networks(state: State<'_, AppState>) -> ApiResponse<Vec<serde_json::Value>> {
    let client = state.client();
    match run_blocking(move || client.list_networks()).await {
        Ok(list) => ok(list.into_iter().map(|n| serde_json::json!({
            "id": n.id, "name": n.name, "driver": n.driver, "scope": n.scope
        })).collect()),
        Err(e) => err(ApiError::new("LIST_NETWORKS_FAILED", "获取网络列表失败").with_detail(e).retryable(true)),
    }
}

#[tauri::command]
pub async fn docker_list_volumes(state: State<'_, AppState>) -> ApiResponse<Vec<serde_json::Value>> {
    let client = state.client();
    match run_blocking(move || client.list_volumes()).await {
        Ok(list) => ok(list.into_iter().map(|v| serde_json::json!({
            "name": v.name, "driver": v.driver, "mountpoint": v.mountpoint
        })).collect()),
        Err(e) => err(ApiError::new("LIST_VOLUMES_FAILED", "获取卷列表失败").with_detail(e).retryable(true)),
    }
}

// ==================== 容器详情 / 进程 / 强制关闭 / 导出 / 克隆 ====================

#[tauri::command]
pub async fn docker_inspect_container(id: String, state: State<'_, AppState>) -> ApiResponse<crate::docker::client::ContainerDetail> {
    let client = state.client();
    match run_blocking(move || client.inspect_container(&id)).await {
        Ok(d) => ok(d),
        Err(e) => err(ApiError::new("INSPECT_FAILED", "获取容器详情失败").with_detail(e).retryable(true)),
    }
}

#[tauri::command]
pub async fn docker_container_top(id: String, state: State<'_, AppState>) -> ApiResponse<crate::docker::client::TopInfo> {
    let client = state.client();
    match run_blocking(move || client.container_top(&id)).await {
        Ok(t) => ok(t),
        Err(e) => err(ApiError::new("TOP_FAILED", "获取进程列表失败").with_detail(e).retryable(true)),
    }
}

#[tauri::command]
pub async fn docker_kill_container(id: String, state: State<'_, AppState>) -> ApiResponse<serde_json::Value> {
    let client = state.client();
    match run_blocking(move || client.kill_container(&id)).await {
        Ok(_) => ok(serde_json::json!({ "success": true })),
        Err(e) => err(ApiError::new("KILL_FAILED", "强制关闭失败").with_detail(e)),
    }
}

/// 导出容器文件系统为 tar。导出可能耗时较长，需后台线程执行。
#[tauri::command]
pub async fn docker_export_container(id: String, path: String, state: State<'_, AppState>) -> ApiResponse<serde_json::Value> {
    let client = state.client();
    let p = path.clone();
    match run_blocking(move || client.export_container(&id, &p)).await {
        Ok(n) => ok(serde_json::json!({ "path": path, "bytes": n })),
        Err(e) => err(ApiError::new("EXPORT_FAILED", "导出容器失败").with_detail(e)),
    }
}

/// 导出镜像为 tar（docker save）。
#[tauri::command]
pub async fn docker_export_image(name: String, path: String, state: State<'_, AppState>) -> ApiResponse<serde_json::Value> {
    let client = state.client();
    let p = path.clone();
    match run_blocking(move || client.export_image(&name, &p)).await {
        Ok(n) => ok(serde_json::json!({ "path": path, "bytes": n })),
        Err(e) => err(ApiError::new("EXPORT_FAILED", "导出镜像失败").with_detail(e)),
    }
}

/// 克隆容器：按原配置以新名字重建。
#[tauri::command]
pub async fn docker_clone_container(id: String, name: String, start: bool, state: State<'_, AppState>) -> ApiResponse<serde_json::Value> {
    let client = state.client();
    match run_blocking(move || client.clone_container(&id, &name, start)).await {
        Ok((id, name)) => ok(serde_json::json!({ "id": id, "name": name })),
        Err(e) => err(ApiError::new("CLONE_FAILED", "克隆容器失败").with_detail(e)),
    }
}

#[tauri::command]
pub async fn docker_inspect_image(name: String, state: State<'_, AppState>) -> ApiResponse<crate::docker::client::ImageDetail> {
    let client = state.client();
    match run_blocking(move || client.inspect_image(&name)).await {
        Ok(d) => ok(d),
        Err(e) => err(ApiError::new("INSPECT_FAILED", "获取镜像详情失败").with_detail(e).retryable(true)),
    }
}

/// 容器资源使用快照（CPU/内存/网络/块 IO）。
#[tauri::command]
pub async fn docker_container_stats(id: String, state: State<'_, AppState>) -> ApiResponse<serde_json::Value> {
    let client = state.client();
    match run_blocking(move || client.container_stats(&id)).await {
        Ok(v) => ok(v),
        Err(e) => err(ApiError::new("STATS_FAILED", "获取容器统计失败").with_detail(e).retryable(true)),
    }
}

/// 清理未使用资源。kind: containers / images / volumes / networks。
#[tauri::command]
pub async fn docker_prune(kind: String, state: State<'_, AppState>) -> ApiResponse<serde_json::Value> {
    let client = state.client();
    match run_blocking(move || client.prune(&kind)).await {
        Ok((deleted, reclaimed)) => ok(serde_json::json!({ "deleted": deleted, "reclaimed": reclaimed })),
        Err(e) => err(ApiError::new("PRUNE_FAILED", "清理失败").with_detail(e)),
    }
}

/// 引擎磁盘占用概览。
#[tauri::command]
pub async fn docker_system_df(state: State<'_, AppState>) -> ApiResponse<serde_json::Value> {
    let client = state.client();
    match run_blocking(move || client.system_df()).await {
        Ok(v) => ok(v),
        Err(e) => err(ApiError::new("DF_FAILED", "获取磁盘占用失败").with_detail(e).retryable(true)),
    }
}

/// 容器提交为镜像（docker commit）。
#[tauri::command]
pub async fn docker_commit_container(
    id: String,
    repo: String,
    tag: String,
    author: Option<String>,
    message: Option<String>,
    state: State<'_, AppState>,
) -> ApiResponse<serde_json::Value> {
    let client = state.client();
    match run_blocking(move || client.commit_container(&id, &repo, &tag, author.as_deref(), message.as_deref())).await {
        Ok(image_id) => ok(serde_json::json!({ "image_id": image_id })),
        Err(e) => err(ApiError::new("COMMIT_FAILED", "提交镜像失败").with_detail(e)),
    }
}
