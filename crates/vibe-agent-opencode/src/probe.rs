use super::initialize;
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{path::Path, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::Command,
    time::timeout,
};
use vibe_agent_api::{ModelCatalog, opencode_model, probe_cli};

/// 只握手，不在用户的原生历史里创建探测会话，也不加载项目配置。
pub async fn capabilities(program: &str) -> Result<Vec<&'static str>> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path();
    let mut cmd = Command::new(program);
    for key in [
        "HOME",
        "USERPROFILE",
        "XDG_CONFIG_HOME",
        "XDG_CACHE_HOME",
        "XDG_DATA_HOME",
        "XDG_STATE_HOME",
        "OPENCODE_CONFIG_DIR",
    ] {
        cmd.env(key, dir);
    }
    let mut child = cmd
        .arg("acp")
        .current_dir(dir)
        .env_remove("OPENCODE_CONFIG")
        .env_remove("OPENCODE_CONFIG_CONTENT")
        .env("OPENCODE_DB", dir.join("probe.db"))
        .env("OPENCODE_DISABLE_AUTOUPDATE", "true")
        .env("OPENCODE_DISABLE_MODELS_FETCH", "true")
        .env("OPENCODE_DISABLE_DEFAULT_PLUGINS", "true")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let mut input = child.stdin.take().context("缺少 ACP 输入管道")?;
    let mut lines = BufReader::new(child.stdout.take().context("缺少 ACP 输出管道")?).lines();
    let result = timeout(Duration::from_secs(6), async {
        input
            .write_all(format!("{}\n", initialize()).as_bytes())
            .await?;
        let line = lines.next_line().await?.context("未收到 ACP 版本信息")?;
        let frame: Value = serde_json::from_str(&line)?;
        ensure!(
            frame["id"] == "init" && frame["result"]["protocolVersion"] == 1,
            "不兼容的 ACP 版本"
        );
        let caps = &frame["result"]["agentCapabilities"];
        let session = &caps["sessionCapabilities"];
        let mut supported = vec!["chat", "stream", "queue", "approval"];
        if caps["promptCapabilities"]["image"] == true {
            supported.push("images");
        }
        if caps["loadSession"] == true || session["resume"].is_object() {
            supported.extend(["history", "resume"]);
            if session["fork"].is_object() {
                supported.push("fork");
            }
        }
        Ok(supported)
    })
    .await;
    let _ = child.kill().await;
    result.context("OpenCode 握手超时")?
}

pub async fn models(program: &str, cwd: &Path) -> Result<ModelCatalog> {
    let mut cmd = Command::new(program);
    cmd.arg("models")
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    if probe_cli(program, "--help", Some(cwd))
        .await?
        .contains("--standalone")
    {
        cmd.arg("--standalone");
    }
    let list = cmd.output().await?;
    ensure!(list.status.success(), "OpenCode 模型查询失败");
    let mut catalog = ModelCatalog::default();
    for name in String::from_utf8_lossy(&list.stdout)
        .lines()
        .map(str::trim)
        .filter(|s| opencode_model(s))
    {
        catalog.add(name, None);
    }
    Ok(catalog)
}
