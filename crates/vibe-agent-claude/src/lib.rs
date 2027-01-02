//! Claude Code 的原生双向 stream-json 协议与权限回调。
pub mod history;
mod models;
use anyhow::{Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
pub use models::models;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};
use tokio::process::Command;
use vibe_agent_api::*;

pub struct Claude {
    session: String,
    fork: Option<(String, String)>,
    partials: HashMap<String, String>,
    stream_turns: HashMap<String, String>,
    pending_approvals: HashSet<String>,
    timer: StepTimer,
    text_seen: bool,
    running: bool,
}

impl Claude {
    pub fn new(launch: &Launch, fork: Option<(String, String)>) -> Self {
        Self {
            session: launch.native_id.clone().unwrap_or_else(id),
            fork,
            partials: HashMap::new(),
            stream_turns: HashMap::new(),
            pending_approvals: HashSet::new(),
            timer: StepTimer::default(),
            text_seen: false,
            running: false,
        }
    }
    fn sync_timer(&mut self) {
        if self.pending_approvals.is_empty() {
            self.timer.resume();
        } else {
            self.timer.pause();
        }
    }
    fn send(&mut self, input: Input, out: &mut Output) -> Result<()> {
        let mut content = vec![];
        if !input.text.is_empty() {
            content.push(json!({"type":"text","text":input.text}));
        }
        let mut total = 0usize;
        for path in input.attachments {
            if let Some(media) = image_type(&path) {
                let data = std::fs::read(&path)?;
                total += data.len();
                ensure!(total <= 16 * 1024 * 1024, "本轮图片总大小超过 16 MiB");
                content.push(json!({"type":"image","source":{"type":"base64","media_type":media,"data":STANDARD.encode(data)}}));
            } else {
                content.push(json!({"type":"text","text":format!("附件路径：{path}")}));
            }
        }
        if !self.running {
            self.text_seen = false;
            self.partials.clear();
            self.stream_turns.clear();
            self.pending_approvals.clear();
            self.timer.start();
        }
        self.running = true;
        out.send(json!({"type":"user","uuid":input.id,"session_id":self.session,"parent_tool_use_id":null,
            "message":{"role":"user","content":content}}));
        Ok(())
    }
    fn result(&mut self, frame: &Value, out: &mut Output) {
        let usage = &frame["usage"];
        let count = |key: &str| usage[key].as_u64().unwrap_or_default();
        let input = count("input_tokens")
            + count("cache_creation_input_tokens")
            + count("cache_read_input_tokens");
        let output = count("output_tokens");
        let context = frame["modelUsage"]
            .as_object()
            .and_then(|models| models.values().find_map(|m| m["contextWindow"].as_u64()));
        let elapsed = frame["duration_api_ms"]
            .as_u64()
            .filter(|&ms| ms > 0)
            .or_else(|| frame["duration_ms"].as_u64().filter(|&ms| ms > 0))
            .map(Duration::from_millis)
            .or_else(|| self.timer.elapsed());
        let mut payload =
            json!({"input":input,"output":output,"total":input+output,"context":context});
        if let Some(speed) = elapsed.and_then(|d| token_speed(output, d)) {
            payload["speed"] = json!(speed);
        }
        out.emit(Event::Usage(payload));
        self.pending_approvals.clear();
        self.timer.reset();
        self.running = false;
        if frame["is_error"] == true || frame["subtype"] != "success" {
            let reason = if let Some(code) = frame["api_error_status"].as_u64() {
                format!("Claude Code 模型请求失败，HTTP {code}。请在主机核对原生登录和路由。")
            } else if !array(&frame["errors"]).is_empty() {
                clipped(&frame["errors"].to_string(), 2048)
            } else {
                clipped(
                    frame["result"].as_str().unwrap_or("Claude Code 回合失败"),
                    2048,
                )
            };
            out.emit(Event::Failed(reason));
            return;
        }
        let text = str_at(frame, "result");
        if !self.text_seen && !text.is_empty() {
            out.message(Message::new("assistant", text));
        }
        out.emit(Event::Finished);
    }
    fn review(req: &Value) -> String {
        let mut remaining = req["input"].clone();
        let Some(fields) = remaining.as_object_mut() else {
            return String::new();
        };
        let mut lines = Vec::new();
        if let Some(description) = req["description"].as_str().filter(|s| !s.is_empty()) {
            lines.push(description.to_owned());
        }
        for (key, label) in [
            ("file_path", "文件"),
            ("path", "目录"),
            ("command", "命令"),
            ("old_string", "替换前"),
            ("new_string", "替换后"),
            ("content", "写入内容"),
        ] {
            if let Some(value) = fields.get(key).and_then(Value::as_str) {
                lines.push(format!("{label}\n{value}"));
                fields.remove(key);
            }
        }
        if !fields.is_empty() {
            lines.push(serde_json::to_string_pretty(fields).unwrap_or_default());
        }
        if lines.is_empty() {
            lines.push("Claude Code 未提供本次工具调用的参数，请核对会话中的工具信息。".to_owned());
        }
        lines.join("\n\n")
    }
    fn request(frame: Value, out: &mut Output) {
        let req = &frame["request"];
        let request_id = &frame["request_id"];
        let input = &req["input"];
        let detail = Self::review(req);
        if req["subtype"] != "can_use_tool" || !input.is_object() || detail.len() > 80 * 1024 {
            out.send(json!({"type":"control_response","response":{"subtype":"error","request_id":request_id,"error":"Unsupported or oversized approval request"}}));
            out.message(Message::new(
                "system",
                "Claude Code 请求类型或大小超出可审批范围，操作已拒绝。",
            ));
            return;
        }
        let mut questions = vec![];
        if req["tool_name"] == "AskUserQuestion" {
            for q in array(&input["questions"]) {
                let question = str_at(q, "question");
                questions.push(Question {
                    id: question.into(),
                    text: question.into(),
                    multi: q["multiSelect"] == true,
                    options: array(&q["options"])
                        .iter()
                        .map(|o| str_at(o, "label").into())
                        .collect(),
                });
            }
        }
        let title = str_at(req, "tool_name").to_owned();
        out.emit(Event::Request(Approval {
            id: id(),
            title,
            detail,
            questions,
            request: frame,
        }));
    }
    fn answer(reply: Answer) -> Value {
        let frame = reply.request;
        let mut input = frame["request"]["input"].clone();
        let decision = if reply.allow {
            if frame["request"]["tool_name"] == "AskUserQuestion" {
                let mut answers = json!({});
                for (question, values) in reply.answers {
                    answers[question] = json!(values.join(", "));
                }
                input["answers"] = answers;
            }
            json!({"behavior":"allow","updatedInput":input})
        } else {
            json!({"behavior":"deny","message":"用户拒绝此次操作"})
        };
        json!({"type":"control_response","response":{"subtype":"success","request_id":frame["request_id"],"response":decision}})
    }
}

impl Adapter for Claude {
    fn start(&self, launch: &Launch) -> Result<Command> {
        let mut command = Command::new(&launch.program);
        command.args([
            "-p",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            "--permission-prompt-tool",
            "stdio",
        ]);
        if launch.stream {
            command.arg("--include-partial-messages");
        }
        if let Some((source, point)) = &self.fork {
            ensure!(launch.native_id.is_none(), "副本已有原生会话编号");
            command.args([
                "--resume",
                source,
                "--fork-session",
                "--resume-session-at",
                point,
            ]);
        }
        command
            .arg(if launch.native_id.is_none() {
                "--session-id"
            } else {
                "--resume"
            })
            .arg(&self.session);
        for (flag, value) in [
            ("--model", &launch.options.model),
            ("--permission-mode", &launch.options.permission),
        ] {
            if !value.is_empty() {
                command.arg(flag).arg(value);
            }
        }
        let effort = &launch.options.effort;
        if !effort.is_empty() {
            // 项目 settings.json 的 env 可覆盖 --effort 和父进程环境变量。
            // 仅在此次启动覆盖同名设置，恢复默认时让 CLI 按当前模型自行选择。
            let settings = json!({"env":{"CLAUDE_CODE_EFFORT_LEVEL":effort}});
            command
                .arg("--effort")
                .arg(effort)
                .arg("--settings")
                .arg(settings.to_string());
        }
        Ok(command)
    }
    fn initialize(&self) -> Initialize<'_> {
        Box::pin(async {
            Ok(
                json!({"type":"control_request","request_id":"init","request":{"subtype":"initialize"}}),
            )
        })
    }
    fn input(&mut self, action: Action, out: &mut Output) -> Result<()> {
        match action {
            Action::Send(input, _) | Action::Steer(input) => self.send(input, out)?,
            Action::Answer(reply) => {
                self.pending_approvals
                    .remove(&reply.request["request_id"].to_string());
                self.sync_timer();
                out.send(Self::answer(reply));
            }
            Action::Interrupt=>out.send(json!({"type":"control_request","request_id":"stop","request":{"subtype":"interrupt"}})),
            Action::Compact=>self.send(Input{id:id(),text:"/compact".into(),attachments:vec![]},out)?,
            Action::Revert(_)=>bail!("本机 Claude Code 暂无结构化回退接口"),
        }
        Ok(())
    }
    fn frame(&mut self, frame: Value, out: &mut Output) -> Result<()> {
        let subtype = str_at(&frame, "subtype");
        let assistant = str_at(&frame, "parent_tool_use_id");
        match str_at(&frame, "type") {
            "control_request" => {
                let key = frame["request_id"].to_string();
                let before = out.events.len();
                Self::request(frame, out);
                if out.events[before..]
                    .iter()
                    .any(|event| matches!(event, Event::Request(_)))
                {
                    self.pending_approvals.insert(key);
                    self.sync_timer();
                }
            }
            "control_cancel_request" => {
                self.pending_approvals
                    .remove(&frame["request_id"].to_string());
                self.sync_timer();
                out.emit(Event::Resolved(frame["request_id"].clone()));
            }
            "control_response" => {
                let response = &frame["response"];
                if response["request_id"] == "init" {
                    ensure!(
                        response["subtype"] == "success",
                        "Claude Code 初始化被拒绝，请核对原生版本和登录"
                    );
                    let meta = &response["response"];
                    let models = models::catalog(&meta["models"], &Value::Null);
                    out.emit(Event::Features(
                        "models",
                        models.models.into_iter().map(|m| m.model).collect(),
                    ));
                    out.emit(Event::Features(
                        "commands",
                        names(&meta["commands"], "name"),
                    ));
                    // 复制时初始化握手只表示管道可用，首次输入后才会确认独立会话。
                    if self.fork.is_some() {
                        out.emit(Event::InputReady);
                    } else {
                        out.emit(Event::Ready(self.session.clone()));
                    }
                } else if response["request_id"] == "stop" && response["subtype"] != "success" {
                    out.message(Message::new(
                        "system",
                        "Claude Code 未确认停止请求，请检查任务状态。",
                    ));
                }
            }
            "system" if subtype == "init" => {
                ensure!(
                    frame["session_id"]
                        .as_str()
                        .map_or(self.fork.is_none(), |sid| sid == self.session),
                    "Claude Code 返回的会话编号已变化，请核实原生历史"
                );
                if self.fork.take().is_some() {
                    out.emit(Event::Ready(self.session.clone()));
                }
                if let Some(model) = frame["model"].as_str().filter(|s| !s.is_empty()) {
                    out.emit(Event::Model(model.to_owned()));
                }
                if let Some(effort) = frame["effort"]
                    .as_str()
                    .or_else(|| frame["effortLevel"].as_str())
                    .filter(|s| Options::supports_effort("claude", s))
                {
                    out.emit(Event::Effort(effort.to_owned()));
                }
                out.emit(Event::Features("mcp", names(&frame["mcp_servers"], "name")));
                out.emit(Event::Features("skills", names(&frame["skills"], "name")));
                if frame["slash_commands"].is_array() {
                    out.emit(Event::Features(
                        "commands",
                        names(&frame["slash_commands"], "name"),
                    ));
                }
            }
            "system" if matches!(subtype, "task_started" | "task_notification") => {
                let name = str_at(&frame, "task_id");
                out.emit(Event::Background(name.into(), subtype == "task_started"));
                out.message(
                    Message::new("tool", str_at(&frame, "description"))
                        .title("后台任务")
                        .identified(name),
                );
            }
            "stream_event" => {
                let event = &frame["event"];
                if event["type"] == "message_start" {
                    let turn = str_at(&event["message"], "id");
                    if !turn.is_empty() {
                        self.stream_turns
                            .insert(assistant.to_owned(), turn.to_owned());
                    }
                } else if event["type"] == "content_block_delta"
                    && event["delta"]["type"] == "text_delta"
                {
                    let text = str_at(&event["delta"], "text");
                    let msg_id = self
                        .partials
                        .entry(assistant.to_owned())
                        .or_insert_with(id)
                        .clone();
                    out.emit(Event::Delta {
                        id: msg_id,
                        role: "assistant",
                        text: text.to_owned(),
                        assistant_turn: self.stream_turns.get(assistant).cloned(),
                    });
                    self.text_seen = true;
                }
            }
            "assistant" | "user" => {
                if frame["is_api_error_message"] == true {
                    return Ok(());
                }
                if str_at(&frame, "type") == "assistant" {
                    self.stream_turns.remove(assistant);
                    if let Some(model) = frame["message"]["model"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                    {
                        out.emit(Event::Model(model.to_owned()));
                    }
                }
                for mut message in messages(&frame) {
                    if message.role == "assistant" {
                        if let Some(message_id) = self.partials.remove(assistant) {
                            message.id = message_id;
                        }
                        self.text_seen = true;
                    }
                    if message.role != "user" {
                        out.message(message);
                    }
                }
            }
            "result" => {
                ensure!(
                    self.fork.is_none(),
                    "Claude Code 未确认副本，请核实原生历史后重试"
                );
                self.result(&frame, out)
            }
            _ => {}
        }
        Ok(())
    }
}

fn names(items: &Value, key: &str) -> Vec<String> {
    array(items)
        .iter()
        .filter_map(|v| v.as_str().or(v[key].as_str()))
        .map(String::from)
        .collect()
}

fn messages(frame: &Value) -> Vec<Message> {
    let role = str_at(frame, "type");
    if !matches!(role, "user" | "assistant") || frame["isMeta"] == true {
        return vec![];
    }
    let step = if role == "assistant" {
        let id = str_at(&frame["message"], "id");
        let id = if id.is_empty() {
            str_at(frame, "uuid")
        } else {
            id
        };
        (!id.is_empty()).then(|| id.to_owned())
    } else {
        None
    };
    let content = &frame["message"]["content"];
    if let Some(text) = content.as_str() {
        let mut msg = Message::new(role, text).identified(str_at(frame, "uuid"));
        msg.assistant_turn = step;
        return vec![msg];
    }
    let mut messages = vec![];
    let mut seen_user = false;
    for block in array(content) {
        let mut message = match str_at(block, "type") {
            "text" => Message::new(role, str_at(block, "text")),
            "tool_use" => {
                Message::new("tool", &block["input"].to_string()).title(str_at(block, "name"))
            }
            "tool_result" => {
                let text = block["content"]
                    .as_str()
                    .map(String::from)
                    .unwrap_or_else(|| {
                        array(&block["content"])
                            .iter()
                            .map(|s| str_at(s, "text"))
                            .collect::<Vec<_>>()
                            .join("\n")
                    });
                Message::new("tool", &text).title(if block["is_error"] == true {
                    "工具失败"
                } else {
                    "工具结果"
                })
            }
            "image" => Message::new(role, "[图片]"),
            _ => continue,
        };
        if !message.text.is_empty() {
            if message.role == "user" {
                message.supplement = seen_user;
                seen_user = true;
            } else if let Some(ref turn) = step {
                message.assistant_turn = Some(turn.clone());
            }
            messages.push(message);
        }
    }
    messages
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fork_requires_native_confirmation_after_handshake() -> Result<()> {
        let launch = Launch {
            program: "claude".into(),
            cwd: ".".into(),
            options: Options::default(),
            native_id: None,
            fork: false,
            stream: false,
        };
        let source = id();
        let mut claude = Claude::new(&launch, Some((source.clone(), id())));
        let mut out = Output::default();
        claude.frame(
            json!({"type":"control_response","response":{"request_id":"init","subtype":"success"}}),
            &mut out,
        )?;
        assert!(matches!(out.events.last(), Some(Event::InputReady)));
        assert!(
            !out.events
                .iter()
                .any(|event| matches!(event, Event::Ready(_)))
        );
        out.events.clear();
        for invalid in [
            json!({"type":"result","is_error":true}),
            json!({"type":"system","subtype":"init"}),
            json!({"type":"system","subtype":"init","session_id":source}),
        ] {
            assert!(claude.frame(invalid, &mut out).is_err());
            assert!(out.events.is_empty());
        }
        claude.frame(
            json!({"type":"system","subtype":"init","session_id":claude.session}),
            &mut out,
        )?;
        assert!(matches!(out.events.first(), Some(Event::Ready(id)) if id == &claude.session));
        Ok(())
    }

    #[test]
    fn resume_applies_effort_to_this_launch_only() {
        let mut launch = Launch {
            program: "claude".into(),
            cwd: ".".into(),
            options: Options {
                model: "opus".into(),
                effort: "low".into(),
                ..Default::default()
            },
            native_id: Some(id()),
            fork: false,
            stream: false,
        };
        let args = |launch: &Launch| {
            Claude::new(launch, None)
                .start(launch)
                .unwrap()
                .as_std()
                .get_args()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
        };
        let explicit = args(&launch);
        assert!(
            explicit
                .windows(2)
                .any(|a| a == ["--resume", launch.native_id.as_ref().unwrap()])
        );
        assert!(explicit.windows(2).any(|a| a == ["--effort", "low"]));
        let settings = explicit.windows(2).find(|a| a[0] == "--settings").unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&settings[1]).unwrap(),
            json!({"env":{"CLAUDE_CODE_EFFORT_LEVEL":"low"}})
        );
        launch.options.effort.clear();
        let automatic = args(&launch);
        assert!(automatic.windows(2).any(|a| a == ["--model", "opus"]));
        assert!(
            automatic
                .iter()
                .all(|arg| arg != "--effort" && arg != "--settings")
        );
    }

    #[test]
    fn ask_user_output_keeps_id_and_original_input() {
        let request = json!({"request_id":"abc","request":{"subtype":"can_use_tool","tool_name":"AskUserQuestion","input":{"questions":[{"question":"平台","multiSelect":true}]}}});
        let reply = Claude::answer(Answer {
            request,
            allow: true,
            answers: [("平台".into(), vec!["macOS".into(), "Linux".into()])].into(),
        });
        assert_eq!(reply["response"]["request_id"], "abc");
        let input = &reply["response"]["response"]["updatedInput"];
        assert_eq!(input["questions"][0]["question"], "平台");
        assert_eq!(input["answers"]["平台"], "macOS, Linux");
    }
    #[test]
    fn unknown_control_is_not_approved() {
        let mut out = Output::default();
        Claude::request(
            json!({"request_id":"r1","request":{"subtype":"unknown"}}),
            &mut out,
        );
        assert_eq!(out.frames[0]["response"]["subtype"], "error");
    }

    #[test]
    fn result_reports_token_speed_from_api_duration() -> Result<()> {
        let launch = Launch {
            program: "claude".into(),
            cwd: ".".into(),
            options: Options::default(),
            native_id: None,
            fork: false,
            stream: false,
        };
        let mut claude = Claude::new(&launch, None);
        let mut out = Output::default();
        claude.frame(
            json!({
                "type": "result",
                "subtype": "success",
                "result": "ok",
                "duration_api_ms": 2000,
                "duration_ms": 9000,
                "usage": {
                    "input_tokens": 100,
                    "cache_creation_input_tokens": 20,
                    "cache_read_input_tokens": 30,
                    "output_tokens": 90
                },
                "modelUsage": {"claude": {"contextWindow": 200000}}
            }),
            &mut out,
        )?;
        let usage = out
            .events
            .iter()
            .find_map(|e| match e {
                Event::Usage(v) => Some(v),
                _ => None,
            })
            .unwrap();
        assert_eq!(usage["input"], 150);
        assert_eq!(usage["output"], 90);
        assert_eq!(usage["total"], 240);
        assert_eq!(usage["context"], 200000);
        assert_eq!(usage["speed"], 45.0);
        Ok(())
    }
}
