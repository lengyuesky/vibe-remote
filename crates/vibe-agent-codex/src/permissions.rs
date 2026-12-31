use anyhow::{Result, bail};
use serde_json::{Value, json};
use vibe_agent_api::*;

pub fn request(frame: Value, reviews: &mut super::review::Reviews, out: &mut Output) {
    let method = str_at(&frame, "method");
    let p = &frame["params"];
    let title = match method {
        "item/commandExecution/requestApproval" if p["kind"] == "writeStdin" => {
            "向已有终端发送输入"
        }
        "item/commandExecution/requestApproval" | "execCommandApproval" => "运行命令",
        "item/fileChange/requestApproval" | "applyPatchApproval" => "修改文件",
        "item/tool/requestUserInput" => "回答问题",
        "item/permissions/requestApproval" => "授予本轮权限",
        "mcpServer/elicitation/request" => "MCP 请求输入",
        _ => {
            // 未知权限请求不能推定为同意，交回原生调用方处理错误。
            out.send(json!({"id":frame["id"],"error":{"code":-32601,"message":"Unsupported client request"}}));
            out.message(Message::new(
                "system",
                &format!("当前客户端未支持原生请求 {method}"),
            ));
            return;
        }
    };
    let mut questions = array(&p["questions"])
        .iter()
        .map(|q| Question {
            id: str_at(q, "id").into(),
            text: str_at(q, "question").into(),
            options: array(&q["options"])
                .iter()
                .map(|o| str_at(o, "label").into())
                .collect(),
            multi: false,
        })
        .collect::<Vec<_>>();
    if method == "mcpServer/elicitation/request"
        && let Some(fields) = p["requestedSchema"]["properties"].as_object()
    {
        for (key, field) in fields {
            questions.push(Question {
                id: key.clone(),
                text: field["description"].as_str().unwrap_or(key).into(),
                options: array(&field["enum"])
                    .iter()
                    .filter_map(Value::as_str)
                    .map(String::from)
                    .collect(),
                multi: false,
            });
        }
    }
    reviews.enqueue(
        Approval {
            id: id(),
            title: title.into(),
            detail: String::new(),
            questions,
            request: frame,
        },
        out,
    );
}

pub fn response(answer: Answer) -> Result<Value> {
    let req = answer.request;
    let allow = answer.allow;
    let result = match str_at(&req, "method") {
        "item/commandExecution/requestApproval" | "item/fileChange/requestApproval" => {
            json!({"decision":if allow{"accept"}else{"decline"}})
        }
        "execCommandApproval" | "applyPatchApproval" => {
            json!({"decision":if allow{"approved"}else{"denied"}})
        }
        "item/permissions/requestApproval" => {
            let permissions = if allow {
                req["params"]["permissions"].clone()
            } else {
                json!({})
            };
            json!({"permissions":permissions,"scope":"turn"})
        }
        "item/tool/requestUserInput" => {
            let mut answers = json!({});
            if allow {
                for (key, values) in answer.answers {
                    answers[key] = json!({"answers":values});
                }
            }
            json!({"answers":answers})
        }
        "mcpServer/elicitation/request" => {
            let mut content = Value::Null;
            if allow && req["params"]["mode"] != "url" {
                content = json!({});
                for (key, values) in answer.answers {
                    if let Some(value) = values.first() {
                        let schema = &req["params"]["requestedSchema"]["properties"][&key];
                        content[key] = match str_at(schema, "type") {
                            "boolean" | "number" | "integer" => {
                                serde_json::from_str(value).unwrap_or_else(|_| json!(value))
                            }
                            _ => json!(value),
                        };
                    }
                }
            }
            json!({"action":if allow{"accept"}else{"decline"},"content":content,"_meta":null})
        }
        _ => bail!("该请求类型无法安全映射"),
    };
    Ok(json!({"id":req["id"],"result":result}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn decisions_keep_original_rpc_id_and_are_one_shot() {
        for allow in [true, false] {
            let frame = json!({"id":42,"method":"item/commandExecution/requestApproval","params":{"command":"pwd"}});
            let answer = Answer {
                allow,
                request: frame,
                ..Answer::default()
            };
            assert_eq!(
                response(answer).unwrap(),
                json!({"id":42,"result":{"decision":if allow{"accept"}else{"decline"}}})
            );
        }
    }
    #[test]
    fn unknown_control_is_rejected() {
        let mut out = Output::default();
        request(
            json!({"id":5,"method":"unsupported","params":{}}),
            &mut Default::default(),
            &mut out,
        );
        assert_eq!(out.frames[0]["error"]["code"], -32601);
    }
}
