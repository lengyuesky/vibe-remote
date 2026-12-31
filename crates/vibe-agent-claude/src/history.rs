use super::messages;
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{
    fs::{File, read_dir},
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
    time::{Duration, UNIX_EPOCH},
};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use tokio::{process::Command, time::timeout};
use uuid::Uuid;
use vibe_agent_api::{History, Message, array, clipped, str_at};

fn root() -> Option<PathBuf> {
    let base = std::env::var_os("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .or_else(|| dirs::home_dir().map(|p| p.join(".claude")))?;
    Some(base.join("projects"))
}

fn slug(dir: &Path) -> String {
    dir.to_string_lossy()
        .chars()
        .take(180)
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

fn inspect(path: PathBuf) -> Option<History> {
    let sid = path.file_stem()?.to_str()?.to_owned();
    Uuid::parse_str(&sid).ok()?;
    let file = File::open(&path).ok()?;
    let updated_at = file
        .metadata()
        .ok()?
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_millis() as u64;
    let mut title = String::new();
    // 只检查会话元数据和首条用户输入。不要将认证、系统提示或附件记录转成聊天正文。
    for line in BufReader::new(file.take(1024 * 1024))
        .lines()
        .map_while(Result::ok)
    {
        let Ok(record) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if record["type"] == "custom-title" {
            title = str_at(&record, "customTitle").into();
        }
        if record["type"] == "user" && record["isMeta"] != true && record["sessionId"] == sid {
            let cwd = record["cwd"].as_str()?.to_owned();
            if title.is_empty() {
                title = messages(&record)
                    .first()
                    .map(|m| m.text.clone())
                    .unwrap_or_else(|| "Claude Code".into());
            }
            return Some(History {
                agent: "claude".into(),
                native_id: sid,
                title: clipped(&title, 180),
                cwd,
                updated_at,
                active: false,
                attachable: false,
                session_id: None,
                file: Some(path),
                attach_id: None,
            });
        }
    }
    None
}

fn files(roots: &[PathBuf], lookup: Option<&str>) -> Vec<History> {
    let Some(projects) = root() else {
        return vec![];
    };
    let prefixes = roots
        .iter()
        .map(|p| slug(p).to_ascii_lowercase())
        .collect::<Vec<_>>();
    let mut entries = vec![];
    let Ok(dirs) = read_dir(projects) else {
        return entries;
    };
    for dir in dirs.flatten() {
        if !dir.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let name = dir.file_name().to_string_lossy().to_ascii_lowercase();
        if !prefixes.iter().any(|prefix| name.starts_with(prefix)) {
            continue;
        }
        let Ok(paths) = read_dir(dir.path()) else {
            continue;
        };
        for file in paths.flatten() {
            if lookup.is_none_or(|sid| file.path().file_stem().is_some_and(|name| name == sid))
                && file.file_type().is_ok_and(|t| t.is_file())
                && file.path().extension().is_some_and(|s| s == "jsonl")
                && let Some(entry) = inspect(file.path())
            {
                entries.push(entry);
            }
        }
    }
    entries
}

pub async fn active(program: &str, cwd: Option<&str>) -> Result<Value> {
    let mut command = Command::new(program);
    command.args(["agents", "--json"]).kill_on_drop(true);
    if let Some(cwd) = cwd {
        command.args(["--cwd", cwd]);
    }
    let result = timeout(Duration::from_secs(6), command.output()).await??;
    ensure!(result.status.success(), "当前 Claude Code 无法核实活动会话");
    let sessions: Value = serde_json::from_slice(&result.stdout)?;
    ensure!(
        sessions.is_array(),
        "当前 Claude Code 返回了未知的活动会话格式"
    );
    Ok(sessions)
}

pub fn state(sessions: &Value, id: &str) -> Option<Option<String>> {
    let session = array(sessions)
        .iter()
        .find(|s| s["sessionId"] == id || s["session_id"] == id)?;
    let attach = session["kind"] == "background";
    let attach_id = session["id"].as_str().unwrap_or(id);
    Some(
        (attach && !attach_id.starts_with('-') && !attach_id.is_empty())
            .then(|| attach_id.to_owned()),
    )
}

pub async fn list(
    program: String,
    roots: Vec<PathBuf>,
    lookup: Option<String>,
) -> Result<Vec<History>> {
    // 单项目查询也限定原生命令的范围，避免枚举无关工作区的进程。
    let scope = match roots.as_slice() {
        [root] => root.to_str().map(str::to_owned),
        _ => None,
    };
    let (entries, sessions) = tokio::join!(
        tokio::task::spawn_blocking(move || files(&roots, lookup.as_deref())),
        active(&program, scope.as_deref())
    );
    let mut entries = entries?;
    for entry in &mut entries {
        match &sessions {
            Ok(sessions) => {
                if let Some(attach) = state(sessions, &entry.native_id) {
                    entry.active = true;
                    entry.attachable = attach.is_some();
                    entry.attach_id = attach;
                }
            }
            Err(_) => entry.active = true,
        }
    }
    Ok(entries)
}

pub fn read(entry: &History) -> Result<Vec<Message>> {
    let file = entry.file.as_ref().context("缺少原生会话路径")?;
    let projects = root().context("找不到原生会话目录")?.canonicalize()?;
    ensure!(
        file.canonicalize()?.starts_with(projects) && !file.is_symlink(),
        "历史路径已变化"
    );
    let mut rows = std::collections::VecDeque::new();
    let mut bytes = 0;
    for line in BufReader::new(File::open(file)?).lines() {
        let Ok(frame) = serde_json::from_str::<Value>(&line?) else {
            continue;
        };
        if frame["sessionId"] != entry.native_id
            || frame["cwd"] != entry.cwd
            || frame["isSidechain"] == true
        {
            continue;
        }
        let timestamp = frame["timestamp"]
            .as_str()
            .and_then(|value| OffsetDateTime::parse(value, &Rfc3339).ok())
            .and_then(|time| u64::try_from(time.unix_timestamp_nanos() / 1_000_000).ok());
        for mut message in messages(&frame) {
            message.created_at = timestamp.unwrap_or(entry.updated_at);
            bytes += message.text.len() + 200;
            rows.push_back(message);
            while bytes > 1024 * 1024 {
                if let Some(old) = rows.pop_front() {
                    bytes -= old.text.len() + 200;
                }
            }
        }
    }
    Ok(rows.into())
}
