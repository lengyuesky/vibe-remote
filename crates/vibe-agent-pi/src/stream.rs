//! RPC 只上传可见正文和计数。最终消息用相同的本地 ID 覆盖增量。
use crate::history::content_text;
use serde_json::{Value, json};
use std::collections::HashMap;
use vibe_agent_api::{Event, Message, Output, id, str_at};

#[derive(Default)]
pub(super) struct Stream {
    pub context: Option<u64>,
    pub failed: bool,
    step: Option<String>,
    assistant: Option<String>,
    tools: HashMap<String, (String, Option<String>)>,
}

impl Stream {
    pub fn reset(&mut self) {
        self.failed = false;
        self.step = None;
        self.assistant = None;
        self.tools.clear();
    }

    fn assistant_end(&mut self, msg: &Value, out: &mut Output) {
        self.failed = msg["stopReason"] == "error";
        let text = content_text(&msg["content"]);
        let partial = self.assistant.take();
        if !text.is_empty() || partial.is_some() {
            let mut message =
                Message::new("assistant", &text).identified(partial.as_deref().unwrap_or(""));
            message.assistant_turn = self.step.clone();
            out.message(message);
        }
        let usage = &msg["usage"];
        if usage.is_object() {
            let count = |key: &str| usage[key].as_u64().unwrap_or_default();
            let input = count("input")
                .saturating_add(count("cacheRead"))
                .saturating_add(count("cacheWrite"));
            let output = count("output");
            let total = count("totalTokens").max(input.saturating_add(output));
            out.emit(Event::Usage(
                json!({"input":input,"output":output,"total":total,"context":self.context}),
            ));
        }
    }

    fn tool(&mut self, frame: &Value, out: &mut Output) {
        let key = str_at(frame, "toolCallId");
        if key.is_empty() {
            return;
        }
        let name = str_at(frame, "toolName");
        let (status, text, local, turn) = match str_at(frame, "type") {
            "tool_execution_start" => {
                let local = id();
                let turn = self.step.clone().or_else(|| Some(id()));
                self.tools.insert(key.into(), (local.clone(), turn.clone()));
                ("执行工具", "运行中…".to_owned(), local, turn)
            }
            "tool_execution_update" => {
                let text = content_text(&frame["partialResult"]["content"]);
                let Some((local, turn)) = self.tools.get(key) else {
                    return;
                };
                if text.is_empty() {
                    return;
                }
                ("执行工具", text, local.clone(), turn.clone())
            }
            _ => {
                let status = if frame["isError"] == true {
                    "工具失败"
                } else {
                    "工具结果"
                };
                let text = content_text(&frame["result"]["content"]);
                let (local, turn) = self
                    .tools
                    .remove(key)
                    .unwrap_or_else(|| (id(), self.step.clone()));
                (
                    status,
                    if text.is_empty() { status.into() } else { text },
                    local,
                    turn,
                )
            }
        };
        let mut message = Message::new("tool", &text)
            .title(&format!("{status} · {name}"))
            .identified(&local);
        message.assistant_turn = turn;
        out.message(message);
    }

    pub fn event(&mut self, frame: &Value, out: &mut Output) {
        let msg = &frame["message"];
        match str_at(frame, "type") {
            "message_start" if msg["role"] == "assistant" => {
                self.step = Some(id());
                self.assistant = None;
            }
            "message_update" => {
                let update = &frame["assistantMessageEvent"];
                let delta = str_at(update, "delta");
                if update["type"] == "text_delta" && !delta.is_empty() {
                    let step = self.step.get_or_insert_with(id).clone();
                    out.emit(Event::Delta {
                        id: self.assistant.get_or_insert_with(id).clone(),
                        role: "assistant",
                        text: delta.into(),
                        assistant_turn: Some(step),
                    });
                }
            }
            // user 已由接入端记入，toolResult 已由执行事件展示。
            "message_end" if msg["role"] == "assistant" => self.assistant_end(msg, out),
            "tool_execution_start" | "tool_execution_update" | "tool_execution_end" => {
                self.tool(frame, out)
            }
            "auto_retry_start" => out.message(Message::new("system", "Pi 正在重试上一次请求。")),
            "auto_retry_end" if frame["success"] == false => self.failed = true,
            "compaction_start" if frame["reason"] != "manual" => {
                out.message(Message::new("system", "Pi 正在自动压缩上下文。"));
            }
            _ => {}
        }
    }
}
