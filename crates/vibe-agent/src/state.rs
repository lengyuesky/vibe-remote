use super::{Context, Store, runtime::Process};
use anyhow::{Context as _, Result, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::Path,
};
use vibe_agent_api::{
    Action, Approval, Input, Message, Options, Revert, clipped, id, now, opencode_model,
    split_opencode_model,
};

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct Settings {
    pub idle_minutes: u64,
    pub max_parallel: usize,
    pub codex_history: bool,
    pub claude_history: bool,
    pub pi_history: bool,
    pub opencode_history: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            idle_minutes: 30,
            max_parallel: 8,
            codex_history: true,
            claude_history: true,
            pi_history: true,
            opencode_history: true,
        }
    }
}
impl Settings {
    pub fn enabled(&self, name: &str) -> bool {
        match name {
            "codex" => self.codex_history,
            "claude" => self.claude_history,
            "pi" => self.pi_history,
            "opencode" => self.opencode_history,
            _ => false,
        }
    }
    pub fn merge(&mut self, db: &Connection, params: Value) -> Result<Value> {
        let mut values = serde_json::to_value(&*self)?;
        for (key, value) in params.as_object().context("配置格式错误")? {
            values[key] = value.clone();
        }
        let updated: Self = serde_json::from_value(values)?;
        ensure!(
            (1..=10080).contains(&updated.idle_minutes),
            "空闲时间应为 1 到 10080 分钟"
        );
        ensure!(
            (1..=128).contains(&updated.max_parallel),
            "并行数应为 1 到 128"
        );
        db.execute(
            "INSERT OR REPLACE INTO settings(id,data) VALUES (1,?1)",
            [serde_json::to_string(&updated)?],
        )?;
        *self = updated;
        Ok(json!(self))
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Session {
    pub id: String,
    pub cwd: String,
    pub title: String,
    pub agent: String,
    pub mode: String,
    pub status: String,
    #[serde(default)]
    pub revision: u64,
    pub epoch: u64,
    pub updated_at: u64,
    pub controller: Option<String>,
    pub options: Options,
    // 原生会话需要显式恢复的默认值，与用户选项分开保存。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_effort: Option<String>,
    // 最近一次启动或运行中实际使用的模型与思考强度，供界面在未显式指定时展示。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_effort: Option<String>,
    pub native_id: Option<String>,
    // 即使接入端在收到新原生 ID 前退出，也不能把未完成的副本当作空白会话续聊。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fork_pending: bool,
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub copying_from: Option<String>,
    // Claude 在副本收到第一条消息后才写入原生历史。接入端重启前后均从此位置复制。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claude_fork: Option<(String, String)>,
    pub archived: bool,
    pub pinned: bool,
    pub unread: bool,
    pub approvals: Vec<Approval>,
    pub queue: Vec<Input>,
    pub features: BTreeMap<String, Vec<String>>,
    pub usage: Option<Value>,
    pub pid: Option<u32>,
    pub seq: u64,
    #[serde(skip)]
    pub terminal: String,
    #[serde(skip)]
    pub process: Option<Process>,
    #[serde(skip)]
    pub run: String,
    #[serde(
        skip_deserializing,
        skip_serializing_if = "HashSet::is_empty",
        serialize_with = "background_count"
    )]
    pub background: HashSet<String>,
}

// 统计完整对话中的用户轮数与助手轮数（含仅调用工具或仅思考的助手响应）。
#[derive(Default)]
struct TurnCounter {
    turns: usize,
    replies: usize,
    seen_assistant: HashSet<String>,
    fallback: FallbackTurn,
}

#[derive(Default, PartialEq, Eq)]
enum FallbackTurn {
    #[default]
    None,
    Explicit,
    Reasoning,
    Assistant,
    Tool,
}

impl TurnCounter {
    fn push(&mut self, role: &str, supplement: bool, assistant_turn: Option<&str>) {
        match role {
            "user" => {
                if !supplement {
                    self.turns += 1;
                    self.fallback = FallbackTurn::None;
                }
            }
            "assistant" | "reasoning" | "tool" => {
                if let Some(key) = assistant_turn.filter(|s| !s.is_empty()) {
                    if self.seen_assistant.insert(key.to_owned()) {
                        self.replies += 1;
                    }
                    self.fallback = FallbackTurn::Explicit;
                    return;
                }
                match role {
                    "reasoning" => {
                        if self.fallback != FallbackTurn::Reasoning {
                            self.replies += 1;
                            self.fallback = FallbackTurn::Reasoning;
                        }
                    }
                    "assistant" => {
                        if self.fallback != FallbackTurn::Reasoning {
                            self.replies += 1;
                        }
                        self.fallback = FallbackTurn::Assistant;
                    }
                    "tool" => {
                        if self.fallback == FallbackTurn::None {
                            self.replies += 1;
                            self.fallback = FallbackTurn::Tool;
                        } else if self.fallback != FallbackTurn::Explicit {
                            self.fallback = FallbackTurn::Tool;
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

// 只公开后台任务数量，不把原生任务标识写入会话快照或在重启后恢复它们。
fn background_count<S: serde::Serializer>(
    tasks: &HashSet<String>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.serialize_u64(tasks.len() as u64)
}

impl Session {
    pub fn new(
        peer: &str,
        cwd: String,
        agent: &str,
        mode: &str,
        title: &str,
        options: Options,
    ) -> Self {
        let active_model = (!options.model.is_empty()).then(|| options.model.clone());
        let active_effort = (!options.effort.is_empty()).then(|| options.effort.clone());
        Self {
            id: id(),
            cwd,
            title: clipped(title, 220),
            agent: agent.into(),
            mode: mode.into(),
            status: "idle".into(),
            revision: 0,
            epoch: 1,
            updated_at: now(),
            controller: Some(peer.into()),
            options,
            default_model: None,
            default_effort: None,
            active_model,
            active_effort,
            native_id: None,
            fork_pending: false,
            copying_from: None,
            claude_fork: None,
            archived: false,
            pinned: false,
            unread: false,
            approvals: vec![],
            queue: vec![],
            features: BTreeMap::new(),
            usage: None,
            pid: None,
            seq: 0,
            terminal: String::new(),
            process: None,
            run: String::new(),
            background: HashSet::new(),
        }
    }
    pub fn authorize(&self, peer: &str, params: &Value) -> Result<()> {
        ensure!(
            self.controller.as_deref() == Some(peer)
                && params["epoch"].as_u64() == Some(self.epoch),
            "当前为观察者或控制权已变化，请先接管会话"
        );
        Ok(())
    }
    pub fn control(&mut self, peer: Option<&str>) {
        if self.controller.as_deref() != peer {
            self.controller = peer.map(String::from);
            self.epoch += 1;
        }
    }
    pub fn running(&self) -> bool {
        matches!(self.status.as_str(), "running" | "approval" | "question")
    }
    pub fn occupied(&self) -> bool {
        self.process.is_some()
            || self.running()
            || !self.queue.is_empty()
            || !self.approvals.is_empty()
            || !self.background.is_empty()
    }
    pub fn releasable(&self, idle_minutes: u64) -> bool {
        self.status == "idle"
            && self.mode == "chat"
            && self.process.is_some()
            && self.native_id.as_ref().is_some_and(|id| !id.is_empty())
            && !self.fork_pending
            && self.background.is_empty()
            && !self.pinned
            && self.queue.is_empty()
            && self.approvals.is_empty()
            && now().saturating_sub(self.updated_at) >= idle_minutes * 60_000
    }
    pub fn release(&mut self) {
        self.run.clear();
        self.copying_from = None;
        self.process = None;
        self.pid = None;
        self.approvals.clear();
        self.background.clear();
    }
    pub fn persist(&self, db: &Connection) -> Result<()> {
        db.execute(
            "INSERT OR REPLACE INTO sessions (id, meta) VALUES (?,?)",
            params![self.id, serde_json::to_string(self)?],
        )?;
        Ok(())
    }
    pub fn publish(&mut self, ctx: &Context) -> Result<()> {
        self.revision += 1;
        self.persist(&ctx.db)?;
        ctx.emit(json!({"type":"session","session":self}));
        Ok(())
    }
    pub fn notify(&self, ctx: &Context, kind: &str) {
        ctx.emit(json!({"type":"notify","id":self.id,"kind":kind}));
    }
    pub fn set_status(&mut self) {
        self.status = if self.approvals.iter().any(|a| a.questions.is_empty()) {
            "approval"
        } else if !self.approvals.is_empty() {
            "question"
        } else if self.fork_pending && self.native_id.is_some() {
            // 原生复制没有首轮输入，独立 ID 到达且审批处理完毕后即可续聊。
            self.fork_pending = false;
            "idle"
        } else {
            "running"
        }
        .into();
    }
    pub fn snapshot(&self, ctx: &Context) -> Result<Value> {
        let mut stmt = ctx.db.prepare_cached(
            "SELECT data FROM messages WHERE session_id=?1 ORDER BY rowid DESC LIMIT 1024",
        )?;
        let mut rows = stmt.query([&self.id])?;
        let mut messages = Vec::new();
        let mut bytes = 0;
        while let Some(row) = rows.next()? {
            let data: String = row.get(0)?;
            bytes += data.len();
            if bytes > 1536 * 1024 {
                break;
            }
            messages.push(serde_json::from_str::<Value>(&data)?);
        }
        messages.reverse();
        // 长会话的快照只发送尾部，轮数仍按接入端保存的完整对话统计。
        let mut counter = TurnCounter::default();
        if messages.len() == 1024 || bytes > 1536 * 1024 {
            let mut count_stmt = ctx.db.prepare_cached(
                "SELECT json_extract(data,'$.role'),
                        coalesce(json_extract(data,'$.supplement'),0),
                        json_extract(data,'$.assistantTurn')
                 FROM messages WHERE session_id=?1 ORDER BY rowid ASC",
            )?;
            let mut count_rows = count_stmt.query([&self.id])?;
            while let Some(row) = count_rows.next()? {
                let role: Option<String> = row.get(0)?;
                let supplement: i64 = row.get(1)?;
                let assistant_turn: Option<String> = row.get(2)?;
                if let Some(role) = role.as_deref() {
                    counter.push(role, supplement != 0, assistant_turn.as_deref());
                }
            }
        } else {
            for message in &messages {
                if let Some(role) = message["role"].as_str() {
                    counter.push(
                        role,
                        message["supplement"] == true,
                        message["assistantTurn"].as_str(),
                    );
                }
            }
        }
        let turns = counter.turns;
        let replies = counter.replies;
        Ok(json!({
            "session": self, "seq": self.seq, "terminal": self.terminal, "messages": messages,
            "turns": turns, "assistantTurns": replies, "totalTurns": turns + replies,
        }))
    }
    pub fn record(&self, db: &Connection, message: &Message) -> Result<()> {
        db.execute("INSERT INTO messages(session_id, id, data) VALUES (?1,?2,?3) ON CONFLICT(session_id,id) DO UPDATE SET data=excluded.data",params![self.id,message.id,serde_json::to_string(message)?])?;
        Ok(())
    }
    pub fn message(&mut self, ctx: &Context, message: Message) -> Result<()> {
        self.record(&ctx.db, &message)?;
        self.seq += 1;
        ctx.emit(json!({"type":"message","id":self.id,"message":message,"seq":self.seq}));
        Ok(())
    }
    pub fn saved_message(&self, ctx: &Context, id: &str) -> Result<Option<Message>> {
        let saved: Option<String> = ctx
            .db
            .query_row(
                "SELECT data FROM messages WHERE session_id=?1 AND id=?2",
                params![self.id, id],
                |row| row.get(0),
            )
            .optional()?;
        Ok(saved.map(|data| serde_json::from_str(&data)).transpose()?)
    }
    pub fn delta(
        &mut self,
        ctx: &Context,
        id: &str,
        role: &str,
        text: &str,
        assistant_turn: Option<&str>,
    ) -> Result<()> {
        let mut message = self
            .saved_message(ctx, id)?
            .unwrap_or_else(|| Message::new(role, "").identified(id));
        if message.assistant_turn.is_none()
            && let Some(turn) = assistant_turn.filter(|s| !s.is_empty())
        {
            message.assistant_turn = Some(turn.to_owned());
        }
        if message.text.len() >= 96 * 1024 {
            return Ok(());
        }
        message.text.push_str(text);
        message.text = clipped(&message.text, 96 * 1024);
        self.message(ctx, message)
    }
    pub fn terminal_data(&mut self, ctx: &Context, data: &str) {
        self.terminal.push_str(data);
        if self.terminal.len() > 512 * 1024 {
            let start = self
                .terminal
                .ceil_char_boundary(self.terminal.len() - 448 * 1024);
            self.terminal.drain(..start);
        }
        self.seq += 1;
        ctx.emit(json!({"type":"terminal","id":self.id,"data":data,"seq":self.seq}));
    }
    pub fn user_message(&mut self, ctx: &Context, input: &Input, supplement: bool) -> Result<()> {
        let mut text = input.text.clone();
        for path in &input.attachments {
            text.push_str(&format!("\n@{path}"));
        }
        let mut message = Message::new("user", &text).identified(&input.id);
        message.supplement = supplement;
        if message.text == text {
            message.attachments = input.attachments.clone();
        }
        self.message(ctx, message)
    }
    pub fn dispatch(&self, action: Action) -> Result<()> {
        let Some(Process::Chat(chat)) = &self.process else {
            anyhow::bail!("当前没有活动聊天进程");
        };
        chat.send(action)
    }
    pub fn revert_from(&self, ctx: &Context, message_id: &str) -> Result<Revert> {
        let turn_id = self
            .saved_message(ctx, message_id)?
            .filter(|m| m.role == "user")
            .and_then(|m| m.turn_id)
            .ok_or_else(|| anyhow::anyhow!("无法确定此消息的原生轮次"))?;
        // 轮内补充也是用户消息，但并不开始新的一轮。
        let turns: usize = ctx.db.query_row(
            "SELECT count(*) FROM messages WHERE session_id=?1 AND rowid >=
             (SELECT rowid FROM messages WHERE session_id=?1 AND id=?2)
             AND json_extract(data,'$.turnId') IS NOT NULL",
            params![self.id, message_id],
            |row| row.get(0),
        )?;
        Ok(Revert {
            turns,
            turn_id: Some(turn_id),
        })
    }
    pub fn revert(&mut self, ctx: &Context, request: Revert) -> Result<()> {
        let turns = request.turns;
        // 优先按原生轮次定位。旧版仅有用户消息，保留按轮数手动回退的兼容路径。
        ctx.db.execute(
            "DELETE FROM messages WHERE session_id=?1 AND rowid >= coalesce(
             (SELECT rowid FROM messages WHERE session_id=?1 AND json_extract(data,'$.turnId')=?2),
             (SELECT rowid FROM messages WHERE session_id=?1 AND json_extract(data,'$.role')='user' ORDER BY rowid DESC LIMIT 1 OFFSET ?3))",
            params![self.id, request.turn_id, turns-1],
        )?;
        // 跳过一个序号，通知网页重新加载快照。
        self.seq += 1;
        self.message(
            ctx,
            Message::new(
                "system",
                &format!("已回退 {turns} 轮对话，工作目录请通过 Git 核对。"),
            ),
        )
    }
}

fn normalize_codex_usage(usage: &mut Value) {
    let Some(total) = usage["total"].as_u64() else {
        return;
    };
    // 旧版只保存线程累计；之后的版本在 last 缺失时也把累计抄到了顶层。
    // 没有来源标记时，只有与累计分开的较小数值能确认是当次用量。
    let cumulative = &usage["cumulative"];
    let confirmed =
        usage["source"] == "last" || cumulative["total"].as_u64().is_some_and(|sum| total < sum);
    let window = usage["context"].as_u64().filter(|&n| n > 0);
    let input = usage["input"].as_u64().unwrap_or_default();
    let output = usage["output"].as_u64().unwrap_or_default();
    if confirmed && window.is_none_or(|limit| total <= limit && input.saturating_add(output) <= limit)
    {
        return;
    }
    let mut restored = json!({"context":usage["context"]});
    if cumulative.is_object() {
        restored["cumulative"] = cumulative.clone();
    } else if usage["source"] != "last" {
        restored["cumulative"] =
            json!({"input":usage["input"],"output":usage["output"],"total":total});
    }
    *usage = restored;
}

fn normalize_opencode_session(session: &mut Session) {
    if session.agent != "opencode" {
        return;
    }
    let split = |raw: &str| {
        let (base, variant) = split_opencode_model(raw);
        if variant.is_some() && opencode_model(base) {
            let effort = variant
                .filter(|s| Options::supports_effort("opencode", s))
                .map(str::to_owned);
            Some((base.to_owned(), effort))
        } else {
            None
        }
    };
    if let Some((base, effort)) = split(&session.options.model) {
        session.options.model = base;
        if session.options.effort.is_empty()
            && let Some(level) = effort
        {
            session.options.effort = level;
        }
    }
    if let Some((base, effort)) = session.active_model.as_deref().and_then(split) {
        session.active_model = Some(base);
        if session.active_effort.is_none() {
            session.active_effort = effort;
        }
    }
    if let Some((base, effort)) = session.default_model.as_deref().and_then(split) {
        session.default_model = Some(base);
        if session.default_effort.is_none() {
            session.default_effort = effort;
        }
    }
}

pub(crate) fn open(dir: &Path) -> Result<(Connection, Settings, HashMap<String, Session>)> {
    let db = Connection::open(dir.join("agents.sqlite3"))?;
    db.execute_batch("PRAGMA journal_mode=WAL;
        CREATE TABLE IF NOT EXISTS sessions(id TEXT PRIMARY KEY,meta TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS messages(session_id TEXT NOT NULL,id TEXT NOT NULL,data TEXT NOT NULL,PRIMARY KEY(session_id,id));
        CREATE TABLE IF NOT EXISTS hidden(agent TEXT NOT NULL, native_id TEXT NOT NULL,PRIMARY KEY(agent,native_id));
        CREATE TABLE IF NOT EXISTS settings(id INTEGER PRIMARY KEY,data TEXT NOT NULL);")?;
    let config: Option<String> = db
        .query_row("SELECT data FROM settings WHERE id=1", [], |row| row.get(0))
        .optional()?;
    let settings = config
        .map(|s| serde_json::from_str::<Settings>(&s))
        .transpose()?
        .unwrap_or_default();
    let mut sessions = HashMap::new();
    {
        let mut stmt = db.prepare("SELECT meta FROM sessions")?;
        for row in stmt.query_map([], |row| row.get::<_, String>(0))? {
            let mut session: Session = serde_json::from_str(&row?)?;
            normalize_opencode_session(&mut session);
            if session.agent == "codex"
                && let Some(usage) = &mut session.usage
            {
                normalize_codex_usage(usage);
            }
            session.control(None);
            session.revision += 1;
            if session.running() || !session.approvals.is_empty() || !session.queue.is_empty() {
                session.status = "interrupted".into();
                session.unread = true;
            }
            session.release();
            sessions.insert(session.id.clone(), session);
        }
    }
    for session in sessions.values() {
        session.persist(&db)?;
    }
    Ok((db, settings, sessions))
}

impl Store {
    pub fn delete(&mut self, id: &str) -> Result<Value> {
        let session = self.sessions.get(id).context("会话不存在")?;
        ensure!(
            session.process.is_none() && session.queue.is_empty(),
            "请先结束进程并清理队列"
        );
        let tx = self.ctx.db.transaction()?;
        if let Some(native_id) = &session.native_id {
            tx.execute(
                "INSERT OR IGNORE INTO hidden(agent,native_id) VALUES (?1,?2)",
                params![
                    session.agent,
                    super::history::index_id(&session.agent, &session.cwd, native_id)
                ],
            )?;
        }
        tx.execute("DELETE FROM messages WHERE session_id=?1", [id])?;
        tx.execute("DELETE FROM sessions WHERE id=?1", [id])?;
        tx.commit()?;
        self.sessions.remove(id);
        self.ctx.history.clear();
        self.ctx.emit(json!({"type":"removed","id":id}));
        Ok(json!({"ok":true}))
    }
}

#[tokio::test]
async fn turns_include_history_outside_the_snapshot_but_not_supplements() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().canonicalize()?;
    let data = root.join("client");
    let workspace = vibe_workspace::Workspace::new(&data, vec![root.clone()])?;
    let manager = crate::Manager::new(
        &data,
        workspace,
        false,
        BTreeMap::new(),
        tokio::sync::broadcast::channel(8).0,
    )?;
    let mut store = manager.state.lock().await;
    let ctx = &mut store.ctx;
    let session = Session::new(
        "pc",
        root.display().to_string(),
        "codex",
        "chat",
        "测试",
        Options::default(),
    );
    let mut extra = Message::new("user", "补充");
    extra.supplement = true;
    session.record(&ctx.db, &Message::new("user", "首轮"))?;
    session.record(&ctx.db, &extra)?;
    let mut reply = Message::new("assistant", "流式片段");
    session.record(&ctx.db, &reply)?;
    reply.text = "完整回复".into();
    session.record(&ctx.db, &reply)?;
    session.record(&ctx.db, &Message::new("reasoning", "思考"))?;
    session.record(&ctx.db, &Message::new("system", "提示"))?;
    session.record(&ctx.db, &Message::new("assistant", "另一条回复"))?;
    let short = session.snapshot(ctx)?;
    assert_eq!(short["turns"], 1);
    assert_eq!(short["assistantTurns"], 2);
    assert_eq!(short["totalTurns"], 3);
    let tx = ctx.db.transaction()?;
    for _ in 0..1024 {
        session.record(&tx, &Message::new("tool", "工具结果"))?;
    }
    session.record(&tx, &Message::new("user", "第二轮"))?;
    // 仅调用工具而无正文文本的助手步骤，以及同一轮内并行调用的多个工具，均按助手步骤计轮。
    session.record(&tx, &Message::new("reasoning", "步骤1思考").assistant_turn("step-1"))?;
    session.record(&tx, &Message::new("tool", "读文件A").assistant_turn("step-1"))?;
    session.record(&tx, &Message::new("tool", "读文件B").assistant_turn("step-1"))?;
    // 工具执行结果不含 assistantTurn，紧随其后不应重复计数。
    session.record(&tx, &Message::new("tool", "读文件结果"))?;
    session.record(&tx, &Message::new("tool", "编辑文件").assistant_turn("step-2"))?;
    tx.commit()?;
    let snapshot = session.snapshot(ctx)?;
    assert_eq!(snapshot["messages"].as_array().unwrap().len(), 1024);
    assert_eq!(snapshot["turns"], 2);
    assert_eq!(snapshot["assistantTurns"], 4);
    assert_eq!(snapshot["totalTurns"], 6);
    Ok(())
}

#[test]
fn interrupted_fork_remains_read_only_after_restart() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (db, _, _) = open(dir.path())?;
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
    copy.persist(&db)?;
    drop(db);
    let (_, _, sessions) = open(dir.path())?;
    let restored = &sessions[&copy.id];
    assert_eq!(restored.status, "interrupted");
    assert!(restored.fork_pending);
    assert!(restored.copying_from.is_none());
    assert!(restored.native_id.is_none());
    Ok(())
}

#[test]
fn open_separates_legacy_codex_totals_from_current_usage() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (db, _, _) = open(dir.path())?;
    let counts = json!({"input":5494000,"output":58000,"total":5552000});
    let mut flat = counts.clone();
    flat["context"] = json!(828000);
    let mut fallback = flat.clone();
    fallback["cumulative"] = counts.clone();
    fallback["speed"] = json!(58000);
    let current =
        json!({"input":210000,"output":1000,"total":211000,"context":828000,"cumulative":counts});
    let first = json!({"input":12000,"output":50,"total":12050,"context":828000,"source":"last"});
    let expected = json!({"context":828000,"cumulative":counts});
    let mut cases = Vec::new();
    for (agent, usage, restored) in [
        ("codex", flat.clone(), expected.clone()),
        ("codex", fallback, expected.clone()),
        (
            "codex",
            json!({"input":5494000,"output":58000,"total":12050,"context":828000,"cumulative":counts}),
            expected,
        ),
        ("codex", current.clone(), current),
        ("codex", first.clone(), first),
        ("pi", flat.clone(), flat),
    ] {
        let mut s = Session::new("pc", ".".into(), agent, "chat", "测试", Options::default());
        s.usage = Some(usage);
        s.persist(&db)?;
        cases.push((s.id, restored));
    }
    drop(db);
    for _ in 0..2 {
        let (_, _, sessions) = open(dir.path())?;
        for (id, expected) in &cases {
            assert_eq!(sessions[id].usage.as_ref(), Some(expected));
        }
    }
    Ok(())
}

#[test]
fn open_cleans_legacy_opencode_model_variant_suffix() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (db, _, _) = open(dir.path())?;
    let mut legacy = Session::new(
        "pc",
        ".".into(),
        "opencode",
        "chat",
        "旧会话",
        Options {
            model: "magpie/pirten/gemini-4-neon-high#xhigh".into(),
            ..Default::default()
        },
    );
    legacy.active_model = Some("magpie/pirten/gemini-4-neon-high#xhigh".into());
    legacy.persist(&db)?;
    drop(db);
    let (_, _, sessions) = open(dir.path())?;
    let restored = &sessions[&legacy.id];
    assert_eq!(restored.options.model, "magpie/pirten/gemini-4-neon-high");
    assert_eq!(restored.options.effort, "xhigh");
    assert_eq!(
        restored.active_model.as_deref(),
        Some("magpie/pirten/gemini-4-neon-high")
    );
    assert_eq!(restored.active_effort.as_deref(), Some("xhigh"));
    Ok(())
}
