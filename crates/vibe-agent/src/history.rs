use super::{CachedHistory, Context, Manager, Session, Store, required};
use anyhow::{Context as _, Result, bail, ensure};
use serde_json::{Value, json};
use std::path::Path;
use uuid::Uuid;
use vibe_agent_api::{History, Message, Options, now};
use vibe_agent_claude::history as claude;
use vibe_agent_codex::history as codex;
use vibe_agent_opencode::history as opencode;
use vibe_agent_pi::history as pi;

// Pi 的自定义 ID 只在项目内唯一，且不含冒号。兼容原有的两列隐藏记录。
pub(super) fn index_id<'a>(agent: &str, cwd: &str, id: &'a str) -> std::borrow::Cow<'a, str> {
    if agent == "pi" {
        format!("{id}:{cwd}").into()
    } else {
        id.into()
    }
}

fn authorized(ctx: &Context, entry: &History) -> bool {
    ctx.settings.enabled(&entry.agent)
        && (match entry.agent.as_str() {
            "pi" => pi::valid_id(&entry.native_id),
            "opencode" => opencode::valid_id(&entry.native_id),
            _ => Uuid::parse_str(&entry.native_id).is_ok(),
        })
        && ctx
            .workspace
            .resolve(&entry.cwd)
            .is_ok_and(|path| path.is_dir() && path == Path::new(&entry.cwd))
}

impl Manager {
    async fn discover(&self, params: &Value, refresh: bool) -> Result<Vec<History>> {
        let cwd = params["cwd"].as_str();
        let agent = params["agent"].as_str();
        let lookup = params["nativeId"].as_str();
        let (programs, roots, settings, project) = {
            let store = self.state.lock().await;
            let ctx = &store.ctx;
            if let Some(dir) = cwd {
                ctx.workspace.resolve(dir)?;
            }
            let key = (
                cwd.unwrap_or_default().to_owned(),
                agent.unwrap_or_default().to_owned(),
            );
            if !refresh
                && lookup.is_none()
                && let Some(index) = ctx.history.get(&key)
                && now().saturating_sub(index.at) < 20_000
            {
                return store.filter(index.entries.clone());
            }
            (
                ctx.programs.clone(),
                cwd.map(|dir| vec![dir.into()])
                    .unwrap_or_else(|| ctx.workspace.roots().to_vec()),
                ctx.settings.clone(),
                cwd.and_then(|dir| ctx.workspace.trusted_dir(dir).ok()),
            )
        };
        let codex_list = async {
            if settings.codex_history && agent.is_none_or(|a| a == "codex") {
                codex::list(&programs["codex"], cwd, lookup).await
            } else {
                Ok(Vec::new())
            }
        };
        let claude_list = async {
            if settings.claude_history && agent.is_none_or(|a| a == "claude") {
                claude::list(
                    programs["claude"].clone(),
                    roots.clone(),
                    lookup.map(str::to_owned),
                )
                .await
            } else {
                Ok(Vec::new())
            }
        };
        let pi_list = async {
            if settings.pi_history && agent.is_none_or(|a| a == "pi") {
                pi::list(roots.clone(), project, lookup.map(str::to_owned)).await
            } else {
                Ok(Vec::new())
            }
        };
        let opencode_list = async {
            if settings.opencode_history && agent.is_none_or(|a| a == "opencode") {
                opencode::list(roots.clone(), lookup.map(str::to_owned)).await
            } else {
                Ok(Vec::new())
            }
        };
        let (codex_result, claude_result, pi_result, opencode_result) =
            tokio::join!(codex_list, claude_list, pi_list, opencode_list);
        let mut rows = match agent {
            Some("codex") => codex_result?,
            Some("claude") => claude_result?,
            Some("pi") => pi_result?,
            Some("opencode") => opencode_result?,
            None => {
                let mut rows = codex_result.unwrap_or_default();
                rows.extend(claude_result.unwrap_or_default());
                rows.extend(pi_result.unwrap_or_default());
                rows.extend(opencode_result.unwrap_or_default());
                rows
            }
            _ => bail!("未知的原生历史来源"),
        };
        let mut store = self.state.lock().await;
        rows.retain(|entry| {
            cwd.is_none_or(|cwd| entry.cwd == cwd)
                && lookup.is_none_or(|id| entry.native_id == id)
                && authorized(&store.ctx, entry)
        });
        rows.sort_by_key(|h| std::cmp::Reverse(h.updated_at));
        let key = (
            cwd.unwrap_or_default().to_owned(),
            agent.unwrap_or_default().to_owned(),
        );
        if lookup.is_none() {
            if store.ctx.history.len() >= 32 {
                store.ctx.history.clear();
            }
            let bytes = rows
                .iter()
                .map(|entry| serde_json::to_vec(entry).map_or(0, |row| row.len() as u64))
                .sum();
            store.ctx.history.insert(
                key,
                CachedHistory {
                    at: now(),
                    entries: rows.clone(),
                    bytes,
                },
            );
        }
        store.filter(rows)
    }
    pub(crate) async fn history(&self, peer: &str, method: &str, params: &Value) -> Result<Value> {
        if method == "history.list" {
            let mut entries = self.discover(params, params["refresh"] == true).await?;
            entries.truncate(2000);
            return Ok(json!(entries));
        }
        let agent = required(params, "agent")?;
        let id = required(params, "nativeId")?;
        let mut matches = self
            .discover(params, true)
            .await?
            .into_iter()
            .filter(|item| item.agent == agent && item.native_id == id);
        let entry = matches
            .next()
            .context("该历史已移除、隐藏或位于授权范围之外")?;
        ensure!(
            agent != "pi" || matches.next().is_none(),
            "多个项目存在同名 Pi 会话，请指定项目目录"
        );
        let program = self.state.lock().await.ctx.programs[agent].clone();
        if method == "history.delete" {
            ensure!(
                agent == "codex" && params["confirm"] == true,
                "请确认删除该 Codex 原生历史"
            );
            ensure!(
                entry.session_id.is_none() && !entry.active,
                "原生会话仍有关联或正在运行"
            );
            codex::delete(&program, id, &entry.cwd).await?;
            self.state.lock().await.ctx.history.clear();
            return Ok(json!({"ok":true}));
        }
        ensure!(
            matches!(method, "history.open" | "history.attach"),
            "不支持的历史请求"
        );
        let attach = method == "history.attach";
        if let Some(session_id) = &entry.session_id {
            let state = self.state.lock().await;
            let existing = state.sessions.get(session_id).context("会话已关闭")?;
            if !attach || existing.process.is_some() {
                return Ok(json!(existing));
            }
        }
        let (messages, active) = if attach {
            ensure!(agent == "claude" && entry.attachable, "该原生会话无法附着");
            (vec![], true)
        } else {
            read(&entry, &program).await?
        };
        let mut store = self.state.lock().await;
        ensure!(authorized(&store.ctx, &entry), "会话授权已变化");
        let existing = store
            .sessions
            .values()
            .find(|s| s.agent == agent && s.native_id.as_deref() == Some(id) && s.cwd == entry.cwd);
        if let Some(session) = existing
            && (!attach || session.process.is_some())
        {
            return Ok(json!(session));
        }
        let mut session = Session::new(
            peer,
            entry.cwd.clone(),
            agent,
            "chat",
            &entry.title,
            Options::default(),
        );
        session.native_id = Some(id.into());
        session.updated_at = entry.updated_at;
        if attach {
            ensure!(store.room(), "已达最大并发任务数");
            if let Some(session_id) = &entry.session_id {
                let Store { sessions, ctx } = &mut *store;
                let existing = sessions.get_mut(session_id).context("会话已变化，请重试")?;
                existing.start_terminal(ctx, params, entry.attach_id.as_deref())?;
                existing.control(Some(peer));
                existing.publish(ctx)?;
                return Ok(json!(existing));
            }
            session.start_terminal(&store.ctx, params, entry.attach_id.as_deref())?;
        } else {
            if active {
                session.status = "interrupted".into();
            }
            let tx = store.ctx.db.transaction()?;
            for message in messages {
                session.record(&tx, &message)?;
            }
            session.persist(&tx)?;
            tx.commit()?;
        }
        store.insert(session)
    }
    /// 原生 TUI 可能增加或回退对话，切回聊天时按已知 ID 重新读取该会话的记录。
    pub(crate) async fn return_to_chat(&self, peer: &str, params: &Value) -> Result<Value> {
        let sid = required(params, "id")?;
        let (agent, program, cwd, id) = {
            let store = self.state.lock().await;
            let session = store.sessions.get(sid).context("会话不存在")?;
            session.authorize(peer, params)?;
            ensure!(
                session.mode == "terminal" && !session.occupied(),
                "请先结束当前终端"
            );
            let id = session
                .native_id
                .clone()
                .context("请从原生历史中选择刚才使用的会话")?;
            store.ctx.workspace.trusted_dir(&session.cwd)?;
            ensure!(
                store.ctx.supports(&session.agent, "chat"),
                "此版本仅支持原生终端"
            );
            (
                session.agent.clone(),
                store.ctx.programs[&session.agent].clone(),
                session.cwd.clone(),
                id,
            )
        };
        let (messages, busy) = match agent.as_str() {
            "codex" => codex::read(&program, &id, &cwd).await?,
            "opencode" => opencode::read(cwd.clone(), id.clone()).await?,
            "pi" => {
                let dir = cwd.clone();
                let native = id.clone();
                let messages = tokio::task::spawn_blocking(move || {
                    let path = pi::session_file(Path::new(&dir), &native)?;
                    pi::read(Path::new(&dir), &native, path)
                })
                .await??;
                (messages, false)
            }
            "claude" => {
                let rows =
                    claude::list(program, vec![cwd.clone().into()], Some(id.clone())).await?;
                let entry = rows
                    .iter()
                    .find(|row| row.cwd == cwd && row.native_id == id)
                    .context("未找到此原生会话的持久记录，请检查终端是否已完成首轮对话")?;
                read(entry, "").await?
            }
            _ => bail!("此 Agent 仅支持终端"),
        };
        ensure!(!busy, "原生会话仍有进程在使用，请先结束原会话");
        let mut store = self.state.lock().await;
        let Store { sessions, ctx } = &mut *store;
        let session = sessions.get_mut(sid).context("会话已关闭")?;
        session.authorize(peer, params)?;
        ctx.workspace.trusted_dir(&cwd)?;
        ensure!(
            session.mode == "terminal"
                && !session.occupied()
                && session.native_id.as_ref() == Some(&id),
            "会话状态已变化，请刷新"
        );
        let tx = ctx.db.transaction()?;
        if !messages.is_empty() || matches!(agent.as_str(), "pi" | "opencode") {
            tx.execute("DELETE FROM messages WHERE session_id=?1", [sid])?;
            for message in messages {
                session.record(&tx, &message)?;
            }
        }
        tx.commit()?;
        session.terminal = String::new();
        session.mode = "chat".into();
        session.status = "idle".into();
        session.epoch += 1;
        session.seq += 1;
        session.updated_at = now();
        session.publish(ctx)?;
        Ok(json!(session))
    }
    pub(crate) async fn preflight(&self, peer: &str, params: &Value) -> Result<()> {
        let (agent, program, id, cwd) = {
            let store = self.state.lock().await;
            let session = store
                .sessions
                .get(required(params, "id")?)
                .context("会话不存在")?;
            session.authorize(peer, params)?;
            store.ctx.workspace.trusted_dir(&session.cwd)?;
            if session.process.is_some() {
                return Ok(());
            }
            if let Some((source, point)) = session.claude_fork.clone() {
                ensure!(
                    store.ctx.supports("claude", "fork"),
                    "当前 Claude Code 不支持复制会话"
                );
                let cwd = session.cwd.clone();
                drop(store);
                tokio::task::spawn_blocking(move || {
                    claude::fork_point(&cwd, &source, Some(&point))
                })
                .await?
                .context("未找到复制时的 Claude Code 对话，请先恢复原生历史再重试")?;
                return Ok(());
            }
            let Some(native_id) = &session.native_id else {
                return Ok(());
            };
            ensure!(
                store.ctx.supports(&session.agent, "resume"),
                "当前版本没有可核实的原生会话恢复能力"
            );
            let program = store
                .ctx
                .programs
                .get(&session.agent)
                .context("本机没有该 Agent")?;
            (
                session.agent.clone(),
                program.clone(),
                native_id.clone(),
                session.cwd.clone(),
            )
        };
        let busy = match agent.as_str() {
            "claude" => claude::state(&claude::active(&program, Some(&cwd)).await?, &id).is_some(),
            "codex" => codex::active(&program, &id, &cwd).await?,
            "opencode" => opencode::active(cwd, id).await?,
            "pi" => {
                // Pi 没有可查询的跨进程占用状态。至少确认可恢复到原目录的唯一文件。
                tokio::task::spawn_blocking(move || pi::session_file(Path::new(&cwd), &id))
                    .await??;
                false
            }
            _ => false,
        };
        ensure!(
            !busy,
            "原生会话仍在运行或无法确定写入归属，请先在主机结束原会话"
        );
        Ok(())
    }
}

async fn read(entry: &History, program: &str) -> Result<(Vec<Message>, bool)> {
    match entry.agent.as_str() {
        "codex" => codex::read(program, &entry.native_id, &entry.cwd).await,
        "opencode" => opencode::read(entry.cwd.clone(), entry.native_id.clone()).await,
        "pi" => {
            let entry = entry.clone();
            let path = entry.file.context("缺少 Pi 会话路径")?;
            let messages = tokio::task::spawn_blocking(move || {
                pi::read(Path::new(&entry.cwd), &entry.native_id, path)
            })
            .await??;
            Ok((messages, false))
        }
        "claude" => {
            let entry = entry.clone();
            let active = entry.active;
            let messages = tokio::task::spawn_blocking(move || claude::read(&entry)).await??;
            Ok((messages, active))
        }
        _ => bail!("此 Agent 不支持读取历史"),
    }
}

impl Store {
    fn filter(&self, mut entries: Vec<History>) -> Result<Vec<History>> {
        let mut hidden = self
            .ctx
            .db
            .prepare_cached("SELECT 1 FROM hidden WHERE agent=?1 AND native_id=?2")?;
        entries.retain_mut(|entry| {
            if !authorized(&self.ctx, entry)
                || hidden
                    .exists([
                        entry.agent.as_str(),
                        &index_id(&entry.agent, &entry.cwd, &entry.native_id),
                    ])
                    .unwrap_or(true)
            {
                return false;
            }
            if let Some(session) = self.sessions.values().find(|s| {
                s.agent == entry.agent
                    && s.native_id.as_ref() == Some(&entry.native_id)
                    && s.cwd == entry.cwd
            }) {
                entry.session_id = Some(session.id.clone());
                if session.process.is_some() {
                    entry.active = true;
                    entry.attachable = false;
                }
            }
            true
        });
        Ok(entries)
    }
}
