use crate::{relay::Peer, two_factor::TwoFactor};
use anyhow::{Context, Result, ensure};
use base64::Engine;
use p256::ecdsa::{Signature, SigningKey, signature::Signer};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, VecDeque},
    path::{Path, PathBuf},
};
use vibe_protocol::{
    AccessGrant, B64, Grant, Wire, access_payload, db, digest, fingerprint, now,
    save_private, token,
};
use zeroize::Zeroizing;

mod schema;
mod settings;
pub use settings::Policy;

pub struct Store {
    pub db: Connection,
    dir: PathBuf,
    pub policy: Policy,
    pub peers: HashMap<String, Peer>,
    pub challenges: HashMap<String, i64>,
    pub local_approvals: HashMap<(String, String), LocalApproval>,
    pub two_factor: TwoFactor,
    signing: SigningKey,
    pub authority: String,
    attempts: HashMap<String, VecDeque<i64>>,
}

// The CLI persists the exact expiry it saw before confirming the fingerprint.
pub struct LocalApproval {
    pub expires: i64,
    pub confirm_by: i64,
    pub auth_version: i64,
}

#[derive(Clone)]
pub struct User {
    // Grants and relay peers still belong to a browser, not to every login of its account.
    pub id: String,
    pub account_id: String,
    login_expires: i64,
    pub username: String,
    pub admin_account: bool,
    pub admin: bool,
    pub trusted: bool,
}
impl User {
    pub fn require_admin(&self) -> Result<()> {
        ensure!(self.admin, "需要通过双重验证的管理员账号");
        Ok(())
    }
}

/// Never promote a password-only session on another browser of the same account.
pub fn activate_admin(tx: &Transaction, browser: &str, login: &str) -> Result<()> {
    let updated = tx.execute(
        "UPDATE devices SET trusted=1,expires=0 WHERE id=? AND kind='browser'
         AND user_id IN (SELECT id FROM users WHERE admin=1 AND two_factor IS NOT NULL)",
        [browser],
    )?;
    ensure!(updated == 1, "管理员尚未完成双重验证");
    let updated = tx.execute(
        "UPDATE logins SET verified=1 WHERE hash=? AND browser=? AND expires>?",
        params![login, browser, now()],
    )?;
    ensure!(updated == 1, "请重新登录");
    Ok(())
}

fn site_identity(db: &Connection, dir: &Path) -> Result<(SigningKey, String)> {
    let path = dir.join("site-signing.key");
    let expected: Option<String> = db
        .query_row(
            "SELECT value FROM settings WHERE name='authority'",
            [],
            |row| row.get(0),
        )
        .optional()?;
    let signing = if path.try_exists()? {
        SigningKey::from_slice(&Zeroizing::new(std::fs::read(&path)?))
            .context("站点签名密钥格式错误")?
    } else {
        ensure!(
            expected.is_none(),
            "缺少站点签名密钥，请从备份恢复 site-signing.key"
        );
        let key = SigningKey::random(&mut p256::elliptic_curve::rand_core::OsRng);
        save_private(&path, &Zeroizing::new(key.to_bytes())[..])?;
        key
    };
    let authority = B64.encode(signing.verifying_key().to_encoded_point(false).as_bytes());
    if let Some(expected) = expected {
        ensure!(
            authority == expected,
            "站点签名密钥与数据库不匹配，请从备份恢复"
        );
    } else {
        db.execute(
            "INSERT INTO settings(name,value) VALUES('authority',?)",
            [&authority],
        )?;
    }
    Ok((signing, authority))
}

impl Store {
    pub fn new(dir: &Path) -> Result<(Self, Option<String>)> {
        let mut db = db(&dir.join("server.sqlite3"))?;
        schema::migrate(&mut db)?;
        let (signing, authority) = site_identity(&db, dir)?;
        let store = Self {
            policy: Policy::load(&db, dir)?,
            dir: dir.into(),
            db,
            signing,
            authority,
            peers: HashMap::new(),
            challenges: HashMap::new(),
            local_approvals: HashMap::new(),
            two_factor: TwoFactor::new(dir),
            attempts: HashMap::new(),
        };
        let setup = if !store.initialized()? {
            let secret = token();
            store.set("setup", &digest(&secret))?;
            Some(secret)
        } else {
            None
        };
        Ok((store, setup))
    }
    pub fn initialized(&self) -> Result<bool> {
        schema::initialized(&self.db)
    }
    pub fn setting(&self, name: &str) -> Result<Option<String>> {
        Ok(self
            .db
            .query_row("SELECT value FROM settings WHERE name=?", [name], |r| {
                r.get(0)
            })
            .optional()?)
    }
    fn set(&self, name: &str, value: &str) -> Result<()> {
        self.db
            .execute("INSERT OR REPLACE INTO settings VALUES(?,?)", [name, value])?;
        Ok(())
    }
    pub fn attempt(&mut self, kind: impl Into<String>, max: usize) -> Result<()> {
        let entries = self.attempts.entry(kind.into()).or_default();
        let ts = now();
        while entries.front().is_some_and(|x| ts - x > 60_000) {
            entries.pop_front();
        }
        ensure!(entries.len() < max, "请求过于频繁，请稍后重试");
        entries.push_back(ts);
        Ok(())
    }
    pub fn user(&self, hash: &str) -> Result<User> {
        self.db
            .query_row(
                "SELECT d.id,u.admin,d.trusted,u.id,u.username,l.verified AND u.two_factor IS NOT NULL,l.expires FROM logins l
                 JOIN devices d ON d.id=l.browser JOIN users u ON u.id=d.user_id
                 WHERE d.kind='browser' AND u.disabled=0 AND l.hash=?1 AND l.expires>?2
                 AND (d.expires=0 OR d.expires>?2) AND (d.trusted OR u.admin OR d.pending_until>?2)",
                params![hash, now()],
                |r| {
                    let admin_account: bool = r.get(1)?;
                    let trusted = r.get::<_,bool>(2)? && (!admin_account || r.get::<_,bool>(5)?);
                    Ok(User {
                        id: r.get(0)?,
                        admin_account,
                        admin: admin_account && trusted,
                        trusted,
                        account_id: r.get(3)?,
                        username: r.get(4)?,
                        login_expires: r.get(6)?,
                    })
                },
            )
            .context("请重新登录")
    }
    pub fn host(&self, secret: &str) -> Result<String> {
        self.db
            .query_row(
                "SELECT id FROM devices WHERE kind='host' AND token=? AND (trusted OR pending_until>?)",
                params![digest(secret), now()],
                |r| r.get(0),
            )
            .context("主机身份已失效")
    }
    pub fn authorized(&self, host: &str, browser: &str) -> bool {
        self.db.query_row("SELECT 1 FROM host_access g JOIN devices b ON b.id=g.browser JOIN devices h ON h.id=g.host
             WHERE h.id=?1 AND b.id=?2 AND h.trusted AND b.trusted AND (b.expires=0 OR b.expires>?3)",params![host,browser,now()],|_|Ok(())).is_ok()
    }
    pub fn grant(&self, browser: &str) -> Result<Grant> {
        self.db
            .query_row(
                "SELECT key,signer,expires FROM devices WHERE id=? AND kind='browser'",
                [browser],
                |r| {
                    Ok(Grant {
                        browser: browser.into(),
                        key: r.get(0)?,
                        signer: r.get(1)?,
                        expires: r.get(2)?,
                        signature: String::new(),
                    })
                },
            )
            .context("找不到浏览器")
    }
    pub fn grants(&self, host: &str) -> Result<Vec<AccessGrant>> {
        let mut stmt = self.db.prepare(
            "SELECT b.id,b.key,b.signer,b.expires,g.signature,g.issuer,g.admin
            FROM host_access g JOIN devices b ON g.browser=b.id JOIN devices h ON g.host=h.id
            WHERE h.id=?1 AND h.trusted AND b.trusted AND (b.expires=0 OR b.expires>?2)
            ORDER BY b.id",
        )?;
        Ok(stmt
            .query_map(params![host, now()], |r| {
                Ok(AccessGrant {
                    grant: Grant {
                        browser: r.get(0)?,
                        key: r.get(1)?,
                        signer: r.get(2)?,
                        expires: r.get(3)?,
                        signature: r.get(4)?,
                    },
                    issuer: r.get(5)?,
                    admin: r.get(6)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }
    pub fn sync(&self, host: &str, challenge: &str) -> Result<Wire> {
        let key: String = self.db.query_row(
            "SELECT key FROM devices WHERE id=? AND kind='host'",
            [host],
            |r| r.get(0),
        )?;
        let grants = self.grants(host)?;
        let signature: Signature = self
            .signing
            .sign(&access_payload(host, &key, challenge, &grants)?);
        Ok(Wire::Sync {
            grants,
            authority: self.authority.clone(),
            signature: B64.encode(signature.to_bytes()),
        })
    }
    pub fn state(&self, user: &User) -> Result<Value> {
        let mut devices = self.db.prepare(
            "SELECT d.id,d.name,d.kind,d.key,d.signer,d.created,d.trusted,d.expires,d.version,u.username,
                u.admin,d.account_access,d.id IN (SELECT id FROM verified_admins),u.id,u.disabled,
                EXISTS(SELECT 1 FROM logins l WHERE l.browser=d.id AND l.expires>?1)
             FROM devices d LEFT JOIN users u ON d.user_id=u.id
             WHERE (d.expires=0 OR d.expires>?1) AND (d.trusted OR u.admin OR d.pending_until>?1)
             ORDER BY d.created",
        )?;
        let mut hosts = vec![];
        let mut browsers = vec![];
        let mut rows = devices.query([now()])?;
        while let Some(row) = rows.next()? {
            let id: String = row.get(0)?;
            let name: String = row.get(1)?;
            let kind: String = row.get(2)?;
            let key: String = row.get(3)?;
            let signer: String = row.get(4)?;
            let created: i64 = row.get(5)?;
            let trusted: bool = row.get(6)?;
            let expires: i64 = row.get(7)?;
            if kind == "host" {
                if !user.admin && !self.authorized(&id, &user.id) {
                    continue;
                }
                let online = self.peers.values().any(|p| p.is_host() && p.device == id);
                let version: String = row.get(8)?;
                let upgrade_required = !row.get::<_, bool>(11)?;
                hosts.push(json!({"id":id,"name":name,"key":key,"fingerprint":fingerprint(&key),"online":online,"version":version,"pending":!trusted,"ready":false,"expires":0,"upgradeRequired":upgrade_required}));
            } else if user.admin || id == user.id {
                let username: String = row.get(9)?;
                let admin: bool = row.get(10)?;
                let status = if admin && !row.get::<_, bool>(12)? {
                    "unverified"
                } else if trusted {
                    "trusted"
                } else {
                    "pending"
                };
                let mut links = self.db.prepare("SELECT host FROM grants WHERE browser=?")?;
                let scope = links
                    .query_map([&id], |r| r.get::<_, String>(0))?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                browsers.push(json!({
                    "id":id,"name":name,"username":username,"admin":admin,"key":key,"signer":signer,
                    "fingerprint":fingerprint(&format!("{key}.{signer}")),"created":created,"hosts":scope,
                    "expires":expires,"status":status,"accountId":row.get::<_,String>(13)?,
                    "disabled":row.get::<_,bool>(14)?,"loggedIn":row.get::<_,bool>(15)?
                }));
            }
        }
        let mut state = json!({
            "phase":if user.trusted{"ready"}else if user.admin_account{"twoFactorSetup"}else{"pending"},
            "admin":user.admin, "adminAccount":user.admin_account,
            "id":user.id, "username":user.username, "twoFactor":self.has_two_factor(&user.account_id)?,
            "version":crate::SERVER_VERSION, "hosts":hosts, "browsers":browsers,
        });
        self.account_state(user, &mut state)?;
        if let Value::Object(push) = crate::push::state(self, &user.id)? {
            state.as_object_mut().unwrap().extend(push);
        }
        Ok(state)
    }
    pub fn changed(&self) {
        for peer in self.peers.values() {
            peer.changed(self);
        }
    }
    pub fn expire(&mut self) {
        let ts = now();
        self.challenges.retain(|_, until| *until > ts);
        self.local_approvals
            .retain(|_, preview| preview.confirm_by > ts);
        self.two_factor.expire(ts);
        let _ = self
            .db
            .execute("DELETE FROM pairings WHERE expires<=?", [ts]);
        let count=self.db.execute("DELETE FROM devices WHERE (expires!=0 AND expires<=?1)
            OR (trusted=0 AND pending_until<=?1 AND (kind='host' OR user_id IN (SELECT id FROM users WHERE admin=0)
                OR NOT EXISTS(SELECT 1 FROM logins l WHERE l.browser=devices.id AND l.expires>?1)))",
            [ts]).unwrap_or_default();
        let sessions = self
            .db
            .execute("DELETE FROM logins WHERE expires<=?", [ts])
            .unwrap_or_default();
        if count + sessions > 0 {
            self.close_invalid();
            self.changed();
        }
    }
    pub fn close_invalid(&self) {
        for peer in self.peers.values() {
            if peer.is_host() {
                if !self
                    .db
                    .query_row("SELECT 1 FROM devices WHERE id=?", [&peer.device], |_| {
                        Ok(true)
                    })
                    .unwrap_or(false)
                {
                    peer.close();
                }
            } else if self.user(&peer.hash).is_err() {
                peer.close();
            }
        }
    }
}
