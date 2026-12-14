//! 流式通道：交互式终端（HTTP Upgrade 劫持）/ 日志跟随 / 事件流。
//!
//! reqwest blocking 的 Response 一旦进入 read() 无法被外部打断，
//! 所以这三个长连接通道直接用 TcpStream + read timeout 实现，
//! 可通过 AtomicBool 标志干净地停止，不会泄漏线程。

use std::collections::HashMap;
use std::io::{ErrorKind, Read, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

// ==================== 原始 HTTP 辅助 ====================

/// 解析 "http://127.0.0.1:2375" -> ("127.0.0.1", 2375)
fn parse_base(base: &str) -> Result<(String, u16), String> {
    let rest = base
        .strip_prefix("http://")
        .ok_or_else(|| format!("不支持的引擎地址: {}", base))?;
    rest.trim_end_matches('/')
        .rsplit_once(':')
        .map(|(h, p)| Ok((h.to_string(), p.parse::<u16>().map_err(|e| format!("端口错误: {}", e))?)))
        .unwrap_or_else(|| Err(format!("引擎地址缺少端口: {}", base)))
}

fn tcp_connect(base: &str, timeout_ms: u64) -> Result<TcpStream, String> {
    let (host, port) = parse_base(base)?;
    let stream = TcpStream::connect((host.as_str(), port))
        .map_err(|e| format!("连接引擎失败: {}", e))?;
    stream
        .set_read_timeout(Some(Duration::from_millis(timeout_ms)))
        .map_err(|e| e.to_string())?;
    Ok(stream)
}

/// 发送请求并读取响应头。返回 (状态码, 是否 101 升级)。连接继续可用于读 body / 双向流。
fn send_request(stream: &mut TcpStream, head: &str, body: Option<&[u8]>) -> Result<(u16, bool), String> {
    stream.write_all(head.as_bytes()).map_err(|e| format!("发送请求失败: {}", e))?;
    if let Some(b) = body {
        stream.write_all(b).map_err(|e| format!("发送请求体失败: {}", e))?;
    }
    let mut head_bytes = Vec::with_capacity(512);
    let mut byte = [0u8; 1];
    loop {
        match stream.read(&mut byte) {
            Ok(0) => return Err("连接被关闭".to_string()),
            Ok(_) => {
                head_bytes.push(byte[0]);
                if head_bytes.ends_with(b"\r\n\r\n") {
                    break;
                }
                if head_bytes.len() > 16 * 1024 {
                    return Err("响应头过大".to_string());
                }
            }
            Err(e) => return Err(format!("读取响应失败: {}", e)),
        }
    }
    let head_text = String::from_utf8_lossy(&head_bytes).into_owned();
    let first_line = head_text.lines().next().unwrap_or("");
    let code = first_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(0);
    let upgraded = code == 101 || head_text.to_ascii_lowercase().contains("upgrade");
    Ok((code, upgraded))
}

/// 创建执行所需的 HTTP 客户端（一次性请求，用 reqwest 简化 JSON 处理）
fn http_client() -> Result<reqwest::blocking::Client, String> {
    reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| e.to_string())
}

// ==================== 交互式终端 ====================

struct TerminalSession {
    exec_id: String,
    writer: TcpStream,
    stop: Arc<AtomicBool>,
}

static TERMINALS: OnceLock<Mutex<HashMap<String, TerminalSession>>> = OnceLock::new();

fn terminals() -> &'static Mutex<HashMap<String, TerminalSession>> {
    TERMINALS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 打开交互式终端会话。
/// `session_id` 由调用方生成（前端跟踪用）；`on_out` 在独立读线程上被调用。
pub fn open_terminal<F>(
    base: &str,
    container_id: &str,
    shell: &str,
    workdir: Option<&str>,
    user: Option<&str>,
    session_id: &str,
    on_out: F,
) -> Result<(), String>
where
    F: Fn(&str, &[u8]) + Send + 'static,
{
    // 会话已存在则先关旧
    close_terminal(session_id);

    let client = http_client()?;
    let mut body = serde_json::json!({
        "AttachStdin": true,
        "AttachStdout": true,
        "AttachStderr": true,
        "Tty": true,
        "Cmd": [if shell.trim().is_empty() { "/bin/sh" } else { shell.trim() }],
        "OpenStdin": true,
    });
    if let Some(wd) = workdir.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        body["WorkingDir"] = serde_json::Value::String(wd.to_string());
    }
    if let Some(u) = user.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        body["User"] = serde_json::Value::String(u.to_string());
    }
    let resp = client
        .post(format!("{}/containers/{}/exec", base.trim_end_matches('/'), urlencode(container_id)))
        .json(&body)
        .send()
        .map_err(|e| format!("创建 exec 失败: {}", e))?;
    let status = resp.status();
    let text = resp.text().map_err(|e| e.to_string())?;
    if !status.is_success() {
        return Err(format!("创建 exec 失败: {}", text));
    }
    let exec_id = serde_json::from_str::<serde_json::Value>(&text)
        .ok()
        .and_then(|v| v.get("Id").and_then(|x| x.as_str()).map(String::from))
        .ok_or_else(|| "引擎未返回 exec Id".to_string())?;

    // 劫持连接（HTTP Upgrade）
    let (host, port) = parse_base(base)?;
    let mut stream = tcp_connect(base, 30_000)?;
    let start_body = b"{\"Detach\":false,\"Tty\":true}";
    let head = format!(
        "POST /exec/{}/start HTTP/1.1\r\nHost: {}:{}\r\nContent-Type: application/json\r\nConnection: Upgrade\r\nUpgrade: tcp\r\nContent-Length: {}\r\n\r\n",
        urlencode(&exec_id),
        host,
        port,
        start_body.len()
    );
    let (code, upgraded) = send_request(&mut stream, &head, Some(start_body))?;
    if !(code == 101 || (code == 200 && upgraded) || code == 200) {
        return Err(format!("引擎拒绝终端连接 (HTTP {})", code));
    }
    // 注意：200 时响应头后即 raw 流（Tty=true 无多路复用），与 101 相同处理

    let writer = stream.try_clone().map_err(|e| format!("复制流失败: {}", e))?;
    let stop = Arc::new(AtomicBool::new(false));
    let session_id_owned = session_id.to_string();
    let stop_reader = stop.clone();

    // 读线程：流输出 -> 回调
    std::thread::spawn(move || {
        let mut stream = stream;
        let mut buf = [0u8; 8192];
        loop {
            if stop_reader.load(Ordering::Relaxed) {
                break;
            }
            match stream.read(&mut buf) {
                Ok(0) => break, // EOF：进程退出
                Ok(n) => on_out(&session_id_owned, &buf[..n]),
                Err(ref e) if e.kind() == ErrorKind::WouldBlock || e.kind() == ErrorKind::TimedOut => continue,
                Err(_) => break,
            }
        }
        stop_reader.store(true, Ordering::Relaxed);
    });

    if let Ok(mut map) = terminals().lock() {
        map.insert(session_id.to_string(), TerminalSession { exec_id, writer, stop });
    } else {
        return Err("终端会话表锁不可用，请重试".into());
    }

    Ok(())
}

/// 向终端写输入。
pub fn terminal_input(session_id: &str, data: &[u8]) -> Result<(), String> {
    let mut map = terminals()
        .lock()
        .map_err(|_| "终端会话已断开（锁不可用）".to_string())?;
    if let Some(s) = map.get_mut(session_id) {
        s.writer.write_all(data).map_err(|e| {
            let _ = s.stop.store(true, Ordering::Relaxed);
            format!("会话已断开: {}", e)
        })
    } else {
        Err("终端会话不存在".to_string())
    }
}

/// 调整终端尺寸（通过 exec resize API）。
pub fn terminal_resize(base: &str, session_id: &str, w: u32, h: u32) -> Result<(), String> {
    let exec_id = {
        let map = terminals()
            .lock()
            .map_err(|_| "终端会话已断开（锁不可用）".to_string())?;
        match map.get(session_id) {
            Some(s) => s.exec_id.clone(),
            None => return Err("终端会话不存在".to_string()),
        }
    };
    let client = http_client()?;
    let resp = client
        .post(format!(
            "{}/exec/{}/resize?h={}&w={}",
            base.trim_end_matches('/'),
            urlencode(&exec_id),
            h,
            w
        ))
        .send()
        .map_err(|e| format!("{}", e))?;
    if resp.status().is_success() {
        Ok(())
    } else {
        Err(format!("调整失败: {}", resp.status()))
    }
}

/// 关闭终端会话。
pub fn close_terminal(session_id: &str) {
    if let Ok(mut map) = terminals().lock() {
        if let Some(s) = map.remove(session_id) {
            s.stop.store(true, Ordering::Relaxed);
            let _ = s.writer.shutdown(std::net::Shutdown::Both);
        }
    }
}

/// 会话是否仍存活。
pub fn terminal_alive(session_id: &str) -> bool {
    terminals()
        .lock()
        .map(|map| {
            map.get(session_id)
                .map(|s| !s.stop.load(Ordering::Relaxed))
                .unwrap_or(false)
        })
        .unwrap_or(false)
}

fn urlencode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b'/' => out.push_str("%2F"),
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

// ==================== 日志跟随 ====================

/// 跟随容器日志（follow=1）。阻塞直到 stop 被置位或流关闭。
/// `on_chunk` 收到已清理帧头的文本片段。
pub fn follow_logs<F>(base: &str, id: &str, tail: u32, timestamps: bool, stop: Arc<AtomicBool>, mut on_chunk: F) -> Result<(), String>
where
    F: FnMut(&str),
{
    let mut stream = tcp_connect(base, 500)?;
    let path = format!(
        "/containers/{}/logs?stdout=1&stderr=1&follow=1&tail={}&timestamps={}",
        urlencode(id),
        tail,
        if timestamps { 1 } else { 0 }
    );
    let head = format!(
        "GET {} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n",
        path,
        parse_base(base)?.0
    );
    let (code, _) = send_request(&mut stream, &head, None)?;
    if code != 200 {
        return Err(format!("引擎返回 {}", code));
    }

    let mut carry: Vec<u8> = Vec::new(); // 未完成的帧
    let mut text_buf: Vec<u8> = Vec::new();
    loop {
        if stop.load(Ordering::Relaxed) {
            return Ok(());
        }
        let mut buf = [0u8; 16384];
        match stream.read(&mut buf) {
            Ok(0) => return Ok(()), // 流结束
            Ok(n) => {
                carry.extend_from_slice(&buf[..n]);
                // 解析 8 字节帧（Tty=false 多路复用）；帧头不合法则当纯文本
                let mut i = 0;
                while i < carry.len() {
                    if i + 8 <= carry.len() && (carry[i] == 1 || carry[i] == 2) && carry[i + 1] == 0 {
                        let size = u32::from_be_bytes([carry[i + 4], carry[i + 5], carry[i + 6], carry[i + 7]]) as usize;
                        if i + 8 + size > carry.len() {
                            break; // 帧未到齐
                        }
                        text_buf.extend_from_slice(&carry[i + 8..i + 8 + size]);
                        i += 8 + size;
                    } else {
                        // 无帧头（Tty 容器或旧引擎）：直接把可读部分当文本
                        text_buf.extend_from_slice(&carry[i..]);
                        i = carry.len();
                    }
                }
                carry.drain(..i);
                if !text_buf.is_empty() {
                    on_chunk(&String::from_utf8_lossy(&text_buf));
                    text_buf.clear();
                }
            }
            Err(ref e) if e.kind() == ErrorKind::WouldBlock || e.kind() == ErrorKind::TimedOut => continue,
            Err(_) => return Ok(()),
        }
    }
}

// ==================== 事件流 ====================

/// 订阅引擎事件流。阻塞直到 stop 被置位。`on_event` 收到每条事件的 JSON。
pub fn event_stream<F>(base: &str, stop: Arc<AtomicBool>, mut on_event: F) -> Result<(), String>
where
    F: FnMut(serde_json::Value),
{
    let mut stream = tcp_connect(base, 500)?;
    let head = format!(
        "GET /events HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n",
        parse_base(base)?.0
    );
    let (code, _) = send_request(&mut stream, &head, None)?;
    if code != 200 {
        return Err(format!("引擎返回 {}", code));
    }
    let mut pending: Vec<u8> = Vec::new();
    loop {
        if stop.load(Ordering::Relaxed) {
            return Ok(());
        }
        let mut buf = [0u8; 16384];
        match stream.read(&mut buf) {
            Ok(0) => return Ok(()),
            Ok(n) => {
                pending.extend_from_slice(&buf[..n]);
                while let Some(pos) = pending.iter().position(|&b| b == b'\n') {
                    let line: Vec<u8> = pending.drain(..=pos).collect();
                    let line = String::from_utf8_lossy(&line).trim().to_string();
                    if line.is_empty() {
                        continue;
                    }
                    if let Ok(v) = serde_json::from_str::<serde_json::Value>(&line) {
                        on_event(v);
                    }
                }
            }
            Err(ref e) if e.kind() == ErrorKind::WouldBlock || e.kind() == ErrorKind::TimedOut => continue,
            Err(_) => return Ok(()),
        }
    }
}

// ==================== 全局流会话注册（日志/事件用） ====================

static STREAMS: OnceLock<Mutex<HashMap<String, Arc<AtomicBool>>>> = OnceLock::new();

fn streams() -> &'static Mutex<HashMap<String, Arc<AtomicBool>>> {
    STREAMS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 注册一个可停止的流会话，返回停止标志。
pub fn register_stream(key: &str) -> Arc<AtomicBool> {
    stop_stream(key);
    let stop = Arc::new(AtomicBool::new(false));
    if let Ok(mut map) = streams().lock() {
        map.insert(key.to_string(), stop.clone());
    }
    stop
}

/// 停止流会话（线程在下一个 read timeout 周期内退出）。
pub fn stop_stream(key: &str) {
    if let Ok(mut map) = streams().lock() {
        if let Some(stop) = map.remove(key) {
            stop.store(true, Ordering::Relaxed);
        }
    }
}

/// 流会话是否在运行。
pub fn stream_running(key: &str) -> bool {
    streams()
        .lock()
        .unwrap()
        .get(key)
        .map(|s| !s.load(Ordering::Relaxed))
        .unwrap_or(false)
}
