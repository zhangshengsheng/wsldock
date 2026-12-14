//! Docker 资源管理命令：容器 / 镜像 / 网络 / 卷 / 日志 / compose
//!
//! 所有命令都是 async + spawn_blocking：底层用 blocking reqwest 访问 Engine API，
//! 若直接在同步命令里执行会占用 Tauri 主线程导致整个窗口卡死（拉取镜像时尤其明显）。

use super::run_blocking;
use crate::backend::command::CmdOutcome;
use crate::backend::compose;
use crate::docker::client::DockerClient;
use crate::docker::stream;
use crate::models::{err, ok, ApiError, ApiResponse};
use crate::state::AppState;
use tauri::{AppHandle, Emitter, State};

/// 构造失败结果（后台任务异常时兜底）
fn outcome_fail(msg: &str) -> CmdOutcome {
    CmdOutcome { success: false, code: None, stdout: String::new(), stderr: msg.to_string() }
}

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

/// 导出容器日志到本地文件（借鉴 Dozzle/Portainer 的日志下载能力）。
#[tauri::command]
pub async fn docker_export_logs(id: String, tail: u32, path: String, state: State<'_, AppState>) -> ApiResponse<serde_json::Value> {
    let client = state.client();
    let path_clone = path.clone();
    let result = run_blocking(move || {
        let logs = client.container_logs(&id, tail, true)?;
        std::fs::write(&path_clone, logs.as_bytes()).map_err(|e| format!("写入文件失败: {}", e))?;
        Ok::<usize, String>(logs.len())
    })
    .await;
    match result {
        Ok(bytes) => ok(serde_json::json!({ "path": path, "bytes": bytes })),
        Err(e) => err(ApiError::new("EXPORT_LOGS_FAILED", "导出日志失败").with_detail(e).retryable(false)),
    }
}

/// 重建容器：停止并移除旧容器，按原配置创建同名新容器（镜像更新/修复容器用）。
/// `image` 可选：升级镜像时传入新的 repo:tag，容器配置不变、镜像替换。
#[tauri::command]
pub async fn docker_recreate_container(id: String, image: Option<String>, state: State<'_, AppState>) -> ApiResponse<serde_json::Value> {
    let client = state.client();
    match run_blocking(move || client.recreate_container_with(&id, image.as_deref())).await {
        Ok((id, name)) => ok(serde_json::json!({ "id": id, "name": name })),
        Err(e) => err(ApiError::new("RECREATE_FAILED", "重建容器失败").with_detail(e).retryable(false)),
    }
}

/// Trivy 漏洞扫描：用 aquasec/trivy 容器扫描镜像（首次自动拉取 trivy + 下载漏洞库，耗时可到数分钟）。
#[tauri::command]
pub async fn docker_scan_image(image: String, state: State<'_, AppState>) -> ApiResponse<serde_json::Value> {
    let client = state.client();
    let result = tauri::async_runtime::spawn_blocking(move || client.image_scan_vulnerabilities(&image))
        .await
        .map_err(|e| format!("扫描任务失败: {}", e));
    match result {
        Ok(Ok(v)) => ok(v),
        Ok(Err(e)) => err(ApiError::new("SCAN_FAILED", "漏洞扫描失败").with_detail(e).retryable(true)),
        Err(e) => err(ApiError::new("SCAN_FAILED", "漏洞扫描失败").with_detail(e).retryable(true)),
    }
}

/// 列出容器内目录条目（exec ls -la）。
#[tauri::command]
pub async fn docker_fs_list(id: String, path: String, state: State<'_, AppState>) -> ApiResponse<serde_json::Value> {
    let client = state.client();
    let path_clone = path.clone();
    match run_blocking(move || client.container_fs_list(&id, &path_clone)).await {
        Ok(entries) => ok(serde_json::json!({ "path": path, "entries": entries })),
        Err(e) => err(ApiError::new("FS_LIST_FAILED", "读取目录失败").with_detail(e).retryable(true)),
    }
}

/// 下载容器内文件到 Windows 本地路径。
#[tauri::command]
pub async fn docker_fs_download(id: String, path: String, dest: String, state: State<'_, AppState>) -> ApiResponse<serde_json::Value> {
    let client = state.client();
    let dest_clone = dest.clone();
    let result = run_blocking(move || {
        let data = client.container_fs_read(&id, &path)?;
        std::fs::write(&dest_clone, &data).map_err(|e| format!("写入本地文件失败: {}", e))?;
        Ok::<usize, String>(data.len())
    })
    .await;
    match result {
        Ok(bytes) => ok(serde_json::json!({ "dest": dest, "bytes": bytes })),
        Err(e) => err(ApiError::new("FS_DOWNLOAD_FAILED", "下载文件失败").with_detail(e).retryable(false)),
    }
}

/// 上传 Windows 本地文件到容器目录（PUT archive，tar 打包单文件）。
#[tauri::command]
pub async fn docker_fs_upload(id: String, dir: String, src: String, state: State<'_, AppState>) -> ApiResponse<serde_json::Value> {
    let client = state.client();
    let result = run_blocking(move || {
        let data = std::fs::read(&src).map_err(|e| format!("读取本地文件失败: {}", e))?;
        let filename = std::path::Path::new(&src)
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        client.container_fs_write(&id, &dir, &filename, &data)?;
        Ok::<usize, String>(data.len())
    })
    .await;
    match result {
        Ok(bytes) => ok(serde_json::json!({ "bytes": bytes })),
        Err(e) => err(ApiError::new("FS_UPLOAD_FAILED", "上传文件失败").with_detail(e).retryable(false)),
    }
}

/// 删除容器内文件/目录（exec rm -rf）。
#[tauri::command]
pub async fn docker_fs_delete(id: String, path: String, state: State<'_, AppState>) -> ApiResponse<()> {
    let client = state.client();
    match run_blocking(move || client.container_fs_delete(&id, &path)).await {
        Ok(()) => ok(()),
        Err(e) => err(ApiError::new("FS_DELETE_FAILED", "删除失败").with_detail(e).retryable(false)),
    }
}

/// 检测镜像在 registry 上是否有新版本（digest 对比，支持 Docker Hub / ghcr.io）。
#[tauri::command]
pub async fn docker_check_update(image: String, state: State<'_, AppState>) -> ApiResponse<serde_json::Value> {
    let client = state.client();
    match run_blocking(move || client.check_image_update(&image)).await {
        Ok(v) => ok(v),
        Err(e) => err(ApiError::new("CHECK_UPDATE_FAILED", "检测更新失败").with_detail(e).retryable(true)),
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

// ==================== P0/P1：重命名 / 网络卷 CRUD / 导入 / tag / push / build ====================

/// 重命名容器。
#[tauri::command]
pub async fn docker_rename_container(id: String, new_name: String, state: State<'_, AppState>) -> ApiResponse<()> {
    let client = state.client();
    match run_blocking(move || client.rename_container(&id, &new_name)).await {
        Ok(_) => ok(()),
        Err(e) => err(ApiError::new("RENAME_FAILED", "重命名失败").with_detail(e)),
    }
}

/// 创建网络。
#[tauri::command]
pub async fn docker_create_network(name: String, driver: String, state: State<'_, AppState>) -> ApiResponse<()> {
    let client = state.client();
    match run_blocking(move || client.create_network(&name, &driver)).await {
        Ok(_) => ok(()),
        Err(e) => err(ApiError::new("CREATE_NETWORK_FAILED", "创建网络失败").with_detail(e)),
    }
}

/// 删除网络。
#[tauri::command]
pub async fn docker_remove_network(id: String, state: State<'_, AppState>) -> ApiResponse<()> {
    let client = state.client();
    match run_blocking(move || client.remove_network(&id)).await {
        Ok(_) => ok(()),
        Err(e) => err(ApiError::new("REMOVE_NETWORK_FAILED", "删除网络失败").with_detail(e)),
    }
}

/// 创建数据卷。
#[tauri::command]
pub async fn docker_create_volume(name: String, state: State<'_, AppState>) -> ApiResponse<()> {
    let client = state.client();
    match run_blocking(move || client.create_volume(&name)).await {
        Ok(_) => ok(()),
        Err(e) => err(ApiError::new("CREATE_VOLUME_FAILED", "创建卷失败").with_detail(e)),
    }
}

/// 删除数据卷。
#[tauri::command]
pub async fn docker_remove_volume(name: String, state: State<'_, AppState>) -> ApiResponse<()> {
    let client = state.client();
    match run_blocking(move || client.remove_volume(&name)).await {
        Ok(_) => ok(()),
        Err(e) => err(ApiError::new("REMOVE_VOLUME_FAILED", "删除卷失败").with_detail(e)),
    }
}

/// 导入镜像 tar（docker load）。
#[tauri::command]
pub async fn docker_load_image(path: String, state: State<'_, AppState>) -> ApiResponse<serde_json::Value> {
    let client = state.client();
    match run_blocking(move || client.load_image(&path)).await {
        Ok(lines) => ok(serde_json::json!({ "output": lines.join("\n") })),
        Err(e) => err(ApiError::new("LOAD_FAILED", "导入镜像失败").with_detail(e)),
    }
}

/// 给镜像打标签。
#[tauri::command]
pub async fn docker_tag_image(source: String, repo: String, tag: String, state: State<'_, AppState>) -> ApiResponse<()> {
    let client = state.client();
    match run_blocking(move || client.tag_image(&source, &repo, &tag)).await {
        Ok(_) => ok(()),
        Err(e) => err(ApiError::new("TAG_FAILED", "打标签失败").with_detail(e)),
    }
}

/// 推送镜像，进度经 task:log 事件（task=push）。
#[tauri::command]
pub async fn docker_push_image(
    app: AppHandle,
    repo: String,
    tag: String,
    username: Option<String>,
    password: Option<String>,
    task_id: Option<String>,
    state: State<'_, AppState>,
) -> ApiResponse<()> {
    let client = state.client();
    let app2 = app.clone();
    let task_id = task_id.unwrap_or_default();
    let log_task_id = task_id.clone();
    let result = run_blocking(move || {
        client.push_image(&repo, &tag, username.as_deref(), password.as_deref(), |line| {
            let _ = app2.emit("task:log", serde_json::json!({ "task": "push", "taskId": log_task_id, "line": line }));
        })
    })
    .await;
    match result {
        Ok(_) => {
            let _ = app.emit("task:completed", serde_json::json!({ "task": "push", "taskId": task_id, "success": true }));
            ok(())
        }
        Err(e) => {
            let _ = app.emit("task:completed", serde_json::json!({ "task": "push", "taskId": task_id, "success": false }));
            err(ApiError::new("PUSH_FAILED", "推送镜像失败").with_detail(e))
        }
    }
}

/// 构建镜像，进度经 task:log 事件（task=build）。
#[tauri::command]
pub async fn docker_build_image(
    app: AppHandle,
    context_dir: String,
    dockerfile: String,
    repo: String,
    tag: String,
    task_id: Option<String>,
    state: State<'_, AppState>,
) -> ApiResponse<()> {
    let client = state.client();
    let app2 = app.clone();
    let task_id = task_id.unwrap_or_default();
    let log_task_id = task_id.clone();
    let result = run_blocking(move || {
        client.build_image(&context_dir, &dockerfile, &repo, &tag, |line| {
            let _ = app2.emit("task:log", serde_json::json!({ "task": "build", "taskId": log_task_id, "line": line }));
        })
    })
    .await;
    match result {
        Ok(_) => {
            let _ = app.emit("task:completed", serde_json::json!({ "task": "build", "taskId": task_id, "success": true }));
            ok(())
        }
        Err(e) => {
            let _ = app.emit("task:completed", serde_json::json!({ "task": "build", "taskId": task_id, "success": false }));
            err(ApiError::new("BUILD_FAILED", "构建镜像失败").with_detail(e))
        }
    }
}

// ==================== 日志跟随（流式） ====================

/// 开始跟随容器日志。输出经 log:stream 事件推送（{id, chunk}）。
#[tauri::command]
pub async fn docker_logs_follow(
    app: AppHandle,
    id: String,
    tail: u32,
    timestamps: bool,
    state: State<'_, AppState>,
) -> ApiResponse<()> {
    let _ = state.client(); // 引擎预热（触发冷启动连接）
    let app2 = app.clone();
    let stop = stream::register_stream(&format!("logs:{}", id));
    tauri::async_runtime::spawn_blocking(move || {
        let base = crate::backend::docker::ENGINE_HTTP.to_string();
        let _ = stream::follow_logs(&base, &id, tail, timestamps, stop, |chunk| {
            let _ = app2.emit("log:stream", serde_json::json!({ "id": id, "chunk": chunk }));
        });
        let _ = app2.emit("log:stream", serde_json::json!({ "id": id, "chunk": "", "closed": true }));
    });
    // 立即拉一次历史尾部，体验更连贯
    ok(())
}

/// 停止跟随日志。
#[tauri::command]
pub async fn docker_logs_follow_stop(id: String) -> ApiResponse<()> {
    stream::stop_stream(&format!("logs:{}", id));
    ok(())
}

// ==================== 引擎事件流（通知中心） ====================

/// 开始订阅引擎事件（全局单例）。事件经 docker:event 推送。
#[tauri::command]
pub async fn docker_events_start(app: AppHandle, state: State<'_, AppState>) -> ApiResponse<()> {
    if stream::stream_running("docker-events") {
        return ok(());
    }
    let client = state.client();
    let _ = client; // 引擎地址在 stream 模块内部使用
    let app2 = app.clone();
    let stop = stream::register_stream("docker-events");
    tauri::async_runtime::spawn_blocking(move || {
        let base = crate::backend::docker::ENGINE_HTTP.to_string();
        let _ = stream::event_stream(&base, stop, |v| {
            let _ = app2.emit("docker:event", v);
        });
    });
    ok(())
}

/// 停止事件流。
#[tauri::command]
pub async fn docker_events_stop() -> ApiResponse<()> {
    stream::stop_stream("docker-events");
    ok(())
}

// ==================== 交互式终端 ====================

/// 打开交互式终端。输出经 term:out 事件推送（{id, data}）。
#[tauri::command]
pub async fn docker_terminal_open(
    app: AppHandle,
    session_id: String,
    container_id: String,
    shell: String,
    workdir: Option<String>,
    user: Option<String>,
) -> ApiResponse<()> {
    let app2 = app.clone();
    let result = run_blocking(move || {
        let base = crate::backend::docker::ENGINE_HTTP.to_string();
        stream::open_terminal(
            &base,
            &container_id,
            &shell,
            workdir.as_deref(),
            user.as_deref(),
            &session_id,
            move |id, data| {
                let text = String::from_utf8_lossy(data);
                let _ = app2.emit("term:out", serde_json::json!({ "id": id, "data": text }));
            },
        )
    })
    .await;
    match result {
        Ok(_) => ok(()),
        Err(e) => err(ApiError::new("TERM_OPEN_FAILED", "打开终端失败").with_detail(e)),
    }
}

/// 向终端发送输入。
#[tauri::command]
pub async fn docker_terminal_input(session_id: String, data: String) -> ApiResponse<()> {
    match stream::terminal_input(&session_id, data.as_bytes()) {
        Ok(_) => ok(()),
        Err(e) => err(ApiError::new("TERM_INPUT_FAILED", "发送失败").with_detail(e)),
    }
}

/// 调整终端尺寸。
#[tauri::command]
pub async fn docker_terminal_resize(session_id: String, width: u32, height: u32) -> ApiResponse<()> {
    let base = crate::backend::docker::ENGINE_HTTP.to_string();
    match stream::terminal_resize(&base, &session_id, width, height) {
        Ok(_) => ok(()),
        Err(e) => err(ApiError::new("TERM_RESIZE_FAILED", "调整尺寸失败").with_detail(e)),
    }
}

/// 关闭终端。
#[tauri::command]
pub async fn docker_terminal_close(session_id: String) -> ApiResponse<()> {
    stream::close_terminal(&session_id);
    ok(())
}

// ==================== Compose 项目 ====================

/// 检查发行版内 compose 是否可用。
#[tauri::command]
pub async fn compose_check(state: State<'_, AppState>) -> ApiResponse<bool> {
    let distro = state.distro();
    match tauri::async_runtime::spawn_blocking(move || compose::compose_available(&distro)).await {
        Ok(v) => ok(v),
        Err(e) => err(ApiError::new("COMPOSE_CHECK_FAILED", "检查失败").with_detail(e.to_string())),
    }
}

/// 自动安装 compose 插件（apt docker-compose-v2，失败回退 docker-compose-plugin），
/// 进度经 task:log（task=compose-install）。
#[tauri::command]
pub async fn compose_install(app: AppHandle, task_id: Option<String>, state: State<'_, AppState>) -> ApiResponse<bool> {
    let distro = state.distro();
    let app2 = app.clone();
    let task_id = task_id.unwrap_or_default();
    let result = tauri::async_runtime::spawn_blocking(move || {
        compose::install_compose_plugin(&distro, |line| {
            let _ = app2.emit("task:log", serde_json::json!({ "task": "compose-install", "taskId": task_id, "line": line }));
        })
    })
    .await
    .unwrap_or_else(|_| outcome_fail("后台任务异常"));
    if result.success {
        ok(compose::compose_available(&state.distro()))
    } else {
        err(ApiError::new("COMPOSE_INSTALL_FAILED", "Compose 插件安装失败").with_detail(result.combined()))
    }
}

/// compose 项目服务列表。
#[tauri::command]
pub async fn compose_ps(file: String, project: String, state: State<'_, AppState>) -> ApiResponse<Vec<compose::ComposeService>> {
    let distro = state.distro();
    match tauri::async_runtime::spawn_blocking(move || compose::compose_ps(&distro, &file, &project)).await {
        Ok(Ok(list)) => ok(list),
        Ok(Err(e)) => err(ApiError::new("COMPOSE_PS_FAILED", "查询 Compose 状态失败").with_detail(e)),
        Err(e) => err(ApiError::new("COMPOSE_PS_FAILED", "查询 Compose 状态失败").with_detail(e.to_string())),
    }
}

/// compose up -d，进度经 task:log（task=compose）。
#[tauri::command]
pub async fn compose_up(app: AppHandle, file: String, project: String, task_id: Option<String>, state: State<'_, AppState>) -> ApiResponse<()> {
    let distro = state.distro();
    let app2 = app.clone();
    let task_id = task_id.unwrap_or_default();
    let result = tauri::async_runtime::spawn_blocking(move || {
        compose::compose_up(&distro, &file, &project, |line| {
            let _ = app2.emit("task:log", serde_json::json!({ "task": "compose", "taskId": task_id, "line": line }));
        })
    })
    .await
    .unwrap_or_else(|_| outcome_fail("后台任务异常"));
    if result.success {
        ok(())
    } else {
        err(ApiError::new("COMPOSE_UP_FAILED", "Compose 启动失败").with_detail(result.combined()))
    }
}

/// compose down。
#[tauri::command]
pub async fn compose_down(app: AppHandle, file: String, project: String, task_id: Option<String>, state: State<'_, AppState>) -> ApiResponse<()> {
    let distro = state.distro();
    let app2 = app.clone();
    let task_id = task_id.unwrap_or_default();
    let result = tauri::async_runtime::spawn_blocking(move || {
        compose::compose_down(&distro, &file, &project, |line| {
            let _ = app2.emit("task:log", serde_json::json!({ "task": "compose", "taskId": task_id, "line": line }));
        })
    })
    .await
    .unwrap_or_else(|_| outcome_fail("后台任务异常"));
    if result.success {
        ok(())
    } else {
        err(ApiError::new("COMPOSE_DOWN_FAILED", "Compose 停止失败").with_detail(result.combined()))
    }
}

/// compose restart。
#[tauri::command]
pub async fn compose_restart(app: AppHandle, file: String, project: String, task_id: Option<String>, state: State<'_, AppState>) -> ApiResponse<()> {
    let distro = state.distro();
    let app2 = app.clone();
    let task_id = task_id.unwrap_or_default();
    let result = tauri::async_runtime::spawn_blocking(move || {
        compose::compose_restart(&distro, &file, &project, |line| {
            let _ = app2.emit("task:log", serde_json::json!({ "task": "compose", "taskId": task_id, "line": line }));
        })
    })
    .await
    .unwrap_or_else(|_| outcome_fail("后台任务异常"));
    if result.success {
        ok(())
    } else {
        err(ApiError::new("COMPOSE_RESTART_FAILED", "Compose 重启失败").with_detail(result.combined()))
    }
}

/// 读取 compose 文件内容。
#[tauri::command]
pub async fn compose_read_file(path: String, state: State<'_, AppState>) -> ApiResponse<String> {
    let distro = state.distro();
    match tauri::async_runtime::spawn_blocking(move || compose::read_compose_file(&distro, &path)).await {
        Ok(Ok(c)) => ok(c),
        Ok(Err(e)) => err(ApiError::new("COMPOSE_READ_FAILED", "读取文件失败").with_detail(e)),
        Err(e) => err(ApiError::new("COMPOSE_READ_FAILED", "读取文件失败").with_detail(e.to_string())),
    }
}

/// 保存 compose 文件内容。
#[tauri::command]
pub async fn compose_write_file(path: String, content: String, state: State<'_, AppState>) -> ApiResponse<()> {
    let distro = state.distro();
    match tauri::async_runtime::spawn_blocking(move || compose::write_compose_file(&distro, &path, &content)).await {
        Ok(Ok(_)) => ok(()),
        Ok(Err(e)) => err(ApiError::new("COMPOSE_WRITE_FAILED", "保存文件失败").with_detail(e)),
        Err(e) => err(ApiError::new("COMPOSE_WRITE_FAILED", "保存文件失败").with_detail(e.to_string())),
    }
}

/// 列出发行版内目录，供 compose 文件/目录选择器使用。path 为空时返回用户主目录。
#[tauri::command]
pub async fn compose_list_dir(
    path: Option<String>,
    state: State<'_, AppState>,
) -> ApiResponse<compose::ComposeDirListing> {
    let distro = state.distro();
    match tauri::async_runtime::spawn_blocking(move || compose::list_dir(&distro, path.as_deref())).await {
        Ok(Ok(list)) => ok(list),
        Ok(Err(e)) => err(ApiError::new("COMPOSE_LIST_DIR_FAILED", "读取目录失败").with_detail(e)),
        Err(e) => err(ApiError::new("COMPOSE_LIST_DIR_FAILED", "读取目录失败").with_detail(e.to_string())),
    }
}

/// 用 docker compose config -q 校验文件。
#[tauri::command]
pub async fn compose_validate(file: String, state: State<'_, AppState>) -> ApiResponse<()> {
    let distro = state.distro();
    match tauri::async_runtime::spawn_blocking(move || compose::validate_compose_file(&distro, &file)).await {
        Ok(Ok(_)) => ok(()),
        Ok(Err(e)) => err(ApiError::new("COMPOSE_INVALID", "compose 文件校验未通过").with_detail(e)),
        Err(e) => err(ApiError::new("COMPOSE_INVALID", "compose 文件校验未通过").with_detail(e.to_string())),
    }
}
