//! Docker Compose 项目管理：经发行版内的 `docker compose` CLI 执行。
//!
//! 文件路径/内容由 base64 经 shell 传输，避免引号与特殊字符转义问题。

use super::command::{run_in_distro, run_in_distro_streaming, CmdOutcome};

/// shell 单引号安全包装
fn sq(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// 检查发行版内 compose 插件是否可用（docker compose version）
pub fn compose_available(distro: &str) -> bool {
    run_in_distro(distro, "docker compose version >/dev/null 2>&1").success
}

/// 自动安装 compose 插件（带流式日志）。
/// 优先 Ubuntu 仓库的 docker-compose-v2（提供 `docker compose` CLI 插件），
/// 失败再尝试 Docker 官方 apt 仓库的 docker-compose-plugin，装完验证可用性。
pub fn install_compose_plugin<F>(distro: &str, mut log: F) -> CmdOutcome
where
    F: FnMut(&str),
{
    log(&format!("[1/4] 更新 apt 索引（发行版: {}）...", distro));
    let r1 = run_in_distro_streaming(
        distro,
        "export DEBIAN_FRONTEND=noninteractive; apt-get update -y 2>&1 | tail -3",
        |l| log(l),
    );
    if !r1.success {
        return r1;
    }

    log("[2/4] 安装 docker-compose-v2（Ubuntu 仓库）...");
    let r2 = run_in_distro_streaming(
        distro,
        "export DEBIAN_FRONTEND=noninteractive; apt-get install -y docker-compose-v2 2>&1 | tail -5",
        |l| log(l),
    );

    if !r2.success {
        log("docker-compose-v2 不可用，尝试 Docker 官方仓库的 docker-compose-plugin...");
        let r2b = run_in_distro_streaming(
            distro,
            "export DEBIAN_FRONTEND=noninteractive; apt-get install -y docker-compose-plugin 2>&1 | tail -5",
            |l| log(l),
        );
        if !r2b.success {
            return CmdOutcome {
                success: false,
                code: Some(1),
                stdout: String::new(),
                stderr: "两种安装源均失败：请确认发行版 apt 源可用（Ubuntu 22.04+ 的 universe 仓库含 docker-compose-v2）".to_string(),
            };
        }
    }

    log("[3/4] 验证 docker compose 插件...");
    let v = run_in_distro(distro, "docker compose version 2>&1");
    let ver = v.combined().trim().to_string();
    log(&ver);

    log("[4/4] 完成");
    CmdOutcome {
        success: v.success,
        code: if v.success { Some(0) } else { Some(1) },
        stdout: ver,
        stderr: String::new(),
    }
}

/// compose 文件内容（读）。路径为发行版内路径。
pub fn read_compose_file(distro: &str, path: &str) -> Result<String, String> {
    let out = run_in_distro(
        distro,
        &format!("if [ -f {} ]; then base64 -w0 {}; else echo __NOT_FOUND__; fi", sq(path), sq(path)),
    );
    let text = out.stdout.trim();
    if text.contains("__NOT_FOUND__") {
        return Err(format!("文件不存在: {}", path));
    }
    if !out.success {
        return Err(out.combined());
    }
    decode_base64(text).ok_or_else(|| "解码文件内容失败".to_string())
}

/// 保存 compose 文件（写）。内容经 base64 传输。
/// 路径为发行版内路径：Windows 盘符路径（如 C:/...）在 WSL 内会被当成相对目录，
/// 静默创建出畸形目录写错位置（Git Bash 的 MSYS 路径转换常导致此问题），故显式拒绝。
pub fn write_compose_file(distro: &str, path: &str, content: &str) -> Result<(), String> {
    let bytes = path.trim().as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(format!(
            "compose 文件路径必须是发行版内路径（如 /home/user/compose.yaml），收到 Windows 路径: {}。若从 Git Bash 传参，请以 MSYS_NO_PATHCONV=1 运行或用 JSON 参数调用",
            path
        ));
    }
    let b64 = encode_base64(content.as_bytes());
    let dir = match path.rfind('/') {
        Some(p) => &path[..p],
        None => ".",
    };
    let script = format!(
        "mkdir -p {} && printf '%s' {} | base64 -d > {} && echo __WROTE__",
        sq(dir),
        sq(&b64),
        sq(path)
    );
    let out = run_in_distro(distro, &script);
    if out.stdout.contains("__WROTE__") {
        Ok(())
    } else {
        Err(out.combined())
    }
}

/// 目录条目（供 Compose 文件/目录选择器使用）。
#[derive(Debug, Clone, serde::Serialize)]
pub struct ComposeDirEntry {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    /// 修改时间（Unix 时间戳，秒）
    pub mtime: i64,
    /// 是否可能是 compose 相关文件（.yaml/.yml/.env）
    pub is_compose: bool,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct ComposeDirListing {
    /// 实际列出的绝对路径（~ 已展开）
    pub path: String,
    pub parent: Option<String>,
    pub home: String,
    pub entries: Vec<ComposeDirEntry>,
}

fn resolve_home(distro: &str) -> Result<String, String> {
    let out = run_in_distro(distro, "printf %s \"$HOME\"");
    let home = out.stdout.trim().to_string();
    if !out.success || home.is_empty() {
        return Err("无法获取发行版内用户主目录".to_string());
    }
    Ok(home)
}

fn normalize_path(raw: &str, home: &str) -> Result<String, String> {
    let p = raw.trim();
    if p.is_empty() || p == "~" {
        return Ok(home.to_string());
    }
    if p.starts_with("~/") {
        return Ok(format!("{}/{}", home.trim_end_matches('/'), &p[2..]));
    }
    let bytes = p.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(format!("请使用发行版内路径（如 /home/user/stack），收到 Windows 路径: {}", p));
    }
    if !p.starts_with('/') {
        return Ok(format!("{}/{}", home.trim_end_matches('/'), p));
    }
    Ok(p.to_string())
}

/// 列出发行版内的一个目录，用于选择 compose 文件或保存目录。
pub fn list_dir(distro: &str, raw_path: Option<&str>) -> Result<ComposeDirListing, String> {
    let home = resolve_home(distro)?;
    let path = normalize_path(raw_path.unwrap_or(""), &home)?;
    let script = format!(
        "cd {} 2>/dev/null || exit 9; pwd; find . -mindepth 1 -maxdepth 1 -printf '%y\\t%s\\t%T@\\t%f\\n' 2>/dev/null | head -800",
        sq(&path)
    );
    let out = run_in_distro(distro, &script);
    if out.code == Some(9) || !out.success {
        return Err(format!("目录不存在或不可访问: {}", path));
    }
    let mut lines = out.stdout.lines();
    let resolved = lines.next().unwrap_or(&path).trim().to_string();
    let mut entries = Vec::new();
    for line in lines {
        let mut parts = line.splitn(4, '\t');
        let kind = parts.next().unwrap_or("");
        let size = parts.next().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
        let mtime = parts.next().and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0) as i64;
        let name = parts.next().unwrap_or("").to_string();
        if name.is_empty() || name == "." || name == ".." {
            continue;
        }
        let lower = name.to_ascii_lowercase();
        let is_compose = lower.ends_with(".yaml")
            || lower.ends_with(".yml")
            || lower == ".env"
            || lower.starts_with("docker-compose");
        entries.push(ComposeDirEntry {
            is_dir: kind == "d",
            name,
            size,
            mtime,
            is_compose,
        });
    }
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
    });
    let parent = if resolved == "/" {
        None
    } else {
        resolved.rsplit_once('/').map(|(p, _)| if p.is_empty() { "/".to_string() } else { p.to_string() })
    };
    Ok(ComposeDirListing { path: resolved, parent, home, entries })
}

/// 用 `docker compose config -q` 校验 compose 文件，Err 返回错误详情。
pub fn validate_compose_file(distro: &str, path: &str) -> Result<(), String> {
    let out = run_in_distro(
        distro,
        &format!("cd {} 2>/dev/null && docker compose -f {} config -q 2>&1", sq(path.rsplit_once('/').map(|(d, _)| if d.is_empty() { "/" } else { d }).unwrap_or("/")), sq(path)),
    );
    if out.success {
        Ok(())
    } else {
        let msg = out.combined().trim().to_string();
        Err(if msg.is_empty() { "compose 文件校验未通过".to_string() } else { msg })
    }
}

/// compose 项目服务状态（ps）。
#[derive(Debug, Clone, serde::Serialize)]
pub struct ComposeService {
    pub name: String,
    pub image: String,
    pub state: String,
    pub ports: String,
}

/// 查询 compose 项目状态。`project` 为空时按 `-f file` 执行。
pub fn compose_ps(distro: &str, file: &str, project: &str) -> Result<Vec<ComposeService>, String> {
    let scope = compose_scope(file, project);
    let script = format!("docker compose {} ps --all --format json 2>/dev/null", scope);
    let out = run_in_distro(distro, &script);
    let mut list = Vec::new();
    for line in out.stdout.lines() {
        let line = line.trim();
        if line.is_empty() || !line.starts_with('{') {
            continue;
        }
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(line) {
            list.push(ComposeService {
                name: v.get("Name").or_else(|| v.get("Service")).and_then(|x| x.as_str()).unwrap_or("").to_string(),
                image: v.get("Image").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                state: v.get("State").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                ports: v.get("Publishers").and_then(|x| x.as_array()).map(|arr| {
                    arr.iter()
                        .filter_map(|p| {
                            let target = p.get("Target").and_then(|x| x.as_u64())?;
                            let published = p.get("PublishedPort").and_then(|x| x.as_u64()).unwrap_or(0);
                            if published > 0 { Some(format!("{}:{}", published, target)) } else { None }
                        })
                        .collect::<Vec<_>>()
                        .join(", ")
                }).unwrap_or_default(),
            });
        }
    }
    Ok(list)
}

/// compose up -d（后台构建并启动）。
pub fn compose_up<F>(distro: &str, file: &str, project: &str, mut log: F) -> CmdOutcome
where
    F: FnMut(&str),
{
    let scope = compose_scope(file, project);
    run_in_distro_streaming_lines(
        distro,
        &format!("docker compose {} up -d --build 2>&1", scope),
        &mut log,
    )
}

/// compose down（停止并移除，保留数据卷）。
pub fn compose_down<F>(distro: &str, file: &str, project: &str, mut log: F) -> CmdOutcome
where
    F: FnMut(&str),
{
    let scope = compose_scope(file, project);
    run_in_distro_streaming_lines(
        distro,
        &format!("docker compose {} down 2>&1", scope),
        &mut log,
    )
}

/// compose restart。
pub fn compose_restart<F>(distro: &str, file: &str, project: &str, mut log: F) -> CmdOutcome
where
    F: FnMut(&str),
{
    let scope = compose_scope(file, project);
    run_in_distro_streaming_lines(
        distro,
        &format!("docker compose {} restart 2>&1", scope),
        &mut log,
    )
}

/// 组合 -f / -p 参数。
fn compose_scope(file: &str, project: &str) -> String {
    let mut s = String::new();
    if !file.trim().is_empty() {
        s.push_str(&format!("-f {} ", sq(file.trim())));
    }
    if !project.trim().is_empty() {
        s.push_str(&format!("-p {} ", sq(project.trim())));
    }
    s
}

/// 在发行版执行脚本并逐行回调（组合命令输出）。
fn run_in_distro_streaming_lines<F: FnMut(&str)>(distro: &str, script: &str, log: &mut F) -> CmdOutcome {
    let out = run_in_distro(distro, script);
    for line in out.combined().lines() {
        if !line.trim().is_empty() {
            log(line);
        }
    }
    out
}

fn encode_base64(data: &[u8]) -> String {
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

fn decode_base64(s: &str) -> Option<String> {
    let s: Vec<u8> = s.bytes().filter(|b| !b" \t\r\n".contains(b)).collect();
    let val = |c: u8| -> Option<u32> {
        match c {
            b'A'..=b'Z' => Some((c - b'A') as u32),
            b'a'..=b'z' => Some((c - b'a' + 26) as u32),
            b'0'..=b'9' => Some((c - b'0' + 52) as u32),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    };
    let mut out = Vec::with_capacity(s.len() / 4 * 3);
    for chunk in s.chunks(4) {
        if chunk.len() < 2 {
            return None;
        }
        let mut n = 0u32;
        for (i, c) in chunk.iter().enumerate() {
            if *c == b'=' {
                break;
            }
            n |= val(*c)? << (18 - 6 * i);
        }
        out.push((n >> 16) as u8);
        if chunk.len() > 2 && chunk[2] != b'=' {
            out.push((n >> 8) as u8);
        }
        if chunk.len() > 3 && chunk[3] != b'=' {
            out.push(n as u8);
        }
    }
    String::from_utf8(out).ok()
}

