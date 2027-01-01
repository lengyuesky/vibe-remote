use crate::{
    App,
    store::{LocalApproval, Policy, Store, User, activate_admin},
    two_factor::TwoFactorRequired,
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

mod accounts;
#[cfg(test)]
mod settings_tests;
#[cfg(test)]
mod test_support;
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
fn username(v: &Value) -> Result<&str> {
    let value = field(v, "username")?.trim();
    ensure!(
        (1..=32).contains(&value.chars().count())
            && value
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.')),
        "用户名应为 1 到 32 个字符，只能包含字母、数字、点、下划线或短横线"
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
            let age = value["maxAge"].as_i64().unwrap_or_default();
            let mut response = Json(value).into_response();
            if let Some(login) = login {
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
        Err(err) => {
            let mut data = json!({"error":err.to_string()});
            if action == "login" && err.is::<TwoFactorRequired>() {
                data["twoFactorRequired"] = json!(true);
            }
            (StatusCode::BAD_REQUEST, Json(data)).into_response()
        }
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
        let (cookie, age) = authenticate(app, action == "setup", input).await?;
        return Ok((json!({"ok":true,"maxAge":age}), Some(cookie)));
    }
    if action == "manage-user" {
        accounts::manage_user(app, &hash, &input).await?;
        return Ok((json!({"ok":true}), None));
    }
    if action == "change-password" {
        accounts::change_password(app, &hash, &input).await?;
        return Ok((json!({"ok":true}), None));
    }
    if action == "change-username" {
        accounts::change_username(app, &hash, &input).await?;
        return Ok((json!({"ok":true}), None));
    }
    if action == "create-user" {
        let name = username(&input)?;
        {
            let mut s = app.lock();
            s.user(&hash)?.require_admin()?;
            s.attempt("create-user", 10)?;
        }
        let encoded = password_hash(&input, None).await?;
        let s = app.lock();
        ensure!(!app.updates.restarting(), "正在重启服务端，请稍后再试");
        s.user(&hash)?.require_admin()?;
        let created = s.db.execute(
            "INSERT INTO users(id,username,password) VALUES(?,?,?) ON CONFLICT(username) DO NOTHING",
            params![id(), name, encoded],
        )?;
        ensure!(created == 1, "用户名已存在");
        s.notify_browsers(None);
        return Ok((json!({"ok":true}), None));
    }
    if matches!(
        action,
        "2fa-start" | "2fa-enable" | "2fa-disable" | "2fa-replace-start"
    ) {
        let account_id = {
            let mut s = app.lock();
            let user = s.user(&hash)?;
            s.attempt(format!("2fa:{}", user.account_id), 10)?;
            user.account_id
        };
        // Confirmation is bound to the login that just verified the password.
        let proof = if action != "2fa-enable" {
            let current = accounts::password_for(&app.lock(), &account_id)?;
            Some(password_hash(&input, Some(current)).await?)
        } else {
            None
        };
        let mut s = app.lock();
        ensure!(!app.updates.restarting(), "正在重启服务端，请稍后再试");
        if let Some(encoded) = proof {
            ensure!(
                encoded == accounts::password_for(&s, &account_id)?,
                "密码已更改，请重试"
            );
        }
        let code = input["code"].as_str().unwrap_or_default().trim();
        let result = s.configure_two_factor(action, &hash, &app.origin, code)?;
        return Ok((result, None));
    }
    if action == "update" {
        let op = field(&input, "op")?;
        {
            let mut s = app.lock();
            s.user(&hash)?.require_admin()?;
            if op == "auto" {
                let mut policy = s.policy.clone();
                policy.auto_check = input["enabled"].as_bool().context("需要指定自动检查设置")?;
                s.save_policy(policy)?;
            }
        }
        let report = if op == "install" {
            // An HTTP disconnect during the database snapshot must not cancel the restart.
            let updates = app.updates.clone();
            tokio::spawn(async move { updates.request("install", &input).await }).await??
        } else {
            // Legacy clients still toggle the policy here. Only the database
            // write above may change the marker, even if the check is slow.
            app.updates
                .request(if op == "auto" { "check" } else { op }, &input)
                .await?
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
                let mut state = s.state(&user)?;
                if user.admin {
                    state["deployment"] = app.deployment.clone();
                }
                state
            } else {
                let setup = !s.initialized()?;
                json!({"phase":if setup{"setup"}else{"login"},"version":VERSION})
            };
            state["site"] = s.policy.public();
            state["protocol"] = json!({
                "min":vibe_protocol::MIN_PROTOCOL,
                "max":vibe_protocol::PROTOCOL,
            });
            state
        }
        "settings" => {
            s.user(&hash)?.require_admin()?;
            if let Some(previous) = input.get("previous") {
                ensure!(previous == &json!(s.policy), "站点设置已更改，请刷新后重试");
            }
            s.save_policy(Policy::parse(&input["policy"])?)?;
            json!({"ok":true})
        }
        "preferences" => s.patch_preferences(&s.user(&hash)?, &input)?,
        "logout-device" => {
            let user = s.user(&hash)?;
            accounts::logout_device(&mut s, &user, field(&input, "id")?)?
        }
        "challenge" => {
            s.attempt("challenge", 60)?;
            let nonce = token();
            s.challenges.insert(nonce.clone(), now() + 60_000);
            json!({"nonce":nonce})
        }
        "logout" => {
            // A browser can have several logins after losing a cookie. An
            // expired cookie must never end a more recent login.
            let removed = s.db.execute(
                "DELETE FROM logins WHERE browser=(SELECT browser FROM logins WHERE hash=? AND expires>?)",
                params![hash, now()],
            )?;
            s.two_factor.cancel(&hash);
            s.close_invalid();
            if removed > 0 {
                s.changed();
            }
            return Ok((json!({}), Some(String::new())));
        }
        "enroll" => enroll(&mut s, &input)?,
        "recovery" | "recover" => {
            let host = s.host(bearer(headers).context("需要已绑定的主机")?)?;
            local_approval(&mut s, host, action == "recover", &input)?
        }
        _ => {
            let user = s.user(&hash)?;
            if action == "push-key" {
                ensure!(user.trusted, "等待批准");
                json!({"key":app.push.public()})
            } else if action == "push" {
                ensure!(user.trusted, "等待批准");
                crate::push::subscribe(&s, &user.id, &input)?;
                s.notify_browsers(Some(&user.account_id));
                json!({"ok":true})
            } else {
                manage(&mut s, &user, &hash, action, &input)?
            }
        }
    };
    Ok((value, None))
}

fn local_approval(s: &mut Store, host: String, confirm: bool, input: &Value) -> Result<Value> {
    let browser = field(input, "id")?;
    let ts = now();
    let (trusted, auth_version): (bool, i64) =
        s.db.query_row(
            "SELECT d.trusted,u.auth_version FROM devices d JOIN users u ON d.user_id=u.id
         WHERE d.id=? AND d.kind='browser' AND u.admin=0 AND u.disabled=0
         AND (d.trusted OR d.pending_until>?)
         AND EXISTS(SELECT 1 FROM devices WHERE kind='host' AND id=? AND trusted)",
            params![browser, ts, host],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .context("请核对主机配对、普通账号状态和浏览器有效期")?;
    let mut grant = s.grant(browser)?;
    let original = trusted.then_some(grant.expires);
    let pair = (host, browser.to_owned());
    if confirm {
        ensure!(grant.key == key(input)?, "设备身份发生变化");
        let preview = s
            .local_approvals
            .get(&pair)
            .context("请重新核对浏览器指纹")?;
        // Older clients do not echo the deadline they stored locally.
        ensure!(
            preview.confirm_by > ts
                && preview.auth_version == auth_version
                && input
                    .get("expires")
                    .is_none_or(|v| v.as_i64() == Some(preview.expires))
                && (!trusted || grant.expires == preview.expires),
            "授权信息已变化或确认超时，请重新核对浏览器指纹"
        );
        grant.expires = preview.expires;
    } else if !trusted && s.policy.grant_hours > 0 {
        // A retry must preview the same deadline that the CLI saves locally.
        grant.expires = s
            .local_approvals
            .get(&pair)
            .filter(|preview| preview.confirm_by > ts && preview.auth_version == auth_version)
            .map_or(ts + s.policy.grant_hours * 3_600_000, |preview| {
                preview.expires
            });
    }
    s.policy.validate_grant(grant.expires, original)?;
    if confirm {
        let tx = s.db.transaction()?;
        tx.execute(
            "UPDATE devices SET trusted=1,expires=? WHERE id=?",
            params![grant.expires, browser],
        )?;
        tx.execute(
            "INSERT OR REPLACE INTO grants(host,browser,signature) VALUES(?,?,'local')",
            params![pair.0, browser],
        )?;
        tx.commit()?;
        s.local_approvals.remove(&pair);
        s.changed();
    } else {
        // Reading a preview never changes the device's pending deadline.
        s.local_approvals.insert(
            pair,
            LocalApproval {
                expires: grant.expires,
                confirm_by: ts + 300_000,
                auth_version,
            },
        );
    }
    Ok(serde_json::to_value(grant)?)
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
                .map_err(|_| anyhow::anyhow!("用户名或密码错误"))?;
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

async fn authenticate(app: &App, setup: bool, v: Value) -> Result<(String, i64)> {
    // Older clients did not send a username. Only an omitted field selects the legacy account.
    let username = if v.get("username").is_some() {
        username(&v)?
    } else {
        "admin"
    };
    let key = key(&v)?;
    let name = name(&v)?;
    let signer = field(&v, "signer")?;
    let nonce = field(&v, "nonce")?;
    let account: Option<(String, String, i64)> = {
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
                !s.initialized()? && s.setting("setup")? == Some(digest(field(&v, "token")?)),
                "初始化链接无效或已使用"
            );
            None
        } else {
            s.db.query_row(
                "SELECT id,password,auth_version FROM users WHERE username=? AND disabled=0",
                [username],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?
        }
    };
    // Also do the Argon2 work for an unknown name. Never create an account during login.
    let (account_id, existing, auth_version) = match account {
        Some((account_id, encoded, version)) => (account_id, Some(encoded), version),
        None if setup => (id(), None, 0),
        None => {
            password_hash(&v, None).await?;
            bail!("用户名或密码错误");
        }
    };
    let hash = password_hash(&v, existing).await?;
    let mut s = app.lock();
    ensure!(!app.updates.restarting(), "正在重启服务端，请稍后再试");
    // A login can arrive just before the next periodic sweep. Never issue a
    // cookie for an expired approval or pending browser that is about to vanish.
    s.expire();
    let Store {
        db,
        two_factor,
        policy,
        ..
    } = &mut *s;
    let tx = db.transaction()?;
    let verified = if setup {
        ensure!(
            tx.execute(
                "DELETE FROM settings WHERE name='setup' AND value=?",
                [digest(field(&v, "token")?)]
            )? == 1,
            "初始化链接已经使用"
        );
        tx.execute(
            "INSERT INTO users(id,username,password,admin) VALUES(?,?,?,1)",
            params![account_id, username, hash],
        )?;
        false
    } else {
        // Check the current policy and consume the code atomically with the new login.
        let unchanged: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM users WHERE id=? AND disabled=0 AND auth_version=?)",
            params![account_id, auth_version],
            |row| row.get(0),
        )?;
        ensure!(unchanged, "请重新登录");
        two_factor.verify(
            &tx,
            &account_id,
            v["code"].as_str().unwrap_or_default().trim(),
        )?
    };
    let known: Option<String> = tx
        .query_row(
            "SELECT id FROM devices WHERE key=? AND signer=? AND kind='browser' AND user_id=?",
            params![key, signer, account_id],
            |r| r.get(0),
        )
        .optional()?;
    let browser = match known {
        Some(id) => id,
        None => {
            let browser = id();
            let added = tx.execute(
                "INSERT INTO devices(id,name,key,signer,kind,created,user_id,pending_until)
                 VALUES(?,?,?,?,'browser',?,?,?) ON CONFLICT(key) DO NOTHING",
                params![
                    browser,
                    name,
                    key,
                    signer,
                    now(),
                    account_id,
                    policy.pending_until()
                ],
            )?;
            ensure!(
                added == 1,
                "浏览器身份已被使用，请使用独立的浏览器配置登录其他账号"
            );
            browser
        }
    };
    let cookie = token();
    let login = digest(&cookie);
    let age = policy.login_days * 86_400;
    tx.execute(
        "INSERT INTO logins(hash,browser,expires) VALUES(?,?,?)",
        params![login, browser, now() + age * 1000],
    )?;
    if verified
        && tx.query_row("SELECT admin FROM users WHERE id=?", [&account_id], |r| {
            r.get::<_, bool>(0)
        })?
    {
        activate_admin(&tx, &browser, &login)?;
    }
    tx.commit()?;
    s.changed();
    Ok((cookie, age))
}

fn enroll(s: &mut Store, v: &Value) -> Result<Value> {
    s.attempt("enroll", 12)?;
    ensure!(
        v["protocol"] == vibe_protocol::PROTOCOL,
        "配对协议不兼容，请升级服务端和接入端"
    );
    let code = digest(field(v, "code")?.trim().to_uppercase());
    let login: String =
        s.db.query_row(
            "SELECT login FROM pairings WHERE hash=? AND expires>?",
            params![code, now()],
            |r| r.get(0),
        )
        .context("配对码无效或已过期")?;
    s.user(&login)?.require_admin()?;
    let host = id();
    let token = token();
    let tx = s.db.transaction()?;
    tx.execute("DELETE FROM pairings WHERE hash=?", [code])?;
    tx.execute(
        "INSERT INTO devices(id,name,key,signer,kind,created,token,version,account_access,pending_until)
        VALUES(?,?,?,'','host',?,?,?,1,?)",
        params![
            host,
            name(v)?,
            key(v)?,
            now(),
            digest(&token),
            field(v, "version")?,
            s.policy.pending_until()
        ],
    )?;
    tx.commit()?;
    s.changed();
    Ok(serde_json::to_value(Enrollment {
        id: host,
        authority: s.authority.clone(),
        token,
    })?)
}

fn manage(s: &mut Store, user: &User, login: &str, action: &str, v: &Value) -> Result<Value> {
    user.require_admin()?;
    if action == "pair" {
        s.attempt("pair", 10)?;
        let raw = id().to_uppercase();
        let code = format!("{}-{}", &raw[..5], &raw[5..10]);
        let expires = now() + s.policy.pair_minutes * 60_000;
        s.db.execute(
            "INSERT INTO pairings(hash,issuer,expires,login) VALUES(?,?,?,?)",
            params![digest(&code), user.id, expires, login],
        )?;
        return Ok(json!({"code":code,"expires":expires,"authority":s.authority}));
    }
    let target = field(v, "id")?;
    match action {
        "confirm" => {
            let n = s.db.execute(
                "UPDATE devices SET trusted=1 WHERE kind='host' AND id=? AND key=? AND trusted=0 AND pending_until>?",
                params![target, key(v)?, now()],
            )?;
            ensure!(n == 1, "请核对主机身份");
        }
        "approve" => {
            let mut grant = s.grant(target)?;
            let signer = s.grant(&user.id)?.signer;
            let replacing = v["replace"] == true;
            ensure!(target != user.id && grant.valid(), "请重新核对待授权浏览器");
            let original = replacing.then_some(grant.expires);
            grant.expires = v["expires"].as_i64().context("缺少授权期限")?;
            s.policy.validate_grant(grant.expires, original)?;
            let list = v["grants"].as_array().context("请选择主机")?;
            ensure!(!list.is_empty(), "请选择主机");
            let previous = v
                .get("previous")
                .map(|_| field(v, "previous"))
                .transpose()?;
            let tx = s.db.transaction()?;
            let changed = tx.execute(
                "UPDATE devices SET trusted=1,expires=? WHERE id=? AND trusted=? AND kind='browser'
                 AND (trusted OR pending_until>?) AND user_id IN (SELECT id FROM users WHERE admin=0 AND disabled=0
                 AND (?5 IS NULL OR username=?5))",
                params![grant.expires, target, replacing, now(), previous],
            )?;
            ensure!(changed == 1, "请求已处理或账号已更改，请重新核对");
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
                    "INSERT INTO grants(host,browser,signature,issuer) VALUES(?,?,?,?)",
                    params![host, target, &grant.signature, signer],
                )?;
            }
            tx.commit()?;
            // A new host selection supersedes all pending CLI confirmations
            // for this browser, even when the expiry stays unchanged.
            s.local_approvals
                .retain(|(_, browser), _| browser != target);
            if replacing {
                for peer in s.peers.values().filter(|p| p.device == target) {
                    peer.close();
                }
            }
        }
        "revoke" => {
            ensure!(user.id != target, "请用退出登录离开此浏览器");
            s.db.execute("DELETE FROM devices WHERE id=?", [target])?;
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
