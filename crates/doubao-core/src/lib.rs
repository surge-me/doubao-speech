//! doubao-core：豆包输入法语音识别（WSS 直连）核心库。
//!
//! 协议规格：`docs/specs/doubao-ime-speech-protocol.md`；应用设计：`docs/specs/doubao-speech-app.md`。
//! 模块：
//! - [`api`]：OpenAI 兼容接入信息（接口地址 / 占位 API Key / 模型名）；
//! - [`config`]：`config/doubao-speech.toml` 运行配置；
//! - [`device`]：设备号（配置或本地随机生成）与握手 URL/头构造；
//! - [`proto`]：`WebSocketRequest` / `WebSocketResponse` 帧编解码；
//! - [`audio`]：wav → 16 kHz 单声道 → Opus 20 ms 包；
//! - [`decode`]：多容器音频解码（按魔数嗅探 WAV / WebM / MP4，Opus 与 AAC 音轨 → 单声道 f32）；
//! - [`client`]：WSS 会话（TLS + RFC6455 帧）与识别结果汇总。

pub mod api;
pub mod audio;
pub mod client;
pub mod config;
pub mod decode;
pub mod device;
pub mod error;
pub mod proto;

mod ws;

pub use error::{CoreError, Result};
