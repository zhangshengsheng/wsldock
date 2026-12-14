//! 统一的命令执行层：负责在 Windows 上调用 `wsl.exe`，并正确处理其输出编码。
//!
//! `wsl.exe` 在某些调用方式下输出为 UTF-16LE（字节流中每隔一个字节为 0），
//! 若按 UTF-8 解码会得到带空格的乱码。这里统一做自动检测与解码。

use std::process::{Command, Output, Stdio};
#[cfg(windows)]
use std::os::windows::process::CommandExt;

/// 隐藏子进程控制台窗口（CREATE_NO_WINDOW = 0x08000000）
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x08000000;

/// 构建一个不弹出控制台窗口的 Command（Windows 上隐藏黑框）
pub fn silent_command(program: &str) -> Command {
    let mut c = Command::new(program);
    #[cfg(windows)]
    c.creation_flags(CREATE_NO_WINDOW);
    c
}

/// 一条命令执行结果
#[derive(Debug, Clone)]
pub struct CmdOutcome {
    pub success: bool,
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

impl CmdOutcome {
    pub fn combined(&self) -> String {
        let mut s = String::new();
        if !self.stdout.is_empty() {
            s.push_str(&self.stdout);
        }
        if !self.stderr.is_empty() {
            if !s.is_empty() && !s.ends_with('\n') {
                s.push('\n');
            }
            s.push_str(&self.stderr);
        }
        s
    }
}

/// 自动检测字节流编码并解码为 String。
/// - 若存在 UTF-16LE BOM (FF FE) 或空字节占比过高 → 按 UTF-16LE 解码
/// - 否则按 UTF-8 解码（失败则退回 lossy）
pub fn decode_wsl_bytes(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return String::new();
    }

    let has_bom = bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0xFE;
    // UTF-16LE 的 ASCII 文本中，每个字符的【高字节（奇数位）】为 0。
    // 统计奇数位为 0 的比例（注意 i+1 需小于 len）。
    let sample_len = bytes.len().min(512);
    let odd_indices = (0..sample_len).filter(|&i| i + 1 < bytes.len() && (i % 2) == 1);
    let odd_count = (0..sample_len).filter(|&i| i + 1 < bytes.len() && (i % 2) == 1).count();
    let odd_zeros = odd_indices.filter(|&i| bytes[i] == 0).count();
    let looks_utf16 = odd_count > 0 && (odd_zeros as f32 / odd_count as f32) > 0.5;

    if has_bom || looks_utf16 {
        let start = if has_bom { 2 } else { 0 };
        decode_utf16_le(&bytes[start..])
    } else {
        let utf8 = String::from_utf8_lossy(bytes).into_owned();
        // 启发式漏网场景：无 BOM 的【纯中文】UTF-16LE 输出（如 wsl -t 的
        // 「操作已完成」）。中文字符的奇数位字节大多非 0，上面的比例检测
        // 会失手。此时按 UTF-8 解码会出现替换符（U+FFFD）——改按 UTF-16LE
        // 再解一次，取替换符更少的结果。
        if utf8.contains('\u{FFFD}') && bytes.len() % 2 == 0 {
            let utf16 = decode_utf16_le(bytes);
            if utf16.matches('\u{FFFD}').count() < utf8.matches('\u{FFFD}').count() {
                return utf16;
            }
        }
        utf8
    }
}

/// 按 UTF-16LE 解码（lossy），并去掉结尾补齐的空字符。
fn decode_utf16_le(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    String::from_utf16_lossy(&units)
        .trim_end_matches('\0')
        .to_string()
}

fn outcome_from(output: Output) -> CmdOutcome {
    CmdOutcome {
        success: output.status.success(),
        code: output.status.code(),
        stdout: decode_wsl_bytes(&output.stdout),
        stderr: decode_wsl_bytes(&output.stderr),
    }
}

/// 直接运行一个 Windows 程序（如 `wsl.exe`），捕获全部输出。
pub fn run_program(program: &str, args: &[&str]) -> CmdOutcome {
    match silent_command(program).args(args).output() {
        Ok(out) => outcome_from(out),
        Err(e) => CmdOutcome {
            success: false,
            code: None,
            stdout: String::new(),
            stderr: format!("无法启动 {}: {}", program, e),
        },
    }
}

/// 在指定的 WSL 发行版中以 root 执行一段 shell 脚本。
///
/// 不能把脚本直接作为 `bash -lc <script>` 的参数传递：多行脚本经过
/// Windows → wsl.exe 的命令行组装后，`$变量` / `for` 循环会被破坏
/// （实测 `$M`、`$F1` 变为空串）。这里先写入 Windows 临时文件，
/// 再用 `/mnt/<盘符>/...` 路径交给 WSL 内的 bash 执行。
pub fn run_in_distro(distro: &str, script: &str) -> CmdOutcome {
    run_script_in_distro(distro, true, script)
}

/// `C:\Users\x\a.sh` -> `/mnt/c/Users/x/a.sh`
fn win_path_to_wsl(path: &std::path::Path) -> String {
    let s = path.to_string_lossy().replace('\\', "/");
    let bytes = s.as_bytes();
    if bytes.len() > 2 && bytes[1] == b':' {
        let drive = (bytes[0] as char).to_ascii_lowercase();
        return format!("/mnt/{}/{}", drive, &s[3..]);
    }
    s
}

fn run_script_in_distro(distro: &str, as_root: bool, script: &str) -> CmdOutcome {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);

    let path = std::env::temp_dir().join(format!(
        "wsldock-script-{}-{}.sh",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let body = script.replace("\r\n", "\n");
    if let Err(e) = std::fs::write(&path, body) {
        return CmdOutcome {
            success: false,
            code: None,
            stdout: String::new(),
            stderr: format!("写入临时脚本失败: {}", e),
        };
    }

    let wsl_path = win_path_to_wsl(&path);
    let mut args = vec!["-d", distro];
    if as_root {
        args.extend_from_slice(&["-u", "root"]);
    }
    args.extend_from_slice(&["--", "bash", &wsl_path]);
    let out = run_program("wsl.exe", &args);
    let _ = std::fs::remove_file(&path);
    out
}

/// 以当前默认用户登录 WSL 执行命令（用于 docker 等无需 root 的场景）。
pub fn run_in_distro_as_user(distro: &str, script: &str) -> CmdOutcome {
    run_script_in_distro(distro, false, script)
}

/// 流式运行命令：逐步把输出行通过回调推送给 UI（用于安装向导显示进度）。
/// 注意：这里是简化实现，执行完毕后一次性回调全部内容；UI 侧按行展示。
pub fn run_program_streaming<F>(program: &str, args: &[&str], mut on_line: F) -> CmdOutcome
where
    F: FnMut(&str),
{
    let out = run_program(program, args);
    for line in out.combined().lines() {
        on_line(line);
    }
    out
}

/// 流式在发行版中执行脚本。
pub fn run_in_distro_streaming<F>(distro: &str, script: &str, mut on_line: F) -> CmdOutcome
where
    F: FnMut(&str),
{
    let out = run_in_distro(distro, script);
    for line in out.combined().lines() {
        on_line(line);
    }
    out
}

/// 静默探测命令是否可用（继承 stdin 关闭，避免卡住）。
pub fn probe(program: &str, args: &[&str]) -> bool {
    match silent_command(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
    {
        Ok(s) => s.success(),
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utf16le(s: &str) -> Vec<u8> {
        s.encode_utf16().flat_map(|u| u.to_le_bytes()).collect()
    }

    #[test]
    fn decode_utf16_with_bom() {
        let mut b = vec![0xFF, 0xFE];
        b.extend_from_slice(&utf16le("操作已完成"));
        assert_eq!(decode_wsl_bytes(&b), "操作已完成");
    }

    #[test]
    fn decode_pure_chinese_utf16_without_bom() {
        // wsl -t 的无 BOM 中文输出：启发式按奇数位空字节判断不出 UTF-16，
        // 必须靠「替换符更少」回退解出正确文本
        let b = utf16le("操作已完成");
        assert_eq!(decode_wsl_bytes(&b), "操作已完成");
    }

    #[test]
    fn decode_plain_utf8_untouched() {
        assert_eq!(decode_wsl_bytes(b"hello world\n"), "hello world\n");
    }

    #[test]
    fn decode_utf8_chinese_untouched() {
        let b = "操作已完成".as_bytes().to_vec();
        assert_eq!(decode_wsl_bytes(&b), "操作已完成");
    }

    #[test]
    fn decode_utf16_trailing_nulls_stripped() {
        let mut b = utf16le("ok");
        b.extend_from_slice(&[0, 0, 0, 0]);
        assert_eq!(decode_wsl_bytes(&b), "ok");
    }
}
