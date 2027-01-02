//! Both programs consume the same operator-pinned signed release feed.
use crate::{check_url, digest, save_private, verify};
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::sync::Mutex;

pub const DEFAULT_GITHUB_REPO: &str = "lengyuesky/vibe-remote";
const DEFAULT_GITHUB_API: &str =
    "https://api.github.com/repos/lengyuesky/vibe-remote/releases";
const DEFAULT_GITHUB_SOURCE: &str = "https://github.com/lengyuesky/vibe-remote/releases";

#[derive(clap::Args, Default)]
pub struct UpdateOptions {
    /// 此平台对应的签名清单地址
    #[arg(long, env = "VIBE_UPDATE_URL", requires = "update_public_key")]
    update_url: Option<url::Url>,
    /// 本机固定的 P-256 发布公钥，未压缩 SEC1，Base64URL 无填充
    #[arg(long, env = "VIBE_UPDATE_PUBLIC_KEY", requires = "update_url")]
    update_public_key: Option<String>,
}

#[derive(Clone)]
pub struct Updater(Arc<Source>);
struct Source {
    client: reqwest::Client,
    options: UpdateOptions,
    github_api: url::Url,
    program: &'static str,
    current: &'static str,
    dir: PathBuf,
    docker: bool,
    installing: Mutex<()>,
    restarting: AtomicBool,
}
#[derive(Deserialize)]
struct Release {
    program: String,
    os: String,
    arch: String,
    version: String,
    url: String,
    sha256: String,
    signature: String,
}

#[derive(Deserialize)]
struct GithubRelease {
    tag_name: String,
    draft: bool,
    prerelease: bool,
}

impl Updater {
    pub fn new(
        dir: &Path,
        program: &'static str,
        current: &'static str,
        options: UpdateOptions,
    ) -> Result<Self> {
        let github_api = url::Url::parse(DEFAULT_GITHUB_API)?;
        let source = Self::build(dir, program, current, options, github_api)?;
        let worker = source.clone();
        tokio::spawn(async move {
            loop {
                if worker.0.dir.join("auto-check").exists() {
                    match worker.request("check", &Value::Null).await {
                        Ok(v) if v["available"] == true => {
                            tracing::info!(version=?v["version"],"有新版本可供安装")
                        }
                        Err(_) => tracing::warn!("版本检查失败"),
                        _ => {}
                    }
                }
                tokio::time::sleep(Duration::from_secs(86400)).await;
            }
        });
        Ok(source)
    }

    fn build(
        dir: &Path,
        program: &'static str,
        current: &'static str,
        options: UpdateOptions,
        github_api: url::Url,
    ) -> Result<Self> {
        if let Some(url) = &options.update_url {
            check_url(url)?;
        }
        check_url(&github_api)?;
        Ok(Self(Arc::new(Source {
            options,
            github_api,
            program,
            current,
            dir: dir.into(),
            docker: std::env::var("VIBE_DOCKER").as_deref() == Ok("1"),
            client: reqwest::Client::builder()
                .user_agent(format!("vibe-remote/{current}"))
                .connect_timeout(Duration::from_secs(10))
                .timeout(Duration::from_secs(180))
                .redirect(reqwest::redirect::Policy::none())
                .build()?,
            installing: Mutex::new(()),
            restarting: AtomicBool::new(false),
        })))
    }

    pub fn restarting(&self) -> bool {
        self.0.restarting.load(Ordering::Acquire)
    }

    pub fn status(&self) -> Value {
        let s = &self.0;
        let mut report = json!({
            "current": s.current,
            "available": false,
            "docker": s.docker,
            "auto": s.dir.join("auto-check").exists(),
        });
        if s.docker {
            report["command"] = json!("docker compose up -d --pull always");
        }
        if let Some(url) = &s.options.update_url {
            report["source"] = json!(url.as_str());
            report["installable"] = json!(!s.docker);
        } else if s.program == "vibe-server" {
            report["source"] = json!(DEFAULT_GITHUB_SOURCE);
            report["installable"] = json!(false);
        }
        report
    }

    async fn fetch(&self, url: &url::Url, limit: usize) -> Result<Vec<u8>> {
        check_url(url)?;
        let mut resp = self
            .0
            .client
            .get(url.clone())
            .send()
            .await?
            .error_for_status()?;
        let mut bytes = Vec::new();
        while let Some(chunk) = resp.chunk().await? {
            ensure!(bytes.len() + chunk.len() <= limit, "下载内容过大");
            bytes.extend_from_slice(&chunk);
        }
        Ok(bytes)
    }

    async fn check_github(&self) -> Result<semver::Version> {
        let url = &self.0.github_api;
        check_url(url)?;
        let mut resp = self
            .0
            .client
            .get(url.clone())
            .header(reqwest::header::ACCEPT, "application/vnd.github+json")
            .timeout(Duration::from_secs(25))
            .send()
            .await
            .context("无法连接 GitHub 发布源，请检查网络后重试")?
            .error_for_status()
            .context("无法获取 GitHub 发布信息")?;
        let mut bytes = Vec::new();
        while let Some(chunk) = resp.chunk().await? {
            ensure!(bytes.len() + chunk.len() <= 1024 * 1024, "发布信息过大");
            bytes.extend_from_slice(&chunk);
        }
        let releases: Vec<GithubRelease> =
            if let Ok(list) = serde_json::from_slice::<Vec<GithubRelease>>(&bytes) {
                list
            } else {
                vec![serde_json::from_slice(&bytes).context("GitHub 发布信息格式异常")?]
            };
        let legacy_coupled_cutoff = semver::Version::new(0, 4, 9);
        let target = releases
            .into_iter()
            .filter(|meta| !meta.draft && !meta.prerelease)
            .filter_map(|meta| {
                // 从 v0.4.10 起，server-v* 专用于服务端独立发版，v* 专用于接入端与桌面版独立发版。
                let (raw, is_server_tag) = if let Some(v) = meta.tag_name.strip_prefix("server-v") {
                    (v, true)
                } else if let Some(v) = meta.tag_name.strip_prefix('v') {
                    (v, false)
                } else {
                    return None;
                };
                let parsed = semver::Version::parse(raw).ok()?;
                if !parsed.pre.is_empty() || !parsed.build.is_empty() {
                    return None;
                }
                (is_server_tag || parsed <= legacy_coupled_cutoff).then_some(parsed)
            })
            .max()
            .context("未找到可用的稳定版服务端发布")?;
        Ok(target)
    }

    pub async fn request(&self, op: &str, input: &Value) -> Result<Value> {
        let s = &self.0;
        ensure!(!self.restarting(), "正在重启，请稍后再试");
        let flag = s.dir.join("auto-check");
        ensure!(matches!(op, "check" | "auto" | "install"), "未知更新操作");
        if op == "auto" {
            if input["enabled"] == true {
                save_private(&flag, b"1")?;
            } else if flag.exists() {
                std::fs::remove_file(&flag)?;
            }
        }
        let mut report = json!({"current":s.current,"available":false,"docker":s.docker});
        if s.docker {
            report["command"] = json!("docker compose up -d --pull always");
        }
        let (Some(url), Some(key)) = (&s.options.update_url, &s.options.update_public_key) else {
            if s.program == "vibe-server" {
                ensure!(
                    op != "install",
                    "当前使用默认 GitHub 发布源且未配置签名公钥，无法在线自动安装；请按发布页说明更新或配置 --update-url 和 --update-public-key"
                );
                report["auto"] = json!(flag.exists());
                report["source"] = json!(DEFAULT_GITHUB_SOURCE);
                report["installable"] = json!(false);
                let target = self.check_github().await?;
                let available = target > semver::Version::parse(s.current)?;
                report["version"] = json!(target.to_string());
                report["available"] = json!(available);
                if available && !s.docker {
                    report["note"] = json!(
                        "发现新版稳定发布。请前往 GitHub Release 更新，或在部署时配置 --update-url 和 --update-public-key 启用在线签名安装。"
                    );
                }
                return Ok(report);
            }
            ensure!(op != "install", "尚未配置签名发布源");
            report["note"] =
                json!("尚未配置签名发布源，可在本机设置 --update-url 和 --update-public-key");
            return Ok(report);
        };
        report["auto"] = json!(flag.exists());
        report["source"] = json!(url.as_str());
        report["installable"] = json!(!s.docker);
        let r: Release = serde_json::from_slice(&self.fetch(url, 64 * 1024).await?)?;
        ensure!(
            r.program == s.program
                && r.os == std::env::consts::OS
                && r.arch == std::env::consts::ARCH,
            "发布目标与本机不符"
        );
        let data = format!(
            "vibe-release-v1|{}|{}|{}|{}|{}|{}",
            r.program, r.os, r.arch, r.version, r.url, r.sha256
        );
        verify(key, data.as_bytes(), &r.signature)?;
        let available = semver::Version::parse(&r.version)? > semver::Version::parse(s.current)?;
        report["version"] = json!(r.version);
        report["available"] = json!(available);
        if op != "install" {
            return Ok(report);
        }
        ensure!(
            available && !s.docker && input["version"] == r.version,
            "目标版本已变化，请重新检查"
        );
        let _busy = s.installing.try_lock().context("正在更新")?;
        ensure!(!self.restarting(), "正在重启，请稍后再试");
        let download = self
            .fetch(&url::Url::parse(&r.url)?, 256 * 1024 * 1024)
            .await?;
        ensure!(digest(&download) == r.sha256, "安装包完整性校验失败");
        let temp = tempfile::tempdir_in(&s.dir)?;
        let path = temp
            .path()
            .join(format!("{}{}", r.program, std::env::consts::EXE_SUFFIX));
        save_private(&path, &download)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700))?;
        }
        let probe = tokio::time::timeout(
            Duration::from_secs(15),
            tokio::process::Command::new(&path)
                .arg("--version")
                .kill_on_drop(true)
                .output(),
        )
        .await??;
        if !probe.status.success()
            || String::from_utf8_lossy(&probe.stdout).trim()
                != format!("{} {}", s.program, r.version)
        {
            bail!("版本自检失败");
        }
        let original = std::env::current_exe()?;
        let mut restart = Command::new(&original);
        if s.program == "vibe-client" {
            // 'connect' is a one-use binding. Restarts always load the resulting profile.
            restart
                .arg("--data-dir")
                .arg(&s.dir)
                .arg("--update-url")
                .arg(url.as_str())
                .arg("--update-public-key")
                .arg(key)
                .arg("run");
        } else {
            restart.args(std::env::args_os().skip(1));
        }
        let nonce = crate::id();
        restart.env("VIBE_RESTART", &nonce);
        s.restarting.store(true, Ordering::Release);
        let dir = s.dir.clone();
        let program = s.program;
        let install = tokio::task::spawn_blocking(move || -> Result<()> {
            let _temp = temp;
            backup(&dir, program, &original)?;
            save_private(&dir.join("pending-update"), nonce.as_bytes())?;
            self_replace::self_replace(path)?;
            Ok(())
        })
        .await
        .map_err(anyhow::Error::from)
        .and_then(|v| v);
        if let Err(err) = install {
            s.restarting.store(false, Ordering::Release);
            let _ = fs::remove_file(s.dir.join("pending-update"));
            return Err(err);
        }
        let source = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(1500)).await;
            let err = launch(restart);
            tracing::error!("新版本启动失败，恢复原程序 · {err}");
            let s = &source.0;
            if self_replace::self_replace(previous(&s.dir, s.program)).is_ok() {
                let _ = fs::remove_file(s.dir.join("pending-update"));
            } else {
                tracing::error!("请从数据目录的 previous 备份恢复程序");
            }
            s.restarting.store(false, Ordering::Release);
        });
        Ok(report)
    }
}

fn launch(mut restart: Command) -> std::io::Error {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        restart.exec()
    }
    #[cfg(not(unix))]
    match restart.spawn() {
        Ok(_) => std::process::exit(0),
        Err(err) => err,
    }
}

fn previous(dir: &Path, program: &str) -> PathBuf {
    dir.join("previous")
        .join(format!("{program}{}", std::env::consts::EXE_SUFFIX))
}

fn databases(program: &str) -> &'static [&'static str] {
    match program {
        "vibe-server" => &["server.sqlite3"],
        "vibe-client" => &["agents.sqlite3", "workspace.sqlite3", "host.sqlite3"],
        _ => unreachable!(),
    }
}

fn backup(dir: &Path, program: &str, original: &Path) -> Result<()> {
    let stage = tempfile::tempdir_in(dir)?;
    let snapshot = stage.path().join("previous");
    fs::create_dir(&snapshot)?;
    fs::copy(original, previous(stage.path(), program))?;
    for file in databases(program) {
        let db = rusqlite::Connection::open_with_flags(
            dir.join(file),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        let target = snapshot.join(file);
        db.execute("VACUUM INTO ?1", [target.to_str().context("备份路径无效")?])?;
    }
    let backup = dir.join("previous");
    let old = stage.path().join("old");
    if backup.exists() {
        ensure!(
            previous(dir, program).is_file() && !backup.is_symlink(),
            "备份位置已被其他文件占用"
        );
        fs::rename(&backup, &old)?;
    }
    if let Err(err) = fs::rename(snapshot, &backup) {
        if old.exists() {
            fs::rename(old, &backup)?;
        }
        return Err(err.into());
    }
    Ok(())
}

/// Only the replacement process may finish or roll back the pending update.
fn pending(dir: &Path) -> bool {
    let Ok(nonce) = std::env::var("VIBE_RESTART") else {
        return false;
    };
    fs::read_to_string(dir.join("pending-update")).is_ok_and(|id| id == nonce)
}

pub fn ready(dir: &Path) -> Result<()> {
    if pending(dir) {
        fs::remove_file(dir.join("pending-update"))?;
        tracing::info!("新版本已启动");
    }
    Ok(())
}

/// Called after dropping database connections, while still holding the directory lock.
pub fn rollback_on_error(dir: &Path, program: &str) -> Result<()> {
    if !pending(dir) {
        return Ok(());
    }
    tracing::error!("新版本初始化失败，正在恢复本机数据库和程序");
    let backup = dir.join("previous");
    let failed = backup.join("failed");
    fs::create_dir(&failed)?;
    for file in databases(program) {
        for suffix in ["", "-shm", "-wal", "-journal"] {
            let name = format!("{file}{suffix}");
            if dir.join(&name).exists() {
                fs::rename(dir.join(&name), failed.join(&name))?;
            }
        }
        fs::copy(backup.join(file), dir.join(file))?;
    }
    let original = std::env::current_exe()?;
    self_replace::self_replace(previous(dir, program))?;
    fs::remove_file(dir.join("pending-update"))?;
    let mut restart = Command::new(original);
    restart.args(std::env::args_os().skip(1));
    Err(launch(restart).into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    async fn serve_once(body: String) -> Result<url::Url> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        tokio::spawn(async move {
            if let Ok((mut stream, _)) = listener.accept().await {
                let mut buf = [0u8; 2048];
                let _ = stream.read(&mut buf).await;
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(response.as_bytes()).await;
            }
        });
        Ok(url::Url::parse(&format!(
            "http://127.0.0.1:{}/repos/{DEFAULT_GITHUB_REPO}/releases/latest",
            addr.port()
        ))?)
    }

    #[tokio::test]
    async fn server_defaults_to_github_project_release_feed() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let api = serve_once(
            json!([
                {"tag_name":"v9.9.10","draft":false,"prerelease":false},
                {"tag_name":"v0.4.9","draft":false,"prerelease":false},
                {"tag_name":"server-v9.9.9","draft":false,"prerelease":false},
                {"tag_name":"server-v9.9.11-rc.1","draft":false,"prerelease":true}
            ])
            .to_string(),
        )
        .await?;
        let updater = Updater::build(
            dir.path(),
            "vibe-server",
            "0.4.7",
            UpdateOptions::default(),
            api,
        )?;
        assert_eq!(updater.status()["current"], "0.4.7");
        assert_eq!(updater.status()["source"], DEFAULT_GITHUB_SOURCE);
        assert_eq!(updater.status()["installable"], false);

        let report = updater.request("check", &Value::Null).await?;
        assert_eq!(report["available"], true);
        assert_eq!(report["version"], "9.9.9");
        assert_eq!(report["source"], DEFAULT_GITHUB_SOURCE);
        assert_eq!(report["installable"], false);
        assert!(
            updater
                .request("install", &json!({"version":"9.9.9"}))
                .await
                .is_err()
        );

        let current_api = serve_once(
            json!({"tag_name":"server-v0.4.8","draft":false,"prerelease":false}).to_string(),
        )
        .await?;
        let current = Updater::build(
            dir.path(),
            "vibe-server",
            "0.4.8",
            UpdateOptions::default(),
            current_api,
        )?;
        let report = current.request("check", &Value::Null).await?;
        assert_eq!(report["available"], false);
        assert_eq!(report["version"], "0.4.8");

        let pre_api = serve_once(
            json!({"tag_name":"v9.9.9-rc.1","draft":false,"prerelease":true}).to_string(),
        )
        .await?;
        let prerelease = Updater::build(
            dir.path(),
            "vibe-server",
            "0.4.8",
            UpdateOptions::default(),
            pre_api,
        )?;
        assert!(prerelease.request("check", &Value::Null).await.is_err());

        let cli = Updater::build(
            dir.path(),
            "vibe-client",
            crate::VERSION,
            UpdateOptions::default(),
            url::Url::parse(DEFAULT_GITHUB_API)?,
        )?;
        let cli_report = cli.request("check", &Value::Null).await?;
        assert_eq!(cli_report["available"], false);
        assert!(
            cli_report["note"]
                .as_str()
                .unwrap_or_default()
                .contains("尚未配置签名发布源")
        );
        Ok(())
    }
}
