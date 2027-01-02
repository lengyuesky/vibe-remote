//! OpenCode 的 ACP 客户端。每个聊天独占一个 stdio 进程，不开放 HTTP 服务。
pub mod history;
mod probe;
mod stream;

use anyhow::{Context, Result, bail, ensure};
pub use probe::{capabilities, models};
use serde_json::{Value, json};
use tokio::process::Command;
use vibe_agent_api::*;

fn initialize() -> Value {
    json!({"jsonrpc":"2.0", "id":"init", "method":"initialize", "params":{
        "protocolVersion":1, "clientCapabilities":{},
        "clientInfo":{"name":"vibe-remote", "version":env!("CARGO_PKG_VERSION")}
    }})
}

fn config<'a>(result: &'a Value, key: &str) -> Option<&'a Value> {
    array(&result["configOptions"])
        .iter()
        .find(|o| o["id"] == key)
}

fn current_model(result: &Value) -> Option<(&str, Option<&str>)> {
    let raw = config(result, "model")
        .and_then(|o| o["currentValue"].as_str())
        .or_else(|| result["models"]["currentModelId"].as_str())
        .filter(|s| !s.is_empty())?;
    let (base, variant) = split_opencode_model(raw);
    let effort = variant.filter(|s| Options::supports_effort("opencode", s));
    (!base.is_empty()).then_some((base, effort))
}

fn current_effort<'a>(result: &'a Value) -> Option<&'a str> {
    config(result, "effort")
        .and_then(|o| o["currentValue"].as_str())
        .filter(|s| Options::supports_effort("opencode", s))
}

fn normalize_launch(launch: &Launch) -> Launch {
    let mut normalized = launch.clone();
    let (base, variant) = split_opencode_model(&launch.options.model);
    if variant.is_some() && opencode_model(base) {
        normalized.options.model = base.to_owned();
        if normalized.options.effort.is_empty()
            && let Some(level) = variant.filter(|s| Options::supports_effort("opencode", s))
        {
            normalized.options.effort = level.to_owned();
        }
    }
    normalized
}

pub struct OpenCode {
    launch: Launch,
    // 只有初始化、选项设置和 prompt 使用客户端请求 ID；服务端请求有独立的编号空间。
    waiting: Option<String>,
    session: String,
    ready: bool,
    images: bool,
    stream: stream::Stream,
}

impl OpenCode {
    pub fn new(launch: &Launch) -> Self {
        Self {
            launch: normalize_launch(launch),
            waiting: Some("init".into()),
            session: String::new(),
            ready: false,
            images: false,
            stream: stream::Stream::default(),
        }
    }

    fn request(&mut self, id: &str, method: &str, params: Value, out: &mut Output) {
        self.waiting = Some(id.into());
        out.send(json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}));
    }

    fn open(&mut self, result: &Value, out: &mut Output) -> Result<()> {
        ensure!(result["protocolVersion"] == 1, "OpenCode ACP 版本不兼容");
        let caps = &result["agentCapabilities"];
        self.images = caps["promptCapabilities"]["image"] == true;
        let mut params = json!({"cwd":self.launch.cwd,"mcpServers":[]});
        let method = if let Some(sid) = &self.launch.native_id {
            ensure!(history::valid_id(sid), "无效的 OpenCode 会话 ID");
            params["sessionId"] = json!(sid);
            let sessions = &caps["sessionCapabilities"];
            if self.launch.fork {
                ensure!(sessions["fork"].is_object(), "OpenCode 不支持复制会话");
                "session/fork"
            } else if sessions["resume"].is_object() {
                "session/resume"
            } else {
                ensure!(caps["loadSession"] == true, "OpenCode 无法加载原生会话");
                "session/load"
            }
        } else {
            ensure!(!self.launch.fork, "缺少需要复制的 OpenCode 会话");
            "session/new"
        };
        self.request("open", method, params, out);
        Ok(())
    }

    fn opened(&mut self, result: &Value, out: &mut Output) -> Result<()> {
        // ACP load/resume 可以省略 sessionId，而 new/fork 必须返回新编号。
        let sid = match (&self.launch.native_id, self.launch.fork) {
            (Some(original), false) => {
                ensure!(
                    result.get("sessionId").is_none() || result["sessionId"] == *original,
                    "OpenCode 恢复的会话与原 ID 不符"
                );
                original.as_str()
            }
            _ => str_at(result, "sessionId"),
        };
        ensure!(
            history::valid_id(sid)
                && (!self.launch.fork || self.launch.native_id.as_deref() != Some(sid)),
            "OpenCode 未返回独立的原生会话 ID"
        );
        self.session = sid.into();
        let model = &self.launch.options.model;
        let option = config(result, "model");
        let (choices, key) = match option {
            Some(o) => (array(&o["options"]), "value"),
            None => (array(&result["models"]["availableModels"]), "modelId"),
        };
        let mut names: Vec<String> = Vec::new();
        for o in choices {
            let name = split_opencode_model(str_at(o, key)).0;
            if opencode_model(name) && !names.iter().any(|existing| existing == name) {
                names.push(name.to_owned());
            }
        }
        if !names.is_empty() {
            out.emit(Event::Features("models", names));
        }
        if !model.is_empty() {
            if let Some(o) = option {
                if split_opencode_model(str_at(o, "currentValue")).0 != *model {
                    self.request(
                        "model",
                        "session/set_config_option",
                        json!({"sessionId":sid,"configId":"model","value":model}),
                        out,
                    );
                    return Ok(());
                }
            } else if split_opencode_model(str_at(&result["models"], "currentModelId")).0 != *model
            {
                // 旧版 OpenCode 只实现了 ACP 的 models 接口。
                self.request(
                    "legacy-model",
                    "session/set_model",
                    json!({"sessionId":sid,"modelId":model}),
                    out,
                );
                return Ok(());
            }
        }
        self.effort(result, out)
    }

    fn effort(&mut self, result: &Value, out: &mut Output) -> Result<()> {
        let effort = &self.launch.options.effort;
        if !effort.is_empty() {
            let opt = config(result, "effort")
                .context("本机 OpenCode 或当前模型不支持设置思考强度，请改用默认值")?;
            if opt["currentValue"] != *effort {
                ensure!(
                    array(&opt["options"]).iter().any(|o| o["value"] == *effort),
                    "该 OpenCode 模型不支持所选思考强度"
                );
                self.request(
                    "effort",
                    "session/set_config_option",
                    json!({"sessionId":self.session,"configId":"effort","value":effort}),
                    out,
                );
                return Ok(());
            }
        }
        let mut inline_effort = None;
        if let Some((current, variant)) = current_model(result) {
            out.emit(Event::Model(current.to_owned()));
            inline_effort = variant;
        } else if !self.launch.options.model.is_empty() {
            out.emit(Event::Model(self.launch.options.model.clone()));
        }
        if let Some(current) = current_effort(result).or(inline_effort) {
            out.emit(Event::Effort(current.to_owned()));
        } else if !self.launch.options.effort.is_empty() {
            out.emit(Event::Effort(self.launch.options.effort.clone()));
        }
        self.ready = true;
        out.emit(Event::Ready(self.session.clone()));
        Ok(())
    }

    fn response(&mut self, frame: &Value, out: &mut Output) -> Result<()> {
        let Some(key) = frame["id"].as_str() else {
            return Ok(());
        };
        if self.waiting.as_deref() != Some(key) {
            return Ok(());
        }
        self.waiting = None;
        let result = &frame["result"];
        // 不透传原生错误对象（可能包含模型请求、配置和认证信息）。
        if self.ready {
            self.stream.finish(result, out);
            return Ok(());
        }
        ensure!(
            result.is_object(),
            "OpenCode 初始化失败，请核对本机登录、模型、会话和 ACP 版本"
        );
        match key {
            "init" => self.open(result, out),
            "open" => self.opened(result, out),
            "model" | "legacy-model" => {
                if key == "model" {
                    ensure!(
                        config(result, "model").is_some_and(|o| {
                            split_opencode_model(str_at(o, "currentValue")).0
                                == self.launch.options.model
                        }),
                        "OpenCode 未应用所选模型"
                    );
                }
                self.effort(result, out)
            }
            "effort" => {
                ensure!(
                    config(result, "effort")
                        .is_some_and(|o| o["currentValue"] == self.launch.options.effort),
                    "OpenCode 未应用所选思考强度"
                );
                self.effort(result, out)
            }
            _ => bail!("未知的 OpenCode 初始化步骤"),
        }
    }
}

impl Adapter for OpenCode {
    fn start(&self, launch: &Launch) -> Result<Command> {
        normalize_launch(launch).options.validate("opencode")?;
        let mut cmd = Command::new(&launch.program);
        cmd.arg("acp");
        Ok(cmd)
    }
    fn initialize(&self) -> Initialize<'_> {
        Box::pin(async { Ok(initialize()) })
    }
    fn input(&mut self, action: Action, out: &mut Output) -> Result<()> {
        match action {
            Action::Send(input, _) => {
                ensure!(self.ready && self.waiting.is_none(), "OpenCode 尚未空闲");
                let key = input.id.clone();
                let (text, mut parts) = prompt_parts(input)?;
                ensure!(
                    self.images || parts.is_empty(),
                    "本机 OpenCode 不支持图片输入"
                );
                if !text.is_empty() {
                    parts.insert(0, json!({"type":"text","text":text}));
                }
                self.stream = stream::Stream::started();
                self.request(
                    &key,
                    "session/prompt",
                    json!({"sessionId":self.session,"prompt":parts}),
                    out,
                );
            }
            Action::Interrupt if self.waiting.is_some() => {
                out.send(json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":self.session}}));
            }
            Action::Interrupt => {}
            Action::Answer(reply) => self.stream.answer(reply, out),
            _ => bail!("OpenCode 暂不支持该操作"),
        }
        Ok(())
    }
    fn frame(&mut self, frame: Value, out: &mut Output) -> Result<()> {
        if frame.get("method").is_none() {
            return self.response(&frame, out);
        }
        let params = &frame["params"];
        let own = !self.session.is_empty() && params["sessionId"] == self.session;
        let active = self.ready && self.waiting.is_some() && own;
        match str_at(&frame, "method") {
            "session/request_permission" => self.stream.permission(&frame, active, out),
            "session/update" if own => {
                let update = &params["update"];
                if update["sessionUpdate"] == "available_commands_update" {
                    let commands = array(&update["availableCommands"])
                        .iter()
                        .filter_map(|o| o["name"].as_str())
                        .map(str::to_owned)
                        .collect();
                    out.emit(Event::Features("commands", commands));
                } else if active {
                    // session/load 会在应答前重放历史，不再写入工作台。
                    self.stream.update(update, out);
                }
            }
            _ if frame.get("id").is_some() => out.send(json!({
                "jsonrpc":"2.0", "id":frame["id"],
                "error":{"code":-32601,"message":"Method not found"}
            })),
            _ => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
