//! Both programs consume the same operator-pinned signed release feed.
use crate::{VERSION, check_url, digest, save_private, verify};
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
    program: &'static str,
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

impl Updater {
    pub fn new(dir: &Path, program: &'static str, options: UpdateOptions) -> Result<Self> {
        if let Some(url) = &options.update_url {
            check_url(url)?;
        }
        let source = Self(Arc::new(Source {
            options,
            program,
            dir: dir.into(),
            docker: std::env::var("VIBE_DOCKER").as_deref() == Ok("1"),
            client: reqwest::Client::builder()
                .timeout(Duration::from_secs(180))
                .redirect(reqwest::redirect::Policy::none())
                .build()?,
            installing: Mutex::new(()),
            restarting: AtomicBool::new(false),
        }));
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

    pub fn restarting(&self) -> bool {
        self.0.restarting.load(Ordering::Acquire)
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
        let mut report = json!({"current":VERSION,"available":false,"docker":s.docker});
        if s.docker {
            report["command"] = json!("docker compose up -d --pull always");
        }
        let (Some(url), Some(key)) = (&s.options.update_url, &s.options.update_public_key) else {
            ensure!(op != "install", "尚未配置签名发布源");
            report["note"] =
                json!("尚未配置签名发布源，可在本机设置 --update-url 和 --update-public-key");
            return Ok(report);
        };
        report["auto"] = json!(flag.exists());
        report["source"] = json!(url.as_str());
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
        let available = semver::Version::parse(&r.version)? > semver::Version::parse(VERSION)?;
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
