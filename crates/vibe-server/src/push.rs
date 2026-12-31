//! RFC 8292 VAPID with empty push messages. The service worker fetches no
//! conversation data from the relay. Notification details stay in the tunnel.
use crate::{App, store::Store};
use anyhow::{Context, Result, ensure};
use argon2::password_hash::rand_core::OsRng;
use base64::Engine;
use p256::ecdsa::{Signature, SigningKey, signature::Signer};
use rusqlite::params;
use serde_json::{Value, json};
use std::{path::Path, time::Duration};
use vibe_protocol::{B64, now, save_private};

const KINDS: &[&str] = &["complete", "approval", "question", "error", "offline"];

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
    let kinds: Vec<String> = serde_json::from_value(input["kinds"].clone())?;
    ensure!(
        kinds.iter().all(|k| KINDS.contains(&k.as_str())),
        "未知通知类型"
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
        params![browser, endpoint, serde_json::to_string(&kinds)?],
    )?;
    Ok(())
}

pub fn trigger(app: &App, host: &str, kind: &str) {
    if !KINDS.contains(&kind) {
        return;
    }
    let destinations = {
        let s = app.lock();
        let Ok(mut stmt) =
            s.db.prepare("SELECT browser,endpoint,kinds FROM subscriptions")
        else {
            return;
        };
        let Ok(rows) = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        }) else {
            return;
        };
        rows.flatten()
            .filter(|(browser, _, kinds)| {
                s.authorized(host, browser) && kinds.contains(&format!("\"{kind}\""))
            })
            .collect::<Vec<_>>()
    };
    for (_, endpoint, _) in destinations {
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
