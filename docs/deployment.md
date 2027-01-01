# 部署、升级与卸载

`vibe-server` 提供网页、账号、设备管理和消息中继。每台开发主机以日常开发用户的身份运行一个 `vibe-client`，主动连接服务端。两者可以放在同一台机器上。开发主机提供 Git、已安装的官方 CLI 和各自的登录环境。网页、WebAssembly 和静态资源随服务端一起分发。

## 选择安装包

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

在终端前台运行 `vibe-server`。默认地址为 `http://127.0.0.1:8787`。用控制台输出的链接确认管理员用户名（默认 `admin`）并设置密码，完成第一个浏览器的授权。初始化前重启会生成新的链接。跨机器或用手机访问时先配置 [HTTPS 外部地址](#https-和-wss)，并从最终站点初始化。浏览器身份和本地缓存按站点来源隔离。

### 桌面版

完整解压后，在开发主机打开 Vibe Remote。macOS 打开 `Vibe Remote.app`，Windows 运行目录里的 `Vibe Remote.exe`，Linux 在图形会话中进入解压后的程序目录，执行 `"./Vibe Remote"`。请保留同目录的依赖文件。macOS 包仅做临时签名，未经 Apple 公证，Windows 包未签名。

**已有绑定**时，桌面版和命令行版共用同一用户的[接入端数据目录](#数据备份与恢复)。如果命令行版使用自定义目录，启动桌面版时也要让它继承指向该目录的 `VIBE_DATA_DIR` 绝对路径。看到「其他接入端运行中」时，先结束活动任务，停止正在使用该目录的命令行或后台服务，再点「刷新状态」和「开始连接」。无需重新配对。

**系统代理**。桌面版在配对和启动已有绑定时，按工作台地址读取系统首选的连接方式。支持直连和无需认证的 HTTP 代理。HTTPS 配对和 WSS 长连接使用同一条路径，均校验工作台证书。回环地址始终直连。修改代理设置后，停止当前连接再点「开始连接」以重新读取设置。

**首次配对**按以下顺序操作。

1. 在网页点「添加主机」，把完整命令粘贴到桌面版的「接入命令」，保留原文，不追加参数。桌面版只读取服务端地址、一次性配对码和浏览器指纹。配对码在 5 分钟内有效，只能使用一次。若提示已使用或过期，请在网页生成新命令。若提示无法直连或代理连接失败，请先检查网络和代理设置。
2. 核对预览中的地址与浏览器指纹，确认主机名称。点「选择项目目录」，选择一个或多个现有目录。普通 Shell 默认关闭，开启后可用当前系统用户的权限执行命令，范围不限于授权目录。
3. 点「配对并连接」。将「连接概览」中的主机名称和主机指纹与网页逐项比对，一致后在网页确认配对。

**管理连接**时，点「打开工作台」可在浏览器中访问网页。连接中断后的重试时间见「连接概览」，「活动记录」最多保留本次运行的 100 条事件。

服务端重启后，桌面版会自动重连。若原终端仍在运行，网页恢复在线后点「取得控制」再输入命令。连接中断期间不要重复提交上一条命令。

**手动断开连接或退出桌面版会中断托管的任务并关闭终端。** 检测到正在运行的任务或终端时，应用会先请你确认。菜单栏或系统托盘图标可用时，关闭窗口会保留连接，选「显示主窗口」可恢复窗口，选「退出 Vibe Remote」结束运行。若应用无法创建托盘图标，关闭窗口就会退出。

**调整权限**前先结束活动任务并断开连接。在「访问权限」中调整授权目录和普通 Shell，点「保存权限」，再点「开始连接」。保存权限会保留命令行版登记的额外程序。「重新配对」会替换本机身份、授权目录和额外程序设置，换绑后请到原工作台移除旧主机。

### 命令行版

在网页点击「添加主机」，在开发主机的目标目录执行页面给出的完整命令。保留本次配对码和 `--verify`，可在末尾追加以下参数。

| 参数 | 作用 |
|---|---|
| `--name workstation` | 指定网页显示的主机名 |
| `--root /work --root /data/repos` | 授权一个或多个现有目录。默认使用启动时的工作目录 |
| `--home-dir` 或 `--all-dirs` | 选择主目录或当前用户可访问的全部目录，与 `--root` 互斥 |
| `--shell` | 开启普通终端，默认关闭 |
| `--program mycli=/opt/tools/mycli` | 注册其他原生交互程序，可重复 |

核对接入端输出的主机指纹与网页显示完全一致，再确认配对。此时进程已开始运行。后续启动用 `vibe-client run`，`vibe-client status` 查看绑定，调整权限用 `vibe-client configure`。配置命令会重设整组目录、普通终端开关和额外程序，需要先停止当前进程。后台启动时检查网页「设备」中检测到的 CLI。图形登录的 PATH、证书信任和环境变量可能与交互式终端不同。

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
- `VIBE_IMAGE=ghcr.io/lengyuesky/vibe-remote:v0.1.4` 将镜像固定在指定版本。升级时修改版本号，恢复跟随 `latest` 时移除此项。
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

- `server/` 包括 `server.sqlite3`、Web Push 密钥和更新状态。开启[双重验证](workbench.md#双重验证)后，务必一并备份并恢复 `two-factor.key`。数据库中保存加密的验证器密钥和恢复码摘要。丢失密钥文件后动态验证码不可用，仍可使用未用过的恢复码。恢复旧备份后，恢复码使用状态也会回到备份时点。
- `client/` 包括 `client.json`、授权、主机与会话数据库、`workspace.sqlite3` 和附件缓存。
- 浏览器身份、站点缓存和通知订阅由各浏览器配置文件管理。项目、工作树以及官方 CLI 的原生历史按其原有方式独立备份。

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

在 `Cargo.toml`、`Cargo.lock`、`desktop/package.json` 和 `desktop/package-lock.json` 核对版本，推送对应的 `v主版本.次版本.补丁版本` 标签。工作流会校验两个 Rust 程序和桌面版与标签的版本，构建网页、WASM 和桌面界面，在各原生架构上构建接入端，并测试 Linux 镜像的健康检查和内嵌网页。通过后发布五个命令行版、五个桌面版压缩包以及 `SHA256SUMS`，同时合并 GHCR 双架构清单。镜像支持带 `v` 的版本、纯数字版本和指向最新稳定版的 `latest`。首次发布到新的 GHCR 包时，在包设置中核对公开可见性。[发布工作流](../.github/workflows/release.yml)

已有版本标签时，也可进入仓库 Actions，选择「发布服务端镜像与接入端」，点击 Run workflow，在 main 上输入已有标签（例如 `v0.1.0`）。构建和测试均使用该标签的提交。发布前会再核对标签指向。

## 签名更新和回退

桌面版随应用整体升级。先结束活动任务、退出桌面版并备份数据，再用已核验的新包替换整个应用或解压目录。下面的签名更新流程适用于独立运行的服务端和命令行接入端。

为每个程序和平台单独配置签名源。`--update-url` 或 `VIBE_UPDATE_URL` 指向该程序和平台的 JSON 清单，`--update-public-key` 或 `VIBE_UPDATE_PUBLIC_KEY` 指定运营者预先分发的 P-256 公钥，使用未压缩 SEC1 格式和无填充 Base64URL 编码。两个参数需要一起设置。接入端的命令行选项写在 `run` 或 `connect` 子命令之前。生成清单的工具见 [sign-release.mjs](../scripts/sign-release.mjs)。

清单和下载地址使用可直接访问的 HTTPS 地址，本地测试支持回环 HTTP。服务端和接入端各自检查目标、发布签名和版本。启用自动检查后程序约每 24 小时查询一次，安装由用户在设备页核对版本与来源后确认。Docker 实例通过宿主机更换镜像。

原生安装需要当前用户能替换运行程序。先结束活动任务和终端，备份整个对应数据目录。下载后程序核验摘要并执行新程序的 `--version`。校验通过后，数据目录下的 `previous/` 记录该角色的上一版程序与 SQLite 快照，下一次安装会替换这组快照。`client.json`、推送密钥、附件等仍需随独立的整目录备份保存。

接入端重启时以 `run` 加载原绑定。替换进程在确认就绪前如返回初始化错误，会尝试恢复旧程序和数据库，失败版本的数据库文件移入 `previous/failed/`。进程启动后检查主机连接、版本和设备授权。若系统强制终止程序或自动回退失败，停机后用升级前的整套备份恢复程序和匹配的数据，再重新启动。

### 从 v0.1.4 单账号站点升级

升级前停机，按[数据、备份与恢复](#数据备份与恢复)保存整套数据和旧版程序。支持多账号的服务端首次启动时自动升级数据库，并将原账号命名为 `admin`。原密码、验证器、未使用的恢复码、浏览器登录和主机授权继续有效。升级后用原浏览器核对当前账号和已授权主机，新增账号按[账号与浏览器授权](workbench.md#账号与浏览器授权)操作。

回退到旧版时，同时恢复升级前的程序和数据。若误用 v0.1.4 打开已经完成迁移的站点，旧服务端会停止启动。保留数据目录，切回支持多账号的服务端启动，它会识别已迁移的账号并恢复数据库版本号。

## 卸载

仅卸载桌面版并继续使用命令行版时，退出桌面版并删除应用或解压目录即可，请保留主机授权和接入端数据。完全卸载时按以下步骤操作。

1. 结束托管任务和终端，关闭订阅，在可信浏览器的「设备」中撤销待移除的主机或浏览器。按需保存备份，退出桌面版。
2. Linux 执行 `systemctl --user disable --now vibe-client.service`，删除安装的单元并 `systemctl --user daemon-reload`。macOS 执行 `launchctl bootout "gui/$(id -u)/local.vibe-remote.client"`，删除对应 LaunchAgent。Windows 执行 `.\deploy\windows\login-task.ps1 -Role client -Remove`，若安装时有 `-Directory` 则沿用。服务端按本机安装的角色同样处理。
3. 删除安装的程序、专属环境文件及确定要清除的 Vibe Remote 数据目录。对于 Docker，核对项目名和卷后，若明确需要永久删除该项目数据，再用 `docker compose down --volumes`。清理本机实际使用的镜像标签。
4. 浏览器卸载主屏幕应用，按需清除该站点的数据和通知权限。保留项目目录、工作树、官方 CLI、其登录与配置，并在原终端运行 `codex --version` 和 `claude --version` 复核原有环境。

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

### 构建桌面版

桌面版使用 Electron、Vue 和本机的 Rust 接入端。仅构建桌面版无需先构建服务端或 WebAssembly。使用 Node.js 24、npm 和本机 Rust 工具链，在目标平台的项目根目录执行以下命令。

~~~sh
npm --prefix web ci
npm --prefix desktop ci
npm --prefix web run build:desktop
cargo build --locked -p vibe-client
npm --prefix desktop start
~~~

开发模式读取 `desktop/dist/` 和 `target/debug/` 中的接入端。改动界面后重新执行 `npm --prefix web run build:desktop`，再启动应用。做独立测试时，可在启动前将 `VIBE_DATA_DIR` 设为新的临时目录绝对路径，以免使用已有绑定。

打包时保留上面安装的依赖和构建好的界面，退出开发模式后执行以下命令。

~~~sh
cargo build --locked --release -p vibe-client
npm --prefix desktop run package
~~~

打包脚本读取 `target/release/`，核对接入端版本和桌面模式，在临时数据目录中检查内置程序，再将应用、当前平台的 `vibe-desktop-` 压缩包和同名 `.sha256` 校验文件写入 `release/`。同版本重新打包会更新校验文件。如需指定已有的接入端目录，可用 `npm --prefix desktop run package -- ../out`，相对路径从 `desktop/` 计算。

### 桌面版端到端测试

先按[源码构建步骤](#从源码构建)生成 `web/dist/`，再按[桌面版构建步骤](#构建桌面版)安装依赖并生成 `desktop/dist/`。在图形会话中执行以下命令。测试使用临时数据目录，启动本地服务端和独立的桌面窗口，验证配对、权限修改、命令行占用和断线重连。

~~~sh
cargo build --locked -p vibe-server -p vibe-client
npm --prefix desktop run test:e2e
~~~

已安装 OpenSSL 时，可用 `node --test desktop/tests/proxy.cjs` 验证 HTTPS 配对、WSS 重连、已有绑定和证书校验。测试使用本机回环代理和临时证书，不修改系统信任设置。设置 `VIBE_CLIENT_BIN` 可指定内置接入端的绝对路径。设置 `VIBE_DESKTOP_APP` 后还会启动独立的桌面窗口，验证 Electron 选择的代理能用于配对和连接已有绑定。

有菜单栏或系统托盘时，可用 `npm --prefix desktop run test:e2e -- --tray` 验证关闭窗口后保持在线，并通过第二实例事件恢复窗口。

可用 `npm --prefix desktop run test:e2e -- --tray --workbench` 联测工作台。默认启动 Google Chrome。若使用系统 Chromium，先将 `VIBE_DESKTOP_CHROMIUM` 设为其可执行文件的绝对路径，例如 `export VIBE_DESKTOP_CHROMIUM=/usr/bin/chromium`。这个变量只影响工作台测试使用的浏览器。

测试从网页生成命令、核对指纹，在临时授权目录启动普通终端，然后重启服务端。重试期间取消断开，重连后在网页重新取得控制，取消断开和退出。测试比对两次写入文件的 Shell 进程号，随后关闭终端、撤销新增的目录和 Shell 权限，再连接并退出。目录选择和确认框由脚本代选。

验收解压后的应用时，将 `VIBE_DESKTOP_APP` 设为应用可执行文件的绝对路径，再运行上述测试。macOS 请选择 `Vibe Remote.app/Contents/MacOS/Vibe Remote`。打包版测试会一并检查托盘功能。

#### Linux x64 与 ARM64 解压包及托盘实测

在项目根目录运行。需要非 root 图形用户、可用的 Chromium 沙箱、Google Chrome 或 Chromium，以及 `xvfb`、`xauth`、`openbox`、`trayer`、`xdotool` 和提供 `xprop` 的 `x11-utils`。以下脚本在 ARM64 上默认使用系统的 `chromium`。容器还需允许创建用户命名空间。若直接启动提示沙箱初始化失败，请检查运行环境，保留应用的沙箱设置。

`--sandbox` 为 Electron 和工作台浏览器启用 Playwright 的 Chromium 沙箱选项。`--x11-tray` 会移动指针并发送按键，请仅在下方独立虚拟屏幕中运行。这组命令覆盖 X11 的 XEmbed 托盘。Wayland 和 StatusNotifierItem 托盘需要另行验证。

测试会点击托盘图标，并通过右键菜单连接、显示主窗口、断开和退出。隐藏窗口后，测试还会用同一个临时用户目录再次启动程序，检查第二个进程正常退出、原窗口恢复且原主机保持在线。目录选择由脚本代选。取消换绑、断线重试和在线时取消断开、活动终端期间取消退出，均通过向应用的系统确认框发送 Escape 完成。

~~~sh
(
  set -eu
  tmp=$(mktemp -d)
  trap 'rm -rf "$tmp"' EXIT
  arch=$(node -p 'process.arch')
  if [ "$arch" = arm64 ] && [ -z "${VIBE_DESKTOP_CHROMIUM:-}" ]; then
    VIBE_DESKTOP_CHROMIUM=$(command -v chromium)
    export VIBE_DESKTOP_CHROMIUM
  fi
  version=$(node -p 'require("./desktop/package.json").version')
  archive="vibe-desktop-v$version-linux-$arch.tar.gz"
  (cd release && sha256sum -c "$archive.sha256")
  tar -xzf "release/$archive" -C "$tmp"
  export VIBE_DESKTOP_APP="$tmp/Vibe Remote-linux-$arch/Vibe Remote"
  xvfb-run -a -s "-screen 0 1440x900x24 -nolisten tcp" sh -ec '
    openbox >/dev/null 2>&1 &
    wm=$!
    trayer --edge top --align right --widthtype pixel --width 36 --height 36 >/dev/null 2>&1 &
    tray=$!
    trap "kill $tray $wm 2>/dev/null || true" EXIT
    npm --prefix desktop run test:e2e -- --x11-tray --workbench --sandbox
  '
)
~~~
