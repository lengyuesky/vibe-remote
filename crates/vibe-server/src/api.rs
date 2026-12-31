use crate::{
    App,
    store::{Store, User},
};
use anyhow::{Context, Result, bail, ensure};
use argon2::{
    Argon2, PasswordHash, PasswordHasher, PasswordVerifier,
    password_hash::{SaltString, rand_core::OsRng},
};
use axum::{
    Json,
    extract::{Path, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use base64::Engine;
use rusqlite::{OptionalExtension, params};
use serde_json::{Value, json};
use vibe_protocol::{B64, Enrollment, VERSION, digest, id, now, token, verify};

#[cfg(test)]
mod two_factor_tests;

pub fn session(headers: &HeaderMap) -> String {
    headers
        .get("cookie")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .split(';')
        .find_map(|part| part.trim().strip_prefix("vibe="))
        .map(digest)
        .unwrap_or_default()
}
pub fn bearer(headers: &HeaderMap) -> Option<&str> {
    headers
        .get("authorization")?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")
}
fn field<'a>(input: &'a Value, k: &str) -> Result<&'a str> {
    input[k]
        .as_str()
        .filter(|v| !v.is_empty())
        .with_context(|| format!("缺少字段 {k}"))
}
fn name(v: &Value) -> Result<&str> {
    let value = field(v, "name")?.trim();
    ensure!(
        !value.is_empty() && value.len() <= 200 && !value.contains(char::is_control),
        "设备名称无效"
    );
    Ok(value)
}
fn key(input: &Value) -> Result<&str> {
    let key = field(input, "key")?;
    ensure!(B64.decode(key)?.len() == 32, "请使用有效的设备身份");
    Ok(key)
}

pub async fn http(
    State(app): State<App>,
    Path(action): Path<String>,
    headers: HeaderMap,
    Json(input): Json<Value>,
) -> Response {
    if !matches!(action.as_str(), "enroll" | "recovery" | "recover") && !app.same_origin(&headers) {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({"error":"请求来源与站点地址不符，请检查 --origin"})),
        )
            .into_response();
    }
    let result = dispatch(&app, &action, &headers, input).await;
    let mut response = match result {
        Ok((value, login)) => {
            let mut response = Json(value).into_response();
            if let Some(login) = login {
                let age = if login.is_empty() { 0 } else { 2592000 };
                let secure = if app.origin.starts_with("https:") {
                    "; Secure"
                } else {
                    ""
                };
                let cookie = format!(
                    "vibe={login}; Max-Age={age}; Path=/; HttpOnly; SameSite=Strict{secure}"
                );
                response
                    .headers_mut()
                    .insert(header::SET_COOKIE, cookie.parse().unwrap());
            }
            response
        }
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"error":err.to_string()})),
        )
            .into_response(),
    };
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    response
}

async fn dispatch(
    app: &App,
    action: &str,
    headers: &HeaderMap,
    input: Value,
) -> Result<(Value, Option<String>)> {
    let hash = session(headers);
    ensure!(
        !app.updates.restarting() || action == "state",
        "正在重启服务端，请稍后再试"
    );
    if matches!(action, "setup" | "login") {
        let cookie = authenticate(app, action == "setup", input).await?;
        return Ok((json!({"ok":true}), Some(cookie)));
    }
    if matches!(action, "2fa-start" | "2fa-enable" | "2fa-disable") {
        let current = {
            let mut s = app.lock();
            s.user(&hash)?.require_admin()?;
            s.attempt("2fa", 10)?;
            s.setting("password")?.context("请先完成初始化")?
        };
        // Confirmation is bound to the login that just verified the password.
        if action != "2fa-enable" {
            password_hash(&input, Some(current)).await?;
        }
        let mut s = app.lock();
        ensure!(!app.updates.restarting(), "正在重启服务端，请稍后再试");
        s.user(&hash)?.require_admin()?;
        let code = input["code"].as_str().unwrap_or_default().trim();
        let result = s.configure_two_factor(action, &hash, &app.origin, code)?;
        return Ok((result, None));
    }
    if action == "update" {
        app.lock().user(&hash)?.require_admin()?;
        let op = field(&input, "op")?;
        let report = if op == "install" {
            // An HTTP disconnect during the database snapshot must not cancel the restart.
            let updates = app.updates.clone();
            tokio::spawn(async move { updates.request("install", &input).await }).await??
        } else {
            app.updates.request(op, &input).await?
        };
        return Ok((report, None));
    }
    let mut s = app.lock();
    ensure!(
        !app.updates.restarting() || action == "state",
        "正在重启服务端，请稍后再试"
    );
    let value = match action {
        "state" => {
            let mut state = if let Ok(user) = s.user(&hash) {
                s.state(&user)?
            } else {
                let setup = s.setting("password")?.is_none();
                json!({"phase":if setup{"setup"}else{"login"},"version":VERSION})
            };
            state["twoFactor"] = json!(s.setting("two_factor")?.is_some());
            state["protocol"] = json!({
                "min":vibe_protocol::MIN_PROTOCOL,
                "max":vibe_protocol::PROTOCOL,
            });
            state
        }
        "challenge" => {
            s.attempt("challenge", 60)?;
            let nonce = token();
            s.challenges.insert(nonce.clone(), now() + 60_000);
            json!({"nonce":nonce})
        }
        "logout" => {
            s.db.execute("DELETE FROM logins WHERE hash=?", [&hash])?;
            s.two_factor.cancel(&hash);
            s.close_invalid();
            return Ok((json!({}), Some(String::new())));
        }
        "enroll" => enroll(&mut s, &input)?,
        "recovery" | "recover" => {
            let host = s.host(bearer(headers).context("需要已绑定的主机")?)?;
            let browser = field(&input, "id")?;
            let grant = s.grant(browser)?;
            if action == "recover" {
                ensure!(grant.key == key(&input)?, "设备身份发生变化");
                let tx = s.db.transaction()?;
                tx.execute("UPDATE devices SET trusted=1 WHERE id=?", [browser])?;
                tx.execute(
                    "INSERT OR REPLACE INTO grants VALUES(?,?,'local')",
                    params![host, browser],
                )?;
                tx.commit()?;
                s.changed();
            }
            serde_json::to_value(grant)?
        }
        _ => {
            let user = s.user(&hash)?;
            if action == "push-key" {
                ensure!(user.trusted, "等待批准");
                json!({"key":app.push.public()})
            } else if action == "push" {
                ensure!(user.trusted, "等待批准");
                crate::push::subscribe(&s, &user.id, &input)?;
                json!({"ok":true})
            } else {
                manage(&mut s, &user, action, &input)?
            }
        }
    };
    Ok((value, None))
}

async fn password_hash(v: &Value, existing: Option<String>) -> Result<String> {
    let password = field(v, "password")?.to_string();
    ensure!(
        password.chars().count() >= 10 && password.len() <= 1024,
        "密码至少需要 10 个字符"
    );
    tokio::task::spawn_blocking(move || -> Result<String> {
        let argon = Argon2::default();
        if let Some(encoded) = existing {
            argon
                .verify_password(
                    password.as_bytes(),
                    &PasswordHash::new(&encoded).map_err(|_| anyhow::anyhow!("账户状态异常"))?,
                )
                .map_err(|_| anyhow::anyhow!("登录密码错误"))?;
            Ok(encoded)
        } else {
            argon
                .hash_password(password.as_bytes(), &SaltString::generate(&mut OsRng))
                .map(|h| h.to_string())
                .map_err(|_| anyhow::anyhow!("设置失败"))
        }
    })
    .await?
}

async fn authenticate(app: &App, setup: bool, v: Value) -> Result<String> {
    let key = key(&v)?;
    let name = name(&v)?;
    let signer = field(&v, "signer")?;
    let nonce = field(&v, "nonce")?;
    let existing = {
        let mut s = app.lock();
        s.attempt("login", 15)?;
        ensure!(
            s.challenges.remove(nonce).is_some_and(|t| t > now()),
            "登录请求已过期"
        );
        verify(
            signer,
            format!("vibe-login-v1|{nonce}|{key}").as_bytes(),
            field(&v, "proof")?,
        )?;
        if setup {
            ensure!(
                s.setting("setup")? == Some(digest(field(&v, "token")?)),
                "初始化链接无效或已使用"
            );
        }
        s.setting("password")?
    };
    ensure!(setup == existing.is_none(), "站点状态已更新，请刷新");
    let hash = password_hash(&v, existing).await?;
    let mut s = app.lock();
    ensure!(!app.updates.restarting(), "正在重启服务端，请稍后再试");
    let Store { db, two_factor, .. } = &mut *s;
    let tx = db.transaction()?;
    if setup {
        ensure!(
            tx.execute(
                "DELETE FROM settings WHERE name='setup' AND value=?",
                [digest(field(&v, "token")?)]
            )? == 1,
            "初始化链接已经使用"
        );
        tx.execute("INSERT INTO settings VALUES('password',?)", [hash])?;
    } else {
        // Check the current policy and consume the code atomically with the new login.
        two_factor.verify(&tx, v["code"].as_str().unwrap_or_default().trim())?;
    }
    let known: Option<String> = tx
        .query_row(
            "SELECT id FROM devices WHERE key=? AND signer=? AND kind='browser'",
            params![key, signer],
            |r| r.get(0),
        )
        .optional()?;
    let browser = match known {
        Some(id) => id,
        None => {
            let browser = id();
            tx.execute("INSERT INTO devices(id,name,key,signer,kind,admin,trusted,created) VALUES(?,?,?,?,'browser',?,?,?)",params![browser,name,key,signer,setup,setup,now()]).context("浏览器身份冲突，请重新登记")?;
            browser
        }
    };
    let cookie = token();
    tx.execute(
        "INSERT INTO logins VALUES(?,?,?)",
        params![digest(&cookie), browser, now() + 2_592_000_000],
    )?;
    tx.commit()?;
    s.changed();
    Ok(cookie)
}

fn enroll(s: &mut Store, v: &Value) -> Result<Value> {
    s.attempt("enroll", 12)?;
    let code = digest(field(v, "code")?.trim().to_uppercase());
    let issuer: String =
        s.db.query_row(
            "SELECT issuer FROM pairings WHERE hash=? AND expires>?",
            params![code, now()],
            |r| r.get(0),
        )
        .context("配对码无效或已过期")?;
    let owner = s.grant(&issuer)?;
    let host = id();
    let token = token();
    let tx = s.db.transaction()?;
    tx.execute("DELETE FROM pairings WHERE hash=?", [code])?;
    tx.execute("INSERT INTO devices(id,name,key,signer,kind,created,token,version) VALUES(?,?,?,'','host',?,?,?)",params![host,name(v)?,key(v)?,now(),digest(&token),field(v,"version")?])?;
    tx.execute(
        "INSERT INTO grants VALUES(?,?,'owner')",
        params![host, issuer],
    )?;
    tx.commit()?;
    s.changed();
    Ok(serde_json::to_value(Enrollment {
        id: host,
        owner,
        token,
    })?)
}

fn manage(s: &mut Store, user: &User, action: &str, v: &Value) -> Result<Value> {
    user.require_admin()?;
    if action == "pair" {
        s.attempt("pair", 10)?;
        let raw = id().to_uppercase();
        let code = format!("{}-{}", &raw[..5], &raw[5..10]);
        let expires = now() + 300_000;
        s.db.execute(
            "INSERT INTO pairings VALUES(?,?,?)",
            params![digest(&code), user.id, expires],
        )?;
        return Ok(json!({"code":code,"expires":expires}));
    }
    let target = field(v, "id")?;
    match action {
        "confirm" => {
            let n=s.db.execute("UPDATE devices SET trusted=1 WHERE kind='host' AND id=? AND key=? AND id IN(SELECT host FROM grants WHERE browser=?)",params![target,key(v)?,user.id])?;
            ensure!(n == 1, "请核对主机身份");
        }
        "approve" => {
            let mut grant = s.grant(target)?;
            let signer = s.grant(&user.id)?.signer;
            let replacing = v["replace"] == true;
            ensure!(target != user.id && grant.valid(), "请重新核对待授权浏览器");
            grant.expires = v["expires"].as_i64().context("缺少授权期限")?;
            let list = v["grants"].as_array().context("请选择主机")?;
            ensure!(!list.is_empty(), "请选择主机");
            let tx = s.db.transaction()?;
            let changed = tx.execute(
                "UPDATE devices SET trusted=1,expires=? WHERE id=? AND trusted=? AND kind='browser' AND admin=0",
                params![grant.expires,target,replacing],
            )?;
            ensure!(changed == 1, "请求已经处理");
            if replacing {
                tx.execute("DELETE FROM grants WHERE browser=?", [target])?;
            }
            for item in list {
                let host = field(item, "host")?;
                let hk: String = tx.query_row(
                    "SELECT key FROM devices WHERE id=? AND kind='host' AND trusted",
                    [host],
                    |r| r.get(0),
                )?;
                grant.signature = field(item, "signature")?.to_string();
                grant.verify(&signer, host, &hk)?;
                tx.execute(
                    "INSERT INTO grants VALUES(?,?,?)",
                    params![host, target, &grant.signature],
                )?;
            }
            tx.commit()?;
            if replacing {
                for peer in s.peers.values().filter(|p| p.device == target) {
                    peer.close();
                }
            }
        }
        "revoke" => {
            ensure!(user.id != target, "请用退出登录离开此浏览器");
            s.db.execute("DELETE FROM devices WHERE id=? AND admin=0", [target])?;
            s.close_invalid();
        }
        "rename" => {
            s.db.execute(
                "UPDATE devices SET name=? WHERE id=?",
                params![name(v)?, target],
            )?;
        }
        _ => bail!("未知的设备操作"),
    }
    s.changed();
    Ok(json!({"ok":true}))
}
