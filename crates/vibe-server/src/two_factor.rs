use crate::store::Store;
use anyhow::{Context, Result, bail, ensure};
use argon2::password_hash::rand_core::{OsRng, RngCore};
use chacha20poly1305::{KeyInit, XChaCha20Poly1305, aead::Aead};
use constant_time_eq::constant_time_eq;
use rusqlite::{OptionalExtension, Transaction};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
};
use totp_rs::{Builder, Secret, Totp};
use vibe_protocol::{digest, now, save_private};
use zeroize::Zeroizing;

pub struct TwoFactor {
    key_file: PathBuf,
    pending: Option<Pending>,
}

struct Pending {
    login: String,
    expires: i64,
    totp: Totp,
}

#[derive(Serialize, Deserialize)]
struct Factor {
    nonce: [u8; 24],
    encrypted_secret: Vec<u8>,
    last_step: u64,
    recovery_hashes: Vec<String>,
}

fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    OsRng.fill_bytes(&mut bytes);
    bytes
}

fn recovery_code() -> String {
    // 120 independent random bits, displayed in groups of four for manual entry.
    let raw = Secret::from(random::<15>()).to_base32();
    (0..24)
        .step_by(4)
        .map(|i| &raw[i..i + 4])
        .collect::<Vec<_>>()
        .join("-")
}

fn recovery_hash(code: &str) -> String {
    digest(code.replace(['-', ' '], "").to_ascii_uppercase())
}

fn is_totp(code: &str) -> bool {
    code.len() == 6 && code.bytes().all(|c| c.is_ascii_digit())
}

impl TwoFactor {
    pub fn new(dir: &Path) -> Self {
        Self {
            key_file: dir.join("two-factor.key"),
            pending: None,
        }
    }
    pub fn expire(&mut self, ts: i64) {
        if self.pending.as_ref().is_some_and(|p| p.expires <= ts) {
            self.pending = None;
        }
    }
    pub fn cancel(&mut self, login: &str) {
        if self.pending.as_ref().is_some_and(|p| p.login == login) {
            self.pending = None;
        }
    }

    fn start(&mut self, login: &str, origin: &str) -> Result<Value> {
        let site = url::Url::parse(origin)?;
        let host = site.host_str().context("站点地址无效")?.replace(':', "-");
        // Distinguish independent sites on one host without putting ':' in the OTP label.
        let account = match site.port() {
            Some(port) => format!("admin@{host} ({port})"),
            None => format!("admin@{host}"),
        };
        let totp = Builder::new()
            .with_secret(random::<20>())
            .with_issuer(Some("Vibe Remote"))
            .with_account_name(account)
            .build()?;
        let expires = now() + 300_000;
        let response =
            json!({"secret":totp.secret().to_base32(),"uri":totp.to_url()?,"expires":expires});
        self.pending = Some(Pending {
            login: login.into(),
            expires,
            totp,
        });
        Ok(response)
    }

    fn cipher(&self, create: bool) -> Result<XChaCha20Poly1305> {
        if create && !self.key_file.try_exists()? {
            save_private(&self.key_file, &*Zeroizing::new(random::<32>()))?;
        }
        let key = Zeroizing::new(fs::read(&self.key_file)?);
        Ok(XChaCha20Poly1305::new_from_slice(&key)?)
    }

    fn enable(&self, tx: &Transaction, login: &str, code: &str) -> Result<Value> {
        let pending = self
            .pending
            .as_ref()
            .filter(|p| p.login == login && p.expires > now())
            .context("绑定已过期，请重新输入密码开始绑定")?;
        ensure!(is_totp(code), "请输入 6 位动态验证码");
        let last_step = pending
            .totp
            .check(code, now() as u64 / 1000)
            .context("动态验证码错误，请核对时间后再试")?;
        let nonce = random::<24>();
        let encrypted_secret = self
            .cipher(true)
            .context("无法保存双重验证密钥，请检查服务端数据目录")?
            .encrypt(&nonce.into(), pending.totp.secret().as_bytes())?;
        let codes: Vec<_> = (0..8).map(|_| recovery_code()).collect();
        let factor = Factor {
            nonce,
            encrypted_secret,
            last_step,
            recovery_hashes: codes.iter().map(|c| recovery_hash(c)).collect(),
        };
        tx.execute(
            "INSERT INTO settings VALUES('two_factor',?)",
            [serde_json::to_string(&factor)?],
        )?;
        Ok(json!({"recoveryCodes":codes}))
    }

    // Return false only when the site has never enabled 2FA or explicitly disabled it.
    pub fn verify(&self, tx: &Transaction, code: &str) -> Result<bool> {
        let row: Option<String> = tx
            .query_row(
                "SELECT value FROM settings WHERE name='two_factor'",
                [],
                |r| r.get(0),
            )
            .optional()?;
        let Some(row) = row else { return Ok(false) };
        let mut factor: Factor = serde_json::from_str(&row).context("双重验证配置异常")?;
        ensure!(
            !code.is_empty() && code.len() <= 64,
            "请输入动态验证码或恢复码"
        );
        if is_totp(code) {
            let secret = self
                .cipher(false)
                .and_then(|cipher| {
                    Ok(cipher.decrypt(&factor.nonce.into(), factor.encrypted_secret.as_slice())?)
                })
                .context("双重验证密钥不可用，请使用恢复码")?;
            let totp = Builder::new().with_secret(secret).build()?;
            let step = totp
                .check(code, now() as u64 / 1000)
                .context("动态验证码错误或已过期")?;
            ensure!(step > factor.last_step, "验证码已使用，请等待下一个验证码");
            factor.last_step = step;
        } else {
            let hash = recovery_hash(code);
            let position = factor
                .recovery_hashes
                .iter()
                .position(|h| constant_time_eq(h.as_bytes(), hash.as_bytes()))
                .context("恢复码无效或已使用")?;
            factor.recovery_hashes.swap_remove(position);
        }
        tx.execute(
            "UPDATE settings SET value=? WHERE name='two_factor'",
            [serde_json::to_string(&factor)?],
        )?;
        Ok(true)
    }
}

impl Store {
    pub fn configure_two_factor(
        &mut self,
        action: &str,
        login: &str,
        origin: &str,
        code: &str,
    ) -> Result<Value> {
        if action != "2fa-disable" {
            ensure!(self.setting("two_factor")?.is_none(), "双重验证已开启");
        }
        if action == "2fa-start" {
            return self.two_factor.start(login, origin);
        }
        let tx = self.db.transaction()?;
        let response = match action {
            "2fa-enable" => self.two_factor.enable(&tx, login, code)?,
            "2fa-disable" => {
                ensure!(self.two_factor.verify(&tx, code)?, "双重验证未开启");
                tx.execute("DELETE FROM settings WHERE name='two_factor'", [])?;
                json!({"ok":true})
            }
            _ => bail!("未知的双重验证操作"),
        };
        tx.execute("DELETE FROM logins WHERE hash != ?", [login])?;
        tx.commit()?;
        self.two_factor.pending = None;
        self.close_invalid();
        self.changed();
        Ok(response)
    }
}
