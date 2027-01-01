use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{path::Path, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
    time::timeout,
};
use vibe_agent_api::{ModelCatalog, Options, array, str_at};

// 能力探测和模型列表不能执行项目扩展、启动 MCP、产生原生会话或联网刷新目录。
const PROBE: &[&str] = &[
    "--offline",
    "--no-session",
    "--no-extensions",
    "--no-mcp",
    "--no-context-files",
    "--no-skills",
    "--no-prompt-templates",
    "--no-themes",
];

pub async fn help(program: &str) -> Result<String> {
    let temp = tempfile::tempdir()?;
    let mut command = Command::new(program);
    command
        .arg("--help")
        .args(PROBE)
        .env("PI_CODING_AGENT_DIR", temp.path())
        .current_dir(temp.path())
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let result = timeout(Duration::from_secs(6), command.output()).await??;
    ensure!(result.status.success(), "无法读取 Pi 帮助");
    Ok(String::from_utf8_lossy(&result.stdout).into_owned())
}

pub fn supports_rpc(help: &str) -> bool {
    // 旧版 Pi 同样存在 --mode rpc，但缺少会话结束通知或无法关闭 MCP。
    help.lines()
        .any(|line| line.contains("--mode ") && line.contains("rpc"))
        && ["--session ", "--session-id ", "--thinking ", "--model "]
            .iter()
            .chain(PROBE)
            .all(|flag| help.contains(flag))
}

pub(super) fn model_name(model: &Value) -> Option<String> {
    let provider = str_at(model, "provider");
    let id = str_at(model, "id");
    (!provider.is_empty() && !id.is_empty() && !(provider == "unknown" && id == "unknown"))
        .then(|| format!("{provider}/{id}"))
}

fn level(value: &Value) -> Option<String> {
    let name = value.as_str()?;
    Options::supports_effort("pi", name).then(|| name.to_owned())
}

fn catalog(state: &Value, entries: &Value, levels: &Value) -> ModelCatalog {
    let mut result = ModelCatalog::default();
    let current = &state["model"];
    if let Some(name) = model_name(current) {
        let efforts = if current["reasoning"] == false {
            Some(vec![])
        } else {
            levels
                .as_array()
                .map(|items| items.iter().filter_map(level).collect())
        };
        result.add(&name, efforts);
        result.default_model = result.models.first().map(|info| info.model.clone());
        result.default_effort = level(&state["thinkingLevel"]);
    }
    for item in array(entries) {
        if let Some(name) = model_name(item) {
            // Pi 只提供当前模型的精确强度列表，不切换模型来探测其他项。
            result.add(&name, (item["reasoning"] == false).then(Vec::new));
        }
    }
    result
}

pub async fn models(program: &str, cwd: &Path, model: &str) -> Result<ModelCatalog> {
    let mut command = Command::new(program);
    command.args(["--mode", "rpc"]).args(PROBE);
    if !model.is_empty() {
        Options {
            model: model.to_owned(),
            ..Default::default()
        }
        .validate("pi")?;
        command.args(["--model", model]);
    }
    let mut child = command
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .context("启动 Pi 模型查询失败")?;
    let mut input = child.stdin.take().context("Pi 缺少输入管道")?;
    let mut stdout = child
        .stdout
        .take()
        .context("Pi 缺少输出管道")?
        .take(8 * 1024 * 1024);
    let mut output = Vec::new();
    timeout(Duration::from_secs(10), async {
        input
            .write_all(
                br#"{"type":"get_state","id":"state"}
{"type":"get_available_models","id":"models"}
{"type":"get_available_thinking_levels","id":"levels"}
"#,
            )
            .await?;
        drop(input);
        stdout.read_to_end(&mut output).await?;
        ensure!(
            stdout.limit() > 0 && child.wait().await?.success(),
            "Pi 模型查询失败"
        );
        Ok::<_, anyhow::Error>(())
    })
    .await
    .context("Pi 模型查询超时")??;
    // 模型描述还可能含网关头、URL 等，仅保留目录需要的字段。
    let (mut state, mut entries, mut levels) = (Value::Null, Value::Null, Value::Null);
    for line in output.split(|b| *b == b'\n') {
        let Ok(mut frame) = serde_json::from_slice::<Value>(line) else {
            continue;
        };
        if frame["type"] != "response" || frame["success"] != true {
            continue;
        }
        match str_at(&frame, "id") {
            "state" => state = frame["data"].take(),
            "models" => entries = frame["data"]["models"].take(),
            "levels" => levels = frame["data"]["levels"].take(),
            _ => {}
        }
    }
    let result = catalog(&state, &entries, &levels);
    ensure!(
        !result.models.is_empty(),
        "Pi 暂无可用模型，请先在主机上配置 Pi"
    );
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn keeps_providers_distinct_and_filters_private_fields() {
        let state = json!({"model":{"provider":"one","id":"model","headers":{"extra":"private"}},"thinkingLevel":"medium"});
        let entries = json!([{"provider":"two","id":"model","reasoning":false,"baseUrl":"private"},
            {"provider":"one","id":"model"}, {"provider":"-unsafe","id":"foo"}]);
        let result = catalog(
            &state,
            &entries,
            &json!(["off", "medium", "xhigh", "unknown"]),
        );
        assert_eq!(
            json!(result),
            json!({"models":[
            {"model":"one/model","efforts":["off","medium","xhigh"]},
            {"model":"two/model","efforts":[]}],"defaultModel":"one/model","defaultEffort":"medium"})
        );
        assert!(model_name(&json!({"provider":"unknown","id":"unknown"})).is_none());
    }
}
