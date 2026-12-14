# wsldock 全量代码审计报告（v1.0.3）

- 日期：2026-12-14
- 范围：commit `main` 当前版本，Rust 后端 + Vue 前端 + Tauri 配置全量
- 方法：人工通读后端核心（command/wsl/docker/migration/compose/proxy/commands/docker/client/stream/tools/cli）+ 前端服务层/关键视图 + 配置层核对
- 关联文档：[PHASE0_AUDIT.md](./PHASE0_AUDIT.md)（Phase 0 阶段性审计，部分风险如 R1/TLS 改造已在 P1 规划中）

## 总体结论

代码质量较高，无需大规模重构：

- shell 注入防护（`sq()` 单引号包装）在 compose/迁移路径全线贯彻，`migrate_docker_data` 另有引号/分号黑名单 + SHA-256 双端校验
- GUI 危险操作（删镜像/compose down/重装等）均有 `ConfirmDialog`
- WSL UTF-16LE 输出解码、维护模式（vhdx 移动期间暂停轮询/保活）等真实坑位处理细致
- 更新器公钥固定 + GitHub endpoint；阻塞操作统一 `spawn_blocking`，UI 不卡

以下按严重程度列出问题与修改方向。

---

## 🔴 高优先级（建议立即处理）

### H1. CSP 为 null

**位置**：`src-tauri/tauri.conf.json:26`

```json
"security": { "csp": null }
```

**问题**：生产环境无内容安全策略，WebView 无纵深防御。当前前端无 v-html 注入点（仅 AppIcon 的静态 SVG），实际风险可控，但属于 Tauri 官方明确要求配置的项。

**修改方向**：设置严格 CSP，至少 `default-src 'self'`；CodeMirror/xterm 等本地资源用 `'self'` 覆盖，如有内联样式再补 `style-src 'self' 'unsafe-inline'`（Vue SFC 运行时样式需要）。改完在 dev + release 双环境回归。

### H2. MCP/CLI 工具层暴露破坏性操作且无确认门

**位置**：`src-tauri/src/tools.rs:92-106`（TOOLS 清单）、`src-tauri/src/bin/cli.rs`（MCP server）

**问题**：`wsldock-cli` 是 MCP server，工具清单暴露 `dd_uninstall`（卸载 Docker Desktop）、`wsl_reinstall`（注销发行版清空全部数据）、`prune`、`fs_delete`、`remove_*` 等。GUI 有 ConfirmDialog，但 MCP/CLI 通道无任何确认或白名单——接入 AI Agent 后一次误调用即可清空发行版。

**修改方向**：
1. 为破坏性工具加 `confirm: true` 必填参数（schema 中声明，未传则返回「需要 confirm=true」的结构化错误）
2. 增加 `--read-only` / 环境变量开关，MCP 默认只注册读操作
3. 文档中明确列出破坏性工具清单及其风险

### H3. 迁移临时 tar 路径可预测且位于公共目录

**位置**：`src-tauri/src/commands/migration.rs:49-53`

```rust
let tar_path = format!("C:/Windows/Temp/wsldock-migrate-{}.tar.gz", ts);
```

**问题**：秒级时间戳 + `C:\Windows\Temp` 公共目录。含完整 Docker 数据的 tar 在可预测路径落盘数分钟；管理员运行时存在被同机低权进程抢占/替换（TOCTOU）风险；非管理员时该目录可能直接写失败。

**修改方向**：改用 `std::env::temp_dir()`（每用户隔离）+ `uuid::Uuid::new_v4()` 随机文件名（uuid 依赖已引入）。

---

## 🟡 中优先级

### M1. DockerClient 每次调用新建 reqwest Client

**位置**：`src-tauri/src/docker/client.rs:178-188`

**问题**：`http()` 每次 new blocking Client、丢弃连接池。前端 2-3 秒 stats 轮询 + 15 秒健康检查持续新建连接，浪费且拖慢请求。

**修改方向**：把 `reqwest::blocking::Client` 存入 `DockerClient` 字段（短/长超时各建一个，或用 `RequestBuilder::timeout()` 按请求覆盖），`DockerClient` 已 Clone 放入 AppState，改动面小。

### M2. 任务日志/完成事件匹配逻辑不可靠

**位置**：`src/stores/app.ts:142-164`

**问题**：`appendTaskLog` 用 `task.title.includes(taskName)` 模糊匹配；`task:completed` 取「任意 running task」。并发任务（compose up + push 同时跑）时日志与完成状态会串。

**修改方向**：后端所有 `task:log` / `task:completed` 事件带唯一 `taskId`（复用后端已有的 task 名或新增 uuid），前端 `addTask` 返回的 id 与之绑定，精确查找。涉及 `commands/docker.rs`、`commands/migration.rs` 全部 emit 点。

### M3. configure_daemon 硬编码 dockerd 路径

**位置**：`src-tauri/src/backend/docker.rs:136`

**问题**：drop-in 写死 `ExecStart=/usr/bin/dockerd`。apt 装 docker.io 没问题，但手动装到 `/usr/local/bin` 或其他发行版布局会启动失败。

**修改方向**：脚本内先 `command -v dockerd` 探测实际路径再写入 drop-in；与 PHASE0 R1 的「读 `systemctl cat docker` 生成最小 drop-in」改造合并做。

### M4. CLI 传密码走命令行参数

**位置**：`src-tauri/src/bin/cli.rs:176`

**问题**：`--password` 明文出现在命令行，本机任意进程可从进程列表读到。

**修改方向**：支持 `--password-stdin` / 环境变量 `WSLDOCK_REGISTRY_PASSWORD` 读取；文档标注命令行方式的风险。（推送链路本身干净：密码只进 `X-Registry-Auth` 头，`client.rs:1004`，不落日志。）

### M5. 部分 URL 拼接未 urlencode

**位置**：`src-tauri/src/docker/client.rs:312`（container_action）、`:588`（container_logs）、`:499`（remove_container）、`:1527`（inspect_image）

**问题**：id/name 直接 format 进路径。来源正常时无害，但 CLI/MCP 传入含 `/` 的名称会改变请求路由（同文件 exec/fs 系列已用 `urlencode`，风格不一致）。

**修改方向**：统一补 `urlencode()`；顺带审计 `format!("{}/containers/...")` 全部拼接点。

### M6. 终端会话锁中毒会 panic

**位置**：`src-tauri/src/docker/stream.rs:190`（terminal_input）、`:242`（terminal_alive）

**问题**：`lock().unwrap()`，同文件 `close_terminal`（:230）却是 `if let Ok`。任一线程 panic 持锁后连锁 panic。

**修改方向**：统一改为 `if let Ok(...)` 降级（input 报「会话已断开」，alive 返回 false）。

---

## 🟢 低优先级

| # | 问题 | 位置 | 修改建议 |
|---|------|------|----------|
| L1 | 15s 健康轮询 setInterval 未存句柄（根组件影响小，dev HMR 会叠加） | `src/App.vue:169` | 存句柄 + onUnmounted 清理 |
| L2 | `setupEventListeners` 返回的 UnlistenFn 被丢弃 | `src/stores/app.ts:157-168` | 收集 unlisten，store 重置/HMR 时调用 |
| L3 | 伪流式：`run_program_streaming` 执行完才一次性回调，安装进度条实际不动（注释已声明） | `backend/command.rs:156-177` | 后续改为真流式（BufReader 逐行读 stdout），或 UI 明示「完成后汇总」 |
| L4 | health_check 脚本 format! 嵌 user（来源为 USERNAME 环境变量，风险低但风格不一致） | `backend/docker.rs:241` | 与 M3 一起整改为参数化 |
| L5 | compose.rs 末尾死代码 | `backend/compose.rs:382-383` | 删除 `use ... as _rirs_alias` |
| L6 | `wsl_reinstall` 括号后直接跟语句，格式瑕疵 | `commands/migration.rs:116` | cargo fmt |
| L7 | 推送密码 ref 推送失败后不清空（对话框重开时会清，影响极小） | `src/views/ImagesView.vue:120` | doPush finally 中清空 pushPass |
| L8 | `pushEvent(raw: any)` 动态读字段，类型安全弱 | `src/stores/app.ts:188` | 定义 DockerEvent payload 类型 |

---

## 设计层面提醒（非缺陷，建议文档化）

1. **引擎 TCP 127.0.0.1:2375 无 TLS/认证**（`backend/docker.rs:9`）：仅绑 localhost，但本机任意进程/用户可拿 Docker root 等价权限——与 Docker Desktop「Expose daemon」同级风险。README 应明示；TLS 2376 改造已在 PHASE0 P1 规划中。
2. **compose 文件读写以 root 执行于发行版内**（`backend/compose.rs:73-116`）：可读写发行版内任意路径，GUI 场景合理；接 MCP 后与 H2 叠加，需在 H2 的确认门中覆盖 `compose_write_file`。
3. **全局默认 root（DefaultUid=0 + `-u root`）**：为跳过 OOBE 的合理取舍，注释已说明，保持现状。

---

## 建议修复顺序

| 批次 | 内容 | 工作量 |
|------|------|--------|
| 第 1 批 | H3（临时路径，一行级改动）→ L5/L6（顺手清理） | 小 |
| 第 2 批 | H2（MCP 确认门 + read-only 模式）→ M4（CLI 密码） | 中 |
| 第 3 批 | H1（CSP）→ M1（Client 复用）→ M6（锁降级） | 中 |
| 第 4 批 | M2（任务事件 taskId 化）→ M5（urlencode 统一）→ M3（与 PHASE0 P1 drop-in 改造合并） | 中 |

## 回归验证基线

- `cargo test`（versions 探针测试）
- `npm run build`（vue-tsc 类型检查）
- GitHub Actions Build workflow（push/PR 全量构建 MSI）
- 手工冒烟：体检 6 项 / 镜像拉取运行 / exec / 终端 / compose up-down / 迁移预检（每批修复后跑对应项）
