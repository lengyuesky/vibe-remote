//! 仅处理扩展主动发出的交互请求。原生工具并不逐次向 RPC 客户端申请权限。
use serde_json::{Value, json};
use vibe_agent_api::*;

pub fn request(frame: Value, out: &mut Output) {
    let method = str_at(&frame, "method");
    let rid = str_at(&frame, "id");
    if method == "notify" {
        out.message(Message::new("system", str_at(&frame, "message")).title("Pi"));
        return;
    }
    if rid.is_empty()
        || matches!(
            method,
            "setStatus" | "setWidget" | "setTitle" | "set_editor_text"
        )
    {
        return;
    }
    let title = str_at(&frame, "title");
    let detail = match method {
        "confirm" => str_at(&frame, "message"),
        "editor" => str_at(&frame, "prefill"),
        _ => str_at(&frame, "placeholder"),
    };
    let options = array(&frame["options"])
        .iter()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>();
    if !matches!(method, "select" | "confirm" | "input" | "editor")
        || frame.to_string().len() > 80 * 1024
        || title.is_empty()
        || options.len() > 128
        || (method == "select" && options.is_empty())
    {
        out.send(json!({"type":"extension_ui_response","id":rid,"cancelled":true}));
        out.message(Message::new(
            "system",
            "已取消无法在网页完整显示的 Pi 扩展请求。",
        ));
        return;
    }
    let questions = if method == "confirm" {
        vec![]
    } else {
        vec![Question {
            id: "value".into(),
            text: title.to_owned(),
            options: options.into_iter().map(str::to_owned).collect(),
            multi: false,
        }]
    };
    out.emit(Event::Request(Approval {
        id: id(),
        title: if method == "confirm" {
            format!("Pi 扩展 · {title}")
        } else {
            "Pi 扩展提问".into()
        },
        detail: detail.into(),
        questions,
        request: json!({"id":rid,"method":method}),
    }));
}

pub fn answer(reply: Answer) -> Value {
    let mut frame = json!({"type":"extension_ui_response","id":reply.request["id"]});
    if !reply.allow {
        frame["cancelled"] = true.into();
    } else if reply.request["method"] == "confirm" {
        frame["confirmed"] = true.into();
    } else if let Some(value) = reply.answers.get("value").and_then(|v| v.first()) {
        frame["value"] = value.clone().into();
    } else {
        frame["cancelled"] = true.into();
    }
    frame
}
