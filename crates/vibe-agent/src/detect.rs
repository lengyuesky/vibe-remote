use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashSet},
    env,
    path::Path,
    process::Stdio,
    time::Duration,
};
use tokio::{process::Command, time::timeout};
use vibe_agent_api::probe_cli;

pub fn programs(shell: bool, mut custom: BTreeMap<String, String>) -> BTreeMap<String, String> {
    custom
        .entry("codex".into())
        .or_insert_with(|| "codex".into());
    custom
        .entry("claude".into())
        .or_insert_with(|| "claude".into());
    custom.entry("pi".into()).or_insert_with(|| "pi".into());
    custom.entry("opencode".into()).or_insert_with(|| {
        // 官方安装脚本的默认位置不一定在服务进程的 PATH 中。
        if !executable("opencode")
            && let Some(home) = env::home_dir()
        {
            let file = home
                .join(".opencode/bin")
                .join(format!("opencode{}", env::consts::EXE_SUFFIX));
            if file.is_file() {
                return file.to_string_lossy().into_owned();
            }
        }
        "opencode".into()
    });
    if shell {
        custom.entry("shell".into()).or_insert_with(|| {
            if cfg!(windows) {
                "powershell.exe".into()
            } else {
                env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into())
            }
        });
    } else {
        custom.remove("shell");
    }
    custom
}

fn executable(program: &str) -> bool {
    if Path::new(program).is_absolute() {
        return Path::new(program).is_file();
    }
    let paths = env::var_os("PATH").unwrap_or_default();
    env::split_paths(&paths).any(|dir| {
        let file = dir.join(program);
        file.is_file() || cfg!(windows) && file.with_extension("exe").is_file()
    })
}

/// 查询已安装程序声明的稳定协议。生成物仅写到自动清理的临时目录。
async fn codex_caps(program: &str) -> Option<Vec<&'static str>> {
    let temp = tempfile::Builder::new()
        .prefix("vibe-protocol-")
        .tempdir()
        .ok()?;
    let mut command = Command::new(program);
    command
        .args(["app-server", "generate-json-schema", "--out"])
        .arg(temp.path())
        .kill_on_drop(true)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let status = timeout(Duration::from_secs(8), command.status())
        .await
        .ok()?
        .ok()?;
    if !status.success() {
        return None;
    }
    tokio::task::spawn_blocking(move || {
        let mut methods = HashSet::new();
        for name in [
            "ClientRequest.json",
            "ServerRequest.json",
            "ServerNotification.json",
        ] {
            let data = std::fs::read(temp.path().join(name)).ok()?;
            let schema: Value = serde_json::from_slice(&data).ok()?;
            for variant in schema["oneOf"].as_array()? {
                if let Some(method) = variant["properties"]["method"]["enum"][0].as_str() {
                    methods.insert(method.to_owned());
                }
            }
        }
        Some(codex_features(&methods))
    })
    .await
    .ok()?
}

fn codex_features(methods: &HashSet<String>) -> Vec<&'static str> {
    let has = |names: &[&str]| names.iter().all(|name| methods.contains(*name));
    let mut caps = Vec::new();
    let history = has(&["thread/list", "thread/read", "thread/turns/list"]);
    if history {
        caps.push("history");
    }
    if !has(&[
        "initialize",
        "thread/start",
        "turn/start",
        "turn/interrupt",
        "turn/started",
        "turn/completed",
        "item/commandExecution/requestApproval",
        "item/fileChange/requestApproval",
    ]) {
        return caps;
    }
    caps.extend(["chat", "approval", "images", "queue"]);
    for (method, cap) in [
        ("turn/steer", "steer"),
        ("item/agentMessage/delta", "stream"),
        ("thread/compact/start", "compact"),
    ] {
        if methods.contains(method) {
            caps.push(cap);
        }
    }
    if history && methods.contains("thread/resume") {
        caps.push("resume");
        for (method, cap) in [
            ("thread/revert", "rollback"),
            ("thread/fork", "fork"),
            ("thread/delete", "delete"),
        ] {
            if methods.contains(method) {
                caps.push(cap);
            }
        }
    }
    caps
}

async fn detect(id: &str, program: &str, previous: Option<Value>) -> Value {
    let name = match id {
        "codex" => "Codex",
        "claude" => "Claude Code",
        "pi" => "Pi",
        "opencode" => "OpenCode",
        "shell" => "Shell",
        other => other,
    };
    let builtin = matches!(id, "codex" | "claude" | "pi" | "opencode");
    let (version, help) = if id == "pi" {
        let (version, help) = tokio::join!(
            probe_cli(program, "--version", None),
            vibe_agent_pi::help(program)
        );
        (version.ok(), help.ok())
    } else if builtin {
        let (version, help) = tokio::join!(
            probe_cli(program, "--version", None),
            probe_cli(program, "--help", None)
        );
        (version.ok(), help.ok())
    } else {
        (None, None)
    };
    let available = version.is_some() || executable(program);
    let version = version
        .as_deref()
        .unwrap_or_default()
        .lines()
        .next()
        .unwrap_or_default();
    if let Some(prior) = previous
        && !version.is_empty()
        && prior["version"] == version
        && prior["level"] == 2
    {
        return prior;
    }
    let mut level = 0;
    let mut caps = Vec::new();
    if available {
        level = 1;
        caps.push("terminal");
        let help = help.as_deref().unwrap_or_default();
        match id {
            "opencode" if help.contains("acp") && help.contains("--session") => {
                if let Ok(verified) = vibe_agent_opencode::capabilities(program).await {
                    level = 2;
                    caps.extend(verified);
                }
            }
            "pi" if vibe_agent_pi::supports_rpc(help) => {
                level = 2;
                caps.extend([
                    "chat", "stream", "history", "resume", "images", "queue", "compact",
                ]);
                if help.contains("--fork ") {
                    caps.push("fork");
                }
            }
            "codex" if help.contains("app-server") => {
                if let Some(verified) = codex_caps(program).await {
                    if verified.contains(&"chat") {
                        level = 2;
                    }
                    caps.extend(verified);
                }
            }
            "claude"
                if help.contains("stream-json")
                    && help.contains("--input-format")
                    && help.contains("--session-id")
                    && help.contains("--output-format")
                    && help.contains("--permission-prompt-tool") =>
            {
                level = 2;
                caps.extend(["chat", "history", "images", "approval", "queue", "compact"]);
                if help.contains("--resume") && help.contains("agents [options]") {
                    caps.push("resume");
                    if help.contains("--fork-session") {
                        caps.push("fork");
                    }
                }
                if help.contains("--include-partial-messages") {
                    caps.push("stream");
                }
            }
            _ => {}
        }
    }
    if caps.contains(&"resume") {
        caps.push("releaseIdle");
    }
    let mut info = json!({"id":id,"name":name,"version":version,"available":available,"level":level,"capabilities":caps});
    if !available {
        info["error"] = json!("当前主机找不到此程序，请检查安装和 PATH");
    } else if id == "opencode" && level == 1 {
        info["error"] =
            json!("未能确认 OpenCode 的 ACP 和会话接口，请更新 OpenCode 或使用原生终端");
    } else if id == "pi" && level == 1 {
        info["error"] = json!("未能确认 Pi 的 RPC 和会话接口，请更新 Pi 或使用原生终端");
    } else if builtin && level == 1 {
        info["error"] = json!("未能确认此版本的聊天与审批接口，请使用原生终端或重新检测");
    } else if builtin && !caps.contains(&"resume") {
        info["error"] = json!("当前版本无法确认原生会话的写入状态，仅支持新建聊天和终端");
    }
    info
}

pub async fn all(programs: BTreeMap<String, String>, previous: Vec<Value>) -> Vec<Value> {
    let mut tasks = tokio::task::JoinSet::new();
    for (id, path) in programs {
        let prior = previous.iter().find(|a| a["id"] == id).cloned();
        tasks.spawn(async move { detect(&id, &path, prior).await });
    }
    let mut agents = vec![];
    while let Some(result) = tasks.join_next().await {
        if let Ok(value) = result {
            agents.push(value);
        }
    }
    agents.sort_by_key(|v| match v["id"].as_str() {
        Some("codex") => 0,
        Some("claude") => 1,
        Some("pi") => 2,
        Some("opencode") => 3,
        Some("shell") => 5,
        _ => 4,
    });
    agents
}
