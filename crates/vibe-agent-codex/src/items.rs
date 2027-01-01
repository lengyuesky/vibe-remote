use serde_json::Value;
use vibe_agent_api::{Message, array, str_at};

pub fn message(item: &Value) -> Option<Message> {
    let kind = str_at(item, "type");
    let contents = array(&item["content"]);
    let mut message = match kind {
        "userMessage" => {
            let text = contents
                .iter()
                .filter_map(|p| p["text"].as_str().or(p["path"].as_str()))
                .collect::<Vec<_>>()
                .join("\n");
            Message::new("user", &text)
        }
        "agentMessage" | "plan" => Message::new("assistant", str_at(item, "text")),
        "reasoning" => {
            let summary = array(&item["summary"])
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join("\n");
            Message::new("reasoning", &summary)
        }
        "commandExecution" => {
            let command = str_at(item, "command");
            let output = str_at(item, "aggregatedOutput");
            Message::new("tool", &format!("$ {command}\n{output}"))
                .title(&format!("终端 · {}", str_at(item, "status")))
        }
        "fileChange" => {
            let changes = super::review::patch(&item["changes"]);
            Message::new("tool", &changes).title("文件变更")
        }
        "mcpToolCall" | "dynamicToolCall" => {
            let content = if !item["error"].is_null() {
                &item["error"]
            } else if !item["result"].is_null() {
                &item["result"]
            } else {
                &item["arguments"]
            };
            Message::new("tool", &content.to_string()).title(&format!(
                "{} · {}",
                str_at(item, "server"),
                str_at(item, "tool")
            ))
        }
        "webSearch" => Message::new("tool", str_at(item, "query")).title("网络搜索"),
        "collabAgentToolCall" => Message::new("tool", &item["agentsStates"].to_string())
            .title(&format!("子任务 · {}", str_at(item, "tool"))),
        "contextCompaction" => Message::new("system", "上下文压缩"),
        _ => return None,
    };
    if matches!(kind, "fileChange" | "mcpToolCall" | "dynamicToolCall") {
        let status = match str_at(item, "status") {
            "failed" | "declined" => "工具失败",
            _ if !item["error"].is_null() => "工具失败",
            "inProgress" => "执行工具",
            _ => "",
        };
        if !status.is_empty()
            && let Some(name) = message.title.take()
        {
            message = message.title(&format!("{status} · {name}"));
        }
    }
    if message.text.is_empty() {
        return None;
    }
    if let Some(ms) = item["startedAtMs"].as_u64() {
        message.created_at = ms;
    }
    Some(message.identified(str_at(item, "id")))
}
