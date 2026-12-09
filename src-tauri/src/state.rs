//! 应用共享状态

use crate::docker::client::DockerClient;
use std::sync::Mutex;

pub struct AppState {
    pub client: Mutex<DockerClient>,
    pub distro: Mutex<String>,
    pub user: Mutex<String>,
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
