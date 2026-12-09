//! Docker Engine REST API 客户端（基于 reqwest blocking）。
//!
//! 通过 WSL 暴露的 tcp://127.0.0.1:2375 通信。默认 20 秒超时（WSL 冷启动时首个请求偏慢），
//! 拉取镜像单独放宽到 15 分钟。所有调用应在后台线程执行，避免阻塞绘制。

use super::models::{Container, EngineInfo, Image, Network, PullProgress, Volume};
use crate::backend::docker::ENGINE_HTTP;
use serde::Deserialize;
use std::time::Duration;

#[derive(Deserialize)]
struct VolumesResp {
    #[serde(default)]
    Volumes: Vec<Volume>,
}

#[derive(Debug, Clone)]
pub struct DockerClient {
    base: String,
    timeout: Duration,
    /// 拉取镜像时的代理前缀模板（{image} 占位符），空表示不使用
    pub prefix_template: String,
}

impl Default for DockerClient {
    fn default() -> Self {
        Self::new(ENGINE_HTTP)
    }
}

impl DockerClient {
    pub fn new(base: &str) -> Self {
        Self {
            base: base.trim_end_matches('/').to_string(),
            // 5 秒对 WSL 冷启动偏紧：VM 刚唤醒时首个请求常在 5~15 秒返回，
            // 会导致"获取列表失败"这类瞬时错误。列表/信息接口本身很轻，放宽到 20 秒。
            timeout: Duration::from_secs(20),
            prefix_template: String::new(),
        }
    }

    pub fn with_prefix(mut self, template: &str) -> Self {
        self.prefix_template = template.to_string();
        self
    }

    fn http(&self) -> Result<reqwest::blocking::Client, String> {
        self.http_with_timeout(self.timeout)
    }

    /// 用指定超时构造客户端。拉取镜像等长耗时操作不能用默认的 5 秒超时。
    fn http_with_timeout(&self, timeout: Duration) -> Result<reqwest::blocking::Client, String> {
        reqwest::blocking::Client::builder()
            .timeout(timeout)
            .build()
            .map_err(|e| e.to_string())
    }

    fn url(&self, path: &str) -> String {
        format!("{}{}", self.base, path)
    }

    /// 探测引擎是否可达（GET /_ping）。
    pub fn ping(&self) -> Result<bool, String> {
        let client = self.http()?;
        match client.get(self.url("/_ping")).send() {
            Ok(resp) => Ok(resp.status().is_success()),
            Err(e) => Err(format!("{}", e)),
        }
    }

    pub fn info(&self) -> Result<EngineInfo, String> {
        let client = self.http()?;
        let resp = client
            .get(self.url("/info"))
            .send()
            .map_err(|e| format!("{}", e))?;
        if !resp.status().is_success() {
            return Err(format!("引擎返回 {}", resp.status()));
        }
        let mut e = resp.json::<EngineInfo>().map_err(|e| e.to_string())?;
        // Docker 28+ 的 /info 不再返回 ApiVersion，需从 /version 补齐
        if e.api_version.is_empty() {
            if let Ok(r) = client.get(self.url("/version")).send() {
                if let Ok(v) = r.json::<serde_json::Value>() {
                    if let Some(s) = v.get("ApiVersion").and_then(|x| x.as_str()) {
                        e.api_version = s.to_string();
                    }
                }
            }
        }
        Ok(e)
    }

    pub fn list_containers(&self, all: bool) -> Result<Vec<Container>, String> {
        let client = self.http()?;
        let path = if all {
            "/containers/json?all=1"
        } else {
            "/containers/json"
        };
        let resp = client
            .get(self.url(path))
            .send()
            .map_err(|e| format!("{}", e))?;
        if !resp.status().is_success() {
            return Err(format!("引擎返回 {}", resp.status()));
        }
        resp.json::<Vec<Container>>().map_err(|e| e.to_string())
    }

    pub fn list_images(&self) -> Result<Vec<Image>, String> {
        let client = self.http()?;
        let resp = client
            .get(self.url("/images/json"))
            .send()
            .map_err(|e| format!("{}", e))?;
        if !resp.status().is_success() {
            return Err(format!("引擎返回 {}", resp.status()));
        }
        resp.json::<Vec<Image>>().map_err(|e| e.to_string())
    }

    pub fn list_networks(&self) -> Result<Vec<Network>, String> {
        let client = self.http()?;
        let resp = client
            .get(self.url("/networks"))
            .send()
            .map_err(|e| format!("{}", e))?;
        if !resp.status().is_success() {
            return Err(format!("引擎返回 {}", resp.status()));
        }
        // /networks 返回的是对象 map，转成 Vec
        let map: std::collections::HashMap<String, Network> = resp
            .json()
            .map_err(|e| e.to_string())?;
        Ok(map.into_values().collect())
    }

    pub fn list_volumes(&self) -> Result<Vec<Volume>, String> {
        let client = self.http()?;
        let resp = client
            .get(self.url("/volumes"))
            .send()
            .map_err(|e| format!("{}", e))?;
        if !resp.status().is_success() {
            return Err(format!("引擎返回 {}", resp.status()));
        }
        let parsed: VolumesResp = resp.json().map_err(|e| e.to_string())?;
        Ok(parsed.Volumes)
    }

    fn container_action(&self, id: &str, action: &str) -> Result<(), String> {
        let client = self.http()?;
        let resp = client
            .post(self.url(&format!("/containers/{}/{}", id, action)))
            .send()
            .map_err(|e| format!("{}", e))?;
        if resp.status().is_success() || resp.status().as_u16() == 304 {
            Ok(())
        } else {
            let body = resp.text().unwrap_or_default();
            Err(format!("{} 失败: {}", action, body))
        }
    }

    pub fn start_container(&self, id: &str) -> Result<(), String> {
        self.container_action(id, "start")
    }
    pub fn stop_container(&self, id: &str) -> Result<(), String> {
        self.container_action(id, "stop")
    }
    pub fn restart_container(&self, id: &str) -> Result<(), String> {
        self.container_action(id, "restart")
    }
    pub fn pause_container(&self, id: &str) -> Result<(), String> {
        self.container_action(id, "pause")
    }
    pub fn unpause_container(&self, id: &str) -> Result<(), String> {
        self.container_action(id, "unpause")
    }

    pub fn remove_container(&self, id: &str, force: bool) -> Result<(), String> {
        let client = self.http()?;
        let q = if force { "?force=1" } else { "" };
        let resp = client
            .delete(self.url(&format!("/containers/{}{}", id, q)))
            .send()
            .map_err(|e| format!("{}", e))?;
        if resp.status().is_success() {
            Ok(())
        } else {
            Err(format!("删除失败: {}", resp.text().unwrap_or_default()))
        }
    }

    /// 获取容器日志（纯文本，非流式）。
    pub fn container_logs(&self, id: &str, tail: u32, timestamps: bool) -> Result<String, String> {
        let client = self.http()?;
        let t = if timestamps { 1 } else { 0 };
        let path = format!(
            "/containers/{}/logs?stdout=1&stderr=1&tail={}&timestamps={}",
            id, tail, t
        );
        let resp = client
            .get(self.url(&path))
            .send()
            .map_err(|e| format!("{}", e))?;
        if !resp.status().is_success() {
            return Err(format!("获取日志失败: {}", resp.status()));
        }
        // Docker 日志流头部有 8 字节二进制帧头，这里做简易清理
        let bytes = resp.bytes().map_err(|e| e.to_string())?;
        Ok(clean_docker_log(&bytes))
    }

    /// 拉取镜像，返回逐行进度文本。
    pub fn pull_image(&self, image: &str) -> Result<Vec<String>, String> {
        // 拉取镜像可能持续数分钟，必须用长超时，不能沿用 5 秒的默认值。
        let client = self.http_with_timeout(Duration::from_secs(900))?;
        // 应用代理前缀（如果配置了）
        let effective = if self.prefix_template.is_empty() {
            image.to_string()
        } else {
            crate::backend::proxy::apply_prefix(image, &self.prefix_template)
        };
        let (name, tag) = split_image_ref(&effective);
        let path = format!(
            "/images/create?fromImage={}&tag={}",
            urlencode(&name),
            urlencode(&tag)
        );
        let resp = client
            .post(self.url(&path))
            .send()
            .map_err(|e| format!("{}", e))?;
        if !resp.status().is_success() {
            return Err(format!("拉取失败: {}", resp.status()));
        }
        let body = resp.text().map_err(|e| e.to_string())?;
        let mut lines = Vec::new();
        for line in body.lines() {
            if line.trim().is_empty() {
                continue;
            }
            if let Ok(p) = serde_json::from_str::<PullProgress>(line) {
                if !p.error.is_empty() {
                    lines.push(format!("错误: {}", p.error));
                } else {
                    lines.push(p.status);
                }
            } else {
                lines.push(line.to_string());
            }
        }
        Ok(lines)
    }

    pub fn remove_image(&self, id: &str, force: bool) -> Result<(), String> {
        let client = self.http()?;
        let q = if force { "?force=1" } else { "" };
        let resp = client
            .delete(self.url(&format!("/images/{}{}", id, q)))
            .send()
            .map_err(|e| format!("{}", e))?;
        if resp.status().is_success() {
            Ok(())
        } else {
            Err(format!("删除失败: {}", resp.text().unwrap_or_default()))
        }
    }
}

fn split_image_ref(image: &str) -> (String, String) {
    if let Some(pos) = image.rfind(':') {
        // 避免把 registry 端口误判为 tag（如 localhost:5000/img）
        if !image[pos + 1..].contains('/') {
            return (image[..pos].to_string(), image[pos + 1..].to_string());
        }
    }
    (image.to_string(), "latest".to_string())
}

fn urlencode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            b'/' => out.push_str("%2F"),
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

/// 清理 Docker 日志流的多路复用帧头（8 字节二进制头）。
fn clean_docker_log(bytes: &[u8]) -> String {
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        // 帧头: [stream_type, 0, 0, 0, size(4 bytes big endian)]
        if i + 8 <= bytes.len() && (bytes[i] == 1 || bytes[i] == 2) && bytes[i + 1] == 0 {
            let size = u32::from_be_bytes([bytes[i + 4], bytes[i + 5], bytes[i + 6], bytes[i + 7]]) as usize;
            if i + 8 + size <= bytes.len() {
                out.extend_from_slice(&bytes[i + 8..i + 8 + size]);
                i += 8 + size;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
