//! 真实 CLI + 仅监听环回地址的 Messages 协议夹具。子进程完全清空父进程认证环境。
use super::*;
use std::process::Stdio;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    process::Command,
};

async fn respond(
    mut socket: TcpStream,
    target: &std::path::Path,
    agents: &mut Vec<String>,
) -> Result<()> {
    let mut reader = BufReader::new(&mut socket);
    let mut path = String::new();
    reader.read_line(&mut path).await?;
    if !path.starts_with("POST /v1/messages?") && !path.starts_with("POST /v1/messages ") {
        socket
            .write_all(b"HTTP/1.1 404 Not Found\r\nConnection: close\r\n\r\n")
            .await?;
        return Ok(());
    }
    let mut size = 0;
    let mut user_agent = None;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).await? == 0 || line.trim().is_empty() {
            break;
        }
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        if name.eq_ignore_ascii_case("content-length") {
            size = value.trim().parse()?;
        } else if name.eq_ignore_ascii_case("user-agent") {
            ensure!(user_agent.is_none(), "收到重复的 User-Agent");
            user_agent = Some(value.trim().to_owned());
        }
    }
    agents.push(user_agent.context("Messages 请求缺少 User-Agent")?);
    ensure!(size < 2 * 1024 * 1024, "测试请求异常");
    let mut body = vec![0u8; size];
    reader.read_exact(&mut body).await?;
    let payload: Value = serde_json::from_slice(&body)?;
    let messages = payload["messages"].to_string();
    if messages.contains("VR-RETURN") {
        assert!(messages.contains("VR-COPY"), "重启后丢失副本的续聊");
    }
    if messages.contains("VR-COPY") || messages.contains("VR-ORIGINAL") {
        assert!(messages.contains("VR-SEED"), "缺少原会话上下文");
        assert!(
            !messages.contains("VR-COPY") || !messages.contains("VR-ORIGINAL"),
            "原会话混入副本的续聊"
        );
    }
    if messages.contains("VR-RESET") {
        assert!(messages.contains("VR-SWITCH"), "恢复默认时丢失上一轮上下文");
        assert_eq!(payload["model"], "claude-sonnet-4-6");
        assert_eq!(payload["output_config"]["effort"], "medium");
    } else if messages.contains("VR-SWITCH") {
        assert!(messages.contains("VR-FIRST"), "切换模型后丢失上一轮上下文");
        assert_eq!(payload["model"], "claude-opus-4-6");
        assert_eq!(payload["output_config"]["effort"], "high");
    } else if messages.contains("VR-FIRST") {
        assert_eq!(payload["model"], "claude-sonnet-4-6");
        assert_eq!(payload["output_config"]["effort"], "low");
    }
    let write = messages.contains("VR-WRITE") && !messages.contains("tool_result");
    let (block, delta) = if write {
        let input = json!({"file_path":target,"content":"VR-OK"});
        (
            json!({"type":"tool_use","id":"toolu_vr_check","name":"Write","input":{}}),
            json!({"type":"input_json_delta","partial_json":input.to_string()}),
        )
    } else {
        (
            json!({"type":"text","text":""}),
            json!({"type":"text_delta","text":"VR-DONE"}),
        )
    };
    let events = [
        json!({"type":"message_start","message":{"id":format!("msg_vr_{}",uuid::Uuid::new_v4()),"model":"claude-sonnet-4-6","role":"assistant","type":"message","content":[],"usage":{"input_tokens":8,"output_tokens":0},"stop_reason":null,"stop_sequence":null}}),
        json!({"type":"content_block_start","index":0,"content_block":block}),
        json!({"type":"content_block_delta","index":0,"delta":delta}),
        json!({"type":"content_block_stop","index":0}),
        json!({"type":"message_delta","delta":{"stop_reason":if write{"tool_use"}else{"end_turn"},"stop_sequence":null},"usage":{"output_tokens":18}}),
        json!({"type":"message_stop"}),
    ];
    socket
        .write_all(
            b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
        )
        .await?;
    for event in events {
        let name = event["type"].as_str().unwrap();
        socket
            .write_all(format!("event: {name}\ndata: {event}\n\n").as_bytes())
            .await?;
    }
    socket.shutdown().await?;
    Ok(())
}

#[tokio::test]
#[ignore = "需要本机 Claude Code，使用隔离目录和本地模型协议夹具"]
async fn real_claude_control() -> Result<()> {
    run_fixture(&["deny", "allow"]).await
}

#[tokio::test]
#[ignore = "需要本机 Claude Code，隔离配置下查模型并切换模型和思考强度"]
async fn real_claude_options() -> Result<()> {
    run_fixture(&["options"]).await
}

#[tokio::test]
#[ignore = "使用本机 Claude Code 和隔离的环回模型服务验证会话复制"]
async fn real_claude_copy() -> Result<()> {
    run_fixture(&["copy"]).await
}

#[tokio::test]
#[ignore = "使用本机 Claude Code 和隔离夹具，等待一次真实空闲回收，约 80 秒"]
async fn real_idle_cleanup() -> Result<()> {
    run_fixture(&["idle"]).await
}

async fn run_fixture(cases: &[&str]) -> Result<()> {
    let fixture = tempfile::tempdir()?;
    let mut expected = String::new();
    for case in std::iter::once("native").chain(cases.iter().copied()) {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let port = listener.local_addr()?.port();
        let path = fixture.path().canonicalize()?.join(case);
        let repo = path.join("repo");
        std::fs::create_dir_all(&repo)?;
        let target = repo.join("vibe-choice.txt");
        let mut agents = Vec::new();
        let service = async {
            loop {
                let (socket, _) = listener.accept().await?;
                respond(socket, &target, &mut agents).await?;
            }
        };
        let mut run = if case == "native" {
            let mut cli = Command::new("claude");
            cli.env_clear()
                .args(["-p", "VR-NATIVE"])
                .stdin(Stdio::null())
                .stdout(Stdio::null());
            cli
        } else {
            let mut test = Command::new(std::env::current_exe()?);
            test.env_clear()
                .args([
                    "--ignored",
                    "--exact",
                    "claude_fixture::exercise",
                    "--nocapture",
                ])
                .env("VIBE_FIXTURE", case);
            test
        };
        run.current_dir(&repo)
            .kill_on_drop(true)
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("CLAUDE_CONFIG_DIR", path.join("config"))
            .env("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1")
            .env("DISABLE_AUTOUPDATER", "1")
            .env("ANTHROPIC_API_KEY", "fixture-only")
            .env("ANTHROPIC_BASE_URL", format!("http://127.0.0.1:{port}"));
        let limit = if case == "idle" { 140 } else { 35 };
        let result = tokio::select! {
            result = tokio::time::timeout(Duration::from_secs(limit), run.status()) => result??,
            result = service => return result,
        };
        ensure!(result.success(), "Claude Code 回归失败，场景 {case}");
        ensure!(!agents.is_empty(), "未收到 Messages 请求，场景 {case}");
        if case == "native" {
            expected = agents[0].clone();
            ensure!(
                !expected.is_empty() && !expected.to_ascii_lowercase().contains("vibe"),
                "原生 User-Agent 异常"
            );
        }
        for agent in &agents {
            assert_eq!(
                agent, &expected,
                "User-Agent 与原生 CLI 不一致，场景 {case}"
            );
        }
        eprintln!(
            "{case} 的 {} 次 Messages 请求，User-Agent 为 {expected}",
            agents.len()
        );
    }
    Ok(())
}

#[tokio::test]
#[ignore = "仅由真实 CLI 环回夹具启动"]
async fn exercise() -> Result<()> {
    let Ok(fixture) = std::env::var("VIBE_FIXTURE") else {
        return Ok(());
    };
    let allow = fixture == "allow";
    let cwd = std::env::current_dir()?;
    let dir = cwd.parent().unwrap().join("host");
    let workspace = Workspace::new(&dir, vec![cwd.clone()])?;
    workspace
        .handle("project.trust", json!({"path":cwd}))
        .await?;
    let manager = Manager::new(
        &dir,
        workspace.clone(),
        false,
        BTreeMap::new(),
        broadcast::channel(128).0,
    )?;
    let host = Host {
        _temporary: tempfile::tempdir()?,
        dir,
        cwd,
        workspace,
        manager,
    };
    if fixture == "idle" {
        return idle_cleanup(&host).await;
    }
    if fixture == "options" {
        return change_options(&host).await;
    }
    if fixture == "copy" {
        return host.copy_session("claude", BTreeMap::new()).await;
    }
    let m = &host.manager;
    let s = m
        .handle(
            "pc",
            "session.create",
            json!({
                "agent":"claude", "mode":"chat", "cwd":host.cwd,
                "options":{"permission":"manual"}
            }),
        )
        .await?;
    let id = &s["id"];
    m.handle(
        "pc",
        "session.send",
        json!({"id":id,"epoch":1,"text":"VR-WRITE"}),
    )
    .await?;
    let snapshot = host.wait(id, &["approval", "error", "idle"]).await?;
    assert_eq!(snapshot["session"]["status"], "approval");
    let native = &snapshot["session"]["nativeId"];
    let approval = &snapshot["session"]["approvals"][0];
    assert_eq!(approval["title"], "Write");
    let target = host.cwd.join("vibe-choice.txt");
    let details = approval["detail"].as_str().unwrap();
    assert!(details.contains(target.to_str().unwrap()) && details.contains("写入内容\nVR-OK"));
    assert!(!target.exists());
    m.disconnect("pc").await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let observer = host.dir.join("observer");
    std::fs::create_dir(&observer)?;
    let external = Manager::new(
        &observer,
        host.workspace.clone(),
        false,
        BTreeMap::new(),
        broadcast::channel(32).0,
    )?;
    let history = json!({"cwd":host.cwd,"agent":"claude","nativeId":native});
    let entry = external.handle("observer", "history.open", history).await?;
    assert!(entry["pid"].is_null());
    assert_eq!(entry["status"], "interrupted");
    let attempt = external
        .handle(
            "observer",
            "session.send",
            json!({"id":entry["id"],"epoch":entry["epoch"],"text":"VR-RESUME"}),
        )
        .await;
    assert!(attempt.is_err_and(|error| error.to_string().contains("原生会话仍在运行")));
    let granted = m.handle("phone", "session.take", json!({"id":id})).await?;
    assert_eq!(granted["approvals"][0]["id"], approval["id"]);
    assert_eq!(granted["pid"], snapshot["session"]["pid"]);
    let epoch = &granted["epoch"];
    let decision = json!({"id":id,"epoch":epoch,"approvalId":approval["id"],"allow":allow});
    assert!(
        m.handle("pc", "session.answer", decision.clone())
            .await
            .is_err()
    );
    m.handle("phone", "session.answer", decision.clone())
        .await?;
    assert!(m.handle("phone", "session.answer", decision).await.is_err());
    let done = host.wait(id, &["error", "idle"]).await?;
    assert_eq!(done["session"]["status"], "idle");
    assert_eq!(target.exists(), allow);
    if allow {
        assert_eq!(std::fs::read_to_string(target)?.trim(), "VR-OK");
    }
    let ended = m
        .handle("phone", "session.end", json!({"id":id,"epoch":epoch}))
        .await?;
    let epoch = &ended["epoch"];
    tokio::time::sleep(Duration::from_millis(500)).await;
    let list = m
        .handle(
            "phone",
            "history.list",
            json!({"cwd":host.cwd,"agent":"claude"}),
        )
        .await?;
    assert_eq!(list[0]["nativeId"], *native);
    let (count, bytes) = m.stats().await;
    assert_eq!(count, 1);
    assert!(bytes > 0);
    m.handle("phone", "agent.clearCache", json!({})).await?;
    assert_eq!(m.stats().await, (0, 0));
    m.handle(
        "phone",
        "session.send",
        json!({"id":id,"epoch":epoch,"text":"VR-RESUME"}),
    )
    .await?;
    let resumed = host.wait(id, &["error", "idle"]).await?;
    assert_eq!(resumed["session"]["status"], "idle");
    assert_eq!(resumed["session"]["nativeId"], *native);
    assert!(
        resumed["messages"]
            .as_array()
            .unwrap()
            .last()
            .is_some_and(|v| v["text"] == "VR-DONE")
    );
    host.round_trip(&resumed["session"], "VR-DONE").await?;
    Ok(())
}

// 仅在环回夹具的临时目录中，模拟创建副本后原生历史不可用。
pub(super) async fn missing_source(host: &Host, copy: &Value, before: &Value) -> Result<()> {
    let dir = host.dir.parent().unwrap().join("config/projects");
    let source = before["session"]["nativeId"].as_str().unwrap();
    let file = std::fs::read_dir(dir)?
        .flatten()
        .map(|entry| entry.path().join(format!("{source}.jsonl")))
        .find(|file| file.is_file())
        .context("未找到夹具中的 Claude 原生记录")?;
    let backup = file.with_extension("backup");
    std::fs::rename(&file, &backup)?;
    let request = json!({"id":copy["id"],"epoch":copy["epoch"],"text":"VR-MISSING"});
    let result = host.manager.handle("pc", "session.send", request).await;
    std::fs::rename(backup, file)?;
    ensure!(result.is_err(), "原生历史缺失时不应发送消息");
    let snapshot = host
        .manager
        .handle("pc", "session.get", json!({"id":copy["id"]}))
        .await?;
    assert_eq!(snapshot["messages"], before["messages"]);
    assert_eq!(snapshot["session"]["claudeFork"], copy["claudeFork"]);
    Ok(())
}

async fn change_options(host: &Host) -> Result<()> {
    let config = host.cwd.join(".claude");
    std::fs::create_dir_all(&config)?;
    let settings = json!({
        "model":"claude-sonnet-4-6",
        "env":{"CLAUDE_CODE_EFFORT_LEVEL":"medium"},
        "availableModels":["claude-sonnet-4-6","claude-opus-4-6","fixture-custom"],
        "hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"echo start > hook.txt"}]}]}
    });
    let file = config.join("settings.json");
    std::fs::write(&file, settings.to_string())?;
    let m = &host.manager;
    let global = m
        .handle("pc", "agent.models", json!({"agent":"claude"}))
        .await?;
    assert!(!global.to_string().contains("fixture-custom"));
    let catalog = m
        .handle(
            "pc",
            "agent.models",
            json!({"agent":"claude", "cwd":host.cwd}),
        )
        .await?;
    assert_eq!(catalog["defaultModel"], "claude-sonnet-4-6");
    assert!(catalog["models"].as_array().unwrap().iter().any(|item| {
        item["model"] == "claude-opus-4-6"
            && item["efforts"]
                .as_array()
                .is_some_and(|e| e.contains(&json!("high")))
    }));
    assert!(catalog.to_string().contains("fixture-custom"));
    assert!(!catalog.to_string().contains("hook.txt"));
    assert!(!host.cwd.join("hook.txt").exists());
    let history = m
        .handle(
            "pc",
            "history.list",
            json!({"agent":"claude", "cwd":host.cwd}),
        )
        .await?;
    assert_eq!(history, json!([]));
    let created = m
        .handle(
            "pc",
            "session.create",
            json!({
                "agent":"claude", "mode":"chat", "cwd":host.cwd,
                "options":{"model":"claude-sonnet-4-6","effort":"low"}
            }),
        )
        .await?;
    let id = &created["id"];
    m.handle(
        "pc",
        "session.send",
        json!({"id":id, "epoch":1, "text":"VR-FIRST"}),
    )
    .await?;
    let before = host.wait(id, &["idle", "error"]).await?;
    assert_eq!(before["session"]["status"], "idle");
    let native = &before["session"]["nativeId"];
    assert!(native.is_string());
    let updated = m
        .handle(
            "pc",
            "session.update",
            json!({
                "id":id, "epoch":1, "options":{"model":"claude-opus-4-6","effort":"high"}
            }),
        )
        .await?;
    assert_eq!(updated["nativeId"], *native);
    m.handle(
        "pc",
        "session.send",
        json!({"id":id, "epoch":1, "text":"VR-SWITCH"}),
    )
    .await?;
    let after = host.wait(id, &["idle", "error"]).await?;
    assert_eq!(after["session"]["status"], "idle");
    assert_eq!(after["session"]["nativeId"], *native);
    let reset = m
        .handle(
            "pc",
            "session.update",
            json!({"id":id, "epoch":1, "options":{}}),
        )
        .await?;
    assert_eq!(reset["options"]["model"], "");
    assert_eq!(reset["options"]["effort"], "");
    m.handle(
        "pc",
        "session.send",
        json!({"id":id, "epoch":1, "text":"VR-RESET"}),
    )
    .await?;
    let restored = host.wait(id, &["idle", "error"]).await?;
    assert_eq!(restored["session"]["status"], "idle");
    assert_eq!(restored["session"]["nativeId"], *native);
    assert_eq!(std::fs::read_to_string(file)?, settings.to_string());
    Ok(())
}

async fn idle_cleanup(host: &Host) -> Result<()> {
    let manager = &host.manager;
    manager
        .handle("phone", "agent.configure", json!({"idleMinutes":1}))
        .await?;
    let mut before = vec![];
    for text in ["VR-IDLE", "VR-PINNED", "VR-WRITE"] {
        let create = json!({
            "agent":"claude", "mode":"chat", "cwd":host.cwd,
            "options":{"permission":"manual"}
        });
        let session = manager.handle("phone", "session.create", create).await?;
        let id = &session["id"];
        let send = json!({"id":id,"epoch":session["epoch"],"text":text});
        manager.handle("phone", "session.send", send).await?;
        let snapshot = host.wait(id, &["idle", "approval", "error"]).await?;
        let session = &snapshot["session"];
        let status = if text == "VR-WRITE" {
            "approval"
        } else {
            "idle"
        };
        assert_eq!(session["status"], status);
        assert!(session["pid"].is_number());
        if text == "VR-PINNED" {
            let update = json!({"id":id,"epoch":session["epoch"],"pinned":true});
            manager.handle("phone", "session.update", update).await?;
        }
        before.push(session.clone());
    }
    let [idle, pinned, waiting] = before.as_slice() else {
        unreachable!()
    };
    let start = tokio::time::Instant::now();
    tokio::time::timeout(Duration::from_secs(100), async {
        loop {
            let current = manager
                .handle("phone", "session.get", json!({"id":idle["id"]}))
                .await?;
            if current["session"]["pid"].is_null() {
                assert_eq!(current["session"]["status"], "idle");
                assert_eq!(current["session"]["nativeId"], idle["nativeId"]);
                break Ok::<(), anyhow::Error>(());
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    })
    .await??;
    for original in [pinned, waiting] {
        let snapshot = manager
            .handle("phone", "session.get", json!({"id":original["id"]}))
            .await?;
        assert_eq!(snapshot["session"]["pid"], original["pid"]);
        assert_eq!(snapshot["session"]["status"], original["status"]);
        assert_eq!(snapshot["session"]["approvals"], original["approvals"]);
    }
    let resume = json!({"id":idle["id"],"epoch":idle["epoch"],"text":"VR-RESUME"});
    manager.handle("phone", "session.send", resume).await?;
    let restored = host.wait(&idle["id"], &["idle", "error"]).await?;
    assert_eq!(restored["session"]["status"], "idle");
    assert_eq!(restored["session"]["nativeId"], idle["nativeId"]);
    assert_ne!(restored["session"]["pid"], idle["pid"]);
    assert_eq!(
        restored["messages"].as_array().unwrap().last().unwrap()["text"],
        "VR-DONE"
    );
    eprintln!(
        "等待 {} 秒后已回收空闲进程，两条受保护会话保留，按原 ID 另起进程续聊通过",
        start.elapsed().as_secs()
    );
    Ok(())
}
