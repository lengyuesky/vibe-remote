//! 在独立子进程里运行原版 Pi，避免读取开发机的 CLI 配置或影响并行测试。
use super::*;
use std::{env, fs};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
    process::Command,
};

const INPUTS: [&str; 4] = ["VR-FIRST", "VR-QUEUED", "VR-RESUMED", "VR-COPY"];
const RECOVERY: [&str; 2] = ["VR-FAILED", "VR-RETRY"];

enum Step {
    Chat(usize),
    FirstFailure,
    TransientFailure,
    Recovered,
}

async fn respond(listener: &TcpListener, step: Step) -> Result<()> {
    let (mut socket, _) = listener.accept().await?;
    let mut reader = BufReader::new(&mut socket);
    let mut request = String::new();
    reader.read_line(&mut request).await?;
    ensure!(
        request.starts_with("POST /v1/chat/completions "),
        "非预期的模型请求"
    );
    let mut length = None;
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).await?;
        let Some((key, value)) = line.split_once(':') else {
            break;
        };
        if key.eq_ignore_ascii_case("content-length") {
            length = Some(value.trim().parse::<usize>()?);
        }
    }
    let len = length.context("模型请求未提供长度")?;
    ensure!(len <= 2 * 1024 * 1024, "模型请求过长");
    let mut body = vec![0; len];
    reader.read_exact(&mut body).await?;
    let payload: Value = serde_json::from_slice(&body)?;
    let (model, effort) = match step {
        Step::Chat(0 | 1) => ("vr-aux", "high"),
        _ => ("vr-main", "medium"),
    };
    assert_eq!(payload["model"], model);
    assert_eq!(payload["reasoning_effort"], effort);
    let messages = payload["messages"].to_string();
    assert!(!messages.contains("/vr-confirm"));
    let (prompts, turn, error) = match step {
        Step::Chat(turn) => (&INPUTS[..=turn], turn, None),
        Step::FirstFailure => (&RECOVERY[..1], 0, Some("400 Bad Request")),
        Step::TransientFailure => (&RECOVERY[..], 0, Some("503 Service Unavailable")),
        Step::Recovered => (&RECOVERY[..], 0, None),
    };
    for prompt in prompts {
        assert_eq!(
            messages.matches(prompt).count(),
            1,
            "原生上下文未正确保留 {prompt}"
        );
    }
    assert_eq!(messages.matches("VR-REPLY-").count(), turn);
    if let Some(status) = error {
        let body = json!({"error":{"message":status}}).to_string();
        let response = format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        socket.write_all(response.as_bytes()).await?;
        socket.shutdown().await?;
        return Ok(());
    }
    socket
        .write_all(
            b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
        )
        .await?;
    for delta in [
        json!({"role":"assistant","content":"VR-"}),
        json!({"content":format!("REPLY-{turn}")}),
        json!({}),
    ] {
        let done = delta["content"].is_null();
        let mut frame = json!({
            "id":format!("chatcmpl-{turn}"),"object":"chat.completion.chunk","model":model,
            "choices":[{"index":0,"delta":delta,"finish_reason":done.then_some("stop")}]
        });
        if done {
            frame["usage"] = json!({"prompt_tokens":12,"completion_tokens":3,"total_tokens":15});
        }
        socket
            .write_all(format!("data: {frame}\n\n").as_bytes())
            .await?;
    }
    socket.write_all(b"data: [DONE]\n\n").await?;
    socket.shutdown().await?;
    Ok(())
}

#[tokio::test]
#[ignore = "需要本机 Pi，使用隔离目录和本地模型协议夹具"]
async fn real_pi_chat() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let home = dir.path().canonicalize()?;
    let agent = home.join("agent");
    let repo = home.join("repo");
    fs::create_dir(&agent)?;
    fs::create_dir(&repo)?;
    fs::create_dir(agent.join("extensions"))?;
    fs::write(
        agent.join("extensions/confirm.ts"),
        r#"
        export default function (pi) {
            pi.registerCommand("vr-confirm", {
                description: "Fixture",
                async handler(_, ctx) {
                    const ok = await ctx.ui.confirm("VR-TITLE", "VR-DETAIL");
                    ctx.ui.notify(ok ? "VR-CONFIRMED" : "VR-CANCELLED", "info");
                }
            });
        }
    "#,
    )?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let settings = json!({
        "defaultProvider":"fixture","defaultModel":"vr-main","defaultThinkingLevel":"medium",
        "retry":{"enabled":true,"baseDelayMs":50,"maxRetries":1}
    });
    let models = json!({"providers":{"fixture":{
        "api":"openai-completions","baseUrl":format!("http://{}/v1",listener.local_addr()?),
        "apiKey":uuid::Uuid::new_v4().to_string(),"models":[{"id":"vr-main","reasoning":true},{"id":"vr-aux","reasoning":true}]
    }}});
    let original = [
        ("models.json", models),
        ("settings.json", settings),
        ("auth.json", json!({})),
    ];
    for (file, value) in &original {
        fs::write(agent.join(file), value.to_string())?;
    }
    let mut test = Command::new(env::current_exe()?);
    test.env_clear()
        .args([
            "--ignored",
            "--exact",
            "pi_fixture::exercise",
            "--nocapture",
        ])
        .env("PATH", env::var_os("PATH").unwrap_or_default())
        .env("HOME", &home)
        .env("PI_CODING_AGENT_DIR", &agent)
        .env("PI_OFFLINE", "1")
        .env("VIBE_PI_FIXTURE", "1")
        .current_dir(&repo)
        .kill_on_drop(true);
    let check = async {
        let service = async {
            for turn in 0..INPUTS.len() {
                respond(&listener, Step::Chat(turn)).await?;
            }
            // 首次请求直接失败。重启 Pi 继续对话时，让原版 CLI 自行重试一次。
            for step in [Step::FirstFailure, Step::TransientFailure, Step::Recovered] {
                respond(&listener, step).await?;
            }
            Ok::<_, anyhow::Error>(())
        };
        let client = async {
            ensure!(test.status().await?.success(), "Pi 真实 CLI 夹具回归失败");
            Ok::<_, anyhow::Error>(())
        };
        tokio::try_join!(service, client)
    };
    tokio::time::timeout(Duration::from_secs(45), check).await??;
    for (file, value) in original {
        assert_eq!(
            fs::read_to_string(agent.join(file))?,
            value.to_string(),
            "{file} 被改写"
        );
    }
    Ok(())
}

fn verify_chat(snapshot: &Value, count: usize) {
    assert_eq!(
        snapshot["session"]["status"], "idle",
        "{}",
        snapshot["messages"]
    );
    let messages = snapshot["messages"].as_array().unwrap();
    assert_eq!(messages.len(), count * 2);
    for (i, [user, assistant]) in messages.as_chunks::<2>().0.iter().enumerate() {
        assert_eq!(user["role"], "user");
        assert_eq!(user["text"], INPUTS[i]);
        assert_eq!(assistant["role"], "assistant");
        assert_eq!(assistant["text"], format!("VR-REPLY-{i}"));
    }
}

#[tokio::test]
#[ignore = "仅由 Pi 环回夹具在隔离环境启动"]
async fn exercise() -> Result<()> {
    if env::var("VIBE_PI_FIXTURE").as_deref() != Ok("1") {
        return Ok(());
    }
    let cwd = env::current_dir()?;
    let temporary = tempfile::tempdir()?;
    let dir = temporary.path().join("host");
    let workspace = Workspace::new(&dir, vec![cwd.clone()])?;
    let programs = BTreeMap::from([
        (
            "claude".into(),
            dir.join("missing-claude").display().to_string(),
        ),
        (
            "codex".into(),
            dir.join("missing-codex").display().to_string(),
        ),
    ]);
    let (sender, mut events) = broadcast::channel(128);
    let manager = Manager::new(&dir, workspace.clone(), false, programs.clone(), sender)?;
    let host = Host {
        _temporary: temporary,
        dir,
        cwd,
        workspace,
        manager,
    };
    let m = &host.manager;
    let agents = m.handle("phone", "agent.list", json!({})).await?;
    let pi = agents
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == "pi")
        .context("未检测到 Pi")?;
    assert_eq!(pi["level"], 2, "{pi}");
    let caps = pi["capabilities"].as_array().unwrap();
    for cap in [
        "chat", "terminal", "queue", "stream", "history", "resume", "fork",
    ] {
        assert!(caps.contains(&json!(cap)), "Pi 缺少 {cap}");
    }
    assert!(!caps.contains(&json!("approval")));
    let query = json!({"agent":"pi","cwd":host.cwd});
    assert!(
        m.handle("phone", "agent.models", query.clone())
            .await
            .is_err()
    );
    host.trust().await?;
    let models = m.handle("phone", "agent.models", query.clone()).await?;
    assert_eq!(models["defaultModel"], "fixture/vr-main");
    assert_eq!(models["defaultEffort"], "medium");
    assert!(models.to_string().contains("fixture/vr-aux"));
    assert!(!models.to_string().contains("127.0.0.1"));
    assert_eq!(
        m.handle("phone", "history.list", query.clone()).await?,
        json!([])
    );
    let session = m.handle("phone", "session.create", json!({
        "agent":"pi","cwd":host.cwd,"mode":"chat","options":{"model":"fixture/vr-aux","effort":"high"}
    })).await?;
    let id = &session["id"];
    let send = |text| json!({"id":id,"epoch":session["epoch"],"text":text,"mode":"queue"});
    m.handle("phone", "session.send", send(INPUTS[0])).await?;
    let queued = m.handle("phone", "session.send", send(INPUTS[1])).await?;
    assert_eq!(queued["queue"][0]["text"], INPUTS[1]);
    let first = host.wait(id, &["idle", "error"]).await?;
    verify_chat(&first, 2);
    assert_eq!(first["session"]["usage"]["total"], 15);
    let native = &first["session"]["nativeId"];
    assert!(native.is_string());
    let mut streamed = false;
    while let Ok(event) = events.try_recv() {
        streamed |= event["message"]["role"] == "assistant" && event["message"]["text"] == "VR-";
    }
    ensure!(streamed, "未收到助手消息增量");
    let reset = m
        .handle(
            "phone",
            "session.update",
            json!({"id":id,"epoch":session["epoch"],"options":{}}),
        )
        .await?;
    assert!(reset["pid"].is_null());
    m.handle("phone", "session.send", send(INPUTS[2])).await?;
    let resumed = host.wait(id, &["idle", "error"]).await?;
    verify_chat(&resumed, 3);
    assert_eq!(resumed["session"]["nativeId"], *native);
    let copy = m
        .handle(
            "phone",
            "session.fork",
            json!({"id":id,"epoch":session["epoch"]}),
        )
        .await?;
    let copy_id = &copy["id"];
    let ready = host.wait(copy_id, &["idle", "error"]).await?;
    verify_chat(&ready, 3);
    let copy_native = &ready["session"]["nativeId"];
    assert!(copy_native.is_string());
    assert_ne!(copy_native, native);
    let copy_params = json!({"id":copy_id, "epoch":copy["epoch"]});
    let mut copied_send = copy_params.clone();
    copied_send["text"] = json!(INPUTS[3]);
    m.handle("phone", "session.send", copied_send).await?;
    let copied = host.wait(copy_id, &["idle", "error"]).await?;
    verify_chat(&copied, 4);
    assert_eq!(copied["session"]["nativeId"], *copy_native);
    m.handle("phone", "session.end", copy_params).await?;
    host.round_trip(&resumed["session"], "VR-REPLY-2").await?;

    // 从没有网页缓存的新接入端读取原生历史，检查实际文件而非原会话快照。
    let other_dir = host.dir.join("other");
    fs::create_dir(&other_dir)?;
    let other = Manager::new(
        &other_dir,
        host.workspace.clone(),
        false,
        programs,
        broadcast::channel(16).0,
    )?;
    let entries = other
        .handle("observer", "history.list", query.clone())
        .await?;
    let entries = entries.as_array().unwrap();
    assert_eq!(entries.len(), 2);
    for expected in [native, copy_native] {
        assert!(entries.iter().any(|e| e["nativeId"] == *expected));
    }
    let entry = other
        .handle(
            "observer",
            "history.open",
            json!({"agent":"pi","nativeId":native}),
        )
        .await?;
    assert_eq!(entry["nativeId"], *native);
    assert!(entry["pid"].is_null());
    let imported = other
        .handle("observer", "session.get", json!({"id":entry["id"]}))
        .await?;
    verify_chat(&imported, 3);
    other
        .handle("observer", "agent.configure", json!({"piHistory":false}))
        .await?;
    assert_eq!(
        other.handle("observer", "history.list", query).await?,
        json!([])
    );
    extension_and_recovery(&host).await
}

async fn extension_and_recovery(host: &Host) -> Result<()> {
    let m = &host.manager;
    let session = m
        .handle(
            "phone",
            "session.create",
            json!({
                "agent":"pi","cwd":host.cwd,"mode":"chat"
            }),
        )
        .await?;
    let id = &session["id"];
    let epoch = &session["epoch"];
    let send = |text| json!({"id":id,"epoch":epoch,"text":text});
    m.handle("phone", "session.send", send("/vr-confirm"))
        .await?;
    let waiting = host.wait(id, &["approval", "error", "idle"]).await?;
    let approval = &waiting["session"]["approvals"][0];
    assert_eq!(approval["detail"], "VR-DETAIL", "{waiting}");
    assert!(waiting["session"]["nativeId"].is_null());
    assert!(
        waiting["session"]["features"]["commands"]
            .to_string()
            .contains("vr-confirm")
    );
    m.handle(
        "phone",
        "session.answer",
        json!({
            "id":id,"epoch":epoch,"approvalId":approval["id"],"allow":true
        }),
    )
    .await?;
    let handled = host.wait(id, &["idle", "error"]).await?;
    assert_eq!(handled["session"]["status"], "idle", "{handled}");
    assert!(handled["messages"].to_string().contains("VR-CONFIRMED"));
    assert!(handled["session"]["nativeId"].is_null());

    m.handle("phone", "session.send", send(RECOVERY[0])).await?;
    let failed = host.wait(id, &["idle", "error"]).await?;
    assert_eq!(failed["session"]["status"], "error", "{failed}");
    let native = &failed["session"]["nativeId"];
    assert!(native.is_string());
    let ended = m
        .handle("phone", "session.end", json!({"id":id,"epoch":epoch}))
        .await?;
    m.handle(
        "phone",
        "session.send",
        json!({"id":id,"epoch":ended["epoch"],"text":RECOVERY[1]}),
    )
    .await?;
    let recovered = host.wait(id, &["idle", "error"]).await?;
    assert_eq!(recovered["session"]["status"], "idle", "{recovered}");
    assert_eq!(recovered["session"]["nativeId"], *native);
    let messages = recovered["messages"].as_array().unwrap();
    assert_eq!(messages.last().unwrap()["text"], "VR-REPLY-0");
    Ok(())
}
