//! 用隔离 HOME、原版 OpenCode 和本机环回响应验证 Manager 到 CLI 的完整链路。
use super::*;
use std::{env, fs};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    process::Command,
};

async fn model(mut socket: TcpStream) -> Result<()> {
    let mut reader = BufReader::new(&mut socket);
    let mut length = None;
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).await?;
        if line.trim().is_empty() {
            break;
        }
        if let Some((key, value)) = line.split_once(':')
            && key.eq_ignore_ascii_case("content-length")
        {
            length = Some(value.trim().parse::<usize>()?);
        }
    }
    let length = length.context("模型请求缺少长度")?;
    ensure!(length < 2 * 1024 * 1024, "模型请求过长");
    let mut body = vec![0; length];
    reader.read_exact(&mut body).await?;
    let body: Value = serde_json::from_slice(&body)?;
    let messages = body["messages"].to_string();
    let model = &body["model"];
    let tool =
        model == "chat" && messages.contains("VR-TOOL") && !messages.contains("call_fixture");
    let response = if model == "title" {
        "TITLE"
    } else if messages.contains("VR-RESUME") && messages.matches("VR-FIRST").count() == 1 {
        "RESUMED"
    } else if messages.contains("VR-QUEUE") {
        "QUEUED"
    } else {
        "FIRST"
    };
    let chunks = if tool {
        vec![
            json!({"role":"assistant","tool_calls":[{"index":0,"id":"call_fixture","type":"function","function":{
                "name":"bash","arguments":json!({"command":"pwd","description":"fixture"}).to_string()
            }}]}),
        ]
    } else {
        vec![
            json!({"role":"assistant","content":"REPLY-"}),
            json!({"content":response}),
        ]
    };
    socket
        .write_all(
            b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
        )
        .await?;
    for delta in chunks.into_iter().chain([json!({})]) {
        let done = delta == json!({});
        let reason = if tool { "tool_calls" } else { "stop" };
        let mut frame = json!({"id":"chatcmpl-local","object":"chat.completion.chunk","model":model,
            "choices":[{"index":0,"delta":delta,"finish_reason":done.then_some(reason)}]});
        if done {
            frame["usage"] = json!({"prompt_tokens":10,"completion_tokens":3,"total_tokens":13});
        }
        socket
            .write_all(format!("data: {frame}\n\n").as_bytes())
            .await?;
    }
    socket.write_all(b"data: [DONE]\n\n").await?;
    Ok(())
}

#[tokio::test]
#[ignore = "需要原版 OpenCode 2.x，使用独立配置及环回模型"]
async fn real_opencode_chat() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let home = dir.path().canonicalize()?;
    let config = home.join(".config/opencode");
    fs::create_dir_all(&config)?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let settings = json!({
        "enabled_providers":["fixture"], "provider":{"fixture":{
            "npm":"@ai-sdk/openai-compatible", "name":"Fixture",
            "options":{"baseURL":format!("http://{}/v1",listener.local_addr()?),"apiKey":uuid::Uuid::new_v4().to_string()},
            "models":{"title":{"name":"Title"},"chat":{"name":"Chat"}}
        }}, "model":"fixture/title", "small_model":"fixture/title", "permission":"ask"
    });
    fs::write(config.join("opencode.json"), settings.to_string())?;
    let mut path: Vec<_> = env::split_paths(&env::var_os("PATH").unwrap_or_default()).collect();
    if let Some(home) = env::home_dir() {
        path.push(home.join(".opencode/bin"));
    }
    let mut test = Command::new(env::current_exe()?);
    test.env_clear()
        .args([
            "--ignored",
            "--exact",
            "opencode_fixture::exercise",
            "--nocapture",
        ])
        .env("PATH", env::join_paths(path)?)
        .env("HOME", &home)
        .env("VIBE_OPENCODE_FIXTURE", "1")
        .env("OPENCODE_DISABLE_AUTOUPDATE", "true")
        .env("OPENCODE_DISABLE_MODELS_FETCH", "true")
        .env("OPENCODE_DISABLE_DEFAULT_PLUGINS", "true")
        .env("NO_PROXY", "127.0.0.1,localhost")
        .env("HTTPS_PROXY", "http://127.0.0.1:9")
        .env("HTTP_PROXY", "http://127.0.0.1:9")
        .current_dir(&home)
        .kill_on_drop(true);
    async fn serve(listener: TcpListener) -> Result<()> {
        loop {
            let (socket, _) = listener.accept().await?;
            model(socket).await?;
        }
    }
    tokio::select! {
        status = test.status() => ensure!(status?.success(), "OpenCode 集成测试失败"),
        result = serve(listener) => result?,
        _ = tokio::time::sleep(Duration::from_secs(60)) => anyhow::bail!("OpenCode 集成测试超时"),
    }
    Ok(())
}

#[tokio::test]
#[ignore = "只由 OpenCode 环回夹具在隔离环境中调用"]
async fn exercise() -> Result<()> {
    if env::var("VIBE_OPENCODE_FIXTURE").as_deref() != Ok("1") {
        return Ok(());
    }
    let programs = ["pi", "codex", "claude"]
        .map(|id| (id.into(), format!("missing-{id}")))
        .into();
    let host = Host::new(false, programs).await?;
    let m = &host.manager;
    let agents = m.handle("phone", "agent.list", json!({})).await?;
    let info = agents
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == "opencode")
        .unwrap();
    assert_eq!(info["level"], 2, "{info}");
    for cap in [
        "chat", "terminal", "approval", "queue", "stream", "history", "resume", "images", "fork",
    ] {
        assert!(
            info["capabilities"]
                .as_array()
                .unwrap()
                .contains(&json!(cap)),
            "缺少 {cap}"
        );
    }
    let query = json!({"agent":"opencode","cwd":host.cwd});
    assert!(
        m.handle("phone", "agent.models", query.clone())
            .await
            .is_err()
    );
    host.trust().await?;
    let models = m.handle("phone", "agent.models", query.clone()).await?;
    assert!(models.to_string().contains("fixture/chat"));
    assert_eq!(
        m.handle("phone", "history.list", query.clone()).await?,
        json!([])
    );
    let s = m
        .handle(
            "phone",
            "session.create",
            json!({"agent":"opencode","mode":"chat","cwd":host.cwd,
        "options":{"model":"fixture/chat","effort":"high"}}),
        )
        .await?;
    let id = &s["id"];
    let epoch = &s["epoch"];
    let send = |text| json!({"id":id,"epoch":epoch,"text":text});
    m.handle("phone", "session.send", send("VR-FIRST")).await?;
    let queued = m.handle("phone", "session.send", send("VR-QUEUE")).await?;
    assert_eq!(queued["queue"][0]["text"], "VR-QUEUE");
    let first = host.wait(id, &["idle", "error"]).await?;
    assert_eq!(first["session"]["status"], "idle", "{}", first["messages"]);
    assert_eq!(first["messages"][1]["text"], "REPLY-FIRST");
    assert_eq!(first["messages"][3]["text"], "REPLY-QUEUED");
    assert_eq!(first["session"]["usage"]["total"], 13);
    let native = &first["session"]["nativeId"];
    m.handle(
        "phone",
        "session.releaseIdle",
        json!({"id":id,"epoch":epoch}),
    )
    .await?;
    m.handle("phone", "session.send", send("VR-RESUME")).await?;
    let resumed = host.wait(id, &["idle", "error"]).await?;
    assert_eq!(resumed["session"]["nativeId"], *native);
    assert_eq!(
        resumed["messages"][5]["text"], "REPLY-RESUMED",
        "{}",
        resumed["messages"]
    );
    let copy = m
        .handle("phone", "session.fork", json!({"id":id,"epoch":epoch}))
        .await?;
    let fork = host.wait(&copy["id"], &["idle", "error"]).await?;
    assert_eq!(fork["session"]["status"], "idle", "{}", fork["messages"]);
    assert_ne!(fork["session"]["nativeId"], *native);
    m.handle("phone", "session.send", send("VR-TOOL")).await?;
    let waiting = host.wait(id, &["approval", "error", "idle"]).await?;
    let card = &waiting["session"]["approvals"][0];
    assert!(
        card["detail"].as_str().is_some_and(|s| s.contains("pwd")),
        "{waiting}"
    );
    let deny = json!({"id":id,"epoch":epoch,"approvalId":card["id"],"allow":false});
    m.handle("phone", "session.answer", deny.clone()).await?;
    assert!(m.handle("phone", "session.answer", deny).await.is_err());
    let done = host.wait(id, &["idle", "error"]).await?;
    assert_eq!(done["session"]["status"], "idle");
    host.round_trip(&done["session"], "REPLY-RESUMED").await?;
    let other_dir = host.dir.join("other");
    fs::create_dir(&other_dir)?;
    let reader = Manager::new(
        &other_dir,
        host.workspace.clone(),
        false,
        BTreeMap::new(),
        broadcast::channel(16).0,
    )?;
    let entries = reader
        .handle("phone", "history.list", query.clone())
        .await?;
    assert_eq!(entries.as_array().unwrap().len(), 2);
    let imported = reader
        .handle(
            "phone",
            "history.open",
            json!({"agent":"opencode","nativeId":native,"cwd":host.cwd}),
        )
        .await?;
    let loaded = reader
        .handle("phone", "session.get", json!({"id":imported["id"]}))
        .await?;
    assert_eq!(loaded["messages"][5]["text"], "REPLY-RESUMED");
    reader
        .handle("phone", "agent.configure", json!({"opencodeHistory":false}))
        .await?;
    assert_eq!(
        reader.handle("phone", "history.list", query).await?,
        json!([])
    );
    Ok(())
}
