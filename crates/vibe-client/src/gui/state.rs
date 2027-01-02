use super::{host, updates::Release};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    time::{SystemTime, UNIX_EPOCH},
};
use crate::CLIENT_VERSION;

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    Loading,
    Unpaired,
    Idle,
    Starting,
    Online,
    Retrying,
    Stopping,
    Busy,
    Failed,
}

impl Phase {
    pub fn running(self) -> bool {
        matches!(self, Self::Starting | Self::Online | Self::Retrying)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Loading => "正在读取",
            Self::Unpaired => "未配对",
            Self::Idle => "未连接",
            Self::Starting => "正在连接",
            Self::Online => "已连接",
            Self::Retrying => "正在重连",
            Self::Stopping => "正在断开",
            Self::Busy => "其他接入端运行中",
            Self::Failed => "无法读取配置",
        }
    }
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Update {
    pub auto: bool,
    pub checking: bool,
    pub installing: bool,
    pub ready: bool,
    version: String,
    pub error: String,
    checked_at: u64,
    #[serde(skip)]
    pub release: Option<Release>,
    pub pending: bool,
}

impl Update {
    pub fn failed(&mut self, error: impl ToString) {
        self.installing = false;
        self.ready = false;
        self.error = error.to_string();
    }

    pub fn matches_version(&self, version: &Value) -> bool {
        self.release
            .as_ref()
            .is_some_and(|release| version.as_str() == Some(&release.version))
    }

    pub fn checked(&mut self, result: Result<Option<Release>>, automatic: bool) {
        self.checking = false;
        self.checked_at = now();
        // 检查失败时也要撤下上一次的版本，避免继续显示失效的安装入口。
        self.release = match result {
            Ok(release) => release,
            Err(err) => {
                self.error = err.to_string();
                None
            }
        };
        self.version = self
            .release
            .as_ref()
            .map(|r| r.version.clone())
            .unwrap_or_default();
        self.pending = automatic && self.auto && self.release.is_some();
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct State {
    pub phase: Phase,
    pub config: Value,
    version: &'static str,
    hostname: String,
    pub tools: Value,
    history: Vec<Value>,
    pub error: String,
    pub working: bool,
    pub active_tasks: bool,
    pub idle_chats: u64,
    pub activity_reason: String,
    pub tray: bool,
    pub since: u64,
    pub retry_at: u64,
    pub update: Update,
    #[serde(skip)]
    pub editing: bool,
    #[serde(skip)]
    pub selected: HashSet<String>,
}

impl State {
    pub fn new(auto: bool) -> Self {
        Self {
            phase: Phase::Loading,
            config: Value::Null,
            version: CLIENT_VERSION,
            hostname: hostname::get().unwrap_or_default().to_string_lossy().into(),
            tools: Value::Null,
            history: vec![],
            error: String::new(),
            working: false,
            active_tasks: false,
            idle_chats: 0,
            activity_reason: String::new(),
            tray: false,
            since: 0,
            retry_at: 0,
            update: Update {
                auto,
                ..Default::default()
            },
            editing: false,
            selected: HashSet::new(),
        }
    }

    pub fn log(&mut self, text: &str, kind: &str) {
        self.history
            .insert(0, json!({"text":text,"kind":kind,"time":now()}));
        self.history.truncate(100);
    }

    pub fn update_locks_stop(&self) -> bool {
        self.update.installing && !(self.update.ready && self.active_tasks)
    }

    pub fn can_prepare(&self) -> bool {
        matches!(
            self.phase,
            Phase::Unpaired | Phase::Idle | Phase::Online | Phase::Retrying
        ) && !self.editing
            && !self.working
            // 自动更新可以先下载；手动安装仍只允许没有任务或仅有可释放空闲进程时发起。
            && (self.update.pending || !self.active_tasks || (self.idle_chats > 0 && self.activity_reason.is_empty()))
            && !self.update.checking
            && !self.update.installing
    }

    pub fn access(&self, payload: &Value, pairing: bool) -> Result<Value> {
        const MSG: &str = "请重新选择授权目录";
        let roots = payload["roots"].as_array().context(MSG)?;
        let shell = payload["shell"].as_bool().context(MSG)?;
        let saved = self.config["roots"].as_array();
        let mut paths = Vec::new();
        for root in roots {
            let path = root.as_str().context(MSG)?;
            ensure!(
                self.selected.contains(path)
                    || (!pairing && saved.is_some_and(|r| r.contains(root))),
                MSG
            );
            if !paths.contains(&path) {
                paths.push(path);
            }
        }
        ensure!(!paths.is_empty(), MSG);
        Ok(json!({"roots":paths,"shell":shell}))
    }

    pub fn output(&mut self, data: Value, action: &str) {
        let event = data["event"].as_str().unwrap_or_default();
        let stopping = self.phase == Phase::Stopping;
        if stopping && event != "status" {
            return;
        }
        let message = data["message"].as_str().unwrap_or("接入端发生错误");
        match event {
            "status" => {
                let config = &data["config"];
                if !config.is_null() && config["url"].as_str().and_then(host::origin).is_none() {
                    self.error = "本机绑定的服务端地址无效".into();
                    return;
                }
                if config["fingerprint"] != self.config["fingerprint"] {
                    self.selected.clear();
                }
                self.config = config.clone();
                if data["busy"] == true {
                    self.phase = Phase::Busy;
                }
                if !stopping && self.phase == Phase::Starting {
                    self.working = false;
                }
                match action {
                    "connect" => self.log("已登记主机，请在网页核对指纹", "success"),
                    "configure" => self.log("访问权限已保存", "success"),
                    _ => {}
                }
            }
            "activity" => {
                self.active_tasks = data["active"] == true;
                self.idle_chats = data["idleChats"].as_u64().unwrap_or_default();
                self.activity_reason = data["reason"].as_str().unwrap_or_default().into();
            }
            "online" => {
                self.phase = Phase::Online;
                self.since = now();
                self.retry_at = 0;
                self.log("已连接服务端", "success");
            }
            "retry" => {
                let delay = data["delay"].as_u64().unwrap_or_default();
                self.phase = Phase::Retrying;
                self.since = 0;
                self.retry_at = now() + delay * 1000;
                self.log(&format!("{message}，{delay} 秒后重试"), "warning");
            }
            "error" => {
                if data["busy"] == true {
                    self.phase = Phase::Busy;
                }
                self.error = message.into();
            }
            _ => self.error = "接入端响应异常".into(),
        }
    }

    pub fn finish(&mut self, action: &str, result: Result<()>) {
        if self.phase == Phase::Stopping {
            self.log("已停止连接", "info");
        } else {
            if self.error.is_empty() {
                if let Err(err) = result {
                    self.error = err
                        .downcast_ref::<&'static str>()
                        .copied()
                        .unwrap_or("接入端意外退出，请刷新状态")
                        .into();
                } else if self.phase.running() {
                    self.error = "接入端意外退出，请刷新状态".into();
                }
            }
            if !self.error.is_empty() {
                self.log(&self.error.clone(), "error");
            }
        }
        self.phase = if self.phase == Phase::Busy {
            Phase::Busy
        } else if action == "status" && !self.error.is_empty() {
            self.config = Value::Null;
            Phase::Failed
        } else if self.config.is_null() {
            Phase::Unpaired
        } else {
            Phase::Idle
        };
        self.since = 0;
        self.retry_at = 0;
        self.working = false;
        self.active_tasks = false;
        self.idle_chats = 0;
        self.activity_reason.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installation_allows_stable_connections_but_protects_tasks_and_edits() {
        let mut state = State::new(true);
        for phase in [
            Phase::Loading,
            Phase::Starting,
            Phase::Stopping,
            Phase::Busy,
            Phase::Failed,
        ] {
            state.phase = phase;
            assert!(!state.can_prepare(), "{phase:?}");
        }
        for phase in [Phase::Idle, Phase::Unpaired, Phase::Online, Phase::Retrying] {
            state.phase = phase;
            assert!(state.can_prepare());
            state.editing = true;
            assert!(!state.can_prepare());
            state.editing = false;
            state.active_tasks = true;
            assert!(!state.can_prepare());
            state.active_tasks = false;
            state.working = true;
            assert!(!state.can_prepare());
            state.working = false;
        }
    }

    #[test]
    fn auto_update_prepares_while_busy_but_never_while_editing() {
        let mut state = State::new(true);
        state.phase = Phase::Retrying;
        state.output(
            json!({"event":"activity", "active":true, "idleChats":1, "reason":"1 个任务运行中"}),
            "run",
        );
        assert!(!state.can_prepare());
        state.update.pending = true;
        assert!(state.can_prepare());
        assert_eq!(json!(state)["activityReason"], "1 个任务运行中");
        assert_eq!(json!(state)["update"]["pending"], true);
        state.editing = true;
        assert!(!state.can_prepare());
        state.editing = false;
        state.update.pending = false;
        state.output(
            json!({"event":"activity", "active":true, "idleChats":2, "reason":""}),
            "run",
        );
        assert!(state.can_prepare());
        assert!(state.active_tasks);
        state.finish("run", Ok(()));
        assert_eq!(state.idle_chats, 0);
        assert!(state.activity_reason.is_empty());
    }

    #[test]
    fn update_waits_for_late_tasks_and_unlocks_after_failure() {
        let mut state = State::new(true);
        state.phase = Phase::Online;
        state.update.installing = true;
        assert!(!state.can_prepare());
        assert!(state.update_locks_stop());
        state.output(json!({"event":"activity", "active":true}), "run");
        state.update.ready = true;
        assert!(!state.update_locks_stop());
        state.output(json!({"event":"activity", "active":false}), "run");
        assert!(state.update_locks_stop());
        state.update.failed("更新失败");
        assert!(state.can_prepare());
        assert!(!state.update.ready);
        assert!(!state.update_locks_stop());
    }

    #[test]
    fn pairing_cancel_keeps_binding_and_ignores_late_online() {
        let mut state = State::new(false);
        state.phase = Phase::Stopping;
        let config = json!({"url":"https://example.org", "fingerprint":"test"});
        state.output(json!({"event":"status","config":config}), "connect");
        state.output(json!({"event":"online"}), "connect");
        assert_eq!(state.phase, Phase::Stopping);
        state.finish("connect", Ok(()));
        assert_eq!(state.phase, Phase::Idle);
        assert_eq!(state.config, config);
        assert!(state.error.is_empty());
    }
}
