use super::{test_support::*, *};
use p256::ecdsa::{Signature, SigningKey, signature::Signer};
use std::path::Path;
use vibe_protocol::Grant;

async fn state(app: &App, headers: &HeaderMap) -> Result<Value> {
    Ok(dispatch(app, "state", headers, json!({})).await?.0)
}

async fn site(dir: &Path) -> Result<(App, HeaderMap, SigningKey)> {
    let (app, setup) = open(dir)?;
    let device = SigningKey::random(&mut OsRng);
    let passphrase = token();
    let admin = sign_in(&app, &device, &passphrase, setup.as_deref(), "").await?;
    let restricted = state(&app, &admin).await?;
    for key in ["policy", "deployment", "accounts", "preferences"] {
        assert!(restricted.get(key).is_none());
    }
    let factor = start_binding(&app, &admin, &passphrase).await?;
    enable_binding(&app, &admin, &factor).await?;
    Ok((app, admin, device))
}

async fn pair_host(app: &App, admin: &HeaderMap, pair: &Value) -> Result<Enrollment> {
    let key = digest(token());
    let body = json!({
        "name":"host", "key":key, "code":pair["code"], "version":vibe_protocol::VERSION,
        "protocol":vibe_protocol::PROTOCOL
    });
    let result = dispatch(app, "enroll", &HeaderMap::new(), body).await?.0;
    let host: Enrollment = serde_json::from_value(result)?;
    dispatch(app, "confirm", admin, json!({"id":host.id,"key":key})).await?;
    Ok(host)
}

fn approval(
    app: &App,
    signer: &SigningKey,
    browser: &str,
    host: &str,
    expires: i64,
) -> Result<Value> {
    let store = app.lock();
    let mut grant = store.grant(browser)?;
    grant.expires = expires;
    let key: String = store
        .db
        .query_row("SELECT key FROM devices WHERE id=?", [host], |r| r.get(0))?;
    let sig: Signature = signer.sign(grant.payload(host, &key).as_bytes());
    Ok(json!({"id":browser,"expires":expires,
        "grants":[{"host":host,"signature":B64.encode(sig.to_bytes())}]}))
}

fn deadlines(app: &App, login: &HeaderMap) -> Result<(i64, i64)> {
    Ok(app.lock().db.query_row(
        "SELECT l.expires,d.pending_until FROM logins l JOIN devices d ON d.id=l.browser WHERE l.hash=?",
        [session(login)], |r| Ok((r.get(0)?, r.get(1)?)),
    )?)
}

#[tokio::test]
async fn repeated_browser_logins_keep_their_own_expiry_and_renew_expired_requests() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (app, admin, signer) = site(dir.path()).await?;
    let pair = dispatch(&app, "pair", &admin, json!({})).await?.0;
    let host = pair_host(&app, &admin, &pair).await?;
    let passphrase = token();
    create_member(&app, &admin, &passphrase).await?;
    let device = SigningKey::random(&mut OsRng);
    let login = || sign_in_as(&app, "member", &device, &passphrase, None, "");
    let old = login().await?;
    let user = app.lock().user(&session(&old))?;
    let body = approval(&app, &signer, &user.id, &host.id, 0)?;
    dispatch(&app, "approve", &admin, body).await?;
    let mut policy = state(&app, &admin).await?["policy"].clone();
    policy["loginDays"] = json!(1);
    dispatch(&app, "settings", &admin, json!({"policy":policy})).await?;
    let fresh = login().await?;
    assert!(deadlines(&app, &old)?.0 > deadlines(&app, &fresh)?.0);
    for headers in [&old, &fresh] {
        let current = state(&app, headers).await?;
        assert_eq!(current["loginDevices"][0]["current"], true);
        assert_eq!(
            current["loginDevices"][0]["expires"],
            deadlines(&app, headers)?.0
        );
    }
    // A browser may have lost its previous cookie without losing its identity.
    // Explicit logout must leave no active login for push delivery.
    dispatch(&app, "logout", &fresh, json!({})).await?;
    for headers in [&old, &fresh] {
        assert_eq!(state(&app, headers).await?["phase"], "login");
    }
    assert!(app.lock().authorized(&host.id, &user.id));
    let owner = state(&app, &admin).await?;
    let browser = owner["browsers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["id"] == user.id)
        .context("browser")?;
    assert_eq!(browser["loggedIn"], false);
    let current = login().await?;
    assert_eq!(state(&app, &current).await?["phase"], "ready");
    // Replaying a logged-out cookie must not sign out a newer session.
    dispatch(&app, "logout", &old, json!({})).await?;
    assert_eq!(state(&app, &current).await?["id"], user.id);
    // Reauthenticate before the background timer gets a chance to run.
    let mut previous = user.id;
    for sql in [
        "UPDATE devices SET expires=? WHERE id=?",
        "UPDATE devices SET pending_until=? WHERE id=?",
    ] {
        app.lock().db.execute(sql, params![now(), previous])?;
        let owner = state(&app, &admin).await?;
        assert!(
            owner["browsers"]
                .as_array()
                .unwrap()
                .iter()
                .all(|b| b["id"] != previous),
            "expired browsers should disappear before the next sweep"
        );
        let renewed = login().await?;
        let pending = state(&app, &renewed).await?;
        assert_eq!(pending["phase"], "pending");
        assert_ne!(pending["id"], previous);
        assert!(!app.lock().authorized(&host.id, &previous));
        previous = field(&pending, "id")?.to_string();
    }
    Ok(())
}

#[tokio::test]
async fn notification_options_persist_per_browser_and_reset_without_delivery() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (app, admin, _) = site(dir.path()).await?;
    let settings = json!({
        "endpoint":"https://web.push.apple.com/test",
        "kinds":["offline","question"], "silent":true,
        "quiet":{"start":1320,"end":420,"offset":480}
    });
    dispatch(&app, "push", &admin, settings.clone()).await?;
    let mut duplicated = settings.clone();
    duplicated["kinds"] = json!(["complete", "complete"]);
    assert!(dispatch(&app, "push", &admin, duplicated).await.is_err());
    for invalid in [
        json!({"start":420,"end":420,"offset":0}),
        json!({"start":-1,"end":100,"offset":0}),
        json!({"start":0,"end":1440,"offset":0}),
        json!({"start":0,"end":1,"offset":900}),
    ] {
        let mut body = settings.clone();
        body["quiet"] = invalid;
        assert!(dispatch(&app, "push", &admin, body).await.is_err());
    }
    drop(app);
    let (app, _) = open(dir.path())?;
    let current = state(&app, &admin).await?;
    assert_eq!(current["pushKinds"], settings["kinds"]);
    assert_eq!(current["pushSilent"], true);
    assert_eq!(current["pushQuiet"], settings["quiet"]);
    assert!(current.get("endpoint").is_none());
    let public = state(&app, &HeaderMap::new()).await?;
    assert!(public.get("pushKinds").is_none());
    dispatch(&app, "push", &admin, json!({"kinds":[]})).await?;
    let cleared = state(&app, &admin).await?;
    assert_eq!(cleared["pushKinds"], json!([]));
    assert_eq!(cleared["pushSilent"], false);
    assert!(cleared["pushQuiet"].is_null());
    Ok(())
}

#[tokio::test]
async fn policy_persists_and_only_new_records_use_changed_lifetimes() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (app, admin, _) = site(dir.path()).await?;
    let before = state(&app, &admin).await?;
    assert_eq!(before["deployment"]["origin"], app.origin);
    let initial = &before["policy"];
    assert_eq!(initial["loginDays"], 30);
    assert_eq!(initial["pairMinutes"], 5);
    assert_eq!(initial["pendingHours"], 24);
    assert_eq!(initial["grantHours"], 0);
    let old_pair = dispatch(&app, "pair", &admin, json!({})).await?.0;
    let passphrase = token();
    create_member(&app, &admin, &passphrase).await?;
    let first = sign_in_as(
        &app,
        "member",
        &SigningKey::random(&mut OsRng),
        &passphrase,
        None,
        "",
    )
    .await?;
    let old_deadlines = deadlines(&app, &first)?;
    for (key, value) in [
        ("name", json!("  ")),
        ("loginDays", json!(0)),
        ("pairMinutes", json!(61)),
        ("pendingHours", json!(-1)),
        ("allowPermanent", json!(false)),
        ("grantHours", json!(8761)),
        ("agent", json!("custom")),
    ] {
        let mut bad = initial.clone();
        bad[key] = value;
        assert!(
            dispatch(&app, "settings", &admin, json!({"policy":bad}))
                .await
                .is_err()
        );
    }
    let policy = json!({"name":"示例站点","welcome":"欢迎","announcement":"公告","autoCheck":true,
        "loginDays":2,"pendingHours":3,"pairMinutes":7,"grantHours":11,"allowPermanent":false});
    let request = json!({"policy":policy,"previous":initial});
    dispatch(&app, "settings", &admin, request.clone()).await?;
    assert!(dispatch(&app, "settings", &admin, request).await.is_err());
    assert_eq!(old_deadlines, deadlines(&app, &first)?);
    let pair_expiry: i64 = app
        .lock()
        .db
        .query_row("SELECT expires FROM pairings", [], |r| r.get(0))?;
    assert_eq!(old_pair["expires"], pair_expiry);
    let ts = now();
    let pair = dispatch(&app, "pair", &admin, json!({})).await?.0;
    let expires = pair["expires"].as_i64().context("pair expiry")?;
    assert!((ts..=now()).contains(&(expires - 420_000)));
    let host = pair_host(&app, &admin, &old_pair).await?;
    let pending: i64 = app.lock().db.query_row(
        "SELECT pending_until FROM devices WHERE id=?",
        [&host.id],
        |r| r.get(0),
    )?;
    assert!((ts..=now()).contains(&(pending - 10_800_000)));
    let second = sign_in_as(
        &app,
        "member",
        &SigningKey::random(&mut OsRng),
        &passphrase,
        None,
        "",
    )
    .await?;
    let deadlines_new = deadlines(&app, &second)?;
    assert!((ts..=now()).contains(&(deadlines_new.0 - 172_800_000)));
    assert!((ts..=now()).contains(&(deadlines_new.1 - 10_800_000)));
    let marker = dir.path().join("auto-check");
    assert!(marker.is_file());
    drop(app);
    std::fs::remove_file(&marker)?;
    let (app, setup) = open(dir.path())?;
    assert!(setup.is_none() && marker.is_file());
    assert_eq!(state(&app, &admin).await?["policy"], policy);
    assert_eq!(old_deadlines, deadlines(&app, &first)?);
    let public = state(&app, &HeaderMap::new()).await?;
    assert_eq!(
        public["site"],
        json!({"name":"示例站点","welcome":"欢迎","announcement":"公告"})
    );
    assert!(public.get("policy").is_none() && public.get("deployment").is_none());
    dispatch(&app, "update", &admin, json!({"op":"auto","enabled":false})).await?;
    assert!(!marker.exists());
    assert_eq!(state(&app, &admin).await?["policy"]["autoCheck"], false);
    Ok(())
}

#[tokio::test]
async fn preferences_are_account_scoped_and_devices_can_be_signed_out_individually() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (app, admin, signer) = site(dir.path()).await?;
    let pair = dispatch(&app, "pair", &admin, json!({})).await?.0;
    let host = pair_host(&app, &admin, &pair).await?;
    let passphrase = token();
    create_member(&app, &admin, &passphrase).await?;
    let first = sign_in_as(
        &app,
        "member",
        &SigningKey::random(&mut OsRng),
        &passphrase,
        None,
        "",
    )
    .await?;
    let second = sign_in_as(
        &app,
        "member",
        &SigningKey::random(&mut OsRng),
        &passphrase,
        None,
        "",
    )
    .await?;
    let user = app.lock().user(&session(&first))?;
    let other = app.lock().user(&session(&second))?;
    let owner = state(&app, &admin).await?;
    let patch =
        json!({"accountId":user.account_id,"preferences":{"theme":"dark","editorIndent":4}});
    let rename = json!({"previous":"member","username":"成员-2","currentPassword":passphrase});
    assert!(
        dispatch(&app, "change-username", &first, rename.clone())
            .await
            .is_err()
    );
    assert!(
        dispatch(&app, "preferences", &first, patch.clone())
            .await
            .is_err()
    );
    for browser in [&user.id, &other.id] {
        let body = approval(&app, &signer, browser, &host.id, 0)?;
        dispatch(&app, "approve", &admin, body).await?;
    }
    assert!(
        dispatch(&app, "settings", &first, json!({"policy":owner["policy"]}))
            .await
            .is_err()
    );
    assert!(
        dispatch(
            &app,
            "manage-user",
            &first,
            json!({"id":user.account_id,"op":"logout"})
        )
        .await
        .is_err()
    );
    assert!(
        dispatch(&app, "preferences", &admin, patch.clone())
            .await
            .is_err()
    );
    dispatch(&app, "preferences", &first, patch).await?;
    dispatch(
        &app,
        "preferences",
        &second,
        json!({"accountId":user.account_id,"preferences":{"autoScroll":false}}),
    )
    .await?;
    for bad in [
        json!({"theme":"light","password":"excluded"}),
        json!({"zoom":130}),
        json!({"editorIndent":0}),
        json!({"defaultAgent":"other"}),
        json!({"autoScroll":1}),
    ] {
        let invalid = json!({"accountId":user.account_id,"preferences":bad});
        assert!(
            dispatch(&app, "preferences", &first, invalid)
                .await
                .is_err()
        );
    }
    let expected = json!({"theme":"dark","editorIndent":4,"autoScroll":false});
    let one = state(&app, &first).await?;
    assert_eq!(one["preferences"], expected);
    assert_eq!(one["loginDevices"].as_array().context("devices")?.len(), 2);
    for key in ["policy", "deployment", "accounts"] {
        assert!(one.get(key).is_none());
    }
    assert_eq!(state(&app, &admin).await?["preferences"], json!({}));
    for id in [&one["id"], &owner["id"]] {
        assert!(
            dispatch(&app, "logout-device", &first, json!({"id":id}))
                .await
                .is_err()
        );
    }
    let binding = start_binding(&app, &second, &passphrase).await?;
    let mut replacement = approval(&app, &signer, &other.id, &host.id, now() + 3_600_000)?;
    replacement["replace"] = json!(true);
    replacement["previous"] = json!("member");
    dispatch(&app, "change-username", &first, rename).await?;
    assert!(enable_binding(&app, &second, &binding).await.is_err());
    assert!(
        dispatch(&app, "approve", &admin, replacement.clone())
            .await
            .is_err()
    );
    assert_eq!(app.lock().grant(&other.id)?.expires, 0);
    let stale = json!({"id":user.account_id,"op":"reset","previous":"member","password":token()});
    assert!(dispatch(&app, "manage-user", &admin, stale).await.is_err());
    let renamed = state(&app, &second).await?;
    assert_eq!(renamed["preferences"], expected);
    assert_eq!(renamed["username"], "成员-2");
    assert_eq!(renamed["accountId"], user.account_id);
    assert_eq!(renamed["admin"], false);
    assert_eq!(renamed["hosts"][0]["id"], host.id);
    assert_eq!(
        state(&app, &first).await?["loginDevices"],
        one["loginDevices"]
    );
    assert!(app.lock().authorized(&host.id, &user.id));
    replacement["previous"] = renamed["username"].clone();
    dispatch(&app, "approve", &admin, replacement.clone()).await?;
    assert_eq!(app.lock().grant(&other.id)?.expires, replacement["expires"]);
    dispatch(&app, "logout-device", &first, json!({"id":other.id})).await?;
    assert!(app.lock().user(&session(&second)).is_err());
    assert!(app.lock().authorized(&host.id, &other.id));
    drop(app);
    let (app, _) = open(dir.path())?;
    assert_eq!(state(&app, &first).await?["preferences"], expected);
    assert!(app.lock().user(&session(&admin))?.admin);
    Ok(())
}

#[tokio::test]
async fn changing_username_keeps_account_devices_and_two_factor() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (app, setup) = open(dir.path())?;
    let device = SigningKey::random(&mut OsRng);
    let passphrase = token();
    let first = sign_in(&app, &device, &passphrase, setup.as_deref(), "").await?;
    let new_name = "账户.Owner-2";
    let request = json!({"username":new_name,"currentPassword":passphrase,"previous":"admin"});
    assert!(
        dispatch(&app, "change-username", &first, request.clone())
            .await
            .is_err()
    );
    let factor = start_binding(&app, &first, &passphrase).await?;
    let codes = enable_binding(&app, &first, &factor).await?;
    let other = SigningKey::random(&mut OsRng);
    let second = sign_in(&app, &other, &passphrase, None, &codes[0]).await?;
    create_member(&app, &first, &token()).await?;
    for invalid in [
        json!({"username":"a b","currentPassword":passphrase}),
        json!({"username":"过".repeat(33),"currentPassword":passphrase}),
        json!({"username":new_name}),
        json!({"username":"admin","currentPassword":passphrase}),
        json!({"username":"member","currentPassword":passphrase}),
        json!({"username":new_name,"currentPassword":token()}),
    ] {
        assert!(
            dispatch(&app, "change-username", &first, invalid)
                .await
                .is_err()
        );
    }
    let before = state(&app, &first).await?;
    assert_eq!(before["username"], "admin");
    let pair = dispatch(&app, "pair", &first, json!({})).await?.0;
    dispatch(&app, "change-username", &first, request).await?;
    let stale = json!({"previous":"admin","username":"stale","currentPassword":passphrase});
    assert!(
        dispatch(&app, "change-username", &second, stale)
            .await
            .is_err()
    );
    let host = pair_host(&app, &first, &pair).await?;
    for login in [&first, &second] {
        let snapshot = state(&app, login).await?;
        assert_eq!(snapshot["username"], new_name);
        assert_eq!(snapshot["accountId"], before["accountId"]);
        assert_eq!(snapshot["admin"], true);
        assert_eq!(snapshot["hosts"][0]["id"], host.id);
    }
    drop(app);
    let (app, _) = open(dir.path())?;
    assert!(
        sign_in(&app, &device, &passphrase, None, &codes[1])
            .await
            .is_err()
    );
    assert!(
        sign_in_as(&app, new_name, &device, &passphrase, None, "")
            .await
            .is_err()
    );
    let login = sign_in_as(&app, new_name, &device, &passphrase, None, &codes[1]).await?;
    let after = state(&app, &login).await?;
    for field in ["accountId", "id", "twoFactor", "admin", "phase"] {
        assert_eq!(after[field], before[field]);
    }
    assert!(app.lock().authorized(&host.id, field(&after, "id")?));

    // The old name is available again. Even "admin" carries no role, browser or grant.
    let fresh_password = token();
    let create = json!({"username":"admin","password":fresh_password});
    dispatch(&app, "create-user", &login, create).await?;
    assert!(
        sign_in(&app, &device, &fresh_password, None, "")
            .await
            .is_err()
    );
    let fresh_device = SigningKey::random(&mut OsRng);
    let fresh = sign_in(&app, &fresh_device, &fresh_password, None, "").await?;
    let member = app.lock().user(&session(&fresh))?;
    assert_ne!(member.account_id, before["accountId"]);
    assert_ne!(member.id, before["id"]);
    assert!(!member.admin_account && !member.trusted);
    assert!(!app.lock().authorized(&host.id, &member.id));
    let pending = state(&app, &fresh).await?;
    assert_eq!(pending["phase"], "pending");
    assert_eq!(pending["twoFactor"], false);
    assert_eq!(pending["hosts"], json!([]));
    let owner = state(&app, &login).await?;
    assert_eq!(owner["username"], new_name);
    assert_eq!(owner["admin"], true);
    assert_eq!(owner["hosts"][0]["id"], host.id);
    Ok(())
}

#[tokio::test]
async fn member_lifecycle_preserves_authorizations_and_revokes_logins() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (app, admin, signer) = site(dir.path()).await?;
    let pair = dispatch(&app, "pair", &admin, json!({})).await?.0;
    let host = pair_host(&app, &admin, &pair).await?;
    let passphrase = token();
    let device = SigningKey::random(&mut OsRng);
    create_member(&app, &admin, &passphrase).await?;
    let member = sign_in_as(&app, "member", &device, &passphrase, None, "").await?;
    let user = app.lock().user(&session(&member))?;
    let body = approval(&app, &signer, &user.id, &host.id, 0)?;
    dispatch(&app, "approve", &admin, body).await?;
    let duplicate = sign_in_as(&app, "member", &device, &passphrase, None, "").await?;
    let changed = token();
    let invalid = json!({"currentPassword":token(),"password":changed});
    assert!(
        dispatch(&app, "change-password", &member, invalid)
            .await
            .is_err()
    );
    let current = json!({"currentPassword":passphrase,"password":changed});
    dispatch(&app, "change-password", &member, current).await?;
    assert!(app.lock().user(&session(&duplicate)).is_err());
    assert!(app.lock().user(&session(&member))?.trusted);
    let owner = state(&app, &admin).await?;
    let disabled = json!({"op":"disable","id":owner["accountId"]});
    assert!(
        dispatch(&app, "manage-user", &admin, disabled)
            .await
            .is_err()
    );
    let action = |op: &str| json!({"op":op,"id":user.account_id});
    dispatch(&app, "manage-user", &admin, action("disable")).await?;
    assert!(app.lock().user(&session(&member)).is_err());
    assert!(!app.lock().authorized(&host.id, &user.id));
    assert!(app.lock().grants(&host.id)?.iter().all(|g| g.admin));
    assert!(
        sign_in_as(&app, "member", &device, &changed, None, "")
            .await
            .is_err()
    );
    dispatch(&app, "manage-user", &admin, action("enable")).await?;
    assert!(app.lock().authorized(&host.id, &user.id));
    assert!(app.lock().user(&session(&member)).is_err());
    let fresh = sign_in_as(&app, "member", &device, &changed, None, "").await?;
    dispatch(&app, "manage-user", &admin, action("logout")).await?;
    assert!(app.lock().user(&session(&fresh)).is_err());
    let again = sign_in_as(&app, "member", &device, &changed, None, "").await?;
    let factor = start_binding(&app, &again, &changed).await?;
    let codes = enable_binding(&app, &again, &factor).await?;
    let reset = token();
    let mut op = action("reset");
    op["password"] = json!(reset);
    dispatch(&app, "manage-user", &admin, op).await?;
    assert!(app.lock().user(&session(&again)).is_err());
    assert!(
        sign_in_as(&app, "member", &device, &reset, None, "")
            .await
            .is_err()
    );
    let restored = sign_in_as(&app, "member", &device, &reset, None, &codes[0]).await?;
    assert!(app.lock().user(&session(&restored))?.trusted);
    assert!(app.lock().user(&session(&admin))?.admin);
    Ok(())
}

#[tokio::test]
async fn host_and_browser_approvals_both_observe_grant_policy() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (app, admin, signer) = site(dir.path()).await?;
    let pair = dispatch(&app, "pair", &admin, json!({})).await?.0;
    let host = pair_host(&app, &admin, &pair).await?;
    let mut headers = HeaderMap::new();
    headers.insert(
        header::AUTHORIZATION,
        format!("Bearer {}", host.token).parse()?,
    );
    let passphrase = token();
    create_member(&app, &admin, &passphrase).await?;
    let first = sign_in_as(
        &app,
        "member",
        &SigningKey::random(&mut OsRng),
        &passphrase,
        None,
        "",
    )
    .await?;
    let known = app.lock().user(&session(&first))?;
    let body = approval(&app, &signer, &known.id, &host.id, 0)?;
    dispatch(&app, "approve", &admin, body).await?;
    let login = sign_in_as(
        &app,
        "member",
        &SigningKey::random(&mut OsRng),
        &passphrase,
        None,
        "",
    )
    .await?;
    let user = app.lock().user(&session(&login))?;
    let request = json!({"id":user.id,"key":app.lock().grant(&user.id)?.key});
    let preview = dispatch(&app, "recovery", &headers, request.clone())
        .await?
        .0;
    assert_eq!(preview["expires"], 0);
    let mut policy = state(&app, &admin).await?["policy"].clone();
    policy["allowPermanent"] = json!(false);
    policy["grantHours"] = json!(6);
    dispatch(&app, "settings", &admin, json!({"policy":policy})).await?;
    assert!(app.lock().authorized(&host.id, &known.id));
    assert_eq!(app.lock().grant(&known.id)?.expires, 0);
    assert!(
        dispatch(&app, "recover", &headers, request.clone())
            .await
            .is_err()
    );
    let body = approval(&app, &signer, &user.id, &host.id, 0)?;
    assert!(dispatch(&app, "approve", &admin, body).await.is_err());
    let ts = now();
    let preview: Grant = serde_json::from_value(
        dispatch(&app, "recovery", &headers, request.clone())
            .await?
            .0,
    )?;
    assert!((ts..=now()).contains(&(preview.expires - 21_600_000)));
    assert!(!app.lock().authorized(&host.id, &user.id));
    let retry = dispatch(&app, "recovery", &headers, request.clone())
        .await?
        .0;
    assert_eq!(retry["expires"], preview.expires);
    // A stale confirmation must not use up a newer preview.
    let mut confirmation = request.clone();
    confirmation["expires"] = json!(0);
    assert!(
        dispatch(&app, "recover", &headers, confirmation.clone())
            .await
            .is_err()
    );
    assert!(!app.lock().authorized(&host.id, &user.id));
    confirmation["expires"] = json!(preview.expires);
    let confirmed: Grant =
        serde_json::from_value(dispatch(&app, "recover", &headers, confirmation).await?.0)?;
    assert_eq!(preview, confirmed);
    assert!(app.lock().authorized(&host.id, &user.id));
    assert_eq!(app.lock().grant(&user.id)?.expires, preview.expires);
    // Replacing the host list need not change the expiry. A local preview
    // from before this change must not restore a host just removed by the admin.
    let pair = dispatch(&app, "pair", &admin, json!({})).await?.0;
    let other = pair_host(&app, &admin, &pair).await?;
    dispatch(&app, "recovery", &headers, request.clone()).await?;
    let mut replacement = approval(&app, &signer, &user.id, &other.id, preview.expires)?;
    replacement["replace"] = json!(true);
    dispatch(&app, "approve", &admin, replacement).await?;
    assert!(
        dispatch(&app, "recover", &headers, request.clone())
            .await
            .is_err()
    );
    assert!(!app.lock().authorized(&host.id, &user.id));
    assert!(app.lock().authorized(&other.id, &user.id));
    let third = sign_in_as(
        &app,
        "member",
        &SigningKey::random(&mut OsRng),
        &passphrase,
        None,
        "",
    )
    .await?;
    let pending = app.lock().user(&session(&third))?;
    app.lock().db.execute(
        "UPDATE devices SET pending_until=? WHERE id=?",
        params![now(), pending.id],
    )?;
    let approval = approval(&app, &signer, &pending.id, &host.id, now() + 3_600_000)?;
    assert!(dispatch(&app, "approve", &admin, approval).await.is_err());
    let devices = state(&app, &login).await?["loginDevices"].clone();
    assert!(
        devices
            .as_array()
            .unwrap()
            .iter()
            .all(|d| d["id"] != pending.id)
    );
    assert!(
        dispatch(&app, "recovery", &headers, json!({"id":pending.id}))
            .await
            .is_err()
    );
    app.lock().expire();
    assert!(app.lock().grant(&pending.id).is_err());
    dispatch(&app, "recovery", &headers, request.clone()).await?;
    let disable = json!({"op":"disable","id":user.account_id});
    dispatch(&app, "manage-user", &admin, disable).await?;
    assert!(
        dispatch(&app, "recovery", &headers, request.clone())
            .await
            .is_err()
    );
    let enable = json!({"op":"enable","id":user.account_id});
    dispatch(&app, "manage-user", &admin, enable).await?;
    assert!(dispatch(&app, "recover", &headers, request).await.is_err());
    assert!(!app.lock().authorized(&host.id, &user.id));
    Ok(())
}
