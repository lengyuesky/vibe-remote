//! 只加载编译时内嵌的资源。窗口、菜单和目录选择器均由主线程管理。
use super::{Event, Phase, Proxy};
use anyhow::{Context, Result};
use rfd::{MessageButtons, MessageDialog, MessageDialogResult, MessageLevel};
use rust_embed::RustEmbed;
use serde_json::{Value, json};
use std::{io::Cursor, path::Path};
use tao::{
    dpi::LogicalSize,
    event_loop::EventLoop,
    window::{Window, WindowBuilder},
};
use tray_icon::{
    Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
    menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem},
};
use wry::{NewWindowResponse, WebView, WebViewBuilder, http::Response};

#[derive(RustEmbed)]
#[folder = "../../desktop/dist/"]
struct Assets;

const HOME: &str = "vibe://localhost/index.html";

fn local_page(url: &str) -> bool {
    url == HOME || (cfg!(windows) && url == "http://vibe.localhost/index.html")
}

pub struct View {
    web: WebView,
    pub window: Window,
    pub tray: Option<Tray>,
    #[cfg(target_os = "macos")]
    _menu: Menu,
    _context: wry::WebContext,
}

impl View {
    pub fn new(events: &EventLoop<Event>, dir: &Path) -> Result<Self> {
        let window = WindowBuilder::new()
            .with_title("Vibe Remote")
            .with_inner_size(LogicalSize::new(940, 676))
            .with_min_inner_size(LogicalSize::new(768, 556))
            .build(events)?;
        let proxy = events.create_proxy();
        let mut context = wry::WebContext::new(Some(dir.join("webview")));
        let builder = WebViewBuilder::new_with_web_context(&mut context)
            .with_devtools(false)
            .with_navigation_handler(|url| local_page(&url))
            .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
            .with_custom_protocol("vibe".into(), |_, request| {
                let path = request.uri().path().trim_start_matches('/');
                let Some(asset) = Assets::get(path) else {
                    return Response::builder()
                        .status(404)
                        .body(Vec::new().into())
                        .unwrap();
                };
                let mime = match path.rsplit('.').next() {
                    Some("html") => "text/html; charset=utf-8",
                    Some("js") => "text/javascript",
                    Some("css") => "text/css",
                    Some("woff2") => "font/woff2",
                    Some("png") => "image/png",
                    _ => "application/octet-stream",
                };
                Response::builder()
                    .header("Content-Type", mime)
                    .header("Cache-Control", "no-store")
                    .body(asset.data)
                    .unwrap()
            })
            .with_ipc_handler(move |request| {
                if request.body().len() <= 1024 * 1024
                    && local_page(&request.uri().to_string())
                    && let Ok(call) = serde_json::from_str(request.body())
                {
                    let _ = proxy.send_event(Event::Call(call));
                }
            })
            .with_url(HOME);
        #[cfg(target_os = "linux")]
        let web = {
            use tao::platform::unix::WindowExtUnix;
            use wry::WebViewBuilderExtUnix;
            builder.build_gtk(window.default_vbox().context("无法初始化 GTK 窗口")?)?
        };
        #[cfg(not(target_os = "linux"))]
        let web = builder.build(&window)?;
        let proxy = events.create_proxy();
        MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |event: MenuEvent| {
            let _ = proxy.send_event(Event::Menu(event.id.0));
        })));
        Ok(Self {
            web,
            window,
            tray: None,
            #[cfg(target_os = "macos")]
            _menu: app_menu()?,
            _context: context,
        })
    }

    pub fn show(&self) {
        self.window.set_minimized(false);
        self.window.set_visible(true);
        self.window.set_focus();
    }

    pub fn confirm(&self, action: &str, message: &str) -> bool {
        self.show();
        let answer = MessageDialog::new()
            .set_parent(&self.window)
            .set_level(MessageLevel::Warning)
            .set_title(action)
            .set_description(message)
            .set_buttons(MessageButtons::OkCancelCustom(action.into(), "取消".into()))
            .show();
        answer == MessageDialogResult::Custom(action.into()) || answer == MessageDialogResult::Ok
    }

    pub fn reply(&self, id: u64, result: Result<Value>) {
        if id == 0 {
            return;
        }
        let (value, error) = match result {
            Ok(value) => (value, Value::Null),
            Err(error) => (Value::Null, json!(error.to_string())),
        };
        let _ = self
            .web
            .evaluate_script(&format!("window.__vibeReply?.({id},{value},{error})"));
    }

    pub fn render(&self, state: &super::State) {
        if let Some(tray) = &self.tray {
            let phase = state.phase;
            tray.status.set_text(phase.label());
            tray.connection.set_text(if phase.running() {
                "断开连接"
            } else {
                "连接主机"
            });
            tray.connection.set_enabled(
                (phase.running() && !state.update_locks_stop())
                    || (phase == Phase::Idle && !state.working && !state.update.installing),
            );
            tray.workbench.set_enabled(!state.config.is_null());
        }
        let _ = self
            .web
            .evaluate_script(&format!("window.__vibeChange?.({})", json!(state)));
    }
}

#[cfg(target_os = "macos")]
fn app_menu() -> Result<Menu> {
    use PredefinedMenuItem as Item;
    use tray_icon::menu::{
        Submenu,
        accelerator::{Accelerator, Code, Modifiers},
    };
    let quit = MenuItem::with_id(
        "quit",
        "退出 Vibe Remote",
        true,
        Some(Accelerator::new(Modifiers::META, Code::KeyQ)),
    );
    let menu = Menu::with_items(&[
        &Submenu::with_items("Vibe Remote", true, &[&Item::hide(None), &quit])?,
        &Submenu::with_items(
            "编辑",
            true,
            &[
                &Item::undo(None),
                &Item::redo(None),
                &Item::separator(),
                &Item::cut(None),
                &Item::copy(None),
                &Item::paste(None),
                &Item::select_all(None),
            ],
        )?,
        &Submenu::with_items(
            "窗口",
            true,
            &[&Item::minimize(None), &Item::close_window(None)],
        )?,
    ])?;
    menu.init_for_nsapp();
    Ok(menu)
}

pub struct Tray {
    _icon: TrayIcon,
    status: MenuItem,
    connection: MenuItem,
    workbench: MenuItem,
}

impl Tray {
    pub fn new(proxy: Proxy) -> Result<Self> {
        let image = Assets::get("icon-192.png").context("缺少桌面图标")?;
        let mut reader = png::Decoder::new(Cursor::new(image.data)).read_info()?;
        let mut pixels = vec![0; reader.output_buffer_size().context("图标过大")?];
        let info = reader.next_frame(&mut pixels)?;
        let icon = Icon::from_rgba(pixels, info.width, info.height)?;
        let status = MenuItem::new("正在读取", false, None);
        let connection = MenuItem::with_id("connection", "连接主机", false, None);
        let workbench = MenuItem::with_id("open-workbench", "打开工作台", false, None);
        let menu = Menu::with_items(&[
            &status,
            &MenuItem::with_id("show", "显示主窗口", true, None),
            &PredefinedMenuItem::separator(),
            &connection,
            &workbench,
            &PredefinedMenuItem::separator(),
            &MenuItem::with_id("quit", "退出 Vibe Remote", true, None),
        ])?;
        TrayIconEvent::set_event_handler(Some(move |event| {
            if matches!(
                event,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
            ) {
                let _ = proxy.send_event(Event::Show);
            }
        }));
        let tray = TrayIconBuilder::new()
            .with_tooltip("Vibe Remote")
            .with_icon(icon)
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .build()?;
        Ok(Self {
            _icon: tray,
            status,
            connection,
            workbench,
        })
    }
}
