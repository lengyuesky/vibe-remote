use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use p256::ecdsa::{Signature, VerifyingKey, signature::Verifier};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

pub mod update;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const MIN_PROTOCOL: u32 = 2;
pub const PROTOCOL: u32 = 2;
pub const MAX_FRAME: usize = 6 * 1024 * 1024;
pub const B64: base64::engine::GeneralPurpose = URL_SAFE_NO_PAD;

pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}
pub fn id() -> String {
    Uuid::new_v4().simple().to_string()
}
pub fn token() -> String {
    format!("{}{}", id(), id())
}
pub fn digest(data: impl AsRef<[u8]>) -> String {
    B64.encode(Sha256::digest(data))
}
pub fn fingerprint(public: &str) -> String {
    let bytes = Sha256::digest(public.as_bytes());
    bytes[..8]
        .chunks(2)
        .map(|v| format!("{:02X}{:02X}", v[0], v[1]))
        .collect::<Vec<_>>()
        .join("-")
}
pub fn verify(public: &str, bytes: &[u8], signature: &str) -> Result<()> {
    let vk = VerifyingKey::from_sec1_bytes(&B64.decode(public)?).context("公钥格式错误")?;
    let sig = Signature::from_slice(&B64.decode(signature)?).context("签名格式错误")?;
    vk.verify(bytes, &sig).context("签名校验失败")
}

pub fn private_dir(dir: Option<PathBuf>, program: &str) -> Result<PathBuf> {
    let dir = match dir {
        Some(d) => d,
        None => directories::BaseDirs::new()
            .context("找不到用户目录")?
            .data_local_dir()
            .join("vibe-remote")
            .join(program),
    };
    if !dir.exists() {
        fs::create_dir_all(&dir)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))?;
        }
    }
    Ok(dir.canonicalize()?)
}
pub fn lock_dir(dir: &Path) -> Result<fs::File> {
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("run.lock"))?;
    #[cfg(windows)]
    if std::env::var_os("VIBE_RESTART").is_some() {
        // The parent has just spawned us and may still hold the file handle.
        for _ in 0..50 {
            if fs2::FileExt::try_lock_exclusive(&file).is_ok() {
                return Ok(file);
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
    fs2::FileExt::try_lock_exclusive(&file).context("此数据目录已有进程运行")?;
    Ok(file)
}
pub fn save_private(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    let mut file = tempfile::NamedTempFile::new_in(path.parent().context("缺少数据目录")?)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    file.persist(path)?;
    Ok(())
}
pub fn db(path: &Path) -> Result<rusqlite::Connection> {
    let db = rusqlite::Connection::open(path)?;
    db.busy_timeout(std::time::Duration::from_secs(5))?;
    db.execute_batch("PRAGMA foreign_keys=ON; PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;")?;
    Ok(db)
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct Grant {
    pub browser: String,
    pub key: String,
    pub signer: String,
    pub expires: i64,
    pub signature: String,
}
impl Grant {
    pub fn valid(&self) -> bool {
        self.expires == 0 || self.expires > now()
    }
    pub fn payload(&self, host: &str, host_key: &str) -> String {
        format!(
            "vibe-grant-v1|{}|{}|{}|{}|{}|{}",
            host, host_key, self.browser, self.key, self.signer, self.expires
        )
    }
    pub fn verify(&self, issuer: &str, host: &str, host_key: &str) -> Result<()> {
        ensure!(self.valid(), "授权已过期");
        verify(
            issuer,
            self.payload(host, host_key).as_bytes(),
            &self.signature,
        )
    }
}
#[derive(Deserialize, Serialize)]
pub struct Enrollment {
    pub id: String,
    pub authority: String,
    pub token: String,
}

/// The site attests to the current role. A member additionally needs a
/// browser signature over the specific host, device identities and expiry.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct AccessGrant {
    pub grant: Grant,
    pub admin: bool,
    pub issuer: String,
}

pub fn access_payload(
    host: &str,
    host_key: &str,
    challenge: &str,
    grants: &[AccessGrant],
) -> Result<Vec<u8>> {
    Ok(serde_json::to_vec(&(
        "vibe-access-v1",
        host,
        host_key,
        challenge,
        grants,
    ))?)
}

/// Only routing data is sent in the clear inside TLS. Each frame contains a
/// Noise handshake or an authenticated transport message.
#[derive(Deserialize, Serialize, Clone)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Wire {
    Welcome {
        peer: String,
        protocol: u32,
    },
    Sync {
        grants: Vec<AccessGrant>,
        authority: String,
        signature: String,
    },
    Changed,
    Frame {
        host: String,
        peer: String,
        data: String,
        #[serde(default)]
        hello: bool,
    },
    Leave {
        peer: String,
    },
    Lost {
        host: String,
    },
    Notify {
        kind: String,
    },
    Ping,
    Pong,
}

#[derive(Deserialize, Serialize, Debug)]
pub struct Command {
    pub id: String,
    pub method: String,
    #[serde(default)]
    pub params: serde_json::Value,
}

pub fn negotiate(min: u32, max: u32) -> Result<u32> {
    ensure!(min <= max, "对端协议范围无效");
    let selected = max.min(PROTOCOL);
    if min.max(MIN_PROTOCOL) > selected {
        let target = if min > PROTOCOL {
            "服务端"
        } else {
            "接入端或网页"
        };
        anyhow::bail!(
            "服务端 {VERSION} 协议 {MIN_PROTOCOL}–{PROTOCOL}，对端 {min}–{max}，请升级{target}"
        );
    }
    Ok(selected)
}

pub fn check_url(url: &url::Url) -> Result<()> {
    let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    ensure!(
        url.scheme() == "https" || (url.scheme() == "http" && local),
        "请使用 HTTPS 地址。本机开发可用 http://127.0.0.1"
    );
    ensure!(
        url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none(),
        "请填写独立站点地址"
    );
    Ok(())
}
