# 部署、升级与卸载

`vibe-server` 提供网页、账号、设备管理和消息中继。每台开发主机以日常开发用户的身份运行一个 `vibe-client`，主动连接服务端。两者可以放在同一台机器上。开发主机提供 Git、已安装的官方 CLI 和各自的登录环境。网页、WebAssembly 和静态资源随服务端一起分发。

## 选择安装包

服务端镜像为 `ghcr.io/lengyuesky/vibe-remote`，支持 Linux AMD64 和 ARM64。接入端按开发主机平台下载。发布页的 `SHA256SUMS` 对应压缩包。macOS 用 `shasum -a 256 文件名`，Linux 用 `sha256sum 文件名`，Windows 用 `Get-FileHash 文件名 -Algorithm SHA256`，对照清单中同名文件的摘要后解压。[接入端下载](https://github.com/lengyuesky/vibe-remote/releases/latest)

从源码打包时，`release/<目标>/` 包含两个程序及它们的独立校验清单。进入该目录后，macOS 用 `shasum -a 256 -c SHA256SUMS`，Linux 用 `sha256sum -c SHA256SUMS`，Windows 可用 `Get-FileHash .\vibe-*.exe -Algorithm SHA256` 对照清单。自托管的签名更新使用单独的发布公钥和直接下载的可执行程序。

| 系统 | 构建目标 | 后台运行 |
|---|---|---|
| macOS Apple Silicon | `aarch64-apple-darwin` | 用户 LaunchAgent |
| macOS Intel | `x86_64-apple-darwin` | 用户 LaunchAgent |
| Linux ARM64 | `aarch64-unknown-linux-gnu` | systemd 用户服务，服务端支持 Docker |
| Linux x86_64 | `x86_64-unknown-linux-gnu` | systemd 用户服务，服务端支持 Docker |
| Windows x64 | `x86_64-pc-windows-gnu` 或原生 `x86_64-pc-windows-msvc` | 登录用户的计划任务 |

Linux 容器构建环境为 Debian 12，使用 glibc。两端的 `--version` 和 `--help` 可用于核对版本和本机参数。

## 首次运行

在终端前台运行 `vibe-server`。默认地址为 `http://127.0.0.1:8787`。用控制台输出的链接设置管理员密码，完成第一个浏览器的授权。初始化前重启会生成新的链接。跨机器或用手机访问时先配置下节的 HTTPS 外部地址，并从最终站点初始化。浏览器身份和本地缓存按站点来源隔离。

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
- `VIBE_IMAGE=ghcr.io/lengyuesky/vibe-remote:v0.1.0` 将镜像固定在指定版本。升级时修改版本号，恢复跟随 `latest` 时移除此项。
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

在 `Cargo.toml` 和 `Cargo.lock` 核对版本，推送对应的 `v主版本.次版本.补丁版本` 标签。工作流会校验两个 Rust 程序与标签的版本，构建网页及 WASM，在各原生架构上构建接入端，并测试 Linux 镜像的健康检查和内嵌网页。通过后发布五个接入端压缩包和 `SHA256SUMS`，同时合并 GHCR 双架构清单。镜像支持带 `v` 的版本、纯数字版本和指向最新稳定版的 `latest`。首次发布到新的 GHCR 包时，在包设置中核对公开可见性。[发布工作流](../.github/workflows/release.yml)

已有版本标签时，也可进入仓库 Actions，选择「发布服务端镜像与接入端」，点击 Run workflow，在 main 上输入已有标签（例如 `v0.1.0`）。构建和测试均使用该标签的提交。发布前会再核对标签指向。

## 签名更新和回退

为每个程序和平台单独配置签名源。`--update-url` 或 `VIBE_UPDATE_URL` 指向该程序和平台的 JSON 清单，`--update-public-key` 或 `VIBE_UPDATE_PUBLIC_KEY` 指定运营者预先分发的 P-256 公钥，使用未压缩 SEC1 格式和无填充 Base64URL 编码。两个参数需要一起设置。接入端的命令行选项写在 `run` 或 `connect` 子命令之前。生成清单的工具见 [sign-release.mjs](../scripts/sign-release.mjs)。

清单和下载地址使用可直接访问的 HTTPS 地址，本地测试支持回环 HTTP。服务端和接入端各自检查目标、发布签名和版本。启用自动检查后程序约每 24 小时查询一次，安装由用户在设备页核对版本与来源后确认。Docker 实例通过宿主机更换镜像。

原生安装需要当前用户能替换运行程序。先结束活动任务和终端，备份整个对应数据目录。下载后程序核验摘要并执行新程序的 `--version`。校验通过后，数据目录下的 `previous/` 记录该角色的上一版程序与 SQLite 快照，下一次安装会替换这组快照。`client.json`、推送密钥、附件等仍需随独立的整目录备份保存。

接入端重启时以 `run` 加载原绑定。替换进程在确认就绪前如返回初始化错误，会尝试恢复旧程序和数据库，失败版本的数据库文件移入 `previous/failed/`。进程启动后检查主机连接、版本和设备授权。若系统强制终止程序或自动回退失败，停机后用升级前的整套备份恢复程序和匹配的数据，再重新启动。

## 卸载

1. 结束托管任务和终端，关闭订阅，在可信浏览器的「设备」中撤销待移除的主机或浏览器。按需保存备份。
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
