# Vibe Remote

在浏览器里操作自己电脑上的 Codex、Claude Code、Pi 和 OpenCode。电脑上发起任务后可以关闭网页，用手机查看进度、处理审批请求，再回到电脑上核对 Git 差异。任务由开发主机持有。

[下载接入端](https://github.com/lengyuesky/vibe-remote/releases/latest) · [服务端镜像](https://github.com/lengyuesky/vibe-remote/pkgs/container/vibe-remote) · [部署说明](docs/deployment.md)

![桌面上并排查看 Codex 对话、平均温度计算的实际改动和 Git 状态](docs/screenshots/workbench.png)

[桌面版首次配对](docs/screenshots/desktop.png) · [手机接管 Codex](docs/screenshots/mobile-codex.png) · [Claude Code 等待审批](docs/screenshots/mobile-claude.png) · [0.1.0 验收记录](docs/acceptance.md)

## 两个 Rust 程序

| 程序 | 放在哪里 | 负责什么 |
| --- | --- | --- |
| `vibe-server` | 自托管服务器，也可以和接入端放在同一台电脑上 | 内嵌网页、登录、设备授权、消息中继和 Web Push。Linux 也可用 Docker 运行 |
| `vibe-client` | 每台装有官方 CLI 的开发主机 | 主动向服务端建立连接，调用本机 CLI，持有会话、终端、文件和 Git 操作 |

桌面版 **Vibe Remote** 将界面和 `vibe-client` 打包在一起，使用系统 WebView。可在窗口里配对、选择授权目录和管理连接，点「打开工作台」进入浏览器。支持直连和无需认证的 HTTP 系统代理。

新版桌面应用默认[自动更新](docs/deployment.md#桌面版自动更新)。没有任务或终端运行时，应用会在安装前自动断开连接，重启后自动重连。可以在「软件更新」关闭自动更新或手动检查。管理员还可以在服务端工作台的「偏好设置 → 主机管理 → 客户端更新」为在线主机检查版本并确认安装。

在工作台打开支持复制的聊天，取得控制权，等当前任务和队列结束后，点「会话操作（…）→ 复制会话」。副本在新标签中打开，两边可[独立续聊](docs/workbench.md)，共用工作目录。

**服务端和接入端可以分别升级，不要求版本号一致。** 浏览器工作台随服务端更新，桌面版和命令行版属于接入端。协议兼容时，哪一端有改动就更新哪一端，各台开发主机也可以分批升级。[独立发版与异步升级设计](docs/adr/0001-independent-releases.md)

**从 v0.1.5 或更早版本迁移时例外**：v0.2.0 起使用协议 2，不能与协议 1 混用。请[先备份两端数据，再按协议迁移步骤升级](docs/deployment.md#升级到协议-2)。管理员在电脑或手机上用同一账号完成双重验证，即可管理所有主机和浏览器。

先在开发主机的当前终端确认要使用的 `codex`、`claude`、`pi` 或 `opencode` 能通过本机登录或已配置的模型服务完成对话。模型、认证、Skills、MCP 和 Hooks 由原版 CLI 加载。也可单独用 `--program 名称=绝对路径` 登记其他交互程序，在网页的原生终端中使用。

[OpenCode](docs/agents.md#opencode) 通过 `opencode acp` 提供聊天。先在主机确认能正常使用，再到「偏好设置 → 智能体」重新检测。工具权限沿用本机规则，网页批准仅对本次请求生效。

**[Pi](docs/agents.md#pi) 按主机当前用户的权限执行命令和修改文件，默认不逐次请求审批。** 续聊前请先退出使用同一会话的其他 Pi 进程。

从 `v0.1.2` 起，Codex 和 Claude Code 聊天支持从开发主机的模型列表选择模型和思考强度。Pi 的完整支持要求服务端和接入端各自至少为 `v0.4.0`，已满足要求的一端无需更新。新建聊天或点击输入框旁的模型名即可[切换模型与思考强度](docs/workbench.md#切换模型与思考强度)。更改只影响当前会话，从下一轮生效。

## 快速开始

### 用 Docker Compose 启动服务端

默认使用 `ghcr.io/lengyuesky/vibe-remote:latest`，支持 Linux AMD64 和 ARM64。在装有 Docker Compose 的主机上，进入一个空目录，下载 [compose.yaml](compose.yaml) 并启动服务。

~~~sh
curl -fsSLO https://raw.githubusercontent.com/lengyuesky/vibe-remote/main/compose.yaml
docker compose up -d
docker compose logs -f vibe-server
~~~

默认地址为 `http://127.0.0.1:8787`，仅限本机访问。要用手机或其他电脑访问，请先配置 HTTPS 反向代理，并在最终站点完成初始化。[反向代理示例](docs/deployment.md#https-和-wss)

打开日志中最新一条带 `#setup=` 的一次性链接，确认管理员用户名（默认 `admin`）并设置密码。按提示[绑定验证器并保存恢复码](docs/workbench.md#双重验证)后进入工作台。按 `Ctrl+C` 退出日志，服务端会继续在后台运行。

点工作台顶栏的[「偏好设置」](docs/workbench.md#偏好设置)，可在「账号与安全」中[修改用户名](docs/workbench.md#账号与浏览器授权)，也可调整外观、对话、终端、编辑器和 Git。标有「当前账号」的偏好默认跨设备同步。管理员可在「系统管理」中[创建普通账号](docs/workbench.md#账号与浏览器授权)、设置登录和授权期限。普通账号可自行开启双重验证，每个浏览器单独授权访问指定主机。

Compose 将账号和设备授权保存在 `data` 卷中。后续在原部署目录管理服务，以便复用该卷。[修改端口、固定版本与更新](docs/deployment.md#docker-compose) · [从源码构建](docs/deployment.md#从源码构建)

### 连接开发主机

在 [GitHub Releases](https://github.com/lengyuesky/vibe-remote/releases/latest) 按开发主机平台选择压缩包，用同一版本的 `SHA256SUMS` 核对后完整解压。桌面版包名以 `vibe-desktop-` 开头，命令行版以 `vibe-client-` 开头。若所选版本仅提供命令行版，可[从源码构建桌面版](docs/deployment.md#构建桌面版)。

首次配对时，在网页点「添加主机」，复制完整的接入命令，按所选版本操作。

- **桌面版**　打开 Vibe Remote，把原命令粘贴到「接入命令」，核对服务端地址、站点指纹和主机名称。点「选择项目目录」授权一个或多个目录，再点「配对并连接」。[各平台启动方式与权限设置](docs/deployment.md#桌面版)
- **命令行版**　在终端进入打算授权的项目目录，执行接入命令。若接入端尚未加入 PATH，把开头的 `vibe-client` 换成解压后程序的绝对路径。默认授权当前目录，可追加多个 `--root 绝对路径` 指定目录。需要普通 Shell 时追加 `--shell`。

核对网页与接入端显示的主机指纹并确认配对。看到「端到端加密」后，点「添加项目 → 新建会话」，选择 Agent、工作目录和权限。首次使用项目时核实实际路径，勾选「我信任此项目，允许在该目录启动」。聊天模式在首次发送时启动 CLI，原生终端模式在点击「启动终端」时启动程序。

从 `v0.1.1` 开始，接入端在聊天模式下沿用原版 CLI 的 `User-Agent`，Codex 对应交互终端，Claude Code 对应 `claude -p`。此项行为由开发主机上的 `vibe-client` 决定。[请求头实测](docs/acceptance.md#模型请求标识)

**已配对的主机**可复用同一用户、同一数据目录中的绑定。桌面版点「开始连接」，命令行版执行 `vibe-client run` 并保持终端打开。两者同一时间只能有一个使用该绑定连接。若服务端已停止，在部署目录执行 `docker compose start vibe-server`。[登录后自动运行命令行版](docs/deployment.md#登录后运行)

## 接管与数据边界

- **跨设备**　管理员在手机登录后，点「设备管理」即可添加主机、授权或撤销其他浏览器。在「动态」里选择待处理任务，点「接管」或「取得控制」。同一时间仅当前控制者能输入、审批或改变终端尺寸。
- **原生会话**　工作台偏好不会改写官方 CLI 配置。打开已有历史时按需读取，续聊时依据 CLI 的原生会话 ID 恢复。可识别的 Claude 后台会话支持接入原生终端。独立的本地前台会话请先结束对应写入进程，再从网页续聊。[Agent 接入与恢复](docs/agents.md)
- **业务数据**　浏览器和接入端通过 Noise 加密聊天、代码、路径、终端和审批。服务端处理账号、设备、在线状态和路由，保存站点设置、已同步的账号偏好和浏览器推送订阅。网页和 Service Worker 由自托管服务端分发，需要信任该站点。浏览器本地的离线缓存使用 Web Crypto 加密，撤销设备阻断其后续访问，已保存的离线副本由该浏览器持有。
- **操作范围**　授权根约束网页的文件接口。Agent 继承其本机权限和沙箱设置，普通 Shell 默认关闭，开启后按开发用户的系统权限运行。请在启动前核对真实项目路径与项目配置。

## 使用与维护

- [Web 工作台、分屏、手机安装和通知](docs/workbench.md)
- [文件传输、编辑冲突、Git 和工作树](docs/workspace.md)
- [设备管理、HTTPS、Docker、签名升级、备份及卸载](docs/deployment.md)
- [网页通道接口](docs/bridge.md) · [会话与终端接口](docs/agents.md#rpc-约定)
