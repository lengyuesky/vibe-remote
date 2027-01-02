//! 结构化 Agent 的公共类型和逐帧接口。原生请求仅保留在接入端进程内。
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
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

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelCatalog {
    pub models: Vec<ModelInfo>,
    pub default_model: Option<String>,
    pub default_effort: Option<String>,
}

#[derive(Debug, Default, Serialize)]
pub struct ModelInfo {
    pub model: String,
    // None 表示 CLI 没有提供强度信息，空列表表示不接受强度参数。
    pub efforts: Option<Vec<String>>,
    #[serde(rename = "defaultEffort", skip_serializing_if = "Option::is_none")]
    pub default_effort: Option<String>,
}

fn valid_model(model: &str) -> bool {
    model.len() <= 250 && !model.starts_with('-') && !model.contains(char::is_control)
}

pub fn split_opencode_model(name: &str) -> (&str, Option<&str>) {
    let trimmed = name.trim();
    if let Some((base, variant)) = trimmed.split_once('#')
        && !base.is_empty()
        && !variant.is_empty()
        && !variant.contains('/')
        && !variant.contains(char::is_whitespace)
        && !variant.contains(char::is_control)
    {
        return (base, Some(variant));
    }
    (trimmed, None)
}

pub fn opencode_model(name: &str) -> bool {
    valid_model(name)
        && !name.contains(char::is_whitespace)
        && !name.contains('#')
        && name.split_once('/').is_some_and(|(provider, model)| {
            !provider.is_empty()
                && !model.is_empty()
                && provider
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
        })
}

/// 至少 50ms 且有实际输出 token 时才报告生成速度，避免瞬时响应产生噪声或除零异常。
pub fn token_speed(output_tokens: u64, elapsed: Duration) -> Option<f64> {
    if output_tokens == 0 || elapsed < Duration::from_millis(50) {
        return None;
    }
    let secs = elapsed.as_secs_f64();
    if !secs.is_finite() || secs <= 0.0 {
        return None;
    }
    let tps = (output_tokens as f64 / secs * 10.0).round() / 10.0;
    (tps.is_finite() && tps > 0.0).then_some(tps)
}

/// 计量单次或单轮模型响应耗时，自动扣除工具执行与审批等待时间。
#[derive(Debug, Default)]
pub struct StepTimer {
    started: Option<Instant>,
    paused_at: Option<Instant>,
    paused: Duration,
}

impl StepTimer {
    pub fn start(&mut self) {
        self.started = Some(Instant::now());
        self.paused_at = None;
        self.paused = Duration::ZERO;
    }

    pub fn ensure_started(&mut self) {
        if self.started.is_none() {
            self.start();
        }
    }

    pub fn pause(&mut self) {
        if self.started.is_some() && self.paused_at.is_none() {
            self.paused_at = Some(Instant::now());
        }
    }

    pub fn resume(&mut self) {
        if let Some(at) = self.paused_at.take() {
            self.paused = self.paused.saturating_add(at.elapsed());
        }
    }

    pub fn elapsed(&self) -> Option<Duration> {
        let start = self.started?;
        let extra = self.paused_at.map_or(Duration::ZERO, |at| at.elapsed());
        Some(start.elapsed().saturating_sub(self.paused.saturating_add(extra)))
    }

    pub fn reset(&mut self) {
        self.started = None;
        self.paused_at = None;
        self.paused = Duration::ZERO;
    }
}

impl ModelCatalog {
    pub fn add(&mut self, model: &str, efforts: Option<Vec<String>>) {
        let model = model.trim();
        if model.is_empty() || !valid_model(model) {
            return;
        }
        if let Some(entry) = self.models.iter_mut().find(|entry| entry.model == model) {
            if entry.efforts.is_none() {
                entry.efforts = efforts;
            }
        } else if self.models.len() < 256 {
            self.models.push(ModelInfo {
                model: model.to_owned(),
                efforts,
                default_effort: None,
            });
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Options {
    pub model: String,
    pub permission: String,
    pub effort: String,
    pub sandbox: String,
}

impl Options {
    pub fn supports_effort(agent: &str, effort: &str) -> bool {
        match agent {
            "codex" => matches!(
                effort,
                "none"
                    | "minimal"
                    | "low"
                    | "medium"
                    | "high"
                    | "xhigh"
                    | "max"
                    | "ultra"
                    | "persistent"
            ),
            "claude" => matches!(effort, "low" | "medium" | "high" | "xhigh" | "max"),
            "opencode" => matches!(
                effort,
                "none" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max"
            ),
            "pi" => matches!(
                effort,
                "off" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max"
            ),
            _ => false,
        }
    }

    pub fn validate(&self, agent: &str) -> Result<()> {
        ensure!(
            valid_model(&self.model) && self.model.trim() == self.model,
            "模型名称无效"
        );
        ensure!(
            self.effort.is_empty() || Self::supports_effort(agent, &self.effort),
            "不支持的思考强度"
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
            }
            "claude" => {
                ensure!(
                    matches!(
                        self.permission.as_str(),
                        "" | "manual" | "plan" | "acceptEdits"
                    ),
                    "不支持的 Claude Code 权限模式"
                );
            }
            "opencode" => {
                ensure!(
                    self.permission.is_empty() && self.sandbox.is_empty(),
                    "OpenCode 沿用本机工具权限，无法指定审批模式或沙箱"
                );
                ensure!(
                    self.model.is_empty() || opencode_model(&self.model),
                    "OpenCode 模型名应为 服务商/模型 ID"
                );
            }
            "pi" => ensure!(
                self.permission.is_empty() && self.sandbox.is_empty(),
                "Pi 沿用本机工具权限，无法指定审批模式或沙箱"
            ),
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

/// Pi RPC 与 ACP 使用相同的图片块。读取时再次限制总量，防止排队期间文件变大。
pub fn prompt_parts(input: Input) -> Result<(String, Vec<Value>)> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use serde_json::json;
    use std::io::Read;
    let mut message = input.text;
    let mut images = vec![];
    let mut remaining = 16 * 1024 * 1024;
    for path in input.attachments {
        if let Some(media) = image_type(&path) {
            let mut bytes = vec![];
            std::fs::File::open(&path)?
                .take(remaining + 1)
                .read_to_end(&mut bytes)?;
            ensure!(bytes.len() as u64 <= remaining, "本轮图片总大小超过 16 MiB");
            remaining -= bytes.len() as u64;
            images.push(json!({"type":"image","data":STANDARD.encode(bytes),"mimeType":media}));
        } else {
            message.push_str(&format!("\n附件路径：{path}"));
        }
    }
    Ok((message, images))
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
pub struct Revert {
    pub turns: usize,
    // 从消息发起时必须与原生历史中的目标轮次相符，不能只按用户消息条数推算。
    pub turn_id: Option<String>,
}

#[derive(Debug)]
pub enum Action {
    Send(Input, Options),
    Steer(Input),
    Answer(Answer),
    Interrupt,
    Compact,
    Revert(Revert),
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
    // 仅标记原生轮次的第一条用户消息，不标记轮内补充。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<String>,
    // 标识同一次助手模型响应产出的思考、正文与工具记录，便于准确统计助手轮数。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assistant_turn: Option<String>,
    // 同一轮追加的输入或分块展示的用户内容不单独计轮。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub supplement: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<String>,
}

impl Message {
    pub fn new(role: &str, text: &str) -> Self {
        Self {
            id: id(),
            role: role.to_owned(),
            text: clipped(text, 96 * 1024),
            created_at: now(),
            title: None,
            turn_id: None,
            assistant_turn: None,
            supplement: false,
            attachments: vec![],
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
    pub fn assistant_turn(mut self, turn: &str) -> Self {
        if !turn.is_empty() {
            self.assistant_turn = Some(turn.to_owned());
        }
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
    /// 首条输入可发送，但 CLI 尚未确认新会话的编号。
    InputReady,
    /// 已完成初始化，允许继续接收操作，首条原生消息持久化后再发送 Ready。
    ReadyWithoutSession,
    Ready(String),
    Model(String),
    Effort(String),
    Features(&'static str, Vec<String>),
    Message(Message),
    Delta {
        id: String,
        role: &'static str,
        text: String,
        assistant_turn: Option<String>,
    },
    Usage(Value),
    Request(Approval),
    Resolved(Value),
    Background(String, bool),
    SteerAccepted(Input),
    SteerRejected(Input),
    TurnStarted {
        message_id: String,
        turn_id: String,
    },
    Reverted(Revert),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_and_validates_opencode_models() {
        assert_eq!(
            split_opencode_model("magpie/pirten/gemini-4-neon-high#xhigh"),
            ("magpie/pirten/gemini-4-neon-high", Some("xhigh"))
        );
        assert_eq!(split_opencode_model("demo/model"), ("demo/model", None));
        assert!(opencode_model("magpie/pirten/gemini-4-neon-high"));
        assert!(!opencode_model("magpie/pirten/gemini-4-neon-high#xhigh"));
    }

    #[test]
    fn token_speed_ignores_zero_and_too_short_durations() {
        assert_eq!(token_speed(0, Duration::from_secs(1)), None);
        assert_eq!(token_speed(50, Duration::from_millis(10)), None);
        assert_eq!(token_speed(100, Duration::from_secs(2)), Some(50.0));
        assert_eq!(token_speed(123, Duration::from_secs(2)), Some(61.5));
    }

    #[test]
    fn step_timer_excludes_paused_intervals() {
        let mut timer = StepTimer::default();
        timer.start();
        std::thread::sleep(Duration::from_millis(30));
        timer.pause();
        std::thread::sleep(Duration::from_millis(50));
        timer.resume();
        let elapsed = timer.elapsed().unwrap();
        assert!(elapsed >= Duration::from_millis(20));
        assert!(elapsed < Duration::from_millis(65));
    }
}
