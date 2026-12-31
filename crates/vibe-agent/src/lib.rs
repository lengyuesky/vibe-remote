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
    path::Path,
    sync::{Arc, Weak},
    time::Duration,
};
use tokio::sync::{Mutex, broadcast};
use vibe_agent_api::{History, ModelCatalog, Options, now, str_at};
use vibe_workspace::Workspace;

type Shared = Arc<Mutex<Store>>;
struct CachedHistory {
    at: u64,
    entries: Vec<History>,
    bytes: u64,
}
type Index = HashMap<(String, String), CachedHistory>;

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
        let (db, settings, sessions) = state::open(dir)?;
        let programs = detect::programs(shell, programs);
        let state = Arc::new_cyclic(|weak| {
            Mutex::new(Store {
                sessions,
                ctx: Context {
                    db,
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
        let mut ids = HashSet::new();
        let mut bytes = 0;
        for cached in store.ctx.history.values() {
            bytes += cached.bytes;
            ids.extend(
                cached
                    .entries
                    .iter()
                    .map(|row| (&row.agent, &row.native_id)),
            );
        }
        for session in store.sessions.values().filter(|s| s.process.is_none()) {
            bytes += session.terminal.len() as u64;
        }
        (ids.len(), bytes)
    }
    pub async fn busy(&self) -> bool {
        self.state
            .lock()
            .await
            .sessions
            .values()
            .any(Session::occupied)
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
            "codex" => {
                let temp;
                let dir = match cwd.as_deref() {
                    Some(dir) => dir,
                    None => {
                        temp = tempfile::tempdir()?;
                        temp.path()
                    }
                };
                vibe_agent_codex::models(&program, dir).await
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
            if !session.needs_defaults(&options(params, &session.agent)?) {
                return Ok(None);
            }
            json!({"agent":session.agent,"cwd":session.cwd})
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
}

impl Store {
    fn room(&self) -> bool {
        self.sessions.values().filter(|s| s.running()).count() < self.ctx.settings.max_parallel
    }
    fn cleanup(&mut self, clear: bool) -> Result<()> {
        let ctx = &mut self.ctx;
        if clear {
            ctx.history.clear();
            ctx.checked = 0;
        }
        for session in self.sessions.values_mut() {
            if ctx.supports(&session.agent, "resume")
                && session.releasable(ctx.settings.idle_minutes)
            {
                session.release();
                session.publish(ctx)?;
            }
            if clear && session.process.is_none() {
                session.terminal = String::new();
            }
        }
        if clear {
            ctx.db
                .execute_batch("PRAGMA wal_checkpoint(TRUNCATE); PRAGMA shrink_memory;")?;
        }
        Ok(())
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
                if method == "session.delete" {
                    return self.delete(id);
                }
                if method == "session.fork" {
                    ensure!(
                        room && !session.running() && ctx.supports(&session.agent, "fork"),
                        "当前会话无法分叉，请确认会话空闲且支持分叉"
                    );
                    let source = session.native_id.clone().context("还没有原生会话")?;
                    let mut fork = Session::new(
                        peer,
                        session.cwd.clone(),
                        &session.agent,
                        "chat",
                        &format!("{} · 分支", session.title),
                        session.options.clone(),
                    );
                    fork.default_model = session.default_model.clone();
                    fork.default_effort = session.default_effort.clone();
                    fork.start_chat(ctx, None, Some(source))?;
                    let tx = ctx.db.unchecked_transaction()?;
                    tx.execute("INSERT INTO messages(session_id,id,data) SELECT ?1,id,data FROM messages WHERE session_id=?2 ORDER BY rowid",[&fork.id,id])?;
                    fork.persist(&tx)?;
                    tx.commit()?;
                    return self.insert(fork);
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
