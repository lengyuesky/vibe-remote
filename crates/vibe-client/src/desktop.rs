//! Electron 主进程用独占的标准输入输出管道管理一个接入端进程。
//! 首行发起操作，连接期间收到 stop 或父进程关闭管道即退出。
use crate::{Access, Action, Config, Mode, read_config, run, runtime::Runtime};
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, Read, Write},
    path::{Path, PathBuf},
    process::ExitCode,
};
use tokio::sync::{broadcast::error::RecvError, oneshot};
use url::Url;
use vibe_protocol::{VERSION, check_url, fingerprint, lock_dir, private_dir};

const BUSY: &str = "已有接入端正在运行，请先停止它再刷新状态";
const INVALID: &str = "无法识别桌面请求，请检查程序版本";

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "lowercase", deny_unknown_fields)]
enum Request {
    Status {},
    Connect {
        url: String,
        code: String,
        verify: String,
        name: Option<String>,
        roots: Vec<PathBuf>,
        shell: bool,
        #[serde(default)]
        replace: bool,
    },
    Configure {
        roots: Vec<PathBuf>,
        shell: bool,
    },
    Run {},
    Stop {},
}

fn access(roots: Vec<PathBuf>, shell: bool) -> Result<Access> {
    // 命令行不传目录时采用当前路径，桌面版必须由用户选定。
    ensure!(
        !roots.is_empty() && roots.iter().all(|p| p.is_absolute() && p.is_dir()),
        "请至少选择一个有效目录，并检查所有授权目录是否可用"
    );
    Ok(Access {
        roots,
        home_dir: false,
        all_dirs: false,
        shell,
        programs: vec![],
    })
}

fn hex_groups(text: &str, count: usize, width: usize) -> bool {
    text.len() == count * (width + 1) - 1
        && text
            .split('-')
            .all(|s| s.len() == width && s.bytes().all(|c| c.is_ascii_hexdigit()))
}

impl Request {
    fn action(self) -> Result<Action> {
        Ok(match self {
            Self::Connect {
                url,
                code,
                verify,
                name,
                roots,
                shell,
                replace,
            } => {
                ensure!(
                    hex_groups(&code, 2, 5) && hex_groups(&verify, 4, 4),
                    "配对码或浏览器指纹格式有误"
                );
                let name = name.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
                if let Some(name) = &name {
                    ensure!(
                        name.len() <= 200 && !name.contains(char::is_control),
                        "设备名称无效"
                    );
                }
                Action::Connect {
                    url: Url::parse(&url).context("服务端地址无效")?,
                    code,
                    verify: Some(verify.to_ascii_uppercase()),
                    name,
                    access: access(roots, shell)?,
                    replace,
                }
            }
            Self::Configure { roots, shell } => Action::Configure {
                access: access(roots, shell)?,
            },
            Self::Run {} => Action::Run,
            _ => bail!(INVALID),
        })
    }
}

pub fn emit(event: Value) -> Result<()> {
    let mut out = io::stdout().lock();
    writeln!(out, "{event}")?;
    out.flush()?;
    Ok(())
}

/// 即使中继暂时离线，本机任务仍在运行。只向桌面传递是否需要提醒。
pub async fn watch_activity(runtime: &Runtime) -> Result<()> {
    let mut events = runtime.events.subscribe();
    let mut active = false;
    loop {
        let busy = runtime.agents.busy().await;
        if busy != active {
            active = busy;
            emit(json!({"event":"activity","active":active}))?;
        }
        loop {
            match events.recv().await {
                Ok(event) if event["type"] == "session" || event["type"] == "removed" => break,
                Ok(_) => continue,
                Err(RecvError::Lagged(_)) => break,
                Err(RecvError::Closed) => return Ok(()),
            }
        }
    }
}

pub fn status(config: Option<&Config>, busy: bool) -> Result<()> {
    // 仅传递展示所需的字段，不序列化原始绑定、令牌、密钥或程序路径。
    let config = if let Some(cfg) = config {
        let url = Url::parse(&cfg.url).context("本机绑定的服务端地址无效")?;
        check_url(&url)?;
        ensure!(
            url.origin().ascii_serialization() == cfg.url,
            "本机绑定的服务端地址无效"
        );
        json!({
            "url": cfg.url, "name": cfg.name, "fingerprint": fingerprint(&cfg.key),
            "roots": cfg.roots, "shell": cfg.shell, "programs": cfg.programs.keys().collect::<Vec<_>>(),
        })
    } else {
        Value::Null
    };
    emit(json!({"event":"status","version":VERSION,"busy":busy,"config":config}))
}

fn read_request() -> Result<Option<Request>> {
    let mut line = String::new();
    let n = io::stdin().lock().take(1024 * 1024).read_line(&mut line)?;
    if n == 0 {
        return Ok(None);
    }
    ensure!(line.ends_with('\n'), INVALID);
    Ok(Some(serde_json::from_str(&line).context(INVALID)?))
}

async fn execute(dir: &Path, request: Request) -> Result<()> {
    // 读状态时尝试同一把锁，允许在 CLI 运行期间仅查看原子写入的绑定。
    let guard = match lock_dir(dir) {
        Ok(file) => Some(file),
        Err(err)
            if err.downcast_ref::<io::Error>().is_some_and(|e| {
                e.kind() == io::ErrorKind::WouldBlock
                    || (cfg!(windows) && e.raw_os_error() == Some(33))
            }) =>
        {
            None
        }
        Err(err) => return Err(err.context("无法锁定接入端数据目录，请检查读写权限")),
    };
    if matches!(request, Request::Status {}) {
        let path = dir.join("client.json");
        let config = path.try_exists()?.then(|| read_config(&path)).transpose()?;
        return status(config.as_ref(), guard.is_none());
    }
    let _guard = guard.context(BUSY)?;
    let action = request.action()?;
    let persistent = matches!(action, Action::Run | Action::Connect { .. });
    let task = run(dir, action, Default::default(), Mode::Desktop);
    if !persistent {
        return task.await;
    }
    // tokio::io::stdin 的阻塞读在配对失败等提前退出时会卡住运行时关闭。
    // 独立读线程不会阻塞进程退出。
    let (tx, rx) = oneshot::channel();
    std::thread::spawn(move || {
        let _ = tx.send(read_request());
    });
    tokio::select! {
        result = task => result,
        stop = rx => match stop?? {
            Some(Request::Stop {}) | None => Ok(()),
            _ => bail!(INVALID),
        }
    }
}

async fn session(dir: Option<PathBuf>) -> Result<()> {
    let Some(request) = read_request()? else {
        return Ok(());
    };
    let dir = private_dir(dir, "client").context("无法打开本机接入端数据目录")?;
    execute(&dir, request).await
}

pub async fn start(dir: Option<PathBuf>) -> ExitCode {
    if let Err(err) = session(dir).await {
        // 只展示代码内的静态错误提示，忽略底层异常和远端响应内容。
        let message = err
            .downcast_ref::<&'static str>()
            .copied()
            .unwrap_or("接入端启动失败，请检查本机配置、授权目录和读写权限");
        let _ = emit(json!({"event":"error","message":message,"busy":message==BUSY}));
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}
