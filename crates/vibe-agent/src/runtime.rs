//! 每个结构化会话独占 stdin/stdout，原生进程退出后旧事件不能写入新实例。
use super::{Context, Store, state::Session};
use anyhow::{Context as _, Result, bail, ensure};
use serde_json::Value;
use std::{path::Path, process::Stdio, sync::Weak, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, ChildStdout},
    sync::{Mutex, mpsc},
    task::AbortHandle,
    time::timeout,
};
use vibe_agent_api::*;
use vibe_agent_claude::Claude;
use vibe_agent_codex::Codex;
use vibe_agent_pi::Pi;
use vibe_terminal::{Output as TermEvent, Terminal};

pub(crate) enum Process {
    Chat(Chat),
    Terminal(Terminal),
}

pub(crate) struct Chat {
    // 当一个会话切入原生终端，先通知旧进程退出，再创建新的 PTY。
    child: Child,
    task: AbortHandle,
    control: mpsc::Sender<Action>,
}
impl Chat {
    pub fn send(&self, action: Action) -> Result<()> {
        self.control
            .try_send(action)
            .map_err(|_| anyhow::anyhow!("原生进程繁忙或已退出，请核实当前状态"))
    }
}
impl Drop for Chat {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
        self.task.abort();
    }
}

struct Target {
    state: Weak<Mutex<Store>>,
    session: String,
    run: String,
}
impl Target {
    fn new(session: &Session, ctx: &Context) -> Self {
        Self {
            state: ctx.state.clone(),
            session: session.id.clone(),
            run: id(),
        }
    }
    async fn apply(&self, update: impl FnOnce(&mut Session, &Context) -> Result<()>) -> Result<()> {
        let shared = self.state.upgrade().context("接入端已退出")?;
        let mut store = shared.lock().await;
        let Store { sessions, ctx } = &mut *store;
        let session = sessions
            .get_mut(&self.session)
            .filter(|s| s.run == self.run)
            .context("运行实例已结束")?;
        update(session, ctx)
    }
    async fn watch(&self, mut events: mpsc::Receiver<TermEvent>) {
        while let Some(event) = events.recv().await {
            let result = self
                .apply(|session, ctx| {
                    match event {
                        TermEvent::Data(data) => session.terminal_data(ctx, &data),
                        TermEvent::Exit(ok) => {
                            if let Some(Process::Terminal(terminal)) = &mut session.process {
                                terminal.pid = None;
                            }
                            session.release();
                            session.status = if ok { "ended" } else { "error" }.into();
                            session.updated_at = now();
                            session.unread = true;
                            session.publish(ctx)?;
                            session.notify(ctx, if ok { "complete" } else { "error" });
                        }
                    }
                    Ok(())
                })
                .await;
            if result.is_err() {
                break;
            }
        }
    }
}

struct Driver {
    target: Target,
    input: ChildStdin,
    lines: tokio::io::Lines<BufReader<ChildStdout>>,
    control: mpsc::Receiver<Action>,
    adapter: Box<dyn Adapter>,
    output: Output,
    first: Option<Action>,
}
impl Driver {
    async fn run(mut self) {
        let result = self.pump().await;
        if let Err(reason) = result {
            let _ = self
                .target
                .apply(|session, ctx| {
                    let active = session.running();
                    session.release();
                    if active {
                        session.failure(ctx, &reason.to_string())?;
                    }
                    session.publish(ctx)
                })
                .await;
        }
    }
    async fn pump(&mut self) -> Result<()> {
        self.output.send(self.adapter.initialize().await?);
        let mut ready = false;
        let mut pending = std::collections::VecDeque::new();
        let mut approvals = std::collections::HashSet::new();
        let deadline = tokio::time::sleep(Duration::from_secs(45));
        tokio::pin!(deadline);
        loop {
            for frame in self.output.frames.drain(..) {
                let mut encoded = serde_json::to_vec(&frame)?;
                encoded.push(b'\n');
                timeout(Duration::from_secs(20), self.input.write_all(&encoded))
                    .await
                    .context("原生进程输入超时，请核查结果")??;
            }
            if !self.output.events.is_empty() {
                let mut input_ready = false;
                if !ready {
                    for event in &self.output.events {
                        match event {
                            Event::Ready(_) | Event::ReadyWithoutSession => {
                                ready = true;
                                input_ready = true;
                            }
                            Event::InputReady => input_ready = true,
                            Event::Request(approval) => {
                                approvals.insert(request_id(&approval.request));
                            }
                            Event::Resolved(id) => {
                                approvals.remove(&id.to_string());
                            }
                            _ => {}
                        }
                    }
                }
                self.target
                    .apply(|session, ctx| {
                        for event in self.output.events.drain(..) {
                            session.apply_event(ctx, event)?;
                        }
                        Ok(())
                    })
                    .await?;
                // Claude 复制须先发送首条消息，再等待独立 ID，期间保留初始化超时。
                if input_ready && let Some(action) = self.first.take() {
                    self.adapter.input(action, &mut self.output)?;
                    continue;
                }
            }
            if ready && let Some(action) = pending.pop_front() {
                self.adapter.input(action, &mut self.output)?;
                continue;
            }
            tokio::select! {
                _=&mut deadline, if !ready && approvals.is_empty()=>bail!("原生 CLI 初始化超时，请检查启动钩子和版本"),
                line=self.lines.next_line()=>{
                    let Some(line)=line? else {bail!("原生 CLI 已退出，请核对版本、登录和会话状态");};
                    if line.trim().is_empty(){continue;}
                    let frame:Value=serde_json::from_str(&line).context("原生程序返回了未知的数据格式")?;
                    self.adapter.frame(frame,&mut self.output)?;
                }
                action=self.control.recv()=>{
                    let Some(action)=action else {return Ok(());};
                    if !ready {
                        if let Action::Answer(answer)=&action {
                            approvals.remove(&request_id(&answer.request));
                            deadline.as_mut().reset(tokio::time::Instant::now()+Duration::from_secs(45));
                        } else {
                            ensure!(pending.len()<32,"启动期间等待的操作过多");
                            pending.push_back(action);
                            continue;
                        }
                    }
                    self.adapter.input(action,&mut self.output)?;
                }
            }
        }
    }
}

fn request_id(frame: &Value) -> String {
    frame.get("request_id").unwrap_or(&frame["id"]).to_string()
}

impl Session {
    pub fn start_chat(
        &mut self,
        ctx: &Context,
        first: Option<Action>,
        fork: Option<String>,
    ) -> Result<()> {
        ensure!(self.mode == "chat", "当前 Agent 仅支持终端");
        ensure!(self.process.is_none(), "该会话已有进程");
        let cwd = ctx.workspace.trusted_dir(&self.cwd)?;
        let program = ctx
            .programs
            .get(&self.agent)
            .context("找不到原生程序")?
            .clone();
        let launch = Launch {
            program,
            cwd,
            options: self.turn_options(),
            fork: fork.is_some(),
            native_id: fork.or_else(|| self.native_id.clone()),
            stream: ctx.streams.contains(&self.agent),
        };
        let adapter: Box<dyn Adapter> = match self.agent.as_str() {
            "codex" => Box::new(Codex::new(launch.clone())),
            "claude" => Box::new(Claude::new(&launch, self.claude_fork.clone())),
            "pi" => Box::new(Pi::new(&launch)),
            "opencode" => Box::new(vibe_agent_opencode::OpenCode::new(&launch)),
            _ => bail!("未安装此适配器"),
        };
        let mut command = adapter.start(&launch)?;
        let mut child = command
            .current_dir(&launch.cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .context("启动 Agent 失败")?;
        let input = child.stdin.take().context("缺少原生程序输入管道")?;
        let lines = BufReader::new(child.stdout.take().context("缺少原生程序输出管道")?).lines();
        let (send, control) = mpsc::channel(32);
        let target = Target::new(self, ctx);
        self.run = target.run.clone();
        self.pid = child.id();
        let task = tokio::spawn(
            Driver {
                target,
                input,
                lines,
                control,
                adapter,
                output: Output::default(),
                first,
            }
            .run(),
        )
        .abort_handle();
        self.process = Some(Process::Chat(Chat {
            child,
            task,
            control: send,
        }));
        self.status = "running".into();
        Ok(())
    }
    pub fn start_terminal(
        &mut self,
        ctx: &Context,
        params: &Value,
        attach: Option<&str>,
    ) -> Result<()> {
        ensure!(self.process.is_none(), "请先结束现有进程");
        let cwd = ctx.workspace.trusted_dir(&self.cwd)?;
        let program = ctx
            .programs
            .get(&self.agent)
            .context("该 Agent 或 Shell 未在本机启用")?;
        let mut args = vec![];
        let options = self.turn_options();
        let mut native_id = self.native_id.clone();
        match self.agent.as_str() {
            "opencode" => {
                if let Some(sid) = &native_id {
                    ensure!(
                        ctx.supports("opencode", "resume")
                            && vibe_agent_opencode::history::valid_id(sid),
                        "无法恢复此 OpenCode 原生会话"
                    );
                    args.extend(["--session".into(), sid.clone()]);
                }
            }
            "pi" if ctx.supports("pi", "resume") => {
                args = vibe_agent_pi::args(&cwd, &options, native_id.as_deref(), false)?;
                if native_id.is_none() {
                    let sid = id();
                    args.extend(["--session-id".into(), sid.clone()]);
                    native_id = Some(sid);
                }
            }
            "codex" => {
                for (key, value) in [
                    ("--model", &options.model),
                    ("--ask-for-approval", &options.permission),
                    ("--sandbox", &options.sandbox),
                ] {
                    if !value.is_empty() {
                        args.extend([key.into(), value.clone()]);
                    }
                }
                if !options.effort.is_empty() {
                    args.extend([
                        "-c".into(),
                        format!("model_reasoning_effort={:?}", options.effort),
                    ]);
                }
                if let Some(tid) = &native_id {
                    args.extend(["resume".into(), tid.clone()]);
                }
            }
            "claude" => {
                if let Some(aid) = attach {
                    args.extend(["attach".into(), aid.to_owned()]);
                } else {
                    for (key, value) in [
                        ("--model", &options.model),
                        ("--permission-mode", &options.permission),
                        ("--effort", &options.effort),
                    ] {
                        if !value.is_empty() {
                            args.extend([key.into(), value.clone()]);
                        }
                    }
                    if let Some(sid) = &native_id {
                        args.extend(["--resume".into(), sid.clone()]);
                    } else if ctx.supports("claude", "resume") {
                        // 仅支持终端的旧版 CLI 自行分配 ID。能切回聊天时才预分配。
                        let sid = id();
                        args.extend(["--session-id".into(), sid.clone()]);
                        native_id = Some(sid);
                    }
                }
            }
            _ => {}
        }
        let (rows, cols) = dimensions(params)?;
        let (term, output) = Terminal::start(program, &args, &cwd, rows, cols)?;
        let target = Target::new(self, ctx);
        self.run = target.run.clone();
        self.pid = term.pid;
        self.process = Some(Process::Terminal(term));
        self.native_id = native_id;
        self.mode = "terminal".into();
        self.status = "running".into();
        self.terminal.clear();
        tokio::spawn(async move { target.watch(output).await });
        Ok(())
    }
    pub fn failure(&mut self, ctx: &Context, reason: &str) -> Result<()> {
        self.status = "error".into();
        self.unread = true;
        self.approvals.clear();
        self.updated_at = now();
        self.message(ctx, Message::new("system", &clipped(reason, 4096)))?;
        self.notify(ctx, "error");
        Ok(())
    }
    fn next(&mut self, ctx: &Context) -> Result<()> {
        if let Some(mut input) = self.queue.first().cloned() {
            // 等待期间工作区、授权和临时附件都可能已变化。先验证再移出队列。
            ctx.workspace.trusted_dir(&self.cwd)?;
            validate_attachments(ctx, &mut input)?;
            self.dispatch(Action::Send(input.clone(), self.turn_options()))?;
            self.queue.remove(0);
            self.user_message(ctx, &input, false)?;
            self.status = "running".into();
        } else {
            self.status = "idle".into();
            self.unread = true;
            self.notify(ctx, "complete");
        }
        Ok(())
    }
    fn apply_event(&mut self, ctx: &Context, event: Event) -> Result<()> {
        self.updated_at = now();
        match event {
            Event::InputReady | Event::ReadyWithoutSession => return Ok(()),
            Event::Ready(id) => {
                self.native_id = Some(id);
                self.claude_fork = None;
                self.copying_from = None;
                if self.fork_pending {
                    self.set_status();
                }
            }
            Event::Model(model) => {
                let model = model.trim();
                if model.is_empty() || self.active_model.as_deref() == Some(model) {
                    return Ok(());
                }
                self.active_model = Some(clipped(model, 250));
            }
            Event::Effort(effort) => {
                let effort = effort.trim();
                if effort.is_empty() || self.active_effort.as_deref() == Some(effort) {
                    return Ok(());
                }
                self.active_effort = Some(clipped(effort, 64));
            }
            Event::Features(key, values) => {
                self.features.insert(
                    key.into(),
                    values
                        .into_iter()
                        .take(256)
                        .map(|v| clipped(&v, 256))
                        .collect(),
                );
            }
            Event::Message(message) => return self.message(ctx, message),
            Event::Delta {
                id,
                role,
                text,
                assistant_turn,
            } => return self.delta(ctx, &id, role, &text, assistant_turn.as_deref()),
            Event::Usage(usage) => self.usage = Some(usage),
            Event::Request(approval) => {
                if let Some(prior) = self.approvals.iter_mut().find(|a| a.id == approval.id) {
                    *prior = approval;
                    return self.publish(ctx);
                }
                let kind = if approval.questions.is_empty() {
                    "approval"
                } else {
                    "question"
                };
                self.approvals.push(approval);
                self.set_status();
                self.notify(ctx, kind);
            }
            Event::Resolved(id) => {
                self.approvals
                    .retain(|a| a.request["id"] != id && a.request["request_id"] != id);
                if self.running() {
                    self.set_status();
                }
            }
            Event::Background(name, live) => {
                // 最后一个后台任务结束时可能没有新的回合事件，必须唤醒更新等待者。
                let changed = if live {
                    self.background.insert(name)
                } else {
                    self.background.remove(&name)
                };
                if !changed {
                    return Ok(());
                }
            }
            Event::SteerAccepted(input) => self.user_message(ctx, &input, true)?,
            Event::SteerRejected(input) => {
                self.queue.push(input);
                self.message(
                    ctx,
                    Message::new(
                        "system",
                        "原生回合已变化，本次补充未送达。已放入队列，可编辑或取消。",
                    ),
                )?;
                if !self.running() && self.status == "idle" {
                    self.next(ctx)?;
                }
            }
            Event::TurnStarted {
                message_id,
                turn_id,
            } => {
                if let Some(mut message) = self.saved_message(ctx, &message_id)? {
                    message.turn_id = Some(turn_id);
                    self.message(ctx, message)?;
                }
                return Ok(());
            }
            Event::Reverted(request) => self.revert(ctx, request)?,
            Event::Finished => {
                self.approvals.clear();
                if let Err(reason) = self.next(ctx) {
                    self.failure(ctx, &reason.to_string())?;
                }
            }
            Event::Failed(reason) => self.failure(ctx, &reason)?,
        }
        self.publish(ctx)
    }
}

pub(crate) fn dimensions(params: &Value) -> Result<(u16, u16)> {
    let rows = params["rows"].as_u64().unwrap_or(30).try_into()?;
    let cols = params["cols"].as_u64().unwrap_or(110).try_into()?;
    Ok((rows, cols))
}

pub(crate) fn validate_attachments(ctx: &Context, input: &mut Input) -> Result<()> {
    ensure!(input.attachments.len() <= 16, "每条消息最多 16 个附件");
    let mut image_bytes = 0;
    for path in &mut input.attachments {
        let approved = ctx.workspace.attachment(path)?;
        if image_type(path).is_some() {
            image_bytes += approved.metadata()?.len();
        }
        ensure!(image_bytes <= 16 * 1024 * 1024, "图片总大小超过 16 MiB");
        ensure!(Path::new(path).is_absolute(), "附件需要使用主机绝对路径");
        *path = approved.to_str().context("附件名称无法解析")?.into();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn fork_waits_for_both_thread_id_and_approval() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let manager = crate::Manager::new(
            dir.path(),
            vibe_workspace::Workspace::new(dir.path(), vec![])?,
            false,
            Default::default(),
            tokio::sync::broadcast::channel(8).0,
        )?;
        let store = manager.state.lock().await;
        for ready_first in [true, false] {
            let mut copy = Session::new(
                "pc",
                ".".into(),
                "codex",
                "chat",
                "副本",
                Options::default(),
            );
            copy.fork_pending = true;
            copy.copying_from = Some(id());
            copy.status = "running".into();
            let request = Approval {
                id: id(),
                title: "复制审批".into(),
                detail: String::new(),
                questions: vec![],
                request: serde_json::json!({"id": 1}),
            };
            copy.apply_event(&store.ctx, Event::Request(request))?;
            let ready = Event::Ready(id());
            let resolved = Event::Resolved(1.into());
            let (first, last) = if ready_first {
                (ready, resolved)
            } else {
                (resolved, ready)
            };
            copy.apply_event(&store.ctx, first)?;
            assert!(copy.fork_pending);
            assert_eq!(
                copy.status,
                if ready_first { "approval" } else { "running" }
            );
            copy.apply_event(&store.ctx, last)?;
            assert!(!copy.fork_pending && copy.copying_from.is_none());
            assert_eq!(copy.status, "idle");
        }
        Ok(())
    }

    #[cfg(unix)]
    fn chat_process() -> Result<Session> {
        let mut session = Session::new(
            "pc",
            "/".into(),
            "codex",
            "chat",
            "test",
            Options::default(),
        );
        let child = tokio::process::Command::new("/bin/cat")
            .stdin(Stdio::piped())
            .kill_on_drop(true)
            .spawn()?;
        let task = tokio::spawn(std::future::pending::<()>()).abort_handle();
        session.process = Some(Process::Chat(Chat {
            child,
            task,
            control: mpsc::channel(1).0,
        }));
        Ok(session)
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn update_releases_only_safe_chats_and_wakes_after_background_work() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let (events, mut rx) = tokio::sync::broadcast::channel(16);
        let manager = crate::Manager::new(
            dir.path(),
            vibe_workspace::Workspace::new(dir.path(), vec![])?,
            false,
            Default::default(),
            events,
        )?;
        let mut idle = chat_process()?;
        idle.native_id = Some(id());
        idle.pid = Some(11);
        let idle_id = idle.id.clone();
        let mut busy = chat_process()?;
        busy.native_id = Some(id());
        busy.pid = Some(12);
        busy.status = "running".into();
        let busy_id = busy.id.clone();
        {
            let mut store = manager.state.lock().await;
            store.sessions.insert(idle_id.clone(), idle);
            store.sessions.insert(busy_id.clone(), busy);
        }
        let blocked = manager.update_activity(true).await;
        assert!(blocked.reason().contains("无法安全续聊"));
        manager
            .state
            .lock()
            .await
            .ctx
            .agents
            .push(serde_json::json!({"id":"codex","available":true,"capabilities":["resume"]}));
        assert_eq!(manager.update_activity(false).await.idle_chats, 1);
        assert!(rx.try_recv().is_err());
        let waiting = manager.update_activity(true).await;
        assert_eq!(waiting.reason(), "1 个任务运行中");
        let released = rx.try_recv()?;
        assert_eq!(released["session"]["id"], idle_id);
        assert!(released["session"]["pid"].is_null());
        assert!(released["session"]["nativeId"].is_string());
        {
            let mut store = manager.state.lock().await;
            let Store { sessions, ctx } = &mut *store;
            let busy = sessions.get_mut(&busy_id).unwrap();
            assert_eq!(busy.pid, Some(12));
            busy.apply_event(ctx, Event::Background("child".into(), true))?;
            busy.apply_event(ctx, Event::Finished)?;
        }
        assert_eq!(rx.try_recv()?["session"]["background"], 1);
        assert_eq!(rx.try_recv()?["kind"], "complete");
        assert_eq!(rx.try_recv()?["session"]["status"], "idle");
        assert_eq!(
            manager.update_activity(true).await.reason(),
            "1 个对话有后台任务"
        );
        {
            let mut store = manager.state.lock().await;
            let Store { sessions, ctx } = &mut *store;
            let busy = sessions.get_mut(&busy_id).unwrap();
            busy.apply_event(ctx, Event::Background("child".into(), false))?;
            busy.pinned = true;
        }
        let wake = rx.try_recv()?;
        assert_eq!(wake["type"], "session");
        assert!(wake["session"]["background"].is_null());
        assert!(
            manager
                .update_activity(true)
                .await
                .reason()
                .contains("常驻")
        );
        manager
            .state
            .lock()
            .await
            .sessions
            .get_mut(&busy_id)
            .unwrap()
            .pinned = false;
        assert!(!manager.update_activity(true).await.active());
        assert!(!manager.busy().await);
        Ok(())
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn only_release_resumable_idle_chat() -> Result<()> {
        let mut session = chat_process()?;
        session.updated_at = now() - 31 * 60_000;
        assert!(!session.releasable(30));
        session.native_id = Some(id());
        assert!(session.releasable(30));
        assert!(!session.releasable(32));
        session.pinned = true;
        assert!(!session.releasable(30));
        session.pinned = false;
        session.background.insert("agent".into());
        assert!(!session.releasable(30));
        session.background.clear();
        session.queue.push(Input {
            id: id(),
            text: "下一轮".into(),
            attachments: vec![],
        });
        assert!(!session.releasable(30));
        session.queue.clear();
        for state in ["approval", "question", "running", "error"] {
            session.status = state.into();
            assert!(!session.releasable(30));
        }
        session.status = "idle".into();
        session.mode = "terminal".into();
        assert!(!session.releasable(30));
        Ok(())
    }
}
