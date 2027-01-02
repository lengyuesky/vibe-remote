use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{path::Path, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
    time::timeout,
};
use vibe_agent_api::{ModelCatalog, Options, array, str_at};

fn effort(value: &Value) -> Option<String> {
    let level = value.as_str()?;
    Options::supports_effort("claude", level).then(|| level.to_owned())
}

// initialize 的 default 指 CLI 内置默认值。实际选项由配置、环境和项目共同决定。
pub(super) fn catalog(entries: &Value, settings: &Value) -> ModelCatalog {
    let mut result = ModelCatalog::default();
    let applied = &settings["applied"];
    let configured = [applied, &settings["effective"]]
        .into_iter()
        .map(|s| str_at(s, "model"))
        .find(|model| !model.is_empty());
    if let Some(model) = configured.filter(|m| *m != "default") {
        result.add(model, None);
    } else if let Some(default) = array(entries).iter().find(|m| m["value"] == "default") {
        result.add(str_at(default, "resolvedModel"), None);
    }
    result.default_model = result.models.first().map(|m| m.model.clone());
    result.default_effort = effort(&applied["effort"])
        .or_else(|| effort(&settings["effective"]["effortLevel"]))
        .or_else(|| effort(&settings["effective"]["effort"]));
    for entry in array(entries) {
        let model = entry.as_str().unwrap_or_else(|| str_at(entry, "value"));
        let resolved = str_at(entry, "resolvedModel");
        if model == "default" && result.default_model.as_deref() != Some(resolved) {
            continue;
        }
        let efforts = if entry["supportsEffort"] == false {
            Some(vec![])
        } else {
            entry["supportedEffortLevels"]
                .as_array()
                .map(|levels| levels.iter().filter_map(effort).collect::<Vec<_>>())
        };
        if model != "default" {
            result.add(model, efforts.clone());
        }
        result.add(resolved, efforts);
    }
    // 自定义网关的模型 ID 可能只在配置的可选列表中出现。
    for model in array(&settings["effective"]["availableModels"]) {
        if let Some(name) = model.as_str()
            && name != "default"
            && !name.contains('*')
        {
            result.add(name, None);
        }
    }
    result
}

/// 只发送控制帧，不创建持久会话、不加载项目钩子。旧版本缺少安全参数时禁止降级启动。
pub async fn models(program: &str, cwd: Option<&Path>) -> Result<ModelCatalog> {
    let mut command = Command::new(program);
    command.args([
        "-p",
        "--safe-mode",
        "--no-session-persistence",
        "--strict-mcp-config",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--verbose",
    ]);
    if let Some(dir) = cwd {
        command.current_dir(dir);
    } else {
        command.args(["--setting-sources", "user"]);
    }
    let mut child = command
        .env("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .context("启动 Claude Code 模型查询失败")?;
    let output = timeout(Duration::from_secs(6), async {
        let mut input = child.stdin.take().context("Claude Code 缺少输入管道")?;
        input.write_all(br#"{"type":"control_request","request_id":"init","request":{"subtype":"initialize"}}
{"type":"control_request","request_id":"settings","request":{"subtype":"get_settings"}}
"#).await?;
        drop(input);
        let mut output = Vec::new();
        child.stdout.take().context("Claude Code 缺少输出管道")?
            .take(4 * 1024 * 1024)
            .read_to_end(&mut output)
            .await?;
        ensure!(child.wait().await?.success(), "当前 Claude Code 无法查询模型，请检查版本");
        Ok::<_, anyhow::Error>(output)
    })
    .await.context("Claude Code 模型查询超时")??;
    let mut entries = Value::Null;
    let mut settings = Value::Null;
    // 控制响应还包含账户和其他配置，原始响应和错误都不得转发或记录。
    for line in output.split(|b| *b == b'\n') {
        let Ok(mut frame) = serde_json::from_slice::<Value>(line) else {
            continue;
        };
        if frame["type"] != "control_response" || frame["response"]["subtype"] != "success" {
            continue;
        }
        let response = &mut frame["response"];
        match str_at(response, "request_id") {
            "init" => entries = response["response"]["models"].take(),
            "settings" => settings = response["response"].take(),
            _ => {}
        }
    }
    let result = catalog(&entries, &settings);
    ensure!(!result.models.is_empty(), "Claude Code 未返回可选模型");
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn resolves_default_alias_and_preserves_its_effort_capabilities() {
        let entries = json!([
            {"value":"default","resolvedModel":"native","supportedEffortLevels":["medium","high"]},
            {"value":"other"}
        ]);
        for settings in [json!({}), json!({"applied":{"model":"default"}})] {
            let result = catalog(&entries, &settings);
            assert_eq!(result.default_model.as_deref(), Some("native"));
            assert_eq!(
                json!(result.models),
                json!([
                    {"model":"native","efforts":["medium","high"]},
                    {"model":"other","efforts":null}
                ])
            );
        }
        let result = catalog(&entries, &json!({"effective":{"model":"custom"}}));
        assert_eq!(result.default_model.as_deref(), Some("custom"));
        assert!(result.models.iter().all(|m| m.model != "native"));
    }

    #[test]
    fn only_exposes_model_choices_and_supported_efforts() {
        let entries = json!([
            {"value":"default", "resolvedModel":"built-in"},
            {"value":"sonnet", "resolvedModel":"custom", "supportedEffortLevels":["low", "high", "unknown"]},
            {"value":"basic", "supportsEffort":false},
            "legacy", "-invalid"
        ]);
        let settings = json!({
            "applied":{"model":"custom","effort":"high"},
            "effective":{"availableModels":["custom","other","*"],"env":{"ignored":"private"}},
            "account":{"name":"private"}
        });
        let result = catalog(&entries, &settings);
        assert_eq!(result.default_model.as_deref(), Some("custom"));
        assert_eq!(result.default_effort.as_deref(), Some("high"));
        assert_eq!(
            json!(result.models),
            json!([
                {"model":"custom","efforts":["low","high"]},
                {"model":"sonnet","efforts":["low","high"]},
                {"model":"basic","efforts":[]},
                {"model":"legacy","efforts":null},
                {"model":"other","efforts":null}
            ])
        );
    }
}
