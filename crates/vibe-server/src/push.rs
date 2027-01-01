//! RFC 8292 VAPID with empty push messages. The service worker fetches no
//! conversation data from the relay. Notification details stay in the tunnel.
use crate::{App, store::Store};
use anyhow::{Context, Result, ensure};
use argon2::password_hash::rand_core::OsRng;
use base64::Engine;
use p256::ecdsa::{Signature, SigningKey, signature::Signer};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{path::Path, time::Duration};
use vibe_protocol::{B64, now, save_private};

const KINDS: &[&str] = &["complete", "approval", "question", "error", "offline"];

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct QuietHours {
    start: i64,
    end: i64,
    offset: i64,
}

impl QuietHours {
    fn contains(&self, utc_minutes: i64) -> bool {
        let minute = (utc_minutes + self.offset).rem_euclid(1440);
        if self.start < self.end {
            (self.start..self.end).contains(&minute)
        } else {
            minute >= self.start || minute < self.end
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Events {
    kinds: Vec<String>,
    quiet: Option<QuietHours>,
    #[serde(default)]
    silent: bool,
}

impl Events {
    fn read(value: &str) -> Result<Self> {
        // 旧版只存事件列表，保留原有订阅。
        if value.trim_start().starts_with('[') {
            return Ok(Self {
                kinds: serde_json::from_str(value)?,
                quiet: None,
                silent: false,
            });
        }
        Ok(serde_json::from_str(value)?)
    }
    fn accepts(&self, kind: &str, utc_minutes: i64) -> bool {
        self.kinds.iter().any(|k| k == kind)
            && !self.quiet.as_ref().is_some_and(|q| q.contains(utc_minutes))
    }
}

pub fn state(s: &Store, browser: &str) -> Result<Value> {
    let stored: Option<String> =
        s.db.query_row(
            "SELECT kinds FROM subscriptions WHERE browser=?",
            [browser],
            |r| r.get(0),
        )
        .optional()?;
    let events = Events::read(stored.as_deref().unwrap_or("[]"))?;
    Ok(json!({"pushKinds":events.kinds,"pushQuiet":events.quiet,"pushSilent":events.silent}))
}

pub struct Push {
    signing: SigningKey,
    contact: String,
    client: reqwest::Client,
}
impl Push {
    pub fn open(dir: &Path, contact: String) -> Result<Self> {
        let path = dir.join("push.key");
        let signing = if path.exists() {
            SigningKey::from_slice(&std::fs::read(&path)?)?
        } else {
            let signing = SigningKey::random(&mut OsRng);
            save_private(&path, &signing.to_bytes())?;
            signing
        };
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(15))
            .build()?;
        Ok(Self {
            signing,
            client,
            contact,
        })
    }
    pub fn public(&self) -> String {
        B64.encode(
            self.signing
                .verifying_key()
                .to_encoded_point(false)
                .as_bytes(),
        )
    }
    async fn send(&self, endpoint: &str) -> Result<u16> {
        let origin = url::Url::parse(endpoint)?.origin().ascii_serialization();
        let header = B64.encode(br#"{"typ":"JWT","alg":"ES256"}"#);
        let body = B64.encode(serde_json::to_vec(
            &json!({"aud":origin,"sub":self.contact,"exp":now()/1000+3600}),
        )?);
        let input = format!("{header}.{body}");
        let sig: Signature = self.signing.sign(input.as_bytes());
        let auth = format!(
            "vapid t={input}.{}, k={}",
            B64.encode(sig.to_bytes()),
            self.public()
        );
        let result = self
            .client
            .post(endpoint)
            .header("Authorization", auth)
            .header("TTL", "900")
            .header("Content-Length", 0)
            .send()
            .await?;
        Ok(result.status().as_u16())
    }
}

pub fn subscribe(s: &Store, browser: &str, input: &Value) -> Result<()> {
    let events: Events = serde_json::from_value(input.clone())?;
    let kinds = &events.kinds;
    if let Some(q) = &events.quiet {
        ensure!(
            (0..1440).contains(&q.start)
                && (0..1440).contains(&q.end)
                && q.start != q.end
                && (-720..=840).contains(&q.offset),
            "免打扰时段无效"
        );
    }
    ensure!(
        kinds.len() <= KINDS.len() && kinds.iter().all(|k| KINDS.contains(&k.as_str())),
        "未知通知类型"
    );
    ensure!(
        kinds
            .iter()
            .enumerate()
            .all(|(i, kind)| !kinds[..i].contains(kind)),
        "通知类型不能重复"
    );
    if kinds.is_empty() {
        s.db.execute("DELETE FROM subscriptions WHERE browser=?", [browser])?;
        return Ok(());
    }
    let endpoint = input["endpoint"].as_str().context("未获得浏览器订阅")?;
    let url = url::Url::parse(endpoint)?;
    let host = url.host_str().unwrap_or_default();
    let known = [
        "fcm.googleapis.com",
        "updates.push.services.mozilla.com",
        "web.push.apple.com",
        "notify.windows.com",
    ];
    ensure!(
        known
            .iter()
            .any(|d| host == *d || host.ends_with(&format!(".{d}")))
            && url.scheme() == "https"
            && url.port().is_none()
            && url.username().is_empty()
            && url.password().is_none(),
        "暂不支持该推送服务"
    );
    s.db.execute(
        "INSERT OR REPLACE INTO subscriptions VALUES(?,?,?)",
        params![browser, endpoint, serde_json::to_string(&events)?],
    )?;
    Ok(())
}

fn destinations(s: &Store, host: &str, kind: &str, ts: i64) -> Result<Vec<String>> {
    let mut stmt = s.db.prepare(
        "SELECT browser,endpoint,kinds FROM subscriptions s
         WHERE EXISTS(SELECT 1 FROM logins l WHERE l.browser=s.browser AND l.expires>?)",
    )?;
    let mut rows = stmt.query([ts])?;
    let mut endpoints = vec![];
    while let Some(row) = rows.next()? {
        let kinds: String = row.get(2)?;
        if Events::read(&kinds).is_ok_and(|e| e.accepts(kind, ts / 60_000))
            && s.authorized(host, &row.get::<_, String>(0)?)
        {
            endpoints.push(row.get(1)?);
        }
    }
    Ok(endpoints)
}

pub fn trigger(app: &App, host: &str, kind: &str) {
    if !KINDS.contains(&kind) {
        return;
    }
    let Ok(endpoints) = destinations(&app.lock(), host, kind, now()) else {
        tracing::warn!("读取推送订阅失败");
        return;
    };
    for endpoint in endpoints {
        let app = app.clone();
        tokio::spawn(async move {
            match app.push.send(&endpoint).await {
                Ok(404 | 410) => {
                    let _ = app
                        .lock()
                        .db
                        .execute("DELETE FROM subscriptions WHERE endpoint=?", [endpoint]);
                }
                Ok(200..=299) => {}
                Ok(code) => tracing::warn!(code, "推送服务未接受通知"),
                Err(_) => tracing::warn!("推送服务连接失败"),
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delivery_requires_an_active_login_host_access_and_an_unmuted_event() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let (s, _) = Store::new(dir.path())?;
        s.db.execute_batch(
            "INSERT INTO users(id,username,password) VALUES ('u','member','unused');
             INSERT INTO devices(id,name,key,signer,kind,trusted,created,user_id) VALUES
             ('b','browser','kb','sb','browser',1,0,'u'),
             ('h','host','kh','','host',1,0,NULL),
             ('other','another','ko','','host',1,0,NULL);
             INSERT INTO grants(host,browser,signature) VALUES ('h','b','local');",
        )?;
        let noon = now() / 86_400_000 * 86_400_000 + 12 * 3_600_000;
        let expiry = noon + 2 * 3_600_000;
        s.db.execute(
            "INSERT INTO logins(hash,browser,expires) VALUES ('a','b',?1),('b','b',?1)",
            [expiry],
        )?;
        let endpoint = "https://web.push.apple.com/test";
        let settings = json!({"kinds":["complete"],"endpoint":endpoint,"silent":true,
            "quiet":{"start":720,"end":780,"offset":0}});
        subscribe(&s, "b", &settings)?;
        assert!(destinations(&s, "h", "complete", noon)?.is_empty());
        let after = noon + 3_600_000;
        assert_eq!(destinations(&s, "h", "complete", after)?, [endpoint]);
        assert!(destinations(&s, "h", "offline", after)?.is_empty());
        assert!(destinations(&s, "other", "complete", after)?.is_empty());
        assert!(destinations(&s, "h", "complete", expiry)?.is_empty());
        s.db.execute("DELETE FROM logins", [])?;
        assert!(s.authorized("h", "b"));
        assert!(destinations(&s, "h", "complete", after)?.is_empty());
        Ok(())
    }

    #[test]
    fn old_subscriptions_and_quiet_boundaries() -> Result<()> {
        let mut events = Events::read(r#"["complete"]"#)?;
        assert!(events.accepts("complete", 0));
        assert!(!events.accepts("approval", 0));
        events.quiet = Some(QuietHours {
            start: 1320,
            end: 420,
            offset: 480,
        });
        assert!(events.accepts("complete", 839));
        assert!(!events.accepts("complete", 840));
        assert!(!events.accepts("complete", 1379));
        assert!(events.accepts("complete", 1380));
        events.quiet = Some(QuietHours {
            start: 720,
            end: 780,
            offset: -300,
        });
        assert!(!events.accepts("complete", 1020));
        assert!(events.accepts("complete", 1080));
        Ok(())
    }
}
