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

const CACHE_TTL: Duration = Duration::from_secs(6 * 60 * 60);

/// 模板源候选列表：官方 raw 源在前，国内可达性较好的 CDN / 加速镜像在后。
/// 任一成功即缓存其地址，下次优先使用。
const DEFAULT_SOURCES: [&str; 7] = [
    "https://raw.githubusercontent.com/Lissy93/portainer-templates/main/templates.json",
    "https://cdn.jsdelivr.net/gh/Lissy93/portainer-templates@main/templates.json",
    "https://fastly.jsdelivr.net/gh/Lissy93/portainer-templates@main/templates.json",
    "https://gcore.jsdelivr.net/gh/Lissy93/portainer-templates@main/templates.json",
    "https://ghproxy.net/https://raw.githubusercontent.com/Lissy93/portainer-templates/main/templates.json",
    "https://gh-proxy.com/https://raw.githubusercontent.com/Lissy93/portainer-templates/main/templates.json",
    "https://ghfast.top/https://raw.githubusercontent.com/Lissy93/portainer-templates/main/templates.json",
];

struct CacheEntry {
    at: Instant,
    list: Vec<Value>,
    /// 上次成功的源地址，下次优先尝试
    source: String,
}

static CACHE: OnceLock<Mutex<Option<CacheEntry>>> = OnceLock::new();

fn cache() -> &'static Mutex<Option<CacheEntry>> {
    CACHE.get_or_init(|| Mutex::new(None))
}

fn lock_cache() -> std::sync::MutexGuard<'static, Option<CacheEntry>> {
    cache().lock().unwrap_or_else(|e| e.into_inner())
}

/// 候选顺序：用户自定义源 → 上次成功的源 → 默认列表（去重）
fn build_candidates(custom: Option<&str>, last_good: Option<&str>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut push = |u: &str, out: &mut Vec<String>| {
        let u = u.trim().to_string();
        if !u.is_empty() && !out.contains(&u) {
            out.push(u);
        }
    };
    if let Some(c) = custom {
        push(c, &mut out);
    }
    if let Some(g) = last_good {
        push(g, &mut out);
    }
    for u in DEFAULT_SOURCES {
        push(u, &mut out);
    }
    out
}

fn valid_custom_url(s: &str) -> bool {
    let s = s.trim();
    (s.starts_with("http://") || s.starts_with("https://"))
        && s.len() <= 500
        && !s.chars().any(char::is_control)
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
    // "80/tcp" 这类只写了容器端口的写法：不发布到宿主机，host 留空
    let (host, container) = match parts.len() {
        1 => ("", parts[0]),
        2 => (parts[0], parts[1]),
        n if n >= 3 => (parts[n - 2], parts[n - 1]),
        _ => return None,
    };
    if container.is_empty() {
        return None;
    }
    Some(json!({ "host": host, "container": format!("{}/{}", container, proto) }))
}

/// 兼容两种写法：字符串 "host:/data:ro"，以及对象 { "container": "/data", "bind": "host", "readonly": true }。
/// 个别来源会把 ":ro" 写进 container/bind 里，这里一并归一。
fn parse_volume(v: &Value) -> Option<Value> {
    match v {
        Value::String(s) => {
            let s = s.trim();
            let parts: Vec<&str> = s.split(':').collect();
            if parts.len() < 2 || parts[0].is_empty() || parts[1].is_empty() {
                return None;
            }
            let ro = parts.get(2).map(|m| m.trim().eq_ignore_ascii_case("ro")).unwrap_or(false);
            Some(json!({ "host": parts[0], "container": parts[1], "ro": ro }))
        }
        Value::Object(o) => {
            let container = o.get("container").and_then(Value::as_str)?.trim();
            if container.is_empty() {
                return None;
            }
            let mut ro = o.get("readonly").and_then(Value::as_bool).unwrap_or(false);
            let container = container.strip_suffix(":ro").map(|c| { ro = true; c }).unwrap_or(container);
            let mut host = o.get("bind").and_then(Value::as_str).unwrap_or("").trim().to_string();
            if let Some(stripped) = host.strip_suffix(":ro") {
                ro = true;
                host = stripped.to_string();
            }
            Some(json!({ "host": host, "container": container, "ro": ro }))
        }
        _ => None,
    }
}

/// note 里常见 <b>/<a>/<code> 等 HTML，卡片里按纯文本展示
fn strip_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_tag = false;
    for c in s.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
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
///
/// type 含义（Portainer 枚举）：1 = 容器；2 = Swarm Stack；3 = Compose Stack。
/// Stack 模板的 stackfile 通常是仓库相对路径（repository.stackfile + repository.url），
/// 需要部署时按需下载；个别来源会内联完整 YAML，两种都支持。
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
            let (repo, stack_path, inline_stack) = t
                .get("repository")
                .map(|r| (get_str(r, &["url"]), get_str(r, &["stackfile"]), String::new()))
                .unwrap_or_default();
            let inline_stack = if inline_stack.is_empty() {
                get_str(t, &["stackfile"])
            } else {
                inline_stack
            };
            let repo = repo.trim_end_matches('/').to_string();

            let is_container = kind == 1 && !image.is_empty();
            let is_stack = (kind == 2 || kind == 3)
                && (!inline_stack.is_empty() || (!repo.is_empty() && !stack_path.is_empty()));
            if !is_container && !is_stack {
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
            let note = strip_html(&get_str(t, &["note", "notes"]));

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
                "stackRepo": repo,
                "stackPath": stack_path,
                "stackfile": inline_stack,
            }))
        })
        .collect()
}

/// 兼容两种顶层结构：裸数组（旧格式）与 v3 对象包装 `{ "version": "3", "templates": [...] }`
fn extract_templates(body: Value) -> Result<Vec<Value>, String> {
    match body {
        Value::Array(a) => Ok(a),
        Value::Object(ref o) => {
            for key in ["templates", "Templates", "data", "items"] {
                if let Some(Value::Array(a)) = o.get(key) {
                    return Ok(a.clone());
                }
            }
            Err(format!(
                "模板文件顶层没有 templates 数组，实际字段: {:?}",
                o.keys().take(12).collect::<Vec<_>>()
            ))
        }
        other => Err(format!("模板文件既不是数组也不是对象: {}", other)),
    }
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
    extract_templates(body)
}

/// 依次尝试候选源；返回（模板列表，成功的源地址）。
fn fetch_raw(candidates: &[String]) -> Result<(Vec<Value>, String), String> {
    let client = Client::builder()
        .timeout(Duration::from_secs(25))
        .user_agent(concat!("wsldock/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| format!("创建 HTTP 客户端失败: {}", e))?;
    let mut last = String::new();
    for url in candidates {
        match fetch_one(&client, url) {
            Ok(v) => return Ok((v, url.clone())),
            Err(e) => last = format!("{} → {}", url, e),
        }
    }
    Err(format!(
        "全部 {} 个候选源均失败，最后错误: {}。可在「Portainer 模板」页配置自定义源（该模板列表支持自托管）。",
        candidates.len(),
        last
    ))
}

fn load(force: bool, custom: Option<&str>) -> Result<Vec<Value>, String> {
    let last_good = {
        let guard = lock_cache();
        if !force {
            if let Some(c) = guard.as_ref() {
                if c.at.elapsed() < CACHE_TTL {
                    return Ok(c.list.clone());
                }
            }
            guard.as_ref().map(|c| c.source.clone())
        } else {
            None
        }
    };
    let mut candidates = build_candidates(custom, last_good.as_deref());
    if candidates.is_empty() {
        candidates = build_candidates(None, None);
    }
    let (raw, source) = fetch_raw(&candidates)?;
    let list = normalize(&raw);
    let mut guard = lock_cache();
    *guard = Some(CacheEntry { at: Instant::now(), list: list.clone(), source });
    Ok(list)
}

/// 获取 Portainer v3 模板列表。
/// `force=true` 跳过缓存；`source_url` 为用户自定义源（支持自托管），优先尝试。
#[tauri::command]
pub async fn portainer_templates(
    force: Option<bool>,
    source_url: Option<String>,
) -> ApiResponse<Value> {
    let custom = source_url
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .filter(|s| valid_custom_url(s));
    match run_blocking(move || load(force.unwrap_or(false), custom.as_deref())).await {
        Ok(list) => ok(json!({ "count": list.len(), "templates": list })),
        Err(e) => Err(
            ApiError::new("TEMPLATES_FETCH_FAILED", "加载 Portainer 模板失败")
                .with_detail(e)
                .retryable(true),
        ),
    }
}

/// 由 github.com 仓库页地址推导 raw 文件候选地址（HEAD/main/master 依次尝试）
fn candidate_urls(repo: &str, path: &str) -> Result<Vec<String>, String> {
    let path = path.trim().trim_start_matches('/');
    if path.is_empty() || path.split('/').any(|seg| seg == "..") {
        return Err("Stack 文件路径不合法".to_string());
    }
    let repo = repo.trim().trim_end_matches('/').trim_end_matches(".git");
    let rest = repo
        .strip_prefix("https://github.com/")
        .ok_or_else(|| format!("暂不支持该仓库地址: {}", repo))?;
    let mut segs = rest.trim_matches('/').split('/');
    let owner = segs.next().unwrap_or("");
    let name = segs.next().unwrap_or("");
    if owner.is_empty() || name.is_empty() {
        return Err(format!("无法从仓库地址解析 owner/repo: {}", repo));
    }
    Ok(["HEAD", "main", "master"]
        .iter()
        .map(|b| format!("https://raw.githubusercontent.com/{}/{}/{}/{}", owner, name, b, path))
        .collect())
}

fn fetch_stack_yaml(repo: &str, path: &str) -> Result<String, String> {
    let client = Client::builder()
        .timeout(Duration::from_secs(20))
        .user_agent(concat!("wsldock/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| format!("创建 HTTP 客户端失败: {}", e))?;
    let urls = candidate_urls(repo, path)?;
    let mut last = String::new();
    for url in &urls {
        match client
            .get(url)
            .send()
            .map_err(|e| format!("下载失败: {}", e))?
            .error_for_status()
            .map_err(|e| format!("服务器返回错误: {}", e))?
            .text()
            .map_err(|e| format!("读取响应失败: {}", e))
        {
            Ok(text) if !text.trim().is_empty() => return Ok(text),
            Ok(_) => last = format!("{} 返回空内容", url),
            Err(e) => last = e,
        }
    }
    Err(format!("三个分支地址都失败，最后错误: {}", last))
}

/// 按需拉取 Stack 模板的 Compose 文件（repository.stackfile 是仓库相对路径）
#[tauri::command]
pub async fn portainer_stack_yaml(
    repo_url: String,
    stack_path: String,
) -> ApiResponse<String> {
    match run_blocking(move || fetch_stack_yaml(&repo_url, &stack_path)).await {
        Ok(yaml) => ok(yaml),
        Err(e) => Err(
            ApiError::new("STACK_FETCH_FAILED", "获取 Stack 的 Compose 文件失败")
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
        // 只写容器端口：不发布到宿主机
        let only = parse_port(&json!("80/tcp")).unwrap();
        assert_eq!(only["host"], "");
        assert_eq!(only["container"], "80/tcp");

        let v = parse_volume(&json!("my-data:/var/lib/data:ro")).unwrap();
        assert_eq!(v["host"], "my-data");
        assert_eq!(v["ro"], true);
        assert_eq!(parse_volume(&json!("bad")).is_none(), true);

        // 对象写法（Lissy93 源的主要形态）
        let vo = parse_volume(&json!({"container": "/config", "bind": "/srv/lsio/x/config"})).unwrap();
        assert_eq!(vo["host"], "/srv/lsio/x/config");
        assert_eq!(vo["ro"], false);
        let vro = parse_volume(&json!({"container": "/audiobooks:ro", "bind": "/srv/x:ro"})).unwrap();
        assert_eq!(vro["ro"], true);
        assert_eq!(vro["container"], "/audiobooks");
        assert_eq!(vro["host"], "/srv/x");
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
                "volumes": [{"container": "/data", "bind": "/srv/demo/data", "readonly": true}],
                "env": [{"name": "TOKEN", "value": "abc"}],
                "restart_policy": "unless-stopped"
            },
            {
                "type": 3,
                "title": "Demo Stack",
                "repository": { "url": "https://github.com/x/y/", "stackfile": "apps/demo/compose.yml" },
                "note": "<b>Hi</b> world &amp; <code>more</code>"
            },
            { "type": 2, "title": "Inline Stack", "stackfile": "services:\n  web:\n    image: nginx" },
            { "type": 1, "title": "No Image" },
            { "type": 1, "image": "no/title" }
        ]);
        let list = normalize(raw.as_array().unwrap());
        assert_eq!(list.len(), 3);
        assert_eq!(list[0]["image"], "demo/app:latest");
        assert_eq!(list[0]["ports"][0]["host"], "8080");
        assert_eq!(list[0]["env"][0]["key"], "TOKEN");
        assert_eq!(list[0]["volumes"][0]["ro"], true);
        // type=3 的 Stack：stackfile 是仓库相对路径
        assert_eq!(list[1]["type"], 3);
        assert_eq!(list[1]["stackRepo"], "https://github.com/x/y");
        assert_eq!(list[1]["stackPath"], "apps/demo/compose.yml");
        assert_eq!(list[1]["note"], "Hi world & more");
        // type=2 / 内联 stackfile 也支持
        assert_eq!(list[2]["type"], 2);
        assert!(list[2]["stackfile"].as_str().unwrap().contains("nginx"));
    }

    #[test]
    fn builds_raw_candidates() {
        let urls = candidate_urls("https://github.com/a/b/", "apps/x/compose.yml").unwrap();
        assert_eq!(urls[0], "https://raw.githubusercontent.com/a/b/HEAD/apps/x/compose.yml");
        assert_eq!(urls[1], "https://raw.githubusercontent.com/a/b/main/apps/x/compose.yml");
        assert!(candidate_urls("https://gitlab.com/a/b", "x").is_err());
        assert!(candidate_urls("https://github.com/a/b", "../etc/passwd").is_err());
        assert!(candidate_urls("https://github.com/a/b", "").is_err());
    }

    #[test]
    fn orders_candidates_and_validates_custom() {
        let c = build_candidates(
            Some("http://192.168.1.5:8080/templates.json"),
            Some("https://cdn.jsdelivr.net/gh/Lissy93/portainer-templates@main/templates.json"),
        );
        assert_eq!(c[0], "http://192.168.1.5:8080/templates.json");
        // 自定义 → 上次成功 → 默认列表，且去重
        assert_eq!(c[1], "https://cdn.jsdelivr.net/gh/Lissy93/portainer-templates@main/templates.json");
        assert_eq!(c.iter().filter(|u| u.contains("jsdelivr")).count(), 3);
        assert_eq!(c.len(), 8);

        assert!(valid_custom_url("http://nas.local:8080/templates.json"));
        assert!(valid_custom_url("https://example.com/t.json"));
        assert!(!valid_custom_url("ftp://example.com/t.json"));
        assert!(!valid_custom_url("https://a.b/x\ncd"));
    }

    #[test]
    fn extracts_v3_object_wrapper_and_bare_array() {
        let wrapped = json!({
            "version": "3",
            "templates": [
                { "type": 1, "title": "A", "image": "a:1" },
                { "type": 2, "title": "B", "stackfile": "services: {}" }
            ]
        });
        let list = extract_templates(wrapped).unwrap();
        assert_eq!(list.len(), 2);

        let bare = json!([{ "type": 1, "title": "C", "image": "c:1" }]);
        assert_eq!(extract_templates(bare).unwrap().len(), 1);

        let bad = json!({ "version": "3", "note": "no templates key" });
        assert!(extract_templates(bad).is_err());
    }
}
