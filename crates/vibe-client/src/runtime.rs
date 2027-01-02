use crate::{CLIENT_VERSION, Config};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Instant,
};
use tokio::sync::{RwLock, broadcast};
use vibe_agent::Manager;
use vibe_protocol::{Command, db, digest, now, update::Updater};
use vibe_workspace::{Workspace, compact_sqlite, sqlite_metrics};

pub enum Updates {
    Cli(Updater),
    Desktop(Arc<crate::desktop::Updates>),
    Unmanaged,
}

pub struct Runtime {
    workspace: Workspace,
    pub agents: Manager,
    pub events: broadcast::Sender<Value>,
    store: Mutex<Connection>,
    store_path: PathBuf,
    metrics: Arc<Mutex<sysinfo::System>>,
    since: Instant,
    shell: bool,
    updates: Updates,
    history: Mutex<VecDeque<String>>,
    /// 独占操作不能与启动会话交错。桌面更新确认空闲后置为 true，拒绝新命令。
    restarting: RwLock<bool>,
}

impl Runtime {
    pub fn new(dir: &Path, config: &Config, updates: Updates) -> Result<Arc<Self>> {
        let workspace = Workspace::new(dir, config.roots.clone())?;
        let (events, _) = broadcast::channel(1024);
        let agents = Manager::new(
            dir,
            workspace.clone(),
            config.shell,
            config.programs.clone(),
            events.clone(),
        )?;
        let store_path = dir.join("host.sqlite3");
        let store = db(&store_path)?;
        store.execute_batch(
            "CREATE TABLE IF NOT EXISTS commands(
                browser TEXT,id TEXT,fingerprint TEXT,created INTEGER,result TEXT,
                PRIMARY KEY(browser,id)
             );
             CREATE INDEX IF NOT EXISTS command_time ON commands(created);
             PRAGMA user_version=1;",
        )?;
        // A prior process may have exited between a side effect and the durable reply.
        store.execute(
            "UPDATE commands SET result=json_object('type','reply','id',id,'error',?1)
             WHERE result IS NULL",
            ["接入端已重启，请核对实际结果"],
        )?;
        store.execute(
            "DELETE FROM commands WHERE created<? AND result IS NOT NULL",
            [now() - 7 * 86400000],
        )?;
        let mut system = sysinfo::System::new()?;
        system.refresh_cpu_usage();
        Ok(Arc::new(Self {
            workspace,
            events,
            agents,
            store: Mutex::new(store),
            store_path,
            metrics: Arc::new(Mutex::new(system)),
            since: Instant::now(),
            shell: config.shell,
            updates,
            history: Mutex::default(),
            restarting: RwLock::default(),
        }))
    }
    pub async fn begin_desktop_update(&self) -> vibe_agent::UpdateActivity {
        // 等在途命令写完回执。在同一把写锁内回收、复查并停止接单，不依赖窗口的旧快照。
        let mut restarting = self.restarting.write().await;
        let activity = self.agents.update_activity(true).await;
        if !activity.active() {
            *restarting = true;
        }
        activity
    }
    fn claim(&self, browser: &str, cmd: &Command) -> Result<Option<Value>> {
        let db = self.store.lock().unwrap();
        let hash = digest(serde_json::to_vec(cmd)?);
        let added = db.execute(
            "INSERT OR IGNORE INTO commands(browser,id,fingerprint,created) VALUES(?,?,?,?)",
            params![browser, cmd.id, hash, now()],
        )?;
        if added == 1 {
            return Ok(None);
        }
        let (prior, value): (String, Option<String>) = db.query_row(
            "SELECT fingerprint,result FROM commands WHERE browser=? AND id=?",
            params![browser, cmd.id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        ensure!(hash == prior, "重复命令的参数不同");
        Ok(Some(serde_json::from_str(
            &value.context("命令已受理，实际执行结果待核实")?,
        )?))
    }
    pub fn log(&self, detail: &str) {
        let mut log = self.history.lock().unwrap();
        if log.len() == 40 {
            log.pop_front();
        }
        log.push_back(format!("+{}s · {detail}", self.since.elapsed().as_secs()));
    }
    pub async fn handle(&self, peer: &str, admin: bool, cmd: Command) -> Result<Value> {
        let browser = peer.split_once('.').context("无效的连接标识")?.0;
        let method = cmd.method.as_str();
        ensure!(
            !cmd.id.is_empty() && cmd.id.len() <= 80 && method.len() <= 80,
            "指令格式不正确"
        );
        if matches!(
            method,
            "agent.configure" | "agent.clearCache" | "host.update" | "host.storage.maintain"
        ) {
            ensure!(admin, "请使用已通过双重验证的管理员账号");
        }
        if method == "command.status" {
            let db = self.store.lock().unwrap();
            let result: Option<Option<String>> = db
                .query_row(
                    "SELECT result FROM commands WHERE browser=? AND id=?",
                    params![browser, cmd.params["id"].as_str()],
                    |r| r.get(0),
                )
                .optional()?;
            let value = match result {
                Some(Some(reply)) => serde_json::from_str::<Value>(&reply)?,
                Some(None) => json!({"pending":true}),
                None => json!({"error":"没有找到执行记录，请核对实际结果"}),
            };
            return Ok(json!({"type":"reply","id":cmd.id,"value":value}));
        }
        // Keep the lock until the durable reply has been recorded, including slow Git calls.
        let exclusive = method == "git.worktree.remove"
            || (method == "host.update" && cmd.params["op"] == "install");
        let (write, read);
        let restarting = if exclusive {
            write = self.restarting.write().await;
            *write
        } else {
            read = self.restarting.read().await;
            *read
        };
        ensure!(
            !restarting && !matches!(&self.updates, Updates::Cli(updates) if updates.restarting()),
            "主机正在重启，请稍后再试"
        );
        let durable = !matches!(
            method,
            "host.ping"
                | "host.info"
                | "host.storage"
                | "fs.list"
                | "fs.search"
                | "fs.read"
                | "git.status"
                | "git.diff"
                | "git.branches"
                | "git.worktree.list"
                | "project.list"
                | "agent.list"
                | "agent.models"
                | "agent.settings"
                | "session.get"
                | "session.list"
                | "session.read"
                | "history.list"
                | "terminal.input"
                | "terminal.resize"
        );
        if durable && let Some(reply) = self.claim(browser, &cmd)? {
            return Ok(reply);
        }
        let started = Instant::now();
        let result = self.dispatch(peer, method, cmd.params).await;
        if result.is_ok()
            && matches!(
                method,
                "project.add"
                    | "project.trust"
                    | "project.remove"
                    | "git.clone"
                    | "git.worktree.add"
                    | "git.worktree.remove"
            )
        {
            let _ = self.events.send(json!({"type":"projects"}));
        }
        let reply = match result {
            Ok(value) => json!({"type":"reply","id":cmd.id,"value":value}),
            Err(err) => json!({"type":"reply","id":cmd.id,"error":err.to_string()}),
        };
        if durable {
            self.log(&format!(
                "{} · {} · {}ms",
                method,
                if reply.get("error").is_some() {
                    "失败"
                } else {
                    "成功"
                },
                started.elapsed().as_millis()
            ));
            self.store.lock().unwrap().execute(
                "UPDATE commands SET result=? WHERE browser=? AND id=?",
                params![reply.to_string(), browser, cmd.id],
            )?;
        }
        Ok(reply)
    }
    async fn dispatch(&self, peer: &str, method: &str, params: Value) -> Result<Value> {
        match method {
            "host.ping" => Ok(json!({"time":now()})),
            "host.info" => self.info().await,
            "host.storage" => self.storage().await,
            "host.storage.maintain" => self.maintain(&params).await,
            "host.update" => {
                let op = params["op"].as_str().context("请指定操作")?;
                if op == "install" && !matches!(self.updates, Updates::Desktop(_)) {
                    ensure!(!self.agents.busy().await, "请先结束仍在运行的任务和终端");
                }
                match &self.updates {
                    Updates::Cli(updates) => updates.request(op, &params).await,
                    Updates::Desktop(updates) => updates.request(op, &params).await,
                    Updates::Unmanaged => {
                        let note = "请在本机更新 Vibe Remote 桌面应用";
                        ensure!(op == "check", note);
                        Ok(json!({"current":CLIENT_VERSION,"available":false,"note":note}))
                    }
                }
            }
            "git.worktree.remove" => {
                let target = self
                    .workspace
                    .resolve(params["target"].as_str().context("缺少工作树路径")?)?;
                ensure!(!self.agents.busy_in(&target).await, "工作树中仍有活跃任务");
                self.workspace.handle(method, params).await
            }
            _ if matches!(method.split('.').next(), Some("project" | "fs" | "git")) => {
                self.workspace.handle(method, params).await
            }
            _ => self.agents.handle(peer, method, params).await,
        }
    }
    async fn info(&self) -> Result<Value> {
        let metrics = self.metrics.clone();
        let root = self.workspace.roots()[0].clone();
        let mut value = tokio::task::spawn_blocking(move || {
            let mut sys = metrics.lock().unwrap();
            sys.refresh_cpu_usage();
            sys.refresh_memory();
            let disk = sysinfo::Disks::new_with_refreshed_list()
                .ok()
                .and_then(|disks| {
                    disks
                        .iter()
                        .filter(|v| root.starts_with(v.mount_point()))
                        .max_by_key(|v| v.mount_point().as_os_str().len())
                        .map(|v| v.available_space())
                });
            json!({
                "platform": std::env::consts::OS, "arch": std::env::consts::ARCH,
                "version": CLIENT_VERSION, "cpu": sys.global_cpu_usage(), "memory": sys.used_memory(),
                "memoryTotal": sys.total_memory(), "diskFree": disk,
            })
        })
        .await?;
        let (indexed, cache_bytes) = self.agents.stats().await;
        value["indexed"] = json!(indexed);
        value["cacheBytes"] = json!(cache_bytes);
        value["diagnostics"] = json!(*self.history.lock().unwrap());
        value["uptime"] = json!(self.since.elapsed().as_secs());
        value["roots"] = json!(self.workspace.roots());
        value["shell"] = json!(self.shell);
        Ok(value)
    }
    async fn disk_free(&self) -> Result<Option<u64>> {
        let dir = self.workspace.private_dir().to_path_buf();
        tokio::task::spawn_blocking(move || {
            sysinfo::Disks::new_with_refreshed_list()
                .ok()
                .and_then(|disks| {
                    disks
                        .iter()
                        .filter(|v| dir.starts_with(v.mount_point()))
                        .max_by_key(|v| v.mount_point().as_os_str().len())
                        .map(|v| v.available_space())
                })
        })
        .await
        .map_err(Into::into)
    }
    async fn storage(&self) -> Result<Value> {
        let protected = self.agents.protected_attachments().await;
        let agents = self.agents.storage_report().await?;
        let attachments = self.workspace.attachment_stats(&protected);
        let (ws_bytes, ws_wal, ws_freelist) = self.workspace.db_metrics()?;
        let (host_bytes, host_wal, host_freelist, cmd_total, cmd_completed, cmd_pending) = {
            let db = self.store.lock().unwrap();
            let (bytes, wal, freelist) = sqlite_metrics(&db, &self.store_path);
            let total: usize = db
                .query_row("SELECT count(*) FROM commands", [], |r| r.get::<_, i64>(0))
                .ok()
                .and_then(|v| usize::try_from(v).ok())
                .unwrap_or(0);
            let completed: usize = db
                .query_row(
                    "SELECT count(*) FROM commands WHERE result IS NOT NULL",
                    [],
                    |r| r.get::<_, i64>(0),
                )
                .ok()
                .and_then(|v| usize::try_from(v).ok())
                .unwrap_or(0);
            (bytes, wal, freelist, total, completed, total.saturating_sub(completed))
        };
        let disk_free = self.disk_free().await?;
        let runtime_bytes = host_bytes.saturating_add(ws_bytes);
        let total_bytes = agents
            .db_bytes
            .saturating_add(attachments.bytes)
            .saturating_add(runtime_bytes)
            .saturating_add(agents.cache_bytes);
        let sqlite_reclaimable = agents
            .db_wal_bytes
            .saturating_add(agents.db_freelist_bytes)
            .saturating_add(host_wal)
            .saturating_add(host_freelist)
            .saturating_add(ws_wal)
            .saturating_add(ws_freelist);
        let reclaimable_bytes = attachments
            .cleanable_bytes
            .saturating_add(agents.cache_bytes)
            .saturating_add(sqlite_reclaimable);
        Ok(json!({
            "collectedAt": now(),
            "diskFree": disk_free,
            "totalBytes": total_bytes,
            "reclaimableBytes": reclaimable_bytes,
            "segments": {
                "sessions": agents.db_bytes,
                "attachments": attachments.bytes,
                "runtime": runtime_bytes,
                "memoryCache": agents.cache_bytes,
            },
            "databases": {
                "agents": { "bytes": agents.db_bytes, "walBytes": agents.db_wal_bytes, "freelistBytes": agents.db_freelist_bytes },
                "host": { "bytes": host_bytes, "walBytes": host_wal, "freelistBytes": host_freelist },
                "workspace": { "bytes": ws_bytes, "walBytes": ws_wal, "freelistBytes": ws_freelist },
            },
            "sessions": {
                "total": agents.total_sessions,
                "active": agents.active_sessions,
                "archived": agents.archived_sessions,
                "pinned": agents.pinned_sessions,
                "cleanableArchived": agents.cleanable_archived,
                "cleanableArchivedMessages": agents.cleanable_archived_messages,
                "cleanableOlder7d": agents.cleanable_older_7d,
                "cleanableOlder7dMessages": agents.cleanable_older_7d_messages,
                "cleanableOlder30d": agents.cleanable_older_30d,
                "cleanableOlder30dMessages": agents.cleanable_older_30d_messages,
                "cleanableInactive": agents.cleanable_inactive,
                "cleanableInactiveMessages": agents.cleanable_inactive_messages,
                "messages": agents.total_messages,
                "hiddenHistory": agents.hidden_history,
            },
            "attachments": {
                "files": attachments.files,
                "bytes": attachments.bytes,
                "expiredFiles": attachments.expired_files,
                "expiredBytes": attachments.expired_bytes,
                "cleanableFiles": attachments.cleanable_files,
                "cleanableBytes": attachments.cleanable_bytes,
                "protectedFiles": attachments.protected_files,
            },
            "commands": {
                "total": cmd_total,
                "completed": cmd_completed,
                "pending": cmd_pending,
            },
            "memory": {
                "indexed": agents.indexed,
                "bytes": agents.cache_bytes,
                "idleReleasable": agents.idle_releasable,
            },
        }))
    }
    async fn maintain(&self, params: &Value) -> Result<Value> {
        let action = params["action"].as_str().context("请指定维护操作")?;
        let summary = match action {
            "clearCache" => {
                let (freed_bytes, released_idle) = self.agents.clear_cache().await?;
                json!({ "freedBytes": freed_bytes, "releasedIdle": released_idle })
            }
            "clearAttachments" => {
                let scope = params["scope"].as_str().unwrap_or("all");
                ensure!(matches!(scope, "all" | "expired"), "未知的附件清理范围");
                let protected = self.agents.protected_attachments().await;
                let (removed_files, freed_bytes) = self
                    .workspace
                    .clear_attachments(&protected, scope == "expired");
                json!({ "removedFiles": removed_files, "freedBytes": freed_bytes })
            }
            "pruneSessions" => {
                let scope = params["scope"].as_str().context("请指定会话清理范围")?;
                let (removed_sessions, removed_messages) = self.agents.prune_sessions(scope).await?;
                json!({ "removedSessions": removed_sessions, "removedMessages": removed_messages })
            }
            "clearCommands" => {
                let removed = self
                    .store
                    .lock()
                    .unwrap()
                    .execute("DELETE FROM commands WHERE result IS NOT NULL", [])?;
                json!({ "removedCommands": removed })
            }
            "restoreHiddenHistory" => {
                let restored = self.agents.restore_hidden_history().await?;
                json!({ "restoredHidden": restored })
            }
            "vacuum" => {
                let before = self.storage().await?;
                let db_total = before["databases"]["agents"]["bytes"].as_u64().unwrap_or(0)
                    + before["databases"]["host"]["bytes"].as_u64().unwrap_or(0)
                    + before["databases"]["workspace"]["bytes"].as_u64().unwrap_or(0);
                let disk_free = before["diskFree"].as_u64();
                // 仅在磁盘剩余空间至少为数据库总大小 2 倍以上时执行 VACUUM，避免低空间时临时副本失败。
                let run_vacuum = disk_free.is_none_or(|free| free > db_total.saturating_mul(2).saturating_add(32 * 1024 * 1024));
                self.agents.compact_db(run_vacuum).await?;
                self.workspace.compact_db(run_vacuum)?;
                {
                    let db = self.store.lock().unwrap();
                    compact_sqlite(&db, run_vacuum)?;
                }
                let after = self.storage().await?;
                let after_total = after["databases"]["agents"]["bytes"].as_u64().unwrap_or(0)
                    + after["databases"]["host"]["bytes"].as_u64().unwrap_or(0)
                    + after["databases"]["workspace"]["bytes"].as_u64().unwrap_or(0);
                return Ok(json!({
                    "ok": true,
                    "action": action,
                    "summary": {
                        "freedBytes": db_total.saturating_sub(after_total),
                        "vacuumed": run_vacuum,
                    },
                    "storage": after,
                }));
            }
            _ => anyhow::bail!("未知的存储维护操作"),
        };
        let storage = self.storage().await?;
        Ok(json!({ "ok": true, "action": action, "summary": summary, "storage": storage }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Site;

    fn test_config(root: &Path) -> Config {
        Config {
            url: String::new(),
            id: "host".into(),
            name: "test".into(),
            key: String::new(),
            secret: String::new(),
            token: String::new(),
            site: Site::Authority(String::new()),
            roots: vec![root.to_owned()],
            shell: false,
            programs: Default::default(),
        }
    }

    #[tokio::test]
    async fn desktop_updates_require_replacing_the_app() -> Result<()> {
        let data = tempfile::tempdir()?;
        let root = tempfile::tempdir()?;
        let runtime = Runtime::new(data.path(), &test_config(root.path()), Updates::Unmanaged)?;
        let update = |op: &str| Command {
            id: op.to_owned(),
            method: "host.update".into(),
            params: json!({"op":op}),
        };
        for peer in ["desktop.first", "phone.next"] {
            let check = runtime.handle(peer, true, update("check")).await?;
            assert_eq!(check["value"]["current"], CLIENT_VERSION);
            assert_eq!(check["value"]["available"], false);
            // A previous successful receipt must not confer administrator rights.
            assert!(runtime.handle(peer, false, update("check")).await.is_err());
            assert!(
                runtime
                    .handle(peer, false, update("install"))
                    .await
                    .is_err()
            );
            for method in ["agent.configure", "agent.clearCache"] {
                let cmd = Command {
                    method: method.into(),
                    ..update(method)
                };
                assert!(runtime.handle(peer, false, cmd).await.is_err());
            }
        }
        let install = runtime
            .handle("desktop.first", true, update("install"))
            .await?;
        assert_eq!(install["error"], "请在本机更新 Vibe Remote 桌面应用");
        // 退出前即使有新命令到达，也不能再启动任务或写入数据。
        assert!(!runtime.begin_desktop_update().await.active());
        for op in ["check", "install"] {
            let error = runtime
                .handle("desktop.first", true, update(op))
                .await
                .unwrap_err();
            assert_eq!(error.to_string(), "主机正在重启，请稍后再试");
        }
        Ok(())
    }

    #[tokio::test]
    async fn lost_receipt_does_not_repeat_a_write_after_reconnect_or_restart() -> Result<()> {
        let data = tempfile::tempdir()?;
        let root = tempfile::tempdir()?;
        let config = test_config(root.path());
        let open = || {
            let updates = Updater::new(data.path(), "vibe-client", env!("CARGO_PKG_VERSION"), Default::default())?;
            Runtime::new(data.path(), &config, Updates::Cli(updates))
        };
        let mkdir = |id: &str, name: &str| Command {
            id: id.into(),
            method: "fs.mkdir".into(),
            params: json!({"path":root.path().join(name)}),
        };
        let status = |id: &str| Command {
            id: "query".into(),
            method: "command.status".into(),
            params: json!({"id":id}),
        };
        let initial = open()?;
        let reply = initial
            .handle("desktop.first", false, mkdir("one", "项目"))
            .await?;
        assert!(reply.get("error").is_none());
        assert!(root.path().join("项目").is_dir());
        let lookup = initial.handle("desktop.next", false, status("one")).await?;
        assert_eq!(lookup["value"], reply);
        let other = initial.handle("phone.first", false, status("one")).await?;
        assert!(other["value"]["error"].is_string());
        // A crash after claiming a different command must leave its outcome uncertain.
        assert!(initial.claim("desktop", &mkdir("two", "未知"))?.is_none());
        drop(initial);
        let restarted = open()?;
        assert_eq!(
            restarted
                .handle("desktop.new", false, mkdir("one", "项目"))
                .await?,
            reply
        );
        assert!(
            restarted
                .handle("desktop.new", false, mkdir("one", "不同"))
                .await
                .is_err()
        );
        let pending = restarted
            .handle("desktop.new", false, mkdir("two", "未知"))
            .await?;
        assert!(pending["error"].as_str().unwrap().contains("核对实际结果"));
        assert!(!root.path().join("不同").exists());
        assert!(!root.path().join("未知").exists());
        Ok(())
    }

    #[tokio::test]
    async fn host_storage_and_maintain_enforce_permissions_and_protect_active_attachments() -> Result<()> {
        let data = tempfile::tempdir()?;
        let root = tempfile::tempdir()?;
        let runtime = Runtime::new(data.path(), &test_config(root.path()), Updates::Unmanaged)?;
        // 普通已授权浏览器只读查看 host.storage，不能执行维护。
        let read = runtime
            .handle(
                "phone.1",
                false,
                Command {
                    id: "st-1".into(),
                    method: "host.storage".into(),
                    params: json!({}),
                },
            )
            .await?;
        assert!(read["value"]["totalBytes"].as_u64().is_some());
        assert!(
            runtime
                .handle(
                    "phone.1",
                    false,
                    Command {
                        id: "m-unauth".into(),
                        method: "host.storage.maintain".into(),
                        params: json!({"action":"clearCache"}),
                    },
                )
                .await
                .is_err()
        );

        // 写入一个模拟附件并产生一条已完成命令回执。
        let att_dir = runtime
            .workspace
            .private_dir()
            .join("attachments")
            .join("00000000-0000-4000-8000-000000000001");
        std::fs::create_dir_all(&att_dir)?;
        std::fs::write(att_dir.join("note.txt"), "hello attachment")?;
        runtime
            .handle(
                "desktop.1",
                true,
                Command {
                    id: "mk-1".into(),
                    method: "fs.mkdir".into(),
                    params: json!({"path": root.path().join("demo")}),
                },
            )
            .await?;

        let before = runtime
            .handle(
                "desktop.1",
                true,
                Command {
                    id: "st-2".into(),
                    method: "host.storage".into(),
                    params: json!({}),
                },
            )
            .await?;
        assert_eq!(before["value"]["attachments"]["files"], 1);
        assert_eq!(before["value"]["attachments"]["cleanableFiles"], 1);
        assert!(before["value"]["commands"]["completed"].as_u64().unwrap() >= 1);

        let cleared_att = runtime
            .handle(
                "desktop.1",
                true,
                Command {
                    id: "m-att".into(),
                    method: "host.storage.maintain".into(),
                    params: json!({"action":"clearAttachments","scope":"all"}),
                },
            )
            .await?;
        assert_eq!(cleared_att["value"]["summary"]["removedFiles"], 1);
        assert_eq!(cleared_att["value"]["storage"]["attachments"]["files"], 0);

        let cleared_cmd = runtime
            .handle(
                "desktop.1",
                true,
                Command {
                    id: "m-cmd".into(),
                    method: "host.storage.maintain".into(),
                    params: json!({"action":"clearCommands"}),
                },
            )
            .await?;
        assert!(cleared_cmd["value"]["summary"]["removedCommands"].as_u64().unwrap() >= 1);

        let vacuumed = runtime
            .handle(
                "desktop.1",
                true,
                Command {
                    id: "m-vac".into(),
                    method: "host.storage.maintain".into(),
                    params: json!({"action":"vacuum"}),
                },
            )
            .await?;
        assert_eq!(vacuumed["value"]["ok"], true);
        assert!(vacuumed["value"]["storage"]["databases"]["agents"]["bytes"].as_u64().is_some());
        Ok(())
    }
}
