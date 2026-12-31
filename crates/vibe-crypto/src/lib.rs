//! The browser (WASM) and native host share the exact same Noise transport.
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use snow::{Builder, HandshakeState, TransportState};
#[cfg(target_arch = "wasm32")]
use wasm_bindgen::prelude::*;

const PATTERN: &str = "Noise_KK_25519_ChaChaPoly_SHA256";
const CHUNK: usize = 48 * 1024;
const LIMIT: usize = 4 * 1024 * 1024;

fn builder<'a>() -> Builder<'a> {
    Builder::new(PATTERN.parse().expect("compiled Noise pattern"))
}

/// The pair is kept on the originating device. Only the second component is shared.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen)]
pub fn identity() -> Result<String, String> {
    let key = builder().generate_keypair().map_err(|e| e.to_string())?;
    Ok(format!(
        "{}.{}",
        B64.encode(key.private),
        B64.encode(key.public)
    ))
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen)]
pub struct Tunnel {
    handshake: Option<HandshakeState>,
    channel: Option<TransportState>,
}

fn decode(input: &str) -> Result<Vec<u8>, String> {
    B64.decode(input).map_err(|_| "无效的通道数据".to_string())
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen)]
impl Tunnel {
    #[cfg_attr(target_arch = "wasm32", wasm_bindgen(constructor))]
    pub fn new(
        secret: &str,
        remote: &str,
        context: &str,
        initiator: bool,
    ) -> Result<Tunnel, String> {
        let secret = decode(secret)?;
        let remote = decode(remote)?;
        if secret.len() != 32 || remote.len() != 32 {
            return Err("身份格式无效".into());
        }
        let config = builder()
            .prologue(context.as_bytes())
            .and_then(|b| b.local_private_key(&secret))
            .and_then(|b| b.remote_public_key(&remote))
            .map_err(|e| e.to_string())?;
        let handshake = if initiator {
            config.build_initiator()
        } else {
            config.build_responder()
        };
        Ok(Tunnel {
            handshake: Some(handshake.map_err(|e| e.to_string())?),
            channel: None,
        })
    }

    /// Initiator writes, responder reads and replies, initiator finishes. No early data.
    pub fn step(&mut self, input: &str) -> Result<String, String> {
        let mut hs = self.handshake.take().ok_or("握手已结束")?;
        let mut buf = [0; 256];
        if !input.is_empty()
            && (input.len() > 256
                || hs
                    .read_message(&decode(input)?, &mut buf)
                    .map_err(|_| "设备密钥核验失败")?
                    != 0)
        {
            return Err("意外的握手数据".into());
        }
        let mut answer = String::new();
        if !hs.is_handshake_finished() {
            let len = hs.write_message(&[], &mut buf).map_err(|e| e.to_string())?;
            answer = B64.encode(&buf[..len]);
        }
        if hs.is_handshake_finished() {
            self.channel = Some(hs.into_transport_mode().map_err(|e| e.to_string())?);
        } else {
            self.handshake = Some(hs);
        }
        Ok(answer)
    }

    /// Authenticated continuation flags preserve logical message boundaries inside
    /// the maximum Noise packet length, including across large file transfers.
    pub fn seal(&mut self, plain: &str) -> Result<String, String> {
        if plain.is_empty() || plain.len() > LIMIT {
            return Err("消息大小超出范围".into());
        }
        let channel = self.channel.as_mut().ok_or("握手未完成")?;
        let mut packets = Vec::new();
        let mut output = vec![0; plain.len().min(CHUNK) + 17];
        let chunks = plain.as_bytes().chunks(CHUNK);
        let count = chunks.len();
        for (i, data) in chunks.enumerate() {
            let mut frame = Vec::with_capacity(data.len() + 1);
            frame.push(u8::from(i + 1 == count));
            frame.extend_from_slice(data);
            let n = channel
                .write_message(&frame, &mut output)
                .map_err(|e| e.to_string())?;
            packets.push(B64.encode(&output[..n]));
        }
        Ok(packets.join("."))
    }

    pub fn open(&mut self, cipher: &str) -> Result<String, String> {
        if cipher.len() > LIMIT * 2 {
            return Err("消息过大".into());
        }
        let channel = self.channel.as_mut().ok_or("握手未完成")?;
        let mut chunks = cipher.split('.').peekable();
        let mut plain = Vec::new();
        while let Some(packet) = chunks.next() {
            let data = decode(packet)?;
            if !(18..=CHUNK + 17).contains(&data.len()) {
                return Err("数据块大小有误".into());
            }
            let mut output = vec![0; data.len()];
            let n = channel
                .read_message(&data, &mut output)
                .map_err(|_| "消息核验失败")?;
            if output[0] != u8::from(chunks.peek().is_none()) {
                return Err("数据块不完整".into());
            }
            plain.extend_from_slice(&output[1..n]);
        }
        String::from_utf8(plain).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn paired_devices_exchange_chunked_unicode_messages() {
        let a = identity().unwrap();
        let b = identity().unwrap();
        let (sk, pk) = a.split_once('.').unwrap();
        let (other_sk, other_pk) = b.split_once('.').unwrap();
        let mut browser = Tunnel::new(sk, other_pk, "session", true).unwrap();
        let mut host = Tunnel::new(other_sk, pk, "session", false).unwrap();
        let hello = browser.step("").unwrap();
        let response = host.step(&hello).unwrap();
        browser.step(&response).unwrap();
        let data = "远程：🛰️".repeat(120000);
        let msg = browser.seal(&data).unwrap();
        assert_eq!(host.open(&msg).unwrap(), data);
        assert_eq!(
            browser.open(&host.seal("已收到").unwrap()).unwrap(),
            "已收到"
        );
        assert!(host.open(&msg).is_err());
    }
}
