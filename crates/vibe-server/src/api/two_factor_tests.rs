use super::*;
use crate::push::Push;
use p256::ecdsa::{Signature, SigningKey, signature::Signer};
use std::{
    path::Path,
    sync::{Arc, Mutex},
};
use totp_rs::Totp;
use vibe_protocol::update::Updater;

fn open(dir: &Path) -> Result<(App, Option<String>)> {
    let (store, setup) = Store::new(dir)?;
    let app = App {
        origin: "https://test.invalid".into(),
        store: Arc::new(Mutex::new(store)),
        push: Arc::new(Push::open(dir, "mailto:test@example.invalid".into())?),
        updates: Updater::new(dir, "vibe-server", Default::default())?,
    };
    Ok((app, setup))
}

// Use the same challenge and device proof as a browser, entirely in a temporary store.
async fn sign_in(
    app: &App,
    device: &SigningKey,
    password: &str,
    setup_token: Option<&str>,
    code: &str,
) -> Result<HeaderMap> {
    sign_in_as(app, "admin", device, password, setup_token, code).await
}

async fn sign_in_as(
    app: &App,
    username: &str,
    device: &SigningKey,
    password: &str,
    setup_token: Option<&str>,
    code: &str,
) -> Result<HeaderMap> {
    let mut headers = HeaderMap::new();
    let challenge = dispatch(app, "challenge", &headers, json!({})).await?.0;
    let nonce = field(&challenge, "nonce")?;
    let signer = B64.encode(device.verifying_key().to_encoded_point(false).as_bytes());
    let key = digest(&signer);
    let proof: Signature = device.sign(format!("vibe-login-v1|{nonce}|{key}").as_bytes());
    let action = if setup_token.is_some() {
        "setup"
    } else {
        "login"
    };
    let body = json!({
        "username": username, "name": "test", "nonce": nonce, "signer": signer, "key": key,
        "proof": B64.encode(proof.to_bytes()), "password": password, "token": setup_token, "code": code,
    });
    let (_, cookie) = dispatch(app, action, &headers, body).await?;
    headers.insert(
        header::COOKIE,
        format!("vibe={}", cookie.context("login")?).parse()?,
    );
    Ok(headers)
}

async fn create_member(app: &App, session: &HeaderMap, password: &str) -> Result<()> {
    dispatch(
        app,
        "create-user",
        session,
        json!({"username":"member", "password":password}),
    )
    .await?;
    Ok(())
}

#[tokio::test]
async fn custom_administrator_keeps_site_initialized_after_restart() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let device = SigningKey::random(&mut OsRng);
    let passphrase = token();
    let username = "工作台.Owner";
    let anonymous = HeaderMap::new();
    let (app, setup) = open(dir.path())?;
    let initial = dispatch(&app, "state", &anonymous, json!({})).await?.0;
    assert_eq!(initial["phase"], "setup");
    let login = sign_in_as(&app, username, &device, &passphrase, setup.as_deref(), "").await?;
    let before = dispatch(&app, "state", &login, json!({})).await?.0;
    assert_eq!(before["username"], username);
    assert_eq!(before["admin"], true);
    drop(app);

    // The site has a user, but neither an account named "admin" nor legacy settings.
    let (app, setup) = open(dir.path())?;
    assert!(setup.is_none());
    let public = dispatch(&app, "state", &anonymous, json!({})).await?.0;
    assert_eq!(public["phase"], "login");
    let login = sign_in_as(&app, username, &device, &passphrase, None, "").await?;
    let after = dispatch(&app, "state", &login, json!({})).await?.0;
    assert_eq!(after["id"], before["id"]);
    assert_eq!(after["phase"], "ready");
    assert_eq!(after["admin"], true);
    assert_eq!(after["twoFactor"], false);
    Ok(())
}

#[tokio::test]
async fn accounts_do_not_share_browser_identity_or_device_privileges() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (app, setup) = open(dir.path())?;
    let admin_key = SigningKey::random(&mut OsRng);
    let member_key = SigningKey::random(&mut OsRng);
    let admin_password = token();
    let password = token();
    let admin = sign_in(&app, &admin_key, &admin_password, setup.as_deref(), "").await?;
    let public = HeaderMap::new();
    let anonymous = dispatch(&app, "state", &public, json!({})).await?.0;
    assert!(anonymous.get("username").is_none());
    assert!(create_member(&app, &public, &password).await.is_err());
    let other_key = SigningKey::random(&mut OsRng);
    let other = sign_in(&app, &other_key, &admin_password, None, "").await?;
    assert!(create_member(&app, &other, &password).await.is_err());
    create_member(&app, &admin, &password).await?;
    assert!(create_member(&app, &admin, &token()).await.is_err());

    // Supply valid credentials but a browser key belonging to a different account.
    assert!(
        sign_in_as(&app, "member", &admin_key, &password, None, "")
            .await
            .is_err()
    );
    assert!(
        sign_in_as(&app, "member", &member_key, &admin_password, None, "")
            .await
            .is_err()
    );
    let member = sign_in_as(&app, "member", &member_key, &password, None, "").await?;
    assert!(
        sign_in(&app, &member_key, &admin_password, None, "")
            .await
            .is_err()
    );
    let state = dispatch(&app, "state", &member, json!({})).await?.0;
    assert_eq!(state["username"], "member");
    assert_eq!(state["phase"], "pending");
    assert_eq!(state["admin"], false);
    let browsers = state["browsers"].as_array().context("browsers")?;
    assert_eq!(browsers.len(), 1);
    assert!(browsers[0]["id"] == state["id"]);
    assert!(dispatch(&app, "pair", &member, json!({})).await.is_err());
    let owner = dispatch(&app, "state", &admin, json!({})).await?.0;
    assert_eq!(owner["admin"], true);
    assert_eq!(owner["username"], "admin");
    assert!(
        owner["browsers"]
            .as_array()
            .context("browsers")?
            .iter()
            .any(|b| b["id"] == state["id"] && b["username"] == "member")
    );
    Ok(())
}

async fn start_binding(app: &App, login: &HeaderMap, password: &str) -> Result<Totp> {
    let binding = dispatch(app, "2fa-start", login, json!({"password":password}))
        .await?
        .0;
    Ok(Totp::from_url(field(&binding, "uri")?)?)
}

async fn enable_binding(app: &App, login: &HeaderMap, totp: &Totp) -> Result<Vec<String>> {
    let code = totp.generate(now() as u64 / 1000).to_string();
    let enabled = dispatch(app, "2fa-enable", login, json!({"code":code}))
        .await?
        .0;
    Ok(serde_json::from_value(enabled["recoveryCodes"].clone())?)
}

#[tokio::test]
async fn concurrent_bindings_recovery_and_session_revocation_are_account_scoped() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (app, setup) = open(dir.path())?;
    let admin_key = SigningKey::random(&mut OsRng);
    let member_key = SigningKey::random(&mut OsRng);
    let admin_password = token();
    let password = token();
    let admin = sign_in(&app, &admin_key, &admin_password, setup.as_deref(), "").await?;
    create_member(&app, &admin, &password).await?;
    let member = sign_in_as(&app, "member", &member_key, &password, None, "").await?;
    assert!(start_binding(&app, &member, &admin_password).await.is_err());
    let first = start_binding(&app, &admin, &admin_password).await?;
    let second = start_binding(&app, &member, &password).await?;
    assert_eq!(second.account_name(), "member@test.invalid");
    let admin_codes = enable_binding(&app, &admin, &first).await?;
    let state = dispatch(&app, "state", &member, json!({})).await?.0;
    assert_eq!(state["twoFactor"], false);
    let other = sign_in_as(&app, "member", &member_key, &password, None, "").await?;

    // A second enrolment must not replace a missing key needed by the first account.
    let key = dir.path().join("two-factor.key");
    let backup = dir.path().join("backup.key");
    std::fs::rename(&key, &backup)?;
    assert!(enable_binding(&app, &member, &second).await.is_err());
    assert!(!key.exists());
    assert!(app.lock().user(&session(&other)).is_ok());
    std::fs::rename(&backup, &key)?;
    let codes = enable_binding(&app, &member, &second).await?;
    assert!(app.lock().user(&session(&other)).is_err());
    assert!(app.lock().user(&session(&admin)).is_ok());

    // Both accounts can use the same time slot with their own authenticator.
    let next = now() as u64 / 1000 + first.step();
    let admin_otp = first.generate(next).to_string();
    let member_otp = second.generate(next).to_string();
    sign_in(&app, &admin_key, &admin_password, None, &admin_otp).await?;
    let extra = sign_in_as(&app, "member", &member_key, &password, None, &member_otp).await?;

    // A rejected recovery code from another account must still work for its owner.
    assert!(
        sign_in_as(
            &app,
            "member",
            &member_key,
            &password,
            None,
            &admin_codes[0]
        )
        .await
        .is_err()
    );
    let recovered = sign_in(&app, &admin_key, &admin_password, None, &admin_codes[0]).await?;
    let wrong = json!({"password":password,"code":admin_codes[1],"username":"admin"});
    assert!(dispatch(&app, "2fa-disable", &member, wrong).await.is_err());
    let disable = json!({"password":password,"code":codes[0]});
    dispatch(&app, "2fa-disable", &member, disable).await?;
    assert!(app.lock().user(&session(&extra)).is_err());
    sign_in_as(&app, "member", &member_key, &password, None, "").await?;
    for login in [&admin, &recovered] {
        let state = dispatch(&app, "state", login, json!({})).await?.0;
        assert_eq!(state["twoFactor"], true);
    }
    assert!(
        sign_in(&app, &admin_key, &admin_password, None, "")
            .await
            .is_err()
    );
    sign_in(&app, &admin_key, &admin_password, None, &admin_codes[1]).await?;
    Ok(())
}

#[tokio::test]
async fn optional_two_factor_login_and_recovery() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (app, setup) = open(dir.path())?;
    let device = SigningKey::random(&mut OsRng);
    let password = token();
    let admin = sign_in(&app, &device, &password, setup.as_deref(), "").await?;
    let other = sign_in(&app, &device, &password, None, "").await?;
    let second_browser =
        sign_in(&app, &SigningKey::random(&mut OsRng), &password, None, "").await?;
    let public = HeaderMap::new();
    assert!(
        dispatch(&app, "state", &public, json!({}))
            .await?
            .0
            .get("twoFactor")
            .is_none()
    );
    assert_eq!(
        dispatch(&app, "state", &second_browser, json!({})).await?.0["twoFactor"],
        false
    );
    assert!(
        dispatch(&app, "2fa-start", &admin, json!({"password":token()}))
            .await
            .is_err()
    );
    let binding = dispatch(
        &app,
        "2fa-start",
        &second_browser,
        json!({"password":password}),
    )
    .await?
    .0;
    let totp = Totp::from_url(field(&binding, "uri")?)?;
    assert!(totp.secret().to_base32() == field(&binding, "secret")?);
    let time = now() as u64 / 1000;
    let bind = json!({"code":totp.generate(time).to_string()});
    assert!(
        dispatch(&app, "2fa-enable", &other, bind.clone())
            .await
            .is_err()
    );
    let enabled = dispatch(&app, "2fa-enable", &second_browser, bind).await?.0;
    let codes = enabled["recoveryCodes"]
        .as_array()
        .context("recovery codes")?;
    assert_eq!(codes.len(), 8);
    assert!(app.lock().user(&session(&admin)).is_err());
    assert!(app.lock().user(&session(&other)).is_err());
    assert!(app.lock().user(&session(&second_browser)).is_ok());
    drop(app);

    // Reload the persisted policy and use the next accepted time slot without sleeping.
    let (app, setup) = open(dir.path())?;
    assert!(setup.is_none());
    assert!(
        dispatch(&app, "state", &public, json!({}))
            .await?
            .0
            .get("twoFactor")
            .is_none()
    );
    assert_eq!(
        dispatch(&app, "state", &second_browser, json!({})).await?.0["twoFactor"],
        true
    );
    assert!(sign_in(&app, &device, &password, None, "").await.is_err());
    let otp = totp.generate(time + totp.step()).to_string();
    let current = sign_in(&app, &device, &password, None, &otp).await?;
    assert!(sign_in(&app, &device, &password, None, &otp).await.is_err());

    let code = codes[0].as_str().context("recovery code")?;
    // A failed login transaction must not consume the user's recovery code.
    {
        let mut store = app.lock();
        let user = store.user(&session(&current))?;
        let Store { db, two_factor, .. } = &mut *store;
        let tx = db.transaction()?;
        assert!(two_factor.verify(&tx, &user.account_id, code)?);
        tx.rollback()?;
    }
    // A missing key must leave the site protected while allowing recovery.
    std::fs::remove_file(dir.path().join("two-factor.key"))?;
    assert!(sign_in(&app, &device, &password, None, &otp).await.is_err());
    let recovered = sign_in(
        &app,
        &device,
        &password,
        None,
        &code.replace('-', "").to_lowercase(),
    )
    .await?;
    assert!(sign_in(&app, &device, &password, None, code).await.is_err());
    let disable = json!({"password":password, "code":codes[1]});
    assert!(
        dispatch(
            &app,
            "2fa-disable",
            &recovered,
            json!({"password":token(),"code":codes[1]})
        )
        .await
        .is_err()
    );
    assert!(
        dispatch(
            &app,
            "2fa-disable",
            &recovered,
            json!({"password":password})
        )
        .await
        .is_err()
    );
    dispatch(&app, "2fa-disable", &recovered, disable).await?;
    assert!(app.lock().user(&session(&current)).is_err());
    assert!(app.lock().user(&session(&recovered)).is_ok());
    assert_eq!(
        dispatch(&app, "state", &recovered, json!({})).await?.0["twoFactor"],
        false
    );
    sign_in(&app, &device, &password, None, "").await?;
    Ok(())
}

#[tokio::test]
async fn authenticator_labels_distinguish_sites_on_different_ports() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (app, setup) = open(dir.path())?;
    let admin = sign_in(
        &app,
        &SigningKey::random(&mut OsRng),
        &token(),
        setup.as_deref(),
        "",
    )
    .await?;
    let login = session(&admin);
    let mut store = app.lock();
    for port in [8787, 8788] {
        let origin = format!("http://127.0.0.1:{port}");
        let binding = store.configure_two_factor("2fa-start", &login, &origin, "")?;
        let totp = Totp::from_url(field(&binding, "uri")?)?;
        assert_eq!(totp.account_name(), format!("admin@127.0.0.1 ({port})"));
    }
    Ok(())
}

#[tokio::test]
async fn pending_binding_expires_or_is_cancelled_without_changing_policy() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (app, setup) = open(dir.path())?;
    let admin = sign_in(
        &app,
        &SigningKey::random(&mut OsRng),
        &token(),
        setup.as_deref(),
        "",
    )
    .await?;
    let origin = "https://test.invalid";
    let login = session(&admin);
    let mut store = app.lock();
    let user = store.user(&login)?;
    for cancel in [true, false] {
        let binding = store.configure_two_factor("2fa-start", &login, origin, "")?;
        let totp = Totp::from_url(field(&binding, "uri")?)?;
        let code = totp.generate(now() as u64 / 1000).to_string();
        if cancel {
            store.two_factor.cancel(&login);
        } else {
            store
                .two_factor
                .expire(binding["expires"].as_i64().context("expiry")?);
        }
        assert!(
            store
                .configure_two_factor("2fa-enable", &login, origin, &code)
                .is_err()
        );
        assert!(!store.has_two_factor(&user.account_id)?);
        assert!(!dir.path().join("two-factor.key").exists());
    }
    Ok(())
}
