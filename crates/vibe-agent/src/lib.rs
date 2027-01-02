//! 接入端给浏览器提供的统一会话管理器。连接断开只会收回控制权。
mod control;
mod detect;
mod history;
mod runtime;
mod state;

use anyhow::{Context as _, Result, bail, ensure};
use rusqlite::Connection;
use serde_json::{Value, json};
use state::{Session, Settings};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, Weak},
    time::Duration,
};
use tokio::sync::{Mutex, broadcast};
use vibe_agent_api::{History, ModelCatalog, Options, now, str_at};
use vibe_workspace::{Workspace, compact_sqlite, sqlite_metrics};

type Shared = Arc<Mutex<Store>>;
struct CachedHistory {
    at: u64,
    entries: Vec<History>,
    bytes: u64,
}
type Index = HashMap<(String, String), CachedHistory>;

/// 只向桌面窗口报告数量和原因，不携带会话标题、路径或消息。
#[derive(Default, PartialEq, Eq, Debug)]
pub struct UpdateActivity {
    pub idle_chats: usize,
    blockers: BTreeMap<&'static str, usize>,
}

/// 脱敏后的接入端会话与数据库存储汇总，不含会话标题、路径或消息正文。
#[derive(Default, Debug, Clone)]
pub struct AgentStorage {
    pub db_bytes: u64,
    pub db_wal_bytes: u64,
    pub db_freelist_bytes: u64,
    pub total_sessions: usize,
    pub active_sessions: usize,
    pub archived_sessions: usize,
    pub pinned_sessions: usize,
    pub cleanable_archived: usize,
    pub cleanable_archived_messages: usize,
    pub cleanable_older_7d: usize,
    pub cleanable_older_7d_messages: usize,
    pub cleanable_older_30d: usize,
    pub cleanable_older_30d_messages: usize,
    pub cleanable_inactive: usize,
    pub cleanable_inactive_messages: usize,
    pub total_messages: usize,
    pub hidden_history: usize,
    pub indexed: usize,
    pub cache_bytes: u64,
    pub idle_releasable: usize,
}

impl UpdateActivity {
    pub fn active(&self) -> bool {
        self.idle_chats > 0 || !self.blockers.is_empty()
    }

    pub fn reason(&self) -> String {
        self.blockers
            .iter()
            .map(|(reason, count)| format!("{count} 个{reason}"))
            .collect::<Vec<_>>()
            .join("、")
    }
}

pub struct Manager {
    state: Shared,
    probe: Mutex<()>,
    model_probe: Mutex<()>,
    history_changes: Mutex<()>,
}
struct Store {
    sessions: HashMap<String, Session>,
    ctx: Context,
}
struct Context {
    db: Connection,
    db_path: PathBuf,
    workspace: Workspace,
    settings: Settings,
    events: broadcast::Sender<Value>,
    programs: BTreeMap<String, String>,
    agents: Vec<Value>,
    streams: HashSet<String>,
    checked: u64,
    history: Index,
    state: Weak<Mutex<Store>>,
}
impl Context {
    fn emit(&self, event: Value) {
        let _ = self.events.send(event);
    }
    fn supports(&self, agent: &str, cap: &str) -> bool {
        self.agents.iter().any(|a| {
            a["id"] == agent
                && a["available"] == true
                && a["capabilities"]
                    .as_array()
                    .is_some_and(|caps| caps.iter().any(|s| s == cap))
        })
    }
    fn accessible(&self, session: &Session) -> bool {
        self.workspace
            .resolve(&session.cwd)
            .is_ok_and(|resolved| resolved == Path::new(&session.cwd) && resolved.is_dir())
    }
}
fn required<'a>(params: &'a Value, key: &str) -> Result<&'a str> {
    params[key]
        .as_str()
        .filter(|s| !s.is_empty())
        .with_context(|| format!("缺少参数 {key}"))
}

fn options(params: &Value, agent: &str) -> Result<Options> {
    let options: Options = if params["options"].is_null() {
        Options::default()
    } else {
        serde_json::from_value(params["options"].clone())?
    };
    options.validate(agent)?;
    Ok(options)
}

impl Manager {
    pub fn new(
        dir: &Path,
        workspace: Workspace,
        shell: bool,
        programs: BTreeMap<String, String>,
        events: broadcast::Sender<Value>,
    ) -> Result<Self> {
        let db_path = dir.join("agents.sqlite3");
        let (db, settings, sessions) = state::open(dir)?;
        let programs = detect::programs(shell, programs);
        let state = Arc::new_cyclic(|weak| {
            Mutex::new(Store {
                sessions,
                ctx: Context {
                    db,
                    db_path,
                    workspace,
                    settings,
                    events,
                    programs,
                    agents: vec![],
                    streams: HashSet::new(),
                    checked: 0,
                    history: HashMap::new(),
                    state: weak.clone(),
                },
            })
        });
        let weak = Arc::downgrade(&state);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(20)).await;
                let Some(state) = weak.upgrade() else {
                    break;
                };
                let mut store = state.lock().await;
                if store.cleanup(false).is_err() {
                    tracing::warn!("保存空闲会话状态失败");
                }
            }
        });
        Ok(Self {
            state,
            probe: Mutex::new(()),
            model_probe: Mutex::new(()),
            history_changes: Mutex::new(()),
        })
    }
    /// 授权目录下的原生索引按来源和会话去重。缓存按可释放的内容字节计算。
    pub async fn stats(&self) -> (usize, u64) {
        let store = self.state.lock().await;
        store.memory_stats()
    }
    /// 返回队列中尚未发出的附件路径，清理临时附件时必须保留。
    pub async fn protected_attachments(&self) -> HashSet<PathBuf> {
        let store = self.state.lock().await;
        let mut protected = HashSet::new();
        for session in store.sessions.values() {
            for input in &session.queue {
                for path in &input.attachments {
                    protected.insert(PathBuf::from(path));
                }
            }
        }
        protected
    }
    pub async fn storage_report(&self) -> Result<AgentStorage> {
        let store = self.state.lock().await;
        let (indexed, cache_bytes) = store.memory_stats();
        let (db_bytes, db_wal_bytes, db_freelist_bytes) =
            sqlite_metrics(&store.ctx.db, &store.ctx.db_path);
        let copying: HashSet<&str> = store
            .sessions
            .values()
            .filter_map(|s| s.copying_from.as_deref())
            .collect();
        let mut msg_counts = HashMap::<String, usize>::new();
        let mut total_messages = 0usize;
        {
            let mut stmt = store
                .ctx
                .db
                .prepare("SELECT session_id, count(*) FROM messages GROUP BY session_id")?;
            let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
            for row in rows {
                let (sid, count) = row?;
                let count = usize::try_from(count).unwrap_or(0);
                total_messages += count;
                msg_counts.insert(sid, count);
            }
        }
        let hidden_history: usize = store
            .ctx
            .db
            .query_row("SELECT count(*) FROM hidden", [], |r| r.get::<_, i64>(0))
            .ok()
            .and_then(|v| usize::try_from(v).ok())
            .unwrap_or(0);
        let cutoff_7d = now().saturating_sub(7 * 86_400_000);
        let cutoff_30d = now().saturating_sub(30 * 86_400_000);
        let mut report = AgentStorage {
            db_bytes,
            db_wal_bytes,
            db_freelist_bytes,
            total_sessions: store.sessions.len(),
            total_messages,
            hidden_history,
            indexed,
            cache_bytes,
            ..Default::default()
        };
        for s in store.sessions.values() {
            if s.occupied() {
                report.active_sessions += 1;
            }
            if s.archived {
                report.archived_sessions += 1;
            }
            if s.pinned {
                report.pinned_sessions += 1;
            }
            if store.ctx.supports(&s.agent, "resume") && s.releasable(store.ctx.settings.idle_minutes)
            {
                report.idle_releasable += 1;
            }
            if !store.session_cleanable(s, &copying) {
                continue;
            }
            let msgs = msg_counts.get(&s.id).copied().unwrap_or(0);
            report.cleanable_inactive += 1;
            report.cleanable_inactive_messages += msgs;
            if s.archived {
                report.cleanable_archived += 1;
                report.cleanable_archived_messages += msgs;
            }
            if s.updated_at < cutoff_7d {
                report.cleanable_older_7d += 1;
                report.cleanable_older_7d_messages += msgs;
            }
            if s.updated_at < cutoff_30d {
                report.cleanable_older_30d += 1;
                report.cleanable_older_30d_messages += msgs;
            }
        }
        Ok(report)
    }
    pub async fn clear_cache(&self) -> Result<(u64, usize)> {
        let mut store = self.state.lock().await;
        let (_, before_bytes) = store.memory_stats();
        let released = store.cleanup_with_count(true)?;
        Ok((before_bytes, released))
    }
    /// 批量清理符合条件的非活跃网页会话记录。严格跳过运行中、排队、审批、后台任务、复制中及常驻会话，
    /// 且不写入 hidden 表，保留原版 CLI 原生历史以便后续随时找回。
    pub async fn prune_sessions(&self, scope: &str) -> Result<(usize, usize)> {
        let cutoff = match scope {
            "archived" | "inactive" => None,
            "older7d" => Some(now().saturating_sub(7 * 86_400_000)),
            "older30d" => Some(now().saturating_sub(30 * 86_400_000)),
            _ => bail!("未知的会话清理范围"),
        };
        let mut store = self.state.lock().await;
        let copying: HashSet<String> = store
            .sessions
            .values()
            .filter_map(|s| s.copying_from.clone())
            .collect();
        let copying_refs: HashSet<&str> = copying.iter().map(String::as_str).collect();
        let targets: Vec<String> = store
            .sessions
            .values()
            .filter(|s| {
                store.session_cleanable(s, &copying_refs)
                    && match scope {
                        "archived" => s.archived,
                        "inactive" => true,
                        _ => cutoff.is_some_and(|limit| s.updated_at < limit),
                    }
            })
            .map(|s| s.id.clone())
            .collect();
        if targets.is_empty() {
            return Ok((0, 0));
        }
        let mut removed_messages = 0usize;
        {
            let tx = store.ctx.db.transaction()?;
            for id in &targets {
                removed_messages += tx.execute("DELETE FROM messages WHERE session_id=?1", [id])?;
                tx.execute("DELETE FROM sessions WHERE id=?1", [id])?;
            }
            tx.commit()?;
        }
        for id in &targets {
            store.sessions.remove(id);
            store.ctx.emit(json!({"type":"removed","id":id}));
        }
        Ok((targets.len(), removed_messages))
    }
    pub async fn restore_hidden_history(&self) -> Result<usize> {
        let mut store = self.state.lock().await;
        let restored = store.ctx.db.execute("DELETE FROM hidden", [])?;
        store.ctx.history.clear();
        Ok(restored)
    }
    pub async fn compact_db(&self, run_vacuum: bool) -> Result<()> {
        let store = self.state.lock().await;
        compact_sqlite(&store.ctx.db, run_vacuum)
    }
    pub async fn busy(&self) -> bool {
        self.state
            .lock()
            .await
            .sessions
            .values()
            .any(Session::occupied)
    }
    /// 仅在桌面安装包校验通过后传入 release_idle。等待期间仍允许接管、答复和发送消息。
    pub async fn update_activity(&self, release_idle: bool) -> UpdateActivity {
        let mut store = self.state.lock().await;
        let Store { sessions, ctx } = &mut *store;
        let copying: HashSet<_> = sessions
            .values()
            .filter_map(|s| s.copying_from.clone())
            .collect();
        let mut activity = UpdateActivity::default();
        for s in sessions.values_mut().filter(|s| s.occupied()) {
            let reason = if s.mode == "terminal" {
                "终端未关闭"
            } else if s.status == "question" {
                "对话等待回答"
            } else if s.status == "approval" || !s.approvals.is_empty() {
                "对话等待审批"
            } else if s.fork_pending || copying.contains(&s.id) {
                "对话正在复制"
            } else if s.running() {
                "任务运行中"
            } else if !s.queue.is_empty() {
                "对话有排队消息"
            } else if !s.background.is_empty() {
                "对话有后台任务"
            } else if s.pinned {
                "常驻对话需取消常驻或结束进程"
            } else if !s.releasable(0) || !ctx.supports(&s.agent, "resume") {
                "对话无法安全续聊，请手动结束进程"
            } else {
                if release_idle {
                    s.release();
                    if s.publish(ctx).is_err() {
                        tracing::warn!("保存更新前的空闲会话状态失败");
                    }
                } else {
                    activity.idle_chats += 1;
                }
                continue;
            };
            *activity.blockers.entry(reason).or_default() += 1;
        }
        activity
    }
    pub async fn busy_in(&self, path: &Path) -> bool {
        self.state
            .lock()
            .await
            .sessions
            .values()
            .any(|s| s.occupied() && Path::new(&s.cwd).starts_with(path))
    }
    pub async fn disconnect(&self, peer: &str) {
        let mut store = self.state.lock().await;
        let Store { sessions, ctx } = &mut *store;
        for session in sessions
            .values_mut()
            .filter(|s| s.controller.as_deref() == Some(peer))
        {
            session.control(None);
            if session.publish(ctx).is_err() {
                tracing::warn!("保存会话控制状态失败");
            }
        }
    }
    async fn detect(&self, refresh: bool) {
        let _probe = self.probe.lock().await;
        let (programs, previous) = {
            let store = self.state.lock().await;
            if !refresh && now().saturating_sub(store.ctx.checked) < 60_000 {
                return;
            }
            (
                store.ctx.programs.clone(),
                if refresh {
                    vec![]
                } else {
                    store.ctx.agents.clone()
                },
            )
        };
        let agents = detect::all(programs, previous).await;
        let mut store = self.state.lock().await;
        let ctx = &mut store.ctx;
        ctx.agents = agents;
        ctx.streams = ctx
            .programs
            .keys()
            .filter(|id| ctx.supports(id, "stream"))
            .cloned()
            .collect();
        ctx.checked = now();
    }
    async fn models(&self, params: &Value) -> Result<ModelCatalog> {
        tokio::time::timeout(Duration::from_secs(20), self.probe_models(params))
            .await
            .context("读取本机模型超时，请重试")?
    }
    async fn probe_models(&self, params: &Value) -> Result<ModelCatalog> {
        let agent = required(params, "agent")?;
        let _probe = self.model_probe.lock().await;
        let (program, cwd) = {
            let store = self.state.lock().await;
            let ctx = &store.ctx;
            ensure!(ctx.supports(agent, "chat"), "此程序不支持聊天模型列表");
            let cwd = if params["cwd"].is_null() {
                None
            } else {
                Some(ctx.workspace.trusted_dir(required(params, "cwd")?)?)
            };
            (ctx.programs[agent].clone(), cwd)
        };
        // 未信任项目只能查询用户级配置，不能在项目目录启动 CLI。
        match agent {
            "codex" | "pi" | "opencode" => {
                let temp;
                let dir = match cwd.as_deref() {
                    Some(dir) => dir,
                    None => {
                        temp = tempfile::tempdir()?;
                        temp.path()
                    }
                };
                match agent {
                    "pi" => vibe_agent_pi::models(&program, dir, str_at(params, "model")).await,
                    "opencode" => vibe_agent_opencode::models(&program, dir).await,
                    _ => vibe_agent_codex::models(&program, dir).await,
                }
            }
            "claude" => vibe_agent_claude::models(&program, cwd.as_deref()).await,
            _ => bail!("此程序不支持聊天模型列表"),
        }
        .map_err(|_| anyhow::anyhow!("未能读取本机模型，请检查 CLI 版本或手动填写模型名"))
    }
    async fn update_defaults(&self, peer: &str, params: &Value) -> Result<Option<ModelCatalog>> {
        let query = {
            let store = self.state.lock().await;
            let session = store
                .sessions
                .get(required(params, "id")?)
                .context("会话不存在")?;
            session.authorize(peer, params)?;
            let next = options(params, &session.agent)?;
            if !session.needs_defaults(&next) {
                return Ok(None);
            }
            json!({"agent":session.agent,"cwd":session.cwd,"model":next.model})
        };
        Ok(Some(self.models(&query).await?))
    }
    pub async fn handle(&self, peer: &str, method: &str, params: Value) -> Result<Value> {
        if method.starts_with("history.") {
            let _guard = if method != "history.list" {
                Some(self.history_changes.lock().await)
            } else {
                None
            };
            return self.history(peer, method, &params).await;
        }
        if matches!(
            method,
            "agent.list"
                | "agent.models"
                | "session.create"
                | "session.send"
                | "session.mode"
                | "session.compact"
                | "session.fork"
                | "session.rollback"
        ) {
            self.detect(params["refresh"] == true).await;
        }
        if method == "agent.models" {
            return Ok(json!(self.models(&params).await?));
        }
        if method == "session.mode" && params["mode"] == "chat" {
            return self.return_to_chat(peer, &params).await;
        }
        if matches!(
            method,
            "session.send"
                | "session.mode"
                | "session.fork"
                | "session.compact"
                | "session.rollback"
        ) {
            self.preflight(peer, &params).await?;
        }
        if method == "session.fork" {
            return self.copy_session(peer, &params).await;
        }
        let catalog = if method == "session.update" && params["options"].is_object() {
            // 重启后可能先接管旧会话，恢复默认值和原生续聊都依赖本机能力。
            self.detect(false).await;
            self.update_defaults(peer, &params).await?
        } else {
            None
        };
        let mut store = self.state.lock().await;
        let Store { sessions, ctx } = &mut *store;
        match method {
            "agent.list" => Ok(json!(ctx.agents)),
            "agent.settings" => Ok(json!(ctx.settings)),
            "agent.configure" => {
                ctx.history.clear();
                ctx.settings.merge(&ctx.db, params)
            }
            "agent.clearCache" => {
                store.cleanup(true)?;
                Ok(json!({"ok":true}))
            }
            "session.list" => {
                let mut list = sessions
                    .values()
                    .filter(|s| ctx.accessible(s))
                    .collect::<Vec<_>>();
                list.sort_by_key(|s| std::cmp::Reverse(s.updated_at));
                Ok(json!(list))
            }
            "session.create" => store.create(peer, &params),
            _ => store.control(peer, method, &params, catalog),
        }
    }

    async fn copy_session(&self, peer: &str, params: &Value) -> Result<Value> {
        let mut store = self.state.lock().await;
        let source = store.copy_source(peer, params)?;
        let native = source.native_id.clone().context("还没有原生会话")?;
        let mut copy = Session::new(
            peer,
            source.cwd.clone(),
            &source.agent,
            "chat",
            &format!("副本 · {}", source.title),
            source.options.clone(),
        );
        copy.default_model = source.default_model.clone();
        copy.default_effort = source.default_effort.clone();
        copy.active_model = source.active_model.clone();
        copy.active_effort = source.active_effort.clone();
        let id = source.id.clone();
        if source.agent == "claude" {
            let revision = source.revision;
            let cwd = source.cwd.clone();
            drop(store);
            let point = tokio::task::spawn_blocking(move || {
                vibe_agent_claude::history::fork_point(&cwd, &native, None)
                    .map(|point| (native, point))
            })
            .await??;
            store = self.state.lock().await;
            ensure!(
                store.copy_source(peer, params)?.revision == revision,
                "原会话已变化，请重新复制"
            );
            copy.claude_fork = Some(point);
        } else {
            copy.fork_pending = true;
            copy.copying_from = Some(id.clone());
            copy.start_chat(&store.ctx, None, Some(native))?;
        }
        let tx = store.ctx.db.transaction()?;
        tx.execute("INSERT INTO messages(session_id,id,data) SELECT ?1,id,data FROM messages WHERE session_id=?2 ORDER BY rowid", [&copy.id, &id])?;
        copy.persist(&tx)?;
        tx.commit()?;
        store.insert(copy)
    }
}

impl Store {
    fn copy_source(&self, peer: &str, params: &Value) -> Result<&Session> {
        let id = required(params, "id")?;
        let session = self.sessions.get(id).context("会话不存在或已移除")?;
        session.authorize(peer, params)?;
        self.ctx.workspace.trusted_dir(&session.cwd)?;
        self.check_copying(id)?;
        ensure!(
            session.mode == "chat" && self.ctx.supports(&session.agent, "fork"),
            "当前会话不支持复制"
        );
        ensure!(
            !session.fork_pending
                && !session.running()
                && session.background.is_empty()
                && session.approvals.is_empty()
                && session.queue.is_empty(),
            "复制前请先结束当前任务、后台任务和消息队列"
        );
        ensure!(
            session.agent == "claude" || self.room(),
            "已达最大并行任务数"
        );
        Ok(session)
    }

    // 在原生 CLI 完成复制前，不能向原会话插入新回合或回退。
    fn check_copying(&self, id: &str) -> Result<()> {
        ensure!(
            !self
                .sessions
                .values()
                .any(|s| s.copying_from.as_deref() == Some(id)),
            "正在复制此会话，请稍后重试"
        );
        Ok(())
    }

    fn memory_stats(&self) -> (usize, u64) {
        let mut ids = HashSet::new();
        let mut bytes = 0;
        for cached in self.ctx.history.values() {
            bytes += cached.bytes;
            ids.extend(
                cached
                    .entries
                    .iter()
                    .map(|row| (&row.agent, &row.cwd, &row.native_id)),
            );
        }
        for session in self.sessions.values().filter(|s| s.process.is_none()) {
            bytes += session.terminal.len() as u64;
        }
        (ids.len(), bytes)
    }
    fn session_cleanable(&self, session: &Session, copying: &HashSet<&str>) -> bool {
        !session.occupied()
            && !session.pinned
            && !session.fork_pending
            && !copying.contains(session.id.as_str())
    }
    fn room(&self) -> bool {
        self.sessions.values().filter(|s| s.running()).count() < self.ctx.settings.max_parallel
    }
    fn cleanup(&mut self, clear: bool) -> Result<()> {
        self.cleanup_with_count(clear)?;
        Ok(())
    }
    fn cleanup_with_count(&mut self, clear: bool) -> Result<usize> {
        let ctx = &mut self.ctx;
        if clear {
            ctx.history.clear();
            ctx.checked = 0;
        }
        let mut released = 0usize;
        for session in self.sessions.values_mut() {
            if ctx.supports(&session.agent, "resume")
                && session.releasable(ctx.settings.idle_minutes)
            {
                session.release();
                session.publish(ctx)?;
                released += 1;
            }
            if clear && session.process.is_none() {
                session.terminal = String::new();
            }
        }
        if clear {
            ctx.db
                .execute_batch("PRAGMA wal_checkpoint(TRUNCATE); PRAGMA shrink_memory;")?;
        }
        Ok(released)
    }
    fn insert(&mut self, mut session: Session) -> Result<Value> {
        session.publish(&self.ctx)?;
        let value = json!(&session);
        self.sessions.insert(session.id.clone(), session);
        Ok(value)
    }
    fn create(&mut self, peer: &str, params: &Value) -> Result<Value> {
        let agent = required(params, "agent")?;
        let cwd = required(params, "cwd")?;
        let mode = required(params, "mode")?;
        ensure!(matches!(mode, "terminal" | "chat"), "未知会话模式");
        ensure!(
            self.ctx.supports(agent, mode),
            "未启用该程序或当前版本缺少所需能力"
        );
        self.ctx.workspace.trusted_dir(cwd)?;
        let settings = options(params, agent)?;
        let title = match str_at(params, "title").trim() {
            "" if mode == "terminal" => "终端",
            "" => "新会话",
            title => title,
        };
        let mut session = Session::new(peer, cwd.into(), agent, mode, title, settings);
        if mode == "terminal" {
            ensure!(self.room(), "已达最大并行任务数");
            session.start_terminal(&self.ctx, params, None)?;
        }
        self.insert(session)
    }
    fn control(
        &mut self,
        peer: &str,
        method: &str,
        params: &Value,
        catalog: Option<ModelCatalog>,
    ) -> Result<Value> {
        let id = required(params, "id")?;
        let room = self.room();
        if matches!(
            method,
            "session.send"
                | "session.mode"
                | "session.compact"
                | "session.rollback"
                | "session.delete"
                | "session.releaseIdle"
        ) {
            self.check_copying(id)?;
        }
        let session = self.sessions.get_mut(id).context("会话不存在或已移除")?;
        let ctx = &self.ctx;
        if !matches!(method, "session.end" | "session.delete") {
            ensure!(ctx.accessible(session), "会话工作目录不可访问");
        }
        match method {
            "session.get" => return session.snapshot(ctx),
            "session.take" => session.control(Some(peer)),
            "session.read" => session.unread = false,
            _ => {
                session.authorize(peer, params)?;
                ensure!(
                    !session.fork_pending
                        || matches!(method, "session.end" | "session.delete" | "session.answer"),
                    "会话复制尚未完成"
                );
                if method == "session.delete" {
                    return self.delete(id);
                }
                if method.starts_with("terminal.") {
                    ctx.workspace.trusted_dir(&session.cwd)?;
                    session.terminal(method, params)?;
                    return Ok(json!({"ok":true}));
                }
                if !method.starts_with("session.") {
                    bail!("未知会话请求");
                }
                session.command(ctx, method, params, room, catalog)?;
                session.updated_at = now();
            }
        }
        session.publish(ctx)?;
        Ok(json!(session))
    }
}

#[cfg(unix)]
#[tokio::test]
async fn failed_fork_unblocks_source_and_keeps_copy_read_only() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let cwd = dir.path().canonicalize()?.join("repo");
    std::fs::create_dir(&cwd)?;
    let data = dir.path().join("client");
    let workspace = Workspace::new(&data, vec![cwd.clone()])?;
    workspace
        .handle("project.trust", json!({"path":cwd}))
        .await?;
    let manager = Manager::new(
        &data,
        workspace,
        false,
        BTreeMap::from([("codex".into(), "false".into())]),
        broadcast::channel(16).0,
    )?;
    let mut store = manager.state.lock().await;
    store.ctx.agents = vec![json!({"id":"codex","available":true,"capabilities":["chat","fork"]})];
    let mut source = Session::new(
        "pc",
        cwd.display().to_string(),
        "codex",
        "chat",
        "原会话",
        Options::default(),
    );
    source.native_id = Some(vibe_agent_api::id());
    let params = json!({"id":source.id, "epoch":1,"text":"新消息"});
    store.insert(source)?;
    drop(store);

    // 单线程运行时中先核对复制锁，随后让启动失败的进程释放锁。
    let copy = manager.copy_session("pc", &params).await?;
    let copy_params = json!({"id":copy["id"], "epoch":1,"text":"新消息"});
    let mut store = manager.state.lock().await;
    assert!(store.copy_source("pc", &params).is_err());
    for method in [
        "session.send",
        "session.rollback",
        "session.delete",
        "session.releaseIdle",
    ] {
        let err = store.control("pc", method, &params, None).unwrap_err();
        assert!(err.to_string().contains("正在复制"));
    }
    drop(store);
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let mut store = manager.state.lock().await;
            let snapshot = store.control("pc", "session.get", &copy_params, None)?;
            if snapshot["session"]["status"] == "error" {
                assert_eq!(snapshot["session"]["forkPending"], true);
                assert!(snapshot["session"]["nativeId"].is_null());
                assert!(
                    store
                        .control("pc", "session.send", &copy_params, None)
                        .is_err()
                );
                store.copy_source("pc", &params)?;
                store.control("pc", "session.delete", &copy_params, None)?;
                return Ok(());
            }
            drop(store);
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await?
}

#[tokio::test]
async fn storage_prune_respects_protection_and_keeps_native_history_visible() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let cwd = dir.path().canonicalize()?.join("repo");
    std::fs::create_dir(&cwd)?;
    let data = dir.path().join("client");
    let workspace = Workspace::new(&data, vec![cwd.clone()])?;
    let (tx, mut rx) = broadcast::channel(32);
    let manager = Manager::new(&data, workspace, false, BTreeMap::new(), tx)?;
    {
        let mut store = manager.state.lock().await;
        let make = |title: &str, archived: bool, pinned: bool, age_days: u64, queued: bool| {
            let mut s = Session::new(
                "pc",
                cwd.display().to_string(),
                "codex",
                "chat",
                title,
                Options::default(),
            );
            s.native_id = Some(vibe_agent_api::id());
            s.archived = archived;
            s.pinned = pinned;
            s.updated_at = now().saturating_sub(age_days * 86_400_000);
            if queued {
                s.queue.push(vibe_agent_api::Input {
                    id: vibe_agent_api::id(),
                    text: "待发".into(),
                    attachments: vec!["/tmp/a.txt".into()],
                });
            }
            s
        };
        let archived = make("归档旧会话", true, false, 40, false);
        let old = make("30天前非归档", false, false, 35, false);
        let pinned = make("常驻旧会话", true, true, 50, false);
        let queued = make("排队旧会话", true, false, 50, true);
        let recent = make("最近会话", false, false, 1, false);
        for s in [archived, old, pinned, queued, recent] {
            s.record(&store.ctx.db, &vibe_agent_api::Message::new("user", "hi"))?;
            s.record(
                &store.ctx.db,
                &vibe_agent_api::Message::new("assistant", "ok"),
            )?;
            store.insert(s)?;
        }
        store.ctx.db.execute(
            "INSERT INTO hidden(agent,native_id) VALUES ('codex','manual-hidden')",
            [],
        )?;
    }
    let report = manager.storage_report().await?;
    assert_eq!(report.total_sessions, 5);
    assert_eq!(report.cleanable_archived, 1);
    assert_eq!(report.cleanable_archived_messages, 2);
    assert_eq!(report.cleanable_older_30d, 2);
    assert_eq!(report.cleanable_inactive, 3);
    assert_eq!(report.hidden_history, 1);
    assert_eq!(manager.protected_attachments().await.len(), 1);

    let (removed, msgs) = manager.prune_sessions("archived").await?;
    assert_eq!((removed, msgs), (1, 2));
    // 批量清理不写入 hidden 表，保留原版 CLI 历史可见性。
    let after_archived = manager.storage_report().await?;
    assert_eq!(after_archived.hidden_history, 1);
    assert_eq!(after_archived.total_sessions, 4);

    let (removed_30d, msgs_30d) = manager.prune_sessions("older30d").await?;
    assert_eq!((removed_30d, msgs_30d), (1, 2));
    // 常驻、排队、最近会话均保留。
    let after_30d = manager.storage_report().await?;
    assert_eq!(after_30d.total_sessions, 3);
    assert_eq!(after_30d.pinned_sessions, 1);
    assert_eq!(after_30d.active_sessions, 1);

    let restored = manager.restore_hidden_history().await?;
    assert_eq!(restored, 1);
    assert_eq!(manager.storage_report().await?.hidden_history, 0);

    let mut removed_events = 0;
    while let Ok(ev) = rx.try_recv() {
        if ev["type"] == "removed" {
            removed_events += 1;
        }
    }
    assert_eq!(removed_events, 2);
    Ok(())
}
