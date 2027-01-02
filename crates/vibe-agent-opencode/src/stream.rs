use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use vibe_agent_api::*;

fn step_id(native: &str) -> &str {
    native.split(':').next().unwrap_or(native)
}

#[derive(Default)]
pub(super) struct Stream {
    // 旧版 ACP 不提供 messageId。按连续的同类片段合并，不能跨工具或跨轮合并。
    chunk: Option<(&'static str, String, String)>,
    step: Option<String>,
    step_had_tool: bool,
    tools: HashMap<String, Message>,
    active_tools: HashSet<String>,
    tool_meta: HashMap<String, (String, Option<String>)>,
    approvals: HashMap<String, Value>,
    context: Option<u64>,
    used: Option<u64>,
    timer: StepTimer,
}

fn reply(key: &Value, option: Option<&str>, out: &mut Output) {
    let outcome = match option {
        Some(id) => json!({"outcome":"selected","optionId":id}),
        None => json!({"outcome":"cancelled"}),
    };
    out.send(json!({"jsonrpc":"2.0","id":key,"result":{"outcome":outcome}}));
}

fn option<'a>(params: &'a Value, kind: &str) -> Option<&'a str> {
    let options = array(&params["options"]);
    let id = options.iter().find(|o| o["kind"] == kind)?["optionId"].as_str()?;
    // 不同范围的授权若共用一个编号，无法保证只批准本次操作。
    (!id.is_empty() && options.iter().filter(|o| o["optionId"] == id).count() == 1).then_some(id)
}

// 仅展示公开的调用参数、路径和补丁，不序列化任意 _meta 或 rawOutput。
fn detail(tool: &Value) -> String {
    let mut lines = vec![];
    if !tool["rawInput"].is_null() {
        lines.push(serde_json::to_string_pretty(&tool["rawInput"]).unwrap_or_default());
    }
    for location in array(&tool["locations"]) {
        if let Some(path) = location["path"].as_str() {
            lines.push(path.to_owned());
        }
    }
    for block in array(&tool["content"]) {
        match str_at(block, "type") {
            "content" => {
                if let Some(text) = block["content"]["text"].as_str() {
                    lines.push(text.to_owned());
                }
            }
            "diff" => lines.push(format!(
                "{}\n修改前：\n{}\n修改后：\n{}",
                str_at(block, "path"),
                str_at(block, "oldText"),
                str_at(block, "newText")
            )),
            _ => {}
        }
    }
    lines.join("\n")
}

impl Stream {
    pub fn started() -> Self {
        let mut stream = Self::default();
        stream.timer.start();
        stream
    }

    fn sync_timer(&mut self) {
        if self.active_tools.is_empty() && self.approvals.is_empty() {
            self.timer.resume();
        } else {
            self.timer.pause();
        }
    }

    pub fn permission(&mut self, frame: &Value, active: bool, out: &mut Output) {
        let key = &frame["id"];
        let params = &frame["params"];
        let tool = &params["toolCall"];
        let call = str_at(tool, "toolCallId");
        let title = str_at(tool, "title");
        let allow = option(params, "allow_once");
        let deny = option(params, "reject_once");
        let detail = detail(tool);
        // 不把网页的单次确认升级为 allow_always，未知或无法完整展示的操作默认拒绝。
        if !active
            || !(key.is_string() || key.is_number())
            || call.is_empty()
            || title.trim().is_empty()
            || detail.trim().is_empty()
            || title.len() + detail.len() > 80 * 1024
            || allow.is_none()
            || self.approvals.contains_key(call)
            || self.approvals.values().any(|v| v == key)
        {
            reply(key, None, out);
            if active {
                out.message(Message::new(
                    "system",
                    "OpenCode 审批信息不完整、过长或不支持单次授权，已拒绝。",
                ));
            }
            return;
        }
        self.approvals.insert(call.into(), key.clone());
        self.sync_timer();
        out.emit(Event::Request(Approval {
            id: id(),
            title: format!("OpenCode · {title}"),
            detail,
            questions: vec![],
            request: json!({"id":key,"call":call,"allow":allow,"deny":deny}),
        }));
    }

    pub fn answer(&mut self, answer: Answer, out: &mut Output) {
        let request = &answer.request;
        let call = str_at(request, "call");
        if self.approvals.get(call) != Some(&request["id"]) {
            return;
        }
        self.approvals.remove(call);
        self.sync_timer();
        let choice = if answer.allow { "allow" } else { "deny" };
        reply(&request["id"], request[choice].as_str(), out);
    }

    pub fn update(&mut self, update: &Value, out: &mut Output) {
        match str_at(update, "sessionUpdate") {
            kind @ ("agent_message_chunk" | "agent_thought_chunk") => {
                let role = if kind == "agent_message_chunk" {
                    "assistant"
                } else {
                    "reasoning"
                };
                let text = str_at(&update["content"], "text");
                if text.is_empty() {
                    return;
                }
                let native = str_at(update, "messageId");
                let normalized = step_id(native);
                if !normalized.is_empty() {
                    if self.step.as_deref() != Some(normalized) {
                        self.step = Some(normalized.to_owned());
                        self.step_had_tool = false;
                    }
                } else if self.step.is_none() || self.step_had_tool {
                    self.step = Some(id());
                    self.step_had_tool = false;
                }
                if self
                    .chunk
                    .as_ref()
                    .is_none_or(|(r, n, _)| *r != role || n != native)
                {
                    self.chunk = Some((role, native.to_owned(), id()));
                }
                let key = &self.chunk.as_ref().unwrap().2;
                out.emit(Event::Delta {
                    id: key.clone(),
                    role,
                    text: text.into(),
                    assistant_turn: self.step.clone(),
                });
            }
            "tool_call" | "tool_call_update" => {
                self.chunk = None;
                let call = str_at(update, "toolCallId");
                if call.is_empty() {
                    return;
                }
                let native = step_id(str_at(update, "messageId"));
                if !native.is_empty() && self.step.as_deref() != Some(native) {
                    self.step = Some(native.to_owned());
                    self.step_had_tool = false;
                }
                let (msg_id, step) = if let Some(existing) = self.tool_meta.get(call) {
                    existing.clone()
                } else {
                    if self.step.is_none() || (self.step_had_tool && self.active_tools.is_empty()) {
                        self.step = Some(id());
                    }
                    self.step_had_tool = true;
                    let entry = (id(), self.step.clone());
                    self.tool_meta.insert(call.into(), entry.clone());
                    entry
                };
                let status = str_at(update, "status");
                let finished = matches!(status, "completed" | "failed" | "cancelled");
                if !finished {
                    self.active_tools.insert(call.into());
                    self.sync_timer();
                }
                let msg = self.tools.entry(call.into()).or_insert_with(|| {
                    let mut m = Message::new("tool", "").identified(&msg_id);
                    m.assistant_turn = step;
                    m
                });
                let title = str_at(update, "title");
                if !title.is_empty() {
                    msg.title = Some(clipped(title, 250));
                }
                let body = detail(update);
                if !body.is_empty() {
                    msg.text = clipped(&body, 96 * 1024);
                }
                let mut message = msg.clone();
                if status == "failed" {
                    message.title = Some(format!(
                        "失败 · {}",
                        message.title.as_deref().unwrap_or("工具")
                    ));
                }
                out.message(message);
                if finished {
                    self.tools.remove(call);
                    self.active_tools.remove(call);
                    if let Some(key) = self.approvals.remove(call) {
                        out.emit(Event::Resolved(key));
                    }
                    self.sync_timer();
                }
            }
            "usage_update" => {
                self.context = update["size"].as_u64();
                self.used = update["used"].as_u64();
            }
            _ => {}
        }
    }

    pub fn finish(&mut self, result: &Value, out: &mut Output) {
        let elapsed = self.timer.elapsed();
        self.timer.reset();
        self.approvals.clear();
        self.chunk = None;
        self.tools.clear();
        self.active_tools.clear();
        self.tool_meta.clear();
        self.step = None;
        self.step_had_tool = false;
        let usage = &result["usage"];
        if usage.is_object() || self.used.is_some() {
            let input = usage["inputTokens"].as_u64().unwrap_or_default();
            let output = usage["outputTokens"].as_u64().unwrap_or_default();
            let total = self
                .used
                .or_else(|| usage["totalTokens"].as_u64())
                .unwrap_or_else(|| input.saturating_add(output));
            let mut payload =
                json!({"input":input,"output":output,"total":total,"context":self.context});
            if let Some(speed) = elapsed.and_then(|d| token_speed(output, d)) {
                payload["speed"] = json!(speed);
            }
            out.emit(Event::Usage(payload));
        }
        match str_at(result, "stopReason") {
            "end_turn" => {}
            "cancelled" => out.message(Message::new("system", "已停止当前 OpenCode 任务。")),
            "max_tokens" | "max_turn_requests" => out.message(Message::new(
                "system",
                "OpenCode 已达到本轮输出或请求上限。",
            )),
            _ => {
                out.emit(Event::Failed(
                    "OpenCode 未完成本轮对话，请核对模型、登录和本机服务状态。".into(),
                ));
                return;
            }
        }
        out.emit(Event::Finished);
    }
}
