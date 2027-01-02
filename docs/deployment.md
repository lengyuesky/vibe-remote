# 部署、升级与卸载

`vibe-server` 提供网页、账号、设备管理和消息中继。每台开发主机以日常开发用户的身份运行一个 `vibe-client`，主动连接服务端。两者可以放在同一台机器上。开发主机提供 Git、已安装的官方 CLI 和各自的登录环境。网页、WebAssembly 和静态资源随服务端一起分发。

## 选择安装包

**服务端和接入端（客户端）可异步升级，产品版本号无需一致。** 只更新有改动的一端：工作台变化时更新服务端并刷新网页；仅接入端变化时，按需更新对应开发主机，无需重启服务端。新功能若依赖两端能力，只需补齐尚不支持的一端。

从 v0.2.0 起使用协议 2。v0.1.5 及更早版本使用协议 1，两种协议无法混用。仅从协议 1 迁移的站点需要按[升级到协议 2](#升级到协议-2)协调更新。

服务端镜像为 `ghcr.io/lengyuesky/vibe-remote`，支持 Linux AMD64 和 ARM64。接入端按开发主机平台下载。发布页的 `SHA256SUMS` 对应压缩包。macOS 用 `shasum -a 256 文件名`，Linux 用 `sha256sum 文件名`，Windows 用 `Get-FileHash 文件名 -Algorithm SHA256`，对照清单中同名文件的摘要后解压。[接入端下载](https://github.com/lengyuesky/vibe-remote/releases/latest)

命令行版的包名以 `vibe-client-` 开头，桌面版为 `vibe-desktop-v<版本号>-<平台及扩展名>`。若发布页尚无所需桌面包，可[从源码构建](#构建桌面版)。

| 系统 | 桌面版平台及扩展名 | Rust 构建目标 | 命令行版后台运行 |
|---|---|---|---|
| macOS Apple Silicon | `macos-arm64.zip` | `aarch64-apple-darwin` | 用户 LaunchAgent |
| macOS Intel | `macos-x64.zip` | `x86_64-apple-darwin` | 用户 LaunchAgent |
| Linux ARM64 | `linux-arm64.tar.gz` | `aarch64-unknown-linux-gnu` | systemd 用户服务 |
| Linux x86_64 | `linux-x64.tar.gz` | `x86_64-unknown-linux-gnu` | systemd 用户服务 |
| Windows x64 | `windows-x64.zip` | `x86_64-pc-windows-gnu` 或原生 `x86_64-pc-windows-msvc` | 登录用户的计划任务 |

Linux 容器构建环境为 Debian 12，使用 glibc。两个 Rust 程序的 `--version` 和 `--help` 可用于核对版本和本机参数。

用 `node scripts/package.mjs` 从源码打包时，`release/<目标>/` 包含两个 Rust 程序及它们的独立校验清单。进入该目录后，macOS 用 `shasum -a 256 -c SHA256SUMS`，Linux 用 `sha256sum -c SHA256SUMS`，Windows 可用 `Get-FileHash .\vibe-*.exe -Algorithm SHA256` 对照清单。自托管的签名更新使用单独的发布公钥和直接下载的可执行程序。

## 首次运行

在终端前台运行 `vibe-server`。默认地址为 `http://127.0.0.1:8787`。用控制台输出的链接确认管理员用户名（默认 `admin`）并设置密码，[绑定验证器并保存恢复码](workbench.md#双重验证)。初始化前重启会生成新的链接。跨机器或用手机访问时先配置 [HTTPS 外部地址](#https-和-wss)，并从最终站点初始化。浏览器身份和本地缓存按站点来源隔离。

### 桌面版

桌面版把界面和接入端放在同一个应用里，使用系统 WebView。请将压缩包解压到当前用户可写的目录，保留应用的原文件名，方便[自动更新](#桌面版自动更新)。

- macOS 打开 `Vibe Remote.app`。应用使用系统 WebKit，仅做临时签名，未经 Apple 公证。
- Windows 运行 `Vibe Remote.exe`，需要 WebView2 运行时。程序未签名。
- Linux 需要 GTK 3、WebKitGTK 4.1、Ayatana AppIndicator 和图形桌面。在解压目录执行 `"./Vibe Remote"`。若桌面环境未显示托盘，再次启动同一程序即可唤回窗口。

**已有绑定**时，桌面版和命令行版共用同一用户的[接入端数据目录](#数据备份与恢复)。如果命令行版使用自定义目录，启动桌面版时也要让它继承指向该目录的 `VIBE_DATA_DIR` 绝对路径。看到「其他接入端运行中」时，先结束活动任务，停止正在使用该目录的命令行或后台服务，再点「刷新状态」和「开始连接」。无需重新配对。

**系统代理**。桌面版在配对和启动已有绑定时，按工作台地址读取系统首选的连接方式。支持直连和无需认证的 HTTP 代理。HTTPS 配对和 WSS 长连接使用同一条路径，均校验工作台证书。回环地址始终直连。修改代理设置后，停止当前连接再点「开始连接」以重新读取设置。

**首次配对**按以下顺序操作。

1. 在网页点「添加主机」，把完整命令粘贴到桌面版的「接入命令」，保留原文，不追加参数。桌面版只读取服务端地址、一次性配对码和站点指纹。配对码[默认有效 5 分钟](workbench.md#站点有效期与授权)，以网页倒计时为准。若提示已使用或过期，请在网页生成新命令。若提示无法直连或代理连接失败，请先检查网络和代理设置。
2. 对照网页核对预览中的地址与站点指纹，确认主机名称。点「选择项目目录」，选择一个或多个现有目录。普通 Shell 默认关闭，开启后可用当前系统用户的权限执行命令，范围不限于授权目录。
3. 点「配对并连接」。将「连接概览」中的主机名称和主机指纹与网页逐项比对，一致后在网页确认配对。

**管理连接**时，点「打开工作台」可在浏览器中访问网页。连接中断后的重试时间见「连接概览」，「活动记录」最多保留本次运行的 100 条事件。

服务端重启后，桌面版会自动重连。若原终端仍在运行，网页恢复在线后点「取得控制」再输入命令。连接中断期间不要重复提交上一条命令。

**手动断开连接或退出桌面版会中断托管的任务并关闭终端。** 检测到正在运行的任务或终端时，应用会先请你确认。菜单栏或系统托盘图标可用时，关闭窗口会保留连接，选「显示主窗口」可恢复窗口，选「退出 Vibe Remote」结束运行。若应用无法创建托盘图标，关闭窗口就会退出。

**调整权限**前先结束活动任务并断开连接。在「访问权限」中调整授权目录和普通 Shell，点「保存权限」，再点「开始连接」。保存权限会保留命令行版登记的额外程序。「重新配对」会替换本机身份、授权目录和额外程序设置，换绑后请到原工作台移除旧主机。

### 命令行版

在网页点击「添加主机」，核对服务端地址和 `--verify` 后的站点指纹，在开发主机的目标目录执行页面给出的完整命令。保留本次配对码和 `--verify`，可在末尾追加以下参数。

| 参数 | 作用 |
|---|---|
| `--name workstation` | 指定网页显示的主机名 |
| `--root /work --root /data/repos` | 授权一个或多个现有目录。默认使用启动时的工作目录 |
| `--home-dir` 或 `--all-dirs` | 选择主目录或当前用户可访问的全部目录，与 `--root` 互斥 |
| `--shell` | 开启普通终端，默认关闭 |
| `--program mycli=/opt/tools/mycli` | 注册其他原生交互程序，可重复 |

`opencode` 是内置智能体名称。重新配对或配置时无需再指定 `--program opencode=...`。请确保接入端能通过 PATH 或 `~/.opencode/bin` 找到原版 CLI。详见 [OpenCode 接入说明](agents.md#opencode)。

从 v0.4.0 起，`pi` 是内置智能体名称。若旧版配对或配置命令中有 `--program pi=...`，重新执行时请移除此参数，确保接入端能在 PATH 中找到 Pi。Windows 桌面版查找的是 `pi.exe`。若原来登记的是其他程序，请改用其他名称。详见 [Pi 接入说明](agents.md#pi)。

核对接入端输出的主机指纹与网页显示完全一致，再确认配对。此时进程已开始运行。后续启动用 `vibe-client run`，`vibe-client status` 查看绑定，调整权限用 `vibe-client configure`。配置命令会重设整组目录、普通终端开关和额外程序，需要先停止当前进程。后台启动时检查网页「设备管理」中检测到的 CLI。图形登录的 PATH、证书信任和环境变量可能与交互式终端不同。

## HTTPS 和 WSS

`--origin` 或 `VIBE_ORIGIN` 设置用户实际访问的站点来源，包含协议、域名和非默认端口。使用独立域名或端口，页面、`/api/` 与 `/ws` 共用站点根。HTTP 仅用于 `127.0.0.1`、`localhost` 或 `[::1]` 回环访问。浏览器和开发主机都应信任证书签发机构。

服务端可直接加载 PEM 证书链和密钥，示例使用非特权端口。

~~~sh
vibe-server --listen 0.0.0.0:8443 \
  --origin https://vibe.example.com:8443 \
  --tls-cert /etc/vibe/fullchain.pem --tls-key /etc/vibe/key.pem
~~~

反向代理和服务端在同一台主机时，后端保持监听回环地址。配置 `VIBE_ORIGIN=https://vibe.example.com` 后启动服务端。反代需要将浏览器原始 Origin 和 WebSocket 升级请求传给后端。

Caddyfile 配置示例，公网域名可由 Caddy 管理证书。

~~~caddy
vibe.example.com {
    reverse_proxy 127.0.0.1:8787
}
~~~

Nginx 配置示例，将以下 `server` 放在 `http` 中。

~~~nginx
server {
    listen 443 ssl;
    server_name vibe.example.com;
    ssl_certificate /etc/vibe/fullchain.pem;
    ssl_certificate_key /etc/vibe/key.pem;
    location / {
        proxy_pass http://127.0.0.1:8787;
        proxy_http_version 1.1;
        proxy_set_header Host $http_host;
        proxy_set_header Upgrade $http_upgrade;
        proxy_set_header Connection "upgrade";
        proxy_read_timeout 3600s;
    }
}
~~~

用 `curl -fsS https://vibe.example.com/healthz` 检查 HTTP 路径，预期 `ok`。再在浏览器中配对并打开项目，验证 WSS 和加密通道。启用 Web Push 时，将 `VIBE_PUSH_CONTACT` 设置为运营者可联系的 `mailto:` 地址，给浏览器授予通知权限，再选择订阅类型。

## Docker Compose

[compose.yaml](../compose.yaml) 只运行服务端。镜像用 UID/GID 10001 运行，根文件系统只读，命名卷 `data` 挂载到 `/data`。端口默认绑定宿主机回环地址。接入端在能访问项目和官方 CLI 的开发主机运行。

在 `compose.yaml` 所在目录启动服务。默认镜像为最新稳定版 `ghcr.io/lengyuesky/vibe-remote:latest`。

~~~sh
docker compose up -d
docker compose logs vibe-server
~~~

需要自定义配置时，在同目录的 `.env` 中按需添加以下设置，每行一项，然后重新执行启动命令。

- `VIBE_PORT=9000` 将本机访问地址改为 `http://127.0.0.1:9000`。使用反向代理时同步修改上游端口。
- `VIBE_ORIGIN=https://vibe.example.com` 指定浏览器访问的外部站点。请在首次初始化前设置。
- `VIBE_IMAGE=ghcr.io/lengyuesky/vibe-remote:v0.4.5` 将镜像固定在指定版本。升级时修改版本号，恢复跟随 `latest` 时移除此项。
- `VIBE_PUSH_CONTACT=mailto:admin@example.com` 指定 Web Push 的运营者联系方式。

更新发布镜像时，在部署目录执行 `docker compose up -d --pull always`。Web Push、升级等出站连接使用容器内的 CA 证书。

停机用 `docker compose stop`，移除容器和网络用 `docker compose down`。两种命令都会保留数据卷。后续在原目录使用相同的 Compose 项目名复用该卷。

**使用本机镜像**时，在源码根目录的 `.env` 中写入 `VIBE_IMAGE=vibe-server:local`。首次构建或更新源码后，先[构建网页](#从源码构建)，再在源码根目录运行 `docker buildx build --load -t vibe-server:local .`。已有本机镜像时可直接启动。

~~~sh
docker compose up -d --pull never
docker compose logs vibe-server
curl -fsS http://127.0.0.1:8787/healthz
~~~

## 登录后运行

先在前台完成初始化和配对，再停掉手动启动的对应进程。每个后台实例使用与前台相同的用户和数据目录。按需选取本机承担的角色。示例命令均从工程根目录执行。

### Linux

将程序安装到 `~/.local/bin/`。下面以接入端为例，服务端改用 `vibe-server.service`。模板见 [deploy/linux](../deploy/linux)。

~~~sh
mkdir -p ~/.config/systemd/user
cp deploy/linux/vibe-client.service ~/.config/systemd/user/
systemctl --user daemon-reload
systemctl --user enable --now vibe-client.service
systemctl --user status vibe-client.service
~~~

需要定制时使用 `~/.config/vibe-remote/client.env` 和 `server.env`，每行一个 `名字=值`。例如服务端设置 `VIBE_ORIGIN=https://vibe.example.com`，接入端设置包含 CLI 安装目录的完整 PATH。更新后用 `systemctl --user restart vibe-client.service`。用户服务的登录前启动和退出后驻留取决于宿主机的用户管理策略。

### macOS

[deploy/macos](../deploy/macos) 使用当前图形登录用户。推荐将程序安装在登录时可直接访问的本机目录。若源码位于外置卷，先把程序复制到本机，再配置 LaunchAgent。模板默认使用 `/usr/local/bin/`，示例将 Apple Silicon 接入端安装到用户的 `~/.local/bin/`，并让后台进程能找到该目录和 Homebrew 中的 CLI。Intel Mac 请改用 `x86_64-apple-darwin`。

~~~sh
mkdir -p ~/.local/bin ~/Library/LaunchAgents
install -m 755 release/aarch64-apple-darwin/vibe-client ~/.local/bin/vibe-client
vibe_plist="$HOME/Library/LaunchAgents/local.vibe-remote.client.plist"
cp deploy/macos/local.vibe-remote.client.plist "$vibe_plist"
/usr/libexec/PlistBuddy -c "Set :ProgramArguments:0 $HOME/.local/bin/vibe-client" "$vibe_plist"
plutil -replace EnvironmentVariables.PATH -string "$HOME/.local/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin" "$vibe_plist"
plutil -lint "$vibe_plist"
launchctl bootstrap "gui/$(id -u)" "$vibe_plist"
launchctl print "gui/$(id -u)/local.vibe-remote.client"
~~~

安装服务端时使用 `vibe-server`、`local.vibe-remote.server` 和对应的 plist，按需设置 `VIBE_LISTEN` 和 `VIBE_ORIGIN`，可以跳过修改 CLI 搜索路径的一行。若前台使用自定义数据目录，加载对应任务前应在 `EnvironmentVariables` 中设置相同的 `VIBE_DATA_DIR`。plist 内使用完整绝对路径。接入端的授权根在启动时应已挂载，并允许当前用户的后台进程访问。

### Windows

将所需程序放到 `%LOCALAPPDATA%\VibeRemote\bin`，在相同用户的 PowerShell 中使用 [login-task.ps1](../deploy/windows/login-task.ps1)。脚本按用户 SID 和角色命名，使用普通权限交互登录令牌。可用 `-Directory` 指定其他程序目录。

~~~powershell
.\deploy\windows\login-task.ps1 -Role client -WhatIf
.\deploy\windows\login-task.ps1 -Role client
~~~

需要服务端时选择 `-Role server`。任务启动使用该用户的环境及默认数据目录，外部站点和路径应在启动环境中可用。脚本检测到同名任务会停止登记。

## 数据、备份与恢复

默认数据目录见表。`--data-dir` 或 `VIBE_DATA_DIR` 可以覆盖每个进程的路径。服务端和接入端应分配独立的私有目录。已有目录沿用系统权限。备份中含设备身份和密钥，按私有数据保管。

| 系统 | 默认父目录 |
|---|---|
| macOS | `~/Library/Application Support/vibe-remote/` |
| Linux | `$XDG_DATA_HOME/vibe-remote/`，默认 `~/.local/share/vibe-remote/` |
| Windows | `%LOCALAPPDATA%\vibe-remote\` |

- `server/` 包括 `server.sqlite3`、站点签名私钥 `site-signing.key`、双重验证密钥 `two-factor.key`、Web Push 密钥和更新状态。数据库记录站点设置、账号与授权、已同步的个人偏好、推送订阅、站点公钥、加密的验证器密钥和恢复码摘要。**数据库与两份密钥须一起备份和恢复。** 接入端只接受已固定的站点公钥签发的授权。丢失 `two-factor.key` 后动态验证码不可用，仍可使用未用过的恢复码。恢复旧备份后，恢复码使用状态也会回到备份时点。
- `client/` 包括 `client.json`、授权、主机与会话数据库、`workspace.sqlite3` 和附件缓存。
- 浏览器身份、本地偏好、离线缓存和通知权限由各浏览器配置文件管理。可在「偏好设置 → 存储与数据」[导出个人偏好](workbench.md#导入导出和清理)。项目、工作树以及官方 CLI 的原生历史按其原有方式独立备份。

备份前结束接入端活动任务和终端，停止待备份程序。打包整个数据目录，包含可能存在的 SQLite WAL、配置和身份文件，同时保留对应版本的程序或镜像。恢复时用匹配版本和一份新的空目录还原整套数据，检查所属用户和权限，再启动程序。避免原实例与恢复实例同时使用相同的设备身份。恢复旧快照后复查授权和已撤销的设备。

Compose 备份示例在 POSIX Shell 中运行。备份文件放在项目目录之外。

~~~sh
umask 077
backup_file="$(mktemp /tmp/vibe-server-backup.XXXXXXXX)"
docker compose stop vibe-server
docker compose run --rm --no-deps -T --entrypoint tar vibe-server -C /data -cf - . > "$backup_file"
tar -tf "$backup_file"
docker compose start vibe-server
~~~

将备份移到受保护的持久目录。恢复时指定备份文件的实际路径，在独立且全新的 Compose 项目中导入。先停原实例，使用相同的外部地址和原镜像，保留旧卷供回退。

~~~sh
docker compose -p vibe-restore run --rm --no-deps -T --entrypoint tar vibe-server -C /data --no-same-owner -xf - < "$backup_file"
docker compose -p vibe-restore up -d --pull never
~~~

## GitHub Actions 发布

**发布规则：** 服务端与接入端采用完全独立的版本轨道与发布工作流，各自按需连续递进版本号，不再为了对齐而跳号。分别对照两端上次正式发布的内容，只给受影响的一端升版和发布；两端都有改动时各自触发对应的独立流水线。仅文档或测试变化不发版。范围示例和混合版本验收见[独立发版与异步升级设计](adr/0001-independent-releases.md)。

- **服务端发布（`server-v*`，[`release-server.yml`](../.github/workflows/release-server.yml)）**：仅修改 `crates/vibe-server/Cargo.toml`、`Cargo.lock` 以及 `web/package.json`、`web/package-lock.json` 的版本，推送 `server-v主版本.次版本.补丁版本` 标签。工作流仅校验服务端与网页版本，构建网页与 WASM、运行服务端与协议测试，并发布 Linux AMD64/ARM64 服务端镜像（支持 `server-vX.Y.Z`、`vX.Y.Z`、`X.Y.Z` 和 `latest`）。发布说明标记为 `--latest=false`，不会改动桌面版的自动更新目标。
- **接入端与桌面版发布（`v*`，[`release-client.yml`](../.github/workflows/release-client.yml)）**：仅修改 `crates/vibe-client/Cargo.toml`、`Cargo.lock` 以及 `desktop/package.json`、`desktop/package-lock.json` 的版本，推送 `v主版本.次版本.补丁版本` 标签。工作流仅校验接入端与桌面版版本，只构建 `desktop/dist`、运行接入端 Rust 测试并在 5 个目标平台原生构建命令行版与桌面版压缩包及 `SHA256SUMS`，发布为 GitHub 最新正式版（供所有桌面版自动更新），**不触碰服务端镜像**。从 `v0.4.10` 起，服务端更新检查仅识别 `server-v*`（及 `v0.4.9` 以下历史联发标签），纯客户端发版不会触发服务端更新提示。

已有版本标签时，也可在仓库 Actions 中选择对应工作流（`发布服务端镜像` 或 `发布接入端与桌面版`），点击 Run workflow 并输入已有标签手动补发。构建和测试均使用该标签的提交，发布前会再核对标签指向。

## 签名更新和回退

### 桌面版自动更新

首次从旧版升级到原生桌面版时，请手动替换整个应用。协议 1 站点请按[协议迁移步骤](#升级到协议-2)操作。桌面版的更新不会替换服务器或单独安装的命令行版。

- 解压后的新版桌面应用默认在启动时和每 6 小时检查一次本项目的 GitHub 稳定版。可在「软件更新」关闭自动更新，或点「检查更新」手动检查。手动检查发现新版后，点「安装并重启」确认。
- **从服务端工作台手动更新客户端**：管理员登录后，在「偏好设置 → 主机管理」选择在线主机，在「客户端更新」点「检查更新」，核对版本后点「安装并重启」。也可从「设备管理」展开主机操作。需要先安装支持远程更新的桌面版；旧版需先在本机升级一次。客户端自行从固定发布源检查和校验，工作台不能指定下载地址，也不会改变本机自动更新开关。收到请求不代表安装已完成，主机重新上线后可核对版本。
- 已连接或正在重连时，可以直接点「安装并重启」，无需手动断开。自动更新也遵循相同流程：下载和校验期间保持连接，安装前自动断开，重启后沿用原绑定和授权目录自动重连。原本未连接的主机不会自动上线。
- v0.4.3 起，自动更新可在任务运行时下载。安装包校验和启动自检通过后，接入端立即释放可续聊的非常驻空闲聊天进程，不必等到平时的空闲回收时间。保留会话记录、原生 ID 和历史。任务刚完成变为空闲时也会重新判断，无需再次点击安装。
- 「软件更新」显示等待原因和数量。运行中任务、后台任务和复制完成后自动继续；审批或提问需先答复，有排队消息请等其处理完或清理队列。终端需退出，常驻对话需取消常驻或结束进程，无法安全续聊的进程需手动结束。等待期间仍可在工作台操作，不会强制中断任务。管理员从工作台再次检查正在更新的客户端，也能查看等待原因。
- 正在编辑配对或权限设置时，请先完成或取消编辑。其他接入端占用数据目录时，桌面版不会将其断开，请停止其他接入端后刷新状态。手动安装仍需先结束任务和终端；仅有可释放的空闲进程时可以直接安装。
- 应用核对发布附件的 SHA-256 摘要和 `SHA256SUMS` 清单，解压到安装目录下的临时目录，检查新版可执行文件的版本。在 macOS 上还会核对应用标识和签名。校验失败时不会替换旧版。发布附件和清单均来自同一个 GitHub 项目。
- 若无法访问 GitHub、安装目录只读或修改过应用文件名，请结束任务，备份数据并退出桌面版，手动使用核验过的新包替换整个应用。需要固定版本或协调服务端升级时，可提前关闭自动更新。

### 服务端和命令行版签名更新

服务端在部署时如果未配置自定义签名发布源，检查更新和「自动检查服务端更新」默认指向本项目的 GitHub 稳定版（`https://github.com/lengyuesky/vibe-remote/releases`）。Docker 实例发现新版本后可直接按提示在宿主机拉取最新镜像；原生二进制部署如需在网页中一键在线签名替换安装，请配置自定义签名发布源。

为每个程序和平台单独配置自定义签名源。`--update-url` 或 `VIBE_UPDATE_URL` 指向该程序和平台的 JSON 清单，`--update-public-key` 或 `VIBE_UPDATE_PUBLIC_KEY` 指定运营者预先分发的 P-256 公钥，使用未压缩 SEC1 格式和无填充 Base64URL 编码。两个参数需要一起设置。接入端的命令行选项写在 `run` 或 `connect` 子命令之前。生成清单的工具见 [sign-release.mjs](../scripts/sign-release.mjs)。

清单和下载地址使用可直接访问的 HTTPS 地址，本地测试支持回环 HTTP。服务端和接入端各自检查目标、发布签名和版本。管理员在工作台「偏好设置 → 系统管理」开启服务端自动检查，在「关于」检查并确认安装服务端更新。命令行接入端的更新在「主机管理」中按主机操作。自动检查约每 24 小时运行一次，安装前仍需核对版本与来源并确认。Docker 实例通过宿主机更换镜像。

原生安装需要当前用户能替换运行程序。先结束活动任务和终端，备份整个对应数据目录。下载后程序核验摘要并执行新程序的 `--version`。校验通过后，数据目录下的 `previous/` 记录该角色的上一版程序与 SQLite 快照，下一次安装会替换这组快照。`client.json`、推送密钥、附件等仍需随独立的整目录备份保存。

接入端重启时以 `run` 加载原绑定。替换进程在确认就绪前如返回初始化错误，会尝试恢复旧程序和数据库，失败版本的数据库文件移入 `previous/failed/`。进程启动后检查主机连接、版本和设备授权。若系统强制终止程序或自动回退失败，停机后用升级前的整套备份恢复程序和匹配的数据，再重新启动。

### 升级到协议 2

本节只适用于从协议 1 跨协议迁移，不是日常单端升级流程。已使用协议 2 的站点无需为了对齐产品版本重复执行。

1. 准备好管理员密码及已绑定的验证器或未使用的恢复码。结束活动任务和终端，停止服务端和接入端，按[数据、备份与恢复](#数据备份与恢复)保存两端的整套数据和旧版程序。
2. 在原站点地址和数据目录启动新版服务端。首次启动会迁移数据库，原管理员浏览器所属的账号成为管理员。v0.1.5 保留原用户名，v0.1.4 单账号站点使用 `admin`。原密码、验证器、未用恢复码、已配对主机和普通账号的浏览器授权保留。管理员的旧登录和未使用的配对码失效。
3. 在电脑、手机和主屏幕应用重新加载网页。管理员重新登录并完成双重验证，尚未设置的先[绑定验证器](workbench.md#双重验证)。此后可在任一设备管理全部主机和其他浏览器。普通账号的新浏览器仍需[逐台授权](workbench.md#账号与浏览器授权)。
4. 在每台开发主机上更新命令行接入端或整个桌面应用，使用原数据目录启动。升级旧绑定时，先核实原 HTTPS 站点或本机回环地址仍由你控制。接入端首次收到有效的签名授权后会保存站点公钥，后续只接受该公钥签发的授权。无需重新配对。回到「设备管理」核对主机上线和普通账号的授权范围。

站点负责确认账号权限，并向接入端签发当前授权列表。新配对时通过站点指纹确认该公钥。新浏览器首次看到已配对主机时，会记下站点提供的主机公钥。之后若公钥发生变化，先检查站点和主机身份、恢复记录及备份。回退时同时恢复两端升级前的程序和数据，避免旧程序读写新版数据目录。

## 卸载

仅卸载桌面版并继续使用命令行版时，退出桌面版并删除应用或解压目录即可，请保留主机授权和接入端数据。完全卸载时按以下步骤操作。

1. 结束托管任务和终端，关闭订阅，以管理员身份打开「设备管理」，撤销待移除的主机或浏览器。按需保存备份，退出桌面版。
2. Linux 执行 `systemctl --user disable --now vibe-client.service`，删除安装的单元并 `systemctl --user daemon-reload`。macOS 执行 `launchctl bootout "gui/$(id -u)/local.vibe-remote.client"`，删除对应 LaunchAgent。Windows 执行 `.\deploy\windows\login-task.ps1 -Role client -Remove`，若安装时有 `-Directory` 则沿用。服务端按本机安装的角色同样处理。
3. 删除安装的程序、专属环境文件及确定要清除的 Vibe Remote 数据目录。对于 Docker，核对项目名和卷后，若明确需要永久删除该项目数据，再用 `docker compose down --volumes`。清理本机实际使用的镜像标签。
4. 浏览器卸载主屏幕应用，按需清除该站点的数据和通知权限。保留项目目录、工作树、官方 CLI、其登录与配置，按已安装的程序在原终端运行 `codex --version`、`claude --version`、`pi --version` 或 `opencode --version` 复核原有环境。

## 从源码构建

本项目使用 Rust 2024 edition。可使用 Rust 1.99、Node.js 22.12 或更新兼容版本、npm 和平台本地编译工具链。安装匹配 `Cargo.lock` 的 wasm-bindgen CLI，在项目根目录执行以下命令。

~~~sh
rustup target add wasm32-unknown-unknown
cargo install --root target/wasm-bindgen-cli --locked wasm-bindgen-cli --version 0.2.131
npm --prefix web ci
sh scripts/wasm.sh
npm --prefix web run build
node scripts/package.mjs
~~~

Windows 可在 Git Bash 中运行网页构建脚本，或用 PowerShell 分别执行脚本中的 `cargo build` 和 `wasm-bindgen`。原生 MSVC 目标需要 Visual Studio C++ 工具链。调整网页或 WASM 后，重新构建网页并打包服务端。

`node scripts/package.mjs --help` 列出目标，省略目标时构建本机。macOS 双架构需在 Mac 上安装相应 Rust 标准库和 Apple SDK。跨平台构建 Linux 和 Windows GNU 时脚本调用 Docker Buildx，Linux 需要对应架构的构建节点或仿真支持。以下命令按需选择。

~~~sh
rustup target add aarch64-apple-darwin x86_64-apple-darwin
node scripts/package.mjs aarch64-apple-darwin x86_64-apple-darwin
node scripts/package.mjs aarch64-unknown-linux-gnu x86_64-unknown-linux-gnu x86_64-pc-windows-gnu
docker buildx build --load -t vibe-server:local -t vibe-server:0.1.0 .
~~~

Dockerfile 使用预构建的 `web/dist`，默认生成构建节点架构的 Linux 服务端镜像。指定 `--platform linux/amd64` 或 `--platform linux/arm64` 可选择目标。`binaries` 阶段导出 Linux 的两个可执行程序，`windows-binaries` 阶段通过 MinGW 导出 Windows x64 的两个程序。

默认的 `runtime` 从 `scratch` 构建，保留服务端、Debian 运行库、DNS 配置、CA 证书和备份所需的 GNU tar，不含 Shell 和包管理器。请在宿主机检查 `/healthz`，不要依赖 `docker exec … sh`。需要 Shell 排查时，可用 `docker buildx build --target runtime-debian --load -t vibe-server:debian .` 构建原 Debian 版，启动参数、端口和卷路径相同。

在源码根目录执行 `bash scripts/test-server-image.sh vibe-server:local`，用临时端口和匿名卷验证只读运行、内嵌网页、备份及恢复后启动。更新系统库或 CA 时，用 `docker buildx build --pull --load -t vibe-server:local .` 刷新基础镜像并重新构建。精简镜像的 `/usr/share/doc/runtime-packages` 记录 Debian 包和对应源包版本，版权声明与许可文本分别在 `/usr/share/doc/` 和 `/usr/share/common-licenses/`。

### 验证 OpenCode 接入

第一条命令不需要安装 CLI。第二条使用原版 OpenCode（已验证 2.7.0）、独立的临时用户目录和本机环回模型，检查能力检测、模型选择、排队、拒绝审批、空闲回收后续聊、复制、终端往返和历史导入。

~~~sh
cargo test --locked -p vibe-agent-opencode
cargo test --locked -p vibe-agent --test sessions -- --ignored --exact opencode_fixture::real_opencode_chat --nocapture
~~~

### 验证 Pi 接入

第一条命令运行适配器单元测试。第二条需要 PATH 中的原版 `pi`，使用临时配置和本机模拟的模型响应，检查流式输出、排队、恢复默认模型、复制、终端切换和历史导入。

~~~sh
cargo test --locked -p vibe-agent-pi
cargo test --locked -p vibe-agent --test sessions -- --ignored --exact pi_fixture::real_pi_chat --nocapture
~~~

### 构建桌面版

准备 Node.js 24、npm 和本机 Rust 工具链。Windows 使用 MSVC 和 WebView2。Linux 还需要开发库，在 Debian 或 Ubuntu 上可安装 `pkg-config libdbus-1-dev libgtk-3-dev libwebkit2gtk-4.1-dev libayatana-appindicator3-dev`。仅构建桌面版无需先构建服务端或 WebAssembly。

~~~sh
npm --prefix web ci
npm --prefix web run build:desktop
npm --prefix desktop start
~~~

开发模式由 Cargo 编译并启动，默认关闭自动更新。界面嵌入可执行文件，改动后请重新构建界面并启动。可以将 `VIBE_DATA_DIR` 指向空的临时目录，避免使用已有绑定。

保留上面构建的 `desktop/dist/`，在目标平台的项目根目录打包并验证。

~~~sh
cargo build --locked --profile desktop -p vibe-client --features gui
npm --prefix desktop run package
VIBE_DESKTOP_TEST_PACKAGE_DIR="$PWD/release" cargo test --locked --profile desktop -p vibe-client --features gui --bin vibe-client
~~~

打包脚本默认读取 `target/desktop/`，核对版本和内嵌资源，解压并在临时数据目录检查接入端状态，再将压缩包和同名 `.sha256` 校验文件写入 `release/`。同版本同平台的文件会被覆盖，可用 `VIBE_DESKTOP_OUT` 指定其他输出目录，并将测试目录改为该目录的绝对路径。如需指定已编译的桌面程序目录，可用 `npm --prefix desktop run package -- ../out`，相对路径从 `desktop/` 计算。

### 桌面版端到端测试

先按[源码构建步骤](#从源码构建)生成 `web/dist/`，再构建 `desktop/dist/`。安装桌面测试依赖和 Google Chrome 后执行以下命令。代理测试需要 OpenSSL。

~~~sh
npm --prefix desktop ci
cargo build --locked -p vibe-server -p vibe-client
npm --prefix desktop run test:e2e -- --workbench
npm --prefix desktop run test:e2e -- --touch
npm --prefix desktop run test:e2e -- --settings
node desktop/tests/tool-settings.cjs
node --test desktop/tests/proxy.cjs
~~~

- 测试通过管道操作临时目录中的接入端，启动真实的本地服务端，并在浏览器中模拟系统 WebView 消息，检查配对、权限、更新开关和安装限制。工作台联测覆盖手机管理权限和服务端重启后终端重连。在 macOS 和 Linux 上还使用本地 Codex 协议夹具验证会话复制和独立续聊。
- `--native-restart` 在图形桌面启动两次原生客户端，在临时站点检查更新重启后是否按原连接状态上线。先执行 `cargo build --locked -p vibe-client --features gui`，再执行 `npm --prefix desktop run test:e2e -- --native-restart`。此测试关闭在线更新，不替换当前应用。
- **远程更新发布前验收（macOS）**：在普通用户的图形桌面，完成上述构建并安装 OpenSSL 后，执行 `npm --prefix desktop run test:e2e -- --remote-update`。测试在临时源码副本中离线构建当前版本和测试版本 `12345.0.0`，用本地 HTTPS 模拟稳定版发布，保留摘要校验、应用签名检查和启动自检。管理员从真实工作台确认安装；先验证发布内容变化、损坏包和替换失败时的重试与恢复，再验证旧进程正常退出、新版沿用原绑定和权限上线，服务端、工作台与安装目录版本一致。不访问公网发布源、不改动已安装的应用或 `release/`。如需保留更新前后的面板截图，可将 `VIBE_DESKTOP_TEST_SCREENSHOTS` 指向一个新建的空目录。
- `--touch` 用触屏浏览器运行工作台联测，检查终端辅助键。在 macOS 和 Linux 上还检查标签操作、分屏、横竖屏切换、文件引用和输入框可见性。测试用 `visualViewport` 模拟键盘引起的高度和位置变化，iOS 系统键盘与输入法仍需真机验收。
- `--settings` 在隔离站点检查桌面和手机的设置分类、多标签页和跨设备同步、通知草稿、导入导出、缓存清理、站点策略和普通账号管理。改名测试覆盖重名提示、已有授权保留和管理员跨设备核对。模拟旧版响应时，检查本机偏好重载和通知选项是否与服务端能力一致。
- `tool-settings.cjs` 使用内存中的主机接口和剪贴板，检查终端、编辑器、Git 与快捷键设置、智能体预选和 Pi 权限提示。新建会话测试覆盖上次配置恢复、账号和项目隔离、取消和失败保护，以及智能体或模式不可用时的回退。测试还会延迟 Git 读取，验证再次手动刷新或返回面板后能看到最新变更，编辑草稿仍然保留。
- 设置 `VIBE_DESKTOP_CHROMIUM` 可指定 Chromium 可执行文件，`--sandbox` 可启用 Chromium 沙箱。设置 `VIBE_DESKTOP_WEBKIT` 为 Playwright WebKit 启动文件的绝对路径可优先使用 WebKit。
- 用 `VIBE_DESKTOP_APP` 指向解压后的程序，或用优先级更高的 `VIBE_CLIENT_BIN` 指定接入端。macOS 的程序路径是 `Vibe Remote.app/Contents/MacOS/Vibe Remote`。代理测试使用本机回环代理和临时证书，验证 HTTPS 配对、WSS 重连和证书校验。
- 原生窗口、目录选择器、系统代理和托盘需在对应图形桌面另行验收。用临时数据目录启动应用，检查关闭窗口后能从托盘或再次启动唤回，并确认「软件更新」的开关在退出重启后保留。
