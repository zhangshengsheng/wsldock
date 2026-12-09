//! 应用共享状态

use crate::docker::client::DockerClient;
use std::sync::Mutex;

pub struct AppState {
    pub client: Mutex<DockerClient>,
    pub distro: Mutex<String>,
    pub user: Mutex<String>,
    /// 保活会话：应用运行期间持有一个常驻 WSL 进程，避免 VM 空闲回收
    pub keepalive: Mutex<Option<std::process::Child>>,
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
        }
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
        self.client.lock().unwrap().clone()
    }

    pub fn distro(&self) -> String {
        self.distro.lock().unwrap().clone()
    }

    pub fn set_distro(&self, d: &str) {
        *self.distro.lock().unwrap() = d.to_string();
    }

    pub fn user(&self) -> String {
        self.user.lock().unwrap().clone()
    }

    /// 更新拉取前缀（从持久化设置恢复）
    pub fn set_prefix(&self, template: &str) {
        let mut c = self.client.lock().unwrap();
        c.prefix_template = template.to_string();
    }
}
