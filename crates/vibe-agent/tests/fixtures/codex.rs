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

async fn headers(listener: &TcpListener, prompt: &str) -> Result<(String, String)> {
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
            return Ok((fields["user-agent"].clone(), fields["originator"].clone()));
        }
    }
}

#[tokio::test]
#[ignore = "使用本机 Codex CLI，比对原生终端与结构化聊天的模型请求头"]
async fn native_user_agent() -> Result<()> {
    let home = tempfile::tempdir()?;
    let program = home.path().join("codex-fixture");
    fs::write(
        &program,
        r#"#!/bin/sh
root=$(dirname "$0")
exec env -i PATH="$PATH" HOME="$root" CODEX_HOME="$root" TERM=xterm-256color codex "$@"
"#,
    )?;
    fs::set_permissions(&program, fs::Permissions::from_mode(0o700))?;
    let program = program.to_str().context("临时路径无效")?;
    let programs = BTreeMap::from([
        ("codex".into(), program.into()),
        ("claude".into(), "/bin/false".into()),
    ]);
    let host = Host::new(false, programs).await?;
    host.trust().await?;
    let limit = Duration::from_secs(20);
    let listener = model(home.path(), &host.cwd).await?;
    let (mut tui, _output) = Terminal::start(program, &["VR-TUI".into()], &host.cwd, 32, 120)?;
    let native = timeout(limit, headers(&listener, "VR-TUI"))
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
        let chat = timeout(limit, headers(&listener, prompt))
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
