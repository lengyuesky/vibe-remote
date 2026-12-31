//! 文件审批请求通常只包含 itemId。只合并同一线程、回合和工具调用的原生信息。
use serde_json::{Value, json};
use std::collections::HashMap;
use vibe_agent_api::{Approval, Event, Output, array, str_at};

const LIMIT: usize = 80 * 1024;

#[derive(PartialEq, Eq, Hash, Clone)]
struct Key {
    thread: String,
    turn: String,
    item: String,
}
impl Key {
    fn from(params: &Value) -> Option<Self> {
        let item = params["itemId"]
            .as_str()
            .or_else(|| params["item"]["id"].as_str())?;
        Some(Self {
            thread: params["threadId"].as_str()?.into(),
            turn: params["turnId"].as_str()?.into(),
            item: item.into(),
        })
    }
}

#[derive(Default)]
pub struct Reviews {
    items: HashMap<Key, Value>,
    pending: HashMap<String, Approval>,
}
impl Reviews {
    pub fn record(&mut self, params: &Value, item: &Value, out: &mut Output) {
        let Some(key) = Key::from(params) else {
            return;
        };
        if !matches!(str_at(item, "type"), "commandExecution" | "fileChange") {
            return;
        }
        let mut data = json!({"type":item["type"],"command":item["command"],"cwd":item["cwd"],"changes":item["changes"]});
        if data.to_string().len() > LIMIT {
            data = json!({"tooLarge":true});
        }
        self.items.insert(key.clone(), data.clone());
        // 某些版本在请求到达后才发送 patchUpdated，保留原始 request_id。
        self.pending.retain(|_, approval| {
            let params = &approval.request["params"];
            if Key::from(params).as_ref() != Some(&key) {
                return true;
            }
            let detail = details(&approval.request, Some(&data));
            if detail.len() > LIMIT || data["tooLarge"] == true {
                reject(&approval.request, out);
                out.emit(Event::Resolved(approval.request["id"].clone()));
                return false;
            }
            if detail != approval.detail {
                approval.detail = detail;
                out.emit(Event::Request(approval.clone()));
            }
            true
        });
    }
    pub fn remove(&mut self, params: &Value) {
        if let Some(key) = Key::from(params) {
            self.items.remove(&key);
        }
    }
    pub fn resolved(&mut self, id: &Value) {
        self.pending.remove(&id.to_string());
    }
    pub fn clear(&mut self) {
        self.items.clear();
        self.pending.clear();
    }
    pub fn enqueue(&mut self, mut approval: Approval, out: &mut Output) {
        let frame = &approval.request;
        let item = Key::from(&frame["params"]).and_then(|key| self.items.get(&key));
        approval.detail = details(frame, item);
        if approval.detail.len() > LIMIT || item.is_some_and(|data| data["tooLarge"] == true) {
            reject(frame, out);
            return;
        }
        if matches!(
            str_at(frame, "method"),
            "item/fileChange/requestApproval" | "item/commandExecution/requestApproval"
        ) {
            self.pending
                .insert(frame["id"].to_string(), approval.clone());
        }
        out.emit(Event::Request(approval));
    }
}
fn reject(frame: &Value, out: &mut Output) {
    out.send(json!({"id":frame["id"],"error":{"code":-32602,"message":"Request details too large for review"}}));
    out.message(vibe_agent_api::Message::new(
        "system",
        "审批详情超出可展示的范围，已拒绝该请求。",
    ));
}

pub fn patch(changes: &Value) -> String {
    array(changes)
        .iter()
        .map(|change| {
            let kind = &change["kind"];
            let action = match str_at(kind, "type") {
                "add" => "新建",
                "delete" => "删除",
                "update" => "修改",
                _ => "变更",
            };
            let mut path = format!("{action} {}", str_at(change, "path"));
            if let Some(target) = kind["move_path"].as_str().or(kind["movePath"].as_str()) {
                path.push_str(&format!(" → {target}"));
            }
            let diff = str_at(change, "diff");
            if diff.is_empty() {
                format!("{path}\nCodex 未提供差异内容")
            } else {
                format!("{path}\n{diff}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}
fn details(frame: &Value, item: Option<&Value>) -> String {
    let p = &frame["params"];
    let item = item.unwrap_or(&Value::Null);
    let mut lines = Vec::new();
    match str_at(frame, "method") {
        "item/fileChange/requestApproval" => {
            let changes = if p["changes"].is_array() {
                &p["changes"]
            } else {
                &item["changes"]
            };
            let text = patch(changes);
            if text.is_empty() {
                lines.push(
                    "Codex 尚未提供此次修改的路径和差异。请核对会话中已收到的工具信息。"
                        .to_string(),
                );
            } else {
                lines.push(text);
            }
        }
        "item/commandExecution/requestApproval" => {
            if let Some(cwd) = p["cwd"].as_str().or(item["cwd"].as_str()) {
                lines.push(format!("目录  {cwd}"));
            }
            if let Some(command) = p["command"].as_str().or(item["command"].as_str()) {
                lines.push(format!("$ {command}"));
            } else {
                lines.push("Codex 尚未提供此次命令的内容。请核对会话中已收到的工具信息。".into());
            }
        }
        _ => return serde_json::to_string_pretty(p).unwrap_or_default(),
    }
    for (key, label) in [
        ("reason", "原因"),
        ("grantRoot", "请求写入范围"),
        ("environmentId", "执行环境"),
        ("networkApprovalContext", "网络请求"),
        ("additionalPermissions", "附加权限"),
        ("proposedExecpolicyAmendment", "建议的命令规则"),
        ("proposedNetworkPolicyAmendments", "建议的网络规则"),
    ] {
        if !p[key].is_null() {
            let value = p[key]
                .as_str()
                .map(String::from)
                .unwrap_or_else(|| p[key].to_string());
            lines.push(format!("{label}  {value}"));
        }
    }
    lines.join("\n\n")
}
