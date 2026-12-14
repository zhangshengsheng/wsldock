//! wsldock-cli：wsldock 全部功能的命令行入口 + MCP server。
//!
//! 用法：
//!   wsldock-cli <子命令> [参数]        人类可读 / --json 输出
//!   wsldock-cli tools                  列出全部可用工具（即 MCP tools）
//!   wsldock-cli call <tool> '<json>'   直接以 JSON 参数调用工具
//!   wsldock-cli mcp                    启动 MCP server（stdio JSON-RPC）
//!
//! AI 助手接入：在 MCP 配置中注册
//!   { "command": "<路径>/wsldock-cli.exe", "args": ["mcp"] }

use std::io::{BufRead, Write};
use serde_json::{json, Value};
use wsldock_lib::tools;

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    // 只读模式：--read-only 或 WSLDOCK_READ_ONLY=1，CLI / MCP 同时生效
    let read_only_flag = args.iter().any(|a| a == "--read-only");
    if read_only_flag { args.retain(|a| a != "--read-only"); }
    tools::set_read_only(read_only_flag);
    if args.is_empty() {
        print_help();
        std::process::exit(2);
    }
    // 保活会话：WSL2 发行版空闲会被回收（Stopped），导致 Docker API 127.0.0.1:2375
    // 在 CLI 连续调用间掉线。GUI 由 AppState.keepalive 持有常驻进程，CLI 这里在
    // 进程生命期内拉起同样的保活会话，退出时自动回收（Child drop 不杀进程，故显式 kill）。
    let _keepalive = wsldock_lib::backend::wsl::spawn_keepalive(&wsldock_lib::backend::wsl::pick_preferred_distro().unwrap_or_default());
    // 引擎刚被保活会话拉起时需要 1-3 秒监听 2375；等待其就绪，避免首发命令撞上连接失败。
    // 纯本地命令（help/tools/mcp/代理预设等）无需等待，靠 ping 快速判断。
    let needs_engine = !matches!(args[0].as_str(),
        "mcp" | "tools" | "help" | "--help" | "-h" | "distros" | "vhdx" | "vhdx-move"
        | "migrate" | "wsl-shutdown" | "proxy-presets" | "proxy" | "selftest" | "doctor"
        | "probe" | "endpoint" | "dd-detect");
    if needs_engine {
        let client = wsldock_lib::docker::client::DockerClient::default();
        for _ in 0..12 {
            if client.ping().unwrap_or(false) { break; }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
    }
    let code = run(&args);
    if let Some(mut child) = _keepalive { let _ = child.kill(); let _ = child.wait(); }
    std::process::exit(code);
}

fn run(args: &[String]) -> i32 {
    match args[0].as_str() {
        "mcp" => { mcp_main(); 0 }
        "tools" => {
            for (n, d) in tools::TOOLS {
                println!("{:<22} {}", n, d);
            }
            0
        }
        "call" => {
            if args.len() < 2 {
                eprintln!("用法: wsldock-cli call <tool> '<json参数>'");
                return 2;
            }
            let tool = &args[1];
            let arg_json: serde_json::Value = if args.len() >= 3 {
                match serde_json::from_str(&args[2]) {
                    Ok(v) => v,
                    Err(e) => { eprintln!("参数 JSON 解析失败: {}", e); return 2; }
                }
            } else {
                serde_json::json!({})
            };
            match tools::exec_tool(tool, &arg_json) {
                Ok(out) => { println!("{}", out); 0 }
                Err(e) => { eprintln!("✗ {}", e); 1 }
            }
        }
        "help" | "--help" | "-h" => { print_help(); 0 }
        _ => match dispatch(&args) {
            Ok(out) => { println!("{}", out); 0 }
            Err(e) => { eprintln!("✗ {}", e); 1 }
        },
    }
}

fn print_help() {
    println!("wsldock-cli — wsldock 全部功能的命令行 / MCP 入口");
    println!("\n常用子命令:");
    println!("  status                     引擎与 WSL 状态");
    println!("  ps [--all]                 容器列表");
    println!("  start|stop|restart|pause|unpause|kill <容器>");
    println!("  rm <容器> [--force]        删除容器");
    println!("  logs <容器> [--tail N]     查看日志");
    println!("  exec <容器> -- <命令...>   容器内执行命令");
    println!("  run <镜像> [--name N] [-e K=V]... [-p host:container]... [-v vol]... [--restart P]");
    println!("  images                     镜像列表");
    println!("  pull <镜像> / rmi <镜像> [--force]");
    println!("  update-check <镜像>        检测镜像新版本");
    println!("  networks / volumes         网络与卷列表");
    println!("  net-create <名> / net-rm <名> / vol-create <名> / vol-rm <名>");
    println!("  compose ps|up|down|restart -f <yaml>");
    println!("  df / prune <kind>          磁盘统计 / 清理");
    println!("  engine start|stop|restart");
    println!("  distros                    WSL 发行版列表");
    println!("  vhdx [--distro D]          虚拟硬盘信息");
    println!("  vhdx-move <目标目录> [--distro D]");
    println!("  migrate <源> <目标> <tar>  迁移 docker 数据");
    println!("  tools / call <tool> '<json>'   直接调用底层工具");
    println!("\n容器全流程:");
    println!("  clone <容器> <新名> [--no-start]       复制容器");
    println!("  recreate <容器>                       编辑重建容器");
    println!("  rename <容器> <新名>                  重命名");
    println!("  top <容器>                            容器内进程");
    println!("  commit <容器> --repo R [--tag T]      提交为镜像");
    println!("  export <容器> --path <tar>            导出容器");
    println!("  fs ls|cat|rm <容器> <路径>            容器内文件浏览");
    println!("\n镜像全流程:");
    println!("  inspect-image <镜像> / scan <镜像>    镜像详情 / 漏洞扫描");
    println!("  load <tar> / tag <源> --repo R --tag T");
    println!("  push --repo R [--tag T] / build --context DIR --repo R --tag T");
    println!("  export-image <镜像> --path <tar>");
    println!("\n代理 / 系统:");
    println!("  proxy get|set|test [--mirrors a,b] [--prefix T]");
    println!("  proxy-presets / versions-check / info / endpoint <端点> / dd-detect / wsl-shutdown");
    println!("\n测试 / 诊断（供 AI 调用）:");
    println!("  selftest [--mode read|write]  一键自检，返回结构化 PASS/FAIL 报告");
    println!("  doctor                        环境诊断，输出问题清单与修复建议");
    println!("  probe <tool> '<json参数>'     探测单个工具，返回 ok/耗时/结果");
    println!("  diagnostics                   生成脱敏的一键诊断报告");
    println!("\nCompose 插件 / 文件 / 传输:");
    println!("  compose-check / compose-install [--distro D]");
    println!("  compose-read <路径> / compose-write <路径> --content '<内容>'");
    println!("  export-logs <容器> --path <文件> [--tail N]");
    println!("  fs-download <容器> <容器内路径> --dest <本地文件>");
    println!("  fs-upload <容器> <目录> --src <本地文件>");
    println!("  proxy-preview <镜像> --template '<前缀模板>'");
    println!("\n系统 / 维护（部分为破坏性操作）:");
    println!("  install-docker / fix-permission / configure-daemon / create-context");
    println!("  versions-update-docker / versions-update-wsl [--distro D]");
    println!("  wsl-install [--ubuntu] [--location L] / wsl-update");
    println!("  wsl-install-at <发行版> <位置> / wsl-reinstall <发行版>");
    println!("  set-distro <发行版> / dd-migrate <目标> <tar> / dd-uninstall");
    println!("\n  mcp                        启动 MCP server（AI 接入）");
    println!("\n全局:");
    println!("  --json          以 JSON 输出（ps/images/networks/volumes/distros/df 等）");
    println!("  --read-only     只读模式，拒绝一切写操作（等价 WSLDOCK_READ_ONLY=1）");
    println!("  --confirm / -y  破坏性操作的确认门（MCP 需传参数 confirm=true）");
    println!("  --password-stdin 从 stdin 读推送密码（推荐），或设 WSLDOCK_REGISTRY_PASSWORD");
    println!("  注意：--password 明文出现在进程列表，仅作兼容用途");
}

/// CLI 子命令 → 工具调用。
fn dispatch(args: &[String]) -> Result<String, String> {
    let mut json_out = false;
    let mut a: Vec<&str> = Vec::new();
    for x in args {
        if x == "--json" { json_out = true; } else { a.push(x); }
    }
    let cmd = (*a.first().ok_or("缺少子命令")?).to_string();
    let rest: Vec<String> = a[1..].iter().map(|s| s.to_string()).collect();
    let mut j = serde_json::Map::new();

    // 提取 --distro D / --tail N / --force / --all
    let mut pos: Vec<String> = Vec::new();
    let mut i = 0;
    while i < rest.len() {
        match rest[i].as_str() {
            "--distro" => { i += 1; j.insert("distro".into(), serde_json::Value::String(rest.get(i).ok_or("--distro 缺参数")?.clone())); }
            "--tail" => { i += 1; let v: u64 = rest.get(i).ok_or("--tail 缺参数")?.parse().map_err(|_| "--tail 需要数字")?; j.insert("tail".into(), v.into()); }
            "--force" => { j.insert("force".into(), true.into()); }
            "--all" => { j.insert("all".into(), true.into()); }
            "--confirm" | "-y" => { j.insert("confirm".into(), true.into()); }
            "-f" => { i += 1; j.insert("file".into(), serde_json::Value::String(rest.get(i).ok_or("-f 缺参数")?.clone())); }
            "-e" | "--env" => { i += 1; let arr = j.entry("env").or_insert_with(|| serde_json::Value::Array(vec![])); if let serde_json::Value::Array(arr) = arr { arr.push(rest.get(i).ok_or("-e 缺参数")?.clone().into()); } }
            "-p" | "--publish" => { i += 1; let v = rest.get(i).ok_or("-p 缺参数")?; let mut it = v.splitn(2, ':'); let host = it.next().unwrap_or("").to_string(); let container = it.next().unwrap_or(&host).to_string(); let arr = j.entry("ports").or_insert_with(|| serde_json::Value::Array(vec![])); if let serde_json::Value::Array(arr) = arr { arr.push(serde_json::json!({"host": host, "container": container})); } }
            "-v" | "--volume" => { i += 1; let arr = j.entry("volumes").or_insert_with(|| serde_json::Value::Array(vec![])); if let serde_json::Value::Array(arr) = arr { arr.push(rest.get(i).ok_or("-v 缺参数")?.clone().into()); } }
            "--name" => { i += 1; j.insert("name".into(), serde_json::Value::String(rest.get(i).ok_or("--name 缺参数")?.clone())); }
            "--restart" => { i += 1; j.insert("restart".into(), serde_json::Value::String(rest.get(i).ok_or("--restart 缺参数")?.clone())); }
            "--mode" => { i += 1; j.insert("mode".into(), serde_json::Value::String(rest.get(i).ok_or("--mode 缺参数")?.clone())); }
            "--repo" => { i += 1; j.insert("repo".into(), serde_json::Value::String(rest.get(i).ok_or("--repo 缺参数")?.clone())); }
            "--tag" => { i += 1; j.insert("tag".into(), serde_json::Value::String(rest.get(i).ok_or("--tag 缺参数")?.clone())); }
            "--path" => { i += 1; j.insert("path".into(), serde_json::Value::String(rest.get(i).ok_or("--path 缺参数")?.clone())); }
            "--source" => { i += 1; j.insert("source".into(), serde_json::Value::String(rest.get(i).ok_or("--source 缺参数")?.clone())); }
            "--new-name" => { i += 1; j.insert("new_name".into(), serde_json::Value::String(rest.get(i).ok_or("--new-name 缺参数")?.clone())); }
            "--author" => { i += 1; j.insert("author".into(), serde_json::Value::String(rest.get(i).ok_or("--author 缺参数")?.clone())); }
            "--message" => { i += 1; j.insert("message".into(), serde_json::Value::String(rest.get(i).ok_or("--message 缺参数")?.clone())); }
            "--username" => { i += 1; j.insert("username".into(), serde_json::Value::String(rest.get(i).ok_or("--username 缺参数")?.clone())); }
            // --password 走命令行，本机进程列表可见；推荐 --password-stdin 或环境变量
            "--password" => { i += 1; j.insert("password".into(), serde_json::Value::String(rest.get(i).ok_or("--password 缺参数")?.clone())); }
            "--password-stdin" => {
                let mut buf = String::new();
                std::io::stdin().read_line(&mut buf).map_err(|e| format!("读取密码失败: {}", e))?;
                let pw = buf.trim_end_matches(|c| c == '\r' || c == '\n').to_string();
                j.insert("password".into(), serde_json::Value::String(pw));
            }
            "--context" => { i += 1; j.insert("context_dir".into(), serde_json::Value::String(rest.get(i).ok_or("--context 缺参数")?.clone())); }
            "--dockerfile" => { i += 1; j.insert("dockerfile".into(), serde_json::Value::String(rest.get(i).ok_or("--dockerfile 缺参数")?.clone())); }
            "--image" => { i += 1; j.insert("image".into(), serde_json::Value::String(rest.get(i).ok_or("--image 缺参数")?.clone())); }
            "--endpoint" => { i += 1; j.insert("endpoint".into(), serde_json::Value::String(rest.get(i).ok_or("--endpoint 缺参数")?.clone())); }
            "--mirrors" => { i += 1; let arr: Vec<serde_json::Value> = rest.get(i).ok_or("--mirrors 缺参数")?.split(',').filter(|s| !s.is_empty()).map(|s| s.into()).collect(); j.insert("mirrors".into(), serde_json::Value::Array(arr)); }
            "--prefix" => { i += 1; j.insert("prefix".into(), serde_json::Value::String(rest.get(i).ok_or("--prefix 缺参数")?.clone())); }
            "--template" => { i += 1; j.insert("template".into(), serde_json::Value::String(rest.get(i).ok_or("--template 缺参数")?.clone())); }
            "--content" => { i += 1; j.insert("content".into(), serde_json::Value::String(rest.get(i).ok_or("--content 缺参数")?.clone())); }
            "--dest" => { i += 1; j.insert("dest".into(), serde_json::Value::String(rest.get(i).ok_or("--dest 缺参数")?.clone())); }
            "--src" => { i += 1; j.insert("src".into(), serde_json::Value::String(rest.get(i).ok_or("--src 缺参数")?.clone())); }
            "--dir" => { i += 1; j.insert("dir".into(), serde_json::Value::String(rest.get(i).ok_or("--dir 缺参数")?.clone())); }
            "--location" => { i += 1; j.insert("location".into(), serde_json::Value::String(rest.get(i).ok_or("--location 缺参数")?.clone())); }
            "--target" => { i += 1; j.insert("target".into(), serde_json::Value::String(rest.get(i).ok_or("--target 缺参数")?.clone())); }
            "--tar-path" => { i += 1; j.insert("tar_path".into(), serde_json::Value::String(rest.get(i).ok_or("--tar-path 缺参数")?.clone())); }
            "--ubuntu" => { j.insert("ubuntu".into(), true.into()); }
            "--no-start" => { j.insert("start".into(), false.into()); }
            "--" => { pos.extend(rest[i + 1..].iter().map(|s| s.to_string())); break; }
            other => pos.push(other.to_string()),
        }
        i += 1;
    }

    // exec 特殊：<容器> -- cmd...
    let (subject, action) = match cmd.as_str() {
        "status" => ("status", ""),
        "ps" => { j.insert("all".into(), j.get("all").cloned().unwrap_or(false.into())); ("list_containers", "") }
        "start" | "stop" | "restart" | "pause" | "unpause" | "kill" => ("container_action", cmd.as_str()),
        "rm" => ("remove_container", ""),
        "logs" => ("container_logs", ""),
        "exec" => ("exec_in_container", ""),
        "run" => ("run_container", ""),
        "images" => ("list_images", ""),
        "pull" => ("pull_image", ""),
        "rmi" => ("remove_image", ""),
        "update-check" => ("check_image_update", ""),
        "networks" => ("list_networks", ""),
        "net-create" => ("create_network", ""),
        "net-rm" => ("remove_network", ""),
        "volumes" => ("list_volumes", ""),
        "vol-create" => ("create_volume", ""),
        "vol-rm" => ("remove_volume", ""),
        "compose" => {
            let sub = pos.first().ok_or("compose 需要 ps|up|down|restart")?.as_str();
            return match sub {
                "ps" => tools::exec_tool("compose_ps", &Value::Object(j)),
                "up" => tools::exec_tool("compose_up", &Value::Object(j)),
                "down" => tools::exec_tool("compose_down", &Value::Object(j)),
                "restart" => tools::exec_tool("compose_restart", &Value::Object(j)),
                _ => Err("compose 子命令: ps|up|down|restart".into()),
            };
        }
        "df" => ("system_df", ""),
        "prune" => ("prune", ""),
        "engine" => {
            let sub = pos.first().ok_or("engine 需要 start|stop|restart")?.clone();
            j.insert("action".into(), sub.into());
            ("engine_control", "")
        }
        "distros" => ("list_distros", ""),
        "vhdx" => ("vhdx_info", ""),
        "vhdx-move" => {
            let target = pos.first().ok_or("缺少目标目录")?.clone();
            j.insert("target_dir".into(), target.into());
            ("move_vhdx", "")
        }
        "migrate" => {
            if pos.len() < 3 { return Err("migrate 需要 <源发行版> <目标发行版> <tar路径>".into()); }
            j.insert("source".into(), pos[0].clone().into());
            j.insert("target".into(), pos[1].clone().into());
            j.insert("tar_path".into(), pos[2].clone().into());
            ("migrate_docker_data", "")
        }
        // 容器全流程
        "clone" => { j.insert("name".into(), pos.get(1).cloned().unwrap_or_default().into()); ("clone_container", "") }
        "recreate" => ("recreate_container", ""),
        "rename" => { j.insert("new_name".into(), pos.get(1).cloned().unwrap_or_default().into()); ("rename_container", "") }
        "top" => ("container_top", ""),
        "commit" => ("commit_container", ""),
        "export" => ("export_container", ""),
        // 镜像全流程
        "inspect-image" => { j.insert("name".into(), pos.first().cloned().unwrap_or_default().into()); ("inspect_image", "") }
        "export-image" => { j.insert("name".into(), pos.first().cloned().unwrap_or_default().into()); ("export_image", "") }
        "load" => ("load_image", ""),
        "tag" => { j.insert("source".into(), pos.first().cloned().unwrap_or_default().into()); ("tag_image", "") }
        "push" => ("push_image", ""),
        "build" => ("build_image", ""),
        "scan" => { j.insert("image".into(), pos.first().cloned().unwrap_or_default().into()); ("scan_image", "") }
        // 容器文件浏览
        "fs" => {
            let sub = pos.first().map(|s| s.as_str()).unwrap_or("");
            // fs <sub> <容器> [路径]：pos[0]=子命令, pos[1]=容器, pos[2]=路径
            if let Some(id) = pos.get(1) { j.insert("id".into(), id.clone().into()); }
            if let Some(path) = pos.get(2) { j.insert("path".into(), path.clone().into()); }
            return match sub {
                "ls" | "list" => tools::exec_tool("fs_list", &Value::Object(j)),
                "cat" | "read" => tools::exec_tool("fs_read", &Value::Object(j)),
                "rm" | "delete" => tools::exec_tool("fs_delete", &Value::Object(j)),
                _ => Err("fs 子命令: ls|cat|rm".into()),
            };
        }
        // 代理 / 版本 / 端点 / 维护
        "proxy-presets" => ("proxy_presets", ""),
        "proxy" => {
            let sub = pos.first().map(|s| s.as_str()).unwrap_or("");
            return match sub {
                "get" => tools::exec_tool("proxy_get", &Value::Object(j)),
                "set" => tools::exec_tool("proxy_set", &Value::Object(j)),
                "test" => tools::exec_tool("proxy_test", &Value::Object(j)),
                _ => Err("proxy 子命令: get|set|test".into()),
            };
        }
        "versions-check" => ("versions_check", ""),
        "endpoint" => ("engine_set_endpoint", ""),
        "dd-detect" => ("docker_desktop_detect", ""),
        "info" => ("engine_info", ""),
        "wsl-shutdown" => ("wsl_shutdown", ""),
        "selftest" => ("selftest", ""),
        "doctor" => ("doctor", ""),
        "probe" => {
            if pos.is_empty() { return Err("probe 需要 <工具名> ['<json参数>']".into()); }
            j.insert("tool".into(), pos[0].clone().into());
            if pos.len() >= 2 {
                let targs: serde_json::Value = serde_json::from_str(&pos[1]).map_err(|e| format!("参数 JSON 解析失败: {}", e))?;
                j.insert("args".into(), targs);
            }
            ("probe_tool", "")
        }
        // ---- Compose 插件与文件 ----
        "compose-check" => ("compose_check", ""),
        "compose-install" => ("compose_install", ""),
        "compose-read" => {
            if j.get("path").is_none() { j.insert("path".into(), pos.first().ok_or("缺少 compose 文件路径")?.clone().into()); }
            ("compose_read_file", "")
        }
        "compose-write" => {
            if j.get("path").is_none() { j.insert("path".into(), pos.first().ok_or("缺少 compose 文件路径")?.clone().into()); }
            ("compose_write_file", "")
        }
        // ---- 日志 / 容器文件传输 ----
        "export-logs" => {
            j.insert("id".into(), pos.first().ok_or("缺少容器 ID/名称")?.clone().into());
            ("export_container_logs", "")
        }
        "fs-download" => {
            j.insert("id".into(), pos.first().ok_or("缺少容器 ID/名称")?.clone().into());
            j.insert("path".into(), pos.get(1).ok_or("缺少容器内文件路径")?.clone().into());
            ("fs_download", "")
        }
        "fs-upload" => {
            j.insert("id".into(), pos.first().ok_or("缺少容器 ID/名称")?.clone().into());
            if j.get("dir").is_none() { j.insert("dir".into(), pos.get(1).ok_or("缺少目标目录")?.clone().into()); }
            ("fs_upload", "")
        }
        // ---- 代理 / 版本升级 / 诊断 ----
        "proxy-preview" => {
            j.insert("image".into(), pos.first().ok_or("缺少镜像名")?.clone().into());
            if j.get("template").is_none() {
                if let Some(p) = j.get("prefix").cloned() { j.insert("template".into(), p); }
            }
            ("proxy_preview", "")
        }
        "versions-update-docker" => ("versions_update_docker", ""),
        "versions-update-wsl" => ("versions_update_wsl", ""),
        "diagnostics" => ("diagnostics_run", ""),
        // ---- 系统安装 / 配置 ----
        "wsl-install" => ("wsl_install", ""),
        "wsl-update" => ("wsl_update", ""),
        "install-docker" => ("install_docker", ""),
        "fix-permission" => ("fix_permission", ""),
        "configure-daemon" => ("configure_daemon", ""),
        "create-context" => ("create_context", ""),
        "set-distro" => {
            j.insert("distro".into(), pos.first().ok_or("缺少发行版名")?.clone().into());
            ("set_distro", "")
        }
        "wsl-install-at" => {
            j.insert("distro".into(), pos.first().ok_or("缺少发行版名")?.clone().into());
            if j.get("location").is_none() { j.insert("location".into(), pos.get(1).ok_or("缺少安装位置")?.clone().into()); }
            ("wsl_install_at_location", "")
        }
        "wsl-reinstall" => {
            j.insert("distro".into(), pos.first().ok_or("缺少发行版名")?.clone().into());
            ("wsl_reinstall", "")
        }
        // ---- Docker Desktop 迁移 / 卸载 ----
        "dd-migrate" => {
            if j.get("target").is_none() { j.insert("target".into(), pos.first().ok_or("缺少目标发行版")?.clone().into()); }
            if j.get("tar_path").is_none() { j.insert("tar_path".into(), pos.get(1).ok_or("缺少 tar 路径")?.clone().into()); }
            ("dd_migrate", "")
        }
        "dd-uninstall" => ("dd_uninstall", ""),
        other => return Err(format!("未知子命令 {}（help 查看用法）", other)),
    };

    match subject {
        "container_action" => {
            let id = pos.first().ok_or("缺少容器 ID/名称")?;
            j.insert("id".into(), id.clone().into());
            j.insert("action".into(), action.into());
        }
        "remove_container" | "container_logs" | "exec_in_container" => {
            let id = pos.first().ok_or("缺少容器 ID/名称")?;
            j.insert("id".into(), id.clone().into());
            if subject == "exec_in_container" {
                if pos.len() < 2 { return Err("exec 需要 -- <命令...>".into()); }
                j.insert("cmd".into(), serde_json::Value::Array(pos[1..].iter().map(|s| s.clone().into()).collect()));
            }
        }
        "run_container" => {
            let image = pos.first().ok_or("缺少镜像名")?;
            j.insert("image".into(), image.clone().into());
            // run <镜像> -- cmd... ：-- 之后的参数为容器命令；未显式给 -- 时用 rest 中
            // 镜像名之后的位置参数作为命令，避免 alpine 这类镜像执行默认命令后立即退出。
            if pos.len() > 1 {
                j.insert("cmd".into(), serde_json::Value::Array(pos[1..].iter().map(|s| s.clone().into()).collect()));
            }
        }
        "pull_image" => { j.insert("image".into(), pos.first().ok_or("缺少镜像名")?.clone().into()); }
        "remove_image" | "check_image_update" => { j.insert("id".into(), pos.first().ok_or("缺少镜像 ID")?.clone().into()); j.entry("id").or_insert_with(|| pos.first().cloned().unwrap_or_default().into()); j.insert("image".into(), pos.first().cloned().unwrap_or_default().into()); }
        "create_network" | "remove_network" | "create_volume" | "remove_volume" => {
            let k = if subject.contains("network") { if subject == "create_network" { "name" } else { "id" } } else { "name" };
            j.insert(k.into(), pos.first().ok_or("缺少名称")?.clone().into());
        }
        "prune" => { j.insert("kind".into(), pos.first().cloned().unwrap_or_else(|| "all".into()).into()); }
        // 容器全流程：第一个位置参数为容器 id
        "clone_container" | "recreate_container" | "rename_container" | "container_top"
        | "commit_container" | "export_container" => {
            let id = pos.first().ok_or("缺少容器 ID/名称")?;
            j.insert("id".into(), id.clone().into());
        }
        "load_image" => {
            let path = pos.first().ok_or("缺少路径")?;
            j.insert("path".into(), path.clone().into());
        }
        "export_image" => {
            if j.get("path").is_none() {
                if let Some(p) = pos.first() { j.insert("path".into(), p.clone().into()); }
            }
        }
        "push_image" | "build_image" => {
            if subject == "push_image" && j.get("repo").is_none() { j.insert("repo".into(), pos.first().cloned().unwrap_or_default().into()); }
            if subject == "build_image" && j.get("context_dir").is_none() { j.insert("context_dir".into(), pos.first().cloned().unwrap_or_default().into()); }
        }
        _ => {}
    }

    // 推送密码优先从环境变量读取，避免出现在命令行/进程列表
    if subject == "push_image" && j.get("password").is_none() {
        if let Ok(pw) = std::env::var("WSLDOCK_REGISTRY_PASSWORD") {
            if !pw.is_empty() { j.insert("password".into(), serde_json::Value::String(pw)); }
        }
    }

    let result = tools::exec_tool(subject, &Value::Object(j))?;
    // 列表类命令若未指定 --json，输出人类可读摘要
    if !json_out {
        return Ok(humanize(subject, &result));
    }
    Ok(result)
}

/// 把 JSON 结果转成简洁表格（尽力而为）。
fn humanize(subject: &str, raw: &str) -> String {
    let v: serde_json::Value = match serde_json::from_str(raw) {
        Ok(v) => v,
        Err(_) => return raw.to_string(),
    };
    match subject {
        "list_containers" => {
            let mut out = String::from(format!("{:<14} {:<10} {:<28} {}", "NAME", "STATE", "IMAGE", "STATUS"));
            if let Some(arr) = v.as_array() {
                for c in arr {
                    let name = c.get("names").and_then(|n| n.as_array())
                        .and_then(|a| a.first()).and_then(|s| s.as_str()).unwrap_or("?")
                        .trim_start_matches('/').to_string();
                    out.push_str(&format!("\n{:<14} {:<10} {:<28} {}",
                        &name[..name.len().min(14)],
                        c.get("state").and_then(|s| s.as_str()).unwrap_or("?"),
                        c.get("image").and_then(|s| s.as_str()).unwrap_or("?"),
                        c.get("status").and_then(|s| s.as_str()).unwrap_or("?")));
                }
            }
            out
        }
        "list_images" => {
            let mut out = String::from(format!("{:<40} {:<20} {:>10}", "IMAGE", "TAG", "SIZE"));
            if let Some(arr) = v.as_array() {
                for i in arr {
                    let name = i.get("repo_tags").and_then(|t| t.as_array())
                        .and_then(|a| a.first()).and_then(|s| s.as_str())
                        .unwrap_or(i.get("id").and_then(|s| s.as_str()).unwrap_or("<none>"));
                    let (repo, tag) = match name.rsplit_once(':') {
                        Some((r, t)) if !t.contains('/') => (r, t),
                        _ => (name, "latest"),
                    };
                    let size = i.get("size").and_then(|s| s.as_i64()).unwrap_or(0);
                    out.push_str(&format!("\n{:<40} {:<20} {:>8.1}MB", repo, tag, size as f64 / 1048576.0));
                }
            }
            out
        }
        "list_distros" => {
            let mut out = String::from(format!("{:<20} {:<10} {}", "NAME", "STATE", "VERSION"));
            if let Some(arr) = v.as_array() {
                for d in arr {
                    out.push_str(&format!("\n{:<20} {:<10} {}",
                        d.get("name").and_then(|s| s.as_str()).unwrap_or("?"),
                        d.get("state").and_then(|s| s.as_str()).unwrap_or("?"),
                        d.get("wsl_version").and_then(|s| s.as_i64()).unwrap_or(2)));
                }
            }
            out
        }
        _ => raw.to_string(),
    }
}

// ==================== MCP server（stdio，newline-delimited JSON-RPC 2.0） ====================

fn rpc_result(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn rpc_error(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

fn mcp_main() {
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    for line in stdin.lock().lines() {
        let line = match line { Ok(l) => l, Err(_) => break };
        if line.trim().is_empty() { continue; }
        let req: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(_) => continue,
        };
        let id = req.get("id").cloned().unwrap_or(Value::Null);
        let method = req.get("method").and_then(|m| m.as_str()).unwrap_or("");
        let params = req.get("params").cloned().unwrap_or(json!({}));

        let resp = match method {
            "initialize" => rpc_result(id, json!({
                "protocolVersion": "2024-11-05",
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "wsldock", "version": env!("CARGO_PKG_VERSION") },
            })),
            "notifications/initialized" | "notifications/cancelled" => continue,
            "tools/list" => {
                let tool_list: Vec<Value> = tools::TOOLS.iter()
                    .filter(|(n, _)| !tools::read_only() || !tools::is_write_tool(n))
                    .map(|(n, d)| json!({
                        "name": n,
                        "description": d,
                        "inputSchema": tools::tool_schema(n),
                    }))
                    .collect();
                rpc_result(id, json!({ "tools": tool_list }))
            }
            "tools/call" => {
                let tname = params.get("name").and_then(|n| n.as_str()).unwrap_or("").to_string();
                let targs = params.get("arguments").cloned().unwrap_or(json!({}));
                match tools::exec_tool(&tname, &targs) {
                    Ok(text) => rpc_result(id, json!({
                        "content": [{ "type": "text", "text": text }],
                        "isError": false,
                    })),
                    Err(e) => rpc_result(id, json!({
                        "content": [{ "type": "text", "text": e }],
                        "isError": true,
                    })),
                }
            }
            "ping" => rpc_result(id, json!({})),
            other => rpc_error(id, -32601, &format!("method not found: {}", other)),
        };
        if writeln!(stdout, "{}", resp).and_then(|_| stdout.flush()).is_err() {
            break;
        }
    }
}
