//! Docker Hub 公共镜像搜索
//!
//! 前端不直接访问 hub.docker.com：一是避免 WebView 的 CORS / CSP 限制，
//! 二是统一做参数校验、超时和错误结构。仅使用公开 v2 接口，不需要登录令牌。

use crate::commands::run_blocking;
use crate::models::{ok, ApiError, ApiResponse};
use reqwest::blocking::Client;
use serde::Deserialize;
use serde_json::json;
use std::time::Duration;

/// Docker Hub `v2/search/repositories/` 单个结果。
/// 字段全部带默认值：上游偶发缺字段时不能让整个搜索失败。
#[derive(Debug, Deserialize, Default)]
struct HubRepo {
    #[serde(default)]
    repo_name: String,
    #[serde(default)]
    short_description: String,
    #[serde(default)]
    star_count: u64,
    #[serde(default)]
    pull_count: u64,
    #[serde(default)]
    is_official: bool,
    #[serde(default)]
    last_updated: String,
}

#[derive(Debug, Deserialize, Default)]
struct HubSearchResponse {
    #[serde(default)]
    count: u64,
    #[serde(default)]
    next: Option<String>,
    #[serde(default)]
    results: Vec<HubRepo>,
}

/// 按字节做百分号编码（与 docker::client 中的实现一致，避免额外依赖）。
fn urlencode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

fn search(query: &str, page: u32, page_size: u32) -> Result<serde_json::Value, String> {
    let client = Client::builder()
        .timeout(Duration::from_secs(15))
        .user_agent(concat!("wsldock/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| format!("创建 HTTP 客户端失败: {}", e))?;

    let url = format!(
        "https://hub.docker.com/v2/search/repositories/?query={}&page={}&page_size={}",
        urlencode(query), page, page_size
    );
    let resp = client
        .get(&url)
        .send()
        .map_err(|e| format!("请求 Docker Hub 失败: {}", e))?
        .error_for_status()
        .map_err(|e| format!("Docker Hub 返回错误: {}", e))?;

    let data: HubSearchResponse = resp
        .json()
        .map_err(|e| format!("解析 Docker Hub 响应失败: {}", e))?;

    let results: Vec<serde_json::Value> = data
        .results
        .into_iter()
        .filter(|r| !r.repo_name.is_empty())
        .map(|r| {
            json!({
                "name": r.repo_name,
                "description": r.short_description,
                "stars": r.star_count,
                "pulls": r.pull_count,
                "official": r.is_official,
                "updated": r.last_updated,
            })
        })
        .collect();

    Ok(json!({
        "query": query,
        "count": data.count,
        "hasMore": data.next.is_some(),
        "results": results,
    }))
}

/// 搜索公共镜像。`stars` / `pulls` 由 Docker Hub 返回，前端据此筛选热门镜像。
#[tauri::command]
pub async fn dockerhub_search(
    query: String,
    page: Option<u32>,
    page_size: Option<u32>,
) -> ApiResponse<serde_json::Value> {
    let q = query.trim();
    if q.is_empty() {
        return Err(ApiError::new("HUB_QUERY_EMPTY", "请输入搜索关键词"));
    }
    if q.chars().count() > 128 {
        return Err(ApiError::new("HUB_QUERY_TOO_LONG", "搜索关键词不能超过 128 个字符"));
    }
    if q.chars().any(|c| c.is_control()) {
        return Err(ApiError::new("HUB_QUERY_INVALID", "搜索关键词包含非法字符"));
    }
    let page = page.unwrap_or(1).clamp(1, 20);
    let page_size = page_size.unwrap_or(20).clamp(1, 50);

    let q = q.to_string();
    match run_blocking(move || search(&q, page, page_size)).await {
        Ok(v) => ok(v),
        Err(e) => Err(
            ApiError::new("HUB_SEARCH_FAILED", "搜索 Docker Hub 失败")
                .with_detail(e)
                .retryable(true),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_search_payload_with_missing_fields() {
        let raw = json!({
            "count": 2,
            "next": null,
            "results": [
                {
                    "repo_name": "library/nginx",
                    "short_description": "Official build of Nginx.",
                    "star_count": 17000,
                    "pull_count": 1000000000,
                    "is_official": true,
                    "last_updated": "2026-12-01T00:00:00Z"
                },
                { "repo_name": "someuser/image", "star_count": 3 }
            ]
        });
        let data: HubSearchResponse = serde_json::from_value(raw).unwrap();
        assert_eq!(data.count, 2);
        assert_eq!(data.results.len(), 2);
        assert_eq!(data.results[0].repo_name, "library/nginx");
        assert_eq!(data.results[0].pull_count, 1_000_000_000);
        assert!(data.results[0].is_official);
        assert_eq!(data.results[1].short_description, "");
        assert_eq!(data.results[1].pull_count, 0);
    }

    #[test]
    fn encodes_query_bytes() {
        assert_eq!(urlencode("c++ redis"), "c%2B%2B%20redis");
        assert_eq!(urlencode("中文"), "%E4%B8%AD%E6%96%87");
    }
}
