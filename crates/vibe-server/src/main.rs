mod api;
mod push;
mod relay;
mod store;
mod two_factor;

use anyhow::{Result, ensure};
use axum::{
    Router,
    extract::{DefaultBodyLimit, Request},
    http::{HeaderMap, HeaderValue, StatusCode, Uri},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use clap::Parser;
use std::{
    net::SocketAddr,
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};
use store::Store;
use vibe_protocol::{
    lock_dir, private_dir,
    update::{UpdateOptions, Updater},
};

pub(crate) const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Parser)]
#[command(version, about = "Vibe Remote · 私有开发工作台与消息中继")]
struct Options {
    #[arg(long, env = "VIBE_LISTEN", default_value = "127.0.0.1:8787")]
    listen: SocketAddr,
    #[arg(long, env = "VIBE_DATA_DIR")]
    data_dir: Option<PathBuf>,
    /// 对外站点根地址，反向代理时设置为外部 HTTPS 地址
    #[arg(long, env = "VIBE_ORIGIN")]
    origin: Option<String>,
    #[arg(long, requires = "tls_key")]
    tls_cert: Option<PathBuf>,
    #[arg(long, requires = "tls_cert")]
    tls_key: Option<PathBuf>,
    #[arg(
        long,
        env = "VIBE_PUSH_CONTACT",
        default_value = "mailto:admin@localhost"
    )]
    push_contact: String,
    #[command(flatten)]
    updates: UpdateOptions,
}

#[derive(Clone)]
struct App {
    store: Arc<Mutex<Store>>,
    origin: String,
    deployment: serde_json::Value,
    push: Arc<push::Push>,
    updates: Updater,
}
impl App {
    fn lock(&self) -> MutexGuard<'_, Store> {
        self.store.lock().expect("store lock")
    }
    fn same_origin(&self, h: &HeaderMap) -> bool {
        h.get("origin")
            .is_some_and(|v| v.as_bytes() == self.origin.as_bytes())
    }
}

#[cfg(web_built)]
#[derive(rust_embed::RustEmbed)]
#[folder = "../../web/dist/"]
struct Web;

async fn assets(uri: Uri) -> Response {
    #[cfg(web_built)]
    {
        let path = uri.path().trim_start_matches('/');
        let path = if path.is_empty() { "index.html" } else { path };
        if let Some(asset) = Web::get(path) {
            let mime = mime_guess::from_path(path).first_or_octet_stream();
            let cache = if path.starts_with("assets/") {
                "public,max-age=31536000,immutable"
            } else {
                "no-cache"
            };
            return (
                [("content-type", mime.as_ref()), ("cache-control", cache)],
                asset.data.into_owned(),
            )
                .into_response();
        }
        StatusCode::NOT_FOUND.into_response()
    }
    #[cfg(not(web_built))]
    {
        let _ = uri;
        (
            StatusCode::SERVICE_UNAVAILABLE,
            "请构建网页后重新编译服务端，或通过 Vite 开发地址访问。",
        )
            .into_response()
    }
}

async fn headers(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    let h = response.headers_mut();
    h.insert(
        "x-content-type-options",
        HeaderValue::from_static("nosniff"),
    );
    h.insert("referrer-policy", HeaderValue::from_static("no-referrer"));
    h.insert("content-security-policy",HeaderValue::from_static("default-src 'self'; base-uri 'none'; frame-ancestors 'none'; object-src 'none'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; font-src 'self' data:; img-src 'self' blob: data:; connect-src 'self'; worker-src 'self' blob:; form-action 'self'"));
    response
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt().with_target(false).init();
    let mut opt = Options::parse();
    let dir = private_dir(opt.data_dir.take(), "server")?;
    let _guard = lock_dir(&dir)?;
    let result = run(opt, dir.clone()).await;
    if result.is_err() {
        vibe_protocol::update::rollback_on_error(&dir, "vibe-server")?;
    }
    result
}

async fn run(opt: Options, dir: PathBuf) -> Result<()> {
    let scheme = if opt.tls_cert.is_some() {
        "https"
    } else {
        "http"
    };
    let address = if opt.listen.ip().is_unspecified() {
        format!("127.0.0.1:{}", opt.listen.port())
    } else {
        opt.listen.to_string()
    };
    let origin = opt
        .origin
        .unwrap_or_else(|| format!("{scheme}://{address}"));
    let site = url::Url::parse(&origin)?;
    vibe_protocol::check_url(&site)?;
    ensure!(site.path() == "/", "请使用独立域名或端口");
    let origin = site.origin().ascii_serialization();
    let (store, setup) = Store::new(&dir)?;
    if let Some(secret) = setup {
        println!("首次设置（仅限本人使用） {origin}/#setup={secret}");
    }
    let updates = Updater::new(&dir, "vibe-server", SERVER_VERSION, opt.updates)?;
    let state = App {
        store: Arc::new(Mutex::new(store)),
        origin: origin.clone(),
        deployment: serde_json::json!({
            "origin":origin,"listen":opt.listen.to_string(),
            "tls":opt.tls_cert.is_some(),"dataDir":dir.to_string_lossy()
        }),
        push: Arc::new(push::Push::open(&dir, opt.push_contact)?),
        updates,
    };
    let background = state.clone();
    tokio::spawn(async move {
        let mut timer = tokio::time::interval(Duration::from_secs(2));
        loop {
            timer.tick().await;
            background.lock().expire();
        }
    });
    let app = Router::new()
        .route("/api/{action}", post(api::http))
        .route("/ws", get(relay::upgrade))
        .route(
            "/api/assets",
            get(|| async {
                #[cfg(web_built)]
                let files: Vec<String> = Web::iter()
                    .filter(|s| s.starts_with("assets/"))
                    .map(|s| format!("/{s}"))
                    .collect();
                #[cfg(not(web_built))]
                let files = Vec::<String>::new();
                axum::Json(files)
            }),
        )
        .route("/healthz", get(|| async { "ok" }))
        .fallback(get(assets))
        .layer(DefaultBodyLimit::max(128 * 1024))
        .layer(middleware::from_fn(headers))
        .with_state(state);
    println!("Vibe Remote {} · {origin}", SERVER_VERSION);
    if let (Some(cert), Some(key)) = (opt.tls_cert, opt.tls_key) {
        let tls = axum_server::tls_rustls::RustlsConfig::from_pem_file(cert, key).await?;
        let listener = std::net::TcpListener::bind(opt.listen)?;
        listener.set_nonblocking(true)?;
        let server = axum_server::from_tcp_rustls(listener, tls)?;
        vibe_protocol::update::ready(&dir)?;
        server.serve(app.into_make_service()).await?;
    } else {
        let listener = tokio::net::TcpListener::bind(opt.listen).await?;
        vibe_protocol::update::ready(&dir)?;
        axum::serve(listener, app).await?;
    }
    Ok(())
}
