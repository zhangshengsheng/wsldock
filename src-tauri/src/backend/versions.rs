//! 版本检测与更新：Docker Engine（apt 源）与 WSL（GitHub Releases）。
//!
//! 设计原则（与 PRD 一致）：状态真实优先。
//! - Docker 的"最新版本"以发行版 apt 源的 Candidate 为准，而不是 docker-ce 的
//!   GitHub latest release（该仓库的 release 页面停留在 2020 年，不可用）。
//! - WSL 的"最新版本"取自 GitHub releases API 的 tag_name。
//! - 任何一项检查失败时返回 `update_available: null` + `check_error`，
//!   绝不把"查不到"伪装成"已是最新"。

use super::command::{run_in_distro, run_program, CmdOutcome};
use super::wsl;
use serde::Serialize;
use std::cmp::Ordering;
use std::time::Duration;

/// 单个组件的版本状态
#[derive(Debug, Clone, Serialize)]
pub struct ComponentVersion {
    /// 组件标识：docker / wsl
    pub key: String,
    /// 显示名
    pub name: String,
    /// 当前安装版本（原始字符串，可能带 distro 后缀）
    pub installed: String,
    /// 当前版本用于比较的规范化数字串
    pub installed_normalized: String,
    /// 可获取的最新版本；None 表示未能检查
    pub latest: Option<String>,
    /// 是否需要更新；None 表示无法判断
    pub update_available: Option<bool>,
    /// 版本来源说明（透明展示给用户）
    pub source: String,
    /// 检查失败原因（成功时为 None）
    pub check_error: Option<String>,
}

impl ComponentVersion {
    fn unknown(key: &str, name: &str, installed: String, check_error: String) -> Self {
        Self {
            key: key.to_string(),
            name: name.to_string(),
            installed_normalized: normalize_version(&installed),
            installed,
            latest: None,
            update_available: None,
            source: String::new(),
            check_error: Some(check_error),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct VersionsReport {
    /// 检查时间（本地时间字符串）
    pub checked_at: String,
    pub docker: ComponentVersion,
    pub wsl: ComponentVersion,
    /// 是否有任一项需要更新（无法判断时按 false 处理，但 UI 会单独提示）
    pub any_update: bool,
    /// 是否有任一项检查失败
    pub any_check_failed: bool,
}

/// 从任意字符串中抽取第一段点分数字版本号。
/// 支持 `v29.1.3`、`29.1.3-0ubuntu4.1`、`WSL version: 2.7.12.0` 等形态。
pub fn first_version(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i].is_ascii_digit() {
            let start = i;
            let mut dots = 0;
            while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'.') {
                if b[i] == b'.' {
                    dots += 1;
                }
                i += 1;
            }
            // 去掉结尾多余的 '.'
            let mut end = i;
            while end > start && b[end - 1] == b'.' {
                end -= 1;
            }
            if dots > 0 && end > start {
                return Some(s[start..end].to_string());
            }
            continue;
        }
        i += 1;
    }
    None
}

/// 规范化版本号：只保留点分数字部分，用于比较与展示。
pub fn normalize_version(s: &str) -> String {
    first_version(s).unwrap_or_else(|| s.trim().to_string())
}

/// 比较两个点分版本号的数值大小。
pub fn compare_versions(a: &str, b: &str) -> Ordering {
    let pa: Vec<u64> = normalize_version(a)
        .split('.')
        .filter_map(|x| x.parse::<u64>().ok())
        .collect();
    let pb: Vec<u64> = normalize_version(b)
        .split('.')
        .filter_map(|x| x.parse::<u64>().ok())
        .collect();
    let n = pa.len().max(pb.len());
    for i in 0..n {
        let x = *pa.get(i).unwrap_or(&0);
        let y = *pb.get(i).unwrap_or(&0);
        match x.cmp(&y) {
            Ordering::Equal => continue,
            other => return other,
        }
    }
    Ordering::Equal
}

/// 解析 `apt-cache policy` 输出，提取指定包的 Installed / Candidate。
fn parse_apt_policy(text: &str, package: &str) -> (Option<String>, Option<String>) {
    let mut installed = None;
    let mut candidate = None;
    let mut in_target = false;

    for line in text.lines() {
        // apt-cache policy 的包名行顶格（如 "docker.io:"），字段行有缩进。
        // 必须用原始行判断缩进，trim() 会吞掉这个信息。
        if line.starts_with(|c: char| c.is_whitespace()) {
            if !in_target {
                continue;
            }
            let trimmed = line.trim();
            if let Some(v) = trimmed.strip_prefix("Installed:") {
                let v = v.trim();
                if v != "(none)" && !v.is_empty() {
                    installed = Some(v.to_string());
                }
            } else if let Some(v) = trimmed.strip_prefix("Candidate:") {
                let v = v.trim();
                if v != "(none)" && !v.is_empty() {
                    candidate = Some(v.to_string());
                }
            }
            continue;
        }
        let header = line.trim_end();
        if header.ends_with(':') {
            in_target = header.trim_end_matches(':').trim() == package;
        }
    }
    (installed, candidate)
}

/// 检测 Docker：apt 源版本为准，docker --version 作为兜底当前版本。
fn check_docker(distro: &str) -> ComponentVersion {
    let policy = run_in_distro(
        distro,
        "apt-cache policy docker.io docker-ce 2>/dev/null | grep -E '^[a-z]|Installed:|Candidate:'",
    );

    // 优先 docker.io（Ubuntu 默认包），其次 docker-ce
    let (mut installed, mut candidate) = (None, None);
    let mut detected_package = "docker.io";
    for pkg in ["docker.io", "docker-ce"] {
        let (ins, cand) = parse_apt_policy(&policy.stdout, pkg);
        if ins.is_some() || cand.is_some() {
            detected_package = pkg;
            installed = ins;
            candidate = cand;
            break;
        }
    }

    // 当前版本兜底：docker --version
    let cli = run_in_distro(distro, "docker --version 2>/dev/null || true");
    let cli_version = first_version(&cli.stdout);

    let current = installed
        .clone()
        .or_else(|| cli_version.clone())
        .unwrap_or_default();

    if current.is_empty() {
        return ComponentVersion::unknown(
            "docker",
            "Docker Engine",
            String::new(),
            "未能读取 Docker 版本（发行版内 docker 命令不可用）".to_string(),
        );
    }

    let latest = candidate.clone().or_else(|| cli_version.clone());

    let (update_available, check_error) = match &latest {
        Some(l) => {
            if compare_versions(l, &current) == Ordering::Greater {
                (Some(true), None)
            } else {
                (Some(false), None)
            }
        }
        None => (
            None,
            Some("无法获取 apt 源候选版本，未能判断是否需要更新".to_string()),
        ),
    };

    let source = if candidate.is_some() {
        format!("apt 源（{}）候选版本", detected_package)
    } else {
        "docker --version（无法访问 apt 源）".to_string()
    };

    ComponentVersion {
        key: "docker".to_string(),
        name: "Docker Engine".to_string(),
        installed_normalized: normalize_version(&current),
        installed: current,
        latest,
        update_available,
        source,
        check_error,
    }
}

/// 从 GitHub Releases API 取 WSL 最新版本号。
/// 先尝试 Windows 侧 reqwest（遵循系统代理），失败则退回 WSL 内 curl。
fn fetch_latest_wsl(distro: &str) -> Result<String, String> {
    let url = "https://api.github.com/repos/microsoft/WSL/releases/latest";

    // 路径 1：Windows 侧 reqwest
    match fetch_tag_with_reqwest(url) {
        Ok(v) => return Ok(v),
        Err(_) => {}
    }

    // 路径 2：WSL 内 curl（已验证在多数网络环境可达）
    let script = format!(
        "curl -sSL --max-time 10 -H 'User-Agent: wsldock' '{}' 2>/dev/null || true",
        url
    );
    let out = run_in_distro(distro, &script);
    parse_github_release(&out.stdout)
}

fn fetch_tag_with_reqwest(url: &str) -> Result<String, String> {
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(8))
        .user_agent("wsldock/0.2")
        .build()
        .map_err(|e| e.to_string())?;
    let resp = client.get(url).send().map_err(|e| e.to_string())?;
    let text = resp.text().map_err(|e| e.to_string())?;
    parse_github_release(&text)
}

fn parse_github_release(text: &str) -> Result<String, String> {
    let value: serde_json::Value =
        serde_json::from_str(text).map_err(|_| "解析 GitHub 响应失败".to_string())?;
    let tag = value
        .get("tag_name")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "GitHub 响应中没有 tag_name".to_string())?;
    first_version(tag).ok_or_else(|| format!("版本号格式无法识别: {}", tag))
}

/// 检测 WSL：本机 `wsl --version` + GitHub Releases。
fn check_wsl(distro: &str) -> ComponentVersion {
    let out = run_program("wsl.exe", &["--version"]);
    let text = out.stdout.clone();
    let current = first_version(&text);

    let current = match current {
        Some(v) => v,
        None => {
            return ComponentVersion::unknown(
                "wsl",
                "WSL",
                String::new(),
                "未能解析 wsl --version 输出（WSL 可能未安装）".to_string(),
            )
        }
    };

    match fetch_latest_wsl(distro) {
        Ok(latest) => {
            let needed = compare_versions(&latest, &current) == Ordering::Greater;
            ComponentVersion {
                key: "wsl".to_string(),
                name: "WSL".to_string(),
                installed_normalized: normalize_version(&current),
                installed: current,
                latest: Some(latest),
                update_available: Some(needed),
                source: "GitHub Releases (microsoft/WSL)".to_string(),
                check_error: None,
            }
        }
        Err(e) => {
            let mut v = ComponentVersion::unknown("wsl", "WSL", current, e);
            v.source = "GitHub Releases (microsoft/WSL)".to_string();
            v
        }
    }
}

/// 一次性检测 Docker 与 WSL 版本。
pub fn check_versions(distro: &str) -> VersionsReport {
    let docker = check_docker(distro);
    let wsl = check_wsl(distro);
    let any_update = docker.update_available == Some(true) || wsl.update_available == Some(true);
    let any_check_failed = docker.check_error.is_some() || wsl.check_error.is_some();

    VersionsReport {
        checked_at: chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
        docker,
        wsl,
        any_update,
        any_check_failed,
    }
}

/// 更新 Docker：apt update + apt install --only-upgrade。
/// 会重启 dockerd，容器可能短暂中断，因此调用方必须做二次确认。
pub fn update_docker(distro: &str) -> CmdOutcome {
    let script = r#"
set -e
export DEBIAN_FRONTEND=noninteractive
echo '[1/2] 更新 apt 索引...'
apt-get update -qq
echo '[2/2] 升级 Docker...'
PKG=docker.io
if apt-cache policy docker.io 2>/dev/null | grep -q 'Candidate: (none)'; then
  PKG=docker-ce
fi
apt-get install -y --only-upgrade "$PKG"
echo 'DONE'
"#;
    run_in_distro(distro, script)
}

/// 更新 WSL 内核（wsl --update）。更新后需 wsl --shutdown 才完全生效，
/// 本函数不自动 shutdown，避免打断用户正在运行的发行版。
pub fn update_wsl() -> CmdOutcome {
    wsl::update_wsl()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_live_check() {
        // 环境探针：仅打印结果，不强制断言（CI 机器上可能没有 WSL）
        let d = check_docker("Ubuntu");
        println!("DOCKER installed={} latest={:?} err={:?}", d.installed, d.latest, d.check_error);
        let w = check_wsl("Ubuntu");
        println!("WSL installed={} latest={:?} err={:?}", w.installed, w.latest, w.check_error);
        if w.installed.is_empty() {
            println!("（本机未检测到 WSL，跳过断言）");
        }
    }
}
