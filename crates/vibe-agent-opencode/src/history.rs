//! 只读检索 OpenCode 原生 SQLite。查看历史不在未信任的目录启动 CLI、插件或 MCP。
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;
use std::{
    env,
    path::{Path, PathBuf},
};
use vibe_agent_api::{History, Message, clipped, str_at};

pub fn valid_id(id: &str) -> bool {
    id.strip_prefix("ses_").is_some_and(|s| {
        !s.is_empty()
            && s.len() <= 128
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    })
}

fn database() -> Result<PathBuf> {
    let data = env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| env::home_dir().map(|dir| dir.join(".local/share")))
        .context("找不到 OpenCode 数据目录")?;
    let file = env::var_os("OPENCODE_DB")
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "opencode.db".into());
    Ok(data.join("opencode").join(file))
}

fn open(path: &Path) -> Result<Connection> {
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .context("未找到 OpenCode 原生数据库，请检查主机配置")?;
    db.pragma_update(None, "trusted_schema", false)?;
    Ok(db)
}

fn v2(db: &Connection) -> Result<bool> {
    Ok(db.table_exists(None, "session_v2")?)
}

fn entries(db: &Connection, roots: &[PathBuf], lookup: Option<&str>) -> Result<Vec<History>> {
    let (table, busy) = if v2(db)? {
        (
            "session_v2",
            "coalesce(time_busy,0) > coalesce(time_idle,0)",
        )
    } else {
        ("session", "0")
    };
    let mut stmt = db.prepare(&format!(
        "SELECT id,directory,title,time_updated,{busy} FROM {table}
        WHERE parent_id IS NULL AND time_archived IS NULL AND (?1 IS NULL OR id=?1)
        ORDER BY time_updated DESC"
    ))?;
    let mut rows = stmt.query([lookup])?;
    let mut result = vec![];
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        let cwd: String = row.get(1)?;
        if !valid_id(&id) || !roots.iter().any(|root| Path::new(&cwd).starts_with(root)) {
            continue;
        }
        let title: Option<String> = row.get(2)?;
        result.push(History {
            agent: "opencode".into(),
            native_id: id,
            cwd,
            title: clipped(title.as_deref().unwrap_or("OpenCode"), 220),
            updated_at: row.get(3)?,
            active: row.get(4)?,
            attachable: false,
            session_id: None,
            file: None,
            attach_id: None,
        });
        if result.len() == 2000 {
            break;
        }
    }
    Ok(result)
}

pub async fn list(roots: Vec<PathBuf>, lookup: Option<String>) -> Result<Vec<History>> {
    tokio::task::spawn_blocking(move || {
        let path = database()?;
        if !path.try_exists()? {
            return Ok(vec![]);
        }
        entries(&open(&path)?, &roots, lookup.as_deref())
    })
    .await?
}

fn verify(db: &Connection, cwd: &str, id: &str) -> Result<bool> {
    ensure!(valid_id(id), "无效的 OpenCode 会话 ID");
    let rows = entries(db, &[cwd.into()], Some(id))?;
    Ok(rows
        .iter()
        .find(|r| r.cwd == cwd && r.native_id == id)
        .context("未在原项目找到 OpenCode 会话，请确认原生记录和工作目录")?
        .active)
}

pub async fn active(cwd: String, id: String) -> Result<bool> {
    tokio::task::spawn_blocking(move || verify(&open(&database()?)?, &cwd, &id)).await?
}

// 2.x 把用户正文移到了 session_message；1.x 的所有内容都在 part 中。
const MESSAGES_V2: &str = "SELECT m.id,m.type,m.time_created,
    CASE WHEN m.type='user' THEN json_object('type','text','text',json_extract(m.data,'$.text')) ELSE p.data END
    FROM session_message m LEFT JOIN session_part p ON m.type='assistant' AND p.message_id=m.id AND p.session_id=m.session_id
    WHERE m.session_id=?1 AND m.type IN ('user','assistant')
    ORDER BY m.seq DESC,p.ordinal DESC LIMIT 4096";
const MESSAGES_V1: &str = "SELECT m.id,json_extract(m.data,'$.role'),m.time_created,p.data
    FROM message m JOIN part p ON p.message_id=m.id AND p.session_id=m.session_id
    JOIN session s ON m.session_id=s.id
    WHERE m.session_id=?1 AND (s.revert IS NULL OR m.id < json_extract(s.revert,'$.messageID'))
    ORDER BY m.time_created DESC,m.id DESC,p.id DESC LIMIT 4096";

fn part(role: &str, data: &Value) -> Option<Message> {
    if data["synthetic"] == true || data["ignored"] == true {
        return None;
    }
    match (role, str_at(data, "type")) {
        ("assistant" | "user", "text") => {
            let text = str_at(data, "text");
            if text.is_empty() && role == "assistant" {
                return None;
            }
            Some(Message::new(
                role,
                if text.is_empty() { "[附件]" } else { text },
            ))
        }
        ("assistant", "reasoning") => Some(Message::new("reasoning", data["text"].as_str()?)),
        ("assistant", "tool") => {
            let state = &data["state"];
            let name = data["name"]
                .as_str()
                .or(data["tool"].as_str())
                .unwrap_or("工具");
            let output = state["output"]
                .as_str()
                .or(state["content"].as_str())
                .or(state["error"].as_str())
                .or(state["error"]["message"].as_str())
                .map(str::to_owned)
                .or_else(|| {
                    state["content"].as_array().map(|items| {
                        items
                            .iter()
                            .filter_map(|item| {
                                item["text"]
                                    .as_str()
                                    .or_else(|| item["content"]["text"].as_str())
                            })
                            .collect::<Vec<_>>()
                            .join("\n")
                    })
                });
            let input = if state["input"].is_object() {
                state["input"].to_string()
            } else {
                String::new()
            };
            Some(
                Message::new("tool", &format!("{input}\n{}", output.unwrap_or_default()))
                    .title(name),
            )
        }
        _ => None,
    }
}

fn messages(db: &Connection, id: &str) -> Result<Vec<Message>> {
    let mut stmt = db.prepare(if v2(db)? { MESSAGES_V2 } else { MESSAGES_V1 })?;
    let mut rows = stmt.query([id])?;
    let mut result = Vec::new();
    let mut remaining = 1024 * 1024;
    while let Some(row) = rows.next()? {
        let Some(bytes) = row.get_ref(3)?.as_bytes_or_null()? else {
            continue;
        };
        if bytes.len() > 4 * 1024 * 1024 {
            continue;
        }
        let data: Value = serde_json::from_slice(bytes).context("OpenCode 历史消息格式异常")?;
        let role: String = row.get(1)?;
        let Some(mut msg) = part(&role, &data) else {
            continue;
        };
        if msg.text.len() > remaining {
            break;
        }
        remaining -= msg.text.len();
        msg.created_at = row.get(2)?;
        let message_id: String = row.get(0)?;
        if msg.role == "user" {
            msg.turn_id = Some(message_id);
        } else if role == "assistant" {
            msg.assistant_turn = Some(message_id);
        }
        result.push(msg);
    }
    result.reverse();
    let mut last = None;
    for msg in &mut result {
        if msg.role == "user" {
            if msg.turn_id == last {
                msg.supplement = true;
                msg.turn_id = None;
            } else {
                last = msg.turn_id.clone();
            }
        }
    }
    Ok(result)
}

pub async fn read(cwd: String, id: String) -> Result<(Vec<Message>, bool)> {
    tokio::task::spawn_blocking(move || {
        let mut db = open(&database()?)?;
        let tx = db.transaction()?;
        let busy = verify(&tx, &cwd, &id)?;
        Ok((messages(&tx, &id)?, busy))
    })
    .await?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_only_scope_identity_and_busy_state() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("history.db");
        let writer = Connection::open(&file)?;
        writer.execute_batch(r#"
            CREATE TABLE session_v2(id,directory,title,time_updated,time_busy,time_idle,parent_id,time_archived);
            INSERT INTO session_v2 VALUES
                ('ses_ok','/repo','chat',10,9,8,NULL,NULL),
                ('ses_other','/repo2','outside',20,NULL,NULL,NULL,NULL),
                ('ses_archived','/repo','archived',3,NULL,NULL,NULL,4),
                ('ses_child','/repo','child',5,NULL,NULL,'ses_ok',NULL),
                ('ses_../bad','/repo','invalid',5,NULL,NULL,NULL,NULL);
            CREATE TABLE session_message(id,session_id,type,seq,time_created,data);
            CREATE TABLE session_part(message_id,session_id,ordinal,data);
            INSERT INTO session_message VALUES ('m1','ses_ok','user',1,2,'{"text":"hello"}'),
                ('m2','ses_ok','assistant',2,3,'{}');
            INSERT INTO session_part VALUES
                ('m2','ses_other',0,'{"type":"text","text":"outside"}'),
                ('m2','ses_ok',0,'{"type":"reasoning","text":"step"}'),
                ('m2','ses_ok',1,'{"type":"text","text":"reply"}');
        "#)?;
        let db = open(&file)?;
        assert!(db.is_readonly(rusqlite::MAIN_DB)?);
        assert_eq!(entries(&db, &["/repo".into()], None)?.len(), 1);
        assert!(verify(&db, "/repo", "ses_ok")?);
        assert!(verify(&db, "/repo", "ses_other").is_err());
        assert!(verify(&db, "/", "ses_ok").is_err());
        writer.execute("UPDATE session_v2 SET time_idle=10 WHERE id='ses_ok'", [])?;
        assert!(!verify(&db, "/repo", "ses_ok")?);
        let history = messages(&db, "ses_ok")?;
        assert_eq!(
            history.iter().map(|m| m.text.as_str()).collect::<Vec<_>>(),
            ["hello", "step", "reply"]
        );
        Ok(())
    }

    #[test]
    fn legacy_history_ignores_synthetic_and_reverted_parts() -> Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch(r#"
            CREATE TABLE session(id,directory,title,time_updated,parent_id,time_archived,revert);
            CREATE TABLE message(id,session_id,data,time_created);
            CREATE TABLE part(id,session_id,message_id,data);
            INSERT INTO session VALUES ('ses_old','/repo','old',5,NULL,NULL,'{"messageID":"m2"}');
            INSERT INTO message VALUES ('m1','ses_old','{"role":"user"}',1),('m2','ses_old','{"role":"assistant"}',2);
            INSERT INTO part VALUES (1,'ses_old','m1','{"type":"text","text":"first"}'),
                (2,'ses_old','m1','{"type":"text","text":"synthetic","synthetic":true}'),
                (3,'ses_old','m1','{"type":"text","text":"second"}'),
                (4,'ses_old','m2','{"type":"text","text":"reverted"}');
        "#)?;
        assert!(!verify(&db, "/repo", "ses_old")?);
        let history = messages(&db, "ses_old")?;
        assert_eq!(history.len(), 2);
        assert_eq!(history[0].text, "first");
        assert_eq!(history[1].text, "second");
        assert!(history[1].supplement);
        Ok(())
    }
}
