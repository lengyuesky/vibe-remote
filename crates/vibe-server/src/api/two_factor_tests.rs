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
        "name": "test", "nonce": nonce, "signer": signer, "key": key,
        "proof": B64.encode(proof.to_bytes()), "password": password, "token": setup_token, "code": code,
    });
    let (_, cookie) = dispatch(app, action, &headers, body).await?;
    headers.insert(
        header::COOKIE,
        format!("vibe={}", cookie.context("login")?).parse()?,
    );
    Ok(headers)
}

#[tokio::test]
async fn optional_two_factor_login_and_recovery() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (app, setup) = open(dir.path())?;
    let device = SigningKey::random(&mut OsRng);
    let password = token();
    let admin = sign_in(&app, &device, &password, setup.as_deref(), "").await?;
    let other = sign_in(&app, &device, &password, None, "").await?;
    let guest = sign_in(&app, &SigningKey::random(&mut OsRng), &password, None, "").await?;
    let public = HeaderMap::new();
    assert_eq!(
        dispatch(&app, "state", &public, json!({})).await?.0["twoFactor"],
        false
    );
    assert!(
        dispatch(&app, "2fa-start", &guest, json!({"password":password}))
            .await
            .is_err()
    );
    assert!(
        dispatch(&app, "2fa-start", &admin, json!({"password":token()}))
            .await
            .is_err()
    );
    let binding = dispatch(&app, "2fa-start", &admin, json!({"password":password}))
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
    let enabled = dispatch(&app, "2fa-enable", &admin, bind).await?.0;
    let codes = enabled["recoveryCodes"]
        .as_array()
        .context("recovery codes")?;
    assert_eq!(codes.len(), 8);
    assert!(app.lock().user(&session(&admin)).is_ok());
    assert!(app.lock().user(&session(&other)).is_err());
    assert!(app.lock().user(&session(&guest)).is_err());
    drop(app);

    // Reload the persisted policy and use the next accepted time slot without sleeping.
    let (app, setup) = open(dir.path())?;
    assert!(setup.is_none());
    assert_eq!(
        dispatch(&app, "state", &public, json!({})).await?.0["twoFactor"],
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
        let Store { db, two_factor, .. } = &mut *store;
        let tx = db.transaction()?;
        assert!(two_factor.verify(&tx, code)?);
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
        dispatch(&app, "state", &public, json!({})).await?.0["twoFactor"],
        false
    );
    sign_in(&app, &device, &password, None, "").await?;
    Ok(())
}

#[test]
fn authenticator_labels_distinguish_sites_on_different_ports() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (mut store, _) = Store::new(dir.path())?;
    let login = digest(token());
    for port in [8787, 8788] {
        let origin = format!("http://127.0.0.1:{port}");
        let binding = store.configure_two_factor("2fa-start", &login, &origin, "")?;
        let totp = Totp::from_url(field(&binding, "uri")?)?;
        assert_eq!(totp.account_name(), format!("admin@127.0.0.1 ({port})"));
    }
    Ok(())
}

#[test]
fn pending_binding_expires_or_is_cancelled_without_changing_policy() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (mut store, _) = Store::new(dir.path())?;
    let origin = "https://test.invalid";
    let login = digest(token());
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
        assert!(store.setting("two_factor")?.is_none());
        assert!(!dir.path().join("two-factor.key").exists());
    }
    Ok(())
}
