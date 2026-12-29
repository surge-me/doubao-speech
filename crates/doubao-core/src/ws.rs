//! 最小 RFC6455 WebSocket 客户端（TLS 用 rustls + ring + webpki-roots）。
//!
//! 仅支持 `wss://`、文本/二进制帧、16/64 位长度、分片、ping→pong、close；不实现扩展。

use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use ring::digest;
use ring::rand::{SecureRandom, SystemRandom};
use rustls::pki_types::ServerName;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;

use crate::error::{CoreError, Result};

pub(crate) const OP_CONT: u8 = 0x0;
pub(crate) const OP_TEXT: u8 = 0x1;
pub(crate) const OP_BINARY: u8 = 0x2;
pub(crate) const OP_CLOSE: u8 = 0x8;
pub(crate) const OP_PING: u8 = 0x9;
pub(crate) const OP_PONG: u8 = 0xA;

/// 单帧/单条分片消息载荷上限。
pub(crate) const MAX_WS_PAYLOAD: usize = 8 * 1024 * 1024;
const MAX_HANDSHAKE_BYTES: usize = 64 * 1024;
const WS_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(15);

/// 生成 `len` 字节密码学随机数据。
pub(crate) fn random_bytes(len: usize) -> Result<Vec<u8>> {
    let rng = SystemRandom::new();
    let mut out = vec![0u8; len];
    rng.fill(&mut out)
        .map_err(|_| CoreError::Network("生成随机数失败".to_string()))?;
    Ok(out)
}

/// 计算 `Sec-WebSocket-Accept`：`base64(sha1(key + RFC6455 GUID))`。
pub(crate) fn ws_accept(key: &str) -> String {
    let mut input = Vec::with_capacity(key.len() + WS_GUID.len());
    input.extend_from_slice(key.trim().as_bytes());
    input.extend_from_slice(WS_GUID.as_bytes());
    let digest = digest::digest(&digest::SHA1_FOR_LEGACY_USE_ONLY, &input);
    STANDARD.encode(digest.as_ref())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WsEndpoint {
    pub host: String,
    pub port: u16,
    pub target: String,
    pub host_header: String,
}

/// 解析 `wss://host[:port][/path?query]`。
pub(crate) fn parse_ws_url(url: &str) -> Result<WsEndpoint> {
    let rest = url
        .strip_prefix("wss://")
        .ok_or_else(|| CoreError::Network(format!("仅支持 wss:// URL：{url}")))?;
    let (authority, target) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    if authority.is_empty() {
        return Err(CoreError::Network(format!("URL 缺少主机名：{url}")));
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) => {
            let port = port
                .parse::<u16>()
                .map_err(|_| CoreError::Network(format!("URL 端口非法：{url}")))?;
            (host.to_string(), port)
        }
        None => (authority.to_string(), 443),
    };
    if host.is_empty() || port == 0 {
        return Err(CoreError::Network(format!("URL 主机或端口非法：{url}")));
    }
    let host_header = if port == 443 {
        host.clone()
    } else {
        format!("{host}:{port}")
    };
    Ok(WsEndpoint {
        host,
        port,
        target: target.to_string(),
        host_header,
    })
}

#[allow(deprecated)] // 协议规格要求使用 ring provider（rustls 0.23.48 起标记弃用但功能可用）
fn tls_connector() -> Result<TlsConnector> {
    let roots = rustls::RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| CoreError::Network(format!("TLS 版本配置失败：{e}")))?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(TlsConnector::from(Arc::new(config)))
}

fn build_handshake_request(ep: &WsEndpoint, key: &str, headers: &[(String, String)]) -> String {
    let mut req = String::new();
    req.push_str(&format!("GET {} HTTP/1.1\r\n", ep.target));
    req.push_str(&format!("Host: {}\r\n", ep.host_header));
    req.push_str("Upgrade: websocket\r\n");
    req.push_str("Connection: Upgrade\r\n");
    req.push_str(&format!("Sec-WebSocket-Key: {key}\r\n"));
    req.push_str("Sec-WebSocket-Version: 13\r\n");
    for (name, value) in headers {
        req.push_str(&format!("{name}: {value}\r\n"));
    }
    req.push_str("\r\n");
    req
}

async fn read_handshake_head(stream: &mut TlsStream<TcpStream>) -> Result<(Vec<u8>, Vec<u8>)> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            let leftover = buf[pos + 4..].to_vec();
            buf.truncate(pos);
            return Ok((buf, leftover));
        }
        if buf.len() >= MAX_HANDSHAKE_BYTES {
            return Err(CoreError::Network(format!(
                "WebSocket 握手响应头超过 {MAX_HANDSHAKE_BYTES} 字节"
            )));
        }
        let n = stream
            .read(&mut chunk)
            .await
            .map_err(|e| CoreError::Network(format!("读取 WebSocket 握手响应失败：{e}")))?;
        if n == 0 {
            return Err(CoreError::Network(
                "WebSocket 握手响应头完整前连接关闭".to_string(),
            ));
        }
        buf.extend_from_slice(&chunk[..n]);
    }
}

fn verify_handshake(head: &[u8], key: &str) -> Result<()> {
    let text = String::from_utf8_lossy(head);
    let mut lines = text.split("\r\n");
    let status_line = lines.next().unwrap_or("");
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or_else(|| CoreError::Network(format!("WebSocket 握手状态行非法：{status_line}")))?;
    if status != 101 {
        return Err(CoreError::Network(format!(
            "WebSocket 握手失败（HTTP {status}）：{status_line}"
        )));
    }
    let accept = lines
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.trim().eq_ignore_ascii_case("sec-websocket-accept"))
        .map(|(_, value)| value.trim().to_string());
    let expected = ws_accept(key);
    match accept {
        Some(actual) if actual == expected => Ok(()),
        Some(_) => Err(CoreError::Network(
            "WebSocket 握手 Sec-WebSocket-Accept 校验失败".to_string(),
        )),
        None => Err(CoreError::Network(
            "WebSocket 握手响应缺少 Sec-WebSocket-Accept".to_string(),
        )),
    }
}

/// 编码单个帧；`mask_key` 为 `Some` 时按 RFC6455 掩码（客户端→服务端必须掩码）。
pub(crate) fn encode_frame(opcode: u8, payload: &[u8], mask_key: Option<[u8; 4]>) -> Vec<u8> {
    let mut out = Vec::with_capacity(14 + payload.len());
    out.push(0x80 | (opcode & 0x0F));
    let mask_bit = if mask_key.is_some() { 0x80 } else { 0x00 };
    let len = payload.len();
    if len < 126 {
        out.push(mask_bit | len as u8);
    } else if len <= u16::MAX as usize {
        out.push(mask_bit | 126);
        out.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        out.push(mask_bit | 127);
        out.extend_from_slice(&(len as u64).to_be_bytes());
    }
    if let Some(key) = mask_key {
        out.extend_from_slice(&key);
        out.extend(payload.iter().enumerate().map(|(i, b)| b ^ key[i % 4]));
    } else {
        out.extend_from_slice(payload);
    }
    out
}

/// 一个已解出的原始帧。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RawFrame {
    pub fin: bool,
    pub opcode: u8,
    pub payload: Vec<u8>,
}

/// 增量帧解码器：字节不足返回 `Ok(None)`，非法帧返回 `Err`。
#[derive(Debug, Default)]
pub(crate) struct FrameDecoder {
    buf: Vec<u8>,
}

impl FrameDecoder {
    pub(crate) fn new() -> Self {
        Self { buf: Vec::new() }
    }

    pub(crate) fn with_buffer(buf: Vec<u8>) -> Self {
        Self { buf }
    }

    pub(crate) fn push(&mut self, data: &[u8]) {
        self.buf.extend_from_slice(data);
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }

    pub(crate) fn parse_frame(&mut self) -> std::result::Result<Option<RawFrame>, String> {
        let buf = &self.buf;
        if buf.len() < 2 {
            return Ok(None);
        }
        let first = buf[0];
        if first & 0x70 != 0 {
            return Err("WebSocket 帧带未支持的 RSV 位".to_string());
        }
        let fin = first & 0x80 != 0;
        let opcode = first & 0x0F;
        let masked = buf[1] & 0x80 != 0;
        let mut len = u64::from(buf[1] & 0x7F);
        let mut offset = 2usize;
        if len == 126 {
            if buf.len() < offset + 2 {
                return Ok(None);
            }
            len = u64::from(u16::from_be_bytes([buf[offset], buf[offset + 1]]));
            offset += 2;
        } else if len == 127 {
            if buf.len() < offset + 8 {
                return Ok(None);
            }
            let mut ext = [0u8; 8];
            ext.copy_from_slice(&buf[offset..offset + 8]);
            len = u64::from_be_bytes(ext);
            offset += 8;
        }
        if len > MAX_WS_PAYLOAD as u64 {
            return Err(format!(
                "WebSocket 帧载荷 {len} 字节超过上限 {MAX_WS_PAYLOAD}"
            ));
        }
        if opcode >= 0x8 && (!fin || len > 125) {
            return Err("WebSocket 控制帧非法（分片或载荷超过 125 字节）".to_string());
        }
        let mask = if masked {
            if buf.len() < offset + 4 {
                return Ok(None);
            }
            let key = [
                buf[offset],
                buf[offset + 1],
                buf[offset + 2],
                buf[offset + 3],
            ];
            offset += 4;
            Some(key)
        } else {
            None
        };
        let end = offset
            .checked_add(len as usize)
            .ok_or_else(|| "WebSocket 帧长度溢出".to_string())?;
        if buf.len() < end {
            return Ok(None);
        }
        let mut payload = buf[offset..end].to_vec();
        if let Some(key) = mask {
            for (i, byte) in payload.iter_mut().enumerate() {
                *byte ^= key[i % 4];
            }
        }
        self.buf.drain(..end);
        Ok(Some(RawFrame {
            fin,
            opcode,
            payload,
        }))
    }
}

/// 解出的完整消息或控制帧。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum WsEvent {
    Text(String),
    Binary(Vec<u8>),
    Close,
    Ping(Vec<u8>),
    Pong(Vec<u8>),
}

fn message_event(opcode: u8, payload: Vec<u8>) -> WsEvent {
    if opcode == OP_TEXT {
        WsEvent::Text(String::from_utf8_lossy(&payload).into_owned())
    } else {
        WsEvent::Binary(payload)
    }
}

/// 分片重组器：把原始帧拼成完整消息；控制帧可插在分片之间。
#[derive(Debug, Default)]
pub(crate) struct MessageAssembler {
    active: Option<(u8, Vec<u8>)>,
}

impl MessageAssembler {
    pub(crate) fn new() -> Self {
        Self { active: None }
    }

    pub(crate) fn has_active(&self) -> bool {
        self.active.is_some()
    }

    pub(crate) fn feed(&mut self, frame: RawFrame) -> std::result::Result<Option<WsEvent>, String> {
        match frame.opcode {
            OP_CLOSE => Ok(Some(WsEvent::Close)),
            OP_PING => Ok(Some(WsEvent::Ping(frame.payload))),
            OP_PONG => Ok(Some(WsEvent::Pong(frame.payload))),
            OP_TEXT | OP_BINARY => {
                if self.active.is_some() {
                    return Err("WebSocket 分片消息未结束又收到新数据帧".to_string());
                }
                if frame.fin {
                    Ok(Some(message_event(frame.opcode, frame.payload)))
                } else {
                    self.active = Some((frame.opcode, frame.payload));
                    Ok(None)
                }
            }
            OP_CONT => {
                let Some((opcode, mut data)) = self.active.take() else {
                    return Err("WebSocket continuation 帧缺少起始帧".to_string());
                };
                if data.len() + frame.payload.len() > MAX_WS_PAYLOAD {
                    return Err(format!("WebSocket 分片消息超过上限 {MAX_WS_PAYLOAD}"));
                }
                data.extend_from_slice(&frame.payload);
                if frame.fin {
                    Ok(Some(message_event(opcode, data)))
                } else {
                    self.active = Some((opcode, data));
                    Ok(None)
                }
            }
            other => Err(format!("不支持的 WebSocket opcode：0x{other:x}")),
        }
    }
}

/// 已完成 TLS 握手与 WebSocket 升级的连接。
pub(crate) struct WsClient {
    stream: TlsStream<TcpStream>,
    decoder: FrameDecoder,
    assembler: MessageAssembler,
}

impl WsClient {
    /// 连接 `wss://` URL 并完成 RFC6455 握手（附带自定义头）。
    pub(crate) async fn connect(url: &str, headers: &[(String, String)]) -> Result<Self> {
        let ep = parse_ws_url(url)?;
        let tcp = tokio::time::timeout(
            CONNECT_TIMEOUT,
            TcpStream::connect((ep.host.as_str(), ep.port)),
        )
        .await
        .map_err(|_| CoreError::Timeout(format!("连接 {}:{} 超时", ep.host, ep.port)))?
        .map_err(|e| CoreError::Network(format!("连接 {}:{} 失败：{e}", ep.host, ep.port)))?;
        tcp.set_nodelay(true)
            .map_err(|e| CoreError::Network(format!("设置 TCP_NODELAY 失败：{e}")))?;
        let connector = tls_connector()?;
        let server_name = ServerName::try_from(ep.host.clone())
            .map_err(|e| CoreError::Network(format!("TLS 服务器名非法：{e}")))?;
        let mut stream =
            tokio::time::timeout(HANDSHAKE_TIMEOUT, connector.connect(server_name, tcp))
                .await
                .map_err(|_| CoreError::Timeout("TLS 握手超时".to_string()))?
                .map_err(|e| CoreError::Network(format!("TLS 握手失败：{e}")))?;
        let key = STANDARD.encode(random_bytes(16)?);
        let request = build_handshake_request(&ep, &key, headers);
        tokio::time::timeout(HANDSHAKE_TIMEOUT, stream.write_all(request.as_bytes()))
            .await
            .map_err(|_| CoreError::Timeout("WebSocket 握手写入超时".to_string()))?
            .map_err(|e| CoreError::Network(format!("写入 WebSocket 握手失败：{e}")))?;
        tokio::time::timeout(HANDSHAKE_TIMEOUT, stream.flush())
            .await
            .map_err(|_| CoreError::Timeout("WebSocket 握手刷新超时".to_string()))?
            .map_err(|e| CoreError::Network(format!("刷新 WebSocket 握手失败：{e}")))?;
        let (head, leftover) =
            tokio::time::timeout(HANDSHAKE_TIMEOUT, read_handshake_head(&mut stream))
                .await
                .map_err(|_| CoreError::Timeout("读取 WebSocket 握手响应超时".to_string()))??;
        verify_handshake(&head, &key)?;
        let decoder = if leftover.is_empty() {
            FrameDecoder::new()
        } else {
            FrameDecoder::with_buffer(leftover)
        };
        Ok(Self {
            stream,
            decoder,
            assembler: MessageAssembler::new(),
        })
    }

    async fn write_frame(&mut self, opcode: u8, payload: &[u8]) -> Result<()> {
        let key_bytes = random_bytes(4)?;
        let key = [key_bytes[0], key_bytes[1], key_bytes[2], key_bytes[3]];
        let frame = encode_frame(opcode, payload, Some(key));
        self.stream
            .write_all(&frame)
            .await
            .map_err(|e| CoreError::Network(format!("写入 WebSocket 帧失败：{e}")))?;
        self.stream
            .flush()
            .await
            .map_err(|e| CoreError::Network(format!("刷新 WebSocket 帧失败：{e}")))?;
        Ok(())
    }

    /// 发送二进制帧（掩码）。
    pub(crate) async fn send_binary(&mut self, payload: &[u8]) -> Result<()> {
        self.write_frame(OP_BINARY, payload).await
    }

    /// 发送 pong 控制帧（掩码）。
    pub(crate) async fn send_pong(&mut self, payload: &[u8]) -> Result<()> {
        self.write_frame(OP_PONG, payload).await
    }

    /// 发送 close 控制帧并关闭写端（尽力而为，不报错）。
    pub(crate) async fn close(&mut self) {
        let _ = self.write_frame(OP_CLOSE, &[]).await;
        let _ = self.stream.shutdown().await;
    }

    /// 读取下一条完整消息或控制帧；对端正常关闭返回 `Ok(None)`。
    ///
    /// 取消安全：只有在尚未消费帧字节时才会挂起等待底层 `read`。
    pub(crate) async fn read_message(&mut self) -> Result<Option<WsEvent>> {
        loop {
            match self.decoder.parse_frame() {
                Ok(Some(frame)) => {
                    let event = self.assembler.feed(frame).map_err(CoreError::Protocol)?;
                    if let Some(event) = event {
                        return Ok(Some(event));
                    }
                }
                Ok(None) => {
                    let mut chunk = [0u8; 4096];
                    let n = match self.stream.read(&mut chunk).await {
                        Ok(n) => n,
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                        Err(e) => {
                            return Err(CoreError::Network(format!("读取 WebSocket 帧失败：{e}")));
                        }
                    };
                    if n == 0 {
                        if self.decoder.is_empty() && !self.assembler.has_active() {
                            return Ok(None);
                        }
                        return Err(CoreError::Network("WebSocket 连接在帧中途断开".to_string()));
                    }
                    self.decoder.push(&chunk[..n]);
                }
                Err(e) => return Err(CoreError::Protocol(e)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode_all(decoder: &mut FrameDecoder) -> Vec<RawFrame> {
        let mut out = Vec::new();
        while let Some(frame) = decoder.parse_frame().expect("帧应合法") {
            out.push(frame);
        }
        out
    }

    #[test]
    fn ws_accept_matches_rfc6455_vector() {
        assert_eq!(
            ws_accept("dGhlIHNhbXBsZSBub25jZQ=="),
            "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
        );
    }

    #[test]
    fn parse_ws_url_splits_authority_and_target() {
        let ep = parse_ws_url("wss://example.com/ocean/api/v1/ws?aid=1&b=2").unwrap();
        assert_eq!(ep.host, "example.com");
        assert_eq!(ep.port, 443);
        assert_eq!(ep.target, "/ocean/api/v1/ws?aid=1&b=2");
        assert_eq!(ep.host_header, "example.com");
        let ep = parse_ws_url("wss://example.com:8443/x").unwrap();
        assert_eq!(ep.port, 8443);
        assert_eq!(ep.host_header, "example.com:8443");
        assert!(parse_ws_url("ws://example.com/x").is_err());
    }

    #[test]
    fn encode_frame_lengths_and_mask_roundtrip() {
        let small = encode_frame(OP_BINARY, b"abc", Some([1, 2, 3, 4]));
        assert_eq!(small[0], 0x82);
        assert_eq!(small[1], 0x80 | 3);
        assert_eq!(&small[2..6], &[1, 2, 3, 4]);
        let mut decoder = FrameDecoder::new();
        decoder.push(&small);
        let frames = decode_all(&mut decoder);
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].payload, b"abc");
        assert!(frames[0].fin);

        let medium = vec![7u8; 300];
        let frame = encode_frame(OP_BINARY, &medium, Some([9, 8, 7, 6]));
        assert_eq!(frame[1], 0x80 | 126);
        assert_eq!(u16::from_be_bytes([frame[2], frame[3]]), 300);
        let mut decoder = FrameDecoder::new();
        decoder.push(&frame);
        assert_eq!(decode_all(&mut decoder)[0].payload, medium);

        let large = vec![3u8; 70000];
        let frame = encode_frame(OP_BINARY, &large, Some([4, 3, 2, 1]));
        assert_eq!(frame[1], 0x80 | 127);
        assert_eq!(u64::from_be_bytes(frame[2..10].try_into().unwrap()), 70000);
        let mut decoder = FrameDecoder::new();
        decoder.push(&frame);
        assert_eq!(decode_all(&mut decoder)[0].payload, large);
    }

    #[test]
    fn decoder_handles_unmasked_16_and_64_bit_lengths_and_partial() {
        let payload = vec![0x5Au8; 126];
        let mut frame = vec![0x82, 126, 0x00, 126];
        frame.extend_from_slice(&payload);
        let mut decoder = FrameDecoder::new();
        decoder.push(&frame[..4]);
        assert!(decoder.parse_frame().unwrap().is_none());
        decoder.push(&frame[4..]);
        let got = decoder.parse_frame().unwrap().unwrap();
        assert_eq!(got.payload, payload);

        let payload = vec![0x11u8; 1000];
        let mut frame = vec![0x82, 127];
        frame.extend_from_slice(&(1000u64).to_be_bytes());
        frame.extend_from_slice(&payload);
        let mut decoder = FrameDecoder::new();
        decoder.push(&frame);
        let got = decoder.parse_frame().unwrap().unwrap();
        assert_eq!(got.payload.len(), 1000);
    }

    #[test]
    fn decoder_rejects_invalid_frames() {
        let mut decoder = FrameDecoder::new();
        decoder.push(&[0x82, 126, 0x00]); // 16 位长度不完整不算错
        assert!(decoder.parse_frame().unwrap().is_none());

        let mut decoder = FrameDecoder::new();
        decoder.push(&[0xC2, 0x00]); // RSV1
        assert!(decoder.parse_frame().is_err());

        let mut decoder = FrameDecoder::new();
        decoder.push(&[0x09, 0x00]); // 分片的 ping
        assert!(decoder.parse_frame().is_err());

        let mut decoder = FrameDecoder::new();
        decoder.push(&[0x82, 127, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]);
        assert!(decoder.parse_frame().is_err()); // 超过上限
    }

    #[test]
    fn assembler_reassembles_fragments_with_interleaved_ping() {
        let mut assembler = MessageAssembler::new();
        let start = RawFrame {
            fin: false,
            opcode: OP_BINARY,
            payload: b"hel".to_vec(),
        };
        assert_eq!(assembler.feed(start).unwrap(), None);
        let ping = RawFrame {
            fin: true,
            opcode: OP_PING,
            payload: b"p".to_vec(),
        };
        assert_eq!(
            assembler.feed(ping).unwrap(),
            Some(WsEvent::Ping(b"p".to_vec()))
        );
        let cont = RawFrame {
            fin: true,
            opcode: OP_CONT,
            payload: b"lo".to_vec(),
        };
        assert_eq!(
            assembler.feed(cont).unwrap(),
            Some(WsEvent::Binary(b"hello".to_vec()))
        );
        assert!(!assembler.has_active());
    }

    #[test]
    fn assembler_handles_text_close_and_errors() {
        let mut assembler = MessageAssembler::new();
        let text = RawFrame {
            fin: true,
            opcode: OP_TEXT,
            payload: "你好".as_bytes().to_vec(),
        };
        assert_eq!(
            assembler.feed(text).unwrap(),
            Some(WsEvent::Text("你好".to_string()))
        );
        let close = RawFrame {
            fin: true,
            opcode: OP_CLOSE,
            payload: Vec::new(),
        };
        assert_eq!(assembler.feed(close).unwrap(), Some(WsEvent::Close));
        let orphan = RawFrame {
            fin: true,
            opcode: OP_CONT,
            payload: Vec::new(),
        };
        assert!(assembler.feed(orphan).is_err());
        let reserved = RawFrame {
            fin: true,
            opcode: 0x3,
            payload: Vec::new(),
        };
        assert!(assembler.feed(reserved).is_err());
    }
}
