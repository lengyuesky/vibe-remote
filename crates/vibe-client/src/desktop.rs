//! 桌面主进程用独占的标准输入输出管道管理一个接入端进程。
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
use tokio_tungstenite::tungstenite::http::{Uri, uri::Authority};
use url::Url;
use vibe_protocol::{VERSION, check_url, fingerprint, lock_dir, private_dir};

const BUSY: &str = "已有接入端正在运行，请先停止它再刷新状态";
const INVALID: &str = "无法识别桌面请求，请检查程序版本";

pub fn connection_error(err: &(dyn std::error::Error + 'static), proxied: bool) -> &'static str {
    use io::ErrorKind::*;
    let mut cause = Some(err);
    while let Some(error) = cause {
        if let Some(io) = error.downcast_ref::<io::Error>() {
            match io.kind() {
                HostUnreachable | NetworkUnreachable if proxied => {
                    return "无法到达系统代理，请检查代理地址和网络路由";
                }
                HostUnreachable | NetworkUnreachable => {
                    return "网络无可用路由，无法直达服务端，请检查网络或系统代理";
                }
                ConnectionRefused if proxied => {
                    return "系统代理拒绝连接，请确认代理已启动并检查端口";
                }
                ConnectionRefused => return "服务端拒绝连接，请检查服务是否运行以及地址和端口",
                InvalidData => return "无法建立安全连接，请检查 HTTPS 证书、域名和系统时间",
                TimedOut => return "连接服务端超时，请检查网络和系统代理",
                _ => {}
            }
        }
        cause = error.source();
    }
    if proxied {
        "无法通过系统代理连接服务端，请检查代理设置和 HTTPS 证书"
    } else {
        "无法直连服务端，请检查域名解析、网络和 HTTPS 证书"
    }
}

// 服务端和反向代理可能返回任意文本。只将已知原因映射为本地提示。
pub async fn pairing_response(
    response: reqwest::Result<reqwest::Response>,
    proxied: bool,
) -> Result<Value> {
    let response = response.map_err(|err| {
        let message = if err.is_timeout() {
            "连接服务端超时，请检查网络和系统代理"
        } else if err.is_connect() {
            connection_error(&err, proxied)
        } else {
            "发送配对请求失败，请检查网络连接"
        };
        anyhow::Error::msg(message)
    })?;
    let status = response.status();
    if status.is_success() {
        return response
            .json()
            .await
            .context("配对接口未返回有效的 JSON，请检查工作台地址和反向代理");
    }
    const CODE: &str =
        "配对码无效、已使用或已过期，请在网页「添加主机」中重新复制命令，在倒计时结束前使用";
    const LIMIT: &str = "配对请求过于频繁，请等待 1 分钟再试";
    let message = match status.as_u16() {
        300..=399 => "配对请求被重定向，请使用工作台的最终地址并检查反向代理",
        400 => {
            let data = response.json::<Value>().await.unwrap_or_default();
            match data["error"].as_str() {
                Some("配对码无效或已过期") => CODE,
                Some("请求过于频繁，请稍后重试") => LIMIT,
                Some("正在重启服务端，请稍后再试") => "服务端正在重启，请稍后重试",
                Some("找不到浏览器") => "原浏览器已失效，请在工作台重新生成配对码",
                Some("设备名称无效") => "主机名称无效，请修改后重试",
                _ => "服务端拒绝了配对请求（HTTP 400），请核对服务端版本和配对信息",
            }
        }
        401 => "配对接口要求登录（HTTP 401），请检查站点访问限制",
        403 => "配对接口拒绝访问（HTTP 403），请检查反向代理规则",
        404 => "找不到配对接口 /api/enroll（HTTP 404），请检查工作台地址",
        405 => "配对接口不接受 POST（HTTP 405），请检查反向代理路径",
        407 => "系统代理要求身份验证，请检查代理设置",
        429 => LIMIT,
        500..=599 => "配对服务暂不可用，请检查服务端和反向代理状态",
        _ => "服务端未接受配对请求，请检查工作台地址和版本",
    };
    bail!(message)
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "lowercase", deny_unknown_fields)]
enum Request {
    Status {},
    Connect {
        url: String,
        proxy: Option<String>,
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
    Run {
        proxy: Option<String>,
    },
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

pub(super) fn hex_groups(text: &str, count: usize, width: usize) -> bool {
    text.len() == count * (width + 1) - 1
        && text
            .split('-')
            .all(|s| s.len() == width && s.bytes().all(|c| c.is_ascii_hexdigit()))
}

impl Request {
    fn proxy(&self) -> Result<Option<Uri>> {
        let (Self::Connect {
            proxy: Some(proxy), ..
        }
        | Self::Run { proxy: Some(proxy) }) = self
        else {
            return Ok(None);
        };
        const INVALID_PROXY: &str = "系统代理地址无效，请检查代理设置";
        let authority: Authority = proxy.parse().context(INVALID_PROXY)?;
        ensure!(
            !proxy.contains('@')
                && !authority.host().is_empty()
                && authority.port_u16().is_some_and(|p| p > 0),
            INVALID_PROXY
        );
        Ok(Some(
            Uri::builder()
                .scheme("http")
                .authority(authority)
                .path_and_query("/")
                .build()
                .context(INVALID_PROXY)?,
        ))
    }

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
                proxy: _,
            } => {
                ensure!(
                    hex_groups(&code, 2, 5) && hex_groups(&verify, 4, 4),
                    "配对码或站点指纹格式有误"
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
            Self::Run { .. } => Action::Run,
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
    let proxy = request.proxy()?;
    let action = request.action()?;
    let persistent = matches!(action, Action::Run | Action::Connect { .. });
    let task = run(
        dir,
        action,
        Default::default(),
        Mode::Desktop(proxy.as_ref()),
    );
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

#[test]
fn unreachable_network_reports_the_selected_route_without_raw_details() {
    let error = io::Error::new(io::ErrorKind::HostUnreachable, "internal-host");
    let direct = connection_error(&error, false);
    let proxied = connection_error(&error, true);
    assert!(direct.contains("无可用路由"));
    assert!(proxied.contains("无法到达系统代理"));
    assert!(!direct.contains("internal-host") && !proxied.contains("internal-host"));
}
