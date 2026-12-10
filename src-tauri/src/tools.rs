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

        _ => Err(format!(
            "未知工具 {}。可用: {}",
            name,
            TOOLS.iter().map(|(n, _)| *n).collect::<Vec<_>>().join(", ")
        )),
    }
}
