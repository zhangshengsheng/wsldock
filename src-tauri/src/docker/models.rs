//! Docker Engine API 的数据模型（只定义 UI 需要的字段）

use serde::{Deserialize, Serialize};

/// 把 JSON null 当作空数组处理（Docker 对无标签/悬空对象会返回 null）。
fn de_null_vec<'de, D>(d: D) -> Result<Vec<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(Option::<Vec<String>>::deserialize(d)?.unwrap_or_default())
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct Container {
    #[serde(rename = "Id", default)]
    pub id: String,
    #[serde(rename = "Names", default)]
    pub names: Vec<String>,
    #[serde(rename = "Image", default)]
    pub image: String,
    #[serde(rename = "ImageID", default)]
    pub image_id: String,
    #[serde(rename = "Command", default)]
    pub command: String,
    #[serde(rename = "Created", default)]
    pub created: i64,
    #[serde(rename = "State", default)]
    pub state: String,
    #[serde(rename = "Status", default)]
    pub status: String,
    #[serde(rename = "Ports", default)]
    pub ports: Vec<Port>,
    #[serde(rename = "Labels", default)]
    pub labels: std::collections::HashMap<String, String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct Port {
    #[serde(rename = "IP", default)]
    pub ip: String,
    #[serde(rename = "PrivatePort", default)]
    pub private_port: u16,
    #[serde(rename = "PublicPort", default)]
    pub public_port: Option<u16>,
    #[serde(rename = "Type", default)]
    pub typ: String,
}

impl Container {
    pub fn display_name(&self) -> String {
        self.names
            .first()
            .map(|n| n.trim_start_matches('/').to_string())
            .unwrap_or_else(|| self.short_id())
    }

    pub fn short_id(&self) -> String {
        self.id.chars().take(12).collect()
    }

    pub fn is_running(&self) -> bool {
        self.state.eq_ignore_ascii_case("running")
    }

    pub fn compose_project(&self) -> Option<&str> {
        self.labels.get("com.docker.compose.project").map(|s| s.as_str())
    }

    pub fn ports_text(&self) -> String {
        if self.ports.is_empty() {
            return String::new();
        }
        self.ports
            .iter()
            .map(|p| match p.public_port {
                Some(pubp) => format!("{}:{}", pubp, p.private_port),
                None => format!("{}", p.private_port),
            })
            .collect::<Vec<_>>()
            .join(", ")
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct Image {
    #[serde(rename = "Id", default)]
    pub id: String,
    // 悬空镜像的 RepoTags 会是 null，直接反序列化成 Vec 会让整个列表解析失败
    #[serde(rename = "RepoTags", default, deserialize_with = "de_null_vec")]
    pub repo_tags: Vec<String>,
    #[serde(rename = "Size", default)]
    pub size: i64,
    #[serde(rename = "Created", default)]
    pub created: i64,
    #[serde(rename = "Containers", default)]
    pub containers: i64,
}

impl Image {
    pub fn short_id(&self) -> String {
        self.id.strip_prefix("sha256:").unwrap_or(&self.id).chars().take(12).collect()
    }

    pub fn display_name(&self) -> String {
        self.repo_tags
            .first()
            .cloned()
            .unwrap_or_else(|| self.short_id())
    }

    pub fn size_text(&self) -> String {
        format_size(self.size)
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct Network {
    #[serde(rename = "Id", default)]
    pub id: String,
    #[serde(rename = "Name", default)]
    pub name: String,
    #[serde(rename = "Driver", default)]
    pub driver: String,
    #[serde(rename = "Scope", default)]
    pub scope: String,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct Volume {
    #[serde(rename = "Name", default)]
    pub name: String,
    #[serde(rename = "Driver", default)]
    pub driver: String,
    #[serde(rename = "Mountpoint", default)]
    pub mountpoint: String,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct EngineInfo {
    #[serde(rename = "ServerVersion", default)]
    pub server_version: String,
    #[serde(rename = "ApiVersion", default)]
    pub api_version: String,
    #[serde(rename = "OperatingSystem", default)]
    pub operating_system: String,
    #[serde(rename = "KernelVersion", default)]
    pub kernel_version: String,
    #[serde(rename = "NCPU", default)]
    pub ncpu: u32,
    #[serde(rename = "MemTotal", default)]
    pub mem_total: i64,
    #[serde(rename = "Driver", default)]
    pub driver: String,
    #[serde(rename = "Containers", default)]
    pub containers: u32,
    #[serde(rename = "Images", default)]
    pub images: u32,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct PullProgress {
    #[serde(rename = "status", default)]
    pub status: String,
    #[serde(rename = "progressDetail", default)]
    pub progress_detail: Option<ProgressDetail>,
    #[serde(rename = "error", default)]
    pub error: String,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct ProgressDetail {
    #[serde(rename = "current", default)]
    pub current: u64,
    #[serde(rename = "total", default)]
    pub total: u64,
}

pub fn format_size(bytes: i64) -> String {
    if bytes <= 0 {
        return "0 B".to_string();
    }
    const UNITS: &[&str] = &["B", "KB", "MB", "GB", "TB"];
    let mut size = bytes as f64;
    let mut unit = 0;
    while size >= 1024.0 && unit < UNITS.len() - 1 {
        size /= 1024.0;
        unit += 1;
    }
    format!("{:.1} {}", size, UNITS[unit])
}
