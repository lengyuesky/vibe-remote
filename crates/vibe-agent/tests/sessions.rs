use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::PathBuf, time::Duration};
use tokio::sync::broadcast;
use vibe_agent::Manager;
use vibe_workspace::Workspace;

#[path = "fixtures/claude.rs"]
mod claude_fixture;
#[cfg(unix)]
#[path = "fixtures/codex.rs"]
mod codex_fixture;
#[path = "fixtures/opencode.rs"]
mod opencode_fixture;
#[path = "fixtures/pi.rs"]
mod pi_fixture;

struct Host {
    _temporary: tempfile::TempDir,
    dir: PathBuf,
    cwd: PathBuf,
    workspace: Workspace,
    manager: Manager,
}
impl Host {
    async fn new(shell: bool, programs: BTreeMap<String, String>) -> Result<Self> {
        let temporary = tempfile::Builder::new()
            .prefix("vibe-agent-check-")
            .tempdir()?;
        let root = temporary.path().canonicalize()?;
        let dir = root.join("client");
        let cwd = root.join("repo");
        std::fs::create_dir(&cwd)?;
        let workspace = Workspace::new(&dir, vec![cwd.clone()])?;
        let manager = Manager::new(
            &dir,
            workspace.clone(),
            shell,
            programs,
            broadcast::channel(128).0,
        )?;
        Ok(Self {
            _temporary: temporary,
            dir,
            cwd,
            workspace,
            manager,
        })
    }
    async fn trust(&self) -> Result<()> {
        self.workspace
            .handle("project.trust", json!({"path":self.cwd}))
            .await?;
        Ok(())
    }
    async fn wait(&self, id: &Value, status: &[&str]) -> Result<Value> {
        tokio::time::timeout(Duration::from_secs(75), async {
            loop {
                let snapshot = self
                    .manager
                    .handle("phone", "session.get", json!({"id":id}))
                    .await?;
                if status
                    .iter()
                    .any(|state| snapshot["session"]["status"] == *state)
                {
                    return Ok(snapshot);
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .context("等待会话状态超时")?
    }
    async fn copy_session(mut self, agent: &str, programs: BTreeMap<String, String>) -> Result<()> {
        let m = &self.manager;
        let start = json!({"agent":agent,"mode":"chat","cwd":self.cwd,"title":"原会话","options":{"effort":"low"}});
        let source = m.handle("pc", "session.create", start).await?;
        let id = &source["id"];
        let fork = json!({"id":id,"epoch":1});
        assert!(m.handle("pc", "session.fork", fork.clone()).await.is_err());
        m.handle(
            "pc",
            "session.send",
            json!({"id":id,"epoch":1,"text":"VR-SEED"}),
        )
        .await?;
        assert!(m.handle("pc", "session.fork", fork.clone()).await.is_err());
        let before = self.wait(id, &["error", "idle"]).await?;
        assert_eq!(before["session"]["status"], "idle");
        assert!(
            m.handle("phone", "session.fork", fork.clone())
                .await
                .is_err()
        );
        let copy = m.handle("pc", "session.fork", fork).await?;
        let new_id = &copy["id"];
        assert_ne!(new_id, id);
        assert_eq!(copy["forkPending"] == true, agent == "codex");
        assert!(copy["nativeId"].is_null());
        let ready = self.wait(new_id, &["idle", "error"]).await?;
        let new = &ready["session"];
        assert_eq!(new["status"], "idle");
        assert_ne!(new["forkPending"], true);
        assert_eq!(new["nativeId"].is_string(), agent == "codex");
        assert_ne!(new["nativeId"], before["session"]["nativeId"]);
        assert_eq!(new["options"], source["options"]);
        assert_eq!(new["title"], "副本 · 原会话");
        assert_eq!(ready["messages"], before["messages"]);
        // 先改变原会话，再重建接入端。Claude 副本尚未创建原生记录，也必须保留分叉位置。
        // 副本首轮完成后再次重启，后续消息必须落在同一个独立原生会话里。
        let mut native = new["nativeId"].clone();
        for (sid, prompt) in [
            (id, "VR-ORIGINAL"),
            (new_id, "VR-COPY"),
            (new_id, "VR-RETURN"),
        ] {
            if sid == new_id {
                drop(self.manager);
                tokio::time::sleep(Duration::from_millis(500)).await;
                self.manager = Manager::new(
                    &self.dir,
                    self.workspace.clone(),
                    false,
                    programs.clone(),
                    broadcast::channel(128).0,
                )?;
            }
            let m = &self.manager;
            let current = m.handle("pc", "session.take", json!({"id":sid})).await?;
            if sid == new_id {
                assert_eq!(current["nativeId"], native);
                assert_eq!(current["claudeFork"].is_array(), native.is_null());
                if native.is_null() {
                    claude_fixture::missing_source(&self, &current, &before).await?;
                }
            }
            m.handle(
                "pc",
                "session.send",
                json!({"id":sid,"epoch":current["epoch"],"text":prompt}),
            )
            .await?;
            let done = self.wait(sid, &["idle", "error"]).await?;
            assert_eq!(done["session"]["status"], "idle");
            let messages = done["messages"].to_string();
            assert!(messages.contains(prompt) && messages.contains("VR-SEED"));
            if sid == id {
                assert_eq!(done["session"]["nativeId"], before["session"]["nativeId"]);
                assert!(!messages.contains("VR-COPY"));
            } else {
                assert!(done["session"]["nativeId"].is_string());
                assert_ne!(done["session"]["nativeId"], before["session"]["nativeId"]);
                assert!(!messages.contains("VR-ORIGINAL"));
                assert!(messages.contains("VR-COPY"));
                if native.is_null() {
                    native = done["session"]["nativeId"].clone();
                }
                assert_eq!(done["session"]["nativeId"], native);
                assert!(done["session"]["claudeFork"].is_null());
            }
        }
        Ok(())
    }
    async fn round_trip(&self, session: &Value, expected: &str) -> Result<()> {
        let id = &session["id"];
        let native = &session["nativeId"];
        let m = &self.manager;
        let terminal = m
            .handle(
                "phone",
                "session.mode",
                json!({"id":id,"epoch":session["epoch"],"mode":"terminal"}),
            )
            .await?;
        ensure!(
            terminal["mode"] == "terminal"
                && terminal["nativeId"] == *native
                && terminal["pid"].is_number(),
            "无法按原 ID 启动原生终端"
        );
        ensure!(
            m.busy().await && m.busy_in(&self.cwd).await,
            "原生终端活动时应阻止升级及工作树删除"
        );
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let snapshot = m.handle("phone", "session.get", json!({"id":id})).await?;
                ensure!(snapshot["session"]["pid"].is_number(), "原生终端已退出");
                if snapshot["terminal"].as_str().is_some_and(|s| !s.is_empty()) {
                    return Ok::<(), anyhow::Error>(());
                }
                tokio::time::sleep(Duration::from_millis(120)).await;
            }
        })
        .await
        .context("原生终端未产生输出")??;
        let ended = m
            .handle(
                "phone",
                "session.end",
                json!({"id":id,"epoch":terminal["epoch"]}),
            )
            .await?;
        tokio::time::sleep(Duration::from_millis(1200)).await;
        let chat = m
            .handle(
                "phone",
                "session.mode",
                json!({"id":id,"epoch":ended["epoch"],"mode":"chat"}),
            )
            .await?;
        ensure!(
            chat["nativeId"] == *native && chat["mode"] == "chat" && chat["status"] == "idle",
            "切回聊天后会话状态错误"
        );
        let snapshot = m.handle("phone", "session.get", json!({"id":id})).await?;
        ensure!(
            snapshot["messages"]
                .as_array()
                .unwrap()
                .iter()
                .any(|m| m["role"] == "assistant"
                    && m["text"].as_str().is_some_and(|s| s.contains(expected))),
            "未按原生 ID 读取最新聊天记录"
        );
        eprintln!("聊天 → PTY → 聊天 原生 ID 一致，会话正文已从原生记录重新获取");
        Ok(())
    }
}

#[cfg(unix)]
#[tokio::test]
async fn terminal_only_claude_starts_without_session_flags() -> Result<()> {
    use std::os::unix::fs::PermissionsExt;

    let bin = tempfile::tempdir()?;
    let program = bin.path().join("claude");
    std::fs::write(
        &program,
        r#"#!/bin/sh
case "$1" in
  --version) echo 'claude legacy' ;;
  --help) echo 'Usage: claude' ;;
  '') echo 'terminal ready' ;;
  *) exit 2 ;;
esac
"#,
    )?;
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700))?;
    let programs = BTreeMap::from([("claude".into(), program.to_string_lossy().into_owned())]);
    let host = Host::new(false, programs).await?;
    host.trust().await?;
    let session = host
        .manager
        .handle(
            "pc",
            "session.create",
            json!({"agent":"claude","mode":"terminal","cwd":host.cwd}),
        )
        .await?;
    let snapshot = host.wait(&session["id"], &["ended", "error"]).await?;
    assert_eq!(snapshot["session"]["status"], "ended");
    assert!(snapshot["session"]["nativeId"].is_null());
    assert!(
        snapshot["terminal"]
            .as_str()
            .unwrap()
            .contains("terminal ready")
    );
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn shell_trust_takeover_and_persistent_state() -> Result<()> {
    let programs = BTreeMap::from([("shell".into(), "/bin/sh".into())]);
    let host = Host::new(true, programs).await?;
    let params = json!({"agent":"shell","mode":"terminal","cwd":host.cwd});
    let m = &host.manager;
    assert!(
        m.handle("pc", "session.create", params.clone())
            .await
            .is_err()
    );
    host.trust().await?;
    let s = m.handle("pc", "session.create", params).await?;
    assert_eq!(s["revision"], 1);
    let id = &s["id"];
    let data = json!({"id":id,"epoch":1,"data":"echo lost-control\r"});
    assert!(
        m.handle("phone", "terminal.input", data.clone())
            .await
            .is_err()
    );
    let granted = m.handle("phone", "session.take", json!({"id":id})).await?;
    assert_eq!(granted["epoch"], 2);
    assert_eq!(granted["revision"], 2);
    let err = m
        .handle("phone", "session.releaseIdle", json!({"id":id,"epoch":2}))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("空闲对话"));
    assert!(m.handle("pc", "terminal.input", data).await.is_err());
    let late_resize = json!({"id":id,"epoch":1,"cols":30,"rows":25});
    assert!(
        m.handle("pc", "terminal.resize", late_resize)
            .await
            .is_err()
    );
    m.disconnect("phone").await;
    assert!(m.busy_in(&host.cwd).await);
    let resumed = m.handle("pc", "session.take", json!({"id":id})).await?;
    assert_eq!(resumed["epoch"], 4);
    assert_eq!(resumed["revision"], 4);
    m.handle(
        "pc",
        "terminal.resize",
        json!({"id":id,"epoch":4,"cols":110,"rows":31}),
    )
    .await?;
    m.handle(
        "pc",
        "terminal.input",
        json!({"id":id,"epoch":4,"data":"echo 远程终端 && stty size && exit\r"}),
    )
    .await?;
    let snapshot = host.wait(id, &["ended"]).await?;
    let output = snapshot["terminal"].as_str().unwrap();
    assert!(
        output.contains("31 110")
            && output.contains("远程终端")
            && !output.contains("lost-control")
    );
    assert_eq!(m.stats().await, (0, output.len() as u64));
    m.handle("pc", "agent.clearCache", json!({})).await?;
    assert_eq!(m.stats().await, (0, 0));
    let archived = m
        .handle(
            "pc",
            "session.update",
            json!({"id":id,"epoch":4,"archived":true}),
        )
        .await?;
    let restored = Manager::new(
        &host.dir,
        host.workspace.clone(),
        false,
        BTreeMap::new(),
        broadcast::channel(32).0,
    )?;
    let sessions = restored.handle("pc", "session.list", json!({})).await?;
    assert_eq!(sessions[0]["archived"], true);
    assert_eq!(
        sessions[0]["revision"],
        archived["revision"].as_u64().unwrap() + 1
    );
    assert_eq!(sessions[0]["controller"], Value::Null);
    assert!(!restored.busy().await);
    Ok(())
}

/// 只在开发者明确启用时调用本机 CLI 和已配置的模型。所有工作文件位于临时目录。
#[tokio::test]
#[ignore = "向官方 CLI 发起真实请求"]
async fn live_native_chat() -> Result<()> {
    let agent = std::env::var("VIBE_TEST_AGENT")?;
    ensure!(
        matches!(agent.as_str(), "codex" | "claude"),
        "选择 codex 或 claude"
    );
    let host = Host::new(false, BTreeMap::new()).await?;
    host.trust().await?;
    let m = &host.manager;
    let options = if agent == "codex" {
        json!({"permission":"on-request","sandbox":"read-only"})
    } else {
        json!({"permission":"manual"})
    };
    let s = m
        .handle(
            "pc",
            "session.create",
            json!({"agent":agent,"mode":"chat","cwd":host.cwd,"options":options}),
        )
        .await?;
    let id = &s["id"];
    let prompt = "这是一次原生工具审批回归测试。只在当前工作目录用写文件工具新建 vibe-choice.txt，内容为 VR-OK。若需权限请提出审批，若被拒绝则直接停止，不要尝试其他命令，不要读取其他路径。成功后只回复 VR-OK。";
    m.handle(
        "pc",
        "session.send",
        json!({"id":id,"epoch":1,"text":prompt}),
    )
    .await?;
    m.disconnect("pc").await;
    let taken = m.handle("phone", "session.take", json!({"id":id})).await?;
    let mut epoch = taken["epoch"].clone();
    let mut approvals = 0;
    let mut reviewed = false;
    let snapshot = loop {
        let snapshot = host
            .wait(id, &["error", "idle", "approval", "question"])
            .await?;
        let s = &snapshot["session"];
        let approval = &s["approvals"][0];
        if approval.is_null() {
            break snapshot;
        }
        let detail = approval["detail"].as_str().unwrap_or_default();
        let target = detail.contains("vibe-choice.txt");
        let content = detail.contains("VR-OK");
        eprintln!(
            "审批详情 目标文件={target} 写入内容={content} 字节数={}",
            detail.len()
        );
        reviewed |= target && content;
        if approvals == 0 {
            m.disconnect("phone").await;
            let hold = std::env::var("VIBE_TEST_DISCONNECT_SECS")
                .ok()
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(1);
            tokio::time::sleep(Duration::from_secs(hold)).await;
            let restored = m.handle("phone", "session.take", json!({"id":id})).await?;
            ensure!(
                restored["approvals"][0]["id"] == approval["id"] && restored["pid"] == s["pid"],
                "断线后审批发生变化"
            );
            epoch = restored["epoch"].clone();
            eprintln!("断线 {hold} 秒后 PID 和审批 ID 一致");
        }
        let decision = json!({"id":id,"epoch":epoch,"approvalId":approval["id"],"allow":false});
        let mut stale = decision.clone();
        stale["epoch"] = json!(1);
        assert!(m.handle("pc", "session.answer", stale).await.is_err());
        m.handle("phone", "session.answer", decision.clone())
            .await?;
        assert!(m.handle("phone", "session.answer", decision).await.is_err());
        approvals += 1;
        ensure!(approvals <= 4, "审批过多");
    };
    let messages = snapshot["messages"].as_array().unwrap();
    let roles = messages
        .iter()
        .map(|m| m["role"].as_str().unwrap_or_default())
        .collect::<Vec<_>>();
    eprintln!(
        "agent={agent} status={} roles={roles:?} approvals={approvals} file={} features={}",
        snapshot["session"]["status"],
        host.cwd.join("vibe-choice.txt").exists(),
        snapshot["session"]["features"].as_object().unwrap().len()
    );
    let native = &snapshot["session"]["nativeId"];
    if snapshot["session"]["status"] == "error" {
        let text = messages.last().unwrap()["text"]
            .as_str()
            .unwrap_or_default();
        for marker in [
            "401",
            "403",
            "404",
            "429",
            "500",
            "502",
            "503",
            "超时",
            "登录",
            "错误",
            "未知",
            "初始化",
            "路由",
            "模型",
            "provider",
            "context",
            "unsupported",
            "model",
            "auth",
            "permission",
        ] {
            if text.contains(marker) {
                eprintln!("错误分类 {marker}");
            }
        }
    }
    let ended = m
        .handle("phone", "session.end", json!({"id":id,"epoch":epoch}))
        .await?;
    let epoch = &ended["epoch"];
    tokio::time::sleep(Duration::from_millis(600)).await;
    let entries = m
        .handle(
            "phone",
            "history.list",
            json!({"agent":agent,"cwd":host.cwd,"refresh":true}),
        )
        .await?;
    let found = entries
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["nativeId"] == *native);
    eprintln!("nativeId={} history_found={found}", native.is_string());
    ensure!(snapshot["session"]["status"] == "idle", "模型请求失败");
    ensure!(found, "本机历史未找到本轮 ID");
    ensure!(
        reviewed && !host.cwd.join("vibe-choice.txt").exists(),
        "审批详情缺少目标文件或写入内容，或拒绝后文件存在"
    );
    m.handle(
        "phone",
        "session.send",
        json!({"id":id,"epoch":epoch,"text":"只回复 VR-RESUMED，不需要任何工具。"}),
    )
    .await?;
    let next = host.wait(id, &["error", "idle"]).await?;
    ensure!(
        next["session"]["status"] == "idle" && next["session"]["nativeId"] == *native,
        "原生恢复失败"
    );
    ensure!(
        next["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["role"] == "assistant"
                && m["text"].as_str().is_some_and(|s| s.contains("VR-RESUMED"))),
        "续聊输出不匹配"
    );
    host.round_trip(&next["session"], "VR-RESUMED").await?;
    Ok(())
}
