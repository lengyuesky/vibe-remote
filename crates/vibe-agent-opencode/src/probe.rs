use super::initialize;
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{
    env,
    fs::File,
    io::Read,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::Command,
    time::timeout,
};
use vibe_agent_api::{ModelCatalog, Options, opencode_model, probe_cli};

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
    let (default_model, default_effort) = configured_defaults(cwd);
    if let Some(model) = default_model {
        catalog.add(&model, None);
        catalog.default_model = Some(model);
    }
    catalog.default_effort = default_effort;
    Ok(catalog)
}

fn strip_jsonc(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    let mut in_string = false;
    let mut escaped = false;
    while i < bytes.len() {
        let ch = bytes[i];
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == b'\\' {
                escaped = true;
            } else if ch == b'"' {
                in_string = false;
            }
            let c = input[i..].chars().next().unwrap();
            out.push(c);
            i += c.len_utf8();
            continue;
        }
        if ch == b'"' {
            in_string = true;
            out.push('"');
            i += 1;
            continue;
        }
        if ch == b'/' && i + 1 < bytes.len() {
            if bytes[i + 1] == b'/' {
                i += 2;
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
                continue;
            }
            if bytes[i + 1] == b'*' {
                i += 2;
                while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                    i += 1;
                }
                i = (i + 2).min(bytes.len());
                continue;
            }
        }
        if ch == b',' {
            let mut j = i + 1;
            while j < bytes.len() {
                if bytes[j].is_ascii_whitespace() {
                    j += 1;
                } else if bytes[j] == b'/' && j + 1 < bytes.len() && bytes[j + 1] == b'/' {
                    j += 2;
                    while j < bytes.len() && bytes[j] != b'\n' {
                        j += 1;
                    }
                } else if bytes[j] == b'/' && j + 1 < bytes.len() && bytes[j + 1] == b'*' {
                    j += 2;
                    while j + 1 < bytes.len() && !(bytes[j] == b'*' && bytes[j + 1] == b'/') {
                        j += 1;
                    }
                    j = (j + 2).min(bytes.len());
                } else {
                    break;
                }
            }
            if j < bytes.len() && matches!(bytes[j], b'}' | b']') {
                i += 1;
                continue;
            }
        }
        let c = input[i..].chars().next().unwrap();
        out.push(c);
        i += c.len_utf8();
    }
    out
}

fn read_json(path: &Path) -> Option<Value> {
    if !path.is_file() {
        return None;
    }
    let mut text = String::new();
    File::open(path)
        .ok()?
        .take(1024 * 1024)
        .read_to_string(&mut text)
        .ok()?;
    serde_json::from_str(&text)
        .ok()
        .or_else(|| serde_json::from_str(&strip_jsonc(&text)).ok())
}

fn config_paths(cwd: &Path) -> Vec<PathBuf> {
    let mut paths = vec![cwd.join("opencode.json"), cwd.join("opencode.jsonc")];
    if let Some(file) = env::var_os("OPENCODE_CONFIG").filter(|v| !v.is_empty()) {
        paths.push(PathBuf::from(file));
    }
    if let Some(dir) = env::var_os("OPENCODE_CONFIG_DIR").filter(|v| !v.is_empty()) {
        let dir = PathBuf::from(dir);
        paths.push(dir.join("opencode.json"));
        paths.push(dir.join("opencode.jsonc"));
    }
    if let Some(base) = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| env::home_dir().map(|dir| dir.join(".config")))
    {
        let dir = base.join("opencode");
        paths.push(dir.join("opencode.json"));
        paths.push(dir.join("opencode.jsonc"));
    }
    paths
}

fn state_model_path() -> Option<PathBuf> {
    let base = env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| env::home_dir().map(|dir| dir.join(".local/state")))?;
    Some(base.join("opencode").join("model.json"))
}

// 只读解析默认模型与思考强度，不透传任何配置正文或凭据。
fn defaults_from(configs: &[PathBuf], state_file: Option<&Path>) -> (Option<String>, Option<String>) {
    let mut model = None;
    let mut effort = None;
    for path in configs {
        let Some(value) = read_json(path) else {
            continue;
        };
        if model.is_none()
            && let Some(name) = value["model"]
                .as_str()
                .map(str::trim)
                .filter(|s| opencode_model(s))
        {
            model = Some(name.to_owned());
        }
        if effort.is_none()
            && let Some(level) = value["effort"]
                .as_str()
                .or_else(|| value["variant"].as_str())
                .or_else(|| value["reasoningEffort"].as_str())
                .map(str::trim)
                .filter(|s| Options::supports_effort("opencode", s))
        {
            effort = Some(level.to_owned());
        }
        if model.is_some() && effort.is_some() {
            break;
        }
    }
    if (model.is_none() || effort.is_none())
        && let Some(state) = state_file.and_then(read_json)
    {
        if model.is_none()
            && let Some(recent) = state["recent"].as_array().and_then(|list| list.first())
            && let (Some(provider), Some(id)) =
                (recent["providerID"].as_str(), recent["modelID"].as_str())
        {
            let candidate = format!("{}/{}", provider.trim(), id.trim());
            if opencode_model(&candidate) {
                model = Some(candidate);
            }
        }
        if effort.is_none()
            && let Some(name) = model.as_deref()
            && let Some(level) = state["variant"][name]
                .as_str()
                .map(str::trim)
                .filter(|s| Options::supports_effort("opencode", s))
        {
            effort = Some(level.to_owned());
        }
    }
    (model, effort)
}

fn configured_defaults(cwd: &Path) -> (Option<String>, Option<String>) {
    defaults_from(&config_paths(cwd), state_model_path().as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn reads_jsonc_config_and_state_defaults_safely() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let project = dir.path().join("project.jsonc");
        let user = dir.path().join("user.json");
        let state = dir.path().join("model.json");
        fs::write(
            &user,
            r#"{"model":"user/model","effort":"low","provider":{"p":{"options":{"apiKey":"secret"}}}}"#,
        )?;
        fs::write(
            &project,
            r#"{
                // project override
                "model": "proj/chat", /* inline */
                "variant": "high",
            }"#,
        )?;
        assert_eq!(
            defaults_from(&[project.clone(), user.clone()], Some(&state)),
            (Some("proj/chat".into()), Some("high".into()))
        );
        fs::write(
            &state,
            r#"{"recent":[{"providerID":"recent","modelID":"demo"}],"variant":{"recent/demo":"medium"}}"#,
        )?;
        assert_eq!(
            defaults_from(&[dir.path().join("missing.json")], Some(&state)),
            (Some("recent/demo".into()), Some("medium".into()))
        );
        fs::write(&project, r#"{"model":"-bad","effort":"unknown"}"#)?;
        assert_eq!(
            defaults_from(&[project], None),
            (None, None)
        );
        Ok(())
    }
}
