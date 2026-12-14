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
#[derive(Debug, Clone, Default, Deserialize, serde::Serialize)]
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
    /// 入口点（重建容器时保留原配置）
    #[serde(default)]
    pub entrypoint: Vec<String>,
    /// 运行用户（重建容器时保留原配置）
    #[serde(default)]
    pub user: String,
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
    /// 显卡直通：HostConfig.DeviceRequests，等价 docker run --gpus all。
    /// 需要宿主有 NVIDIA GPU 且 WSL 内已装 NVIDIA Container Toolkit。
    #[serde(default)]
    pub gpus: bool,
    /// 容器标签（重建/克隆时保留原配置，如 compose 项目标签）。
    /// 为空时使用默认 wsldock.managed 标记。
    #[serde(default)]
    pub labels: std::collections::BTreeMap<String, String>,
}

/// 容器端口绑定（实际生效的映射，来自 NetworkSettings.Ports）
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct PortBinding {
    pub host_ip: String,
    pub host_port: String,
    pub container: String,
}

/// 容器挂载点
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct MountInfo {
    pub source: String,
    pub destination: String,
    pub rw: bool,
    pub kind: String,
}

/// 容器网络信息
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct NetInfo {
    pub name: String,
    pub ip: String,
    pub gateway: String,
    pub mac: String,
}

/// 容器详情（inspect 整理结果，同时携带克隆/编辑所需的规格字段）
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct ContainerDetail {
    pub id: String,
    pub name: String,
    pub image: String,
    pub image_id: String,
    pub state: String,
    pub status: String,
    pub created: i64,
    pub command: Vec<String>,
    pub entrypoint: Vec<String>,
    pub user: String,
    pub env: Vec<String>,
    pub tty: bool,
    pub restart_policy: String,
    pub privileged: bool,
    pub auto_remove: bool,
    pub network_mode: String,
    pub networks: Vec<NetInfo>,
    pub ports: Vec<PortBinding>,
    pub port_spec: Vec<PortMap>,
    pub mounts: Vec<MountInfo>,
    pub binds: Vec<String>,
    pub working_dir: String,
    pub labels: std::collections::BTreeMap<String, String>,
    pub gpu: bool,
}

/// 容器进程列表（top）
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct TopInfo {
    pub titles: Vec<String>,
    pub processes: Vec<Vec<String>>,
}

/// 镜像详情
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct ImageDetail {
    pub id: String,
    pub tags: Vec<String>,
    pub size: i64,
    pub created: i64,
    pub architecture: String,
    pub os: String,
    pub env: Vec<String>,
    pub cmd: Vec<String>,
    pub entrypoint: Vec<String>,
    pub working_dir: String,
    pub exposed_ports: Vec<String>,
    pub volumes: Vec<String>,
    pub labels: std::collections::BTreeMap<String, String>,
}

#[derive(Debug, Clone)]
pub struct DockerClient {
    base: String,
    timeout: Duration,
    /// 拉取镜像时的代理前缀模板（{image} 占位符），空表示不使用
    pub prefix_template: String,
    /// 按超时复用的 blocking Client。原实现每次调用新建 Client 并丢弃连接池，
    /// 而 2~3 秒 stats 轮询 + 15 秒健康检查会持续建连；Clone 共享同一 Arc 缓存。
    clients: std::sync::Arc<
        std::sync::Mutex<std::collections::HashMap<Duration, reqwest::blocking::Client>>,
    >,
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
            clients: std::sync::Arc::new(std::sync::Mutex::new(
                std::collections::HashMap::new(),
            )),
        }
    }

    pub fn with_prefix(mut self, template: &str) -> Self {
        self.prefix_template = template.to_string();
        self
    }

    fn http(&self) -> Result<reqwest::blocking::Client, String> {
        self.http_with_timeout(self.timeout)
    }

    /// 取指定超时的客户端（缓存复用连接池）。拉取镜像等长耗时操作不能用默认的 5 秒超时。
    fn http_with_timeout(&self, timeout: Duration) -> Result<reqwest::blocking::Client, String> {
        let mut cache = self
            .clients
            .lock()
            .map_err(|e| format!("客户端缓存锁失效: {}", e))?;
        if let Some(client) = cache.get(&timeout) {
            return Ok(client.clone());
        }
        let client = reqwest::blocking::Client::builder()
            .timeout(timeout)
            .build()
            .map_err(|e| e.to_string())?;
        cache.insert(timeout, client.clone());
        Ok(client)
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

    /// 获取引擎版本摘要（"29.1.3 (linux)" 形式），端点验证与展示用。
    pub fn version_text(&self) -> Result<String, String> {
        let client = self.http()?;
        let resp = client
            .get(self.url("/version"))
            .send()
            .map_err(|e| format!("{}", e))?;
        if !resp.status().is_success() {
            return Err(format!("引擎返回 {}", resp.status()));
        }
        let v = resp.json::<serde_json::Value>().map_err(|e| e.to_string())?;
        let ver = v.get("Version").and_then(|x| x.as_str()).unwrap_or("?");
        let os = v.get("Os").and_then(|x| x.as_str()).unwrap_or("?");
        Ok(format!("{} ({})", ver, os))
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
            .post(self.url(&format!("/containers/{}/{}", urlencode(id), action)))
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
        if spec.gpus {
            host_config.insert(
                "DeviceRequests".into(),
                serde_json::json!([{
                    "Driver": "",
                    "Count": -1,
                    "DeviceIDs": [],
                    "Capabilities": [["gpu"]],
                }]),
            );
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
        if !spec.entrypoint.is_empty() {
            body.insert("Entrypoint".into(), serde_json::json!(spec.entrypoint));
        }
        let user = spec.user.trim();
        if !user.is_empty() {
            body.insert("User".into(), serde_json::json!(user));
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
        // 保留原容器标签（重建/克隆），否则打上 wsldock.managed 标记
        let labels: serde_json::Map<String, serde_json::Value> = if spec.labels.is_empty() {
            let mut m = serde_json::Map::new();
            m.insert("wsldock.managed".to_string(), serde_json::json!("1"));
            m
        } else {
            spec.labels.iter().map(|(k, v)| (k.clone(), serde_json::json!(v))).collect()
        };
        body.insert("Labels".into(), serde_json::Value::Object(labels));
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
            .get(self.url(&format!("/containers/{}/json", urlencode(id))))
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
            .delete(self.url(&format!("/containers/{}{}", urlencode(id), q)))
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
            urlencode(id), tail, t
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

    /// 容器资源使用快照（stats 单次采样，参考 lazydocker/Arcane）。
    /// 返回 JSON：cpu_percent / mem_used / mem_limit / mem_percent / net_rx / net_tx / block_r / block_w
    pub fn container_stats(&self, id: &str) -> Result<serde_json::Value, String> {
        let client = self.http()?;
        let path = format!("/containers/{}/stats?stream=false&one-shot=true", urlencode(id));
        let resp = client
            .get(self.url(&path))
            .send()
            .map_err(|e| format!("获取容器统计失败: {}", e))?;
        if !resp.status().is_success() {
            return Err(format!("获取容器统计失败: {}", resp.status()));
        }
        let v: serde_json::Value = resp.json().map_err(|e| e.to_string())?;

        // CPU% = (cpu_delta / system_delta) * online_cpus * 100
        let cpu = v.get("cpu_stats").cloned().unwrap_or_default();
        let precpu = v.get("precpu_stats").cloned().unwrap_or_default();
        let total = cpu.pointer("/cpu_usage/total_usage").and_then(|x| x.as_u64()).unwrap_or(0);
        let pretotal = precpu.pointer("/cpu_usage/total_usage").and_then(|x| x.as_u64()).unwrap_or(0);
        let sys = cpu.get("system_cpu_usage").and_then(|x| x.as_u64()).unwrap_or(0);
        let presys = precpu.get("system_cpu_usage").and_then(|x| x.as_u64()).unwrap_or(0);
        let online = cpu.get("online_cpus").and_then(|x| x.as_f64()).unwrap_or(
            cpu.pointer("/cpu_usage/percpu_usage")
                .and_then(|x| x.as_array())
                .map(|a| a.len() as f64)
                .unwrap_or(1.0),
        );
        let cpu_delta = total.saturating_sub(pretotal) as f64;
        let sys_delta = sys.saturating_sub(presys) as f64;
        let cpu_percent = if sys_delta > 0.0 {
            (cpu_delta / sys_delta) * online * 100.0
        } else {
            0.0
        };

        let mem = v.get("memory_stats").cloned().unwrap_or_default();
        let usage = mem.get("usage").and_then(|x| x.as_u64()).unwrap_or(0);
        let cache = mem
            .pointer("/stats/cache")
            .or_else(|| mem.pointer("/stats/inactive_file"))
            .and_then(|x| x.as_u64())
            .unwrap_or(0);
        let mem_used = usage.saturating_sub(cache);
        let mem_limit = mem.get("limit").and_then(|x| x.as_u64()).unwrap_or(0);
        let mem_percent = if mem_limit > 0 {
            mem_used as f64 / mem_limit as f64 * 100.0
        } else {
            0.0
        };

        // 网络 IO（所有网卡求和）
        let (mut net_rx, mut net_tx) = (0u64, 0u64);
        if let Some(map) = v.pointer("/networks").and_then(|x| x.as_object()) {
            for iface in map.values() {
                net_rx += iface.get("rx_bytes").and_then(|x| x.as_u64()).unwrap_or(0);
                net_tx += iface.get("tx_bytes").and_then(|x| x.as_u64()).unwrap_or(0);
            }
        }
        // 块 IO（读/写字节求和）
        let (mut block_r, mut block_w) = (0u64, 0u64);
        if let Some(list) = v
            .pointer("/blkio_stats/io_service_bytes_recursive")
            .and_then(|x| x.as_array())
        {
            for e in list {
                let op = e.get("op").and_then(|x| x.as_str()).unwrap_or("");
                let val = e.get("value").and_then(|x| x.as_u64()).unwrap_or(0);
                match op.to_ascii_uppercase().as_str() {
                    "READ" | "R" => block_r += val,
                    "WRITE" | "W" => block_w += val,
                    _ => {}
                }
            }
        }

        Ok(serde_json::json!({
            "cpu_percent": (cpu_percent * 100.0).round() / 100.0,
            "mem_used": mem_used,
            "mem_limit": mem_limit,
            "mem_percent": (mem_percent * 100.0).round() / 100.0,
            "net_rx": net_rx,
            "net_tx": net_tx,
            "block_r": block_r,
            "block_w": block_w,
        }))
    }

    /// 清理未使用资源。kind: containers / images / volumes / networks。
    /// 返回清理条数与释放字节数。
    pub fn prune(&self, kind: &str) -> Result<(u64, u64), String> {
        let client = self.http_with_timeout(Duration::from_secs(120))?;
        let (path, body) = match kind {
            "containers" => ("/containers/prune", None),
            "images" => ("/images/prune", None),
            "networks" => ("/networks/prune", None),
            "volumes" => ("/volumes/prune", Some(serde_json::json!({}))),
            _ => return Err(format!("未知的清理类型: {}", kind)),
        };
        let mut req = client.post(self.url(path));
        if let Some(b) = &body {
            req = req.json(b);
        }
        let resp = req.send().map_err(|e| format!("清理失败: {}", e))?;
        let status = resp.status();
        let text = resp.text().map_err(|e| e.to_string())?;
        if !status.is_success() {
            return Err(extract_engine_error(&text));
        }
        let v: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
        let reclaimed = v.get("SpaceReclaimed").and_then(|x| x.as_u64()).unwrap_or(0);
        let deleted = match kind {
            "containers" => v.pointer("/ContainersDeleted").and_then(|x| x.as_array()).map(|a| a.len()).unwrap_or(0),
            "images" => v.pointer("/ImagesDeleted").and_then(|x| x.as_array()).map(|a| a.len()).unwrap_or(0),
            "volumes" => v.pointer("/VolumesDeleted").and_then(|x| x.as_array()).map(|a| a.len()).unwrap_or(0),
            "networks" => v.pointer("/NetworksDeleted").and_then(|x| x.as_array()).map(|a| a.len()).unwrap_or(0),
            _ => 0,
        } as u64;
        Ok((deleted, reclaimed))
    }

    /// 引擎磁盘占用概览（GET /system/df）。
    pub fn system_df(&self) -> Result<serde_json::Value, String> {
        let client = self.http_with_timeout(Duration::from_secs(60))?;
        let resp = client
            .get(self.url("/system/df"))
            .send()
            .map_err(|e| format!("获取磁盘占用失败: {}", e))?;
        if !resp.status().is_success() {
            return Err(format!("获取磁盘占用失败: {}", resp.status()));
        }
        let v: serde_json::Value = resp.json().map_err(|e| e.to_string())?;
        let images = v.get("Images").and_then(|x| x.as_array()).cloned().unwrap_or_default();
        let containers = v.get("Containers").and_then(|x| x.as_array()).cloned().unwrap_or_default();
        let volumes = v.get("Volumes").and_then(|x| x.as_array()).cloned().unwrap_or_default();
        let image_size: u64 = images
            .iter()
            .map(|i| i.get("Size").and_then(|x| x.as_u64()).unwrap_or(0))
            .sum();
        let volume_size: u64 = volumes
            .iter()
            .map(|vol| {
                vol.pointer("/UsageData/Size")
                    .and_then(|x| x.as_u64())
                    .unwrap_or(0)
            })
            .sum();
        Ok(serde_json::json!({
            "images": images.len(),
            "images_size": image_size,
            "containers": containers.len(),
            "volumes": volumes.len(),
            "volumes_size": volume_size,
            "active_containers": v.get("Containers")
                .and_then(|x| x.as_array())
                .map(|a| a.iter().filter(|c| c.get("State").and_then(|s| s.as_str()) == Some("running")).count())
                .unwrap_or(0),
        }))
    }

    /// 把容器当前文件系统提交为新镜像（docker commit）。
    pub fn commit_container(
        &self,
        id: &str,
        repo: &str,
        tag: &str,
        author: Option<&str>,
        message: Option<&str>,
    ) -> Result<String, String> {
        let client = self.http_with_timeout(Duration::from_secs(300))?;
        let mut q = format!("repo={}&tag={}", urlencode(repo), urlencode(tag));
        if let Some(a) = author.map(|s| s.trim()).filter(|s| !s.is_empty()) {
            q.push_str(&format!("&author={}", urlencode(a)));
        }
        if let Some(m) = message.map(|s| s.trim()).filter(|s| !s.is_empty()) {
            q.push_str(&format!("&comment={}", urlencode(m)));
        }
        let resp = client
            .post(self.url(&format!("/containers/{}/commit?{}", urlencode(id), q)))
            .send()
            .map_err(|e| format!("提交镜像失败: {}", e))?;
        let status = resp.status();
        let text = resp.text().map_err(|e| e.to_string())?;
        if !status.is_success() {
            return Err(extract_engine_error(&text));
        }
        serde_json::from_str::<serde_json::Value>(&text)
            .ok()
            .and_then(|v| v.get("Id").and_then(|x| x.as_str()).map(|s| s.to_string()))
            .ok_or_else(|| "引擎未返回镜像 Id".to_string())
    }

    /// 拉取镜像，返回逐行进度文本。
    ///
    /// 大镜像（1~2GB+ 的层）在国内网络/代理/镜像加速器下经常传到一半被截断
    /// （典型错误：`short read: expected ... bytes but got ...: unexpected EOF`）。
    /// 已下载的层由引擎按 digest 缓存，重试可以续传——所以对这类瞬断错误
    /// 自动重试最多 2 次，仍失败才报错并给出配置镜像代理的提示。
    pub fn pull_image(&self, image: &str) -> Result<Vec<String>, String> {
        const MAX_ATTEMPTS: u32 = 3;
        let mut lines: Vec<String> = Vec::new();
        let mut last_err = String::new();
        for attempt in 1..=MAX_ATTEMPTS {
            if attempt > 1 {
                lines.push(format!("⟳ 传输中断，自动重试（第 {} 次，已下载的层会复用）...", attempt - 1));
            }
            match self.pull_image_once(image) {
                Ok((mut out, daemon_err)) => {
                    lines.append(&mut out);
                    if let Some(e) = daemon_err {
                        last_err = e;
                        break;
                    }
                    return Ok(lines);
                }
                Err(e) => {
                    last_err = e;
                    lines.push(format!("✗ {}", last_err));
                    if attempt < MAX_ATTEMPTS && is_transient_pull_error(&last_err) {
                        std::thread::sleep(Duration::from_secs(2));
                        continue;
                    }
                    break;
                }
            }
        }
        if is_transient_pull_error(&last_err) {
            return Err(format!(
                "{}\n层下载在中途被截断（多为网络 / 代理 / 镜像加速器不稳定）。已自动重试 {} 次仍失败。\
                 已下载的层已缓存，直接重试即可续传；也可在「设置 → 镜像代理」配置加速前缀或 registry-mirrors 后再试。",
                last_err,
                MAX_ATTEMPTS - 1
            ));
        }
        Err(last_err)
    }

    /// 单次拉取尝试。返回（进度行，daemon 错误信息）；
    /// HTTP 请求本身失败时返回 Err。
    fn pull_image_once(&self, image: &str) -> Result<(Vec<String>, Option<String>), String> {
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
        let mut daemon_error: Option<String> = None;
        for line in body.lines() {
            if line.trim().is_empty() {
                continue;
            }
            if let Ok(p) = serde_json::from_str::<PullProgress>(line) {
                if !p.error.is_empty() {
                    // daemon 的错误事件行：记录并保留首个错误用于失败判定
                    lines.push(format!("错误: {}", p.error));
                    if daemon_error.is_none() {
                        daemon_error = Some(p.error);
                    }
                } else {
                    lines.push(p.status);
                }
            } else {
                lines.push(line.to_string());
            }
        }
        Ok((lines, daemon_error))
    }

    pub fn remove_image(&self, id: &str, force: bool) -> Result<(), String> {
        let client = self.http()?;
        let q = if force { "?force=1" } else { "" };
        let resp = client
            .delete(self.url(&format!("/images/{}{}", urlencode(id), q)))
            .send()
            .map_err(|e| format!("{}", e))?;
        if resp.status().is_success() {
            Ok(())
        } else {
            Err(format!("删除失败: {}", resp.text().unwrap_or_default()))
        }
    }

    // ==================== 容器详情 / 进程 / kill / 导出 / 克隆 ====================

    // ==================== 重命名 / 网络 / 卷 CRUD / 导入 / tag / push / build ====================

    /// 重命名容器（docker rename）。
    pub fn rename_container(&self, id: &str, new_name: &str) -> Result<(), String> {
        let client = self.http()?;
        let resp = client
            .post(self.url(&format!(
                "/containers/{}/rename?name={}",
                urlencode(id),
                urlencode(new_name.trim())
            )))
            .send()
            .map_err(|e| format!("{}", e))?;
        if resp.status().is_success() || resp.status().as_u16() == 204 {
            Ok(())
        } else {
            Err(extract_engine_error(&resp.text().unwrap_or_default()))
        }
    }

    /// 创建网络。
    pub fn create_network(&self, name: &str, driver: &str) -> Result<(), String> {
        let client = self.http()?;
        let resp = client
            .post(self.url("/networks/create"))
            .json(&serde_json::json!({
                "Name": name.trim(),
                "Driver": if driver.trim().is_empty() { "bridge" } else { driver.trim() },
            }))
            .send()
            .map_err(|e| format!("{}", e))?;
        if resp.status().is_success() {
            Ok(())
        } else {
            Err(extract_engine_error(&resp.text().unwrap_or_default()))
        }
    }

    /// 删除网络。
    pub fn remove_network(&self, id: &str) -> Result<(), String> {
        let client = self.http()?;
        let resp = client
            .delete(self.url(&format!("/networks/{}", urlencode(id))))
            .send()
            .map_err(|e| format!("{}", e))?;
        if resp.status().is_success() || resp.status().as_u16() == 404 {
            Ok(())
        } else {
            Err(extract_engine_error(&resp.text().unwrap_or_default()))
        }
    }

    /// 创建数据卷。
    pub fn create_volume(&self, name: &str) -> Result<(), String> {
        let client = self.http()?;
        let resp = client
            .post(self.url("/volumes/create"))
            .json(&serde_json::json!({ "Name": name.trim() }))
            .send()
            .map_err(|e| format!("{}", e))?;
        if resp.status().is_success() {
            Ok(())
        } else {
            Err(extract_engine_error(&resp.text().unwrap_or_default()))
        }
    }

    /// 删除数据卷。
    pub fn remove_volume(&self, name: &str) -> Result<(), String> {
        let client = self.http()?;
        let resp = client
            .delete(self.url(&format!("/volumes/{}", urlencode(name))))
            .send()
            .map_err(|e| format!("{}", e))?;
        if resp.status().is_success() || resp.status().as_u16() == 404 {
            Ok(())
        } else {
            Err(extract_engine_error(&resp.text().unwrap_or_default()))
        }
    }

    /// 导入镜像 tar（docker load）。返回逐行进度文本。
    pub fn load_image(&self, path: &str) -> Result<Vec<String>, String> {
        let client = self.http_with_timeout(Duration::from_secs(900))?;
        let bytes = std::fs::read(path).map_err(|e| format!("读取 {} 失败: {}", path, e))?;
        let resp = client
            .post(self.url("/images/load?quiet=0"))
            .header("Content-Type", "application/x-tar")
            .body(bytes)
            .send()
            .map_err(|e| format!("上传失败: {}", e))?;
        let status = resp.status();
        let text = resp.text().map_err(|e| e.to_string())?;
        if !status.is_success() {
            return Err(extract_engine_error(&text));
        }
        let mut lines = Vec::new();
        for line in text.lines() {
            if line.trim().is_empty() {
                continue;
            }
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(line) {
                if let Some(s) = v.get("stream").and_then(|x| x.as_str()) {
                    lines.push(s.trim().to_string());
                }
            } else {
                lines.push(line.to_string());
            }
        }
        Ok(lines)
    }

    /// 给已有镜像打新标签（docker tag）。
    pub fn tag_image(&self, source: &str, repo: &str, tag: &str) -> Result<(), String> {
        let client = self.http()?;
        let resp = client
            .post(self.url(&format!(
                "/images/{}/tag?repo={}&tag={}",
                urlencode(source),
                urlencode(repo.trim()),
                urlencode(tag.trim())
            )))
            .send()
            .map_err(|e| format!("{}", e))?;
        if resp.status().is_success() {
            Ok(())
        } else {
            Err(extract_engine_error(&resp.text().unwrap_or_default()))
        }
    }

    /// 推送镜像（docker push）。username/password 可为空（匿名/已登录 registry）。
    /// 逐行回调进度。
    pub fn push_image<F>(
        &self,
        repo: &str,
        tag: &str,
        username: Option<&str>,
        password: Option<&str>,
        mut on_line: F,
    ) -> Result<(), String>
    where
        F: FnMut(&str),
    {
        let client = self.http_with_timeout(Duration::from_secs(3600))?;
        let name = repo.trim();
        let resp = client
            .post(self.url(&format!(
                "/images/{}/push?tag={}",
                urlencode(name),
                urlencode(tag.trim())
            )))
            .header("X-Registry-Auth", registry_auth_header(username, password))
            .send()
            .map_err(|e| format!("推送失败: {}", e))?;
        let status = resp.status();
        let text = resp.text().map_err(|e| e.to_string())?;
        if !status.is_success() {
            return Err(extract_engine_error(&text));
        }
        parse_stream_lines(&text, &mut on_line)
    }

    /// 构建镜像（docker build）。`context_dir` 为 Windows 目录，会打包为 tar 上下文上传。
    /// 逐行回调进度。
    pub fn build_image<F>(
        &self,
        context_dir: &str,
        dockerfile: &str,
        repo: &str,
        tag: &str,
        mut on_line: F,
    ) -> Result<(), String>
    where
        F: FnMut(&str),
    {
        let client = self.http_with_timeout(Duration::from_secs(3600))?;
        let tar_bytes = tar_directory(context_dir).map_err(|e| format!("打包构建上下文失败: {}", e))?;
        let df_name = if dockerfile.trim().is_empty() { "Dockerfile" } else { dockerfile.trim() };
        let path = format!(
            "/build?dockerfile={}&t={}&rm=1&forcerm=1",
            urlencode(df_name),
            urlencode(&format!("{}:{}", repo.trim(), tag.trim()))
        );
        let resp = client
            .post(self.url(&path))
            .header("Content-Type", "application/x-tar")
            .body(tar_bytes)
            .send()
            .map_err(|e| format!("构建请求失败: {}", e))?;
        let status = resp.status();
        let text = resp.text().map_err(|e| e.to_string())?;
        if !status.is_success() {
            return Err(extract_engine_error(&text));
        }
        // 构建输出里若有 error 字段则整体失败
        let mut build_err = String::new();
        {
            let mut collect = |line: &str| {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(line) {
                    if let Some(e) = v.get("error").and_then(|x| x.as_str()) {
                        if build_err.is_empty() {
                            build_err = e.to_string();
                        }
                    }
                }
                on_line(line);
            };
            parse_stream_lines(&text, &mut collect)?;
        }
        if !build_err.is_empty() {
            return Err(build_err);
        }
        Ok(())
    }

    /// 容器详情（GET /containers/{id}/json 的结构化整理）。
    pub fn inspect_container(&self, id: &str) -> Result<ContainerDetail, String> {
        let client = self.http()?;
        let resp = client
            .get(self.url(&format!("/containers/{}/json", urlencode(id))))
            .send()
            .map_err(|e| format!("{}", e))?;
        if !resp.status().is_success() {
            return Err(format!("引擎返回 {}: {}", resp.status(), resp.text().unwrap_or_default()));
        }
        let v: serde_json::Value = resp.json().map_err(|e| e.to_string())?;
        Ok(parse_container_detail(&v))
    }

    /// 容器内进程列表（GET /containers/{id}/top）。
    pub fn container_top(&self, id: &str) -> Result<TopInfo, String> {
        let client = self.http()?;
        let resp = client
            .get(self.url(&format!("/containers/{}/top?ps_args=aux", urlencode(id))))
            .send()
            .map_err(|e| format!("{}", e))?;
        if !resp.status().is_success() {
            return Err(format!("引擎返回 {}: {}", resp.status(), resp.text().unwrap_or_default()));
        }
        let v: serde_json::Value = resp.json().map_err(|e| e.to_string())?;
        let titles: Vec<String> = v
            .get("Titles")
            .and_then(|x| x.as_array())
            .map(|a| a.iter().filter_map(|s| s.as_str().map(String::from)).collect())
            .unwrap_or_default();
        let processes: Vec<Vec<String>> = v
            .get("Processes")
            .and_then(|x| x.as_array())
            .map(|rows| {
                rows.iter()
                    .map(|r| {
                        r.as_array()
                            .map(|c| c.iter().filter_map(|s| s.as_str().map(String::from)).collect())
                            .unwrap_or_default()
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(TopInfo { titles, processes })
    }

    /// 强制关闭（SIGKILL，不等待优雅退出）。
    pub fn kill_container(&self, id: &str) -> Result<(), String> {
        let client = self.http()?;
        let resp = client
            .post(self.url(&format!("/containers/{}/kill", urlencode(id))))
            .send()
            .map_err(|e| format!("{}", e))?;
        if resp.status().is_success() || resp.status().as_u16() == 304 {
            Ok(())
        } else {
            Err(format!("强制关闭失败: {}", resp.text().unwrap_or_default()))
        }
    }

    /// 导出容器文件系统为 tar（docker export）。返回写入字节数。
    pub fn export_container(&self, id: &str, path: &str) -> Result<u64, String> {
        let client = self.http_with_timeout(Duration::from_secs(600))?;
        let resp = client
            .get(self.url(&format!("/containers/{}/export", urlencode(id))))
            .send()
            .map_err(|e| format!("{}", e))?;
        if !resp.status().is_success() {
            return Err(format!("导出失败 {}: {}", resp.status(), resp.text().unwrap_or_default()));
        }
        write_stream(resp, path)
    }

    /// 导出镜像为 tar（docker save）。`name` 可以是 repo:tag 或镜像 ID。返回写入字节数。
    pub fn export_image(&self, name: &str, path: &str) -> Result<u64, String> {
        let client = self.http_with_timeout(Duration::from_secs(600))?;
        let resp = client
            .get(self.url(&format!("/images/{}/get", urlencode(name))))
            .send()
            .map_err(|e| format!("{}", e))?;
        if !resp.status().is_success() {
            return Err(format!("导出失败 {}: {}", resp.status(), resp.text().unwrap_or_default()));
        }
        write_stream(resp, path)
    }

    /// 克隆容器：读取原容器配置 → 以新名字重建。返回 (新 ID, 新名字)。
    pub fn clone_container(&self, id: &str, new_name: &str, start: bool) -> Result<(String, String), String> {
        let d = self.inspect_container(id)?;
        let spec = RunSpec {
            image: d.image.clone(),
            name: new_name.trim().to_string(),
            cmd: if d.command.is_empty() { vec![] } else { d.command.clone() },
            entrypoint: d.entrypoint.clone(),
            user: d.user.clone(),
            env: d.env.clone(),
            binds: d.binds.clone(),
            ports: d.port_spec.clone(),
            restart_policy: d.restart_policy.clone(),
            working_dir: d.working_dir.clone(),
            network: if d.network_mode == "default" { String::new() } else { d.network_mode.clone() },
            auto_remove: d.auto_remove,
            privileged: d.privileged,
            tty: d.tty,
            gpus: d.gpu,
            labels: d.labels.clone(),
        };
        self.create_container(&spec, start)
    }

    /// 重建容器（镜像更新用，参考 Arcane）：停止并移除旧容器，按原配置（含
    /// entrypoint/user/端口/挂载/重启策略/GPU）创建同名新容器，恢复原运行状态。
    /// 返回 (新 ID, 容器名)。
    pub fn recreate_container(&self, id: &str) -> Result<(String, String), String> {
        self.recreate_container_with(id, None)
    }

    /// 同上，但允许换镜像：升级到新版本 tag 时传入 `repo:new_tag`，
    /// 容器配置不变、镜像替换为新 tag。
    pub fn recreate_container_with(&self, id: &str, image_override: Option<&str>) -> Result<(String, String), String> {
        let d = self.inspect_container(id)?;
        let was_running = d.state == "running";
        let image = image_override
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| d.image.clone());
        let spec = RunSpec {
            image,
            name: d.name.clone(),
            cmd: d.command.clone(),
            entrypoint: d.entrypoint.clone(),
            user: d.user.clone(),
            env: d.env.clone(),
            binds: d.binds.clone(),
            ports: d.port_spec.clone(),
            restart_policy: if d.restart_policy == "no" { String::new() } else { d.restart_policy.clone() },
            working_dir: d.working_dir.clone(),
            network: if d.network_mode == "default" { String::new() } else { d.network_mode.clone() },
            auto_remove: d.auto_remove,
            privileged: d.privileged,
            tty: d.tty,
            gpus: d.gpu,
            labels: d.labels.clone(),
        };
        if was_running {
            let _ = self.stop_container(id);
        }
        // auto_remove 容器停止后会被引擎自动删除；普通容器普通删除，失败再强删
        if self.remove_container(id, false).is_err() {
            let _ = self.remove_container(id, true);
        }
        self.create_container(&spec, was_running)
    }

    /// 检测镜像是否有新版本（参考 Arcane 的更新检测）：
    /// ① 同 tag digest 对比——registry 上该 tag 的 manifest digest 是否与本地 RepoDigests 一致（latest 标签走这里）；
    /// ② 版本号比较——tag 是语义化版本（如 7.2.4）时，列出 registry 上全部 tag，
    ///    找出比本地更新的最高稳定版本（如 7.4.1），一并提示「新版本可用」。
    /// 支持 Docker Hub 与任意标准 Registry v2（ghcr.io / quay.io / 自建 registry 等，
    /// 匿名 token 自动获取）。检测在 Windows 宿主侧发起网络请求，默认走系统代理环境变量。
    pub fn check_image_update(&self, image: &str) -> Result<serde_json::Value, String> {
        let image = image.trim().trim_start_matches('!').trim();
        if image.is_empty() {
            return Err("镜像名为空".to_string());
        }
        // 去掉 @digest 部分，拆 tag
        let base = image.split('@').next().unwrap_or(image);
        let (repo, tag) = split_image_ref(base);
        let tag = if tag.is_empty() || tag == "latest" { "latest".to_string() } else { tag };

        // 拆 registry：首段含 '.' 或 ':' 视为显式 registry 地址
        let (host, path) = match repo.split_once('/') {
            Some((first, rest)) if first.contains('.') || first.contains(':') => (first.to_string(), rest.to_string()),
            _ => (String::new(), repo.clone()),
        };

        let cli = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(20))
            .build()
            .map_err(|e| e.to_string())?;

        // (本地 tag 的远程 digest, 远程最后更新时间, registry 上全部 tag 名)
        let (remote_digest, remote_updated, all_tags) = if host.is_empty() {
            hub_tags_query(&cli, &path, &tag)?
        } else {
            registry_v2_tags_query(&cli, &host, &path, &tag)?
        };
        if remote_digest.is_empty() {
            return Err(format!("registry 上不存在 tag「{}」（检查镜像名/标签拼写）", tag));
        }

        // 本地 RepoDigests：/images/{repo:tag}/json（与 inspect_image 一致做 URL 编码）
        let client = self.http()?;
        let resp = client
            .get(self.url(&format!("/images/{}/json", urlencode(base))))
            .send()
            .map_err(|e| e.to_string())?;
        if !resp.status().is_success() {
            return Err(format!("读取本地镜像信息失败: {}", resp.status()));
        }
        let v: serde_json::Value = resp.json().map_err(|e| e.to_string())?;
        let local_digests: Vec<String> = v
            .get("RepoDigests")
            .and_then(|x| x.as_array())
            .map(|a| a.iter().filter_map(|s| s.as_str().map(String::from)).collect())
            .unwrap_or_default();
        if local_digests.is_empty() {
            return Err("本地镜像没有 registry digest（本地构建/导入的镜像无法检测更新）".to_string());
        }

        // ① 同 tag digest 对比（latest 镜像的更新判定全靠它）
        let same_tag_outdated = !local_digests
            .iter()
            .any(|d| d.split('@').nth(1).map(|dg| dg == remote_digest).unwrap_or(false));

        // ② 版本号比较：本地 tag 是纯语义化版本时，在全部 tag 里找更高的最高版本
        let local_ver = parse_version_tag(&tag);
        let mut newer_tag: Option<String> = None;
        if let Some(lv) = local_ver {
            for n in &all_tags {
                if let Some(v) = parse_version_tag(n) {
                    if version_gt(v, lv) && newer_tag.as_ref().map(|t| parse_version_tag(t).map(|tv| version_gt(v, tv)).unwrap_or(false)).unwrap_or(true) {
                        newer_tag = Some(n.clone());
                    }
                }
            }
        }

        let has_update = same_tag_outdated || newer_tag.is_some();
        let update_kind = if newer_tag.is_some() {
            "newer_version"
        } else if same_tag_outdated {
            "same_tag"
        } else {
            "none"
        };
        let remote_short = remote_digest.trim_start_matches("sha256:").chars().take(12).collect::<String>();
        Ok(serde_json::json!({
            "image": image,
            "tag": tag,
            "remote_digest": remote_digest,
            "remote_digest_short": remote_short,
            "remote_last_updated": remote_updated,
            "local_digests": local_digests,
            "has_update": has_update,
            "update_kind": update_kind,
            "newer_tag": newer_tag,
        }))
    }

    /// 用 aquasec/trivy 容器扫描本地镜像漏洞（参考 Arcane 的 Trivy 集成）：
    /// 首次使用自动拉取 trivy 镜像，扫描在容器内完成（挂载 docker.sock），免宿主安装。
    /// 首次扫描 trivy 需联网下载漏洞库（ghcr.io），可能耗时数分钟。
    pub fn image_scan_vulnerabilities(&self, image: &str) -> Result<serde_json::Value, String> {
        self.image_scan_vulnerabilities_with(image, "aquasec/trivy:latest", &[])
    }

    /// 与上面相同，但允许指定 trivy 镜像（可用国内加速后的镜像名）与额外 trivy 参数
    /// （如 --db-repository 指向可访问的漏洞库源）。
    /// 调用方应先确保该镜像已在本地，否则 pull_image 会阻塞最长 15 分钟。
    pub fn image_scan_vulnerabilities_with(&self, image: &str, trivy_image: &str, extra_args: &[String]) -> Result<serde_json::Value, String> {
        let image = image.trim().to_string();
        if image.is_empty() {
            return Err("镜像名为空".to_string());
        }
        let trivy = trivy_image.trim();
        if trivy.is_empty() {
            return Err("trivy 镜像名为空".to_string());
        }
        let client = self.http_with_timeout(Duration::from_secs(1800))?;

        // 1) 确保 trivy 镜像存在（pull_image 自带 15 分钟超时与代理前缀）
        let probe = client
            .get(self.url(&format!("/images/{}/json", trivy)))
            .send()
            .map_err(|e| e.to_string())?;
        if !probe.status().is_success() {
            self.pull_image(trivy)?;
        }

        // 2) 创建一次性扫描容器
        let mut cmd: Vec<String> = vec!["image", "--format", "json", "--quiet", "--timeout", "30m"]
            .into_iter().map(String::from).collect();
        cmd.extend(extra_args.iter().cloned());
        cmd.push(image.clone());
        let body = serde_json::json!({
            "Image": trivy,
            "Cmd": cmd,
            "HostConfig": {
                "AutoRemove": false,
                "Binds": ["/var/run/docker.sock:/var/run/docker.sock"],
            },
            "Labels": { "wsldock.managed": "1" },
        });
        let resp = client
            .post(self.url("/containers/create?name=wsldock-trivy-scan"))
            .json(&body)
            .send()
            .map_err(|e| format!("创建扫描容器失败: {}", e))?;
        let status = resp.status();
        let text = resp.text().map_err(|e| e.to_string())?;
        if !status.is_success() {
            return Err(extract_engine_error(&text));
        }
        let cid = serde_json::from_str::<serde_json::Value>(&text)
            .ok()
            .and_then(|v| v.get("Id").and_then(|x| x.as_str()).map(String::from))
            .ok_or_else(|| "引擎未返回扫描容器 ID".to_string())?;

        // 3) 启动并等待结束（wait 阻塞到容器退出，client 超时 30 分钟）
        client
            .post(self.url(&format!("/containers/{}/start", urlencode(&cid))))
            .send()
            .map_err(|e| format!("启动扫描容器失败: {}", e))?;
        let wait = client
            .post(self.url(&format!("/containers/{}/wait", urlencode(&cid))))
            .send()
            .map_err(|e| format!("等待扫描完成失败: {}", e))?;
        let code = wait
            .json::<serde_json::Value>()
            .ok()
            .and_then(|v| v.get("StatusCode").and_then(|x| x.as_i64()))
            .unwrap_or(0);

        // 4) 读取输出并清理扫描容器
        let resp = client
            .get(self.url(&format!(
                "/containers/{}/logs?stdout=1&stderr=1&tail=-1",
                urlencode(&cid)
            )))
            .send()
            .map_err(|e| e.to_string())?;
        let bytes = resp.bytes().map_err(|e| e.to_string())?;
        let output = clean_docker_log(&bytes);
        let _ = client
            .delete(self.url(&format!("/containers/{}?force=1", urlencode(&cid))))
            .send();

        if code != 0 && output.trim().is_empty() {
            return Err(format!("trivy 退出码 {}，未产生输出", code));
        }

        // 5) 解析结果：Results[].Vulnerabilities 按严重级别计数，明细截断到 200 条
        let v: serde_json::Value = serde_json::from_str(output.trim()).map_err(|e| {
            // trivy 失败时输出的是 FATAL 日志而非 JSON，必须把原始输出带出来，
            // 否则只报 "trailing characters"，AI/用户看不到漏洞库下载失败等真实原因。
            let head: String = output.trim().chars().take(600).collect();
            format!("解析 trivy 输出失败: {}。trivy 原始输出：{}", e, head)
        })?;
        let mut counts = std::collections::BTreeMap::<String, u64>::new();
        let mut total = 0u64;
        let mut vulns: Vec<serde_json::Value> = Vec::new();
        if let Some(results) = v.get("Results").and_then(|x| x.as_array()) {
            for r in results {
                let target = r.get("Target").and_then(|x| x.as_str()).unwrap_or("").to_string();
                if let Some(list) = r.get("Vulnerabilities").and_then(|x| x.as_array()) {
                    for vuln in list {
                        let sev = vuln.get("Severity").and_then(|x| x.as_str()).unwrap_or("UNKNOWN").to_string();
                        *counts.entry(sev).or_insert(0) += 1;
                        total += 1;
                        if vulns.len() < 200 {
                            let mut item = vuln.clone();
                            item["Target"] = serde_json::Value::String(target.clone());
                            vulns.push(item);
                        }
                    }
                }
                // 配置错误（misconfig）也计入提示
                if let Some(list) = r.get("Misconfigurations").and_then(|x| x.as_array()) {
                    *counts.entry("MISCONFIG".to_string()).or_insert(0) += list.len() as u64;
                }
            }
        }
        Ok(serde_json::json!({
            "image": image,
            "total": total,
            "counts": counts,
            "vulns": vulns,
            "exit_code": code,
        }))
    }

    /// 列出容器内目录条目（exec ls -la，参考 Portainer 文件浏览）。
    pub fn container_fs_list(&self, id: &str, path: &str) -> Result<Vec<FsEntry>, String> {
        let out = self.exec_in_container(
            id,
            vec!["ls".into(), "-la".into(), path.into()],
            None,
            None,
        )?;
        Ok(parse_ls_la(&out))
    }

    /// 下载容器内单个文件（GET /containers/{id}/archive → ustar 解包取第一个普通文件）。
    pub fn container_fs_read(&self, id: &str, path: &str) -> Result<Vec<u8>, String> {
        let client = self.http_with_timeout(Duration::from_secs(300))?;
        let resp = client
            .get(self.url(&format!(
                "/containers/{}/archive?path={}",
                urlencode(id),
                urlencode(path)
            )))
            .send()
            .map_err(|e| format!("读取文件失败: {}", e))?;
        let status = resp.status();
        let bytes = resp.bytes().map_err(|e| e.to_string())?;
        if !status.is_success() {
            return Err(format!(
                "引擎返回 {}：{}",
                status,
                extract_engine_error(&String::from_utf8_lossy(&bytes))
            ));
        }
        tar_first_regular_file(&bytes)
    }

    /// 上传本地文件到容器目录（单文件打包 tar → PUT /containers/{id}/archive）。
    /// filename 为 tar 内条目名，仅取文件名部分，防止路径穿越。
    pub fn container_fs_write(&self, id: &str, dir: &str, filename: &str, data: &[u8]) -> Result<(), String> {
        let client = self.http_with_timeout(Duration::from_secs(300))?;
        let safe_name = filename
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(filename)
            .trim()
            .to_string();
        if safe_name.is_empty() || safe_name == "." || safe_name == ".." {
            return Err("文件名不合法".to_string());
        }
        let mut tar = Vec::with_capacity(data.len() + 2048);
        write_tar_entry(&mut tar, &safe_name, data, false);
        tar.extend_from_slice(&[0u8; 1024]);
        let resp = client
            .put(self.url(&format!(
                "/containers/{}/archive?path={}",
                urlencode(id),
                urlencode(dir)
            )))
            .header("Content-Type", "application/x-tar")
            .body(tar)
            .send()
            .map_err(|e| format!("上传失败: {}", e))?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().unwrap_or_default();
            return Err(format!("引擎返回 {}: {}", status, extract_engine_error(&text)));
        }
        Ok(())
    }

    /// 删除容器内文件/目录（exec rm -rf，前端需二次确认）。
    pub fn container_fs_delete(&self, id: &str, path: &str) -> Result<(), String> {
        let out = self.exec_in_container(
            id,
            vec!["rm".into(), "-rf".into(), path.into()],
            None,
            None,
        )?;
        if out.contains("退出码") && !out.contains("[退出码 0]") {
            return Err(format!("删除失败：{}", out.trim()));
        }
        Ok(())
    }

    /// 镜像详情（GET /images/{name}/json）。
    pub fn inspect_image(&self, name: &str) -> Result<ImageDetail, String> {
        let client = self.http()?;
        let resp = client
            .get(self.url(&format!("/images/{}/json", urlencode(name))))
            .send()
            .map_err(|e| format!("{}", e))?;
        if !resp.status().is_success() {
            return Err(format!("引擎返回 {}: {}", resp.status(), resp.text().unwrap_or_default()));
        }
        let v: serde_json::Value = resp.json().map_err(|e| e.to_string())?;
        let cfg = v.get("Config").cloned().unwrap_or_default();
        let str_vec = |key: &str| -> Vec<String> {
            cfg.get(key)
                .and_then(|x| x.as_array())
                .map(|a| a.iter().filter_map(|s| s.as_str().map(String::from)).collect())
                .unwrap_or_default()
        };
        Ok(ImageDetail {
            id: v.get("Id").and_then(|x| x.as_str()).unwrap_or_default().to_string(),
            tags: v
                .get("RepoTags")
                .and_then(|x| x.as_array())
                .map(|a| a.iter().filter_map(|s| s.as_str().map(String::from)).collect())
                .unwrap_or_default(),
            size: v.get("Size").and_then(|x| x.as_i64()).unwrap_or(0),
            created: parse_docker_time(v.get("Created")),
            architecture: v.get("Architecture").and_then(|x| x.as_str()).unwrap_or("").to_string(),
            os: v.get("Os").and_then(|x| x.as_str()).unwrap_or("").to_string(),
            env: str_vec("Env"),
            cmd: str_vec("Cmd"),
            entrypoint: str_vec("Entrypoint"),
            working_dir: cfg.get("WorkingDir").and_then(|x| x.as_str()).unwrap_or("").to_string(),
            exposed_ports: cfg
                .get("ExposedPorts")
                .and_then(|x| x.as_object())
                .map(|m| m.keys().cloned().collect())
                .unwrap_or_default(),
            volumes: cfg
                .get("Volumes")
                .and_then(|x| x.as_object())
                .map(|m| m.keys().cloned().collect())
                .unwrap_or_default(),
            labels: cfg
                .get("Labels")
                .and_then(|x| x.as_object())
                .map(|m| {
                    m.iter()
                        .filter_map(|(k, val)| val.as_str().map(|s| (k.clone(), s.to_string())))
                        .collect()
                })
                .unwrap_or_default(),
        })
    }
}

/// 导出流写入本地文件。
fn write_stream(mut resp: reqwest::blocking::Response, path: &str) -> Result<u64, String> {
    let mut file = std::fs::File::create(path)
        .map_err(|e| format!("无法创建文件 {}: {}", path, e))?;
    let n = resp
        .copy_to(&mut file)
        .map_err(|e| format!("写入失败: {}", e))?;
    Ok(n)
}

/// Docker 返回的时间可能是 "2024-01-01T00:00:00.000000000Z" 字符串或秒数
fn parse_docker_time(v: Option<&serde_json::Value>) -> i64 {
    match v {
        Some(serde_json::Value::Number(n)) => n.as_i64().unwrap_or(0),
        Some(serde_json::Value::String(s)) => {
            // 只取秒级精度，避免纳秒解析失败
            let trimmed = &s[..s.len().min(19)];
            chrono_like_parse(trimmed).unwrap_or(0)
        }
        _ => 0,
    }
}

/// 手动解析 "YYYY-MM-DDTHH:MM:SS" 为 Unix 秒（避免引入 chrono）
fn chrono_like_parse(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() < 19 {
        return None;
    }
    let num = |r: std::ops::Range<usize>| s.get(r)?.parse::<i64>().ok();
    let year = num(0..4)?;
    let month = num(5..7)?;
    let day = num(8..10)?;
    let hour = num(11..13)?;
    let min = num(14..16)?;
    let sec = num(17..19)?;
    // 简化的 civil date -> days 算法（Howard Hinnant）
    let days = {
        let y = if month <= 2 { year - 1 } else { year };
        let era = if y >= 0 { y } else { y - 399 } / 400;
        let yoe = y - era * 400;
        let m = month as i64;
        let d = day as i64;
        let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146097 + doe - 719468
    };
    Some(days * 86400 + hour * 3600 + min * 60 + sec)
}

fn parse_container_detail(v: &serde_json::Value) -> ContainerDetail {
    let cfg = v.get("Config").cloned().unwrap_or_default();
    let host = v.get("HostConfig").cloned().unwrap_or_default();
    let ns = v.get("NetworkSettings").cloned().unwrap_or_default();
    let state = v.get("State").cloned().unwrap_or_default();

    let str_val = |obj: &serde_json::Value, key: &str| -> String {
        obj.get(key).and_then(|x| x.as_str()).unwrap_or_default().to_string()
    };
    let str_vec = |obj: &serde_json::Value, key: &str| -> Vec<String> {
        obj.get(key)
            .and_then(|x| x.as_array())
            .map(|a| a.iter().filter_map(|s| s.as_str().map(String::from)).collect())
            .unwrap_or_default()
    };
    let bool_val = |obj: &serde_json::Value, key: &str| -> bool {
        obj.get(key).and_then(|x| x.as_bool()).unwrap_or(false)
    };

    // 端口（实际绑定）：NetworkSettings.Ports
    let mut ports = Vec::new();
    if let Some(m) = ns.get("Ports").and_then(|x| x.as_object()) {
        for (key, binds) in m {
            if let Some(arr) = binds.as_array() {
                for b in arr {
                    ports.push(PortBinding {
                        host_ip: str_val(b, "HostIp"),
                        host_port: str_val(b, "HostPort"),
                        container: key.clone(),
                    });
                }
            }
        }
    }

    // 端口规格（HostConfig.PortBindings）——克隆/编辑用
    let mut port_spec = Vec::new();
    if let Some(m) = host.get("PortBindings").and_then(|x| x.as_object()) {
        for (key, binds) in m {
            if let Some(arr) = binds.as_array() {
                for b in arr {
                    port_spec.push(PortMap {
                        host: str_val(b, "HostPort"),
                        container: key.clone(),
                    });
                }
            }
        }
    }

    // 挂载
    let mounts = v
        .get("Mounts")
        .and_then(|x| x.as_array())
        .map(|arr| {
            arr.iter()
                .map(|m| MountInfo {
                    source: str_val(m, "Source"),
                    destination: str_val(m, "Destination"),
                    rw: bool_val(m, "RW"),
                    kind: str_val(m, "Type"),
                })
                .collect()
        })
        .unwrap_or_default();

    // 网络列表
    let networks = ns
        .get("Networks")
        .and_then(|x| x.as_object())
        .map(|m| {
            m.iter()
                .map(|(name, n)| NetInfo {
                    name: name.clone(),
                    ip: str_val(n, "IPAddress"),
                    gateway: str_val(n, "Gateway"),
                    mac: str_val(n, "MacAddress"),
                })
                .collect()
        })
        .unwrap_or_default();

    let gpu = host
        .get("DeviceRequests")
        .and_then(|x| x.as_array())
        .map(|arr| {
            arr.iter().any(|r| {
                r.get("Capabilities")
                    .and_then(|x| x.as_array())
                    .map(|caps| {
                        caps.iter()
                            .any(|c| c.as_array().map(|cc| cc.iter().any(|s| s.as_str() == Some("gpu"))).unwrap_or(false))
                    })
                    .unwrap_or(false)
            })
        })
        .unwrap_or(false);

    ContainerDetail {
        id: str_val(v, "Id"),
        name: str_val(v, "Name").trim_start_matches('/').to_string(),
        image: str_val(&cfg, "Image"),
        image_id: str_val(v, "Image"),
        state: str_val(&state, "Status"),
        status: v
            .get("State")
            .map(|s| {
                let status = str_val(s, "Status");
                if status == "running" {
                    format!("运行中，自 {}", s.get("StartedAt").and_then(|x| x.as_str()).unwrap_or("").get(..19).unwrap_or("").replace('T', " "))
                } else if status == "exited" {
                    format!("已退出 (code {})", s.get("ExitCode").and_then(|x| x.as_i64()).unwrap_or(0))
                } else {
                    status.clone()
                }
            })
            .unwrap_or_default(),
        created: parse_docker_time(v.get("Created")),
        command: str_vec(&cfg, "Cmd"),
        entrypoint: str_vec(&cfg, "Entrypoint"),
        user: str_val(&cfg, "User"),
        env: str_vec(&cfg, "Env"),
        tty: bool_val(&cfg, "Tty"),
        restart_policy: host
            .get("RestartPolicy")
            .and_then(|x| x.get("Name"))
            .and_then(|x| x.as_str())
            .unwrap_or("no")
            .to_string(),
        privileged: bool_val(&host, "Privileged"),
        auto_remove: bool_val(&host, "AutoRemove"),
        network_mode: str_val(&host, "NetworkMode"),
        networks,
        ports,
        port_spec,
        mounts,
        binds: str_vec(&host, "Binds"),
        working_dir: str_val(&cfg, "WorkingDir"),
        labels: cfg
            .get("Labels")
            .and_then(|x| x.as_object())
            .map(|m| {
                m.iter()
                    .filter_map(|(k, val)| val.as_str().map(|s| (k.clone(), s.to_string())))
                    .collect()
            })
            .unwrap_or_default(),
        gpu,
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

/// Registry v2 manifest 请求可接受的媒体类型（index/list/manifest 全带上）
const MANIFEST_ACCEPT: &str = "application/vnd.oci.image.index.v1+json, application/vnd.docker.distribution.manifest.list.v2+json, application/vnd.oci.image.manifest.v1+json, application/vnd.docker.distribution.manifest.v2+json";

/// Docker Hub tags 查询（hub.docker.com v2 API，匿名免鉴权）。
/// 一次列表请求同时拿到：本地 tag 的 digest、last_updated、全部 tag 名
/// （版本号比较用）。列表页不包含本地 tag 时（tag 太多被分页挤掉）回退单 tag 端点。
fn hub_tags_query(
    cli: &reqwest::blocking::Client,
    repo: &str,
    tag: &str,
) -> Result<(String, String, Vec<String>), String> {
    let hub_repo = if repo.contains('/') { repo.to_string() } else { format!("library/{}", repo) };
    let url = format!("https://hub.docker.com/v2/repositories/{}/tags?page_size=100", hub_repo);
    let resp = cli
        .get(&url)
        .send()
        .map_err(|e| format!("连接 Docker Hub 失败（可能被墙，可配置系统代理后重试）：{}", e))?;
    if !resp.status().is_success() {
        return Err(format!("Docker Hub 返回 {}（检查仓库是否存在）", resp.status()));
    }
    let v: serde_json::Value = resp.json().map_err(|e| e.to_string())?;
    let mut digest = String::new();
    let mut updated = String::new();
    let mut names: Vec<String> = Vec::new();
    for r in v.get("results").and_then(|x| x.as_array()).into_iter().flatten() {
        let name = r.get("name").and_then(|x| x.as_str()).unwrap_or("").to_string();
        if name.is_empty() {
            continue;
        }
        if name == tag {
            digest = r.get("digest").and_then(|x| x.as_str()).unwrap_or("").to_string();
            updated = r.get("last_updated").and_then(|x| x.as_str()).unwrap_or("").to_string();
        }
        names.push(name);
    }
    if digest.is_empty() {
        // 回退：单 tag 端点（分页可能没覆盖到）
        let url2 = format!("https://hub.docker.com/v2/repositories/{}/tags/{}", hub_repo, urlencode(tag));
        if let Ok(r2) = cli.get(&url2).send() {
            if r2.status().is_success() {
                if let Ok(v2) = r2.json::<serde_json::Value>() {
                    digest = v2.get("digest").and_then(|x| x.as_str()).unwrap_or("").to_string();
                    updated = v2.get("last_updated").and_then(|x| x.as_str()).unwrap_or("").to_string();
                }
            }
        }
    }
    Ok((digest, updated, names))
}

/// 任意标准 Registry v2 查询（ghcr.io / quay.io / 自建 registry 等）。
/// 先探测 /v2/：401 时按 WWW-Authenticate 拿匿名 token；本地 registry（http）免 token。
/// 返回（本地 tag 的 manifest digest, "", 全部 tag 名）。
fn registry_v2_tags_query(
    cli: &reqwest::blocking::Client,
    host: &str,
    repo: &str,
    tag: &str,
) -> Result<(String, String, Vec<String>), String> {
    // 本地/回环 registry 走 http（没有 TLS，通常也免鉴权）
    let scheme = if host.starts_with("localhost") || host.starts_with("127.") || host.starts_with("192.168.") || host.starts_with("[::1]") {
        "http"
    } else {
        "https"
    };
    // 匿名 token（WWW-Authenticate: Bearer realm="..."[,service="..."]）
    let mut auth: Option<String> = None;
    if let Ok(probe) = cli.get(format!("{}://{}/v2/", scheme, host)).send() {
        if probe.status() == reqwest::StatusCode::UNAUTHORIZED {
            if let Some(www) = probe.headers().get("WWW-Authenticate").and_then(|x| x.to_str().ok()) {
                if let Some((realm, service)) = parse_www_authenticate(www) {
                    let mut tok_url = format!("{}?scope=repository:{}:pull", realm, urlencode(repo));
                    if let Some(s) = service {
                        tok_url.push_str(&format!("&service={}", urlencode(&s)));
                    }
                    if let Ok(tok) = cli.get(&tok_url).send() {
                        if let Ok(v) = tok.json::<serde_json::Value>() {
                            if let Some(t) = v.get("token").and_then(|x| x.as_str()) {
                                auth = Some(format!("Bearer {}", t));
                            }
                        }
                    }
                }
            }
        }
    }

    let digest = {
        let mut req = cli
            .get(format!("{}://{}/v2/{}/manifests/{}", scheme, host, repo, urlencode(tag)))
            .header("Accept", MANIFEST_ACCEPT);
        if let Some(a) = &auth {
            req = req.header("Authorization", a.clone());
        }
        let resp = req.send().map_err(|e| format!("连接 {} 失败：{}", host, e))?;
        if !resp.status().is_success() {
            return Err(format!("registry「{}」返回 {}（检查仓库/标签是否存在）", host, resp.status()));
        }
        resp.headers()
            .get("Docker-Content-Digest")
            .and_then(|x| x.to_str().ok())
            .unwrap_or("")
            .to_string()
    };

    let mut names: Vec<String> = Vec::new();
    let mut tags_req = cli.get(format!("{}://{}/v2/{}/tags/list?n=100", scheme, host, repo));
    if let Some(a) = &auth {
        tags_req = tags_req.header("Authorization", a.clone());
    }
    if let Ok(resp) = tags_req.send() {
        if resp.status().is_success() {
            if let Ok(v) = resp.json::<serde_json::Value>() {
                names = v
                    .get("tags")
                    .and_then(|x| x.as_array())
                    .map(|a| a.iter().filter_map(|s| s.as_str().map(String::from)).collect())
                    .unwrap_or_default();
            }
        }
    }
    Ok((digest, String::new(), names))
}

/// 解析 WWW-Authenticate 头中的 Bearer realm 与 service。
fn parse_www_authenticate(v: &str) -> Option<(String, Option<String>)> {
    let v = v.trim();
    if !v.starts_with("Bearer") {
        return None;
    }
    let mut realm = None;
    let mut service = None;
    for kv in v["Bearer".len()..].split(',') {
        let kv = kv.trim();
        if let Some(r) = kv.strip_prefix("realm=\"") {
            realm = Some(r.trim_end_matches('"').to_string());
        } else if let Some(s) = kv.strip_prefix("service=\"") {
            service = Some(s.trim_end_matches('"').to_string());
        }
    }
    realm.map(|r| (r, service))
}

/// 解析纯语义化版本 tag（v1.2.3 / 1.2 / 1）为 (major, minor, patch)。
/// 带 -alpine / -slim 等后缀或非数字段的不算版本 tag。
fn parse_version_tag(t: &str) -> Option<(u64, u64, u64)> {
    let t = t.trim_start_matches('v');
    let segs: Vec<&str> = t.split('.').collect();
    if segs.is_empty() || segs.len() > 3 {
        return None;
    }
    let mut nums = [0u64; 3];
    for (i, s) in segs.iter().enumerate() {
        if s.is_empty() || !s.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
        nums[i] = s.parse::<u64>().ok()?;
    }
    Some((nums[0], nums[1], nums[2]))
}

/// 三段版本号比较：a > b？（元组自带字典序比较）
fn version_gt(a: (u64, u64, u64), b: (u64, u64, u64)) -> bool {
    a > b
}

/// 判断拉取错误是否属于「传输中断」类瞬断错误（值得自动重试）。
/// 典型：层下载到一半被截断 `short read: expected X bytes but got Y: unexpected EOF`。
/// 已下载的层引擎按 digest 缓存，重试等于断点续传。
fn is_transient_pull_error(e: &str) -> bool {
    const MARKERS: &[&str] = &[
        "unexpected EOF",
        "short read",
        "EOF",
        "connection reset",
        "connection aborted",
        "broken pipe",
        "incomplete",
        "temporarily unavailable",
        "TLS handshake timeout",
        "timeout",
        "operation timed out",
        "context deadline exceeded",
    ];
    let lower = e.to_lowercase();
    MARKERS.iter().any(|m| lower.contains(&m.to_lowercase()))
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

/// 构造 X-Registry-Auth 头（base64(JSON)）。无凭据时返回空串（header 值为空即未认证）。
fn registry_auth_header(username: Option<&str>, password: Option<&str>) -> String {
    let u = username.unwrap_or("").trim();
    let p = password.unwrap_or("").trim();
    if u.is_empty() && p.is_empty() {
        return String::new();
    }
    let json = serde_json::json!({ "username": u, "password": p });
    base64_encode(json.to_string().as_bytes())
}

/// 简易 base64（标准字母表，带 padding）
pub fn base64_encode(data: &[u8]) -> String {
    const TBL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((data.len() + 2) / 3 * 4);
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(TBL[(n >> 18) as usize & 63] as char);
        out.push(TBL[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { TBL[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { TBL[n as usize & 63] as char } else { '=' });
    }
    out
}

/// 解析 Docker NDJSON 流响应（pull/push/build 通用），逐行回调并汇总错误。
fn parse_stream_lines<F: FnMut(&str)>(text: &str, on_line: &mut F) -> Result<(), String> {
    for line in text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(line) {
            if let Some(e) = v.get("error").and_then(|x| x.as_str()) {
                return Err(e.to_string());
            }
            if let Some(s) = v.get("stream").and_then(|x| x.as_str()) {
                let s = s.trim_end();
                if !s.is_empty() {
                    on_line(s);
                }
                continue;
            }
        }
        on_line(line.trim());
    }
    Ok(())
}

/// 把一个 Windows 目录打包为 ustar 格式的 tar 字节流（构建上下文）。
/// 支持子目录递归；跳过 .git。返回完整 tar（含结尾两个全零块）。
pub fn tar_directory(dir: &str) -> Result<Vec<u8>, String> {
    let root = std::path::Path::new(dir);
    if !root.is_dir() {
        return Err(format!("{} 不是目录", dir));
    }
    let mut out = Vec::with_capacity(64 * 1024);
    let mut files: Vec<(std::path::PathBuf, String)> = Vec::new(); // (绝对路径, tar 内相对路径)
    fn walk(dir: &std::path::Path, rel: &str, files: &mut Vec<(std::path::PathBuf, String)>) {
        if let Ok(rd) = std::fs::read_dir(dir) {
            let mut entries: Vec<_> = rd.filter_map(|e| e.ok()).collect();
            entries.sort_by_key(|e| e.file_name());
            for e in entries {
                let name = e.file_name().to_string_lossy().into_owned();
                if name == ".git" {
                    continue;
                }
                let child_rel = if rel.is_empty() { name.clone() } else { format!("{}/{}", rel, name) };
                let p = e.path();
                if p.is_dir() {
                    files.push((p.clone(), child_rel.clone()));
                    walk(&p, &child_rel, files);
                } else if p.is_file() {
                    files.push((p, child_rel));
                }
            }
        }
    }
    walk(root, "", &mut files);

    for (path, rel) in &files {
        let is_dir = path.is_dir();
        let content = if is_dir { Vec::new() } else { std::fs::read(path).map_err(|e| format!("读取 {} 失败: {}", path.display(), e))? };
        let name = if rel.len() >= 100 {
            // ustar 前缀拆分
            let (prefix, tail) = rel.split_at(rel.len() - 100.min(rel.len()));
            // 简化：名称超长直接跳过
            if prefix.is_empty() || prefix.len() > 155 {
                continue;
            }
            format!("{}/{}", prefix.trim_end_matches('/'), tail)
        } else {
            rel.clone()
        };
        write_tar_entry(&mut out, &name, &content, is_dir);
    }
    // 结尾两个全零块
    out.extend_from_slice(&[0u8; 1024]);
    Ok(out)
}

/// 写入一个 ustar tar 条目（头 + 数据 + 补齐）。
fn write_tar_entry(out: &mut Vec<u8>, name: &str, content: &[u8], is_dir: bool) {
    let mut head = [0u8; 512];
    let nb = name.as_bytes();
    head[..nb.len().min(100)].copy_from_slice(&nb[..nb.len().min(100)]);
    // mode
    let mode = if is_dir { b"0000755\x00" } else { b"0000644\x00" };
    head[100..108].copy_from_slice(mode);
    head[108..116].copy_from_slice(b"0000000\x00"); // uid
    head[116..124].copy_from_slice(b"0000000\x00"); // gid
    let size = content.len();
    let size_oct = format!("{:011o}\x00", size);
    head[124..136].copy_from_slice(size_oct.as_bytes());
    // mtime: 当前时间秒
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mt = format!("{:011o}\x00", now);
    head[136..148].copy_from_slice(mt.as_bytes());
    head[156] = if is_dir { b'5' } else { b'0' };
    head[257..263].copy_from_slice(b"ustar\x00");
    head[263..265].copy_from_slice(b"00");
    // 校验和：头前 148 字节 + 8 个空格 + 剩余部分
    head[148..156].copy_from_slice(b"        ");
    let sum: u32 = head.iter().map(|b| *b as u32).sum();
    let chk = format!("{:06o}\x00 ", sum);
    head[148..156].copy_from_slice(chk.as_bytes());

    out.extend_from_slice(&head);
    out.extend_from_slice(content);
    let pad = (512 - content.len() % 512) % 512;
    out.extend(std::iter::repeat(0u8).take(pad));
}

/// 容器文件系统条目（文件浏览用）
#[derive(Debug, Clone, serde::Serialize)]
pub struct FsEntry {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub mode: String,
    pub mtime: String,
}

/// 解析 `ls -la` 输出（GNU/busybox 兼容：8 个元数据字段 + 名称，
/// 名称可能含空格与 " -> target" 软链接尾巴，原样保留）。
fn parse_ls_la(out: &str) -> Vec<FsEntry> {
    let mut entries = Vec::new();
    for line in out.lines() {
        let line = line.trim_end();
        if line.is_empty() || line.starts_with("total ") {
            continue;
        }
        let tokens: Vec<&str> = line.split_whitespace().collect();
        if tokens.len() < 9 {
            continue;
        }
        let mode = tokens[0].to_string();
        if !mode.starts_with('-') && !mode.starts_with('d') && !mode.starts_with('l') {
            continue; // 非常规行
        }
        let name = tokens[8..].join(" ");
        if name.is_empty() || name == "." || name == ".." {
            continue;
        }
        entries.push(FsEntry {
            is_dir: mode.starts_with('d'),
            size: tokens[4].parse().unwrap_or(0),
            mtime: format!("{} {} {}", tokens[5], tokens[6], tokens[7]),
            name,
            mode,
        });
    }
    // 目录在前、按名称排序
    entries.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then(a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    entries
}

/// 从 Docker archive API 返回的 ustar 流中提取第一个普通文件的内容。
/// 支持 ustar 前缀长名（typeflag 'L' 的 GNU LongName 也顺手处理）。
fn tar_first_regular_file(data: &[u8]) -> Result<Vec<u8>, String> {
    let mut off = 0usize;
    let mut pending_longname: Option<String> = None;
    while off + 512 <= data.len() {
        let head = &data[off..off + 512];
        if head.iter().all(|b| *b == 0) {
            break;
        }
        let size_oct = std::str::from_utf8(&head[124..136])
            .unwrap_or("0")
            .trim_end_matches('\0')
            .trim();
        let size = if size_oct.is_empty() {
            0usize
        } else {
            usize::from_str_radix(size_oct, 8).map_err(|_| "tar 头损坏".to_string())?
        };
        let typeflag = head[156];
        let name_bytes = &head[..100.min(head.len())];
        let mut name = String::from_utf8_lossy(name_bytes)
            .trim_end_matches('\0')
            .to_string();
        // ustar prefix 字段（345..500）
        let prefix = String::from_utf8_lossy(&head[345..500.min(head.len())])
            .trim_end_matches('\0')
            .trim()
            .to_string();
        if !prefix.is_empty() {
            name = format!("{}/{}", prefix, name);
        }
        let data_start = off + 512;
        let data_end = (data_start + size).min(data.len());
        let entry_data = data[data_start..data_end].to_vec();
        off = data_start + size.div_ceil(512) * 512;

        match typeflag {
            b'L' => {
                // GNU LongName：内容为真实文件名（去掉尾部 \0）
                let real = String::from_utf8_lossy(&entry_data)
                    .trim_end_matches('\0')
                    .to_string();
                pending_longname = Some(real);
            }
            b'0' | 0 => {
                if let Some(real) = pending_longname.take() {
                    name = real;
                }
                // Docker archive GET 对目录路径也会返回其父目录的 tar；只要普通文件
                return Ok(entry_data);
            }
            _ => {
                pending_longname = None;
            }
        }
    }
    Err("归档中未找到文件内容（目标可能是目录）".to_string())
}

#[cfg(test)]
mod update_check_tests {
    use super::*;

    #[test]
    fn version_tag_parsing() {
        assert_eq!(parse_version_tag("7.2.4"), Some((7, 2, 4)));
        assert_eq!(parse_version_tag("v2.1"), Some((2, 1, 0)));
        assert_eq!(parse_version_tag("18"), Some((18, 0, 0)));
        assert_eq!(parse_version_tag("1.25-alpine"), None);
        assert_eq!(parse_version_tag("latest"), None);
        assert_eq!(parse_version_tag("nginx"), None);
        assert_eq!(parse_version_tag("7.2.4.1"), None);
    }

    #[test]
    fn version_comparison() {
        assert!(version_gt((7, 4, 0), (7, 2, 4)));
        assert!(version_gt((8, 0, 0), (7, 99, 99)));
        assert!(version_gt((7, 2, 5), (7, 2, 4)));
        assert!(!version_gt((7, 2, 4), (7, 2, 4)));
        assert!(!version_gt((7, 1, 9), (7, 2, 0)));
    }

    #[test]
    fn www_authenticate_parsing() {
        let (realm, svc) = parse_www_authenticate(
            r#"Bearer realm="https://auth.docker.io/token",service="registry.docker.io""#,
        ).unwrap();
        assert_eq!(realm, "https://auth.docker.io/token");
        assert_eq!(svc.as_deref(), Some("registry.docker.io"));

        let (realm, svc) = parse_www_authenticate(r#"Bearer realm="https://ghcr.io/token""#).unwrap();
        assert_eq!(realm, "https://ghcr.io/token");
        assert_eq!(svc, None);
        assert!(parse_www_authenticate("Basic realm=\"x\"").is_none());
    }

    #[test]
    fn split_ref_defaults_latest() {
        assert_eq!(split_image_ref("nginx"), ("nginx".to_string(), "latest".to_string()));
        assert_eq!(split_image_ref("redis:7.2"), ("redis".to_string(), "7.2".to_string()));
        assert_eq!(split_image_ref("localhost:5000/img"), ("localhost:5000/img".to_string(), "latest".to_string()));
    }

    #[test]
    fn picks_highest_newer_version() {
        // 模拟 check_image_update 中「在全部 tag 里找比本地更高的最高版本」的逻辑
        let tags = ["7.2.0", "7.2.4", "7.4.1", "8.0.0", "7.2.4-alpine", "latest"];
        let lv = parse_version_tag("7.2.4").unwrap();
        let mut newer: Option<String> = None;
        for n in tags {
            if let Some(v) = parse_version_tag(n) {
                if version_gt(v, lv)
                    && newer.as_ref().map(|t| parse_version_tag(t).map(|tv| version_gt(v, tv)).unwrap_or(false)).unwrap_or(true)
                {
                    newer = Some(n.to_string());
                }
            }
        }
        assert_eq!(newer.as_deref(), Some("8.0.0"));
    }
}

#[cfg(test)]
mod pull_retry_tests {
    use super::*;

    #[test]
    fn transient_errors_detected() {
        // 用户实测的中断错误原文
        assert!(is_transient_pull_error(
            "short read: expected 2058008382 bytes but got 1562378240: unexpected EOF"
        ));
        assert!(is_transient_pull_error("read tcp 1.2.3.4:5->6.7.8.9:443: connection reset by peer"));
        assert!(is_transient_pull_error("unexpected EOF"));
        assert!(is_transient_pull_error("Timeout waiting for hello"));
    }

    #[test]
    fn permanent_errors_not_retried() {
        assert!(!is_transient_pull_error("pull access denied for foo, repository does not exist"));
        assert!(!is_transient_pull_error("manifest for nginx:9.9 not found"));
        assert!(!is_transient_pull_error("invalid reference format"));
        assert!(!is_transient_pull_error("denied: requested access to the resource is denied"));
    }
}
