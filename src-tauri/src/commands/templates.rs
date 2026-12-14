//! Portainer App Templates 源（Lissy93/portainer-templates）
//!
//! 上游是 Portainer v3 格式的 JSON 数组，包含容器模板（type=1）与 Stack 模板（type=2）。
//! 全量 500+ 条，读入后做内存缓存（默认 6 小时），避免每次打开页面都重新下载。

use crate::commands::run_blocking;
use crate::models::{ok, ApiError, ApiResponse};
use reqwest::blocking::Client;
use serde_json::{json, Value};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const TEMPLATES_URL: &str =
    "https://raw.githubusercontent.com/Lissy93/portainer-templates/main/templates.json";
/// 国内网络下 raw.githubusercontent.com 常不可达，用同一仓库的 CDN 镜像兜底。
const TEMPLATES_FALLBACK: &str =
    "https://cdn.jsdelivr.net/gh/Lissy93/portainer-templates@main/templates.json";
const CACHE_TTL: Duration = Duration::from_secs(6 * 60 * 60);

static CACHE: OnceLock<Mutex<Option<(Instant, Vec<Value>)>>> = OnceLock::new();

fn cache() -> &'static Mutex<Option<(Instant, Vec<Value>)>> {
    CACHE.get_or_init(|| Mutex::new(None))
}

fn lock_cache() -> std::sync::MutexGuard<'static, Option<(Instant, Vec<Value>)>> {
    cache().lock().unwrap_or_else(|e| e.into_inner())
}

fn get_str(v: &Value, keys: &[&str]) -> String {
    for k in keys {
        if let Some(s) = v.get(*k).and_then(Value::as_str) {
            return s.trim().to_string();
        }
    }
    String::new()
}

fn value_to_string(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        Some(Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    }
}

/// 解析 "80:80"、"127.0.0.1:8080:80/tcp"、"53:53/udp" 等写法
fn parse_port(v: &Value) -> Option<Value> {
    let s = match v {
        Value::String(s) => s.trim(),
        Value::Number(n) => {
            let p = n.to_string();
            return Some(json!({ "host": p, "container": format!("{}/tcp", p) }));
        }
        _ => return None,
    };
    if s.is_empty() {
        return None;
    }
    let (spec, proto) = match s.rfind('/') {
        Some(i) => (&s[..i], &s[i + 1..]),
        None => (s, "tcp"),
    };
    let parts: Vec<&str> = spec.split(':').collect();
    let (host, container) = match parts.len() {
        1 => (parts[0], parts[0]),
        2 => (parts[0], parts[1]),
        n if n >= 3 => (parts[n - 2], parts[n - 1]),
        _ => return None,
    };
    if host.is_empty() || container.is_empty() {
        return None;
    }
    Some(json!({ "host": host, "container": format!("{}/{}", container, proto) }))
}

/// 解析 "host:container"、"name:/data"、"host:/data:ro"
fn parse_volume(v: &Value) -> Option<Value> {
    let s = v.as_str()?.trim();
    let parts: Vec<&str> = s.split(':').collect();
    if parts.len() < 2 || parts[0].is_empty() || parts[1].is_empty() {
        return None;
    }
    let ro = parts.get(2).map(|m| m.trim().eq_ignore_ascii_case("ro")).unwrap_or(false);
    Some(json!({ "host": parts[0], "container": parts[1], "ro": ro }))
}

fn parse_env(value: Option<&Value>) -> Vec<Value> {
    let mut out = Vec::new();
    if let Some(arr) = value.and_then(Value::as_array) {
        for e in arr {
            let key = get_str(e, &["name", "key"]);
            if key.is_empty() {
                continue;
            }
            let val = value_to_string(
                e.get("value")
                    .or_else(|| e.get("defaultValue"))
                    .or_else(|| e.get("default")),
            );
            out.push(json!({ "key": key, "value": val }));
        }
    }
    out
}

fn array_strings(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

/// 把 v3 模板压成前端需要的精简结构；非法条目直接丢弃。
fn normalize(raw: &[Value]) -> Vec<Value> {
    raw.iter()
        .enumerate()
        .filter_map(|(idx, t)| {
            let title = get_str(t, &["title", "name"]);
            if title.is_empty() {
                return None;
            }
            let kind = t.get("type").and_then(Value::as_i64).unwrap_or(1);
            let image = get_str(t, &["image"]);
            let stackfile = get_str(t, &["stackfile"]);
            if (kind == 1 && image.is_empty()) || (kind == 2 && stackfile.is_empty()) {
                return None;
            }
            let ports: Vec<Value> = t
                .get("ports")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(parse_port).collect())
                .unwrap_or_default();
            let volumes: Vec<Value> = t
                .get("volumes")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(parse_volume).collect())
                .unwrap_or_default();
            let restart_policy = get_str(t, &["restartPolicy", "restart_policy"]);
            let note = get_str(t, &["note", "notes"]);

            Some(json!({
                "id": format!("p{}", idx),
                "title": title,
                "description": get_str(t, &["description"]),
                "type": kind,
                "image": image,
                "categories": array_strings(t.get("categories")),
                "ports": ports,
                "volumes": volumes,
                "env": parse_env(t.get("env").or_else(|| t.get("environment"))),
                "command": get_str(t, &["command"]),
                "restartPolicy": restart_policy,
                "privileged": t.get("privileged").and_then(Value::as_bool).unwrap_or(false),
                "tty": t.get("tty").and_then(Value::as_bool).unwrap_or(false),
                "note": note,
                "stackfile": stackfile,
            }))
        })
        .collect()
}

fn fetch_one(client: &Client, url: &str) -> Result<Vec<Value>, String> {
    let resp = client
        .get(url)
        .send()
        .map_err(|e| format!("下载模板列表失败: {}", e))?
        .error_for_status()
        .map_err(|e| format!("模板服务器返回错误: {}", e))?;
    let body: Value = resp
        .json()
        .map_err(|e| format!("解析模板文件失败: {}", e))?;
    body.as_array()
        .cloned()
        .ok_or_else(|| "模板文件不是 JSON 数组".to_string())
}

fn fetch_raw() -> Result<Vec<Value>, String> {
    let client = Client::builder()
        .timeout(Duration::from_secs(25))
        .user_agent(concat!("wsldock/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| format!("创建 HTTP 客户端失败: {}", e))?;
    match fetch_one(&client, TEMPLATES_URL) {
        Ok(v) => Ok(v),
        Err(primary) => match fetch_one(&client, TEMPLATES_FALLBACK) {
            Ok(v) => Ok(v),
            Err(fallback) => Err(format!("{}；CDN 备用源也失败: {}", primary, fallback)),
        },
    }
}

fn load(force: bool) -> Result<Vec<Value>, String> {
    {
        let guard = lock_cache();
        if !force {
            if let Some((at, list)) = guard.as_ref() {
                if at.elapsed() < CACHE_TTL {
                    return Ok(list.clone());
                }
            }
        }
    }
    let list = normalize(&fetch_raw()?);
    let mut guard = lock_cache();
    *guard = Some((Instant::now(), list.clone()));
    Ok(list)
}

/// 获取 Portainer v3 模板列表。`force=true` 时跳过缓存重新下载。
#[tauri::command]
pub async fn portainer_templates(force: Option<bool>) -> ApiResponse<Value> {
    match run_blocking(move || load(force.unwrap_or(false))).await {
        Ok(list) => ok(json!({ "count": list.len(), "templates": list })),
        Err(e) => Err(
            ApiError::new("TEMPLATES_FETCH_FAILED", "加载 Portainer 模板失败")
                .with_detail(e)
                .retryable(true),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ports_and_volumes() {
        let p = parse_port(&json!("127.0.0.1:8080:80/tcp")).unwrap();
        assert_eq!(p["host"], "8080");
        assert_eq!(p["container"], "80/tcp");
        assert_eq!(parse_port(&json!("53:53/udp")).unwrap()["container"], "53/udp");

        let v = parse_volume(&json!("my-data:/var/lib/data:ro")).unwrap();
        assert_eq!(v["host"], "my-data");
        assert_eq!(v["ro"], true);
        assert_eq!(parse_volume(&json!("bad")).is_none(), true);
    }

    #[test]
    fn normalizes_v3_templates() {
        let raw = json!([
            {
                "type": 1,
                "title": "Demo App",
                "description": "A demo",
                "image": "demo/app:latest",
                "categories": ["Tools"],
                "ports": ["8080:80", "53:53/udp"],
                "volumes": ["demo-data:/data:ro"],
                "env": [{"name": "TOKEN", "value": "abc"}],
                "restartPolicy": "unless-stopped"
            },
            { "type": 2, "title": "Demo Stack", "stackfile": "services:\n  web:\n    image: nginx" },
            { "type": 1, "title": "No Image" },
            { "type": 1, "image": "no/title" }
        ]);
        let list = normalize(raw.as_array().unwrap());
        assert_eq!(list.len(), 2);
        assert_eq!(list[0]["image"], "demo/app:latest");
        assert_eq!(list[0]["ports"][0]["host"], "8080");
        assert_eq!(list[0]["env"][0]["key"], "TOKEN");
        assert_eq!(list[1]["type"], 2);
        assert!(list[1]["stackfile"].as_str().unwrap().contains("nginx"));
    }
}
