use super::{
    Context, Session, options, required,
    runtime::{Process, dimensions, validate_attachments},
};
use anyhow::{Context as _, Result, bail, ensure};
use serde_json::Value;
use vibe_agent_api::{Action, Answer, Input, Message, clipped, id, str_at};

impl Session {
    pub fn terminal(&mut self, method: &str, params: &Value) -> Result<()> {
        let Some(Process::Terminal(term)) = &mut self.process else {
            bail!("终端已结束");
        };
        match method {
            "terminal.input" => term.input(required(params, "data")?),
            "terminal.resize" => {
                let (rows, cols) = dimensions(params)?;
                term.resize(rows, cols)
            }
            _ => bail!("未知的终端操作"),
        }
    }
    pub fn command(&mut self, ctx: &Context, method: &str, p: &Value, room: bool) -> Result<()> {
        match method {
            "session.send" => self.send(ctx, p, room)?,
            "session.stop" => {
                ensure!(self.running(), "没有正在运行的任务");
                if let Some(Process::Terminal(term)) = &self.process {
                    term.input("\x03")?;
                } else {
                    self.dispatch(Action::Interrupt)?;
                }
            }
            "session.end" => {
                if let Some(Process::Terminal(term)) = &mut self.process {
                    term.stop()?;
                    term.pid = None;
                }
                self.release();
                self.epoch += 1;
                self.status = if self.queue.is_empty() {
                    "ended"
                } else {
                    "interrupted"
                }
                .into();
            }
            "session.answer" => self.answer(ctx, p)?,
            "session.queue" => {
                let key = required(p, "queueId")?;
                let index = self
                    .queue
                    .iter()
                    .position(|input| input.id == key)
                    .context("消息已经发出或移除")?;
                if p["remove"] == true {
                    self.queue.remove(index);
                } else {
                    let text = required(p, "text")?.trim();
                    ensure!(
                        !text.is_empty() && text.len() <= 96 * 1024,
                        "消息为空或过长"
                    );
                    self.queue[index].text = text.into();
                }
            }
            "session.mode" => {
                ensure!(
                    self.background.is_empty() && !self.running() && self.queue.is_empty(),
                    "请先结束当前任务、后台任务和消息队列"
                );
                ensure!(
                    required(p, "mode")? == "terminal"
                        && self.mode == "chat"
                        && ctx.supports(&self.agent, "terminal"),
                    "此会话无法切换到终端"
                );
                ensure!(room, "已达最大并行任务数");
                dimensions(p)?;
                self.release();
                if let Err(error) = self.start_terminal(ctx, p, None) {
                    self.publish(ctx)?;
                    return Err(error);
                }
                self.epoch += 1;
            }
            "session.update" => {
                if p["options"].is_object() {
                    ensure!(
                        !self.running() && self.background.is_empty(),
                        "请先结束当前任务和后台任务"
                    );
                    self.options = options(p, &self.agent)?;
                    self.release();
                }
                if let Some(title) = p["title"].as_str().filter(|s| !s.trim().is_empty()) {
                    self.title = clipped(title.trim(), 220);
                }
                if let Some(pinned) = p["pinned"].as_bool() {
                    self.pinned = pinned;
                }
                if let Some(archived) = p["archived"].as_bool() {
                    self.archived = archived;
                }
            }
            "session.compact" | "session.rollback" => {
                ensure!(
                    room && !self.running()
                        && self.background.is_empty()
                        && self.native_id.is_some(),
                    "原生会话尚未空闲或并发数已满"
                );
                ensure!(
                    ctx.supports(&self.agent, &method[8..]),
                    "当前版本未支持此能力"
                );
                let action = if method == "session.compact" {
                    Action::Compact
                } else {
                    let count = p["turns"]
                        .as_u64()
                        .filter(|n| (1..=100).contains(n))
                        .context("回退轮数应为 1 至 100")?;
                    Action::Revert(count as usize)
                };
                if self.process.is_none() {
                    self.start_chat(ctx, Some(action), None)?;
                } else {
                    self.dispatch(action)?;
                }
                self.status = "running".into();
            }
            _ => bail!("未知的会话操作"),
        }
        Ok(())
    }
    fn answer(&mut self, ctx: &Context, p: &Value) -> Result<()> {
        let key = required(p, "approvalId")?;
        let position = self
            .approvals
            .iter()
            .position(|a| a.id == key)
            .context("该请求已过期或已由其他设备处理")?;
        let approval = &self.approvals[position];
        let allow = p["allow"].as_bool().context("需要明确的审批结果")?;
        if allow {
            ctx.workspace.trusted_dir(&self.cwd)?;
        }
        let mut reply = Answer {
            allow,
            request: approval.request.clone(),
            ..Default::default()
        };
        if allow {
            for question in &approval.questions {
                let values: Vec<String> =
                    serde_json::from_value(p["answers"][&question.id].clone())
                        .context("请完整回答问题")?;
                ensure!(
                    !values.is_empty()
                        && (question.multi || values.len() == 1)
                        && values.iter().all(|s| !s.trim().is_empty()),
                    "请核对问题答案"
                );
                reply.answers.insert(question.id.clone(), values);
            }
        }
        let had_questions = !approval.questions.is_empty();
        self.dispatch(Action::Answer(reply))?;
        self.approvals.remove(position);
        self.set_status();
        self.message(
            ctx,
            Message::new(
                "system",
                if !allow {
                    "已拒绝此次操作"
                } else if had_questions {
                    "已提交回答"
                } else {
                    "已批准此次操作"
                },
            ),
        )
    }
    fn send(&mut self, ctx: &Context, p: &Value, room: bool) -> Result<()> {
        ensure!(
            self.mode == "chat" && ctx.supports(&self.agent, "chat"),
            "当前会话不支持结构化聊天"
        );
        ctx.workspace.trusted_dir(&self.cwd)?;
        let text = str_at(p, "text").trim().to_owned();
        let attachments = if p["attachments"].is_null() {
            vec![]
        } else {
            serde_json::from_value(p["attachments"].clone())?
        };
        ensure!(
            (!text.is_empty() || !attachments.is_empty()) && text.len() <= 96 * 1024,
            "消息为空或过长"
        );
        let mut input = Input {
            id: id(),
            text,
            attachments,
        };
        validate_attachments(ctx, &mut input)?;
        let mode = str_at(p, "mode");
        ensure!(
            matches!(mode, "" | "steer" | "queue" | "interrupt"),
            "未知的发送方式"
        );
        if self.running() {
            let steer = matches!(mode, "" | "steer")
                && ctx.supports(&self.agent, "steer")
                && self.approvals.is_empty();
            if steer {
                self.dispatch(Action::Steer(input))?;
            } else {
                ensure!(self.queue.len() < 32, "等待发送的消息过多");
                if mode == "interrupt" {
                    self.dispatch(Action::Interrupt)?;
                    self.queue.insert(0, input);
                } else {
                    self.queue.push(input);
                }
            }
            return Ok(());
        }
        ensure!(room, "已达最大并行任务数");
        if self.status == "interrupted" && !self.queue.is_empty() {
            bail!("请先核对并清理中断前的发送队列");
        }
        if self.process.is_none() {
            self.start_chat(ctx, Some(Action::Send(input.clone())), None)?;
        } else {
            self.dispatch(Action::Send(input.clone()))?;
        }
        if self.title == "新会话" && !input.text.is_empty() {
            self.title = clipped(input.text.lines().next().unwrap_or_default(), 120);
        }
        self.user_message(ctx, &input)?;
        self.status = "running".into();
        self.unread = false;
        Ok(())
    }
}
