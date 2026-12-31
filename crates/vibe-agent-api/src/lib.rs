//! 结构化 Agent 的公共类型和逐帧接口。原生请求仅保留在接入端进程内。
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{process::Command, time::timeout};
use uuid::Uuid;

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

pub fn id() -> String {
    Uuid::new_v4().to_string()
}

pub fn str_at<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}

pub fn array(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

pub fn clipped(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        text.to_owned()
    } else {
        format!(
            "{}\n…（内容过长，已截取）",
            &text[..text.floor_char_boundary(limit)]
        )
    }
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Options {
    pub model: String,
    pub permission: String,
    pub effort: String,
    pub sandbox: String,
}

impl Options {
    pub fn validate(&self, agent: &str) -> Result<()> {
        ensure!(
            self.model.len() <= 250
                && !self.model.starts_with('-')
                && !self.model.contains(char::is_control),
            "模型名称无效"
        );
        match agent {
            "codex" => {
                ensure!(
                    matches!(self.permission.as_str(), "" | "on-request" | "untrusted"),
                    "不支持的 Codex 审批模式"
                );
                ensure!(
                    matches!(self.sandbox.as_str(), "" | "read-only" | "workspace-write"),
                    "不支持的 Codex 沙箱"
                );
                ensure!(
                    matches!(
                        self.effort.as_str(),
                        "" | "none" | "minimal" | "low" | "medium" | "high" | "xhigh"
                    ),
                    "不支持的 Codex 推理强度"
                );
            }
            "claude" => {
                ensure!(
                    matches!(
                        self.permission.as_str(),
                        "" | "manual" | "plan" | "acceptEdits"
                    ),
                    "不支持的 Claude Code 权限模式"
                );
                ensure!(
                    matches!(
                        self.effort.as_str(),
                        "" | "low" | "medium" | "high" | "xhigh" | "max"
                    ),
                    "不支持的 Claude Code 推理强度"
                );
            }
            _ => {}
        }
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct Launch {
    pub program: String,
    pub cwd: PathBuf,
    pub options: Options,
    pub native_id: Option<String>,
    pub fork: bool,
    pub stream: bool,
}

/// 版本和帮助探测与原生会话共用已登记的程序，子进程超时后自动回收。
pub async fn probe_cli(program: &str, arg: &str, cwd: Option<&Path>) -> Result<String> {
    let mut command = Command::new(program);
    if let Some(dir) = cwd {
        command.current_dir(dir);
    }
    command
        .arg(arg)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let result = timeout(Duration::from_secs(6), command.output())
        .await
        .with_context(|| format!("原生 CLI 执行 {arg} 超时"))??;
    ensure!(result.status.success(), "原生 CLI 执行 {arg} 失败");
    Ok(String::from_utf8_lossy(&result.stdout).into_owned())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Input {
    pub id: String,
    pub text: String,
    pub attachments: Vec<String>,
}

pub fn image_type(path: &str) -> Option<&'static str> {
    match path.rsplit_once('.')?.1.to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" => Some("image/jpeg"),
        "png" => Some("image/png"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        _ => None,
    }
}

#[derive(Debug, Default)]
pub struct Answer {
    pub request: Value,
    pub allow: bool,
    pub answers: BTreeMap<String, Vec<String>>,
}

#[derive(Debug)]
pub enum Action {
    Send(Input),
    Steer(Input),
    Answer(Answer),
    Interrupt,
    Compact,
    Revert(usize),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Message {
    pub id: String,
    pub role: String,
    pub text: String,
    pub created_at: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

impl Message {
    pub fn new(role: &str, text: &str) -> Self {
        Self {
            id: id(),
            role: role.to_owned(),
            text: clipped(text, 96 * 1024),
            created_at: now(),
            title: None,
        }
    }
    pub fn identified(mut self, id: &str) -> Self {
        if !id.is_empty() {
            self.id = id.to_owned();
        }
        self
    }
    pub fn title(mut self, title: &str) -> Self {
        self.title = Some(clipped(title, 250));
        self
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Question {
    pub id: String,
    pub text: String,
    pub options: Vec<String>,
    pub multi: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Approval {
    pub id: String,
    pub title: String,
    pub detail: String,
    pub questions: Vec<Question>,
    #[serde(skip)]
    pub request: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct History {
    pub agent: String,
    pub native_id: String,
    pub title: String,
    pub cwd: String,
    pub updated_at: u64,
    pub active: bool,
    pub attachable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(skip)]
    pub file: Option<PathBuf>,
    #[serde(skip)]
    pub attach_id: Option<String>,
}

#[derive(Debug)]
pub enum Event {
    Ready(String),
    Features(&'static str, Vec<String>),
    Message(Message),
    Delta {
        id: String,
        role: &'static str,
        text: String,
    },
    Usage(Value),
    Request(Approval),
    Resolved(Value),
    Background(String, bool),
    SteerAccepted(Input),
    SteerRejected(Input),
    Reverted(usize),
    Finished,
    Failed(String),
}

/// 将协议控制消息与业务更新分开，避免直接把原始初始化内容、环境和授权信息上传。
#[derive(Default)]
pub struct Output {
    pub frames: Vec<Value>,
    pub events: Vec<Event>,
}

impl Output {
    pub fn send(&mut self, frame: Value) {
        self.frames.push(frame);
    }
    pub fn emit(&mut self, event: Event) {
        self.events.push(event);
    }
    pub fn message(&mut self, message: Message) {
        self.emit(Event::Message(message));
    }
}

/// 初始化可能需要查询本机 CLI，在会话驱动任务中等待，避免占用管理器的锁。
pub type Initialize<'a> = std::pin::Pin<Box<dyn Future<Output = Result<Value>> + Send + 'a>>;

pub trait Adapter: Send {
    fn start(&self, launch: &Launch) -> Result<Command>;
    fn initialize(&self) -> Initialize<'_>;
    fn frame(&mut self, value: Value, out: &mut Output) -> Result<()>;
    fn input(&mut self, action: Action, out: &mut Output) -> Result<()>;
}
