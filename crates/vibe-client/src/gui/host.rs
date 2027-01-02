//! GUI 和命令行共用同一份接入端。敏感信息仅通过子进程的私有管道传递。
use super::{Event, Proxy};
use crate::desktop::hex_groups;
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{env, path::PathBuf, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::Command,
    sync::mpsc,
};
use url::Url;

pub fn origin(input: &str) -> Option<Url> {
    let url = Url::parse(input).ok()?;
    vibe_protocol::check_url(&url).ok()?;
    (url.origin().ascii_serialization() == input).then_some(url)
}

pub fn pairing(input: &str) -> Option<Value> {
    if input.len() > 4096 {
        return None;
    }
    let fields: Vec<_> = input.split_whitespace().collect();
    let [
        "vibe-client",
        "connect",
        url,
        "--code",
        code,
        "--verify",
        verify,
    ] = fields.as_slice()
    else {
        return None;
    };
    origin(url)?;
    (hex_groups(code, 2, 5) && hex_groups(verify, 4, 4))
        .then(|| json!({"url":url, "code":code.to_ascii_uppercase(), "verify":verify.to_ascii_uppercase()}))
}

fn paths() -> Vec<PathBuf> {
    let paths: Vec<_> = env::split_paths(&env::var_os("PATH").unwrap_or_default())
        .filter(|p| p.is_absolute())
        .collect();
    #[cfg(unix)]
    let paths = {
        let mut paths = paths;
        if let Some(home) = env::home_dir() {
            paths.push(home.join(".local/bin"));
            paths.push(home.join(".cargo/bin"));
            paths.push(home.join(".opencode/bin"));
        }
        paths
            .extend(["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"].map(PathBuf::from));
        paths
    };
    paths
}

pub fn tools() -> Value {
    let paths = paths();
    json!(["codex", "claude", "pi", "opencode"].map(|name| {
        let file = format!("{name}{}", env::consts::EXE_SUFFIX);
        let path = paths.iter().map(|base| base.join(&file)).find(|p| {
            #[cfg(unix)]
            if rustix::fs::access(p, rustix::fs::Access::EXEC_OK).is_err() {
                return false;
            }
            p.is_file()
        });
        json!({"name":name,"path":path.unwrap_or_default()})
    }))
}

const PROXY_ERROR: &str = "无法使用系统代理，请检查代理设置。目前支持直连和 HTTP 代理。";

fn proxy_address(first: &str) -> Result<Option<String>> {
    if first == "direct://" {
        return Ok(None);
    }
    let url = Url::parse(first).context(PROXY_ERROR)?;
    ensure!(
        url.scheme() == "http"
            && url.path() == "/"
            && url.query().is_none()
            && url.fragment().is_none()
            && url.username().is_empty()
            && url.password().is_none(),
        PROXY_ERROR
    );
    let host = url.host_str().context(PROXY_ERROR)?;
    let port = url
        .port_or_known_default()
        .filter(|p| *p > 0)
        .context(PROXY_ERROR)?;
    Ok(Some(format!("{host}:{port}")))
}

pub async fn route(input: &str) -> Result<Option<String>> {
    let url = origin(input).context("工作台地址无效")?;
    if matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]")) {
        return Ok(None);
    }
    let list = tokio::time::timeout(
        Duration::from_secs(15),
        tokio::task::spawn_blocking(move || proxyres::resolver::resolve(url.as_str())),
    )
    .await
    .context(PROXY_ERROR)?
    .context(PROXY_ERROR)?
    .context(PROXY_ERROR)?;
    proxy_address(list.first().context(PROXY_ERROR)?)
}

pub fn open(url: &str) -> bool {
    if origin(url).is_none() {
        return false;
    }
    #[cfg(target_os = "macos")]
    let mut cmd = Command::new("/usr/bin/open");
    #[cfg(target_os = "linux")]
    let mut cmd = Command::new("xdg-open");
    #[cfg(windows)]
    let mut cmd = {
        let Some(root) = env::var_os("SystemRoot") else {
            return false;
        };
        let mut cmd = Command::new(PathBuf::from(root).join("System32/rundll32.exe"));
        cmd.arg("url.dll,FileProtocolHandler");
        cmd
    };
    cmd.arg(url).spawn().is_ok()
}

pub enum Control {
    Stop,
    Update,
    UpdateReply(u64, Value),
}

pub fn launch(
    dir: PathBuf,
    mut request: Value,
    url: Option<String>,
    proxy: Proxy,
) -> mpsc::UnboundedSender<Control> {
    let (control, mut commands) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        let result = async {
            if let Some(url) = url {
                tokio::select! {
                    biased;
                    _ = commands.recv() => return Ok(()),
                    route = route(&url) => request["proxy"] = json!(route?),
                }
            }
            let mut command = Command::new(env::current_exe()?);
            #[cfg(windows)]
            command.creation_flags(0x08000000);
            for name in [
                "VIBE_UPDATE_URL",
                "VIBE_UPDATE_PUBLIC_KEY",
                "VIBE_RESTART",
                super::updates::RESTART,
            ] {
                command.env_remove(name);
            }
            let mut child = command
                .arg("desktop")
                .env("VIBE_DATA_DIR", &dir)
                .env("PATH", env::join_paths(paths())?)
                .current_dir(env::home_dir().unwrap_or(dir))
                .kill_on_drop(true)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .context("无法启动接入端，请检查程序和执行权限")?;
            let mut input = child.stdin.take().unwrap();
            let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
            let frame = format!("{request}\n");
            tokio::select! {
                biased;
                _ = commands.recv() => return Ok(()),
                result = input.write_all(frame.as_bytes()) => result?,
            }
            let read = async {
                while let Some(line) = lines.next_line().await? {
                    let data: Value = serde_json::from_str(&line)?;
                    if !data["event"].is_string() || proxy.send_event(Event::Output(data)).is_err()
                    {
                        bail!("接入端响应异常");
                    }
                }
                ensure!(child.wait().await?.success(), "接入端意外退出");
                Ok(())
            };
            tokio::pin!(read);
            loop {
                tokio::select! {
                    result = &mut read => return result,
                    command = commands.recv() => match command {
                        Some(Control::UpdateReply(id, result)) => {
                            let reply = json!({"action":"updatereply", "id":id, "result":result});
                            input.write_all(format!("{reply}\n").as_bytes()).await?;
                        }
                        Some(Control::Update) => {
                            // 不关闭管道或强杀进程，由接入端确认空闲并自行退出。
                            input.write_all(b"{\"action\":\"update\"}\n").await?;
                        }
                        Some(Control::Stop) | None => {
                            // 保留已写入的配对状态，但不再处理迟到的上线事件。
                            drop(input);
                            let _ = tokio::time::timeout(Duration::from_secs(5), read).await;
                            return Ok(());
                        }
                    }
                }
            }
        }
        .await;
        let _ = proxy.send_event(Event::Finished(result));
    });
    control
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_is_data_not_a_shell() {
        let sample = "vibe-client connect https://example.org --code abcde-01234 --verify 1111-2222-3333-4444";
        assert_eq!(pairing(sample).unwrap()["code"], "ABCDE-01234");
        for suffix in [" --shell", " --root /", " ; echo", "\nextra"] {
            assert!(pairing(&format!("{sample}{suffix}")).is_none());
        }
        for bad in [
            "http://example.org",
            "https://example.org/p",
            "https://user@example.org",
            "file:///home",
            "https://example.org?q=1",
            "https://example.org#fragment",
        ] {
            assert!(pairing(&sample.replace("https://example.org", bad)).is_none());
        }
    }

    #[tokio::test]
    async fn proxy_selection() {
        for local in [
            "http://localhost:8900",
            "http://[::1]",
            "https://127.0.0.1:8787",
        ] {
            assert_eq!(route(local).await.unwrap(), None);
        }
        assert_eq!(proxy_address("direct://").unwrap(), None);
        assert_eq!(
            proxy_address("http://[::1]:1234").unwrap().unwrap(),
            "[::1]:1234"
        );
        assert_eq!(
            proxy_address("http://localhost:80").unwrap().unwrap(),
            "localhost:80"
        );
        for bad in [
            "socks5://internal:9000",
            "http://user@internal:80",
            "http://internal:0",
        ] {
            assert_eq!(proxy_address(bad).unwrap_err().to_string(), PROXY_ERROR);
        }
    }
}
