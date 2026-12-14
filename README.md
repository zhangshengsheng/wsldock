# wsldock

Windows + WSL2 的 Docker 桌面管理器，对标 Docker Desktop 的日常管理能力。

- **技术栈**：Tauri 2 + Rust + Vue 3 + TypeScript（v0.2 起；v0.1 为 egui 原生版，代码在 `legacy-egui-src/`）
- **理念**：参考 berth —— 原生窗口、单进程后端、不捆绑引擎；额外提供一键安装、迁移与镜像加速
- **原则**：数据安全优先于自动化；状态真实优先于界面好看；可恢复优先于一键操作

## 功能

### 总览 Dashboard
- 引擎在线状态、资源概览（容器/镜像/网络/卷计数）
- 六项环境体检（WSL / Docker / 引擎 / docker 组 / TCP 端点 / API）
- Engine 详情（版本、OS、内核、CPU、内存、存储驱动）

### 容器 Containers
- 列表、搜索、状态过滤、多选批量操作
- 启动 / 停止 / 重启 / 暂停 / 删除（确认对话框）
- 日志查看（行数控制、时间戳、复制）
- **容器终端**：非交互式 exec，在容器内执行命令并返回输出（支持指定用户），适合快速查看容器内部状态

### 镜像 Images / Compose / 网络 / 卷
- 镜像列表、拉取（进度）、删除
- **运行容器**：从镜像一键 `docker run`，支持容器名、端口映射、环境变量、目录挂载（含只读）、
  启动命令、工作目录、重启策略、网络、退出后自动删除、特权模式、分配 TTY
- Compose 项目按 `com.docker.compose.project` 标签自动分组
- **新建项目向导**：选择保存目录 + 6 种模板，自动创建 `<目录>/<项目>/compose.yaml`
- **文件浏览器**：浏览发行版内任意目录，只读高亮 compose 文件，可直接在当前目录新建文件
- 编辑器内保存（Ctrl+S）后自动用 `docker compose config -q` 校验，支持 Up / Restart / Down 与服务状态
- 最近打开的项目保存在本地，一键回到上次编辑位置
- 网络与卷在「资源」页支持创建 / 删除 / 清理

### 应用商店 Store
- **本地目录**：8 个分类（工作办公 / 影音娱乐 / AI 智能 / 开发编码 / 实用工具 / 下载传输 / 效率提升 / 游戏娱乐），52 款精选应用，按关键词、标签与分类筛选
- **云端搜索**：调用 Docker Hub 公开接口 `GET /v2/search/repositories/?query=...` 搜索公共镜像，展示星标数、拉取数与官方标记；可按拉取数 / 星标数排序，判断镜像热度
- **Portainer 模板源**：内置 [Lissy93/portainer-templates](https://github.com/Lissy93/portainer-templates) 的 500+ 个 v3 模板，支持关键词、分类、容器/Stack 类型筛选；容器模板复用「运行容器」弹窗，Stack 模板自动下载对应仓库的 Compose 文件后跳转到 Compose 页确认创建。模板列表缓存 6 小时，可手动刷新；内置 7 个候选源（raw / jsdelivr / ghproxy 加速镜像）依次回退，成功的源会被记住；也可在页面里配置自定义源 URL（支持自托管 `lissy93/portainer-templates` 容器）
- 三者均复用同一套部署流程：镜像缺失时自动拉取，端口、环境变量、挂载等参数安装前可完整修改

### 系统 System
- WSL 发行版列表、设为目标、设置默认
- 引擎启停 / 重启（危险操作二次确认）
- 一键诊断报告（脱敏，可复制）
- **版本与更新**：Docker / WSL 当前版本 vs 最新版本，三态判断（需更新 / 已是最新 / 无法检查），一键升级（需输入确认短语）

### 安装与连接 Settings
- 目标发行版选择
- 一键安装 Docker（apt）+ 加入 docker 组 + 配置 TCP 端点
- **镜像代理（国内加速）** —— 见下

### 迁移与重装 Migration
- Docker Desktop 检测（应用 + 内部发行版 + 数据量）
- `docker-desktop-data` 的 `/var/lib/docker` 迁移到目标发行版（先备份）
- 卸载 Docker Desktop（注销发行版与卸载应用分别报告）
- WSL 指定盘安装（`wsl --install -d X --location <路径>`）
- 重装 WSL（输入确认短语 `REINSTALL WSL` + 二次确认）

## 镜像代理（国内加速）

解决"国内直接拉 Docker Hub 镜像失败"的问题，提供两种互补方式：

1. **registry-mirrors（引擎级）**：写入 `/etc/docker/daemon.json` 的 `registry-mirrors` 字段并重启引擎。内置 DaoCloud、中科大、网易、腾讯云等预设，也支持阿里云专属地址与自定义 URL。
   - 注意：不写 `hosts` 字段，避免与 systemd 的 `-H fd://` 冲突（这是之前的踩坑点）。
2. **拉取前缀（应用级）**：拉取时自动把镜像名改写为带代理前缀的地址，例如 `nginx:latest` → `docker.m.daocloud.io/library/nginx:latest`。带 registry 的镜像（如 `ghcr.io/...`）不会被改写。
   - 设置页提供实时预览与 `alpine` 拉取测试。

## CLI 与 MCP（供脚本 / AI 调用）

全部功能封装为 80 个工具（CLI 与 MCP 共用同一执行核心 `tools.rs`），随 MSI 附带 `wsldock-cli.exe`。覆盖容器（创建/启动/查看/复制/编辑/重命名/提交/导出/删除）、镜像（下载/详情/打标签/导入/导出/推送/构建/扫描）、网络与卷、Compose（项目 + 插件安装 + 文件读写）、容器内文件浏览/上传/下载、日志导出、WSL/引擎安装配置与版本升级、Docker Desktop 迁移/卸载、镜像代理、测试诊断全流程。

> CLI 会自动为 WSL 发行版建立保活会话并等待引擎就绪，避免 WSL2 空闲回收导致命令间引擎掉线。`commit` 走 WSL 内 docker CLI（unix socket），兼容 Docker 29 对 TCP 端点的限制。
>
> 与 GUI 的 90 个 Tauri 命令对照：除日志跟随、事件流、交互式终端这类需要长连接的流式接口外，其余功能均有对应工具。破坏性操作已加强制确认门，详见下方「MCP / CLI 安全门」。

```bash
wsldock-cli status                          # 状态
wsldock-cli ps --all                        # 容器列表
wsldock-cli tools                           # 列出全部工具
wsldock-cli call list_networks '{}'         # 直接调用工具
wsldock-cli mcp                             # 启动 MCP server（stdio JSON-RPC）
```

AI 接入（MCP 配置）：
```json
{ "mcpServers": { "wsldock": { "command": "C:\\Program Files\\wsldock\\wsldock-cli.exe", "args": ["mcp"] } } }
```

### 安全门（破坏性操作 / 只读模式）

GUI 的二次确认在 CLI / MCP 通道由**强制确认门**替代：下列工具必须显式传 `confirm=true`（CLI 为 `--confirm` 或 `-y`）才会执行，否则返回结构化错误。AI Agent 接入后不会因一次误调用删除数据或卸载组件。

| 类别 | 工具 |
|------|------|
| 删除 / 清理 | `remove_container`、`remove_image`、`remove_network`、`remove_volume`、`fs_delete`、`prune`、`compose_down` |
| 数据 / 系统 | `dd_uninstall`、`dd_migrate`、`migrate_docker_data`、`wsl_reinstall`、`wsl_shutdown`、`move_vhdx`、`compose_write_file` |
| 服务中断 / 升级 | `engine_control`、`container_action`、`recreate_container`、`versions_update_docker`、`versions_update_wsl` |
| 安装 / 配置 | `install_docker`、`configure_daemon` |

- **只读模式**：`wsldock-cli mcp --read-only` 或环境变量 `WSLDOCK_READ_ONLY=1`。此时 `tools/list` 只暴露只读工具，任何写操作（包括上表工具）在 `tools/call` 阶段被拒绝。
- **推送密码**：推荐 `--password-stdin` 或 `WSLDOCK_REGISTRY_PASSWORD` 环境变量；`--password` 明文出现在进程列表，仅作兼容保留。

### 测试 / 诊断接口（AI 一键自检）

| 工具 | CLI | 说明 |
|------|-----|------|
| `selftest` | `wsldock-cli selftest [--mode write]` | 逐项检查 WSL / 引擎 / 容器 / 镜像 / 网络 / 卷 / 磁盘 / 工具清单，返回结构化 `{summary:{total,passed,failed,all_ok}, checks:[{name,ok,detail,ms}]}`。`mode=write` 附带创建并清理测试网络/卷的往返测试 |
| `doctor` | `wsldock-cli doctor` | 环境诊断，返回 `{verdict, environment, issues:[{level,code,message,fix}]}`，问题带修复建议（healthy/degraded/unhealthy） |
| `probe_tool` | `wsldock-cli probe <工具名> '<json参数>'` | 探测单个工具，返回 `{tool,ok,ms,result/error}`，便于 AI 逐个测试（不允许嵌套调用以上三个工具） |

三者均通过 MCP `tools/call` 调用，返回 JSON 文本；`isError` 仅表示工具本身执行异常，自检失败项以 `ok:false` 呈现在报告中。

### 全流程 CLI 速查

```bash
# 容器：下载 → 创建启动 → 查看 → 复制 → 编辑 → 提交 → 删除
wsldock-cli pull alpine
wsldock-cli run alpine --name web sleep infinity   # -- 后为容器命令
wsldock-cli ps --all
wsldock-cli clone web web2                          # 复制
wsldock-cli rename web2 web3                        # 编辑/重命名
wsldock-cli commit web --repo myimg --tag v1        # 提交为镜像
wsldock-cli top web && wsldock-cli logs web --tail 20 && wsldock-cli fs ls web /
wsldock-cli rm web --force && wsldock-cli rm web3 --force

# 镜像：详情 → 打标签 → 导出 → 导入 → 扫描
wsldock-cli inspect-image alpine
wsldock-cli tag alpine --repo myimg --tag latest
wsldock-cli export-image alpine --path D:/images/alpine.tar
wsldock-cli load D:/images/alpine.tar
wsldock-cli scan alpine                             # Trivy 漏洞扫描（首次需先准备 trivy 镜像）
# 首次扫描：避免同步阻塞 15 分钟拉取，分步执行（AI 同样适用）
wsldock-cli pull docker.m.daocloud.io/aquasec/trivy:latest   # 或用 proxy_set 配置加速后 pull aquasec/trivy:latest
wsldock-cli call scan_image '{"image":"alpine","trivy_image":"docker.m.daocloud.io/aquasec/trivy:latest"}'
# 漏洞库源不可达时（常见 FATAL: failed to download vulnerability DB），
# 实测国内可用：DaoCloud 的 trivy-db 镜像（alpine 扫描返回 {"total":0,"vulns":[]}）
wsldock-cli call scan_image '{"image":"alpine","trivy_image":"docker.m.daocloud.io/aquasec/trivy:latest","trivy_args":["--db-repository","docker.m.daocloud.io/aquasec/trivy-db:2"]}'
# 未就绪时 scan_image 会快速失败并给出分步指引；显式 allow_pull=true 才自动拉取

# 网络与卷
wsldock-cli net-create mynet && wsldock-cli net-rm mynet
wsldock-cli vol-create myvol && wsldock-cli vol-rm myvol

# 代理 / 系统
wsldock-cli proxy get && wsldock-cli proxy set --mirrors https://docker.m.daocloud.io
wsldock-cli proxy test && wsldock-cli versions-check && wsldock-cli info

# Compose 插件与文件、日志/文件传输
wsldock-cli compose-check && wsldock-cli compose-install   # 自动安装 docker compose 插件
wsldock-cli compose-read /opt/app/docker-compose.yml
wsldock-cli compose-write /opt/app/docker-compose.yml --content 'services: {}'
wsldock-cli export-logs web --path D:/logs/web.log --tail 200
wsldock-cli fs-download web /etc/hostname --dest D:/tmp/hostname
wsldock-cli fs-upload web /tmp --src D:/tmp/upload.txt
wsldock-cli proxy-preview nginx --template 'docker.m.daocloud.io/{image}'
wsldock-cli diagnostics                                     # 脱敏诊断报告

# 系统安装 / 维护（部分为破坏性操作，执行前确认）
wsldock-cli install-docker && wsldock-cli fix-permission && wsldock-cli configure-daemon
wsldock-cli create-context && wsldock-cli versions-update-docker
wsldock-cli wsl-install --ubuntu && wsldock-cli wsl-update
wsldock-cli set-distro Ubuntu                               # 校验发行版；逐次用 --distro 指定
```

## 构建与打包

```bash
npm install
npm run build                 # 前端类型检查 + 打包资源

npx tauri build --no-bundle   # 仅 exe
# 产物：src-tauri/target/release/wsldock.exe

npx tauri build               # exe + MSI 安装包（含自动更新产物）
# 产物：src-tauri/target/release/bundle/msi/wsldock_1.0.3_x64_zh-CN.msi
# 更新签名：同目录下的 wsldock_1.0.3_x64_zh-CN.msi.sig（需配置签名私钥）
```

`tauri.conf.json` 中 `bundle.targets` 固定为 `["msi"]`，`bundle.windows.wix.language` 为 `zh-CN`，
`bundle.createUpdaterArtifacts` 为 `true`（正式版需要签名私钥，见下文）。

### GitHub 自动构建与正式发布

`.github/workflows/build.yml` 已配置 CI：

- **push 到 main / PR**：Windows runner 自动执行前端类型检查 + Tauri 构建，产物（MSI + exe）上传到 Actions Artifacts
- **打 `v*` 标签**（如 `v1.0.3`）：额外构建签名更新包、生成 `latest.json`，并创建 GitHub Release

正式版发布前，需要在仓库 **Settings → Secrets and variables → Actions** 添加更新签名私钥：

| Secret | 内容 |
| --- | --- |
| `TAURI_SIGNING_PRIVATE_KEY` | `%USERPROFILE%\.tauri\wsldock.key` 或项目 `.tauri/wsldock.key` 的**完整内容** |
| `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` | 私钥密码（生成时未设置密码则留空/不添加） |

本地打标签发布：

```bash
git tag v1.0.3 && git push origin v1.0.3   # 推送后 CI 自动出 Release + latest.json
```

> 私钥与公钥必须成对：公钥已写入 `tauri.conf.json` 的 `plugins.updater.pubkey`。
> 更换密钥后，旧版本应用将无法校验新更新包，需重新安装一次新版本。

### 自动更新

- 应用启动后静默检查 GitHub Releases 的 `latest.json`（可在「设置 → 版本与更新」关闭）
- 发现新版本时顶栏出现更新入口，支持下载进度、安装、重启生效
- 更新包经 minisign 签名校验，下载地址与签名均来自 `latest.json`
- 发布地址：`https://github.com/zhangshengsheng/wsldock/releases/latest/download/latest.json`

本地验证更新功能时，可临时清空 `tauri.conf.json` 中的 `plugins.updater.endpoints`（或指向本地文件），
并用 `npx tauri build` + 手动安装两个相邻版本进行测试。

### 离线 / 受限网络下的打包

Tauri 首次打包会从 GitHub 下载 WiX（MSI）与 NSIS（exe 安装器）工具集。若 GitHub 不可达，
可预先下载并解压到 `%LOCALAPPDATA%\tauri\` 下，打包时即可跳过下载：

| 工具 | 期望路径 | 下载源 |
| --- | --- | --- |
| WiX 3.14.1 | `%LOCALAPPDATA%\tauri\WixTools-3.14.1\`（`candle.exe` 直接在该目录下） | `wixtoolset/wix3` 的 `wix314-binaries.zip` |
| NSIS 3.13 | `%LOCALAPPDATA%\tauri\NSIS-3.13\`（`makensis.exe` 直接在该目录下） | SourceForge `nsis-3.13.zip` |

两个注意点：

- **NSIS 还需要 `nsis_tauri_utils.zip` 里的插件 DLL**，该文件常被 Windows Defender 判为病毒而拦截
  （未签名误报），受限网络下建议只打 MSI。
- 打包时若出现 `Failed to add bundler type to the binary: __TAURI_BUNDLE_TYPE variable not found`
  警告，说明当前 exe 不是通过 bundler 生成的，自动更新将不可用；正式发布请使用完整 `tauri build`。


## 工作原理

- 后端通过 HTTP 连接 WSL2 内的 Docker Engine（默认 `http://127.0.0.1:2375`）
- daemon 用 systemd drop-in 同时监听 unix socket 与 localhost TCP（避免 `daemon.json` 的 `hosts` 与 `-H fd://` 冲突）
- 所有 `wsl.exe` 调用集中管理，自动识别 UTF-16LE 输出，并隐藏控制台黑框
- 安装/迁移等长任务在后台线程执行，通过 Tauri 事件推送日志
- 前端只调用明确声明的 Tauri commands，统一 `Result<T, ApiError>`（前端 `ApiResponse<T>`）响应
- Tauri 2 需要显式权限：`src-tauri/capabilities/default.json` 授予 `core:event:default` 等能力，否则前端 `listen()` 会抛错并中断初始化

## 安全说明

- TCP 端点只绑定 `127.0.0.1`，不对公网暴露；但本机任何进程都能访问（等同 root 级容器权限）
- 生产环境建议 TLS 或 Named Pipe 桥接
- 高风险操作（删除、迁移、卸载、重装）均有确认流程，重装需输入确认短语；CLI/MCP 通道由强制 `confirm` 门替代（见上文）
- 生产构建启用严格 CSP（`default-src 'self'`），主题初始化脚本外置为 `theme-init.js` 以满足 `script-src 'self'`
- 诊断报告不导出令牌、密码、Registry 凭据
- 安装 / 升级类长任务当前为执行完成后汇总输出，进度条不实时刷新（任务中心状态机在 P2 规划）

## 版本规划（来自 PRD）

- V0.1 现有功能稳定化 ✅
- V0.2 迁移与数据安全 ✅
- V0.3 管理能力补齐（容器详情、实时日志 follow、网络/卷 CRUD、Compose up/down）— 部分规划
- V0.4 开发者体验（镜像构建、资源监控、托盘）— 规划（Exec 终端已提前实现 ✅）
- V1.0 桌面替代目标 ✅ 正式发布：自动更新、深色专业界面、导航重组、完整诊断

> 标注"规划"的能力尚未实现，界面中以说明文字呈现，不作为可用功能展示。
