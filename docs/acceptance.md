# Vibe Remote 0.1.0 验收记录

2026 年 12 月 30–31 日，macOS 27.3.1 Apple Silicon、Docker Linux、Chromium 与 WebKit。使用独立临时数据目录、项目、浏览器身份和本地 Git 远端。移动页面使用桌面浏览器的触摸与手机视口模拟。测试中的升级包、签名密钥、模型夹具和账号都只用于本轮验收。

## 第一阶段　从电脑发起，到手机接管

| 场景 | 操作与实际结果 |
| --- | --- |
| Codex CLI 0.180.0 真实模型 | Linux ARM64 Docker 服务端配对 macOS 接入端。电脑选择只读沙箱和按请求审批，发起写入并离开页面。独立浏览器在 390px 手机视口取得控制，核对路径和内容后允许。主机 `verify.txt` 为 `VIBE_E2E` 加换行。收到 `CREATED`，手机继续输入并收到 `RESUMED`。断网刷新仍可查看第二轮回复 |
| Codex 修改既有代码 | 在临时天气项目中让 Codex 修复平均气温计算。手机视口批准补丁，桌面重新接管。`git diff --name-only` 只有 `temperature.mjs`。工作台分屏显示对话与 Git 差异，普通终端运行 `node --test temperature.test.mjs`，缺测值、零与负数、非有限值、全部无效和空数组共 5 项通过 |
| 拒绝和重复审批 | Codex 实际请求在断开 48 秒后保留原 PID 和请求 ID。第二个控制连接拒绝写入，文件未创建，原控制者的迟到答复和同一请求的第二次答复均被拒绝 |
| Claude Code 2.1.358 当前模型路由 | 网页所用的结构化接口和直接调用原版 CLI 均返回 HTTP 403。默认模型的 Magpie 响应提示所选提供方的模型允许列表未涵盖该模型。临时选择 `sonnet` 和 `fable` 的最小请求也返回 403。当前路由的真实模型回复与写入仍待验证 |
| Claude Code 原版 CLI 与本地 Messages API 测试响应 | 使用隔离的临时配置和模型响应。CLI 通过双向 `stream-json` 发起 Write。电脑发起后关闭页面，手机视口接管。一次允许后核对磁盘内容，另一次拒绝后目标文件不存在。审批期间重启中继，重连后可继续批准并续聊。WebKit 也通过 Linux 服务端完成接管、审批、写入和第二轮回复 |
| 原生历史和终端 | 两款 CLI 都完成原生 ID 续聊以及聊天 → PTY → 聊天。Claude 在本地响应条件下另用 `--bg` 启动外部实例，按目录发现、先读历史、接入终端、交接输入、分离再附着。后台 PID 和原生 ID 一致，原生记录中两次输入与回复各出现一次 |

[桌面分屏实测](screenshots/workbench.png) · [手机批准 Codex 补丁](screenshots/mobile-codex.png) · [Claude 待审批页面](screenshots/mobile-claude.png) · [原生实测复现命令](agents.md#验证记录)

### 本机配置与会话兼容性

- 在同一临时项目里直接向 `codex app-server` 请求模型、Skills 和 MCP 清单，对比接入端实际记录。18 个模型、20 个 Skills 和 3 个 MCP 条目的名称逐项相同。清单对照只涵盖发现能力。
- 在隔离的 Claude 配置中设置只记录调用次数的 `UserPromptSubmit` 钩子。直接调用原版 CLI 触发一次，经网页完整对话两轮又触发两次。模型响应来自本地测试服务。
- 运行前后对照 15 个常见 CLI 配置、指令、插件登记和 Shell 启动文件路径，9 项存在。文件存在性、大小、修改时间和 inode 均相同。退出临时实例后直接运行两个原版 CLI 的版本命令均成功。各 CLI 按自身机制保存的会话历史仍由原版工具管理。
- 移除两组临时 Vibe Remote 实例的数据后，独立测试程序通过原版 `codex app-server` 继续先前的测试会话。程序用 `thread/read` 和 `thread/turns/list` 核对原项目、原 ID 及两轮已完成回复。调用 `thread/resume` 后，真实模型第三轮返回 `AFTER_REMOVE_OK`。该次续聊的客户端标识为 `vibe_after_remove`。本机 `codex login status` 显示未登录，当前配置的模型路由实际请求成功。Claude 通过 `--resume` 在隔离配置中继续，环回服务收到先前的 Write 结果和两轮记录，回复的会话 ID 一致。两个项目的测试文件内容都保持正确。
- 接管以接入端持有的进程为主。独立前台进程的写入归属受原生接口可见性限制，续聊前须先退出仍在使用同一记录的本地进程。不同供应商的历史兼容性、第三方扩展的具体行为依赖本机版本与配置。

### 模型请求标识

**v0.1.0 发布版**在初始化 `codex app-server` 时使用 `vibe_remote` 和接入端版本。Codex 0.180.0 因此在结构化聊天的 `User-Agent` 中生成了前缀 `vibe_remote/0.180.0` 和后缀 `(vibe_remote; 0.1.0)`。

**v0.1.0 发布后的源码回归**使用独立临时配置和本机环回模型服务。分别直接运行原版 CLI 和通过接入端发起聊天，在相同环境下逐字比较完整的 `User-Agent`。下表列出两种启动方式共同的实测值。

| 场景 | 完整 `User-Agent` | `originator` |
| --- | --- | --- |
| Codex 0.180.0 新建聊天、结束进程后按原 ID 续聊 | `codex-tui/0.180.0 (Mac OS 27.3.1; arm64) xterm-256color (codex-tui; 0.180.0)` | `codex-tui` |
| Codex 0.179.0 同上 | `codex-tui/0.179.0 (Mac OS 27.3.1; arm64) xterm-256color (codex-tui; 0.179.0)` | `codex-tui` |
| Claude Code 2.1.358 以 `claude -p` 为基准，覆盖允许和拒绝写入、空闲回收后续聊 | `claude-cli/2.1.358 (external, sdk-cli)` | 未发送 |

对同一条旧版聊天记录，直接运行 `codex resume` 和用修复后的接入端续聊得到相同的原生 `User-Agent`。两次请求的 `originator` 都沿用了创建时的 `vibe_remote`。仅列出和打开历史时，环回服务收到的模型请求数为 0。另用临时 Codex 守护进程核对了活动状态查询，查询前后的守护进程 `User-Agent` 一致。[回归命令](agents.md#验证记录) · [Codex 终端标识](https://github.com/openai/codex/blob/rust-v0.180.0/codex-rs/tui/src/lib.rs#L710-L711) · [Codex 初始化处理](https://github.com/openai/codex/blob/rust-v0.180.0/codex-rs/app-server/src/request_processors/initialize_processor.rs#L118-L198)

## 第二阶段　并行工作与恢复

| 场景 | 操作与实际结果 |
| --- | --- |
| 设备、授权与中继 | 两个独立接入端同时在线，普通浏览器仅在明确授权第二台后看到该主机。授予 24 小时权限后重新打开仍保留原截止时间。第一台离线时移除其授权，接入端重连并刷新浏览器后只能看到另一台。撤销浏览器后立即返回登录页，新登录进入待授权，本机 `approve` 核对指纹后恢复该主机访问 |
| 加密消息 | Rust 和网页 WASM 建立实际 Noise 通道。浏览器对双向 WebSocket 帧检查测试用路径、文件名、消息标记与方法名，均未发现对应业务明文。Rust 回归覆盖中文长包分片、双向收发和重复包拒收。中继可见授权、在线状态、路由、流量及通知类别 |
| 文件与 Git | 覆盖普通目录、路径授权、符号链接、真实目录信任、中文编辑、外部文件变更后的冲突保留和分片传输。隔离仓库验证暂存区变化时中止旧确认、提交、推送、本地远端结果和独立工作树 |
| 回执丢失 | 临时 Git 提交钩子执行时关闭页面。重新打开后，工作台按原命令 ID 查到「提交更改 · 主机已处理」。`git rev-list --count HEAD` 在重开前后均为 1。接入端单测另覆盖结果未知时提示核实 |
| 队列和进程中断 | 在 Claude 等待审批时排入两条消息，编辑第一条并取消第二条。放行后只交付第一条编辑结果。另一次强制结束接入端，再由原目录启动，网页显示「已中断」，旧审批失效、队列保留，接管后可取消，磁盘上没有产生目标文件 |
| 工作台和终端 | 首次打开长会话、刷新和分屏后最新回复可见，主动上滚后缩小窗口保留阅读位置。两种浏览器引擎验证终端交接、尺寸同步和重连。旧控制者输入与尺寸更新失效 |

[工作区边界与容量](workspace.md) · [跨端操作及终端尺寸记录](workbench.md#本轮界面实测范围)

## 第三阶段　移动访问、运维与交付

| 场景 | 操作与实际结果 |
| --- | --- |
| PWA 和通知 | Chromium 断网刷新、WebKit 停服刷新后可读本地草稿并重连。Chrome for Testing 向实际 Service Worker 派发两次模拟推送，通知只显示通用文案，附带数据为空。模拟点击后桌面进入任务收件箱，手机视口进入动态。外部推送服务投递、iOS 主屏幕安装和锁屏唤醒需实机验证 |
| 空闲回收 | 原版 Claude 与本地响应服务运行三个会话，空闲阈值设为 1 分钟，实际等待约 80 秒。普通空闲会话释放后以原生 ID 恢复，常驻进程和待审批请求保留。默认阈值为 30 分钟 |
| 兼容降级 | 在隔离 PATH 中移除 CLI，网页禁用相应入口。注册额外程序后能用 PTY 双向收发中文和英文。仅支持终端的模拟程序禁用聊天。旧 Claude 模拟程序严格拒绝额外参数，修复后实收 0 个参数并正常完成交互。普通 Shell 默认关闭 |
| 版本与协议 | 线协议 1 对接仅支持 2–4 的请求，返回 HTTP 426 并提示升级方向。使用隔离签名源从 0.1.0 先更新服务端到测试版 0.1.1，再更新接入端，混合版本与同版均可进入原项目。无效签名和不匹配的下载内容均被拒绝 |
| 升级回退 | 让测试版 0.1.2 服务端在初始化时失败。旧版本程序与数据库自动恢复，原浏览器登录、主机授权与项目可用。失败版本数据库进入 `previous/failed/` |
| 部署与恢复 | Linux ARM64 的原生 TLS、Caddy 与 Nginx 三条 HTTPS/WSS 链路均验证配对和 PTY。Compose 在新卷创建管理员，停机备份，恢复到另一个新卷。原址启动后原浏览器可直接进入并生成新的配对命令。临时容器、卷和网络已清理 |
| macOS 后台运行与移除 | 先以前台进程配对，再用临时标签载入两份 LaunchAgent 模板。直接指向外置卷时健康检查未连通。将程序复制到本机临时目录并在模板 PATH 中加入用户的 `.local/bin` 后，`/healthz` 返回 `ok`，原浏览器重连到原项目，设备页识别两个 CLI 版本。卸载两项临时任务后确认端口关闭，移除临时程序、plist 和数据，项目文件内容一致，两个 CLI 都可直接运行版本命令 |

### 平台矩阵

每个目标目录提供服务端、接入端和 `SHA256SUMS`。5 个目标共 10 个程序校验通过，5 个服务端均逐项核对了 144 项网页构建资源。当前本地 Docker 镜像 `vibe-server:0.1.0` 和 `vibe-server:local` 同为 Linux ARM64，镜像 ID 前缀 `6d5cbf734729`，镜像内服务端与对应发布包的 SHA-256 一致。

| 目标 | 本轮验证 |
| --- | --- |
| macOS Apple Silicon | 两端原生运行、浏览器全流程、原版 CLI、终端、升级和回退 |
| Linux ARM64、x86_64 | 两架构分别在 Debian 容器以非 root 用户运行。最终包通过版本、健康检查、页面字节、浏览器初始化、指纹配对、项目、PTY、中文文件保存与读回复验 |
| macOS Intel | 已交叉编译，检查 Mach-O、依赖和内嵌资源。本机执行报 `bad CPU type`，需 Intel Mac 运行验收 |
| Windows x64 | 已交叉编译并检查 PE 和内嵌资源。Wine 10 下两端版本和客户端帮助命令返回 0，服务端初始化并监听。首次访问 `/healthz` 时 Rosetta 报 `invalid gdt selector index 5`，进程退出 133。Windows 原生启动、终端、后台任务和升级待实机验证 |

真实手机锁屏、整机重启、注销后重新登录时的自动启动以及 Windows 和 Linux 后台服务的安装与卸载仍需对应环境验收。中断恢复已覆盖接入端进程强制终止和服务端重启。[部署与备份](deployment.md) · [手机安装与锁屏检查](workbench.md#通知与锁屏验收)

### 工程检查

v0.1.0 发布时 Rust 常规测试 18 项通过，另有 4 个按需入口。请求标识修复后，常规测试 19 项通过，按需入口增至 5 个，其中 Codex 请求头、Claude 审批和空闲回收三项环回回归均通过。以下为发布时的工程检查，重新构建需先准备 [构建工具链](deployment.md#从源码构建)。

~~~sh
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets --no-deps -- -D warnings
cargo test --workspace --locked --all-targets
sh scripts/wasm.sh
npm --prefix web run build
node scripts/package.mjs
docker compose config -q
~~~
