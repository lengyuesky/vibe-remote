//! 仅更新本机打包的桌面版。版本、平台和下载源都不接受来自 WebView 的输入。
use anyhow::{Context, Result, ensure};
use reqwest::{Client, Url, redirect::Policy};
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{Child, Command},
    time::Duration,
};
use crate::CLIENT_VERSION as VERSION;

const REPO: &str = "lengyuesky/vibe-remote";
const API: &str = "https://api.github.com";
const DOWNLOAD: &str = "https://github.com";
const SUMS: &str = "SHA256SUMS";
const INVALID: &str = "发布信息不完整，请稍后重试";
const CORRUPT: &str = "安装包校验失败，已取消更新";
const NOT_PACKAGED: &str = "请在已解压的桌面应用中安装更新";
const MAX_ARCHIVE: usize = 128 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    name: String,
    hash: String,
    sums_hash: String,
}

#[derive(Deserialize)]
struct Metadata {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    digest: Option<String>,
}

fn filename(version: &str) -> Result<String> {
    let arch = match env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "x64",
        _ => anyhow::bail!("当前架构不支持自动更新"),
    };
    let os = env::consts::OS;
    let suffix = if os == "linux" { "tar.gz" } else { "zip" };
    Ok(format!("vibe-desktop-v{version}-{os}-{arch}.{suffix}"))
}

fn parse(bytes: &[u8]) -> Result<Option<Release>> {
    let meta: Metadata = serde_json::from_slice(bytes).context(INVALID)?;
    let version = meta.tag_name.strip_prefix('v').context(INVALID)?;
    let target = Version::parse(version).context(INVALID)?;
    ensure!(
        !meta.draft && !meta.prerelease && target.pre.is_empty() && target.build.is_empty(),
        "仅支持稳定版更新"
    );
    if target <= Version::parse(VERSION)? {
        return Ok(None);
    }
    let digest = |name: &str| -> Result<String> {
        let mut matches = meta.assets.iter().filter(|a| a.name == name);
        let hash = matches
            .next()
            .and_then(|a| a.digest.as_ref())
            .and_then(|d| d.strip_prefix("sha256:"))
            .context(INVALID)?;
        ensure!(
            matches.next().is_none()
                && hash.len() == 64
                && hash.bytes().all(|b| b.is_ascii_hexdigit()),
            INVALID
        );
        Ok(hash.to_ascii_lowercase())
    };
    let name = filename(version)?;
    Ok(Some(Release {
        version: version.to_owned(),
        hash: digest(&name)?,
        name,
        sums_hash: digest(SUMS)?,
    }))
}

// API 不可重定向。发布附件只允许从 GitHub 跳转一次到其下载服务。
fn allowed_redirect(previous: &[Url], url: &Url) -> bool {
    matches!(previous, [prev] if prev.host_str() == Some("github.com"))
        && matches!(
            url.host_str(),
            Some("release-assets.githubusercontent.com" | "objects.githubusercontent.com")
        )
        && url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
}

async fn client(origin: &str) -> Result<Client> {
    let mut builder = Client::builder().no_proxy();
    if let Some(proxy) = super::host::route(origin).await? {
        builder = builder.proxy(reqwest::Proxy::https(format!("http://{proxy}"))?);
    }
    builder
        .user_agent(concat!("vibe-desktop/", env!("CARGO_PKG_VERSION")))
        .https_only(true)
        .referer(false)
        .connect_timeout(Duration::from_secs(10))
        .redirect(Policy::custom(|attempt| {
            if allowed_redirect(attempt.previous(), attempt.url()) {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
        .build()
        .context("无法初始化更新服务")
}

async fn fetch(client: &Client, url: String, limit: usize) -> Result<Vec<u8>> {
    let seconds = if limit == MAX_ARCHIVE { 180 } else { 25 };
    let mut response = client
        .get(url)
        .timeout(Duration::from_secs(seconds))
        .send()
        .await
        .context("无法连接 GitHub，请检查网络后重试")?;
    ensure!(
        response.status() == reqwest::StatusCode::OK,
        "无法获取 GitHub 发布文件（HTTP {}）",
        response.status().as_u16()
    );
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.context("下载中断，请重试")? {
        ensure!(bytes.len() + chunk.len() <= limit, "下载文件过大");
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

pub async fn check() -> Result<Option<Release>> {
    let api = format!("{API}/repos/{REPO}/releases/latest");
    parse(&fetch(&client(API).await?, api, 1024 * 1024).await?)
}

fn verify_hash(bytes: &[u8], expected: &str) -> Result<()> {
    ensure!(format!("{:x}", Sha256::digest(bytes)) == expected, CORRUPT);
    Ok(())
}

impl Release {
    fn verify_sums(&self, bytes: &[u8]) -> Result<()> {
        verify_hash(bytes, &self.sums_hash)?;
        let mut entries = std::str::from_utf8(bytes)
            .context(CORRUPT)?
            .lines()
            .filter_map(|line| line.split_once("  "))
            .filter(|(_, name)| *name == self.name);
        ensure!(
            entries.next().is_some_and(|(hash, _)| hash == self.hash) && entries.next().is_none(),
            CORRUPT
        );
        Ok(())
    }

    async fn download(&self) -> Result<Vec<u8>> {
        let client = client(DOWNLOAD).await?;
        let base = format!("{DOWNLOAD}/{REPO}/releases/download/v{}", self.version);
        self.verify_sums(&fetch(&client, format!("{base}/{SUMS}"), 64 * 1024).await?)?;
        let bytes = fetch(&client, format!("{base}/{}", self.name), MAX_ARCHIVE).await?;
        verify_hash(&bytes, &self.hash)?;
        Ok(bytes)
    }
}

#[cfg(target_os = "macos")]
const PACKAGE: &str = "Vibe Remote.app";
#[cfg(target_os = "macos")]
const BINARY: &str = "Vibe Remote.app/Contents/MacOS/Vibe Remote";
#[cfg(windows)]
const PACKAGE: &str = "Vibe Remote.exe";
#[cfg(target_os = "linux")]
const PACKAGE: &str = "Vibe Remote";
#[cfg(not(target_os = "macos"))]
const BINARY: &str = PACKAGE;

async fn run(command: &mut tokio::process::Command) -> Result<std::process::Output> {
    #[cfg(windows)]
    command.creation_flags(0x08000000); // CREATE_NO_WINDOW
    let result = tokio::time::timeout(Duration::from_secs(30), command.kill_on_drop(true).output())
        .await
        .context("运行超时")??;
    ensure!(result.status.success(), "命令执行失败");
    Ok(result)
}

async fn unpack(dir: &Path, bytes: &[u8], version: &str) -> Result<()> {
    use tokio::process::Command;
    let archive = "download";
    fs::write(dir.join(archive), bytes).context("无法保存安装包，请检查磁盘空间")?;
    #[cfg(windows)]
    let tar =
        Path::new(&env::var_os("SystemRoot").context("找不到系统目录")?).join("System32/tar.exe");
    #[cfg(unix)]
    let tar = "/usr/bin/tar";
    let mut extract = Command::new(tar);
    extract.current_dir(dir).env_remove("TAR_OPTIONS");
    #[cfg(target_os = "linux")]
    extract.arg("-xzf");
    #[cfg(not(target_os = "linux"))]
    extract.arg("-xf");
    run(extract.arg(archive).arg(PACKAGE))
        .await
        .context("无法解压安装包，请确认系统提供 tar")?;
    let binary = dir.join(BINARY);
    ensure!(
        binary.is_file() && binary.canonicalize()? == binary,
        CORRUPT
    );
    #[cfg(target_os = "macos")]
    run(Command::new("/usr/bin/codesign")
        .args([
            "--verify",
            "--deep",
            "--strict",
            "-R=identifier \"io.github.lengyuesky.vibe-remote\"",
        ])
        .arg(dir.join(PACKAGE)))
    .await
    .context("应用签名或标识不匹配")?;
    let probe = run(Command::new(binary).arg("--version"))
        .await
        .context("新版启动自检失败")?;
    ensure!(
        String::from_utf8_lossy(&probe.stdout).trim() == format!("vibe-desktop {version}"),
        "安装包版本不匹配"
    );
    Ok(())
}

#[cfg(unix)]
fn exchange(first: &Path, second: &Path) -> Result<()> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    renameat_with(CWD, first, CWD, second, RenameFlags::EXCHANGE)
        .context("无法交换应用，请检查安装目录的权限和文件系统")?;
    Ok(())
}

pub const RESTART: &str = "VIBE_DESKTOP_RESTART";
pub const RECONNECT: &str = "reconnect";

fn replace(root: &Path, stage: tempfile::TempDir, reconnect: bool) -> Result<Child> {
    let current = root.join(PACKAGE);
    let next = stage.path().join(PACKAGE);
    #[cfg(unix)]
    exchange(&current, &next)?;
    #[cfg(windows)]
    let backup = {
        // Windows 不允许直接覆盖正在运行的程序。保留副本直至新进程成功创建。
        let backup = stage.path().join("previous.exe");
        fs::copy(&current, &backup).context("无法备份当前程序")?;
        if let Err(error) = self_replace::self_replace(&next) {
            if !current.exists() && fs::rename(&backup, &current).is_err() {
                anyhow::bail!("请从 {} 恢复原程序", stage.keep().display());
            }
            return Err(error).context("无法替换当前程序，请检查安装目录权限");
        }
        backup
    };
    let error = match Command::new(root.join(BINARY))
        .env(RESTART, if reconnect { RECONNECT } else { "1" })
        .spawn()
    {
        Ok(child) => return Ok(child),
        Err(error) => error,
    };
    #[cfg(unix)]
    let rollback = exchange(&current, &next);
    #[cfg(windows)]
    let rollback = fs::rename(&backup, &current);
    if rollback.is_err() {
        anyhow::bail!("请从 {} 恢复原程序", stage.keep().display());
    }
    Err(error).context("新版无法启动，已恢复原程序")
}

fn package_root(exe: &Path) -> Result<&Path> {
    let root = exe
        .ancestors()
        .nth(Path::new(BINARY).components().count())
        .context(NOT_PACKAGED)?;
    ensure!(root.join(BINARY) == exe, NOT_PACKAGED);
    Ok(root)
}

fn current_root() -> Result<PathBuf> {
    Ok(package_root(&env::current_exe()?.canonicalize()?)?.to_owned())
}

pub fn packaged() -> bool {
    current_root().is_ok()
}

pub fn report(result: &Result<Option<Release>>) -> serde_json::Value {
    use serde_json::json;
    match result {
        Err(error) => json!({"error":error.to_string()}),
        Ok(None) => json!({"current":VERSION,"available":false}),
        Ok(Some(release)) => json!({
            "current":VERSION, "available":true, "version":release.version,
            "source":"GitHub 稳定版（桌面客户端）",
            "note":"校验后自动释放可续聊的空闲聊天进程，保留历史。等待任务和终端结束后安装，重启后自动重连。"
        }),
    }
}

pub struct Prepared {
    root: PathBuf,
    stage: tempfile::TempDir,
}

impl Prepared {
    /// 接入端退出后重新争用目录锁，防止其他接入端已接管数据目录。
    pub fn install(self, dir: &Path, reconnect: bool) -> Result<()> {
        let _guard =
            vibe_protocol::lock_dir(dir).context("无法锁定接入端目录，请停止其他接入端后重试")?;
        // 新版等待当前窗口锁释放，旧进程不能在这里等待新版退出。
        replace(&self.root, self.stage, reconnect).map(drop)
    }
}

/// 下载、解压和自检期间不动当前应用，也不需要中断连接。
pub async fn prepare(release: Release) -> Result<Prepared> {
    let root = current_root()?;
    // 在只读卷上直接提示手动更新，避免每次自动检查都下载整个应用。
    let stage = tempfile::tempdir_in(&root).context("当前安装目录不可写，请手动更新")?;
    // 忙碌时可能缓存了较早的检查结果。安装前再次确认版本和附件摘要。
    ensure!(
        check().await?.as_ref() == Some(&release),
        "发布版本已改变，请重新检查"
    );
    let bytes = release.download().await?;
    unpack(stage.path(), &bytes, &release.version).await?;
    Ok(Prepared { root, stage })
}

#[cfg(test)]
mod tests;
