//! 应用共享状态

use crate::docker::client::DockerClient;
use std::sync::Mutex;

pub struct AppState {
    pub client: Mutex<DockerClient>,
    pub distro: Mutex<String>,
    pub user: Mutex<String>,
    /// 保活会话：应用运行期间持有一个常驻 WSL 进程，避免 VM 空闲回收
    pub keepalive: Mutex<Option<std::process::Child>>,
    /// 当前引擎 HTTP 端点。默认 WSL 引擎（127.0.0.1:2375），可切换到
    /// Docker Desktop 引擎（勾选 Expose daemon 后同为 tcp 端点）。
    pub endpoint: Mutex<String>,
    /// 维护模式：移动 vhdx / 迁移数据等需要发行版完全停止的操作期间置 true。
    /// 健康轮询看到此标志后跳过所有 wsl -d 探测——否则轮询会把刚停止的
    /// 发行版重新拉起，导致 vhdx 文件被再次锁定（ERROR_SHARING_VIOLATION）。
    pub maintenance: std::sync::atomic::AtomicBool,
}

impl AppState {
    pub fn new() -> Self {
        let distro = crate::backend::wsl::pick_preferred_distro().unwrap_or_default();
        let user = std::env::var("USERNAME")
            .or_else(|_| std::env::var("USER"))
            .unwrap_or_else(|_| "user".to_string());
        Self {
            client: Mutex::new(DockerClient::default()),
            distro: Mutex::new(distro),
            user: Mutex::new(user),
            keepalive: Mutex::new(None),
            endpoint: Mutex::new(crate::backend::docker::ENGINE_HTTP.to_string()),
            maintenance: std::sync::atomic::AtomicBool::new(false),
        }
    }

    /// 验证引擎端点可达并返回版本摘要（阻塞网络请求，放闭包里跑）。
    pub fn probe_endpoint(endpoint: &str) -> Result<String, String> {
        let probe = DockerClient::new(endpoint);
        match probe.ping() {
            Ok(true) => probe.version_text(),
            Ok(false) => Err("端点可达但返回异常状态".to_string()),
            Err(e) => Err(e),
        }
    }

    /// 提交已验证的新端点：重建 client（保留代理前缀配置）并记录地址。
    pub fn commit_endpoint(&self, endpoint: &str, prefix: &str) {
        let mut c = self.client.lock().unwrap_or_else(|e| e.into_inner());
        *c = DockerClient::new(endpoint).with_prefix(prefix);
        *self.endpoint.lock().unwrap_or_else(|e| e.into_inner()) = endpoint.trim_end_matches('/').to_string();
    }

    pub fn endpoint(&self) -> String {
        self.endpoint.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// 进入维护模式：暂停所有会拉起发行版的探测（见 maintenance 字段说明）。
    pub fn begin_maintenance(&self) {
        self.maintenance
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }

    /// 退出维护模式。
    pub fn end_maintenance(&self) {
        self.maintenance
            .store(false, std::sync::atomic::Ordering::SeqCst);
    }

    /// 当前是否处于维护模式。
    pub fn in_maintenance(&self) -> bool {
        self.maintenance
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    /// 为指定发行版启动保活会话（会先结束旧的）。
    pub fn keepalive_start(&self, distro: &str) {
        self.keepalive_stop();
        if let Some(child) = crate::backend::wsl::spawn_keepalive(distro) {
            if let Ok(mut slot) = self.keepalive.lock() {
                *slot = Some(child);
            }
        }
    }

    /// 结束保活会话，让 WSL 恢复正常空闲回收。
    pub fn keepalive_stop(&self) {
        if let Ok(mut slot) = self.keepalive.lock() {
            if let Some(mut child) = slot.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }

    pub fn client(&self) -> DockerClient {
        self.client.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn distro(&self) -> String {
        self.distro.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn set_distro(&self, d: &str) {
        *self.distro.lock().unwrap_or_else(|e| e.into_inner()) = d.to_string();
    }

    pub fn user(&self) -> String {
        self.user.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// 更新拉取前缀（从持久化设置恢复）
    pub fn set_prefix(&self, template: &str) {
        let mut c = self.client.lock().unwrap_or_else(|e| e.into_inner());
        c.prefix_template = template.to_string();
    }
}
