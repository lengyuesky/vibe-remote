use super::*;
use crate::push::Push;
use p256::ecdsa::{Signature, SigningKey, signature::Signer};
use std::{
    path::Path,
    sync::{Arc, Mutex},
};
use totp_rs::Totp;
use vibe_protocol::update::Updater;

pub(super) fn open(dir: &Path) -> Result<(App, Option<String>)> {
    let (store, setup) = Store::new(dir)?;
    let app = App {
        origin: "https://test.invalid".into(),
        deployment: json!({"origin":"https://test.invalid","listen":"127.0.0.1:8787","tls":false,"dataDir":dir}),
        store: Arc::new(Mutex::new(store)),
        push: Arc::new(Push::open(dir, "mailto:test@example.invalid".into())?),
        updates: Updater::new(dir, "vibe-server", crate::SERVER_VERSION, Default::default())?,
    };
    Ok((app, setup))
}

// Use the same challenge and device proof as a browser, entirely in a temporary store.
pub(super) async fn sign_in(
    app: &App,
    device: &SigningKey,
    password: &str,
    setup_token: Option<&str>,
    code: &str,
) -> Result<HeaderMap> {
    sign_in_as(app, "admin", device, password, setup_token, code).await
}

pub(super) async fn sign_in_as(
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
    headers.insert(header::ORIGIN, app.origin.parse()?);
    let response = http(
        State(app.clone()),
        axum::extract::Path(action.into()),
        headers.clone(),
        Json(body),
    )
    .await;
    ensure!(response.status().is_success(), "登录失败");
    let cookie = response.headers()[header::SET_COOKIE].to_str()?;
    let (pair, options) = cookie.split_once("; ").context("登录 Cookie 无效")?;
    let age = app.lock().policy.login_days * 86_400;
    assert_eq!(
        options,
        format!("Max-Age={age}; Path=/; HttpOnly; SameSite=Strict; Secure")
    );
    headers.insert(header::COOKIE, pair.parse()?);
    Ok(headers)
}

pub(super) async fn create_member(app: &App, session: &HeaderMap, password: &str) -> Result<()> {
    dispatch(
        app,
        "create-user",
        session,
        json!({"username":"member", "password":password}),
    )
    .await?;
    Ok(())
}

pub(super) async fn start_binding(app: &App, login: &HeaderMap, password: &str) -> Result<Totp> {
    let binding = dispatch(app, "2fa-start", login, json!({"password":password}))
        .await?
        .0;
    Ok(Totp::from_url(field(&binding, "uri")?)?)
}

pub(super) async fn enable_binding(
    app: &App,
    login: &HeaderMap,
    totp: &Totp,
) -> Result<Vec<String>> {
    let code = totp.generate(now() as u64 / 1000).to_string();
    let enabled = dispatch(app, "2fa-enable", login, json!({"code":code}))
        .await?
        .0;
    Ok(serde_json::from_value(enabled["recoveryCodes"].clone())?)
}
