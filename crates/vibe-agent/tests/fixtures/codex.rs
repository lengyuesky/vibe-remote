//! 原版 Codex TUI 与结构化聊天共用隔离配置和同一个环回模型服务。
use super::*;
use std::{fs, os::unix::fs::PermissionsExt, path::Path};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
    time::timeout,
};
use vibe_terminal::Terminal;

async fn model(home: &Path, cwd: &Path) -> Result<TcpListener> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    fs::write(
        home.join("config.toml"),
        format!(
            r#"check_for_update_on_startup = false
model = "gpt-5.4"
model_provider = "fixture"
model_reasoning_effort = "medium"
[profiles.local]
model = "fixture-alias"
[profiles.remote]
model = "other-alias"
model_provider = "openai"
[model_providers.fixture]
name = "fixture"
base_url = "http://{addr}/v1"
wire_api = "responses"
[projects.{cwd}]
trust_level = "trusted"
[analytics]
enabled = false
"#,
            cwd = json!(cwd)
        ),
    )?;
    Ok(listener)
}

async fn request(listener: &TcpListener, prompt: &str) -> Result<((String, String), Value)> {
    loop {
        let (socket, _) = listener.accept().await?;
        let mut reader = BufReader::new(socket);
        let mut request = String::new();
        reader.read_line(&mut request).await?;
        if !request.starts_with("POST /v1/responses ") {
            continue;
        }
        let mut fields = BTreeMap::new();
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).await?;
            let Some((key, value)) = line.split_once(':') else {
                break;
            };
            let key = key.to_ascii_lowercase();
            if matches!(key.as_str(), "user-agent" | "originator") {
                ensure!(!fields.contains_key(&key), "收到重复的 {key}");
            }
            fields.insert(key, value.trim().to_owned());
        }
        let size: usize = fields["content-length"].parse()?;
        ensure!(size <= 2 * 1024 * 1024, "测试请求异常");
        let mut body = vec![0; size];
        reader.read_exact(&mut body).await?;
        let payload: Value = serde_json::from_slice(&body)?;
        let response = concat!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
            r#"data: {"type":"response.completed","response":{"id":"r1","status":"completed","output":[]}}"#,
            "\n\n"
        );
        let sent = reader.get_mut().write_all(response.as_bytes()).await;
        // Codex 可能并发生成标题并在终端退出时取消，只核对目标消息的请求。
        if payload["input"]
            .as_array()
            .is_some_and(|items| items.iter().any(|i| i["content"][0]["text"] == prompt))
        {
            sent?;
            return Ok((
                (fields["user-agent"].clone(), fields["originator"].clone()),
                payload,
            ));
        }
    }
}

fn programs(home: &Path) -> BTreeMap<String, String> {
    BTreeMap::from([
        (
            "codex".into(),
            home.join("codex-fixture").display().to_string(),
        ),
        ("claude".into(), "/bin/false".into()),
    ])
}

async fn isolated_host(home: &Path) -> Result<Host> {
    let program = home.join("codex-fixture");
    fs::write(
        &program,
        r#"#!/bin/sh
root=$(dirname "$0")
exec env -i PATH="$PATH" HOME="$root" CODEX_HOME="$root" TERM=xterm-256color codex "$@"
"#,
    )?;
    fs::set_permissions(&program, fs::Permissions::from_mode(0o700))?;
    Host::new(false, programs(home)).await
}

#[tokio::test]
#[ignore = "使用本机 Codex CLI 和隔离的环回服务验证消息级回退"]
async fn real_codex_rollback() -> Result<()> {
    let home = tempfile::tempdir()?;
    let host = isolated_host(home.path()).await?;
    let listener = model(home.path(), &host.cwd).await?;
    host.trust().await?;
    let m = &host.manager;
    let session = m
        .handle(
            "pc",
            "session.create",
            json!({"agent":"codex","mode":"chat","cwd":host.cwd}),
        )
        .await?;
    let id = &session["id"];
    let mut snapshot = Value::Null;
    for prompt in ["VR-KEEP", "VR-EDIT", "VR-DROP"] {
        m.handle(
            "pc",
            "session.send",
            json!({"id":id,"epoch":1,"text":prompt}),
        )
        .await?;
        timeout(Duration::from_secs(20), request(&listener, prompt)).await??;
        snapshot = host.wait(id, &["idle", "error"]).await?;
        assert_eq!(snapshot["session"]["status"], "idle");
    }
    let message = snapshot["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["text"] == "VR-EDIT")
        .unwrap();
    assert!(message["turnId"].is_string());
    let mut params = json!({"id":id,"epoch":1,"messageId":message["id"],"seq":0});
    assert!(
        m.handle("pc", "session.rollback", params.clone())
            .await
            .is_err()
    );
    params["seq"] = snapshot["seq"].clone();
    m.handle("pc", "session.rollback", params).await?;
    let done = host.wait(id, &["idle", "error"]).await?;
    assert_eq!(done["session"]["status"], "idle");
    assert_eq!(done["session"]["nativeId"], snapshot["session"]["nativeId"]);
    let visible = done["messages"].to_string();
    assert!(
        visible.contains("VR-KEEP") && !visible.contains("VR-EDIT") && !visible.contains("VR-DROP")
    );
    m.handle(
        "pc",
        "session.send",
        json!({"id":id,"epoch":1,"text":"VR-REVISED"}),
    )
    .await?;
    let (_, body) = timeout(Duration::from_secs(20), request(&listener, "VR-REVISED")).await??;
    let input = body["input"].to_string();
    assert!(input.contains("VR-KEEP") && !input.contains("VR-EDIT") && !input.contains("VR-DROP"));
    Ok(())
}

#[tokio::test]
#[ignore = "使用本机 Codex CLI 和隔离的环回模型服务验证会话复制"]
async fn real_codex_copy() -> Result<()> {
    let home = tempfile::tempdir()?;
    let host = isolated_host(home.path()).await?;
    let listener = model(home.path(), &host.cwd).await?;
    host.trust().await?;
    let requests = async {
        for prompt in ["VR-SEED", "VR-ORIGINAL", "VR-COPY", "VR-RETURN"] {
            let (_, body) = timeout(Duration::from_secs(20), request(&listener, prompt)).await??;
            let input = body["input"].to_string();
            assert!(input.contains("VR-SEED"), "缺少原会话上下文");
            if prompt == "VR-RETURN" {
                assert!(input.contains("VR-COPY"), "重启后丢失副本的续聊");
            }
            if matches!(prompt, "VR-COPY" | "VR-RETURN") {
                assert!(!input.contains("VR-ORIGINAL"), "副本混入了原会话的续聊");
            }
        }
        Ok::<(), anyhow::Error>(())
    };
    tokio::try_join!(requests, host.copy_session("codex", programs(home.path())))?;
    Ok(())
}

#[tokio::test]
#[ignore = "使用本机 Codex CLI，比对原生终端与结构化聊天的模型请求头"]
async fn native_user_agent() -> Result<()> {
    let home = tempfile::tempdir()?;
    let host = isolated_host(home.path()).await?;
    let program = home.path().join("codex-fixture");
    let program = program.to_str().context("临时路径无效")?;
    host.trust().await?;
    let limit = Duration::from_secs(20);
    let listener = model(home.path(), &host.cwd).await?;
    let (mut tui, _output) = Terminal::start(program, &["VR-TUI".into()], &host.cwd, 32, 120)?;
    let (native, _) = timeout(limit, request(&listener, "VR-TUI"))
        .await
        .context("等待 TUI 请求超时")??;
    tui.stop()?;
    eprintln!("Codex TUI={native:?}");

    let manager = &host.manager;
    let mut session = manager
        .handle(
            "pc",
            "session.create",
            json!({"agent":"codex","mode":"chat","cwd":host.cwd}),
        )
        .await?;
    for prompt in ["VR-CHAT", "VR-RESUME"] {
        let params = json!({"id":session["id"],"epoch":session["epoch"],"text":prompt});
        manager.handle("pc", "session.send", params.clone()).await?;
        let (chat, _) = timeout(limit, request(&listener, prompt))
            .await
            .context("等待聊天请求超时")??;
        let done = host.wait(&session["id"], &["idle", "error"]).await?;
        assert_eq!(done["session"]["status"], "idle");
        assert!(done["session"]["nativeId"].is_string());
        if prompt == "VR-RESUME" {
            assert_eq!(done["session"]["nativeId"], session["nativeId"]);
        }
        session = manager.handle("pc", "session.end", params).await?;
        eprintln!("{prompt}={chat:?}");
        assert_eq!(chat, native);
    }
    Ok(())
}

#[tokio::test]
#[ignore = "使用本机 Codex CLI 和隔离的环回服务验证模型、思考强度及续聊"]
async fn real_codex_options() -> Result<()> {
    let home = tempfile::tempdir()?;
    let mut host = isolated_host(home.path()).await?;
    let listener = model(home.path(), &host.cwd).await?;
    let original = fs::read(home.path().join("config.toml"))?;
    let m = &host.manager;
    let params = json!({"agent":"codex", "cwd":host.cwd});
    assert!(
        m.handle("pc", "agent.models", params.clone())
            .await
            .is_err()
    );
    host.trust().await?;
    let catalog = m.handle("pc", "agent.models", params).await?;
    assert_eq!(catalog["defaultModel"], "gpt-5.4");
    assert_eq!(catalog["defaultEffort"], "medium");
    assert!(catalog.to_string().contains("fixture-alias"));
    assert!(!catalog.to_string().contains("other-alias"));
    assert!(!catalog.to_string().contains("127.0.0.1"));

    let session = m
        .handle(
            "pc",
            "session.create",
            json!({
                "agent":"codex","mode":"chat","cwd":host.cwd,
                "options":{"model":"gpt-5.4","effort":"low"}
            }),
        )
        .await?;
    let id = &session["id"];
    let send = |text| json!({"id":id, "epoch":1, "text":text, "mode":"queue"});
    let update = |options: Value| json!({"id":id, "epoch":1, "options":options});
    let first = m.handle("pc", "session.send", send("VR-FIRST")).await?;
    let switched = update(json!({"model":"gpt-5.4-mini", "effort":"high"}));
    assert!(
        m.handle("observer", "session.update", switched.clone())
            .await
            .is_err()
    );
    let next = m.handle("pc", "session.update", switched).await?;
    assert_eq!(next["pid"], first["pid"]);
    m.handle("pc", "session.send", send("VR-SWITCH")).await?;
    let reset = update(json!({}));
    let restricted = update(json!({"model":"gpt-5.4-mini","effort":"high","sandbox":"read-only"}));
    assert!(m.handle("pc", "session.update", restricted).await.is_err());

    let limit = Duration::from_secs(20);
    for (prompt, model, effort) in [
        ("VR-FIRST", "gpt-5.4", "low"),
        ("VR-SWITCH", "gpt-5.4-mini", "high"),
    ] {
        let (_, body) = timeout(limit, request(&listener, prompt)).await??;
        assert_eq!(body["model"], model);
        assert_eq!(body["reasoning"]["effort"], effort);
        assert!(body["input"].to_string().contains("VR-FIRST"));
    }
    let done = host.wait(id, &["idle", "error"]).await?;
    assert_eq!(done["session"]["status"], "idle");
    assert_eq!(done["session"]["pid"], first["pid"]);
    let native = &done["session"]["nativeId"];
    assert!(native.is_string());
    let reset = m.handle("pc", "session.update", reset).await?;
    assert_eq!(reset["nativeId"], *native);
    assert_eq!(reset["pid"], first["pid"]);
    assert_eq!(reset["options"]["model"], "");
    assert_eq!(reset["options"]["effort"], "");
    m.handle("pc", "session.send", send("VR-RESET")).await?;
    let (_, body) = timeout(limit, request(&listener, "VR-RESET")).await??;
    assert_eq!(body["model"], "gpt-5.4");
    assert_eq!(body["reasoning"]["effort"], "medium");
    assert!(body["input"].to_string().contains("VR-SWITCH"));
    let done = host.wait(id, &["idle", "error"]).await?;
    assert_eq!(done["session"]["status"], "idle");
    assert_eq!(done["session"]["nativeId"], *native);

    // 接入端重启后，允许直接接管并调整设置，不能依赖网页先请求 agent.list。
    let changed = update(json!({"model":"gpt-5.4-mini","effort":"low"}));
    m.handle("pc", "session.update", changed).await?;
    m.handle("pc", "session.end", json!({"id":id,"epoch":1}))
        .await?;
    host.manager = Manager::new(
        &host.dir,
        host.workspace.clone(),
        false,
        programs(home.path()),
        broadcast::channel(128).0,
    )?;
    let m = &host.manager;
    let taken = m.handle("phone", "session.take", json!({"id":id})).await?;
    let epoch = &taken["epoch"];
    assert_eq!(taken["options"]["effort"], "low");
    m.handle(
        "phone",
        "session.update",
        json!({"id":id,"epoch":epoch,"options":{"model":"gpt-5.4-mini"}}),
    )
    .await?;
    m.handle(
        "phone",
        "session.send",
        json!({"id":id,"epoch":epoch,"text":"VR-RESUME"}),
    )
    .await?;
    let (_, body) = timeout(limit, request(&listener, "VR-RESUME")).await??;
    assert_eq!(body["model"], "gpt-5.4-mini");
    assert_eq!(body["reasoning"]["effort"], "medium");
    assert!(body["input"].to_string().contains("VR-RESET"));
    let done = host.wait(id, &["idle", "error"]).await?;
    assert_eq!(done["session"]["status"], "idle");
    assert_eq!(done["session"]["nativeId"], *native);
    assert_eq!(fs::read(home.path().join("config.toml"))?, original);
    Ok(())
}
