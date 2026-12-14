//! wsldock 功能统一执行核心：CLI 与 MCP server 共用。
//!
//! 每个功能包装为一个「工具」（tool）：JSON 参数进，文本结果出。
//! - `wsldock-cli <子命令>`：把 CLI 参数映射为工具调用，人类可读输出
//! - `wsldock-cli mcp`：标准 MCP（stdio JSON-RPC），AI 助手通过 tools/call 调用
//!
//! 设计原则：与 GUI 相同的 backend 层（backend::wsl/docker/compose/migration
//! 与 docker::client::DockerClient），保证行为一致。

use crate::backend::{compose, docker as docker_backend, migration, proxy, versions, wsl};
use crate::docker::client::{DockerClient, PortMap, RunSpec};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};

/// 破坏性工具：会删除数据、卸载/重装组件或中断运行中的服务。
/// 与 GUI 的 ConfirmDialog 对等——MCP/CLI 通道必须显式传 confirm=true 才会执行。
pub const DESTRUCTIVE_TOOLS: &[&str] = &[
    "remove_container", "remove_image", "remove_network", "remove_volume",
    "fs_delete", "prune", "compose_down", "compose_write_file",
    "container_action", "engine_control", "recreate_container",
    "move_vhdx", "migrate_docker_data", "dd_migrate", "dd_uninstall",
    "wsl_shutdown", "wsl_reinstall",
    "versions_update_docker", "versions_update_wsl",
    "install_docker", "configure_daemon",
];

/// 会改变系统状态的工具（含破坏性）。只读模式下这些工具全部拒绝。
/// 未列入者视为读操作（查询/导出诊断信息等）。
pub const WRITE_TOOLS: &[&str] = &[
    "engine_control", "container_action", "remove_container", "run_container",
    "pull_image", "remove_image", "create_network", "remove_network",
    "create_volume", "remove_volume", "compose_up", "compose_down", "compose_restart",
    "prune", "clone_container", "recreate_container", "rename_container",
    "commit_container", "export_container", "export_image", "tag_image",
    "push_image", "build_image", "scan_image", "fs_delete", "fs_upload",
    "export_container_logs", "fs_download", "proxy_set", "engine_set_endpoint",
    "compose_install", "compose_write_file", "wsl_install", "wsl_install_at_location",
    "wsl_update", "wsl_shutdown", "wsl_reinstall", "set_distro", "install_docker",
    "fix_permission", "configure_daemon", "create_context", "move_vhdx",
    "migrate_docker_data", "dd_migrate", "dd_uninstall",
    "versions_update_docker", "versions_update_wsl",
];

static READ_ONLY: AtomicBool = AtomicBool::new(false);

/// 由 CLI 在启动时根据 --read-only 设置；WSLDOCK_READ_ONLY=1 也生效。
pub fn set_read_only(v: bool) { READ_ONLY.store(v, Ordering::Relaxed); }

pub fn read_only() -> bool {
    READ_ONLY.load(Ordering::Relaxed)
        || std::env::var("WSLDOCK_READ_ONLY")
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(false)
}

pub fn is_destructive(name: &str) -> bool { DESTRUCTIVE_TOOLS.contains(&name) }
pub fn is_write_tool(name: &str) -> bool { WRITE_TOOLS.contains(&name) }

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
    // ==================== 容器全流程：复制 / 编辑 / 导出 / 进程 / 提交 / 重命名 ====================
    ("clone_container", "复制容器：按原配置以新名字重建（name/start）"),
    ("recreate_container", "编辑重建容器：保留原配置重新创建"),
    ("rename_container", "重命名容器（id/new_name）"),
    ("container_top", "查看容器内进程列表"),
    ("commit_container", "把容器提交为新镜像（id/repo/tag/author/message）"),
    ("export_container", "导出容器文件系统为 tar（id/path）"),
    ("export_image", "导出镜像为 tar（name/path，docker save）"),
    // ==================== 镜像全流程：详情 / 导入 / 打标签 / 推送 / 构建 / 扫描 ====================
    ("inspect_image", "查看镜像详情（配置/层/环境变量）"),
    ("load_image", "从 tar 文件导入镜像（path）"),
    ("tag_image", "给镜像打标签（source/repo/tag）"),
    ("push_image", "推送镜像到仓库（repo/tag/username/password）"),
    ("build_image", "用 Dockerfile 构建镜像（context_dir/dockerfile/repo/tag）"),
    ("scan_image", "Trivy 扫描镜像漏洞（image）；首次需先 pull_image 拉取 trivy 镜像，未就绪时快速失败并给出指引（allow_pull=true 可自动拉取，trivy_image 可指定加速镜像）"),
    // ==================== 容器内文件浏览 ====================
    ("fs_list", "列出容器内目录文件（id/path）"),
    ("fs_read", "读取容器内文件内容（id/path，文本）"),
    ("fs_delete", "删除容器内文件（id/path）"),
    // ==================== 代理 / 版本 / 端点 / 维护 ====================
    ("proxy_presets", "列出镜像加速预设"),
    ("proxy_get", "查看当前 registry-mirrors 与拉取前缀"),
    ("proxy_set", "设置 registry-mirrors 与拉取前缀（mirrors/prefix）"),
    ("proxy_test", "测试镜像加速是否可用（image）"),
    ("versions_check", "检测 Docker/WSL 是否有新版本"),
    ("engine_set_endpoint", "切换引擎端点（endpoint，支持 Docker Desktop TCP）"),
    ("docker_desktop_detect", "检测 Docker Desktop 安装与内部发行版"),
    ("engine_info", "查看 Docker 引擎详细信息"),
    ("wsl_shutdown", "终止指定 WSL 发行版（distro，维护操作前用）"),
    // ==================== Compose 插件与文件 ====================
    ("compose_check", "检查发行版内是否已安装 docker compose 插件（返回 bool）"),
    ("compose_install", "自动安装 docker compose 插件（apt docker-compose-v2，失败回退 docker-compose-plugin），返回安装日志与结果"),
    ("compose_read_file", "读取发行版内 compose 文件内容（path）"),
    ("compose_write_file", "写入/保存发行版内 compose 文件（path/content）"),
    // ==================== 日志 / 容器文件传输 ====================
    ("export_container_logs", "导出容器日志到 Windows 本地文件（id/path/tail）"),
    ("fs_download", "下载容器内文件到 Windows 本地（id/path/dest）"),
    ("fs_upload", "上传 Windows 本地文件到容器目录（id/dir/src）"),
    // ==================== 代理 / 版本升级 ====================
    ("proxy_preview", "预览镜像加速后的拉取命令（image/template）"),
    ("versions_update_docker", "升级发行版内 Docker Engine 并返回最新版本报告（耗时较长）"),
    ("versions_update_wsl", "升级 WSL 内核（wsl --update）并返回版本报告"),
    // ==================== 系统安装 / 配置（破坏性，谨慎调用）====================
    ("wsl_install", "安装 WSL（ubuntu=true 装 Ubuntu 发行版，false 仅装内核；location 可指定安装位置）"),
    ("wsl_update", "更新 WSL 内核"),
    ("wsl_install_at_location", "在指定位置安装 WSL 发行版（distro/location）"),
    ("wsl_reinstall", "重装 WSL 发行版（distro/location，会清除该发行版数据，破坏性）"),
    ("set_distro", "校验并返回目标 WSL 发行版；CLI 为无状态进程，实际切换请用 --distro 参数逐次指定"),
    ("install_docker", "在发行版内安装 Docker Engine 并把当前用户加入 docker 组"),
    ("fix_permission", "修复发行版内 Docker 权限（当前用户加入 docker 组）"),
    ("configure_daemon", "配置发行版内 Docker daemon.json（TCP 2375 等）"),
    ("create_context", "在 Windows 侧创建指向 WSL 引擎的 docker context"),
    ("diagnostics_run", "生成脱敏的一键诊断报告（WSL/引擎/健康/版本，JSON）"),
    // ==================== Docker Desktop 迁移 / 卸载（破坏性）====================
    ("dd_migrate", "把 Docker Desktop 数据迁移到指定 WSL 发行版（target/tar_path）"),
    ("dd_uninstall", "卸载 Docker Desktop（破坏性，谨慎调用）"),
];

/// 参数的简要 schema（MCP tools/list 用，宽松 schema：对象 + 描述）。
pub fn tool_schema(name: &str) -> Value {
    let mut schema = match name {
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
        "clone_container" => json!({"type":"object","required":["id","name"],"properties":{"id":{"type":"string"},"name":{"type":"string","description":"新容器名"},"start":{"type":"boolean","description":"是否立即启动，默认 true"}}}),
        "recreate_container" => json!({"type":"object","required":["id"],"properties":{"id":{"type":"string"}}}),
        "rename_container" => json!({"type":"object","required":["id","new_name"],"properties":{"id":{"type":"string"},"new_name":{"type":"string"}}}),
        "container_top" => json!({"type":"object","required":["id"],"properties":{"id":{"type":"string"}}}),
        "commit_container" => json!({"type":"object","required":["id","repo","tag"],"properties":{"id":{"type":"string"},"repo":{"type":"string"},"tag":{"type":"string"},"author":{"type":"string"},"message":{"type":"string"}}}),
        "export_container" => json!({"type":"object","required":["id","path"],"properties":{"id":{"type":"string"},"path":{"type":"string","description":"Windows 侧保存 tar 的路径"}}}),
        "export_image" => json!({"type":"object","required":["name","path"],"properties":{"name":{"type":"string"},"path":{"type":"string"}}}),
        "inspect_image" => json!({"type":"object","required":["name"],"properties":{"name":{"type":"string"}}}),
        "load_image" => json!({"type":"object","required":["path"],"properties":{"path":{"type":"string","description":"Windows 侧 tar 路径"}}}),
        "tag_image" => json!({"type":"object","required":["source","repo","tag"],"properties":{"source":{"type":"string"},"repo":{"type":"string"},"tag":{"type":"string"}}}),
        "push_image" => json!({"type":"object","required":["repo","tag"],"properties":{"repo":{"type":"string"},"tag":{"type":"string"},"username":{"type":"string"},"password":{"type":"string"}}}),
        "build_image" => json!({"type":"object","required":["context_dir","repo","tag"],"properties":{"context_dir":{"type":"string","description":"Windows 侧构建上下文目录"},"dockerfile":{"type":"string"},"repo":{"type":"string"},"tag":{"type":"string"}}}),
        "scan_image" => json!({"type":"object","required":["image"],"properties":{"image":{"type":"string"},"trivy_image":{"type":"string","description":"trivy 镜像名，默认 aquasec/trivy:latest；国内可指定加速后的名称"},"trivy_args":{"type":"array","items":{"type":"string"},"description":"追加给 trivy 的参数，如 [\"--db-repository\",\"<可达源>\"] 用于漏洞库加速"},"allow_pull":{"type":"boolean","description":"trivy 镜像不存在时是否允许本次自动拉取（最长 15 分钟），默认 false 时快速失败并给出分步指引"}}}),
        "fs_list" => json!({"type":"object","required":["id","path"],"properties":{"id":{"type":"string"},"path":{"type":"string","description":"容器内路径，如 /"}}}),
        "fs_read" => json!({"type":"object","required":["id","path"],"properties":{"id":{"type":"string"},"path":{"type":"string"}}}),
        "fs_delete" => json!({"type":"object","required":["id","path"],"properties":{"id":{"type":"string"},"path":{"type":"string"}}}),
        "proxy_presets" => json!({"type":"object","properties":{}}),
        "proxy_get" => json!({"type":"object","properties":{"distro":{"type":"string"}}}),
        "proxy_set" => json!({"type":"object","required":["mirrors"],"properties":{"distro":{"type":"string"},"mirrors":{"type":"array","items":{"type":"string"}},"prefix":{"type":"string","description":"拉取前缀模板，如 docker.m.daocloud.io/library/{image}"}}}),
        "proxy_test" => json!({"type":"object","properties":{"image":{"type":"string","description":"默认 alpine"}}}),
        "versions_check" => json!({"type":"object","properties":{"distro":{"type":"string"}}}),
        "engine_set_endpoint" => json!({"type":"object","required":["endpoint"],"properties":{"endpoint":{"type":"string","description":"如 tcp://127.0.0.1:2375"}}}),
        "docker_desktop_detect" => json!({"type":"object","properties":{}}),
        "engine_info" => json!({"type":"object","properties":{}}),
        "wsl_shutdown" => json!({"type":"object","properties":{"distro":{"type":"string"}}}),
        "compose_check" => json!({"type":"object","properties":{"distro":{"type":"string"}}}),
        "compose_install" => json!({"type":"object","properties":{"distro":{"type":"string"}}}),
        "compose_read_file" => json!({"type":"object","required":["path"],"properties":{"distro":{"type":"string"},"path":{"type":"string"}}}),
        "compose_write_file" => json!({"type":"object","required":["path","content"],"properties":{"distro":{"type":"string"},"path":{"type":"string"},"content":{"type":"string"}}}),
        "export_container_logs" => json!({"type":"object","required":["id","path"],"properties":{"id":{"type":"string"},"path":{"type":"string"},"tail":{"type":"integer"}}}),
        "fs_download" => json!({"type":"object","required":["id","path","dest"],"properties":{"id":{"type":"string"},"path":{"type":"string"},"dest":{"type":"string"}}}),
        "fs_upload" => json!({"type":"object","required":["id","dir","src"],"properties":{"id":{"type":"string"},"dir":{"type":"string"},"src":{"type":"string"}}}),
        "proxy_preview" => json!({"type":"object","required":["image","template"],"properties":{"image":{"type":"string"},"template":{"type":"string","description":"如 docker.m.daocloud.io/library/{image}"}}}),
        "versions_update_docker" => json!({"type":"object","properties":{"distro":{"type":"string"}}}),
        "versions_update_wsl" => json!({"type":"object","properties":{"distro":{"type":"string"}}}),
        "wsl_install" => json!({"type":"object","properties":{"ubuntu":{"type":"boolean"},"location":{"type":"string"}}}),
        "wsl_update" => json!({"type":"object","properties":{}}),
        "wsl_install_at_location" => json!({"type":"object","required":["distro","location"],"properties":{"distro":{"type":"string"},"location":{"type":"string"}}}),
        "wsl_reinstall" => json!({"type":"object","required":["distro"],"properties":{"distro":{"type":"string"},"location":{"type":"string"}}}),
        "set_distro" => json!({"type":"object","required":["distro"],"properties":{"distro":{"type":"string"}}}),
        "install_docker" => json!({"type":"object","properties":{"distro":{"type":"string"}}}),
        "fix_permission" => json!({"type":"object","properties":{"distro":{"type":"string"}}}),
        "configure_daemon" => json!({"type":"object","properties":{"distro":{"type":"string"}}}),
        "create_context" => json!({"type":"object","properties":{}}),
        "diagnostics_run" => json!({"type":"object","properties":{"distro":{"type":"string"}}}),
        "dd_migrate" => json!({"type":"object","required":["target","tar_path"],"properties":{"target":{"type":"string"},"tar_path":{"type":"string"}}}),
        "dd_uninstall" => json!({"type":"object","properties":{}}),
        _ => json!({"type":"object","properties":{}}),
    };
    // 破坏性工具在 schema 中声明 confirm 必填，MCP 客户端据此提示用户
    if is_destructive(name) {
        if let Value::Object(map) = &mut schema {
            if let Some(Value::Object(props)) = map.get_mut("properties") {
                props.insert("confirm".into(), json!({
                    "type": "boolean",
                    "description": "破坏性操作确认门：必须为 true 才会执行，缺省将拒绝"
                }));
            }
            let required = map.entry("required").or_insert_with(|| Value::Array(vec![]));
            if let Value::Array(arr) = required {
                if !arr.iter().any(|v| v.as_str() == Some("confirm")) {
                    arr.push(json!("confirm"));
                }
            }
        }
    }
    schema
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

/// CLI 无 AppState，取 Windows 当前用户名（与 AppState::new 一致）。
fn win_user() -> String {
    std::env::var("USERNAME").or_else(|_| std::env::var("USER")).unwrap_or_else(|_| "user".into())
}

/// 把参数包成 shell 单引号字面量，避免注入（单引号用 '\'' 转义）。
fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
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
    // 只读模式：拒绝所有写操作，与 MCP tools/list 的过滤保持一致
    if read_only() && is_write_tool(name) {
        return Err(format!(
            "工具 {} 会改变系统状态，当前处于只读模式（--read-only 或 WSLDOCK_READ_ONLY=1），已拒绝执行。",
            name
        ));
    }
    // 破坏性操作确认门：与 GUI 的 ConfirmDialog 对等，防止 AI Agent 误调用
    if is_destructive(name) && !arg_bool(args, "confirm") {
        return Err(format!(
            "工具 {} 是破坏性操作，必须显式传 confirm=true 才会执行。\n\
             请确认影响范围后，在参数中加入 \"confirm\": true 重试。",
            name
        ));
    }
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
                    Ok(format!("网络 {} 创建并清理成功", net_name))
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
                push("warn", "compose_missing", "未检测到 docker compose 插件".into(), "调用 compose_install 工具（或 CLI: wsldock-cli compose-install）自动安装，GUI 也可在 Compose 页面点一键安装".into());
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

        // ==================== 容器全流程：复制 / 编辑 / 导出 / 进程 / 提交 / 重命名 ====================
        "clone_container" => {
            let id = arg_str(&args, "id").ok_or("缺少 id")?;
            let new_name = arg_str(&args, "name").unwrap_or_default();
            let start = arg_bool(&args, "start") || !args.get("start").is_some(); // 默认 true
            let (cid, name) = client().clone_container(&id, &new_name, start)?;
            Ok(serde_json::to_string_pretty(&json!({"id": cid, "name": name, "started": start})).map_err(|e| e.to_string())?)
        }
        "recreate_container" => {
            let id = arg_str(&args, "id").ok_or("缺少 id")?;
            let (cid, name) = client().recreate_container(&id)?;
            Ok(format!("容器已重建并启动: {} ({})", name, &cid[..12.min(cid.len())]))
        }
        "rename_container" => {
            let id = arg_str(&args, "id").ok_or("缺少 id")?;
            let new_name = arg_str(&args, "new_name").ok_or("缺少 new_name")?;
            client().rename_container(&id, &new_name)?;
            Ok(format!("容器 {} 已重命名为 {}", id, new_name))
        }
        "container_top" => to_json(&client().container_top(&arg_str(&args, "id").ok_or("缺少 id")?)),
        "commit_container" => {
            let id = arg_str(&args, "id").ok_or("缺少 id")?;
            let repo = arg_str(&args, "repo").ok_or("缺少 repo")?;
            let tag = arg_str(&args, "tag").unwrap_or_else(|| "latest".into());
            // Docker 29.x 的 TCP 2375 端点对 POST /containers/{id}/commit 返回 404
            // （unix socket 正常）。GUI 与 CLI 统一改走 WSL 内 docker CLI（unix socket），
            // 与引擎侧能力一致；TCP 方式作为兼容旧版引擎的回退。
            let distro = distro_of(&args);
            let image_ref = format!("{}:{}", repo, tag);
            let mut script = format!("docker commit {}", shell_quote(&id));
            if let Some(a) = arg_str(&args, "author").filter(|s| !s.trim().is_empty()) {
                script.push_str(&format!(" --author {}", shell_quote(&a)));
            }
            if let Some(m) = arg_str(&args, "message").filter(|s| !s.trim().is_empty()) {
                script.push_str(&format!(" --change {}", shell_quote(&format!("LABEL message={}", m))));
            }
            script.push_str(&format!(" {}", shell_quote(&image_ref)));
            let out = crate::backend::command::run_in_distro(&distro, &script);
            if out.success {
                let img = out.stdout.trim().lines().last().unwrap_or("").trim().to_string();
                Ok(format!("已提交为镜像 {} ({})", image_ref, img.trim_start_matches("sha256:")))
            } else {
                // 回退 TCP API（兼容未禁用 commit 端点的旧引擎）
                let image_id = client().commit_container(&id, &repo, &tag, None, None)?;
                Ok(format!("已提交为镜像 {} ({})", image_ref, &image_id[..12.min(image_id.len())]))
            }
        }
        "export_container" => {
            let id = arg_str(&args, "id").ok_or("缺少 id")?;
            let path = arg_str(&args, "path").ok_or("缺少 path")?;
            let n = client().export_container(&id, &path)?;
            Ok(format!("容器已导出到 {} ({:.2} MB)", path, n as f64 / 1048576.0))
        }
        "export_image" => {
            let name = arg_str(&args, "name").ok_or("缺少 name")?;
            let path = arg_str(&args, "path").ok_or("缺少 path")?;
            let n = client().export_image(&name, &path)?;
            Ok(format!("镜像已导出到 {} ({:.2} MB)", path, n as f64 / 1048576.0))
        }

        // ==================== 镜像全流程：详情 / 导入 / 打标签 / 推送 / 构建 / 扫描 ====================
        "inspect_image" => to_json(&client().inspect_image(&arg_str(&args, "name").ok_or("缺少 name")?)),
        "load_image" => {
            let path = arg_str(&args, "path").ok_or("缺少 path")?;
            let lines = client().load_image(&path)?;
            Ok(format!("镜像导入完成:\n{}", lines.join("\n")))
        }
        "tag_image" => {
            let source = arg_str(&args, "source").ok_or("缺少 source")?;
            let repo = arg_str(&args, "repo").ok_or("缺少 repo")?;
            let tag = arg_str(&args, "tag").unwrap_or_else(|| "latest".into());
            client().tag_image(&source, &repo, &tag)?;
            Ok(format!("已打标签 {} -> {}:{}", source, repo, tag))
        }
        "push_image" => {
            let repo = arg_str(&args, "repo").ok_or("缺少 repo")?;
            let tag = arg_str(&args, "tag").unwrap_or_else(|| "latest".into());
            let mut log = String::new();
            client().push_image(&repo, &tag,
                arg_str(&args, "username").as_deref(), arg_str(&args, "password").as_deref(),
                |l| { log.push_str(l); log.push('\n') })?;
            Ok(format!("镜像 {}:{} 推送完成\n{}", repo, tag, log.trim()))
        }
        "build_image" => {
            let context = arg_str(&args, "context_dir").ok_or("缺少 context_dir")?;
            let repo = arg_str(&args, "repo").ok_or("缺少 repo")?;
            let tag = arg_str(&args, "tag").unwrap_or_else(|| "latest".into());
            let df = arg_str(&args, "dockerfile").unwrap_or_else(|| "Dockerfile".into());
            let mut log = String::new();
            client().build_image(&context, &df, &repo, &tag, |l| { log.push_str(l); log.push('\n') })?;
            Ok(format!("镜像 {}:{} 构建完成\n{}", repo, tag, log.trim()))
        }
        "scan_image" => {
            let image = arg_str(&args, "image").ok_or("缺少 image")?;
            let trivy = arg_str(&args, "trivy_image").unwrap_or_else(|| "aquasec/trivy:latest".into());
            let c = client();
            // 预检：首次扫描要拉约 500MB 的 trivy 镜像，pull_image 会阻塞最长 15 分钟，
            // AI 同步调用会长时间无响应。默认快速失败并给出分步指引，显式 allow_pull 才自动拉取。
            if c.inspect_image(&trivy).is_err() {
                if !arg_bool(&args, "allow_pull") {
                    return Err(format!(
                        "扫描前置条件未满足：本地没有 trivy 镜像 {}。首次使用需拉取约 500MB 镜像，可能很慢。请分步操作：1) 可选 proxy_set 配置国内加速；2) pull_image 拉取 \"{}\"；3) 再调用 scan_image。也可传 allow_pull=true 让本次自动拉取（最长 15 分钟），或用 trivy_image 指定已存在的加速镜像名。",
                        trivy, trivy
                    ));
                }
                c.pull_image(&trivy).map_err(|e| format!("拉取 trivy 镜像 {} 失败: {}", trivy, e))?;
            }
            let extra: Vec<String> = args.get("trivy_args").and_then(|v| v.as_array())
                .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
                .unwrap_or_default();
            to_json(&c.image_scan_vulnerabilities_with(&image, &trivy, &extra))
        }

        // ==================== 容器内文件浏览 ====================
        "fs_list" => to_json(&client().container_fs_list(
            &arg_str(&args, "id").ok_or("缺少 id")?,
            &arg_str(&args, "path").unwrap_or_else(|| "/".into()))),
        "fs_read" => {
            let id = arg_str(&args, "id").ok_or("缺少 id")?;
            let path = arg_str(&args, "path").ok_or("缺少 path")?;
            let bytes = client().container_fs_read(&id, &path)?;
            Ok(String::from_utf8_lossy(&bytes).to_string())
        }
        "fs_delete" => {
            let id = arg_str(&args, "id").ok_or("缺少 id")?;
            let path = arg_str(&args, "path").ok_or("缺少 path")?;
            client().container_fs_delete(&id, &path)?;
            Ok(format!("容器内文件 {} 已删除", path))
        }

        // ==================== 代理 / 版本 / 端点 / 维护 ====================
        "proxy_presets" => to_json(&Ok(crate::backend::proxy::presets())),
        "proxy_get" => {
            let distro = distro_of(&args);
            Ok(serde_json::to_string_pretty(&json!({
                "distro": distro,
                "mirrors": crate::backend::proxy::get_mirrors(&distro),
                "prefix": client().prefix_template,
            })).map_err(|e| e.to_string())?)
        }
        "proxy_set" => {
            let distro = distro_of(&args);
            let mirrors: Vec<String> = args.get("mirrors")
                .and_then(|v| v.as_array())
                .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
                .ok_or("缺少 mirrors（字符串数组）")?;
            let out = crate::backend::proxy::set_mirrors(&distro, &mirrors);
            if !out.success { return Err(format!("设置镜像源失败: {}", out.combined().trim())); }
            Ok(format!("registry-mirrors 已设置（{} 项），引擎已重启：\n{}", mirrors.len(), out.stdout.trim()))
        }
        "proxy_test" => {
            let distro = distro_of(&args);
            let image = arg_str(&args, "image").unwrap_or_else(|| "alpine".into());
            let out = crate::backend::proxy::test_mirror(&distro, &image);
            if out.success { Ok(format!("代理测试成功（{}）:\n{}", image, out.stdout.trim())) }
            else { Err(format!("代理测试失败: {}", out.combined().trim())) }
        }
        "versions_check" => to_json(&Ok(crate::backend::versions::check_versions(&distro_of(&args)))),
        "engine_set_endpoint" => {
            let ep = arg_str(&args, "endpoint").ok_or("缺少 endpoint")?.trim().trim_end_matches('/').to_string();
            if ep.is_empty() { return Err("endpoint 不能为空".into()); }
            let probe = DockerClient::new(&ep);
            if !probe.ping().unwrap_or(false) { return Err(format!("端点 {} 不可达", ep)); }
            let version = probe.version_text().unwrap_or_default();
            // CLI 为短命进程，端点仅在本次调用验证；持久化端点请在 GUI 设置
            Ok(serde_json::to_string_pretty(&json!({"endpoint": ep, "version": version, "note": "CLI 中端点仅本次验证；持久化请在 GUI 系统设置"})).map_err(|e| e.to_string())?)
        }
        "docker_desktop_detect" => {
            let dd = migration::detect_docker_desktop();
            Ok(serde_json::to_string_pretty(&json!({
                "app_installed": dd.app_installed,
                "engine_distro": dd.engine_distro_exists,
                "data_distro": dd.data_distro_exists,
                "data_size_hint": dd.data_size_hint,
                "pipe_exists": std::path::Path::new(r"\\.\pipe\docker_engine").exists(),
            })).map_err(|e| e.to_string())?)
        }
        "engine_info" => to_json(&client().info()),
        "wsl_shutdown" => {
            let distro = distro_of(&args);
            let out = wsl::shutdown_distro(&distro);
            if out.success { Ok(format!("WSL 发行版 {} 已关闭", distro)) }
            else { Err(format!("关闭发行版失败: {}", out.combined().trim())) }
        }

        // ==================== Compose 插件与文件 ====================
        "compose_check" => {
            let distro = distro_of(&args);
            Ok(serde_json::to_string_pretty(&json!({
                "distro": distro,
                "compose_available": compose::compose_available(&distro),
            })).map_err(|e| e.to_string())?)
        }
        "compose_install" => {
            let distro = distro_of(&args);
            if compose::compose_available(&distro) {
                return Ok(format!("发行版 {} 已安装 docker compose 插件，无需安装", distro));
            }
            let mut log = String::new();
            let out = compose::install_compose_plugin(&distro, |l| { log.push_str(l); log.push('\n'); });
            let available = compose::compose_available(&distro);
            Ok(serde_json::to_string_pretty(&json!({
                "distro": distro,
                "success": out.success && available,
                "compose_available": available,
                "output": out.combined().trim(),
                "log": log.trim(),
            })).map_err(|e| e.to_string())?)
        }
        "compose_read_file" => {
            let distro = distro_of(&args);
            let path = arg_str(&args, "path").ok_or("缺少 path")?;
            compose::read_compose_file(&distro, &path)
        }
        "compose_write_file" => {
            let distro = distro_of(&args);
            let path = arg_str(&args, "path").ok_or("缺少 path")?;
            let content = arg_str(&args, "content").ok_or("缺少 content")?;
            compose::write_compose_file(&distro, &path, &content)
                .map(|_| format!("已保存 {} ({} 字节)", path, content.len()))
        }
        // ==================== 日志 / 容器文件传输 ====================
        "export_container_logs" => {
            let id = arg_str(&args, "id").ok_or("缺少 id")?;
            let path = arg_str(&args, "path").ok_or("缺少 path")?;
            let tail = args.get("tail").and_then(|v| v.as_u64()).unwrap_or(200) as u32;
            let logs = client().container_logs(&id, tail, true)?;
            std::fs::write(&path, logs.as_bytes()).map_err(|e| format!("写入文件失败: {}", e))?;
            Ok(format!("已导出 {} 字节到 {}", logs.len(), path))
        }
        "fs_download" => {
            let id = arg_str(&args, "id").ok_or("缺少 id")?;
            let path = arg_str(&args, "path").ok_or("缺少 path")?;
            let dest = arg_str(&args, "dest").ok_or("缺少 dest")?;
            let data = client().container_fs_read(&id, &path)?;
            std::fs::write(&dest, &data).map_err(|e| format!("写入本地文件失败: {}", e))?;
            Ok(format!("已下载 {} 字节到 {}", data.len(), dest))
        }
        "fs_upload" => {
            let id = arg_str(&args, "id").ok_or("缺少 id")?;
            let dir = arg_str(&args, "dir").ok_or("缺少 dir")?;
            let src = arg_str(&args, "src").ok_or("缺少 src")?;
            let data = std::fs::read(&src).map_err(|e| format!("读取本地文件失败: {}", e))?;
            let filename = std::path::Path::new(&src).file_name()
                .map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            client().container_fs_write(&id, &dir, &filename, &data)?;
            Ok(format!("已上传 {} -> {}/{} ({} 字节)", src, dir, filename, data.len()))
        }
        // ==================== 代理 / 版本升级 ====================
        "proxy_preview" => {
            let image = arg_str(&args, "image").ok_or("缺少 image")?;
            let template = arg_str(&args, "template").ok_or("缺少 template")?;
            Ok(proxy::apply_prefix(&image, &template))
        }
        "versions_update_docker" => {
            let distro = distro_of(&args);
            let out = versions::update_docker(&distro);
            let report = versions::check_versions(&distro);
            Ok(serde_json::to_string_pretty(&json!({
                "success": out.success,
                "output": out.combined().trim(),
                "versions": report,
            })).map_err(|e| e.to_string())?)
        }
        "versions_update_wsl" => {
            let distro = distro_of(&args);
            let out = versions::update_wsl();
            let report = versions::check_versions(&distro);
            Ok(serde_json::to_string_pretty(&json!({
                "success": out.success,
                "output": out.combined().trim(),
                "versions": report,
            })).map_err(|e| e.to_string())?)
        }
        // ==================== 系统安装 / 配置 ====================
        "wsl_install" => {
            let ubuntu = arg_bool(&args, "ubuntu");
            let location = arg_str(&args, "location");
            let out = match (ubuntu, &location) {
                (true, Some(loc)) if !loc.is_empty() => migration::install_wsl_at_location("Ubuntu", loc),
                (true, _) => wsl::install_wsl_with_ubuntu(),
                (false, _) => wsl::install_wsl_core(),
            };
            if out.success { Ok(format!("WSL 安装完成\n{}", out.combined().trim())) }
            else { Err(format!("WSL 安装失败: {}", out.combined().trim())) }
        }
        "wsl_update" => {
            let out = wsl::update_wsl();
            if out.success { Ok(format!("WSL 内核更新完成\n{}", out.combined().trim())) }
            else { Err(format!("WSL 更新失败: {}", out.combined().trim())) }
        }
        "wsl_install_at_location" => {
            let distro = arg_str(&args, "distro").ok_or("缺少 distro")?;
            let location = arg_str(&args, "location").ok_or("缺少 location")?;
            let out = migration::install_wsl_at_location(&distro, &location);
            if out.success { Ok(format!("发行版 {} 已安装到 {}\n{}", distro, location, out.combined().trim())) }
            else { Err(format!("安装失败: {}", out.combined().trim())) }
        }
        "wsl_reinstall" => {
            let distro = arg_str(&args, "distro").ok_or("缺少 distro")?;
            let location = arg_str(&args, "location").unwrap_or_default();
            let mut log = String::new();
            let out = migration::reinstall_wsl(&distro, &location, |l| { log.push_str(l); log.push('\n'); });
            if out.success { Ok(format!("发行版 {} 重装完成\n{}", distro, out.combined().trim())) }
            else { Err(format!("重装失败: {}\n{}", out.combined().trim(), log.trim())) }
        }
        "set_distro" => {
            let distro = arg_str(&args, "distro").ok_or("缺少 distro")?;
            let list = wsl::list_distros();
            let exists = list.iter().any(|d| d.name.eq_ignore_ascii_case(&distro));
            Ok(serde_json::to_string_pretty(&json!({
                "distro": distro,
                "exists": exists,
                "available": list.iter().map(|d| &d.name).collect::<Vec<_>>(),
                "note": "CLI 为无状态进程，无法持久切换；请对每次调用使用 --distro 参数指定发行版",
            })).map_err(|e| e.to_string())?)
        }
        "install_docker" => {
            let distro = distro_of(&args);
            let out = docker_backend::install_docker(&distro, |_| {});
            if !out.success { return Err(format!("安装 Docker 失败: {}", out.combined().trim())); }
            let grp = docker_backend::add_user_to_docker_group(&distro, &win_user());
            Ok(format!("Docker 安装完成\n{}\n用户组: {}", out.combined().trim(), grp.combined().trim()))
        }
        "fix_permission" => {
            let distro = distro_of(&args);
            let out = docker_backend::fix_permission(&distro, &win_user());
            if out.success { Ok(format!("权限修复完成\n{}", out.combined().trim())) }
            else { Err(format!("权限修复失败: {}", out.combined().trim())) }
        }
        "configure_daemon" => {
            let distro = distro_of(&args);
            let out = docker_backend::configure_daemon(&distro);
            if out.success { Ok(format!("daemon.json 配置完成\n{}", out.combined().trim())) }
            else { Err(format!("配置失败: {}", out.combined().trim())) }
        }
        "create_context" => {
            let out = docker_backend::create_windows_context();
            if out.success { Ok(format!("docker context 创建完成\n{}", out.combined().trim())) }
            else { Err(format!("创建 context 失败: {}", out.combined().trim())) }
        }
        "diagnostics_run" => {
            let distro = distro_of(&args);
            let user = win_user();
            let c = client();
            let api_online = c.ping().unwrap_or(false);
            let info = c.info().ok();
            let h = docker_backend::health_check(&distro, &user);
            Ok(serde_json::to_string_pretty(&json!({
                "app_version": env!("CARGO_PKG_VERSION"),
                "wsl_version": wsl::wsl_version_text(),
                "distros": wsl::list_distros(),
                "distro": distro,
                "user": user,
                "docker_cli_version": h.docker_version,
                "engine_version": info.as_ref().map(|i| i.server_version.clone()).unwrap_or_default(),
                "api_endpoint": docker_backend::ENGINE_HTTP,
                "api_ping": api_online,
                "health": {
                    "distro_installed": h.distro_installed,
                    "docker_installed": h.docker_installed,
                    "engine_running": h.engine_running,
                    "user_in_group": h.user_in_group,
                    "tcp_ready": h.tcp_ready,
                }
            })).map_err(|e| e.to_string())?)
        }
        // ==================== Docker Desktop 迁移 / 卸载 ====================
        "dd_migrate" => {
            let target = arg_str(&args, "target").ok_or("缺少 target")?;
            let tar_path = arg_str(&args, "tar_path").ok_or("缺少 tar_path")?;
            let mut log = String::new();
            let out = migration::migrate_docker_data(migration::DD_DATA_DISTRO, &target, &tar_path, |l| { log.push_str(l); log.push('\n'); });
            if out.success { Ok(format!("Docker Desktop 数据已迁移到 {}\n{}", target, out.combined().trim())) }
            else { Err(format!("迁移失败: {}\n{}", out.combined().trim(), log.trim())) }
        }
        "dd_uninstall" => {
            let mut log = String::new();
            let out = migration::uninstall_docker_desktop(|l| { log.push_str(l); log.push('\n'); });
            if out.success { Ok(format!("Docker Desktop 已卸载\n{}", out.combined().trim())) }
            else { Err(format!("卸载失败: {}\n{}", out.combined().trim(), log.trim())) }
        }

        _ => Err(format!(
            "未知工具 {}。可用: {}",
            name,
            TOOLS.iter().map(|(n, _)| *n).collect::<Vec<_>>().join(", ")
        )),
    }
}
