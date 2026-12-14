pub mod docker;
pub mod hub;
pub mod migration;
pub mod templates;
pub mod proxy;
pub mod system;

/// 在阻塞线程池执行闭包，避免占用 UI 线程。
///
/// 底层大量使用 blocking reqwest / 子进程调用，若直接写在同步 Tauri 命令里，
/// 会占用主线程导致窗口无响应（拉取镜像、apt 安装时尤其明显）。
pub async fn run_blocking<T, F>(f: F) -> Result<T, String>
where
    F: FnOnce() -> Result<T, String> + Send + 'static,
    T: Send + 'static,
{
    match tauri::async_runtime::spawn_blocking(f).await {
        Ok(r) => r,
        Err(e) => Err(format!("后台任务异常终止: {}", e)),
    }
}
