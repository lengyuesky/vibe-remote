//! 原版 Pi 的双向 RPC。会话由 Pi 持久化，网页偏好只转换成进程参数。
mod extensions;
pub mod history;
mod models;
mod stream;

use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
pub use models::{help, models, supports_rpc};
use serde_json::{Value, json};
use std::{io::Read, path::Path};
use tokio::process::Command;
use vibe_agent_api::*;

pub fn args(
    cwd: &Path,
    options: &Options,
    native: Option<&str>,
    fork: bool,
) -> Result<Vec<String>> {
    options.validate("pi")?;
    let mut args = vec![];
    for (key, value) in [("--model", &options.model), ("--thinking", &options.effort)] {
        if !value.is_empty() {
            args.extend([key.to_owned(), value.clone()]);
        }
    }
    ensure!(!fork || native.is_some(), "没有可复制的原生会话");
    if let Some(native) = native {
        let path = history::session_file(cwd, native)?;
        args.push(if fork { "--fork" } else { "--session" }.into());
        args.push(path.to_str().context("Pi 会话路径无效")?.to_owned());
    }
    Ok(args)
}

fn prompt(input: Input) -> Result<Value> {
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
    Ok(json!({"type":"prompt", "id":input.id, "message":message, "images":images}))
}

pub struct Pi {
    native: Option<String>,
    fork: bool,
    initialized: bool,
    persisted: bool,
    stream: stream::Stream,
    pending: Option<String>,
    compacting: bool,
}

impl Pi {
    pub fn new(launch: &Launch) -> Self {
        Self {
            native: launch.native_id.clone(),
            fork: launch.fork,
            initialized: false,
            persisted: launch.native_id.is_some(),
            stream: stream::Stream::default(),
            pending: None,
            compacting: false,
        }
    }

    fn state(&mut self, data: &Value, out: &mut Output) -> Result<()> {
        let sid = str_at(data, "sessionId");
        ensure!(history::valid_id(sid), "Pi 未返回有效的原生会话 ID");
        if let Some(previous) = &self.native {
            ensure!(
                (previous != sid) == self.fork,
                "Pi 实际会话与预期不符，已停止以免写入其他会话"
            );
        }
        // 扩展命令也可发起一轮对话。此时继续等 agent_settled，不能中途释放队列。
        if self.initialized && data["isStreaming"] == true {
            return Ok(());
        }
        ensure!(
            data["isStreaming"] != true && data["isCompacting"] != true,
            "Pi 会话正在忙，请稍后重试"
        );
        let model = &data["model"];
        ensure!(
            models::model_name(model).is_some(),
            "Pi 暂无可用模型，请先在主机上完成模型配置和登录"
        );
        self.stream.context = model["contextWindow"].as_u64();
        if self.initialized {
            // 扩展命令可能切换原生会话。先核对归属，再继续下一轮。
            self.finish(out, false);
        } else {
            self.native = Some(sid.to_owned());
            self.fork = false;
            self.initialized = true;
            out.send(json!({"type":"get_commands","id":"commands"}));
            // Pi 只在实际写入消息后才创建新会话文件。首条命令可能由扩展直接处理。
            if self.persisted {
                out.emit(Event::Ready(sid.to_owned()));
            } else {
                out.emit(Event::ReadyWithoutSession);
            }
        }
        Ok(())
    }

    fn finish(&mut self, out: &mut Output, aborted: bool) {
        if self.pending.take().is_none() {
            return;
        }
        self.compacting = false;
        if aborted {
            out.message(Message::new("system", "已停止当前 Pi 任务。"));
        }
        if !aborted && self.stream.failed {
            out.emit(Event::Failed(
                "Pi 模型请求失败，请在主机核对模型、登录和服务状态。".into(),
            ));
        } else {
            out.emit(Event::Finished);
        }
    }

    fn response(&mut self, frame: &Value, out: &mut Output) -> Result<()> {
        let success = frame["success"] == true;
        let request = str_at(frame, "id");
        let data = &frame["data"];
        match str_at(frame, "command") {
            "get_state"
                if (request == "init" && !self.initialized)
                    || self.pending.as_deref() == Some(request) =>
            {
                ensure!(success, "无法核对 Pi 原生会话");
                self.state(data, out)?;
            }
            "get_commands" if success => {
                let (mut commands, mut skills) = (vec![], vec![]);
                for item in array(&data["commands"]) {
                    let name = str_at(item, "name");
                    if name.is_empty() || name.contains(char::is_control) {
                        continue;
                    }
                    if item["source"] == "skill" {
                        skills.push(name.to_owned());
                    } else {
                        commands.push(name.to_owned());
                    }
                }
                out.emit(Event::Features("commands", commands));
                out.emit(Event::Features("skills", skills));
            }
            "prompt" | "compact" if self.pending.as_deref() == Some(request) => {
                if !success {
                    self.pending = None;
                    let reason = if self.compacting {
                        "Pi 未能压缩当前上下文，请核对会话长度及本机模型配置。"
                    } else {
                        "Pi 未接受这条消息，请核对本机登录、模型和命令。"
                    };
                    self.compacting = false;
                    out.emit(Event::Failed(reason.into()));
                } else if self.compacting {
                    out.message(Message::new("system", "Pi 已压缩当前上下文。"));
                    self.finish(out, false);
                } else if data["disposition"] == "handled" {
                    // 查询与这次输入绑定，迟到的响应不能结束下一轮。
                    out.send(json!({"type":"get_state","id":request}));
                }
            }
            "abort" if !success && self.pending.is_some() => {
                out.message(Message::new("system", "Pi 未能中断任务，请核对运行状态。"));
            }
            _ => {}
        }
        Ok(())
    }
}

impl Adapter for Pi {
    fn start(&self, launch: &Launch) -> Result<Command> {
        let mut command = Command::new(&launch.program);
        command.args(["--mode", "rpc"]).args(args(
            &launch.cwd,
            &launch.options,
            launch.native_id.as_deref(),
            launch.fork,
        )?);
        Ok(command)
    }
    fn initialize(&self) -> Initialize<'_> {
        Box::pin(async { Ok(json!({"type":"get_state","id":"init"})) })
    }
    fn input(&mut self, action: Action, out: &mut Output) -> Result<()> {
        match action {
            Action::Send(input, _) => {
                ensure!(self.pending.is_none(), "Pi 上一轮尚未结束");
                self.stream.reset();
                self.pending = Some(input.id.clone());
                out.send(prompt(input)?);
            }
            Action::Interrupt => out.send(json!({"type":"abort","id":id()})),
            Action::Compact => {
                ensure!(self.pending.is_none(), "Pi 上一轮尚未结束");
                self.stream.reset();
                self.compacting = true;
                self.pending = Some(id());
                out.send(json!({"type":"compact","id":self.pending}));
            }
            Action::Answer(answer) => out.send(extensions::answer(answer)),
            _ => bail!("Pi 不支持该会话操作"),
        }
        Ok(())
    }
    fn frame(&mut self, frame: Value, out: &mut Output) -> Result<()> {
        match str_at(&frame, "type") {
            "response" => self.response(&frame, out)?,
            "extension_ui_request" => {
                ensure!(
                    self.initialized
                        || !matches!(
                            str_at(&frame, "method"),
                            "confirm" | "select" | "input" | "editor"
                        ),
                    "Pi 启动扩展需要交互，请改用原生终端完成启动"
                );
                extensions::request(frame, out);
            }
            "extension_error" => out.message(Message::new(
                "system",
                "Pi 扩展执行失败，请在主机检查扩展状态。",
            )),
            // agent_end 后仍可能自动重试或压缩，只有 agent_settled 才能发送队列中的下一条。
            "agent_settled" if !self.compacting => self.finish(out, frame["aborted"] == true),
            _ if self.pending.is_some() => {
                if !self.persisted
                    && frame["type"] == "message_end"
                    && matches!(str_at(&frame["message"], "role"), "user" | "assistant")
                {
                    self.persisted = true;
                    out.emit(Event::Ready(
                        self.native.clone().context("Pi 缺少原生会话 ID")?,
                    ));
                }
                self.stream.event(&frame, out);
            }
            _ => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
