use crate::{relay::Peer, two_factor::TwoFactor};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, VecDeque},
    path::Path,
};
use vibe_protocol::{Grant, VERSION, Wire, db, digest, fingerprint, now, token};

mod schema;

pub struct Store {
    pub db: Connection,
    pub peers: HashMap<String, Peer>,
    pub challenges: HashMap<String, i64>,
    pub two_factor: TwoFactor,
    attempts: HashMap<String, VecDeque<i64>>,
}

#[derive(Clone)]
pub struct User {
    // Grants and relay peers still belong to a browser, not to every login of its account.
    pub id: String,
    pub account_id: String,
    pub username: String,
    pub admin: bool,
    pub trusted: bool,
}
impl User {
    pub fn require_admin(&self) -> Result<()> {
        ensure!(self.admin, "需要管理员设备确认");
        Ok(())
    }
}

impl Store {
    pub fn new(dir: &Path) -> Result<(Self, Option<String>)> {
        let mut db = db(&dir.join("server.sqlite3"))?;
        schema::migrate(&mut db)?;
        let store = Self {
            db,
            peers: HashMap::new(),
            challenges: HashMap::new(),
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
                "SELECT d.id,d.admin,d.trusted,u.id,u.username FROM logins l
                 JOIN devices d ON d.id=l.browser JOIN users u ON u.id=d.user_id
                 WHERE d.kind='browser' AND l.hash=?1 AND l.expires>?2 AND (d.expires=0 OR d.expires>?2)",
                params![hash, now()],
                |r| {
                    Ok(User {
                        id: r.get(0)?,
                        admin: r.get(1)?,
                        trusted: r.get(2)?,
                        account_id: r.get(3)?,
                        username: r.get(4)?,
                    })
                },
            )
            .context("请重新登录")
    }
    pub fn host(&self, secret: &str) -> Result<String> {
        self.db
            .query_row(
                "SELECT id FROM devices WHERE kind='host' AND token=?",
                [digest(secret)],
                |r| r.get(0),
            )
            .context("主机身份已失效")
    }
    pub fn authorized(&self, host: &str, browser: &str) -> bool {
        self.db.query_row("SELECT 1 FROM grants g JOIN devices b ON b.id=g.browser JOIN devices h ON h.id=g.host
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
    pub fn grants(&self, host: &str) -> Result<Vec<Grant>> {
        let mut stmt=self.db.prepare("SELECT b.id,b.key,b.signer,b.expires,g.signature FROM grants g JOIN devices b ON g.browser=b.id JOIN devices h ON g.host=h.id WHERE h.id=?1 AND h.trusted AND b.trusted AND (b.expires=0 OR b.expires>?2)")?;
        Ok(stmt
            .query_map(params![host, now()], |r| {
                Ok(Grant {
                    browser: r.get(0)?,
                    key: r.get(1)?,
                    signer: r.get(2)?,
                    expires: r.get(3)?,
                    signature: r.get(4)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }
    pub fn state(&self, user: &User) -> Result<Value> {
        let mut devices = self.db.prepare(
            "SELECT d.id,d.name,d.kind,d.key,d.signer,d.created,d.trusted,d.expires,d.version,u.username
             FROM devices d LEFT JOIN users u ON d.user_id=u.id ORDER BY d.created",
        )?;
        let mut hosts = vec![];
        let mut browsers = vec![];
        let mut rows = devices.query([])?;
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
                let online = self.peers.values().any(|p| p.host && p.device == id);
                let version: String = row.get(8)?;
                hosts.push(json!({"id":id,"name":name,"key":key,"fingerprint":fingerprint(&key),"online":online,"version":version,"pending":!trusted,"ready":false,"expires":0}));
            } else if user.admin || id == user.id {
                let username: String = row.get(9)?;
                let mut links = self.db.prepare("SELECT host FROM grants WHERE browser=?")?;
                let scope = links
                    .query_map([&id], |r| r.get::<_, String>(0))?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                browsers.push(json!({"id":id,"name":name,"username":username,"key":key,"signer":signer,"fingerprint":fingerprint(&format!("{key}.{signer}")),"created":created,"hosts":scope,"expires":expires,"status":if trusted{"trusted"}else{"pending"}}));
            }
        }
        let kinds: Option<String> = self
            .db
            .query_row(
                "SELECT kinds FROM subscriptions WHERE browser=?",
                [&user.id],
                |r| r.get(0),
            )
            .optional()?;
        let kinds: Vec<String> = serde_json::from_str(kinds.as_deref().unwrap_or("[]"))?;
        Ok(json!({
            "phase":if user.trusted{"ready"}else{"pending"}, "admin":user.admin,
            "id":user.id, "username":user.username, "twoFactor":self.has_two_factor(&user.account_id)?,
            "version":VERSION, "hosts":hosts, "browsers":browsers, "pushKinds":kinds
        }))
    }
    pub fn changed(&self) {
        for peer in self.peers.values() {
            if peer.host {
                if let Ok(grants) = self.grants(&peer.device) {
                    peer.send(Wire::Sync { grants });
                }
            } else {
                peer.send(Wire::Changed);
            }
        }
    }
    pub fn expire(&mut self) {
        let ts = now();
        self.challenges.retain(|_, until| *until > ts);
        self.two_factor.expire(ts);
        let _ = self
            .db
            .execute("DELETE FROM pairings WHERE expires<=?", [ts]);
        let count=self.db.execute("DELETE FROM devices WHERE (expires!=0 AND expires<=?1) OR (trusted=0 AND created<?2)",params![ts,ts-86_400_000]).unwrap_or_default();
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
            if peer.host {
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
