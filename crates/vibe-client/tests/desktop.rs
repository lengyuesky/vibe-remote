use anyhow::{Context, Result};
use base64::Engine;
use futures_util::SinkExt;
use p256::{
    ecdsa::{Signature, SigningKey, signature::Signer},
    elliptic_curve::rand_core::OsRng,
};
use serde_json::{Value, json};
use std::{fs, path::Path, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
    process::{Child, Command},
    time::timeout,
};
use tokio_tungstenite::{
    accept_hdr_async,
    tungstenite::{Message, handshake::server::Request},
};
use vibe_protocol::{B64, PROTOCOL, access_payload, fingerprint, lock_dir};

const CLIENT_VERSION: &str = env!("CARGO_PKG_VERSION");

const LIMIT: Duration = Duration::from_secs(10);

fn binding(dir: &Path, url: &str, root: &Path) -> Result<()> {
    let cfg = json!({
        "url":url, "name":"本机", "id":"internal-id", "token":"internal-token",
        "key":"internal-pub", "secret":"internal-priv", "roots":[root], "shell":false,
        "owner":{"browser":"internal-browser","key":"internal-key","signer":"internal-sign",
                 "signature":"internal-sig","expires":0},
        "programs":{"tool":"internal-path"}
    });
    fs::write(dir.join("client.json"), cfg.to_string())?;
    Ok(())
}

async fn spawn(dir: &Path, request: Value) -> Result<Child> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_vibe-client"))
        .arg("desktop")
        .env("VIBE_DATA_DIR", dir)
        .env_remove("VIBE_UPDATE_URL")
        .env_remove("VIBE_UPDATE_PUBLIC_KEY")
        .env_remove("VIBE_RESTART")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(format!("{request}\n").as_bytes())
        .await?;
    Ok(child)
}

async fn one(dir: &Path, request: Value) -> Result<Value> {
    let mut child = spawn(dir, request).await?;
    // 故意保持管道打开，配对或启动失败时也应自行结束。
    let _input = child.stdin.take();
    let output = timeout(LIMIT, child.wait_with_output()).await??;
    assert!(output.stderr.is_empty());
    let event: Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(output.status.success(), event["event"] == "status");
    assert!(!event.to_string().contains("internal-"));
    Ok(event)
}

#[tokio::test]
async fn status_is_redacted_and_configuration_preserves_other_fields() -> Result<()> {
    let data = tempfile::tempdir()?;
    let dir = data.path();
    let root = tempfile::tempdir()?;
    let status = json!({"action":"status"});
    assert_eq!(
        one(dir, status.clone()).await?,
        json!({"event":"status","busy":false,"version":CLIENT_VERSION,"config":null})
    );
    binding(dir, "https://example.com", root.path())?;
    let cfg =
        || serde_json::from_slice::<Value>(&fs::read(dir.join("client.json")).unwrap()).unwrap();
    let mut expected = cfg();
    let edit = json!({"action":"configure","roots":[root.path()],"shell":true});
    {
        let _cli = lock_dir(dir)?;
        let event = one(dir, status.clone()).await?;
        assert_eq!(event["busy"], true);
        assert_eq!(
            event["config"],
            json!({
                "url":"https://example.com","name":"本机","fingerprint":fingerprint("internal-pub"),
                "roots":[root.path()],"shell":false,"programs":["tool"]
            })
        );
        let error = one(dir, edit.clone()).await?;
        assert_eq!(error["event"], "error");
        assert_eq!(error["busy"], true);
    }
    for roots in [json!([]), json!(["."])] {
        let request = json!({"action":"configure","roots":roots,"shell":true});
        assert_eq!(one(dir, request).await?["event"], "error");
    }
    assert_eq!(cfg(), expected);
    let saved = one(dir, edit).await?;
    assert_eq!(saved["config"]["shell"], true);
    expected["shell"] = json!(true);
    expected["roots"] = json!([root.path().canonicalize()?]);
    assert_eq!(cfg(), expected);
    Ok(())
}

#[tokio::test]
async fn pairing_requires_site_verification_and_hides_bad_inputs() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut connect = json!({
        "action":"connect", "code":"ABC12-DEF34","url":"https://internal-name@example.com",
        "name":"本机", "roots":[dir.path()], "shell":false
    });
    for verify in [None, Some("internal-invalid"), Some("1234-1234-1234-1234")] {
        if let Some(value) = verify {
            connect["verify"] = json!(value);
        }
        let event = one(dir.path(), connect.clone()).await?;
        assert_eq!(event["event"], "error");
        assert!(!event.to_string().contains("ABC12"));
        assert!(!dir.path().join("client.json").exists());
    }
    Ok(())
}

#[tokio::test]
async fn pairing_errors_are_actionable_and_preserve_the_existing_binding() -> Result<()> {
    let data = tempfile::tempdir()?;
    let dir = data.path();
    binding(dir, "https://example.com", dir)?;
    let original = fs::read(dir.join("client.json"))?;
    let server = TcpListener::bind("127.0.0.1:0").await?;
    let request = json!({
        "action":"connect", "url":format!("http://{}", server.local_addr()?),
        "code":"ABC12-DEF34", "verify":"1234-1234-1234-1234", "name":"本机",
        "roots":[dir], "shell":false, "replace":true,
    });
    let unexpected = r#"{"error":"internal-private ABC12-DEF34"}"#;
    for (status, body, hint) in [
        (400, r#"{"error":"配对码无效或已过期"}"#, "重新复制"),
        (
            400,
            r#"{"error":"请求过于频繁，请稍后重试"}"#,
            "等待 1 分钟",
        ),
        (400, unexpected, "HTTP 400"),
        (403, unexpected, "HTTP 403"),
        (404, "internal-page", "HTTP 404"),
        (502, "internal-gateway", "配对服务暂不可用"),
        (302, "internal-redirect", "重定向"),
        (200, "<html>internal-login</html>", "JSON"),
    ] {
        let respond = async {
            let (socket, _) = server.accept().await?;
            let mut reader = BufReader::new(socket);
            let mut headers = String::new();
            while !headers.ends_with("\r\n\r\n") {
                assert_ne!(reader.read_line(&mut headers).await?, 0);
            }
            assert!(headers.starts_with("POST /api/enroll "));
            let length = headers
                .to_lowercase()
                .lines()
                .find_map(|s| s.strip_prefix("content-length: ")?.parse::<usize>().ok())
                .unwrap();
            let mut body_bytes = vec![0; length];
            reader.read_exact(&mut body_bytes).await?;
            assert_eq!(
                serde_json::from_slice::<Value>(&body_bytes)?["protocol"],
                PROTOCOL
            );
            reader.get_mut().write_all(format!(
                "HTTP/1.1 {status} Test\r\nLocation: /other\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            ).as_bytes()).await?;
            Ok::<_, anyhow::Error>(())
        };
        let (event, ()) = timeout(LIMIT, async {
            tokio::try_join!(one(dir, request.clone()), respond)
        })
        .await??;
        assert_eq!(event["event"], "error");
        assert!(
            event["message"].as_str().unwrap().contains(hint),
            "HTTP {status}"
        );
        assert!(!event.to_string().contains("ABC12"));
        assert!(fs::read(dir.join("client.json"))? == original);
    }
    drop(server);
    let event = one(dir, request).await?;
    assert!(event["message"].as_str().unwrap().contains("拒绝连接"));
    assert!(fs::read(dir.join("client.json"))? == original);
    Ok(())
}

#[tokio::test]
async fn signed_sync_preserves_binding_and_releases_lock_on_update_stop_or_eof() -> Result<()> {
    let data = tempfile::tempdir()?;
    let root = tempfile::tempdir()?;
    let dir = data.path();
    let server = TcpListener::bind("127.0.0.1:0").await?;
    binding(
        dir,
        &format!("http://{}", server.local_addr()?),
        root.path(),
    )?;
    let key = SigningKey::random(&mut OsRng);
    let authority = B64.encode(key.verifying_key().to_encoded_point(false).as_bytes());
    let cfg =
        || -> Result<Value> { Ok(serde_json::from_slice(&fs::read(dir.join("client.json"))?)?) };
    let mut expected = cfg()?;
    expected.as_object_mut().unwrap().remove("owner");
    expected["authority"] = json!(authority);
    for action in ["update", "stop", "eof"] {
        timeout(LIMIT, async {
            let mut child = spawn(dir, json!({"action":"run"})).await?;
            let mut input = child.stdin.take().unwrap();
            let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
            let mut next = async || -> Result<Value> {
                Ok(serde_json::from_str(
                    &lines.next_line().await?.context("接入端已退出")?,
                )?)
            };
            assert_eq!(next().await?["event"], "status");
            assert!(lock_dir(dir).is_err());
            let mut nonce = String::new();
            #[allow(clippy::result_large_err)]
            let capture = |req: &Request, response| {
                nonce = req.headers()["x-vibe-challenge"].to_str().unwrap().to_owned();
                Ok(response)
            };
            let mut socket = accept_hdr_async(server.accept().await?.0, capture).await?;
            assert_eq!(nonce.len(), 32);
            assert!(nonce.bytes().all(|b| b.is_ascii_hexdigit()));
            let welcome = json!({"type":"welcome","peer":"test","protocol":PROTOCOL});
            socket
                .send(Message::Text(welcome.to_string().into()))
                .await?;
            let payload = access_payload("internal-id", "internal-pub", &format!("{nonce}:1"), &[])?;
            let signature: Signature = key.sign(&payload);
            let sync = json!({"type":"sync","grants":[],"authority":authority,"signature":B64.encode(signature.to_bytes())});
            socket.send(Message::Text(sync.to_string().into())).await?;
            assert_eq!(next().await?["event"], "online");
            assert!(cfg()? == expected);
            if action == "stop" {
                socket.close(None).await?;
                let retry = next().await?;
                assert_eq!(retry["event"], "retry");
                assert_eq!(retry["delay"], 1);
            }
            if action == "eof" {
                drop(input);
            } else {
                input.write_all(format!("{}\n", json!({"action":action})).as_bytes()).await?;
            }
            assert!(child.wait().await?.success());
            assert!(lock_dir(dir).is_ok());
            Ok::<_, anyhow::Error>(())
        })
        .await??;
    }
    Ok(())
}
