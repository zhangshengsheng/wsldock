# wsldock Phase 0 代码审计报告

- 日期：2026-12-09
- 依据：《完整技术实施方案 V2.0》第 0.2 节（先审计，后修改）
- 范围：commit `1f83e52e`（feat: 镜像运行容器、容器终端、SVG 图标与 GitHub CI）

---

## 1. 仓库结构与技术栈（实际核实）

```
wsldock/
├── src/                          # Vue 3 + TS 前端（约 2000 行）
│   ├── App.vue / router.ts / main.ts
│   ├── stores/app.ts             # Pinia 全局状态
│   ├── services/tauri.ts         # IPC 封装（call/tryCall/callRetry/errorText）
│   ├── components/               # AppIcon(SVG 图标)/ConfirmDialog/RunContainerDialog/TaskDrawer/VersionCard
│   └── views/                    # 9 个页面：Dashboard/Containers/Compose/Images/
│                                 #          Networks/Volumes/System/Migration/Settings
├── src-tauri/src/                # Rust 后端（约 1400 行）
│   ├── lib.rs                    # Tauri 入口（命令注册、保活、RunEvent::Exit 清理）
│   ├── state.rs                  # AppState（client/distro/user/keepalive，内存态）
│   ├── models.rs                 # ApiResponse = Result<T, ApiError>
│   ├── backend/                  # WSL 命令层：command(解码/静默)/wsl/docker/migration/
│   │                             #   versions(版本检测)/proxy(镜像代理)
│   ├── commands/                 # IPC：system/docker/proxy/migration
│   └── docker/client.rs          # 自研 Engine API 客户端（reqwest blocking）
├── .github/workflows/build.yml   # CI：push/PR 构建 MSI+exe，v* 标签发 Release
└── legacy-egui-src/              # 旧 egui 备份（不参与构建）
```

- 技术栈：Tauri 2.13 + Vue 3 + TS + Vite + Pinia；Rust 侧 reqwest blocking + `spawn_blocking`
- 入口：`src-tauri/src/lib.rs`（`tauri::Builder::run`）；前端 `src/main.ts`
- **egui 主线已不存在**（V2.0 §3.4 的两个分支中处于「Tauri 已是主线：继续完善」）

## 2. README 功能与代码实现对照表

| 模块 | README 声明 | 源码核实结论 | V2.0 分类 |
|---|---|---|---|
| Dashboard | 在线状态/体检/Engine 信息 | ✅ 已实现（体检为单次 wsl 调用，0.3s） | 保留增强 |
| Containers | 列表/搜索/过滤/批量/启停/暂停/删除 | ✅ 已实现 | 保留增强 |
| 日志 | 抓取/复制 | ✅ 一次性抓取（tail N）；**无实时 follow** | 需升级 |
| 容器终端 | exec 执行命令 | ⚠️ 命令式 exec（`sh -c`，非交互）；**无 TTY/xterm.js** | 需升级 |
| Images | 列表/拉取/删除 | ✅ 已实现；拉取进度为完成后汇总行，非 layer 实时流 | 增强 |
| 运行容器 | 一键 docker run | ✅ 已实现（端口/环境/挂载/重启策略等） | 已超前 |
| Networks | 概览 | ⚠️ **仅列表**（无创建/删除/连接容器） | 需补齐 |
| Volumes | 概览 | ⚠️ **仅列表**（无创建/删除/备份） | 需补齐 |
| Compose | 按 label 分组 | ⚠️ 仅前端分组展示；**后端无 up/down/logs/pull** | 需正式实现 |
| WSL 管理 | 安装/指定位置/重装 | ✅ 已实现（重装有二次确认） | 保留+保护 |
| Docker 安装 | apt 安装/组权限修复 | ⚠️ 用 ubuntu 源 `docker.io`，**非官方 docker-ce 仓库** | 需改造 |
| Engine 控制 | 启停/重启 | ✅ 已实现；**操作前无状态校验** | 增强 |
| API 连接 | TCP 127.0.0.1:2375 | ⚠️ **无认证明文 TCP**（见风险 R1） | 需重设计 |
| Desktop 检测 | 检测内部发行版 | ✅ 已实现（docker-desktop / docker-desktop-data） | 保留适配 |
| Desktop 迁移 | /var/lib/docker 复制 | 🔴 **原始 tar 复制 = V2.0 模式 E（默认禁用）**，且有缺陷（见 R2） | 需重构 |
| Desktop 卸载 | 注销发行版/winget | ✅ 已实现；无预检查清单/输入确认短语 | 需拆分保护 |
| 版本检测 | 三态判断 | ✅ 已实现（apt Candidate + GitHub Releases，实测通过） | 保留 |
| 镜像代理 | 预设+前缀加速 | ✅ 已实现（可自由增删，localStorage 持久） | 保留 |
| 引擎保活 | — | ✅ 已实现（常驻 wsl 会话防 vmIdleTimeout） | 保留 |
| 任务中心 | TaskDrawer | ⚠️ 前端抽屉展示；**无状态机/持久化/断点恢复** | 需正式实现 |
| 资源监控 | — | ❌ 未实现 | 分阶段新增 |
| 配置持久化 | — | ❌ 仅 localStorage 存代理前缀；连接/发行版选择重启即失 | 需新增 |

## 3. 风险清单（按严重度）

### 🔴 R1 — 无认证 Docker API（违反 V2.0 §4.1/§15.1）
`backend/docker.rs:136` 写死 `ExecStart=/usr/bin/dockerd -H fd:// -H tcp://127.0.0.1:2375`。
虽只监听 localhost，但本机任意进程可无认证控制引擎（可挂载宿主根目录）。
V2.0 要求默认 TLS 双向认证 2376，且「禁止写死 `/usr/bin/dockerd`」，需基于 `systemctl cat docker` 实际生成最小 drop-in。

### 🔴 R2 — 迁移实现属于默认禁用的模式 E，且有真实缺陷
`backend/migration.rs::migrate_dd_data`：
1. **打包源数据前不检查源 Engine 是否在运行**（违反 §7.2.5「不允许在源 Engine 运行时复制内部数据目录」）——热拷贝 overlay2 会得到不一致快照；
2. **`chown -R root:root /var/lib/docker`** 直接破坏全部 UID/GID 权限，导入后容器卷属主失真；
3. 无迁移清单、无 SHA-256 校验、无逐对象状态、无回滚（仅目标端 `/var/lib/docker.bak.*`）；
4. 未识别 Docker Desktop 版本/存储驱动兼容性。
结论：迁移功能必须按 §7.4 模式 A/B/C 重构为逻辑迁移；现有实现只能保留为「灾难恢复」后备并加显著警告。

### 🟠 R3 — Docker 安装源不符
使用 Ubuntu 仓库 `docker.io`；V2.0 §16.2 要求官方 apt 仓库（docker-ce + compose-plugin + buildx）。
现存安装不可自动卸载替换，需提供「迁移到官方源」的展示计划式流程。

### 🟠 R4 — 无任务/配置持久化
无 SQLite；任务状态、连接记录、上次发行版均不持久。重启后无法恢复上次连接（§1.3.8 不满足）、任务中断无法标记 interrupted（§9.3）。

### 🟠 R5 — 工程质量
- `state.rs` 等生产路径存在 `lock().unwrap()`；
- 迁移脚本用 `'{p}'` 字符串格式化拼路径（当前路径由应用生成，风险低，但违反 §0.1.9 参数化原则）；
- 命令执行层无统一超时上限与输出上限（§5.4）。

### 🟡 已符合项
- WSL 命令统一走 `backend/command.rs`（参数数组 + UTF-16LE 自动解码 + CREATE_NO_WINDOW）✅
- Tauri capability 最小权限（core:default + event + window）✅
- 前端不直连 Docker API、不执行 shell（全部经 IPC）✅
- 长任务 `spawn_blocking`，UI 不卡 ✅
- 破坏性操作（重装/删除/升级）有二次确认 ✅

## 4. 连接方式现状

`DockerClient { base: "http://127.0.0.1:2375", timeout: 20s }`，reqwest blocking 直连。
- 优点：简单、已实测稳定（含保活）
- 缺陷：无 TLS、无连接抽象枚举、无状态机（§4.4 的 14 态）、无健康检查分级
- 改造决策：**保留自研 client、不引入 Bollard**——§0.1.16 明确禁止为重构重写业务逻辑；现有 client 已覆盖 list/run/exec/logs/pull 且经过回归。Phase 1 在此基础上加 `ConnectionKind` 抽象与 TLS（reqwest `identity()` 原生支持 PKCS#12 客户端证书）。

## 5. 回归测试基线

现有可重复验证手段：
- `cargo test`（versions 探针测试）
- `npm run build`（vue-tsc 类型检查）
- GitHub Actions `Build` workflow（push/PR 全量构建 MSI）
- 手工冒烟：体检 6 项 / 镜像拉取运行 / exec / 网络·卷列表 / 版本检查（本机已验证通过）

Phase 1 起每阶段追加：连接状态机单元测试、drop-in 生成解析测试、迁移 manifest 测试。

## 6. 分阶段实施顺序（对齐 §21，结合现状裁剪）

| 阶段 | 内容 | 验收标准 |
|---|---|---|
| **P0（本报告）** | 审计 + 基线 | 不改行为；CI 可重复构建 |
| **P1 安全连接** | ConnectionKind 抽象、TLS 2376（WSL 内 openssl 生成 CA/服务端/客户端证书，客户端私钥入 DPAPI）、drop-in 安全生成（读 systemctl cat、备份、语法检查、失败回滚）、连接状态机 14 态、SQLite(rusqlite) 持久化连接/设置/任务记录、2375→2376 兼容迁移向导 | Windows 与 WSL 两端连同一 Engine；无无认证 2375 默认；重启恢复上次连接 |
| **P2 可靠性** | 错误码体系（§14.1 全量）、Engine 启停前状态校验、任务中心基础版（状态机+持久化+中断标记）、Compose V2/Buildx 插件检测 | 现有 README 功能全部回归 |
| **P3 管理闭环** | Networks/Volumes CRUD（引用检查+二次确认）、Compose up/down/logs/pull（WSL 参数数组调 compose CLI）、容器详情抽屉、日志实时 follow（multiplexed 流）、xterm.js 交互终端（exec TTY + resize） | 不开终端完成日常管理 |
| **P4 备份恢复** | Manifest schema、镜像/卷/Compose 备份、SHA-256、恢复向导 | 备份可验证、恢复可测试 |
| **P5 迁移重构** | 模式 A/B/C 逻辑迁移、布局检测矩阵、清单/校验/报告/回滚；现有 tar 方式降级为「灾难恢复」隐藏入口 | §20.3 受支持场景通过；不支持场景安全退出 |
| **P6 桌面体验** | 托盘、开机启动、资源监控（stats 采样）、通知 | 开机即用 |
| **P7 卸载发布** | 卸载预检查清单、确认短语、签名、文档 | 保留回滚备份前提下独立使用 |

## 7. 计划修改文件清单（Phase 1 预告）

- 新增：`src-tauri/src/docker/connection.rs`（Kind/状态机）、`src-tauri/src/docker/tls.rs`（证书生成/轮换/DPAPI）、`src-tauri/src/storage/db.rs`（rusqlite）
- 修改：`backend/docker.rs`（drop-in 安全生成）、`docker/client.rs`（TLS 接入）、`state.rs`（持久化）、`commands/system.rs`（连接诊断命令）、`src/views/SettingsView.vue`（连接管理 UI）
- 新依赖：`rusqlite`（bundled）、`thiserror`；reqwest 已含 native-tls 特性需确认启用
