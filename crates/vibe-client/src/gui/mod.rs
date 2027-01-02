//! 系统 WebView、托盘和接入端生命周期。主线程串行处理窗口操作和后台结果。
mod host;
mod native;
mod state;
mod updates;

use anyhow::{Context, Result, ensure};
use native::{Tray, View};
use serde::Deserialize;
use serde_json::{Value, json};
use state::{Phase, State};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::ExitCode,
    time::Duration,
};
use tao::{
    event::{Event as WindowMessage, StartCause, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy},
    platform::run_return::EventLoopExtRunReturn,
};
use tokio::sync::mpsc;
use vibe_protocol::{private_dir, save_private};

type Proxy = EventLoopProxy<Event>;
#[derive(Deserialize)]
struct Call {
    id: u64,
    method: String,
    payload: Value,
}

enum Event {
    Call(Call),
    Menu(String),
    Show,
    Output(Value),
    Finished(Result<()>),
    Check,
    Checked(Result<Option<updates::Release>>, bool),
    Prepared(Result<updates::Prepared>),
    Installed(Result<()>, bool),
}

struct Child {
    action: &'static str,
    reply: u64,
    control: mpsc::UnboundedSender<host::Control>,
    remote_check: Option<u64>,
}

impl Child {
    fn reply_update(&self, id: u64, result: Value) {
        let _ = self.control.send(host::Control::UpdateReply(id, result));
    }
}

struct App {
    dir: PathBuf,
    settings: PathBuf,
    proxy: Proxy,
    view: View,
    state: State,
    child: Option<Child>,
    prepared: Option<updates::Prepared>,
    reconnect: bool,
    quitting: bool,
}

impl App {
    fn launch(&mut self, action: &'static str, mut request: Value, reply: u64) {
        let s = &mut self.state;
        let url = match action {
            "run" => s.config["url"].as_str(),
            "connect" => request["url"].as_str(),
            _ => None,
        }
        .map(str::to_owned);
        s.working = true;
        s.error.clear();
        s.tools = host::tools();
        if url.is_some() {
            s.phase = Phase::Starting;
            s.log(
                if action == "run" {
                    "正在连接服务端"
                } else {
                    "正在验证配对信息"
                },
                "info",
            );
        } else if action == "status" {
            s.phase = Phase::Loading;
        }
        request["action"] = json!(action);
        if url.is_some() {
            request["managed"] = json!(true);
        }
        let control = host::launch(self.dir.clone(), request, url, self.proxy.clone());
        self.child = Some(Child {
            action,
            reply,
            control,
            remote_check: None,
        });
    }

    fn stop(&mut self, quit: bool) -> bool {
        if self.state.update_locks_stop() {
            self.view.show();
            return false;
        }
        if self.state.active_tasks && self.state.phase != Phase::Stopping {
            let action = if quit { "退出应用" } else { "断开连接" };
            if !self.view.confirm(
                action,
                &format!("仍有任务或终端正在运行。{action}会中断任务并关闭终端，请先保存工作。"),
            ) {
                return false;
            }
        }
        self.quitting |= quit;
        if self.prepared.take().is_some() {
            // 等待任务结束时用户明确选择了断开或退出，不再重连。
            self.state.update.installing = false;
            self.state.update.ready = false;
        }
        if let Some(child) = &self.child
            && self.state.phase != Phase::Stopping
        {
            self.state.phase = Phase::Stopping;
            self.state.working = true;
            let _ = child.control.send(host::Control::Stop);
        }
        true
    }

    fn check(&mut self, automatic: bool) -> bool {
        let update = &mut self.state.update;
        if update.installing || update.checking || update.pending || (automatic && !update.auto) {
            return false;
        }
        update.checking = true;
        update.error.clear();
        let proxy = self.proxy.clone();
        tokio::spawn(async move {
            let _ = proxy.send_event(Event::Checked(updates::check().await, automatic));
        });
        true
    }

    // 工作台只能请求检查或确认当前版本，不接受远端指定的下载源和自动更新设置。
    fn remote_update(&mut self, id: u64, data: &Value) -> Option<Value> {
        if self.quitting || !matches!(self.state.phase, Phase::Online | Phase::Retrying) {
            return Some(json!({"error":"客户端连接状态已变化，请重新检查"}));
        }
        if !updates::packaged() {
            return Some(json!({"error":"请使用解压后的正式桌面应用进行更新"}));
        }
        match data["op"].as_str() {
            Some("check") if self.state.update.installing || self.state.update.pending => {
                let note = if self.state.activity_reason.is_empty() {
                    "客户端正在更新，安装后将自动重启并重连".to_owned()
                } else {
                    format!(
                        "客户端等待更新：{}。处理完成后自动安装并重连",
                        self.state.activity_reason
                    )
                };
                Some(json!({"current":vibe_protocol::VERSION,"available":false,"note":note}))
            }
            Some("check") if self.check(false) => {
                self.child.as_mut()?.remote_check = Some(id);
                None
            }
            Some("install") if !self.state.update.matches_version(&data["version"]) => {
                Some(json!({"error":"目标版本已变化，请重新检查客户端更新"}))
            }
            Some("install") if self.install() => {
                self.state.log("管理员已从工作台发起客户端更新", "info");
                Some(json!({"current":vibe_protocol::VERSION, "available":false,
                    "note":"客户端已接受更新请求，校验通过后将自动重启并重连"}))
            }
            Some("install") if !self.state.activity_reason.is_empty() => {
                Some(json!({"error":format!("暂不能手动安装：{}",self.state.activity_reason)}))
            }
            _ => Some(json!({"error":"客户端正在更新或编辑设置，请稍后重试"})),
        }
    }

    fn install(&mut self) -> bool {
        if self.quitting || !self.state.can_prepare() {
            return false;
        }
        let update = &mut self.state.update;
        let Some(release) = update.release.clone() else {
            return false;
        };
        update.pending = false;
        update.error.clear();
        update.installing = true;
        let proxy = self.proxy.clone();
        tokio::spawn(async move {
            let _ = proxy.send_event(Event::Prepared(updates::prepare(release).await));
        });
        true
    }

    fn replace(&self, package: updates::Prepared, reconnect: bool) {
        let dir = self.dir.clone();
        let proxy = self.proxy.clone();
        tokio::task::spawn_blocking(move || {
            let result = package.install(&dir, reconnect);
            let _ = proxy.send_event(Event::Installed(result, reconnect));
        });
    }

    fn resume(&mut self) {
        if !self.quitting && self.child.is_none() && self.state.phase == Phase::Idle {
            self.launch("run", json!({}), 0);
        }
    }

    fn invoke(&mut self, id: u64, method: &str, payload: Value) -> Result<Option<Value>> {
        let s = &mut self.state;
        let free = self.child.is_none() && !s.update.installing;
        let idle = free && s.phase == Phase::Idle;
        let pairable = free && matches!(s.phase, Phase::Unpaired | Phase::Idle);
        let ok = match method {
            "snapshot" => return Ok(Some(json!(s))),
            "preview" => {
                let public = payload
                    .as_str()
                    .and_then(host::pairing)
                    .map(|p| json!({"url":p["url"],"verify":p["verify"]}));
                return Ok(Some(json!(public)));
            }
            "show" => {
                self.view.show();
                true
            }
            "quit" => self.stop(true),
            "open-workbench" => s.config["url"].as_str().is_some_and(host::open),
            "editing" => {
                s.editing = payload.as_bool().context("无效的编辑状态")?;
                true
            }
            "check-update" => self.check(false),
            "install-update" => self.install(),
            "auto-update" if !s.update.installing => {
                let enabled = payload.as_bool().context("无法识别更新设置")?;
                save_private(&self.settings, &serde_json::to_vec(&enabled)?)
                    .context("无法保存更新设置")?;
                s.update.auto = enabled;
                s.update.pending = false;
                if enabled {
                    self.check(true);
                }
                true
            }
            "folders" if pairable => {
                let paths: Vec<_> = rfd::FileDialog::new()
                    .set_parent(&self.view.window)
                    .set_title("选择要授权的项目目录")
                    .pick_folders()
                    .unwrap_or_default()
                    .into_iter()
                    .filter_map(|p| p.into_os_string().into_string().ok())
                    .collect();
                s.selected.extend(paths.iter().cloned());
                return Ok(Some(json!(paths)));
            }
            "refresh" if free => {
                self.launch("status", json!({}), id);
                return Ok(None);
            }
            "start" if idle => {
                self.launch("run", json!({}), 0);
                true
            }
            "stop" if s.phase.running() => self.stop(false),
            "configure" if idle => {
                let access = s.access(&payload, false)?;
                self.launch("configure", access, id);
                return Ok(None);
            }
            "connect" if pairable => {
                let mut request = payload["command"]
                    .as_str()
                    .and_then(host::pairing)
                    .context("请检查配对命令")?;
                let name = payload["name"].as_str().unwrap_or_default().trim();
                ensure!(
                    !name.is_empty() && name.len() <= 200 && !name.contains(char::is_control),
                    "请检查主机名称"
                );
                let access = s.access(&payload, true)?;
                if idle && !self.view.confirm("重新配对", &format!(
                    "确定要将这台电脑配对到 {}？\n配对后将替换本机身份、目录和额外程序设置，请在原工作台移除旧主机。",
                    request["url"].as_str().unwrap_or_default())) {
                    return Ok(Some(json!(false)));
                }
                request["name"] = json!(name);
                request["replace"] = json!(idle);
                request["roots"] = access["roots"].clone();
                request["shell"] = access["shell"].clone();
                self.launch("connect", request, 0);
                true
            }
            _ => false,
        };
        Ok(Some(json!(ok)))
    }

    fn handle(&mut self, event: Event) {
        match event {
            Event::Call(Call {
                id,
                method,
                payload,
            }) => {
                if let Some(reply) = self.invoke(id, &method, payload).transpose() {
                    self.view.reply(id, reply);
                }
                if matches!(
                    method.as_str(),
                    "snapshot" | "preview" | "open-workbench" | "folders"
                ) {
                    return;
                }
            }
            Event::Menu(method) => {
                let method = match method.as_str() {
                    "connection" if self.state.phase.running() => "stop",
                    "connection" => "start",
                    other => other,
                };
                let _ = self.invoke(0, method, Value::Null);
            }
            Event::Show => self.view.show(),
            Event::Output(data) if data["event"] == "update" => {
                if let Some(id) = data["id"].as_u64() {
                    let result = self.remote_update(id, &data);
                    if let (Some(child), Some(reply)) = (&self.child, result) {
                        child.reply_update(id, reply);
                    }
                }
            }
            Event::Output(data) => {
                if let Some(child) = &self.child {
                    self.state.output(data, child.action);
                }
            }
            Event::Finished(result) => {
                if let Some(child) = self.child.take() {
                    let stopped = result.is_ok() && self.prepared.is_some();
                    if stopped {
                        self.state.phase = Phase::Stopping;
                    }
                    self.state.finish(child.action, result);
                    self.view
                        .reply(child.reply, Ok(json!(self.state.error.is_empty())));
                    if let Some(package) = self.prepared.take() {
                        if stopped {
                            self.replace(package, true);
                        } else {
                            self.state.update.failed("接入端未正常退出，已取消更新");
                            self.resume();
                        }
                    } else if child.action == "status" && std::mem::take(&mut self.reconnect) {
                        self.resume();
                    }
                }
            }
            Event::Check => {
                self.check(true);
            }
            Event::Checked(result, automatic) => {
                if let Some(child) = &mut self.child
                    && let Some(id) = child.remote_check.take()
                {
                    child.reply_update(id, updates::report(&result));
                }
                self.state.update.checked(result, automatic);
            }
            Event::Prepared(result) => match result {
                Err(err) => self.state.update.failed(err),
                Ok(package) => {
                    self.state.update.ready = true;
                    if let Some(child) = &self.child {
                        // 等 Finished 确认接入端退出并释放 run.lock，再替换应用。
                        if child.control.send(host::Control::Update).is_ok() {
                            self.prepared = Some(package);
                        } else {
                            self.state.update.failed("无法通知接入端，已取消更新");
                        }
                    } else {
                        self.replace(package, false);
                    }
                }
            },
            Event::Installed(result, reconnect) => match result {
                Ok(()) => self.quitting = true,
                Err(err) => {
                    self.state.update.failed(err);
                    if reconnect {
                        self.resume();
                    }
                }
            },
        }
        if self.state.update.pending {
            self.install();
        }
        self.view.render(&self.state);
    }
}

// 与命令行的 run.lock 分离，第二个窗口只通知主实例显示，不传递参数或接入请求。
fn instance(dir: &Path) -> Result<Option<fs::File>> {
    let lock = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("window.lock"))?;
    let restarting = env::var_os(updates::RESTART).is_some();
    for _ in 0..100 {
        match lock.try_lock() {
            Ok(()) => return Ok(Some(lock)),
            Err(fs::TryLockError::Error(err)) => return Err(err.into()),
            Err(fs::TryLockError::WouldBlock) if restarting => {
                std::thread::sleep(Duration::from_millis(100))
            }
            Err(fs::TryLockError::WouldBlock) => break,
        }
    }
    save_private(&dir.join("show"), b"")?;
    Ok(None)
}

pub fn start() -> Result<ExitCode> {
    let dir = private_dir(env::var_os("VIBE_DATA_DIR").map(PathBuf::from), "client")?;
    let desktop = private_dir(Some(dir.join("desktop")), "desktop")?;
    let Some(_lock) = instance(&desktop)? else {
        return Ok(ExitCode::SUCCESS);
    };
    let settings = desktop.join("auto-update.json");
    let auto = match fs::read(&settings) {
        Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or(false),
        Err(e) => e.kind() == std::io::ErrorKind::NotFound && updates::packaged(),
    };
    let mut events = EventLoopBuilder::<Event>::with_user_event().build();
    let proxy = events.create_proxy();
    let mut app = App {
        dir,
        settings,
        proxy: proxy.clone(),
        state: State::new(auto),
        view: View::new(&events, &desktop)?,
        child: None,
        prepared: None,
        reconnect: env::var(updates::RESTART).as_deref() == Ok(updates::RECONNECT),
        quitting: false,
    };
    tokio::spawn(async move {
        let show = desktop.join("show");
        let mut timer = tokio::time::interval(Duration::from_secs(6 * 3600));
        timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                _ = timer.tick() => if proxy.send_event(Event::Check).is_err() { break; },
                _ = tokio::time::sleep(Duration::from_secs(1)) => {
                    if show.exists() && fs::remove_file(&show).is_ok() && proxy.send_event(Event::Show).is_err() { break; }
                }
            }
        }
    });
    events.run_return(|event, _, flow| {
        *flow = ControlFlow::Wait;
        match event {
            WindowMessage::NewEvents(StartCause::Init) => {
                app.view.tray = Tray::new(app.proxy.clone()).ok();
                app.state.tray = app.view.tray.is_some();
                app.launch("status", json!({}), 0);
            }
            WindowMessage::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                if app.state.tray {
                    app.view.window.set_visible(false);
                } else {
                    app.handle(Event::Menu("quit".into()));
                }
            }
            WindowMessage::Reopen { .. } => app.view.show(),
            WindowMessage::UserEvent(event) => app.handle(event),
            _ => {}
        }
        if app.quitting && app.child.is_none() {
            *flow = ControlFlow::Exit;
        }
    });
    Ok(ExitCode::SUCCESS)
}
