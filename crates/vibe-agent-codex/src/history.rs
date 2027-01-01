//! 原生历史仅读列表元数据，用户打开某条记录时才读取正文。
use super::items;
use anyhow::{Context, Result, bail, ensure};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::{process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Join, Lines, join},
    process::{Child, ChildStdin, ChildStdout, Command},
    time::timeout,
};
use tokio_tungstenite::{WebSocketStream, client_async, tungstenite::Message as Frame};
use vibe_agent_api::{History, Message, array, clipped, str_at};

fn app_server(program: &str) -> Command {
    let mut command = Command::new(program);
    command
        .arg("app-server")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    command
}

fn response(text: &str, id: &Value) -> Result<Option<Value>> {
    let mut value: Value = serde_json::from_str(text)?;
    if &value["id"] != id || !value["method"].is_null() {
        return Ok(None);
    }
    if !value["error"].is_null() {
        bail!("Codex 历史读取失败。{}", str_at(&value["error"], "message"));
    }
    Ok(Some(value["result"].take()))
}

pub(super) struct Reader {
    child: Child,
    output: Lines<BufReader<ChildStdout>>,
    version: String,
}
impl Reader {
    async fn spawn(program: &str) -> Result<Self> {
        Self::spawn_in(program, None).await
    }
    pub(super) async fn spawn_in(program: &str, cwd: Option<&std::path::Path>) -> Result<Self> {
        let version = super::version(program, cwd).await?;
        let mut command = app_server(program);
        if let Some(cwd) = cwd {
            command.current_dir(cwd);
        }
        let mut child = command.spawn()?;
        let output = BufReader::new(child.stdout.take().context("Codex 无输出管道")?).lines();
        let mut reader = Self {
            child,
            output,
            version,
        };
        reader
            .invoke(super::initialize(super::TUI_NAME, &reader.version))
            .await?;
        reader
            .write(json!({"method":"initialized","params":{}}))
            .await?;
        Ok(reader)
    }
    async fn write(&mut self, request: Value) -> Result<()> {
        let mut line = serde_json::to_vec(&request)?;
        line.push(b'\n');
        self.child
            .stdin
            .as_mut()
            .context("Codex 已退出")?
            .write_all(&line)
            .await?;
        Ok(())
    }
    async fn invoke(&mut self, request: Value) -> Result<Value> {
        let id = request["id"].clone();
        self.write(request).await?;
        timeout(Duration::from_secs(8), async {
            while let Some(line) = self.output.next_line().await? {
                if let Some(result) = response(&line, &id)? {
                    return Ok(result);
                }
            }
            bail!("Codex 读取历史时已退出")
        })
        .await
        .context("Codex 读取历史超时")?
    }
    pub(super) async fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        self.invoke(json!({"id":"lookup","method":method,"params":params}))
            .await
    }
}

fn entry(thread: &Value) -> Option<History> {
    if thread["ephemeral"] == true || thread["parentThreadId"].is_string() {
        return None;
    }
    let title = thread["name"]
        .as_str()
        .unwrap_or_else(|| str_at(thread, "preview"));
    Some(History {
        agent: "codex".into(),
        native_id: thread["id"].as_str()?.into(),
        title: clipped(title, 180),
        cwd: thread["cwd"].as_str()?.to_owned(),
        updated_at: thread["updatedAt"].as_u64()?.saturating_mul(1000),
        active: thread["status"]["type"] == "active",
        attachable: false,
        file: None,
        session_id: None,
        attach_id: None,
    })
}

pub async fn list(program: &str, cwd: Option<&str>, lookup: Option<&str>) -> Result<Vec<History>> {
    let mut reader = Reader::spawn(program).await?;
    let mut entries = vec![];
    let mut params = json!({
        "limit":100,
        "sortKey":"updated_at",
        "modelProviders":[],
        "sourceKinds":["cli","vscode","exec","appServer"],
        "cwd":cwd
    });
    if let Some(id) = lookup {
        params["includedThreadIds"] = json!([id]);
    }
    loop {
        let result = reader.call("thread/list", params.clone()).await?;
        entries.extend(array(&result["data"]).iter().filter_map(entry));
        let next = &result["nextCursor"];
        if !next.is_string() || *next == params["cursor"] || entries.len() >= 10000 {
            break;
        }
        params["cursor"] = next.clone();
    }
    Ok(entries)
}

async fn daemon_request(
    socket: &mut WebSocketStream<Join<ChildStdout, ChildStdin>>,
    request: Value,
) -> Result<Value> {
    socket.send(Frame::text(request.to_string())).await?;
    while let Some(frame) = socket.next().await {
        if let Frame::Text(text) = frame?
            && let Some(result) = response(&text, &request["id"])?
        {
            return Ok(result);
        }
    }
    bail!("Codex 守护进程连接已关闭")
}

async fn live_on_daemon(program: &str, id: &str, version: &str) -> bool {
    // 独立 stdio 进程看不到其他进程的活动状态。proxy 只转发控制套接字上的 WebSocket 字节。
    timeout(Duration::from_millis(800), async {
        let mut child = app_server(program).arg("proxy").spawn()?;
        let stream = join(
            child.stdout.take().context("Codex 无输出管道")?,
            child.stdin.take().context("Codex 无输入管道")?,
        );
        let (mut socket, _) = client_async("ws://localhost/", stream).await?;
        // 原生探测身份会让共享 daemon 跳过全局 originator 和 User-Agent 后缀的写入。
        let init = super::initialize("codex_app_server_daemon", version);
        daemon_request(&mut socket, init).await?;
        socket
            .send(Frame::text(r#"{"method":"initialized","params":{}}"#))
            .await?;
        let read = json!({"id":"lookup","method":"thread/read","params":{"threadId":id}});
        let result = daemon_request(&mut socket, read).await?;
        Ok::<bool, anyhow::Error>(result["thread"]["status"]["type"] == "active")
    })
    .await
    .is_ok_and(|result| result.unwrap_or(false))
}

async fn verify(reader: &mut Reader, id: &str, cwd: &str) -> Result<Value> {
    let thread = reader.call("thread/read", json!({"threadId":id})).await?["thread"].take();
    ensure!(
        thread["id"] == id && thread["cwd"] == cwd,
        "原生会话目录或标识已变化，刷新历史后重试"
    );
    Ok(thread)
}

pub async fn active(program: &str, id: &str, cwd: &str) -> Result<bool> {
    let mut reader = Reader::spawn(program).await?;
    let thread = verify(&mut reader, id, cwd).await?;
    if thread["status"]["type"] == "active" {
        return Ok(true);
    }
    let last = reader
        .call(
            "thread/turns/list",
            json!({"threadId":id,"limit":1,"sortDirection":"desc","itemsView":"notLoaded"}),
        )
        .await?;
    Ok(last["data"][0]["status"] == "inProgress"
        || live_on_daemon(program, id, &reader.version).await)
}

pub async fn read(program: &str, id: &str, cwd: &str) -> Result<(Vec<Message>, bool)> {
    let mut reader = Reader::spawn(program).await?;
    let thread = verify(&mut reader, id, cwd).await?;
    let mut active = thread["status"]["type"] == "active";
    let mut pages = vec![];
    let mut params = json!({"threadId":id,"sortDirection":"desc","itemsView":"full","limit":15});
    let mut total = 0;
    loop {
        let result = reader.call("thread/turns/list", params.clone()).await?;
        let data = array(&result["data"]);
        if pages.is_empty() && result["data"][0]["status"] == "inProgress" {
            active = true;
        }
        for turn in data {
            let mut seen_user = false;
            let messages = array(&turn["items"])
                .iter()
                .filter_map(|item| {
                    // 首条用户输入即使没有可显示的正文，也不能把轮内补充当成回退点。
                    let supplement = seen_user;
                    seen_user |= item["type"] == "userMessage";
                    let mut message = items::message(item)?;
                    if message.role == "user" {
                        message.supplement = supplement;
                        if !supplement {
                            message.turn_id = turn["id"]
                                .as_str()
                                .filter(|id| !id.is_empty())
                                .map(str::to_owned);
                        }
                    }
                    if item["startedAtMs"].is_null()
                        && let Some(started) = turn["startedAt"].as_u64()
                    {
                        message.created_at = started.saturating_mul(1000);
                    }
                    Some(message)
                })
                .collect::<Vec<_>>();
            total += messages.iter().map(|m| m.text.len() + 200).sum::<usize>();
            pages.push(messages);
        }
        let next = &result["nextCursor"];
        if total > 1024 * 1024 || !next.is_string() || params["cursor"] == *next {
            break;
        }
        params["cursor"] = next.clone();
    }
    Ok((
        pages.into_iter().rev().flatten().collect(),
        active || live_on_daemon(program, id, &reader.version).await,
    ))
}

pub async fn delete(program: &str, id: &str, cwd: &str) -> Result<()> {
    ensure!(!active(program, id, cwd).await?, "原生会话仍在运行");
    let mut reader = Reader::spawn(program).await?;
    verify(&mut reader, id, cwd).await?;
    reader.call("thread/delete", json!({"threadId":id})).await?;
    Ok(())
}
