#![cfg_attr(all(feature = "gui", windows), windows_subsystem = "windows")]

mod desktop;
#[cfg(feature = "gui")]
mod gui;
mod link;
mod runtime;

use anyhow::{Context, Result, bail, ensure};
use base64::Engine;
use clap::{Args, Parser, Subcommand};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::ExitCode,
    time::Duration,
};
use tokio_tungstenite::tungstenite::http::Uri;
use url::Url;
use vibe_protocol::{
    B64, Enrollment, Grant, PROTOCOL, check_url, fingerprint, lock_dir, private_dir,
    save_private,
    update::{UpdateOptions, Updater},
};

pub(crate) const CLIENT_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Parser)]
#[command(version, about = "Vibe Remote · 接入本机的原版开发工具")]
struct Options {
    #[arg(long, global = true, env = "VIBE_DATA_DIR")]
    data_dir: Option<PathBuf>,
    #[command(flatten)]
    updates: UpdateOptions,
    #[command(subcommand)]
    command: Option<Action>,
}
#[derive(Subcommand)]
enum Action {
    /// 用网页生成的短码配对并运行
    Connect {
        url: Url,
        #[arg(long)]
        code: String,
        /// 工作台站点指纹
        #[arg(long)]
        verify: Option<String>,
        #[arg(long)]
        name: Option<String>,
        #[command(flatten)]
        access: Access,
        /// 用新主机登记替换本机绑定
        #[arg(long)]
        replace: bool,
    },
    /// 自动重连已绑定的服务端
    Run,
    /// 在本机核对并恢复某浏览器对本主机的访问
    Approve { browser: String },
    /// 替换允许范围和程序列表。下次启动时生效
    Configure {
        #[command(flatten)]
        access: Access,
    },
    /// 查看本机绑定和目录范围
    Status,
    #[command(hide = true)]
    Desktop,
}
#[derive(Clone, Copy, PartialEq)]
enum Mode<'a> {
    Cli,
    Desktop(Option<&'a Uri>),
}
#[derive(Args)]
struct Access {
    /// 可重复。默认使用当前目录
    #[arg(long="root",conflicts_with_all=["home_dir","all_dirs"])]
    roots: Vec<PathBuf>,
    /// 授权用户主目录
    #[arg(long, conflicts_with = "all_dirs")]
    home_dir: bool,
    /// 授权当前用户可访问的全部目录
    #[arg(long)]
    all_dirs: bool,
    /// 启用普通 Shell
    #[arg(long)]
    shell: bool,
    /// 额外原生终端程序，如 --program mycli=/usr/local/bin/mycli
    #[arg(long = "program")]
    programs: Vec<String>,
}
#[derive(Serialize, Deserialize)]
struct Config {
    url: String,
    id: String,
    token: String,
    name: String,
    secret: String,
    key: String,
    #[serde(flatten)]
    site: Site,
    roots: Vec<PathBuf>,
    shell: bool,
    programs: BTreeMap<String, String>,
}

#[derive(Serialize, Deserialize)]
enum Site {
    #[serde(rename = "authority")]
    Authority(String),
    // Only v0.1.5 and earlier have this field. It never grants privileges.
    #[serde(rename = "owner")]
    Legacy(Grant),
}

fn validate_authority(authority: &str) -> Result<()> {
    let raw = B64.decode(authority).context("站点公钥格式错误")?;
    ensure!(
        raw.len() == 65 && p256::ecdsa::VerifyingKey::from_sec1_bytes(&raw).is_ok(),
        "站点公钥格式错误"
    );
    Ok(())
}

impl Access {
    fn resolve(self) -> Result<(Vec<PathBuf>, bool, BTreeMap<String, String>)> {
        let mut roots = self.roots;
        if self.home_dir {
            roots.push(
                directories::BaseDirs::new()
                    .context("没有用户主目录")?
                    .home_dir()
                    .into(),
            );
        }
        if self.all_dirs {
            #[cfg(unix)]
            roots.push(PathBuf::from("/"));
            #[cfg(windows)]
            for letter in 'A'..='Z' {
                let root = PathBuf::from(format!("{letter}:\\"));
                if root.is_dir() {
                    roots.push(root);
                }
            }
        }
        if roots.is_empty() {
            roots.push(std::env::current_dir()?);
        }
        for root in &mut roots {
            ensure!(root.is_dir(), "不是有效目录 {}", root.display());
            *root = root.canonicalize()?;
        }
        let mut programs = BTreeMap::new();
        for item in self.programs {
            let (name, program) = item.split_once('=').context("额外程序应为 名称=路径")?;
            ensure!(
                !matches!(name, "" | "codex" | "claude" | "pi" | "opencode" | "shell")
                    && name
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
                    && !program.is_empty(),
                "请指定有效的程序名称与路径"
            );
            programs.insert(name.to_string(), program.to_string());
        }
        Ok((roots, self.shell, programs))
    }
}
fn confirm(kind: &str, expected: &str) -> Result<()> {
    use std::io::{self, Write};
    print!("请核对网页，在本机输入{kind}指纹 {expected} 确认授权 > ");
    io::stdout().flush()?;
    let mut input = String::new();
    io::stdin().read_line(&mut input)?;
    ensure!(
        input.trim().eq_ignore_ascii_case(expected),
        "{kind}指纹未确认"
    );
    Ok(())
}
async fn post(
    origin: &str,
    action: &str,
    token: Option<&str>,
    input: Value,
    mode: Mode<'_>,
) -> Result<Value> {
    let mut builder = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(20));
    if let Mode::Desktop(proxy) = mode {
        builder = builder.no_proxy();
        if let Some(proxy) = proxy {
            builder = builder.proxy(
                reqwest::Proxy::https(proxy.to_string())
                    .context("系统代理地址无效，请检查代理设置")?,
            );
        }
    }
    let client = builder
        .build()
        .context("无法初始化网络连接，请检查系统证书和代理设置")?;
    let mut request = client.post(format!("{origin}/api/{action}")).json(&input);
    if let Some(token) = token {
        request = request.bearer_auth(token);
    }
    let response = request.send().await;
    if let Mode::Desktop(proxy) = mode {
        return desktop::pairing_response(response, proxy.is_some()).await;
    }
    let res = response.context("无法连接服务端")?;
    let status = res.status();
    let data: Value = res.json().await.context("请检查服务端地址和版本")?;
    if !status.is_success() {
        bail!("{}", data["error"].as_str().unwrap_or("请求失败"));
    }
    Ok(data)
}
async fn recover(dir: &Path, config: &Config, browser: String) -> Result<()> {
    // Approval can run alongside the relay, but two prompts for the same
    // browser must not overwrite each other's local deadlines.
    let local = dir.join(format!("trust-{}.json", vibe_protocol::digest(&browser)));
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(local.with_extension("lock"))?;
    lock.try_lock().context("请先完成该浏览器的另一次授权")?;
    let grant: Grant = serde_json::from_value(
        post(
            &config.url,
            "recovery",
            Some(&config.token),
            json!({"id":browser}),
            Mode::Cli,
        )
        .await?,
    )?;
    confirm(
        "浏览器",
        &fingerprint(&format!("{}.{}", grant.key, grant.signer)),
    )?;
    save_private(&local, &serde_json::to_vec(&grant)?)?;
    post(
        &config.url,
        "recover",
        Some(&config.token),
        json!({"id":browser,"key":grant.key,"expires":grant.expires}),
        Mode::Cli,
    )
    .await?;
    println!("本机已授权该浏览器");
    Ok(())
}
#[tokio::main]
async fn main() -> Result<ExitCode> {
    #[cfg(feature = "gui")]
    match std::env::args_os()
        .nth(1)
        .as_deref()
        .and_then(|arg| arg.to_str())
    {
        Some("--version" | "-V") => {
            println!("vibe-desktop {CLIENT_VERSION}");
            return Ok(ExitCode::SUCCESS);
        }
        None | Some("--gui") => return gui::start(),
        _ => {}
    }
    let options = Options::parse();
    if matches!(options.command, Some(Action::Desktop)) {
        return Ok(desktop::start(options.data_dir).await);
    }
    tracing_subscriber::fmt().with_target(false).init();
    let dir = private_dir(options.data_dir, "client")?;
    let action = options.command.unwrap_or(Action::Run);
    let _guard = if matches!(action, Action::Approve { .. } | Action::Status) {
        None
    } else {
        Some(lock_dir(&dir)?)
    };
    let result = run(&dir, action, options.updates).await;
    if result.is_err() && _guard.is_some() {
        vibe_protocol::update::rollback_on_error(&dir, "vibe-client")?;
    }
    result.map(|()| ExitCode::SUCCESS)
}

fn read_config(path: &Path) -> Result<Config> {
    serde_json::from_slice(&fs::read(path).context("尚未绑定，请先从网页复制接入命令")?)
        .context("无法读取本机绑定，请检查配置文件")
}

async fn run(dir: &Path, action: Action, options: UpdateOptions) -> Result<()> {
    let Some(config) = configure(dir, action, Mode::Cli).await? else {
        return Ok(());
    };
    let updates = Updater::new(dir, "vibe-client", env!("CARGO_PKG_VERSION"), options)?;
    let runtime = runtime::Runtime::new(dir, &config, runtime::Updates::Cli(updates))?;
    vibe_protocol::update::ready(dir)?;
    link::run(dir, config, runtime, Mode::Cli).await
}

async fn configure(dir: &Path, action: Action, mode: Mode<'_>) -> Result<Option<Config>> {
    let path = dir.join("client.json");
    let show_only = matches!(action, Action::Status | Action::Configure { .. });
    let config = match action {
        Action::Connect {
            url,
            code,
            name,
            verify,
            access,
            replace,
        } => {
            ensure!(
                !path.exists() || replace,
                "此目录已有绑定。运行 vibe-client run，或加 --replace 重新绑定"
            );
            check_url(&url)?;
            ensure!(url.path() == "/", "请指定服务端站点根地址");
            let url = url.origin().ascii_serialization();
            let (roots, shell, programs) = access.resolve()?;
            let name = name.unwrap_or_else(|| {
                hostname::get()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_string()
            });
            let keys = vibe_crypto::identity().map_err(anyhow::Error::msg)?;
            let (secret, key) = keys.split_once('.').context("身份创建失败")?;
            let response = post(
                &url,
                "enroll",
                None,
                json!({"name":name,"version":CLIENT_VERSION,"protocol":PROTOCOL,"key":key,"code":code}),
                mode,
            )
            .await?;
            let enroll: Enrollment =
                serde_json::from_value(response).context("无法识别配对结果，请检查服务端版本")?;
            validate_authority(&enroll.authority)?;
            let fp = fingerprint(&enroll.authority);
            if let Some(verify) = verify {
                ensure!(fp.eq_ignore_ascii_case(&verify), "绑定站点指纹有误");
            } else {
                confirm("站点", &fp)?;
            }
            let cfg = Config {
                url,
                id: enroll.id,
                token: enroll.token,
                name,
                secret: secret.into(),
                key: key.into(),
                site: Site::Authority(enroll.authority),
                roots,
                shell,
                programs,
            };
            save_private(&path, &serde_json::to_vec_pretty(&cfg)?)?;
            if mode == Mode::Cli {
                println!("请在网页核对下方主机指纹完成绑定。");
            }
            cfg
        }
        Action::Configure { access } => {
            let mut cfg = read_config(&path)?;
            let programs;
            (cfg.roots, cfg.shell, programs) = access.resolve()?;
            if mode == Mode::Cli {
                cfg.programs = programs;
            }
            save_private(&path, &serde_json::to_vec_pretty(&cfg)?)?;
            cfg
        }
        Action::Approve { browser } => {
            recover(dir, &read_config(&path)?, browser).await?;
            return Ok(None);
        }
        _ => read_config(&path)?,
    };
    if mode != Mode::Cli {
        desktop::status(Some(&config), false)?;
    } else {
        println!(
            "{} · {} · 主机指纹 {}",
            config.name,
            config.url,
            fingerprint(&config.key)
        );
        println!(
            "授权范围 {:?} · 普通 Shell {}",
            config.roots,
            if config.shell { "开" } else { "关" }
        );
    }
    Ok((!show_only).then_some(config))
}
