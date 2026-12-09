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

/// 端口映射：宿主端口 -> 容器端口（容器端口可带 /udp）
#[derive(Debug, Clone, Default, Deserialize)]
pub struct PortMap {
    #[serde(default)]
    pub host: String,
    #[serde(default)]
    pub container: String,
}

/// 创建容器的参数（对应 docker run 的常用选项）
#[derive(Debug, Clone, Default, Deserialize)]
pub struct RunSpec {
    pub image: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub cmd: Vec<String>,
    #[serde(default)]
    pub env: Vec<String>,
    #[serde(default)]
    pub binds: Vec<String>,
    #[serde(default)]
    pub ports: Vec<PortMap>,
    #[serde(default)]
    pub restart_policy: String,
    #[serde(default)]
    pub working_dir: String,
    #[serde(default)]
    pub network: String,
    #[serde(default)]
    pub auto_remove: bool,
    #[serde(default)]
    pub privileged: bool,
    #[serde(default)]
    pub tty: bool,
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
        // 不同 API 版本返回格式不同：新版本是数组，旧版本是 {id: Network} 对象
        let raw: serde_json::Value = resp.json().map_err(|e| e.to_string())?;
        let list: Vec<Network> = match raw {
            serde_json::Value::Array(items) => items
                .into_iter()
                .filter_map(|v| serde_json::from_value(v).ok())
                .collect(),
            serde_json::Value::Object(map) => map
                .into_values()
                .filter_map(|v| serde_json::from_value(v).ok())
                .collect(),
            _ => return Err("引擎返回的网络列表格式无法识别".to_string()),
        };
        Ok(list)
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

    /// 创建容器（可选立即启动）。返回 (容器 ID, 容器名)。
    pub fn create_container(&self, spec: &RunSpec, start: bool) -> Result<(String, String), String> {
        // 创建 + 启动可能涉及镜像解压，给足 2 分钟
        let client = self.http_with_timeout(Duration::from_secs(120))?;

        // ExposedPorts 与 HostConfig.PortBindings 必须成对出现
        let mut exposed = serde_json::Map::new();
        let mut bindings = serde_json::Map::new();
        for p in &spec.ports {
            let container = normalize_port(&p.container);
            if container.is_empty() {
                continue;
            }
            exposed.insert(container.clone(), serde_json::json!({}));
            let host = p.host.trim();
            if !host.is_empty() {
                bindings.insert(
                    container,
                    serde_json::json!([{ "HostIp": "", "HostPort": host }]),
                );
            }
        }

        let mut host_config = serde_json::Map::new();
        if !spec.binds.is_empty() {
            host_config.insert("Binds".into(), serde_json::json!(spec.binds));
        }
        if !bindings.is_empty() {
            host_config.insert("PortBindings".into(), serde_json::Value::Object(bindings));
        }
        let policy = if spec.restart_policy.trim().is_empty() {
            "no"
        } else {
            spec.restart_policy.trim()
        };
        host_config.insert("RestartPolicy".into(), serde_json::json!({ "Name": policy }));
        if spec.auto_remove {
            host_config.insert("AutoRemove".into(), serde_json::json!(true));
        }
        if spec.privileged {
            host_config.insert("Privileged".into(), serde_json::json!(true));
        }
        let net = spec.network.trim();
        if !net.is_empty() && net != "default" {
            host_config.insert("NetworkMode".into(), serde_json::json!(net));
        }

        let mut body = serde_json::Map::new();
        body.insert("Image".into(), serde_json::json!(spec.image.trim()));
        if !spec.cmd.is_empty() {
            body.insert("Cmd".into(), serde_json::json!(spec.cmd));
        }
        if !spec.env.is_empty() {
            body.insert("Env".into(), serde_json::json!(spec.env));
        }
        if !spec.working_dir.trim().is_empty() {
            body.insert("WorkingDir".into(), serde_json::json!(spec.working_dir.trim()));
        }
        if !exposed.is_empty() {
            body.insert("ExposedPorts".into(), serde_json::Value::Object(exposed));
        }
        if spec.tty {
            body.insert("Tty".into(), serde_json::json!(true));
        }
        body.insert("Labels".into(), serde_json::json!({ "wsldock.managed": "1" }));
        body.insert("HostConfig".into(), serde_json::Value::Object(host_config));

        let create_path = if spec.name.trim().is_empty() {
            "/containers/create".to_string()
        } else {
            format!("/containers/create?name={}", urlencode(spec.name.trim()))
        };
        let req = client
            .post(self.url(&create_path))
            .json(&serde_json::Value::Object(body));
        let resp = req.send().map_err(|e| format!("{}", e))?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().unwrap_or_default();
            let reason = extract_engine_error(&text);
            return Err(if status.as_u16() == 409 {
                format!("容器名已被占用：{}", reason)
            } else if status.as_u16() == 404 {
                format!("镜像不存在，请先拉取：{}", reason)
            } else {
                reason
            });
        }

        let parsed: serde_json::Value = resp.json().map_err(|e| e.to_string())?;
        let id = parsed
            .get("Id")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        if id.is_empty() {
            return Err("创建容器失败：引擎未返回容器 ID".to_string());
        }

        if start {
            self.start_container(&id)?;
        }

        let name = if spec.name.trim().is_empty() {
            self.container_name(&id)
                .unwrap_or_else(|_| id.chars().take(12).collect())
        } else {
            spec.name.trim().to_string()
        };
        Ok((id, name))
    }

    /// 读取容器名（inspect 的 Name 带前导斜杠）
    fn container_name(&self, id: &str) -> Result<String, String> {
        let client = self.http()?;
        let resp = client
            .get(self.url(&format!("/containers/{}/json", id)))
            .send()
            .map_err(|e| format!("{}", e))?;
        if !resp.status().is_success() {
            return Err(format!("引擎返回 {}", resp.status()));
        }
        let v: serde_json::Value = resp.json().map_err(|e| e.to_string())?;
        Ok(v.get("Name")
            .and_then(|x| x.as_str())
            .unwrap_or_default()
            .trim_start_matches('/')
            .to_string())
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

    /// 在容器内执行一条命令（exec，非交互式），命令结束后返回全部输出。
    /// `cmd` 为 argv 形式，如 ["sh", "-c", "ls -la"]。
    pub fn exec_in_container(
        &self,
        id: &str,
        cmd: Vec<String>,
        workdir: Option<&str>,
        user: Option<&str>,
    ) -> Result<String, String> {
        // exec 可能是长命令，给 120s
        let client = self.http_with_timeout(Duration::from_secs(120))?;

        let mut body = serde_json::json!({
            "AttachStdout": true,
            "AttachStderr": true,
            "AttachStdin": false,
            "Tty": false,
            "Cmd": cmd,
        });
        if let Some(wd) = workdir.map(|s| s.trim()).filter(|s| !s.is_empty()) {
            body["WorkingDir"] = serde_json::Value::String(wd.to_string());
        }
        if let Some(u) = user.map(|s| s.trim()).filter(|s| !s.is_empty()) {
            body["User"] = serde_json::Value::String(u.to_string());
        }

        // 1) 创建 exec 实例
        let resp = client
            .post(self.url(&format!("/containers/{}/exec", urlencode(id))))
            .json(&body)
            .send()
            .map_err(|e| format!("创建 exec 失败: {}", e))?;
        let status = resp.status();
        let text = resp.text().map_err(|e| e.to_string())?;
        if !status.is_success() {
            return Err(extract_engine_error(&text));
        }
        let exec_id = serde_json::from_str::<serde_json::Value>(&text)
            .ok()
            .and_then(|v| v.get("Id").and_then(|x| x.as_str()).map(|s| s.to_string()))
            .ok_or_else(|| "引擎未返回 exec Id".to_string())?;

        // 2) 启动并读取全部输出（Tty=false 时为多路复用流，需清理帧头）
        let resp = client
            .post(self.url(&format!("/exec/{}/start", urlencode(&exec_id))))
            .json(&serde_json::json!({ "Detach": false, "Tty": false }))
            .send()
            .map_err(|e| format!("启动 exec 失败: {}", e))?;
        let status = resp.status();
        let bytes = resp.bytes().map_err(|e| e.to_string())?;
        if !status.is_success() {
            return Err(extract_engine_error(&String::from_utf8_lossy(&bytes)));
        }
        let output = clean_docker_log(&bytes);

        // 3) 尽力获取退出码，非 0 时附在输出末尾
        let mut result = output;
        if let Ok(inspect) = client
            .get(self.url(&format!("/exec/{}/json", urlencode(&exec_id))))
            .send()
        {
            if let Ok(v) = inspect.json::<serde_json::Value>() {
                let code = v.get("ExitCode").and_then(|x| x.as_i64()).unwrap_or(0);
                if code != 0 {
                    if !result.is_empty() {
                        result.push('\n');
                    }
                    result.push_str(&format!("[退出码 {}]", code));
                }
            }
        }
        Ok(result)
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

/// 容器端口补全协议后缀：80 -> 80/tcp，53/udp 保持原样
fn normalize_port(p: &str) -> String {
    let p = p.trim();
    if p.is_empty() {
        return String::new();
    }
    if p.contains('/') {
        p.to_string()
    } else {
        format!("{}/tcp", p)
    }
}

/// 从引擎错误响应里取出可读信息：{"message": "..."}
fn extract_engine_error(text: &str) -> String {
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(text) {
        if let Some(m) = v.get("message").and_then(|x| x.as_str()) {
            return m.to_string();
        }
    }
    if text.trim().is_empty() {
        "引擎未返回错误信息".to_string()
    } else {
        text.trim().to_string()
    }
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
