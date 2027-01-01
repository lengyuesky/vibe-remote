use crate::store::Store;
use anyhow::{Context, Result, bail, ensure};
use argon2::password_hash::rand_core::{OsRng, RngCore};
use chacha20poly1305::{KeyInit, XChaCha20Poly1305, aead::Aead};
use constant_time_eq::constant_time_eq;
use rusqlite::Transaction;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};
use totp_rs::{Builder, Secret, Totp};
use vibe_protocol::{digest, now, save_private};
use zeroize::Zeroizing;

#[derive(Debug)]
pub struct TwoFactorRequired;

impl std::fmt::Display for TwoFactorRequired {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("请输入动态验证码或恢复码")
    }
}

impl std::error::Error for TwoFactorRequired {}

pub struct TwoFactor {
    key_file: PathBuf,
    pending: HashMap<String, Pending>,
}

struct Pending {
    account_id: String,
    replacing: bool,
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
            pending: HashMap::new(),
        }
    }
    pub fn expire(&mut self, ts: i64) {
        self.pending.retain(|_, p| p.expires > ts);
    }
    pub fn cancel(&mut self, login: &str) {
        self.pending.remove(login);
    }
    pub fn cancel_account(&mut self, account_id: &str) {
        self.pending.retain(|_, p| p.account_id != account_id);
    }

    fn start(
        &mut self,
        login: &str,
        account_id: &str,
        username: &str,
        origin: &str,
        replacing: bool,
    ) -> Result<Value> {
        let site = url::Url::parse(origin)?;
        let host = site.host_str().context("站点地址无效")?.replace(':', "-");
        // Distinguish independent sites on one host without putting ':' in the OTP label.
        let account = match site.port() {
            Some(port) => format!("{username}@{host} ({port})"),
            None => format!("{username}@{host}"),
        };
        let totp = Builder::new()
            .with_secret(random::<20>())
            .with_issuer(Some("Vibe Remote"))
            .with_account_name(account)
            .build()?;
        let expires = now() + 300_000;
        let response =
            json!({"secret":totp.secret().to_base32(),"uri":totp.to_url()?,"expires":expires});
        self.pending.insert(
            login.into(),
            Pending {
                account_id: account_id.into(),
                replacing,
                expires,
                totp,
            },
        );
        Ok(response)
    }

    fn cipher(&self, create: bool) -> Result<XChaCha20Poly1305> {
        if create && !self.key_file.try_exists()? {
            save_private(&self.key_file, &*Zeroizing::new(random::<32>()))?;
        }
        let key = Zeroizing::new(fs::read(&self.key_file)?);
        Ok(XChaCha20Poly1305::new_from_slice(&key)?)
    }

    fn enable(&self, tx: &Transaction, login: &str, account_id: &str, code: &str) -> Result<Value> {
        let pending = self
            .pending
            .get(login)
            .filter(|p| p.account_id == account_id && p.expires > now())
            .context("绑定已过期，请重新输入密码开始绑定")?;
        ensure!(is_totp(code), "请输入 6 位动态验证码");
        let last_step = pending
            .totp
            .check(code, now() as u64 / 1000)
            .context("动态验证码错误，请核对时间后再试")?;
        let nonce = random::<24>();
        // Recovery can recreate a lost key only if no other account still needs it.
        let can_create_key: bool = tx.query_row(
            "SELECT NOT EXISTS(SELECT 1 FROM users WHERE id<>? AND two_factor IS NOT NULL)",
            [account_id],
            |r| r.get(0),
        )?;
        let encrypted_secret = self
            .cipher(can_create_key)
            .context("无法保存双重验证密钥，请检查服务端数据目录")?
            .encrypt(&nonce.into(), pending.totp.secret().as_bytes())?;
        let codes: Vec<_> = (0..8).map(|_| recovery_code()).collect();
        let factor = Factor {
            nonce,
            encrypted_secret,
            last_step,
            recovery_hashes: codes.iter().map(|c| recovery_hash(c)).collect(),
        };
        let changed = tx.execute(
            "UPDATE users SET two_factor=? WHERE id=? AND (two_factor IS NOT NULL)=?",
            rusqlite::params![
                serde_json::to_string(&factor)?,
                account_id,
                pending.replacing
            ],
        )?;
        ensure!(changed == 1, "双重验证设置已更改，请重新开始绑定");
        Ok(json!({"recoveryCodes":codes}))
    }

    // A missing account must fail, only an explicit NULL means no second factor.
    pub fn verify(&self, tx: &Transaction, account_id: &str, code: &str) -> Result<bool> {
        let row: Option<String> = tx.query_row(
            "SELECT two_factor FROM users WHERE id=?",
            [account_id],
            |r| r.get(0),
        )?;
        let Some(row) = row else { return Ok(false) };
        let mut factor: Factor = serde_json::from_str(&row).context("双重验证配置异常")?;
        ensure!(!code.is_empty(), TwoFactorRequired);
        ensure!(code.len() <= 64, "验证码或恢复码过长");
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
            "UPDATE users SET two_factor=? WHERE id=?",
            [serde_json::to_string(&factor)?.as_str(), account_id],
        )?;
        Ok(true)
    }
}

impl Store {
    pub fn has_two_factor(&self, account_id: &str) -> Result<bool> {
        Ok(self.db.query_row(
            "SELECT two_factor IS NOT NULL FROM users WHERE id=?",
            [account_id],
            |r| r.get(0),
        )?)
    }

    pub fn configure_two_factor(
        &mut self,
        action: &str,
        login: &str,
        origin: &str,
        code: &str,
    ) -> Result<Value> {
        let user = self.user(login)?;
        let account_id = user.account_id.as_str();
        if action == "2fa-start" {
            ensure!(!self.has_two_factor(account_id)?, "双重验证已开启");
            return self
                .two_factor
                .start(login, account_id, &user.username, origin, false);
        }
        let tx = self.db.transaction()?;
        let response = match action {
            "2fa-replace-start" => {
                user.require_admin()?;
                ensure!(
                    self.two_factor.verify(&tx, account_id, code)?,
                    "双重验证未开启"
                );
                // Consume the old code now, keeping the current authenticator active
                // until this login confirms the new one in 2fa-enable.
                tx.commit()?;
                return self
                    .two_factor
                    .start(login, account_id, &user.username, origin, true);
            }
            "2fa-enable" => {
                let result = self.two_factor.enable(&tx, login, account_id, code)?;
                if user.admin_account && !user.admin {
                    crate::store::activate_admin(&tx, &user.id, login)?;
                }
                result
            }
            "2fa-disable" => {
                ensure!(!user.admin_account, "管理员必须使用双重验证，请更换验证器");
                ensure!(
                    self.two_factor.verify(&tx, account_id, code)?,
                    "双重验证未开启"
                );
                tx.execute("UPDATE users SET two_factor=NULL WHERE id=?", [account_id])?;
                json!({"ok":true})
            }
            _ => bail!("未知的双重验证操作"),
        };
        tx.execute(
            "DELETE FROM logins WHERE hash != ? AND browser IN (SELECT id FROM devices WHERE user_id=?)",
            [login, account_id],
        )?;
        tx.commit()?;
        self.two_factor.cancel_account(account_id);
        self.close_invalid();
        self.changed();
        Ok(response)
    }
}
