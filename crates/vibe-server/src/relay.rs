use crate::{
    App,
    api::{bearer, session},
};
use axum::{
    extract::{
        Query, State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use std::{cell::Cell, time::Duration};
use tokio::sync::{mpsc, watch};
use vibe_protocol::{MAX_FRAME, Wire, id, negotiate};

pub struct Peer {
    pub device: String,
    pub hash: String,
    access: Option<HostAccess>,
    out: mpsc::Sender<Wire>,
    closed: watch::Sender<bool>,
}
struct HostAccess {
    challenge: String,
    sequence: Cell<u64>,
}
impl Peer {
    pub fn is_host(&self) -> bool {
        self.access.is_some()
    }
    pub fn changed(&self, store: &crate::store::Store) {
        if *self.closed.borrow() {
            return;
        }
        let Some(access) = &self.access else {
            return self.send(Wire::Changed);
        };
        // A single store lock serializes snapshots and the corresponding outbound frames.
        let next = access.sequence.get() + 1;
        let challenge = format!("{}:{next}", access.challenge);
        match store.sync(&self.device, &challenge) {
            Ok(frame) => {
                access.sequence.set(next);
                self.send(frame);
            }
            Err(_) => self.close(),
        }
    }
    pub fn send(&self, frame: Wire) {
        // Never skip an encrypted packet. A lagging viewer resynchronizes via a new tunnel.
        if self.out.try_send(frame).is_err() {
            self.close();
        }
    }
    pub fn close(&self) {
        self.closed.send_replace(true);
    }
}
#[derive(Deserialize)]
pub struct Versions {
    min: u32,
    max: u32,
}
pub async fn upgrade(
    State(app): State<App>,
    Query(v): Query<Versions>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Response {
    let protocol = match negotiate(v.min, v.max) {
        Ok(p) => p,
        Err(e) => return (StatusCode::UPGRADE_REQUIRED, e.to_string()).into_response(),
    };
    let hash = session(&headers);
    let mut access = None;
    let device = if let Some(token) = bearer(&headers) {
        let Some(challenge) = headers
            .get("x-vibe-challenge")
            .and_then(|v| v.to_str().ok())
            .filter(|v| v.len() == 32 && v.bytes().all(|c| c.is_ascii_hexdigit()))
        else {
            return StatusCode::BAD_REQUEST.into_response();
        };
        access = Some(HostAccess {
            challenge: challenge.into(),
            sequence: Cell::new(0),
        });
        let s = app.lock();
        let id = s.host(token).ok();
        if let Some(device) = &id
            && let Some(version) = headers.get("x-vibe-version").and_then(|v| v.to_str().ok())
            && version.len() <= 64
        {
            let _ = s.db.execute(
                "UPDATE devices SET version=?1 WHERE id=?2 AND version!=?1",
                [version, device],
            );
        }
        id
    } else if app.same_origin(&headers) {
        app.lock()
            .user(&hash)
            .ok()
            .filter(|u| u.trusted)
            .map(|u| u.id)
    } else {
        None
    };
    let Some(device) = device else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    ws.max_message_size(MAX_FRAME)
        .max_frame_size(MAX_FRAME)
        .on_upgrade(move |socket| serve(socket, app, device, hash, access, protocol))
}

async fn serve(
    mut socket: WebSocket,
    app: App,
    device: String,
    hash: String,
    access: Option<HostAccess>,
    protocol: u32,
) {
    let host = access.is_some();
    let peer = format!("{}.{}", device, id());
    let (out, mut inbox) = mpsc::channel(128);
    let (closed, mut revoked) = watch::channel(false);
    {
        let mut s = app.lock();
        if host {
            if !matches!(
                s.db.execute(
                    "UPDATE devices SET account_access=1 WHERE id=? AND kind='host'",
                    [&device]
                ),
                Ok(1)
            ) {
                return;
            }
            let mut replaced = false;
            for old in s.peers.values().filter(|p| p.device == device) {
                replaced = true;
                old.close();
            }
            if replaced {
                for browser in s
                    .peers
                    .values()
                    .filter(|p| !p.is_host() && s.authorized(&device, &p.device))
                {
                    browser.send(Wire::Lost {
                        host: device.clone(),
                    });
                }
            }
        } else if !s.user(&hash).is_ok_and(|u| u.trusted && u.id == device) {
            return;
        }
        let entry = Peer {
            device: device.clone(),
            hash,
            access,
            out,
            closed,
        };
        entry.send(Wire::Welcome {
            peer: peer.clone(),
            protocol,
        });
        s.peers.insert(peer.clone(), entry);
        if host {
            s.changed();
        }
    }
    let mut heartbeat = tokio::time::interval(Duration::from_secs(15));
    let mut alive = tokio::time::Instant::now();
    loop {
        let outgoing = tokio::select! {
            biased;
            _=revoked.changed()=>break,
            _=heartbeat.tick()=>{
                if alive.elapsed()>Duration::from_secs(50){break;}
                Some(Message::Ping(Default::default()))
            },
            Some(frame)=inbox.recv()=>Some(Message::Text(serde_json::to_string(&frame).unwrap().into())),
            item=socket.recv()=>{
                alive=tokio::time::Instant::now();
                match item {
                    Some(Ok(Message::Text(text)))=>{
                        let Ok(frame)=serde_json::from_str::<Wire>(&text) else {break};
                        route(&app,&peer,frame);
                        None
                    },
                    Some(Ok(Message::Pong(_)|Message::Ping(_)))=>None,
                    _=>break,
                }
            }
        };
        if let Some(msg) = outgoing
            && !matches!(
                tokio::time::timeout(Duration::from_secs(10), socket.send(msg)).await,
                Ok(Ok(()))
            )
        {
            break;
        }
    }
    let is_offline = {
        let mut s = app.lock();
        s.peers.remove(&peer);
        let offline = host && !s.peers.values().any(|p| p.device == device);
        for p in s.peers.values() {
            if !host && p.is_host() {
                p.send(Wire::Leave { peer: peer.clone() });
            }
            if offline && !p.is_host() && s.authorized(&device, &p.device) {
                p.send(Wire::Lost {
                    host: device.clone(),
                });
            }
        }
        if host {
            s.changed();
        }
        offline
    };
    if is_offline {
        crate::push::trigger(&app, &device, "offline");
    }
}

fn route(app: &App, source: &str, frame: Wire) {
    let s = app.lock();
    let Some(sender) = s.peers.get(source) else {
        return;
    };
    if *sender.closed.borrow() {
        return;
    }
    match frame {
        Wire::Ping => sender.send(Wire::Pong),
        Wire::Notify { kind } if sender.is_host() => {
            let host = sender.device.clone();
            drop(s);
            crate::push::trigger(app, &host, &kind);
        }
        Wire::Frame {
            mut host,
            mut peer,
            data,
            hello,
        } => {
            let receiver = if sender.is_host() {
                host = sender.device.clone();
                s.peers.get(&peer).filter(|p| {
                    !p.is_host() && !*p.closed.borrow() && s.authorized(&host, &p.device)
                })
            } else {
                peer = source.to_string();
                if !s.authorized(&host, &sender.device) {
                    return;
                }
                s.peers
                    .values()
                    .find(|p| p.is_host() && p.device == host && !*p.closed.borrow())
            };
            if let Some(to) = receiver {
                to.send(Wire::Frame {
                    host,
                    peer,
                    data,
                    hello,
                });
            } else if !sender.is_host() {
                sender.send(Wire::Lost { host });
            }
        }
        _ => {}
    }
}
