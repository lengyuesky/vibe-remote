//! Codex 稳定 JSONL 子集。单个 app-server 承载一个活动会话，进程间互不影响。
pub mod history;
mod items;
mod models;
mod permissions;
mod review;

pub use models::models;

use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};
use tokio::process::Command;
use vibe_agent_api::*;

const TUI_NAME: &str = "codex-tui";

fn cli_version(banner: &str) -> Result<&str> {
    banner
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_ascii_whitespace();
            match fields.next()? {
                "codex-cli" | "codex" => fields.next(),
                value if fields.next().is_none() => Some(value),
                _ => None,
            }
        })
        .map(|part| part.strip_prefix('v').unwrap_or(part))
        .find(|part| semver::Version::parse(part).is_ok())
        .context("无法识别 Codex CLI 版本，请检查 codex --version 并重新检测")
}

async fn version(program: &str, cwd: Option<&Path>) -> Result<String> {
    let banner = probe_cli(program, "--version", cwd).await?;
    Ok(cli_version(&banner)?.to_owned())
}

// app-server 用 name 和 version 生成模型请求的 User-Agent，包括末尾的客户端版本。
fn initialize(name: &str, version: &str) -> Value {
    json!({"method":"initialize", "id":"init", "params":{
        "clientInfo":{"name":name, "version":version}
    }})
}

fn usage_breakdown(bucket: &Value) -> Option<(u64, u64, u64)> {
    if !bucket.is_object() {
        return None;
    }
    let input = bucket["inputTokens"].as_u64().unwrap_or_default();
    let output = bucket["outputTokens"].as_u64().unwrap_or_default();
    let total = bucket["totalTokens"]
        .as_u64()
        .filter(|&v| v > 0)
        .unwrap_or_else(|| input.saturating_add(output));
    (input > 0 || output > 0 || total > 0).then_some((input, output, total))
}

fn is_tool_item(item: &Value) -> bool {
    matches!(
        str_at(item, "type"),
        "commandExecution" | "mcpToolCall" | "collabAgentToolCall" | "fileChange"
    )
}

pub struct Codex {
    launch: Launch,
    thread_id: String,
    turn_id: Option<String>,
    last_completed: Option<String>,
    stop_on_start: bool,
    starting: Option<String>,
    steer: HashMap<String, Input>,
    reviews: review::Reviews,
    revert: Option<Revert>,
    compacting: bool,
    reported_model: Option<String>,
    reported_effort: Option<String>,
    step: Option<String>,
    step_is_reasoning: bool,
    step_had_tool: bool,
    step_finished: bool,
    item_steps: HashMap<String, String>,
    active_tools: HashSet<String>,
    pending_approvals: HashSet<String>,
    timer: StepTimer,
}

impl Codex {
    pub fn new(launch: Launch) -> Self {
        Self {
            launch,
            thread_id: String::new(),
            turn_id: None,
            last_completed: None,
            stop_on_start: false,
            starting: None,
            steer: HashMap::new(),
            reviews: review::Reviews::default(),
            revert: None,
            compacting: false,
            reported_model: None,
            reported_effort: None,
            step: None,
            step_is_reasoning: false,
            step_had_tool: false,
            step_finished: false,
            item_steps: HashMap::new(),
            active_tools: HashSet::new(),
            pending_approvals: HashSet::new(),
            timer: StepTimer::default(),
        }
    }
    fn reset_steps(&mut self) {
        self.step = None;
        self.step_is_reasoning = false;
        self.step_had_tool = false;
        self.step_finished = false;
        self.item_steps.clear();
        self.active_tools.clear();
        self.pending_approvals.clear();
        self.timer.reset();
    }
    fn sync_timer(&mut self) {
        if !self.active_tools.is_empty() || !self.pending_approvals.is_empty() {
            self.timer.pause();
        } else if self.step_finished {
            self.timer.start();
        } else {
            self.timer.resume();
        }
    }
    fn step_for(&mut self, item_id: &str, role: &str) -> Option<String> {
        if !matches!(role, "reasoning" | "assistant" | "tool") {
            return None;
        }
        if !item_id.is_empty()
            && let Some(existing) = self.item_steps.get(item_id).cloned()
        {
            return Some(existing);
        }
        let step = match role {
            "reasoning" => {
                if self.step.is_some()
                    && self.step_is_reasoning
                    && !self.step_had_tool
                    && !self.step_finished
                {
                    self.step.clone().unwrap()
                } else {
                    let next = id();
                    self.step = Some(next.clone());
                    self.step_is_reasoning = true;
                    self.step_had_tool = false;
                    self.step_finished = false;
                    next
                }
            }
            "assistant" => {
                if self.step.is_some()
                    && self.step_is_reasoning
                    && !self.step_had_tool
                    && !self.step_finished
                {
                    self.step_is_reasoning = false;
                    self.step.clone().unwrap()
                } else {
                    let next = id();
                    self.step = Some(next.clone());
                    self.step_is_reasoning = false;
                    self.step_had_tool = false;
                    self.step_finished = false;
                    next
                }
            }
            _ => {
                let next = if self.step.is_none() || self.step_finished {
                    let fresh = id();
                    self.step = Some(fresh.clone());
                    fresh
                } else {
                    self.step.clone().unwrap()
                };
                self.step_is_reasoning = false;
                self.step_had_tool = true;
                self.step_finished = false;
                next
            }
        };
        if !item_id.is_empty() {
            self.item_steps.insert(item_id.to_owned(), step.clone());
        }
        Some(step)
    }
    fn open(&self) -> Value {
        let mut params = json!({"cwd":self.launch.cwd});
        let options = &self.launch.options;
        if !options.model.is_empty() {
            params["model"] = json!(options.model);
        }
        if !options.permission.is_empty() {
            params["approvalPolicy"] = json!(options.permission);
        }
        if !options.sandbox.is_empty() {
            params["sandbox"] = json!(options.sandbox);
        }
        let method = if let Some(native_id) = &self.launch.native_id {
            params["threadId"] = json!(native_id);
            params["excludeTurns"] = json!(true);
            if self.launch.fork {
                "thread/fork"
            } else {
                "thread/resume"
            }
        } else {
            "thread/start"
        };
        json!({"id":"open", "method":method, "params":params})
    }
    fn started(&mut self, turn: &Value, out: &mut Output) -> Result<()> {
        let Some(turn_id) = turn["id"].as_str() else {
            return Ok(());
        };
        if self.last_completed.as_deref() == Some(turn_id) {
            return Ok(());
        }
        // turn/start 的响应和 turn/started 通知可能先后到达，只关联一次。
        if let Some(message_id) = self.starting.take() {
            out.emit(Event::TurnStarted {
                message_id,
                turn_id: turn_id.to_owned(),
            });
        }
        if self.turn_id.as_deref() != Some(turn_id) {
            let preserve_timer = self.turn_id.is_none() && self.timer.elapsed().is_some();
            self.step = None;
            self.step_is_reasoning = false;
            self.step_had_tool = false;
            self.step_finished = false;
            self.item_steps.clear();
            self.active_tools.clear();
            self.pending_approvals.clear();
            if !preserve_timer {
                self.timer.start();
            }
        } else {
            self.timer.ensure_started();
        }
        self.turn_id = Some(turn_id.to_string());
        if std::mem::take(&mut self.stop_on_start) {
            self.input(Action::Interrupt, out)?;
        }
        Ok(())
    }
    fn response(&mut self, frame: &Value, out: &mut Output) -> Result<()> {
        let key = str_at(frame, "id");
        if let Some(input) = self.steer.remove(key) {
            if frame["error"].is_object() {
                out.emit(Event::SteerRejected(input));
            } else {
                out.emit(Event::SteerAccepted(input));
            }
            return Ok(());
        }
        let result = &frame["result"];
        if frame["error"].is_object() {
            let reason = clipped(str_at(&frame["error"], "message"), 2048);
            match key {
                "init" | "open" => bail!("Codex 启动或续聊失败。{reason}"),
                "models" | "skills" | "mcp" => {}
                "stop" => out.message(Message::new(
                    "system",
                    &format!("停止请求未确认，请核查当前回合。{reason}"),
                )),
                _ => {
                    self.starting = None;
                    self.revert = None;
                    self.stop_on_start = false;
                    self.compacting = false;
                    out.emit(Event::Failed(reason));
                }
            }
            return Ok(());
        }
        match key {
            "init" => {
                out.send(json!({"method":"initialized","params":{}}));
                out.send(self.open());
            }
            "open" => {
                let thread = &result["thread"];
                self.thread_id = thread["id"]
                    .as_str()
                    .context("Codex 未返回线程 ID")?
                    .to_owned();
                if let Some(source) = &self.launch.native_id {
                    if self.launch.fork {
                        ensure!(
                            !self.thread_id.is_empty() && source != &self.thread_id,
                            "复制失败，Codex 未返回独立的线程 ID"
                        );
                    } else {
                        ensure!(source == &self.thread_id, "恢复线程 ID 不匹配");
                    }
                }
                ensure!(
                    thread["status"]["type"] != "active",
                    "该线程由其他进程运行中，请先结束原会话"
                );
                out.emit(Event::Ready(self.thread_id.clone()));
                if let Some(model) = result["model"]
                    .as_str()
                    .or_else(|| thread["model"].as_str())
                    .filter(|s| !s.is_empty())
                {
                    self.reported_model = Some(model.to_owned());
                    out.emit(Event::Model(model.to_owned()));
                }
                if let Some(effort) = result["reasoningEffort"]
                    .as_str()
                    .or_else(|| thread["reasoningEffort"].as_str())
                    .filter(|s| Options::supports_effort("codex", s))
                {
                    self.reported_effort = Some(effort.to_owned());
                    out.emit(Event::Effort(effort.to_owned()));
                }
                out.send(json!({"id":"models","method":"model/list","params":{}}));
                out.send(json!({"id":"skills","method":"skills/list","params":{"cwds":[self.launch.cwd]}}));
                out.send(json!({"id":"mcp","method":"mcpServerStatus/list","params":{}}));
            }
            "models" | "mcp" | "skills" => {
                let entries = array(&result["data"]);
                let names = match key {
                    "models" => {
                        let mut catalog = ModelCatalog::default();
                        models::add_page(&mut catalog, &result["data"]);
                        if self.launch.options.model.is_empty()
                            && self.reported_model.is_none()
                            && let Some(default) = catalog.default_model.clone()
                        {
                            self.reported_model = Some(default.clone());
                            out.emit(Event::Model(default));
                        }
                        if self.launch.options.effort.is_empty() && self.reported_effort.is_none() {
                            let target = self
                                .reported_model
                                .as_deref()
                                .or_else(|| {
                                    (!self.launch.options.model.is_empty())
                                        .then_some(self.launch.options.model.as_str())
                                })
                                .or(catalog.default_model.as_deref());
                            if let Some(effort) = target
                                .and_then(|model| catalog.models.iter().find(|m| m.model == model))
                                .and_then(|info| info.default_effort.clone())
                            {
                                self.reported_effort = Some(effort.clone());
                                out.emit(Event::Effort(effort));
                            }
                        }
                        catalog.models.into_iter().map(|m| m.model).collect()
                    }
                    "skills" => entries
                        .iter()
                        .flat_map(|e| array(&e["skills"]))
                        .filter_map(|s| s["name"].as_str())
                        .map(String::from)
                        .collect(),
                    _ => entries
                        .iter()
                        .filter_map(|e| e["name"].as_str())
                        .map(String::from)
                        .collect(),
                };
                out.emit(Event::Features(
                    match key {
                        "models" => "models",
                        "skills" => "skills",
                        _ => "mcp",
                    },
                    names,
                ));
            }
            "turn" => self.started(&result["turn"], out)?,
            "listRevert" => {
                let Some(mut request) = self.revert.take() else {
                    return Ok(());
                };
                let turns = array(&result["data"]);
                let Some(target) = turns
                    .get(request.turns - 1)
                    .and_then(|t| t["id"].as_str())
                    .filter(|id| !id.is_empty())
                else {
                    out.emit(Event::Failed("指定的回退轮数超出原生会话历史".into()));
                    return Ok(());
                };
                if request.turn_id.as_deref().is_some_and(|id| id != target)
                    || turns.iter().any(|turn| turn["status"] == "inProgress")
                {
                    out.emit(Event::Failed(
                        "原生对话已变化，未执行回退，请核对会话历史".into(),
                    ));
                    return Ok(());
                }
                out.send(json!({"id":"revert", "method":"thread/revert","params":{"threadId":self.thread_id,"beforeTurnId":target}}));
                request.turn_id = Some(target.to_owned());
                self.revert = Some(request);
            }
            "revert" => {
                if let Some(request) = self.revert.take() {
                    out.emit(Event::Reverted(request));
                    out.emit(Event::Finished);
                }
            }
            _ => {}
        }
        Ok(())
    }
}

fn user_input(input: &Input) -> Vec<Value> {
    let mut parts = vec![];
    if !input.text.is_empty() {
        parts.push(json!({"type":"text", "text":input.text,"text_elements":[]}));
    }
    for path in &input.attachments {
        if image_type(path).is_some() {
            parts.push(json!({"type":"localImage", "path":path}));
        } else {
            parts.push(
                json!({"type":"text","text":format!("\n附件路径：{path}"),"text_elements":[]}),
            );
        }
    }
    parts
}

impl Adapter for Codex {
    fn start(&self, launch: &Launch) -> Result<Command> {
        let mut command = Command::new(&launch.program);
        command.arg("app-server");
        Ok(command)
    }
    fn initialize(&self) -> Initialize<'_> {
        Box::pin(async {
            // 项目可以通过版本管理器选择 CLI，须在同一工作目录下读取实际版本。
            let version = version(&self.launch.program, Some(&self.launch.cwd)).await?;
            Ok(initialize(TUI_NAME, &version))
        })
    }
    fn input(&mut self, action: Action, out: &mut Output) -> Result<()> {
        let mut params = json!({"threadId":self.thread_id});
        let (id, method) = match action {
            Action::Answer(answer) => {
                self.pending_approvals.remove(&answer.request["id"].to_string());
                self.sync_timer();
                self.reviews.resolved(&answer.request["id"]);
                out.send(permissions::response(answer)?);
                return Ok(());
            }
            Action::Send(input, options) => {
                self.starting = Some(input.id.clone());
                self.timer.start();
                params["input"] = json!(user_input(&input));
                params["clientUserMessageId"] = json!(input.id);
                if !options.model.is_empty() {
                    params["model"] = json!(options.model);
                    self.reported_model = Some(options.model.clone());
                    out.emit(Event::Model(options.model.clone()));
                }
                if !options.effort.is_empty() {
                    params["effort"] = json!(options.effort);
                    self.reported_effort = Some(options.effort.clone());
                    out.emit(Event::Effort(options.effort.clone()));
                }
                ("turn".to_owned(), "turn/start")
            }
            Action::Steer(input) => {
                let Some(turn) = &self.turn_id else {
                    out.emit(Event::SteerRejected(input));
                    return Ok(());
                };
                params["expectedTurnId"] = json!(turn);
                params["input"] = json!(user_input(&input));
                params["clientUserMessageId"] = json!(input.id);
                let key = id();
                self.steer.insert(key.clone(), input);
                (key, "turn/steer")
            }
            Action::Interrupt => {
                let Some(turn) = &self.turn_id else {
                    self.stop_on_start = self.starting.is_some() || self.compacting;
                    return Ok(());
                };
                params["turnId"] = json!(turn);
                ("stop".to_owned(), "turn/interrupt")
            }
            Action::Compact => {
                self.compacting = true;
                ("compact".to_owned(), "thread/compact/start")
            }
            Action::Revert(request) => {
                params["limit"] = json!(request.turns);
                self.revert = Some(request);
                params["sortDirection"] = json!("desc");
                params["itemsView"] = json!("notLoaded");
                ("listRevert".to_owned(), "thread/turns/list")
            }
        };
        out.send(json!({"id":id,"method":method,"params":params}));
        Ok(())
    }
    fn frame(&mut self, frame: Value, out: &mut Output) -> Result<()> {
        let Some(method) = frame["method"].as_str() else {
            return self.response(&frame, out);
        };
        let p = &frame["params"];
        if frame.get("id").is_some() {
            let key = frame["id"].to_string();
            let before = out.events.len();
            permissions::request(frame, &mut self.reviews, out);
            if out.events[before..]
                .iter()
                .any(|event| matches!(event, Event::Request(_)))
            {
                self.pending_approvals.insert(key);
                self.sync_timer();
            }
            return Ok(());
        }
        if let Some(tid) = p["threadId"].as_str()
            && !self.thread_id.is_empty()
            && tid != self.thread_id
        {
            if method == "thread/status/changed" || method == "thread/closed" {
                let active = method != "thread/closed"
                    && !matches!(
                        str_at(&p["status"], "type"),
                        "idle" | "notLoaded" | "systemError"
                    );
                out.emit(Event::Background(format!("thread-{tid}"), active));
            }
            return Ok(());
        }
        match method {
            "turn/started" => self.started(&p["turn"], out)?,
            "turn/completed" => {
                if self
                    .turn_id
                    .as_deref()
                    .is_some_and(|id| p["turn"]["id"] != id)
                    || self
                        .last_completed
                        .as_deref()
                        .is_some_and(|id| p["turn"]["id"] == id)
                {
                    return Ok(());
                }
                self.last_completed = p["turn"]["id"].as_str().map(str::to_owned);
                self.reviews.clear();
                self.reset_steps();
                self.turn_id = None;
                self.starting = None;
                self.stop_on_start = false;
                self.compacting = false;
                if p["turn"]["status"] == "failed" {
                    out.emit(Event::Failed(
                        p["turn"]["error"]["message"]
                            .as_str()
                            .unwrap_or("Codex 回合失败")
                            .to_owned(),
                    ));
                } else {
                    out.emit(Event::Finished);
                }
            }
            "thread/compacted" if self.compacting && self.turn_id.is_none() => {
                self.compacting = false;
                out.emit(Event::Finished);
            }
            "thread/tokenUsage/updated" => {
                if self.step.is_some() {
                    self.step_finished = true;
                }
                let usage = &p["tokenUsage"];
                let window = usage["modelContextWindow"].as_u64().filter(|&n| n > 0);
                let last = usage_breakdown(&usage["last"]);
                let cumulative = usage_breakdown(&usage["total"]);
                if last.is_some() || cumulative.is_some() {
                    // total 会跨请求重复统计上下文，不能替代 last 或用来计算本次生成速度。
                    let mut payload = json!({"context": window});
                    // 与流式消息使用同一个步骤 ID，网页可在回合结束前用实数替换估算。
                    if let Some(step) = &self.step {
                        payload["assistantTurn"] = json!(step);
                    }
                    if let Some((input, output, total)) = last
                        && window.is_none_or(|limit| {
                            total <= limit && input.saturating_add(output) <= limit
                        })
                    {
                        payload["source"] = json!("last");
                        payload["input"] = json!(input);
                        payload["output"] = json!(output);
                        payload["total"] = json!(total);
                        if let Some(speed) =
                            self.timer.elapsed().and_then(|d| token_speed(output, d))
                        {
                            payload["speed"] = json!(speed);
                        }
                    }
                    if let Some((input, output, total)) = cumulative {
                        payload["cumulative"] =
                            json!({"input":input,"output":output,"total":total});
                    }
                    out.emit(Event::Usage(payload));
                }
                self.timer.start();
                if !self.active_tools.is_empty() || !self.pending_approvals.is_empty() {
                    self.timer.pause();
                }
            }
            "serverRequest/resolved" => {
                self.pending_approvals.remove(&p["requestId"].to_string());
                self.sync_timer();
                self.reviews.resolved(&p["requestId"]);
                out.emit(Event::Resolved(p["requestId"].clone()));
            }
            "item/fileChange/patchUpdated" => {
                let item = json!({"id":p["itemId"],"type":"fileChange","changes":p["changes"]});
                self.reviews.record(p, &item, out);
                if let Some(mut message) = items::message(&item) {
                    message.assistant_turn = self.step_for(&message.id, &message.role);
                    out.message(message);
                }
            }
            "item/started" | "item/completed" => {
                let item = &p["item"];
                let complete = method == "item/completed";
                let item_id = str_at(item, "id");
                if is_tool_item(item) && !item_id.is_empty() {
                    if complete {
                        self.active_tools.remove(item_id);
                    } else {
                        self.active_tools.insert(item_id.to_owned());
                    }
                    self.sync_timer();
                }
                if complete {
                    self.reviews.remove(p);
                } else {
                    self.reviews.record(p, item, out);
                }
                if item["type"] == "commandExecution" || item["type"] == "collabAgentToolCall" {
                    out.emit(Event::Background(
                        str_at(item, "id").to_owned(),
                        !complete || item["status"] == "inProgress",
                    ));
                }
                // spawnAgent 工具调用已结束时，子任务仍可能在运行。
                if item["type"] == "collabAgentToolCall" && complete {
                    for tid in array(&item["receiverThreadIds"])
                        .iter()
                        .filter_map(Value::as_str)
                    {
                        let state = str_at(&item["agentsStates"][tid], "status");
                        let alive = !matches!(
                            state,
                            "completed" | "interrupted" | "errored" | "shutdown" | "notFound"
                        );
                        out.emit(Event::Background(format!("thread-{tid}"), alive));
                    }
                }
                if item["type"] != "userMessage"
                    && let Some(mut message) = items::message(item)
                {
                    message.assistant_turn = self.step_for(&message.id, &message.role);
                    out.message(message);
                }
            }
            "turn/diff/updated" => {
                let diff = str_at(p, "diff");
                if !diff.is_empty() {
                    let mut message = Message::new("tool", diff)
                        .title("Diff")
                        .identified(&format!("diff-{}", str_at(p, "turnId")));
                    message.assistant_turn = self.step.clone();
                    out.message(message);
                }
            }
            "item/agentMessage/delta"
            | "item/plan/delta"
            | "item/reasoning/summaryTextDelta"
            | "item/commandExecution/outputDelta"
            | "item/fileChange/outputDelta" => {
                let role = match method {
                    "item/reasoning/summaryTextDelta" => "reasoning",
                    "item/agentMessage/delta" | "item/plan/delta" => "assistant",
                    _ => "tool",
                };
                let item_id = str_at(p, "itemId");
                let assistant_turn = self.step_for(item_id, role);
                out.emit(Event::Delta {
                    id: item_id.to_owned(),
                    role,
                    text: str_at(p, "delta").into(),
                    assistant_turn,
                });
            }
            "error" => {
                let text = str_at(&p["error"], "message");
                if !text.is_empty() {
                    out.message(Message::new("system", text));
                }
            }
            "thread/closed" if p["threadId"] == self.thread_id => {
                bail!("原生线程已卸载，请按原会话续聊")
            }
            _ => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fork_requires_an_independent_thread() -> Result<()> {
        let mut codex = Codex::new(Launch {
            program: "codex".into(),
            cwd: ".".into(),
            options: Options::default(),
            native_id: Some("source".into()),
            fork: true,
            stream: false,
        });
        assert_eq!(codex.open()["method"], "thread/fork");
        assert_eq!(codex.open()["params"]["threadId"], "source");
        let reply = |id: &str| json!({"id":"open","result":{"thread":{"id":id}}});
        let mut out = Output::default();
        for id in ["source", ""] {
            assert!(codex.response(&reply(id), &mut out).is_err());
            assert!(out.events.is_empty());
        }
        codex.response(&reply("copy"), &mut out)?;
        assert!(matches!(&out.events[..], [Event::Ready(id)] if id == "copy"));
        Ok(())
    }

    #[test]
    fn initialize_uses_the_native_tui_and_cli_build() -> Result<()> {
        for (banner, expected) in [
            ("codex-cli 0.180.0\n", "0.180.0"),
            (
                "node 22.0.0\ncodex-cli 0.181.0-alpha.2+build.3",
                "0.181.0-alpha.2+build.3",
            ),
            ("v1.2.3", "1.2.3"),
        ] {
            let request = initialize(TUI_NAME, cli_version(banner)?);
            assert_eq!(
                request["params"]["clientInfo"],
                json!({"name":"codex-tui", "version":expected})
            );
        }
        assert!(cli_version("codex-cli unknown").is_err());
        Ok(())
    }
}
