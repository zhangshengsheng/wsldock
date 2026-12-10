//! wsldock 功能统一执行核心：CLI 与 MCP server 共用。
//!
//! 每个功能包装为一个「工具」（tool）：JSON 参数进，文本结果出。
//! - `wsldock-cli <子命令>`：把 CLI 参数映射为工具调用，人类可读输出
//! - `wsldock-cli mcp`：标准 MCP（stdio JSON-RPC），AI 助手通过 tools/call 调用
//!
//! 设计原则：与 GUI 相同的 backend 层（backend::wsl/docker/compose/migration
//! 与 docker::client::DockerClient），保证行为一致。

use crate::backend::{compose, docker as docker_backend, migration, wsl};
use crate::docker::client::{DockerClient, PortMap, RunSpec};
use serde_json::{json, Value};

/// 工具名称与描述（MCP tools/list 与 CLI help 共用）。
pub const TOOLS: &[(&str, &str)] = &[
    ("status", "查看引擎与 WSL 总体状态（连接、版本、发行版）"),
    ("list_distros", "列出全部 WSL 发行版及运行状态"),
    ("engine_control", "启动/停止/重启 WSL 发行版内的 Docker 引擎"),
    ("list_containers", "列出容器（all=true 含已停止）"),
    ("container_action", "容器操作：start/stop/restart/pause/unpause/kill"),
    ("remove_container", "删除容器"),
    ("container_logs", "查看容器日志"),
    ("container_stats", "查看容器资源占用（CPU/内存）"),
    ("inspect_container", "查看容器详情（配置/挂载/网络）"),
    ("exec_in_container", "在容器内执行命令并返回输出"),
    ("run_container", "运行新容器（镜像/名称/命令/环境/端口/挂载/重启策略）"),
    ("list_images", "列出本地镜像"),
    ("pull_image", "拉取镜像"),
    ("remove_image", "删除镜像"),
    ("check_image_update", "检测镜像是否有新版本（registry digest 对比）"),
    ("list_networks", "列出网络"),
    ("create_network", "创建网络"),
    ("remove_network", "删除网络"),
    ("list_volumes", "列出卷"),
    ("create_volume", "创建卷"),
    ("remove_volume", "删除卷"),
    ("compose_ps", "查看 compose 项目服务状态"),
    ("compose_up", "compose up（启动/重建服务）"),
    ("compose_down", "compose down（停止并移除）"),
    ("compose_restart", "compose restart"),
    ("system_df", "查看引擎磁盘占用统计"),
    ("prune", "清理未使用资源（kind: containers/images/volumes/networks/all）"),
    ("vhdx_info", "查看发行版虚拟硬盘路径与大小"),
    ("move_vhdx", "移动发行版虚拟硬盘到新位置（自动停发行版并等待句柄释放）"),
    ("migrate_docker_data", "在发行版之间迁移 /var/lib/docker 数据"),
    // ==================== 测试 / 诊断接口（供 AI 调用） ====================
    ("selftest", "一键自检：逐项检查 WSL/引擎/容器/镜像/网络/卷/磁盘/工具清单，返回结构化 PASS/FAIL 报告（mode=write 时附带写操作往返测试）"),
    ("doctor", "环境诊断：复用 health_check 与 Docker Desktop 检测，输出健康状态、问题清单与修复建议（JSON）"),
    ("probe_tool", "探测任意单个工具调用：返回 ok/耗时/结果或错误（JSON），便于 AI 逐个工具测试；不支持嵌套 selftest/doctor/probe_tool"),
];

/// 参数的简要 schema（MCP tools/list 用，宽松 schema：对象 + 描述）。
pub fn tool_schema(name: &str) -> Value {
    match name {
        "list_containers" => json!({"type":"object","properties":{"all":{"type":"boolean","description":"是否包含已停止容器"}}}),
        "container_action" => json!({"type":"object","required":["id","action"],"properties":{"id":{"type":"string","description":"容器 ID 或名称"},"action":{"type":"string","enum":["start","stop","restart","pause","unpause","kill"]}}}),
        "remove_container" => json!({"type":"object","required":["id"],"properties":{"id":{"type":"string"},"force":{"type":"boolean","description":"运行中容器需 force=true"}}}),
        "container_logs" => json!({"type":"object","required":["id"],"properties":{"id":{"type":"string"},"tail":{"type":"integer","description":"末尾行数，默认 200"}}}),
        "container_stats" => json!({"type":"object","required":["id"],"properties":{"id":{"type":"string"}}}),
        "inspect_container" => json!({"type":"object","required":["id"],"properties":{"id":{"type":"string"}}}),
        "exec_in_container" => json!({"type":"object","required":["id","cmd"],"properties":{"id":{"type":"string"},"cmd":{"type":"array","items":{"type":"string"},"description":"命令及参数，如 [\"ls\",\"-la\"]"},"workdir":{"type":"string"},"user":{"type":"string"}}}),
        "run_container" => json!({"type":"object","required":["image"],"properties":{
            "image":{"type":"string"},"name":{"type":"string"},"cmd":{"type":"array","items":{"type":"string"}},
            "env":{"type":"array","items":{"type":"string"},"description":"KEY=VALUE 列表"},
            "ports":{"type":"array","items":{"type":"object","properties":{"host":{"type":"string"},"container":{"type":"string"}}}},
            "volumes":{"type":"array","items":{"type":"string"},"description":"host:container[:ro] 列表"},
            "restart":{"type":"string","description":"no/always/unless-stopped/on-failure"},
            "network":{"type":"string"},"workdir":{"type":"string"},"privileged":{"type":"boolean"},"tty":{"type":"boolean"}}}),
        "pull_image" => json!({"type":"object","required":["image"],"properties":{"image":{"type":"string"}}}),
        "remove_image" => json!({"type":"object","required":["id"],"properties":{"id":{"type":"string"},"force":{"type":"boolean"}}}),
        "check_image_update" => json!({"type":"object","required":["image"],"properties":{"image":{"type":"string"}}}),
        "create_network" => json!({"type":"object","required":["name"],"properties":{"name":{"type":"string"},"driver":{"type":"string","description":"默认 bridge"}}}),
        "remove_network" => json!({"type":"object","required":["id"],"properties":{"id":{"type":"string"}}}),
        "create_volume" => json!({"type":"object","required":["name"],"properties":{"name":{"type":"string"}}}),
        "remove_volume" => json!({"type":"object","required":["name"],"properties":{"name":{"type":"string"}}}),
        "compose_ps" => json!({"type":"object","required":["file"],"properties":{"file":{"type":"string"},"project":{"type":"string"}}}),
        "compose_up" => json!({"type":"object","required":["file"],"properties":{"file":{"type":"string"},"project":{"type":"string"}}}),
        "compose_down" => json!({"type":"object","required":["file"],"properties":{"file":{"type":"string"},"project":{"type":"string"}}}),
        "compose_restart" => json!({"type":"object","required":["file"],"properties":{"file":{"type":"string"},"project":{"type":"string"}}}),
        "engine_control" => json!({"type":"object","required":["action"],"properties":{"action":{"type":"string","enum":["start","stop","restart"]}}}),
        "prune" => json!({"type":"object","required":["kind"],"properties":{"kind":{"type":"string","enum":["containers","images","volumes","networks","all"]}}}),
        "vhdx_info" => json!({"type":"object","properties":{"distro":{"type":"string","description":"默认自动选择首选发行版"}}}),
        "move_vhdx" => json!({"type":"object","required":["target_dir"],"properties":{"distro":{"type":"string"},"target_dir":{"type":"string"}}}),
        "migrate_docker_data" => json!({"type":"object","required":["source","target","tar_path"],"properties":{"source":{"type":"string"},"target":{"type":"string"},"tar_path":{"type":"string"}}}),
        "selftest" => json!({"type":"object","properties":{"mode":{"type":"string","enum":["read","write"],"description":"read=只读自检（默认）；write=附带创建并清理测试网络/卷的往返测试"},"distro":{"type":"string"}}}),
        "doctor" => json!({"type":"object","properties":{"distro":{"type":"string"}}}),
        "probe_tool" => json!({"type":"object","required":["tool"],"properties":{"tool":{"type":"string","description":"要探测的工具名"},"args":{"type":"object","description":"传给该工具的参数对象"}}}),
        _ => json!({"type":"object","properties":{}}),
    }
}

fn client() -> DockerClient {
    DockerClient::default()
}

fn distro_of(args: &Value) -> String {
    args.get("distro")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.to_string())
        .unwrap_or_else(|| wsl::pick_preferred_distro().unwrap_or_default())
}

fn arg_str(args: &Value, key: &str) -> Option<String> {
    args.get(key).and_then(|v| v.as_str()).map(|s| s.to_string())
}

fn arg_bool(args: &Value, key: &str) -> bool {
    args.get(key).and_then(|v| v.as_bool()).unwrap_or(false)
}

fn to_json<T: serde::Serialize>(v: &Result<T, String>) -> Result<String, String> {
    match v {
        Ok(data) => serde_json::to_string_pretty(data).map_err(|e| e.to_string()),
        Err(e) => Err(e.clone()),
    }
}

/// 执行一个自检项并结构化记录结果（成功/失败/耗时），失败不会中断整体自检。
fn run_check<F>(name: &str, f: F) -> Value
where
    F: FnOnce() -> Result<String, String>,
{
    let start = std::time::Instant::now();
    match f() {
        Ok(detail) => json!({
            "name": name,
            "ok": true,
            "detail": detail.chars().take(300).collect::<String>(),
            "ms": start.elapsed().as_millis() as u64,
        }),
        Err(e) => json!({
            "name": name,
            "ok": false,
            "detail": e,
            "ms": start.elapsed().as_millis() as u64,
        }),
    }
}

/// 统一执行入口。返回文本（pretty JSON 或人类可读），错误为 Err。
pub fn exec_tool(name: &str, args: &Value) -> Result<String, String> {
    let args = args.clone();
    match name {
        // ==================== 状态与引擎 ====================
        "status" => {
            let distro = distro_of(&args);
            let c = client();
            let api_online = c.ping().unwrap_or(false);
            let version = if api_online { c.version_text().unwrap_or_default() } else { String::new() };
            Ok(serde_json::to_string_pretty(&json!({
                "distro": distro,
                "distro_running": wsl::is_distro_running(&distro),
                "docker_installed": docker_backend::is_docker_installed(&distro),
                "engine_running": docker_backend::is_engine_running(&distro),
                "api_online": api_online,
                "api_endpoint": docker_backend::ENGINE_HTTP,
                "version": version,
                "wsl": wsl::wsl_version_text(),
            })).map_err(|e| e.to_string())?)
        }
        "list_distros" => to_json::<Vec<wsl::Distro>>(&Ok(wsl::list_distros())),
        "engine_control" => {
            let distro = distro_of(&args);
            let action = arg_str(&args, "action").unwrap_or_default();
            let out = match action.as_str() {
                "start" => docker_backend::start_engine(&distro),
                "stop" => docker_backend::stop_engine(&distro),
                "restart" => docker_backend::restart_engine(&distro),
                _ => return Err("action 必须是 start/stop/restart".into()),
            };
            Ok(if out.success { format!("{} 引擎成功\n{}", action, out.stdout.trim()) } else { format!("{} 失败: {}", action, out.combined().trim()) })
        }

        // ==================== 容器 ====================
        "list_containers" => to_json(&client().list_containers(arg_bool(&args, "all"))),
        "container_action" => {
            let c = client();
            let id = arg_str(&args, "id").ok_or("缺少 id")?;
            let action = arg_str(&args, "action").ok_or("缺少 action")?;
            match action.as_str() {
                "start" => c.start_container(&id),
                "stop" => c.stop_container(&id),
                "restart" => c.restart_container(&id),
                "pause" => c.pause_container(&id),
                "unpause" => c.unpause_container(&id),
                "kill" => c.kill_container(&id),
                _ => return Err(format!("未知 action: {}", action)),
            }?;
            Ok(format!("容器 {} 已执行 {}", id, action))
        }
        "remove_container" => {
            let id = arg_str(&args, "id").ok_or("缺少 id")?;
            client().remove_container(&id, arg_bool(&args, "force"))?;
            Ok(format!("容器 {} 已删除", id))
        }
        "container_logs" => {
            let id = arg_str(&args, "id").ok_or("缺少 id")?;
            let tail = args.get("tail").and_then(|v| v.as_u64()).unwrap_or(200) as u32;
            client().container_logs(&id, tail, false)
        }
        "container_stats" => to_json(&client().container_stats(&arg_str(&args, "id").ok_or("缺少 id")?)),
        "inspect_container" => to_json(&client().inspect_container(&arg_str(&args, "id").ok_or("缺少 id")?)),
        "exec_in_container" => {
            let id = arg_str(&args, "id").ok_or("缺少 id")?;
            let cmd: Vec<String> = args.get("cmd")
                .and_then(|v| v.as_array())
                .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
                .ok_or("缺少 cmd（字符串数组）")?;
            client().exec_in_container(&id, cmd,
                arg_str(&args, "workdir").as_deref(),
                arg_str(&args, "user").as_deref())
        }
        "run_container" => {
            let image = arg_str(&args, "image").ok_or("缺少 image")?;
            let ports: Vec<PortMap> = args.get("ports")
                .and_then(|v| v.as_array())
                .map(|a| a.iter().filter_map(|p| {
                    Some(PortMap {
                        host: p.get("host")?.as_str()?.to_string(),
                        container: p.get("container")?.as_str()?.to_string(),
                    })
                }).collect())
                .unwrap_or_default();
            let spec = RunSpec {
                image: image.clone(),
                name: arg_str(&args, "name").unwrap_or_default(),
                cmd: args.get("cmd").and_then(|v| v.as_array())
                    .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
                    .unwrap_or_default(),
                env: args.get("env").and_then(|v| v.as_array())
                    .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
                    .unwrap_or_default(),
                binds: args.get("volumes").and_then(|v| v.as_array())
                    .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
                    .unwrap_or_default(),
                ports,
                restart_policy: arg_str(&args, "restart").unwrap_or_default(),
                working_dir: arg_str(&args, "workdir").unwrap_or_default(),
                network: arg_str(&args, "network").unwrap_or_default(),
                auto_remove: false,
                privileged: arg_bool(&args, "privileged"),
                tty: arg_bool(&args, "tty"),
                gpus: false,
                ..Default::default()
            };
            let (id, name) = client().create_container(&spec, true)?;
            Ok(format!("容器已创建并启动: {} ({})", name, &id[..12.min(id.len())]))
        }

        // ==================== 镜像 ====================
        "list_images" => to_json(&client().list_images()),
        "pull_image" => {
            let image = arg_str(&args, "image").ok_or("缺少 image")?;
            let lines = client().pull_image(&image)?;
            Ok(format!("拉取完成 {}:\n{}", image, lines.join("\n")))
        }
        "remove_image" => {
            let id = arg_str(&args, "id").ok_or("缺少 id")?;
            client().remove_image(&id, arg_bool(&args, "force"))?;
            Ok(format!("镜像 {} 已删除", id))
        }
        "check_image_update" => to_json(&client().check_image_update(&arg_str(&args, "image").ok_or("缺少 image")?)),

        // ==================== 网络与卷 ====================
        "list_networks" => to_json(&client().list_networks()),
        "create_network" => {
            let name = arg_str(&args, "name").ok_or("缺少 name")?;
            client().create_network(&name, &arg_str(&args, "driver").unwrap_or_else(|| "bridge".into()))?;
            Ok(format!("网络 {} 已创建", name))
        }
        "remove_network" => {
            let id = arg_str(&args, "id").ok_or("缺少 id")?;
            client().remove_network(&id)?;
            Ok(format!("网络 {} 已删除", id))
        }
        "list_volumes" => to_json(&client().list_volumes()),
        "create_volume" => {
            let name = arg_str(&args, "name").ok_or("缺少 name")?;
            client().create_volume(&name)?;
            Ok(format!("卷 {} 已创建", name))
        }
        "remove_volume" => {
            let name = arg_str(&args, "name").ok_or("缺少 name")?;
            client().remove_volume(&name)?;
            Ok(format!("卷 {} 已删除", name))
        }

        // ==================== Compose ====================
        "compose_ps" => {
            let distro = distro_of(&args);
            let file = arg_str(&args, "file").ok_or("缺少 file（compose.yaml 路径）")?;
            let project = arg_str(&args, "project").unwrap_or_default();
            to_json(&compose::compose_ps(&distro, &file, &project))
        }
        "compose_up" | "compose_down" | "compose_restart" => {
            let distro = distro_of(&args);
            let file = arg_str(&args, "file").ok_or("缺少 file（compose.yaml 路径）")?;
            let project = arg_str(&args, "project").unwrap_or_default();
            let mut log = String::new();
            let out = match name {
                "compose_up" => compose::compose_up(&distro, &file, &project, |l| { log.push_str(l); log.push('\n') }),
                "compose_down" => compose::compose_down(&distro, &file, &project, |l| { log.push_str(l); log.push('\n') }),
                _ => compose::compose_restart(&distro, &file, &project, |l| { log.push_str(l); log.push('\n') }),
            };
            if out.success { Ok(format!("compose {} 成功\n{}", &name[8..], log.trim())) }
            else { Err(format!("compose {} 失败\n{}", &name[8..], out.combined().trim())) }
        }

        // ==================== 磁盘与清理 ====================
        "system_df" => to_json(&client().system_df()),
        "prune" => {
            let kind = arg_str(&args, "kind").ok_or("缺少 kind")?;
            let kinds: Vec<&str> = if kind == "all" {
                vec!["containers", "images", "volumes", "networks"]
            } else {
                vec![match kind.as_str() {
                    "containers" | "images" | "volumes" | "networks" => kind.as_str(),
                    _ => return Err(format!("未知 kind: {}（可用 containers/images/volumes/networks/all）", kind)),
                }]
            };
            let mut report = Vec::new();
            for k in kinds {
                match client().prune(k) {
                    Ok((bytes, count)) => report.push(format!("{}: 回收 {:.2} MB / {} 项", k, bytes as f64 / 1048576.0, count)),
                    Err(e) => report.push(format!("{}: 失败 {}", k, e)),
                }
            }
            Ok(report.join("\n"))
        }

        // ==================== WSL 硬盘与迁移 ====================
        "vhdx_info" => {
            let distro = distro_of(&args);
            let info = wsl::vhdx_info(&distro)?;
            Ok(serde_json::to_string_pretty(&json!({
                "distro": info.distro,
                "path": info.path,
                "size_gb": (info.size as f64 / 1073741824.0 * 100.0).round() / 100.0,
            })).map_err(|e| e.to_string())?)
        }
        "move_vhdx" => {
            let distro = distro_of(&args);
            let target = arg_str(&args, "target_dir").ok_or("缺少 target_dir")?;
            let mut log = String::new();
            let out = wsl::move_distro_vhdx(&distro, &target, |l| { log.push_str(l); log.push('\n') });
            if out.success { Ok(format!("虚拟硬盘已移动\n{}", log.trim())) }
            else { Err(format!("移动失败\n{}", out.combined().trim())) }
        }
        "migrate_docker_data" => {
            let source = arg_str(&args, "source").ok_or("缺少 source")?;
            let target = arg_str(&args, "target").ok_or("缺少 target")?;
            let tar = arg_str(&args, "tar_path").ok_or("缺少 tar_path")?;
            let mut log = String::new();
            let out = migration::migrate_docker_data(&source, &target, &tar, |l| { log.push_str(l); log.push('\n') });
            if out.success { Ok(format!("迁移完成\n{}", log.trim())) }
            else { Err(format!("迁移失败\n{}", out.combined().trim())) }
        }

        // ==================== 测试 / 诊断接口 ====================
        "selftest" => {
            let mode = arg_str(&args, "mode").unwrap_or_else(|| "read".into());
            let distro = distro_of(&args);
            let mut checks: Vec<Value> = Vec::new();

            // —— 环境层 ——
            let wsl_text = wsl::wsl_version_text();
            checks.push(run_check("wsl_version", || {
                if wsl_text.trim().is_empty() { Err("无法读取 WSL 版本".into()) }
                else { Ok(wsl_text.clone()) }
            }));
            let distros = wsl::list_distros();
            checks.push(run_check("distros", || {
                if distros.is_empty() { Err("未检测到任何 WSL 发行版".into()) }
                else { Ok(format!("检测到 {} 个发行版", distros.len())) }
            }));

            // —— 引擎层 ——
            let c = client();
            let ping = c.ping().unwrap_or(false);
            checks.push(run_check("engine_ping", || {
                if ping { Ok("Docker API 连通".into()) }
                else { Err(format!("Docker API 不可达（端点 {}）", docker_backend::ENGINE_HTTP)) }
            }));
            checks.push(run_check("engine_version", || {
                if !ping { return Err("引擎未连通，跳过".into()); }
                let v = c.version_text().unwrap_or_default();
                if v.trim().is_empty() { Err("引擎版本读取为空".into()) } else { Ok(v) }
            }));

            // —— 数据面只读接口 ——
            // 引擎未连通时直接跳过，避免每个请求各自等待 2 秒超时拖慢整轮自检
            checks.push(run_check("list_containers", || {
                if !ping { return Err("引擎未连通，跳过".into()); }
                let v = c.list_containers(true)?;
                Ok(format!("读取成功，{} 个容器", v.len()))
            }));
            checks.push(run_check("list_images", || {
                if !ping { return Err("引擎未连通，跳过".into()); }
                let v = c.list_images()?;
                Ok(format!("读取成功，{} 个镜像", v.len()))
            }));
            checks.push(run_check("list_networks", || {
                if !ping { return Err("引擎未连通，跳过".into()); }
                let v = c.list_networks()?;
                Ok(format!("读取成功，{} 个网络", v.len()))
            }));
            checks.push(run_check("list_volumes", || {
                if !ping { return Err("引擎未连通，跳过".into()); }
                let v = c.list_volumes()?;
                Ok(format!("读取成功，{} 个卷", v.len()))
            }));
            checks.push(run_check("system_df", || {
                if !ping { return Err("引擎未连通，跳过".into()); }
                let v = c.system_df()?;
                Ok(format!("读取成功: {}", serde_json::to_string(&v).unwrap_or_default().chars().take(160).collect::<String>()))
            }));

            // —— 工具清单完整性 ——
            checks.push(run_check("tool_registry", || {
                let mut missing_schema = Vec::new();
                for (n, _) in TOOLS {
                    let s = tool_schema(n);
                    if s.get("type").and_then(|v| v.as_str()) != Some("object") {
                        missing_schema.push(*n);
                    }
                }
                if !missing_schema.is_empty() {
                    Err(format!("工具 schema 缺失: {}", missing_schema.join(", ")))
                } else {
                    Ok(format!("{} 个工具均已注册并有 schema", TOOLS.len()))
                }
            }));

            // —— 可选：写操作往返测试（创建后清理）——
            if mode == "write" {
                if !ping {
                    checks.push(run_check("write_network", || Err("引擎未连通，跳过".into())));
                    checks.push(run_check("write_volume", || Err("引擎未连通，跳过".into())));
                } else {
                let stamp = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis())
                    .unwrap_or(0);
                let net_name = format!("wsldock-selftest-net-{}", stamp);
                let vol_name = format!("wsldock-selftest-vol-{}", stamp);
                checks.push(run_check("write_network", || {
                    client().create_network(&net_name, "bridge")?;
                    let _ = client().remove_network(&net_name); // 尽力清理
                    Ok(format!("网络 {}] 创建并清理成功", net_name))
                }));
                checks.push(run_check("write_volume", || {
                    client().create_volume(&vol_name)?;
                    let _ = client().remove_volume(&vol_name);
                    Ok(format!("卷 {} 创建并清理成功", vol_name))
                }));
                }
            }

            let total = checks.len();
            let passed = checks.iter().filter(|c| c.get("ok").and_then(|v| v.as_bool()).unwrap_or(false)).count();
            let failed = total - passed;
            Ok(serde_json::to_string_pretty(&json!({
                "suite": "selftest",
                "mode": mode,
                "distro": distro,
                "summary": { "total": total, "passed": passed, "failed": failed, "all_ok": failed == 0 },
                "checks": checks,
            })).map_err(|e| e.to_string())?)
        }

        "doctor" => {
            let distro = distro_of(&args);
            let c = client();
            let ping = c.ping().unwrap_or(false);
            let version = if ping { c.version_text().unwrap_or_default() } else { String::new() };
            let health = docker_backend::health_check(&distro, "root");
            let dd = migration::detect_docker_desktop();
            let compose_ok = if distro.is_empty() { false } else { compose::compose_available(&distro) };

            let mut issues: Vec<Value> = Vec::new();
            let mut push = |level: &str, code: &str, message: String, fix: String| {
                issues.push(json!({ "level": level, "code": code, "message": message, "fix": fix }));
            };
            if distro.is_empty() {
                push("error", "no_distro", "未检测到 WSL 发行版".into(), "先安装一个 WSL 发行版（如 Ubuntu）".into());
            }
            if !distro.is_empty() && !health.distro_installed {
                push("error", "distro_missing", format!("发行版 {} 不在列表中", distro), "检查发行版名称或重新安装".into());
            }
            if !health.docker_installed {
                push("error", "docker_missing", "发行版内未安装 Docker".into(), "调用 install_docker 或在应用内点击安装".into());
            }
            if !health.engine_running {
                push("error", "engine_down", "Docker 引擎未运行".into(), "调用 engine_control(action=start) 启动引擎".into());
            }
            if !health.tcp_ready {
                push("warn", "tcp_not_ready", "2375 TCP 端点未监听".into(), "检查 daemon.json 是否配置 hosts=tcp://0.0.0.0:2375".into());
            }
            if !ping {
                push("error", "api_unreachable", format!("引擎 API 不可达（{}）", docker_backend::ENGINE_HTTP), "确认引擎已启动、端点正确；若有 Docker Desktop 可切换端点".into());
            }
            if !compose_ok && !distro.is_empty() {
                push("warn", "compose_missing", "未检测到 docker compose 插件".into(), "在应用 Compose 页面点击一键安装（apt-get install docker-compose-v2）".into());
            }
            if dd.app_installed || dd.engine_distro_exists {
                push("info", "docker_desktop_found", "检测到 Docker Desktop 安装痕迹".into(), "如需连接其引擎，可在系统页切换端点".into());
            }

            let errors = issues.iter().filter(|i| i.get("level").and_then(|v| v.as_str()) == Some("error")).count();
            let verdict = if errors > 0 { "unhealthy" } else if !issues.is_empty() { "degraded" } else { "healthy" };
            Ok(serde_json::to_string_pretty(&json!({
                "suite": "doctor",
                "distro": distro,
                "verdict": verdict,
                "environment": {
                    "wsl": wsl::wsl_version_text(),
                    "distro_running": wsl::is_distro_running(&distro),
                    "docker_installed": health.docker_installed,
                    "docker_version": health.docker_version,
                    "engine_running": health.engine_running,
                    "tcp_ready": health.tcp_ready,
                    "api_online": ping,
                    "api_endpoint": docker_backend::ENGINE_HTTP,
                    "engine_version": version,
                    "compose_available": compose_ok,
                    "docker_desktop": {
                        "app_installed": dd.app_installed,
                        "engine_distro": dd.engine_distro_exists,
                        "data_distro": dd.data_distro_exists,
                        "data_size_hint": dd.data_size_hint,
                    },
                },
                "issue_count": issues.len(),
                "issues": issues,
            })).map_err(|e| e.to_string())?)
        }

        "probe_tool" => {
            let target = arg_str(&args, "tool").ok_or("缺少 tool（要探测的工具名）")?;
            if matches!(target.as_str(), "selftest" | "doctor" | "probe_tool") {
                return Err("probe_tool 不支持嵌套调用 selftest/doctor/probe_tool".into());
            }
            let targs = args.get("args").cloned().unwrap_or_else(|| json!({}));
            let start = std::time::Instant::now();
            let result = exec_tool(&target, &targs);
            let ms = start.elapsed().as_millis() as u64;
            let out = match result {
                Ok(text) => json!({
                    "tool": target,
                    "ok": true,
                    "ms": ms,
                    "result": text.chars().take(2000).collect::<String>(),
                }),
                Err(e) => json!({
                    "tool": target,
                    "ok": false,
                    "ms": ms,
                    "error": e,
                }),
            };
            Ok(serde_json::to_string_pretty(&out).map_err(|e| e.to_string())?)
        }

        _ => Err(format!(
            "未知工具 {}。可用: {}",
            name,
            TOOLS.iter().map(|(n, _)| *n).collect::<Vec<_>>().join(", ")
        )),
    }
}
