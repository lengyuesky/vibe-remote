use crate::{Config, Mode, Site, desktop, runtime::Runtime, validate_authority};
use anyhow::{Context, Result, bail, ensure};
use futures_util::{SinkExt, StreamExt};
use hyper_util::client::legacy::connect::{HttpConnector, proxy::Tunnel as ProxyTunnel};
use serde_json::{Value, json};
use std::{collections::HashMap, path::Path, sync::Arc, time::Duration};
use tokio::sync::{broadcast, mpsc};
use tokio_tungstenite::{
    client_async_tls, connect_async,
    tungstenite::{Message, client::IntoClientRequest},
};
use tower_service::Service;
use vibe_crypto::Tunnel;
use vibe_protocol::{
    AccessGrant, Command, Grant, MAX_FRAME, MIN_PROTOCOL, PROTOCOL, Wire, access_payload,
    check_url, digest, id, save_private, verify,
};

#[cfg(test)]
mod tests;

type Responses = mpsc::Sender<(String, Value)>;
struct Client {
    channel: Tunnel,
    access: AccessGrant,
    queue: mpsc::Sender<Command>,
}

// Called only after the site's signature over the entire list has been verified.
fn trusted(dir: &Path, cfg: &Config, access: &AccessGrant) -> bool {
    let g = &access.grant;
    if !g.valid() {
        return false;
    }
    if access.admin {
        return true;
    }
    if g.signature == "local" {
        let file = dir.join(format!("trust-{}.json", digest(&g.browser)));
        return std::fs::read(file)
            .ok()
            .and_then(|b| serde_json::from_slice::<Grant>(&b).ok())
            .is_some_and(|local| {
                local.key == g.key
                    && local.browser == g.browser
                    && local.signer == g.signer
                    && local.expires == g.expires
            });
    }
    g.verify(&access.issuer, &cfg.id, &cfg.key).is_ok()
}

struct AccessSync {
    challenge: String,
    sequence: u64,
}

impl AccessSync {
    fn new() -> Self {
        Self {
            challenge: id(),
            sequence: 0,
        }
    }

    fn accept(
        &mut self,
        dir: &Path,
        cfg: &mut Config,
        authority: String,
        signature: &str,
        grants: Vec<AccessGrant>,
    ) -> Result<HashMap<String, AccessGrant>> {
        match &cfg.site {
            Site::Authority(key) => ensure!(key == &authority, "站点身份已改变，请核对后重新配对"),
            Site::Legacy(_) => validate_authority(&authority)?,
        }
        let next = self
            .sequence
            .checked_add(1)
            .context("授权列表序号超出范围")?;
        let challenge = format!("{}:{next}", self.challenge);
        let payload = access_payload(&cfg.id, &cfg.key, &challenge, &grants)?;
        verify(&authority, &payload, signature).context("站点授权签名无效")?;

        // Legacy bindings have no site key. Pin it once, over the existing
        // authenticated connection, before allowing any browser to connect.
        if matches!(cfg.site, Site::Legacy(_)) {
            let legacy = std::mem::replace(&mut cfg.site, Site::Authority(authority));
            let persist =
                || save_private(&dir.join("client.json"), &serde_json::to_vec_pretty(cfg)?);
            if let Err(e) = persist() {
                cfg.site = legacy;
                return Err(e.context("无法保存站点身份，请检查接入端数据目录"));
            }
        }
        self.sequence = next;
        Ok(grants
            .into_iter()
            .filter(|a| trusted(dir, cfg, a))
            .map(|a| (a.grant.browser.clone(), a))
            .collect())
    }
}

fn start_queue(
    peer: String,
    admin: bool,
    rt: Arc<Runtime>,
    responses: Responses,
) -> mpsc::Sender<Command> {
    let (tx, mut rx) = mpsc::channel::<Command>(128);
    tokio::spawn(async move {
        let slots = Arc::new(tokio::sync::Semaphore::new(8));
        while let Some(cmd) = rx.recv().await {
            if rx.is_closed() {
                break;
            }
            // Keep terminal keys, approvals and lifecycle actions ordered. Slow workspace
            // reads and Git requests can progress independently of this connection.
            if matches!(
                cmd.method.split('.').next(),
                Some("fs" | "git" | "project" | "history" | "host")
            ) {
                let Ok(permit) = slots.clone().acquire_owned().await else {
                    break;
                };
                if rx.is_closed() {
                    break;
                }
                let (rt, peer, out) = (rt.clone(), peer.clone(), responses.clone());
                tokio::spawn(async move {
                    let _permit = permit;
                    execute(&rt, &peer, admin, cmd, &out).await;
                });
            } else {
                execute(&rt, &peer, admin, cmd, &responses).await;
            }
        }
        rt.agents.disconnect(&peer).await;
    });
    tx
}
async fn execute(rt: &Runtime, peer: &str, admin: bool, cmd: Command, out: &Responses) {
    let id = cmd.id.clone();
    let response = rt
        .handle(peer, admin, cmd)
        .await
        .unwrap_or_else(|e| json!({"id":id,"type":"reply","error":e.to_string()}));
    let _ = out.send((peer.to_string(), response)).await;
}

struct Router<'a> {
    dir: &'a Path,
    cfg: &'a mut Config,
    sync: AccessSync,
    mode: Mode<'a>,
    rt: Arc<Runtime>,
    peers: HashMap<String, Client>,
    grants: HashMap<String, AccessGrant>,
    responses: Responses,
    wire: mpsc::Sender<Wire>,
}
impl Router<'_> {
    async fn send(&self, packet: Wire) -> Result<()> {
        self.wire.send(packet).await.context("中继连接已关闭")
    }
    async fn reply(&mut self, peer: &str, value: &Value) -> Result<()> {
        let Some(client) = self.peers.get_mut(peer) else {
            return Ok(());
        };
        if !client.access.grant.valid() {
            self.peers.remove(peer);
            return Ok(());
        }
        let mut body = serde_json::to_string(value)?;
        if body.len() > 4 * 1024 * 1024 {
            body = json!({"type":"reply","id":value["id"],"error":"结果超过通道上限，请缩小范围"})
                .to_string();
        }
        let data = client.channel.seal(&body).map_err(anyhow::Error::msg)?;
        self.send(Wire::Frame {
            host: self.cfg.id.clone(),
            peer: peer.into(),
            hello: false,
            data,
        })
        .await
    }
    async fn receive(&mut self, msg: Wire) -> Result<()> {
        match msg {
            Wire::Welcome { protocol, .. } => {
                ensure!(
                    (MIN_PROTOCOL..=PROTOCOL).contains(&protocol),
                    "服务端需要其他协议版本"
                );
            }
            Wire::Sync {
                grants,
                authority,
                signature,
            } => {
                self.grants = self
                    .sync
                    .accept(self.dir, self.cfg, authority, &signature, grants)?;
                self.peers
                    .retain(|_, c| self.grants.get(&c.access.grant.browser) == Some(&c.access));
                if self.sync.sequence == 1 {
                    self.rt.log("已连接服务端");
                    tracing::info!("已连接服务端");
                    if self.mode != Mode::Cli {
                        desktop::emit(json!({"event":"online"}))?;
                    }
                }
            }
            Wire::Leave { peer } => {
                self.peers.remove(&peer);
            }
            Wire::Frame {
                host,
                peer,
                data,
                hello,
            } if host == self.cfg.id => {
                let Some((id, _)) = peer.split_once('.') else {
                    return Ok(());
                };
                let Some(access) = self.grants.get(id).filter(|a| a.grant.valid()) else {
                    self.peers.remove(&peer);
                    return Ok(());
                };
                if hello {
                    if self.peers.contains_key(&peer) {
                        return Ok(());
                    }
                    let context = format!("vibe-v1|{peer}|{host}");
                    let Ok(mut channel) =
                        Tunnel::new(&self.cfg.secret, &access.grant.key, &context, false)
                    else {
                        return Ok(());
                    };
                    let Ok(answer) = channel.step(&data) else {
                        return Ok(());
                    };
                    let queue = start_queue(
                        peer.clone(),
                        access.admin,
                        self.rt.clone(),
                        self.responses.clone(),
                    );
                    self.peers.insert(
                        peer.clone(),
                        Client {
                            channel,
                            access: access.clone(),
                            queue,
                        },
                    );
                    self.send(Wire::Frame {
                        host,
                        peer,
                        data: answer,
                        hello: true,
                    })
                    .await?;
                } else if let Some(client) = self.peers.get_mut(&peer) {
                    let Ok(plain) = client.channel.open(&data) else {
                        self.peers.remove(&peer);
                        return Ok(());
                    };
                    let Ok(cmd) = serde_json::from_str::<Command>(&plain) else {
                        return Ok(());
                    };
                    let id = cmd.id.clone();
                    let status = if client.queue.try_send(cmd).is_ok() {
                        json!({"type":"reply","id":id,"accepted":true})
                    } else {
                        json!({"type":"reply","id":id,"error":"该连接仍有大量命令待处理"})
                    };
                    self.reply(&peer, &status).await?;
                }
            }
            _ => {}
        }
        Ok(())
    }
    async fn broadcast(&mut self, event: &Value) -> Result<()> {
        if event["type"] == "notify"
            && let Some(kind) = event["kind"].as_str()
        {
            self.send(Wire::Notify { kind: kind.into() }).await?;
        }
        let peers = self.peers.keys().cloned().collect::<Vec<_>>();
        for peer in peers {
            self.reply(&peer, event).await?;
        }
        Ok(())
    }
}

async fn connection(dir: &Path, cfg: &mut Config, rt: Arc<Runtime>, mode: Mode<'_>) -> Result<()> {
    let mut url = url::Url::parse(&cfg.url)?;
    check_url(&url)?;
    ensure!(
        url.origin().ascii_serialization() == cfg.url,
        "本机绑定的服务端地址无效"
    );
    let scheme = if url.scheme() == "https" { "wss" } else { "ws" };
    url.set_scheme(scheme)
        .map_err(|_| anyhow::anyhow!("无效的连接协议"))?;
    url.set_path("/ws");
    url.set_query(Some(&format!("min={MIN_PROTOCOL}&max={PROTOCOL}")));
    let mut request = url.as_str().into_client_request()?;
    let sync = AccessSync::new();
    request
        .headers_mut()
        .insert("x-vibe-challenge", sync.challenge.parse()?);
    request
        .headers_mut()
        .insert("x-vibe-version", vibe_protocol::VERSION.parse()?);
    request
        .headers_mut()
        .insert("authorization", format!("Bearer {}", cfg.token).parse()?);
    let connect = async {
        if let Mode::Desktop(Some(proxy)) = mode {
            ensure!(scheme == "wss", "本地工作台不使用代理");
            // CONNECT 只携带目标主机和端口。绑定凭据在与目标站点完成 TLS 后发送。
            let mut tunnel = ProxyTunnel::new(proxy.clone(), HttpConnector::new());
            let stream = tunnel
                .call(request.uri().clone())
                .await
                .context("系统代理无法建立到服务端的连接，请检查代理设置")?;
            return Ok::<_, anyhow::Error>(client_async_tls(request, stream.into_inner()).await);
        }
        Ok(connect_async(request).await)
    };
    let (socket, _) = match tokio::time::timeout(Duration::from_secs(20), connect)
        .await
        .context("连接服务端超时，请检查网络和代理设置")??
    {
        Err(tokio_tungstenite::tungstenite::Error::Http(reply)) if mode != Mode::Cli => {
            bail!(match reply.status().as_u16() {
                401 | 403 => "服务端拒绝连接，请核对主机绑定",
                426 => "协议版本不兼容，请升级服务端或桌面应用",
                _ => "无法连接服务端，请检查站点地址和代理设置",
            });
        }
        Err(tokio_tungstenite::tungstenite::Error::Io(err)) if mode != Mode::Cli => {
            bail!(desktop::connection_error(
                &err,
                matches!(mode, Mode::Desktop(Some(_)))
            ));
        }
        Err(tokio_tungstenite::tungstenite::Error::Http(reply))
            if reply.status().as_u16() == 426 =>
        {
            let hint = reply
                .body()
                .as_deref()
                .and_then(|v| std::str::from_utf8(v).ok())
                .unwrap_or("请升级服务端或接入端");
            bail!(
                "接入端 {} 协议 {MIN_PROTOCOL}–{PROTOCOL}，{hint}",
                vibe_protocol::VERSION
            )
        }
        result => result?,
    };
    let (mut sink, mut stream) = socket.split();
    let (wire, mut output) = mpsc::channel::<Wire>(128);
    let (responses, mut replies) = mpsc::channel(128);
    let mut events = rt.events.subscribe();
    let mut router = Router {
        dir,
        cfg,
        sync,
        mode,
        rt,
        peers: HashMap::new(),
        grants: HashMap::new(),
        responses,
        wire,
    };
    let writer = async move {
        while let Some(item) = output.recv().await {
            let frame = serde_json::to_string(&item)?;
            tokio::time::timeout(
                Duration::from_secs(15),
                sink.send(Message::Text(frame.into())),
            )
            .await??;
        }
        Ok::<_, anyhow::Error>(())
    };
    let reader = async {
        let mut beat = tokio::time::interval(Duration::from_secs(12));
        let opened = tokio::time::Instant::now();
        let mut last = opened;
        loop {
            tokio::select! {
                item=stream.next()=>{
                    last=tokio::time::Instant::now();
                    match item.context("服务端已断开")?? {
                        Message::Text(text)=>{
                            ensure!(text.len()<=MAX_FRAME,"中继消息超过限制");
                            router.receive(serde_json::from_str(&text)?).await?;
                        },
                        Message::Close(_)=>bail!("服务端关闭了连接"),
                        Message::Ping(_)=>router.send(Wire::Ping).await?,
                        _=>{},
                    }
                },
                Some((peer,response))=replies.recv()=>router.reply(&peer,&response).await?,
                event=events.recv(), if router.sync.sequence > 0 =>match event {
                    Ok(data)=>router.broadcast(&data).await?,
                    Err(broadcast::error::RecvError::Lagged(_))=>router.broadcast(&json!({"type":"resync"})).await?,
                    Err(_)=>bail!("事件通道关闭"),
                },
                _=beat.tick()=>{
                    ensure!(router.sync.sequence > 0 || opened.elapsed()<Duration::from_secs(20),"等待站点签名超时，请检查服务端版本");
                    ensure!(last.elapsed()<Duration::from_secs(45),"心跳超时");
                    router.send(Wire::Ping).await?;
                }
            }
        }
    };
    tokio::select! {r=reader=>r,r=writer=>r}
}

pub async fn run(dir: &Path, mut cfg: Config, rt: Arc<Runtime>, mode: Mode<'_>) -> Result<()> {
    let mut delay = 1;
    loop {
        let start = tokio::time::Instant::now();
        if let Err(err) = connection(dir, &mut cfg, rt.clone(), mode).await {
            tracing::warn!("连接中断，{delay} 秒后重连 · {err}");
            rt.log("中继断线，等待重连");
            if mode != Mode::Cli {
                // HTTP 握手错误等可能带有服务端返回的任意内容。
                let message = err
                    .downcast_ref::<&'static str>()
                    .copied()
                    .unwrap_or("无法连接服务端");
                desktop::emit(json!({"event":"retry","delay":delay,"message":message}))?;
            }
        }
        tokio::time::sleep(Duration::from_secs(delay)).await;
        delay = if start.elapsed().as_secs() > 30 {
            1
        } else {
            (delay * 2).min(30)
        };
    }
}
