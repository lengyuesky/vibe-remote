//! 只读索引 Pi 原生 JSONL。目录编码有碰撞，文件名也不一定包含会话 ID，
//! 因而发现、打开和续聊都以文件头的完整 ID 和工作目录为准。
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::Value;
use std::{
    collections::HashMap,
    env,
    fs::{self, File},
    io::{BufRead, BufReader, Read, Seek, SeekFrom},
    path::{Component, Path, PathBuf},
    time::UNIX_EPOCH,
};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use vibe_agent_api::{History, Message, array, clipped, str_at};

const MIB: usize = 1024 * 1024;

// Pi 的 --session-id 也允许自定义名称。查找时仍须匹配完整的 ID 和目录。
pub fn valid_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    bytes.len() <= 256
        && bytes.first().is_some_and(u8::is_ascii_alphanumeric)
        && bytes.last().is_some_and(u8::is_ascii_alphanumeric)
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

struct Storage {
    root: PathBuf,
    grouped: bool,
}

fn expand(path: PathBuf, cwd: Option<&Path>) -> Option<PathBuf> {
    if let Ok(suffix) = path.strip_prefix("~") {
        Some(dirs::home_dir()?.join(suffix))
    } else if path.is_absolute() {
        Some(path)
    } else {
        Some(cwd?.join(path))
    }
}

fn session_dir(dir: &Path) -> Option<PathBuf> {
    #[derive(Deserialize)]
    struct Settings {
        #[serde(rename = "sessionDir")]
        dir: PathBuf,
    }
    let path = dir.join("settings.json");
    if !path.symlink_metadata().ok()?.is_file() {
        return None;
    }
    let file = File::open(path).ok()?;
    let settings: Settings = serde_json::from_reader(file.take(MIB as u64)).ok()?;
    Some(settings.dir)
}

fn slug(cwd: &Path) -> String {
    let path = cwd.to_string_lossy();
    let path = path.strip_prefix(['/', '\\']).unwrap_or(&path);
    format!("--{}--", path.replace(['/', '\\', ':'], "-"))
}

impl Storage {
    // 只有已信任项目才会传入 cwd，避免未信任仓库通过设置指定搜索位置。
    fn configured(cwd: Option<&Path>) -> Option<Self> {
        let var = |key| {
            env::var_os(key)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        let agent = match var("PI_CODING_AGENT_DIR") {
            Some(dir) => expand(dir, cwd)?,
            None => dirs::home_dir()?.join(".pi/agent"),
        };
        let custom = var("PI_CODING_AGENT_SESSION_DIR")
            .or_else(|| cwd.and_then(|dir| session_dir(&dir.join(".pi"))))
            .or_else(|| session_dir(&agent))
            // 项目可以用空值覆盖全局 sessionDir，恢复按项目分组的默认位置。
            .filter(|dir| !dir.as_os_str().is_empty());
        Some(match custom {
            Some(dir) => Self {
                root: expand(dir, cwd)?,
                grouped: false,
            },
            None => Self {
                root: agent.join("sessions"),
                grouped: true,
            },
        })
    }

    fn directory(&self, cwd: &Path) -> PathBuf {
        if self.grouped {
            self.root.join(slug(cwd))
        } else {
            self.root.clone()
        }
    }

    fn directories(&self, roots: &[PathBuf], project: Option<&Path>) -> Vec<PathBuf> {
        if let Some(cwd) = project {
            return vec![self.directory(cwd)];
        }
        if !self.grouped {
            return vec![self.root.clone()];
        }
        let prefixes: Vec<_> = roots
            .iter()
            .map(|root| {
                let mut prefix = slug(root);
                prefix.truncate(prefix.len() - 2);
                prefix
            })
            .collect();
        let Ok(dirs) = fs::read_dir(&self.root) else {
            return vec![];
        };
        dirs.flatten()
            .filter(|dir| dir.file_type().is_ok_and(|ty| ty.is_dir()))
            .filter(|dir| {
                prefixes
                    .iter()
                    .any(|p| dir.file_name().to_string_lossy().starts_with(p))
            })
            .map(|dir| dir.path())
            .collect()
    }

    fn entries(&self, dir: &Path) -> impl Iterator<Item = (History, BufReader<File>)> {
        let files = dir
            .symlink_metadata()
            .ok()
            .filter(|m| m.is_dir())
            .and_then(|_| fs::read_dir(dir).ok());
        files
            .into_iter()
            .flatten()
            .flatten()
            .filter(|item| item.path().extension().is_some_and(|ext| ext == "jsonl"))
            .filter_map(|item| header(item.path()).ok())
            .filter(|(row, _)| {
                !self.grouped
                    || dir
                        .file_name()
                        .is_some_and(|s| s == slug(Path::new(&row.cwd)).as_str())
            })
    }

    fn list(
        &self,
        roots: &[PathBuf],
        project: Option<&Path>,
        lookup: Option<&str>,
    ) -> Vec<History> {
        // Pi 允许不同项目复用自定义 ID。仅同一项目的重复副本无法唯一定位。
        let mut found = HashMap::new();
        for dir in self.directories(roots, project) {
            for (mut row, file) in self.entries(&dir) {
                if lookup.is_some_and(|id| id != row.native_id)
                    || project.is_some_and(|cwd| Path::new(&row.cwd) != cwd)
                    || !roots
                        .iter()
                        .any(|root| Path::new(&row.cwd).starts_with(root))
                {
                    continue;
                }
                row.title = title(file);
                found
                    .entry((row.cwd.clone(), row.native_id.clone()))
                    .and_modify(|v| *v = None)
                    .or_insert(Some(row));
            }
        }
        found.into_values().flatten().collect()
    }

    fn find(&self, cwd: &Path, id: &str) -> Result<PathBuf> {
        let dir = self.directory(cwd);
        let mut matches = self
            .entries(&dir)
            .filter(|(row, _)| row.native_id == id && Path::new(&row.cwd) == cwd)
            .filter_map(|(row, _)| row.file);
        let file = matches
            .next()
            .context("未找到该项目中的 Pi 原生会话，请检查首轮对话是否已保存")?;
        ensure!(
            matches.next().is_none(),
            "Pi 原生会话有多个同名副本，无法确认续聊位置"
        );
        Ok(file)
    }
}

pub async fn list(
    roots: Vec<PathBuf>,
    project: Option<PathBuf>,
    lookup: Option<String>,
) -> Result<Vec<History>> {
    Ok(tokio::task::spawn_blocking(move || {
        Storage::configured(project.as_deref())
            .map(|storage| storage.list(&roots, project.as_deref(), lookup.as_deref()))
            .unwrap_or_default()
    })
    .await?)
}

/// 返回经核对的绝对路径供 --session 使用，禁止回退到前缀匹配或全局搜索。
pub fn session_file(cwd: &Path, id: &str) -> Result<PathBuf> {
    ensure!(cwd.is_absolute() && valid_id(id), "Pi 会话标识无效");
    Storage::configured(Some(cwd))
        .context("找不到 Pi 原生会话目录")?
        .find(cwd, id)
}

fn header(path: PathBuf) -> Result<(History, BufReader<File>)> {
    ensure!(path.symlink_metadata()?.is_file(), "Pi 历史路径已变化");
    let mut reader = BufReader::new(File::open(&path)?);
    let updated_at = reader
        .get_ref()
        .metadata()?
        .modified()?
        .duration_since(UNIX_EPOCH)?
        .as_millis() as u64;
    let mut bytes = Vec::new();
    (&mut reader)
        .take(MIB as u64)
        .read_until(b'\n', &mut bytes)?;
    let header: Value = serde_json::from_slice(&bytes)?;
    let id = str_at(&header, "id");
    let cwd = Path::new(str_at(&header, "cwd"));
    ensure!(
        header["type"] == "session"
            && matches!(header["version"].as_u64(), Some(2 | 3))
            && valid_id(id)
            && cwd.is_absolute()
            && !cwd.components().any(|part| part == Component::ParentDir),
        "无效的 Pi 原生会话"
    );
    Ok((
        History {
            agent: "pi".into(),
            native_id: id.into(),
            title: String::new(),
            cwd: str_at(&header, "cwd").into(),
            updated_at,
            active: false,
            attachable: false,
            session_id: None,
            file: Some(path),
            attach_id: None,
        },
        reader,
    ))
}

fn title(reader: BufReader<File>) -> String {
    let mut first = None;
    let mut name = None;
    for line in reader.take(MIB as u64).lines().map_while(Result::ok) {
        let Ok(entry) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if entry["type"] == "session_info" {
            let text = str_at(&entry, "name").trim();
            name = (!text.is_empty()).then(|| clipped(text, 180));
        } else if first.is_none()
            && entry["type"] == "message"
            && entry["message"]["role"] == "user"
        {
            first = visible(&entry).map(|msg| clipped(&msg.text, 180));
        }
    }
    name.or(first).unwrap_or_else(|| "Pi".into())
}

// 仅保留可见的聊天内容。系统提示、扩展私有状态、签名、图片数据和工具元数据都留在主机。
fn visible(entry: &Value) -> Option<Message> {
    let msg = &entry["message"];
    let role = match str_at(msg, "role") {
        "user" => "user",
        "assistant" => "assistant",
        "toolResult" => "tool",
        _ => return None,
    };
    let text = content_text(&msg["content"]);
    if text.is_empty() {
        return None;
    }
    let mut message = Message::new(role, &text).identified(str_at(entry, "id"));
    if role == "tool" {
        let status = if msg["isError"] == true {
            "工具失败"
        } else {
            "工具结果"
        };
        message = message.title(&format!("{status} · {}", str_at(msg, "toolName")));
    }
    if let Some(timestamp) = msg["timestamp"].as_u64().or_else(|| {
        let iso = OffsetDateTime::parse(str_at(entry, "timestamp"), &Rfc3339).ok()?;
        u64::try_from(iso.unix_timestamp_nanos() / 1_000_000).ok()
    }) {
        message.created_at = timestamp;
    }
    Some(message)
}

pub(super) fn content_text(content: &Value) -> String {
    match content.as_str() {
        Some(text) => text.to_owned(),
        None => array(content)
            .iter()
            .filter_map(|block| match str_at(block, "type") {
                "text" => block["text"].as_str(),
                "image" => Some("[图片]"),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n"),
    }
}

pub fn read(cwd: &Path, id: &str, path: PathBuf) -> Result<Vec<Message>> {
    ensure!(
        path.parent()
            .context("缺少 Pi 会话目录")?
            .symlink_metadata()?
            .is_dir(),
        "Pi 历史路径已变化"
    );
    let (row, mut reader) = header(path)?;
    ensure!(
        row.native_id == id && Path::new(&row.cwd) == cwd,
        "Pi 历史归属已变化"
    );

    // Pi 打开文件时以最后一条记录为叶子。先只索引父指针和偏移量，再沿当前
    // 分支逆序读取最近的正文，避免把其它分支、全部工具输出或图片常驻内存。
    #[derive(Deserialize)]
    struct Node {
        id: String,
        #[serde(rename = "parentId")]
        parent: Option<String>,
        #[serde(rename = "type")]
        kind: String,
    }
    let mut nodes = HashMap::new();
    let mut leaf = None;
    let mut offset = reader.stream_position()?;
    let mut bytes = Vec::new();
    let limit = (32 * MIB) as u64;
    loop {
        bytes.clear();
        let len = (&mut reader)
            .take(limit + 1)
            .read_until(b'\n', &mut bytes)? as u64;
        if len == 0 {
            break;
        }
        ensure!(len <= limit, "Pi 原生历史单条记录过大");
        if bytes.iter().all(u8::is_ascii_whitespace) {
            offset += len;
            continue;
        }
        let node =
            serde_json::from_slice::<Node>(&bytes).context("Pi 历史记录不完整，请稍后重试")?;
        let position = (node.kind == "message").then_some(offset);
        leaf = Some(node.id.clone());
        ensure!(
            nodes.insert(node.id, (node.parent, position)).is_none(),
            "Pi 原生历史包含重复记录"
        );
        offset += len;
    }
    let mut messages: Vec<Message> = Vec::new();
    let mut pending_tools: Vec<usize> = Vec::new();
    let mut size = 0;
    while let Some(key) = leaf {
        let (parent, position) = nodes.remove(&key).context("Pi 原生历史分支不完整")?;
        leaf = parent;
        let Some(position) = position else { continue };
        reader.seek(SeekFrom::Start(position))?;
        bytes.clear();
        (&mut reader).take(limit).read_until(b'\n', &mut bytes)?;
        let frame: Value = serde_json::from_slice(&bytes)?;
        ensure!(
            frame["id"] == key && frame["type"] == "message",
            "Pi 原生历史已变化"
        );
        let role = str_at(&frame["message"], "role");
        if role == "assistant" {
            for idx in pending_tools.drain(..) {
                messages[idx].assistant_turn = Some(key.clone());
            }
        } else if role != "toolResult" {
            pending_tools.clear();
        }
        if let Some(mut message) = visible(&frame) {
            if role == "assistant" {
                message.assistant_turn = Some(key);
            }
            size += message.text.len() + 200;
            if size > MIB || messages.len() >= 1024 {
                break;
            }
            if role == "toolResult" {
                pending_tools.push(messages.len());
            }
            messages.push(message);
        }
    }
    messages.reverse();
    Ok(messages)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn write(path: &Path, cwd: &Path, id: &str, rows: &[Value]) -> Result<()> {
        let head = json!({"type":"session","version":3,"id":id,"cwd":cwd});
        let mut data = format!("{head}\n");
        for row in rows {
            data.push_str(&format!("{row}\n"));
        }
        fs::write(path, data)?;
        Ok(())
    }

    #[test]
    fn active_branch_only_and_no_private_payloads() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let id = vibe_agent_api::id();
        let cwd = dir.path();
        let storage = Storage {
            root: cwd.join("sessions"),
            grouped: true,
        };
        let folder = storage.root.join(slug(cwd));
        fs::create_dir_all(&folder)?;
        let path = folder.join("session.jsonl");
        write(
            &path,
            cwd,
            &id,
            &[
                json!({"type":"message","id":"sys","parentId":null,"message":{"role":"system","content":"private","sections":{"prompt":"private"}}}),
                json!({"type":"message","id":"a","parentId":"sys","message":{"role":"user","timestamp":42,"content":[{"type":"text","text":"你好"},{"type":"image","data":"private"}]}}),
                json!({"type":"message","id":"b","parentId":"a","message":{"role":"assistant","content":[{"type":"text","text":"private branch"}]}}),
                json!({"type":"custom","id":"c","parentId":"a","data":"private"}),
                json!({"type":"message","id":"d","parentId":"c","message":{"role":"toolResult","toolName":"read","content":[{"type":"text","text":"结果"}],"details":{"debug":"private"}}}),
                json!({"type":"message","id":"e","parentId":"d","timestamp":"2024-01-01T00:00:00Z","message":{"role":"assistant","content":[{"type":"thinking","thinking":"private"},{"type":"text","text":"完成","textSignature":"private"}]}}),
                json!({"type":"session_info","id":"f","parentId":"e","name":"示例"}),
            ],
        )?;
        let before = fs::read(&path)?;
        let rows = storage.list(&[cwd.to_owned()], None, Some(&id));
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].title, "示例");
        assert!(serde_json::to_value(&rows[0])?.get("file").is_none());
        let file = storage.find(cwd, &id)?;
        assert_eq!(file, path);
        let messages = read(cwd, &id, file)?;
        assert_eq!(messages.len(), 3);
        assert_eq!(messages[0].text, "你好\n[图片]");
        assert_eq!(messages[0].created_at, 42);
        assert_eq!(messages[1].role, "tool");
        assert_eq!(messages[1].text, "结果");
        assert_eq!(messages[2].text, "完成");
        assert_eq!(messages[2].created_at, 1704067200000);
        assert!(!serde_json::to_string(&messages)?.contains("private"));
        assert_eq!(fs::read(&path)?, before);
        Ok(())
    }

    #[test]
    fn reject_cwd_collisions_copies_and_replaced_files() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let id = vibe_agent_api::id();
        let cwd = dir.path().join("a/b");
        let other = dir.path().join("a-b");
        assert_eq!(slug(&cwd), slug(&other));
        let storage = Storage {
            root: dir.path().join("sessions"),
            grouped: false,
        };
        fs::create_dir_all(&storage.root)?;
        let path = storage.root.join("session.jsonl");
        write(
            &path,
            &cwd,
            &id,
            &[
                json!({"type":"message","id":"a","parentId":null,"message":{"role":"user","content":"首条消息"}}),
            ],
        )?;
        assert_eq!(
            storage.list(std::slice::from_ref(&cwd), None, None)[0].title,
            "首条消息"
        );
        assert!(
            storage
                .list(std::slice::from_ref(&other), None, None)
                .is_empty()
        );
        assert!(storage.find(&other, &id).is_err());
        assert!(storage.find(&cwd, &id[..8]).is_err());
        #[cfg(unix)]
        {
            let link = storage.root.join("symlink.jsonl");
            std::os::unix::fs::symlink(&path, &link)?;
            assert!(read(&cwd, &id, link).is_err());
            assert_eq!(storage.find(&cwd, &id)?, path);
        }
        fs::copy(&path, storage.root.join("copy.jsonl"))?;
        assert!(storage.find(&cwd, &id).is_err());
        assert!(
            storage
                .list(std::slice::from_ref(&cwd), None, None)
                .is_empty()
        );
        write(&path, &other, &id, &[])?;
        assert!(read(&cwd, &id, path).is_err());
        Ok(())
    }

    #[test]
    fn project_lookup_allows_reused_ids_in_nested_projects() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let cwd = dir.path().join("project");
        let child = cwd.join("nested");
        let id = "daily.build-1";
        for grouped in [true, false] {
            let storage = Storage {
                root: dir.path().join(if grouped { "sessions" } else { "custom" }),
                grouped,
            };
            for (folder, name) in [(&cwd, "parent"), (&child, "child")] {
                let target = storage.directory(folder);
                fs::create_dir_all(&target)?;
                write(
                    &target.join(format!("{name}.jsonl")),
                    folder,
                    id,
                    &[
                        json!({"type":"message","id":"a","parentId":null,"message":{"role":"user","content":name}}),
                    ],
                )?;
            }
            let roots = std::slice::from_ref(&cwd);
            assert_eq!(storage.list(roots, None, None).len(), 2);
            for (folder, name) in [(&cwd, "parent"), (&child, "child")] {
                let entries = storage.list(roots, Some(folder), Some(id));
                assert_eq!(entries.len(), 1);
                assert_eq!(entries[0].title, name);
                assert_eq!(entries[0].file.as_ref(), Some(&storage.find(folder, id)?));
            }
        }
        Ok(())
    }

    #[test]
    fn bound_recent_history_and_reject_broken_branches() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let id = vibe_agent_api::id();
        let path = dir.path().join("test.jsonl");
        let cwd = dir.path();
        let rows = (0_u32..15).map(|n| json!({
            "type":"message","id":n.to_string(),"parentId":n.checked_sub(1).map(|p| p.to_string()),
            "message":{"role":"assistant","content":[{"type":"text","text":"x".repeat(96 * 1024)}]}
        })).collect::<Vec<_>>();
        write(&path, cwd, &id, &rows)?;
        let data = fs::read_to_string(&path)?.replace('\n', "\n \r\n");
        fs::write(&path, data)?;
        let messages = read(cwd, &id, path.clone())?;
        assert_eq!(messages.len(), 10);
        assert_eq!(messages[0].id, "5");
        assert_eq!(messages[9].id, "14");
        for parent in ["a", "missing"] {
            write(
                &path,
                cwd,
                &id,
                &[
                    json!({"type":"message","id":"a","parentId":parent,"message":{"role":"user","content":"丢失的分支"}}),
                ],
            )?;
            assert!(read(cwd, &id, path.clone()).is_err());
        }
        Ok(())
    }
}
