//! WSS 会话客户端：TLS（rustls + ring + webpki-roots）→ RFC6455 → 豆包语音帧。

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::audio::opus_duration_ms;
use crate::config::BridgeConfig;
use crate::device::{self, DeviceInfo};
use crate::error::{CoreError, Result};
use crate::proto::{self, ModifyPair};
use crate::ws::{self, WsClient, WsEvent};

/// 服务端成功状态码。
const STATUS_OK: i64 = 20_000_000;
/// StartTask → StartSession 间隔（毫秒）。
const START_TASK_GAP_MS: u64 = 20;
/// StartSession → 首个 TaskRequest 间隔（毫秒）。
const START_SESSION_GAP_MS: u64 = 50;
/// 收到 SessionFinished 后再收尾等待（毫秒）。
const FINISH_GRACE_MS: u64 = 150;

/// 一次识别的参数。
#[derive(Debug, Clone)]
pub struct TranscribeOptions {
    pub app_name: String,
    pub timeout: Duration,
    pub device: DeviceInfo,
    /// 音频包上传节奏倍率：1.0 = 按包时长实时发送；>1 按倍率加速。
    pub upload_speed: f64,
}

impl TranscribeOptions {
    /// 由运行配置构造：解析设备号与设备信息，超时取 `timeout_secs`。
    pub fn from_config(cfg: &BridgeConfig) -> Result<Self> {
        let device = device::resolve_device(cfg)?;
        Ok(Self {
            app_name: cfg.app_name.clone(),
            timeout: Duration::from_secs(cfg.timeout_secs),
            device,
            upload_speed: cfg.upload_speed,
        })
    }
}

/// 单个音频包发完后的等待时长：包时长 ÷ 上传倍率（倍率夹在 0.1–100，非有限值按 1.0）。
pub(crate) fn packet_pace(packet_ms: f64, upload_speed: f64) -> Duration {
    let speed = if upload_speed.is_finite() {
        upload_speed.clamp(0.1, 100.0)
    } else {
        1.0
    };
    Duration::from_secs_f64((packet_ms / 1000.0) / speed)
}

/// 选最终文本：最终帧文本非空就用它；最终为空（短语音两遍解码常见）或超时无最终帧时，回落最后一次增量文本。
fn pick_text(final_text: Option<&str>, interim: &str) -> String {
    match final_text {
        Some(text) if !text.is_empty() => text.to_string(),
        _ => interim.to_string(),
    }
}

/// 一次识别的汇总结果。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Transcription {
    /// 最终文本（`is_interim:false` 的 `results[0].text`）；最终为空或超时无最终结果时回落为最后一次增量文本。
    pub text: String,
    /// 是否拿到最终结果。
    pub final_result: bool,
    /// 最后一次增量文本。
    pub interim: String,
    /// 最终帧的自动修正对。
    pub modify_pairs: Vec<ModifyPair>,
    /// 收到的事件名（TaskStarted/SessionStarted/SessionFinished…）。
    pub events: Vec<String>,
    /// 收到的 ack 帧数。
    pub acks: usize,
    /// 音频总时长（毫秒，按包时长累计）。
    pub duration_ms: u64,
    /// 端到端耗时（毫秒）。
    pub elapsed_ms: u64,
}

#[derive(Debug, Default)]
struct SessionState {
    events: Vec<String>,
    acks: usize,
    interim: String,
    final_text: Option<String>,
    modify_pairs: Vec<ModifyPair>,
    session_finished: bool,
    closed: bool,
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn random_uuid_v4() -> Result<String> {
    let mut b = ws::random_bytes(16)?;
    b[6] = (b[6] & 0x0F) | 0x40;
    b[8] = (b[8] & 0x3F) | 0x80;
    Ok(format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        b[0],
        b[1],
        b[2],
        b[3],
        b[4],
        b[5],
        b[6],
        b[7],
        b[8],
        b[9],
        b[10],
        b[11],
        b[12],
        b[13],
        b[14],
        b[15]
    ))
}

fn handle_frame_bytes(state: &mut SessionState, bytes: &[u8]) -> Result<()> {
    if bytes == b"pong" || bytes == b"ping" {
        return Ok(());
    }
    let frame = proto::parse_response(bytes)?;
    if frame.status_code != 0 && frame.status_code != STATUS_OK {
        return Err(CoreError::Protocol(format!(
            "服务端返回错误：status_code={} status_text={}",
            frame.status_code, frame.status_text
        )));
    }
    if !frame.event.is_empty() {
        state.events.push(frame.event.clone());
        if frame.event == "SessionFinished" {
            state.session_finished = true;
        }
        return Ok(());
    }
    if frame.payload.is_empty() {
        return Ok(());
    }
    let info = proto::parse_payload(&frame.payload)?;
    if info.is_ack {
        state.acks += 1;
        return Ok(());
    }
    if let Some(first) = info.results.first() {
        if !first.is_interim {
            state.final_text = Some(first.text.clone());
            state.modify_pairs = info.modify_pairs;
        } else if !first.text.is_empty() {
            state.interim = first.text.clone();
        }
    }
    Ok(())
}

async fn handle_ws_event(
    ws: &mut WsClient,
    state: &mut SessionState,
    event: WsEvent,
) -> Result<()> {
    match event {
        WsEvent::Ping(payload) => ws.send_pong(&payload).await,
        WsEvent::Pong(_) => Ok(()),
        WsEvent::Close => {
            state.closed = true;
            Ok(())
        }
        WsEvent::Text(text) => handle_frame_bytes(state, text.as_bytes()),
        WsEvent::Binary(bytes) => handle_frame_bytes(state, &bytes),
    }
}

/// 在 `duration` 内持续收包（处理事件/ack/增量），到点返回；连接关闭则提前返回。
async fn pump_until(ws: &mut WsClient, state: &mut SessionState, duration: Duration) -> Result<()> {
    let deadline = tokio::time::Instant::now() + duration;
    loop {
        if state.closed {
            return Ok(());
        }
        if tokio::time::Instant::now() >= deadline {
            return Ok(());
        }
        let outcome = tokio::select! {
            biased;
            message = ws.read_message() => Some(message),
            _ = tokio::time::sleep_until(deadline) => None,
        };
        match outcome {
            None => return Ok(()),
            Some(Ok(Some(event))) => handle_ws_event(ws, state, event).await?,
            Some(Ok(None)) => {
                state.closed = true;
                return Ok(());
            }
            Some(Err(err)) => return Err(err),
        }
    }
}

/// 发送一段 Opus 包并等待最终结果（时序见协议规格 §2.1）。
pub async fn transcribe_packets(
    packets: &[Vec<u8>],
    opts: &TranscribeOptions,
) -> Result<Transcription> {
    if packets.is_empty() {
        return Err(CoreError::Audio("没有可发送的音频包".to_string()));
    }
    let started = Instant::now();
    let task_id = format!("ime_win_{}", random_uuid_v4()?);
    let url = device::build_url(&opts.device);
    let headers = device::build_headers(&opts.device);
    let mut ws = tokio::time::timeout(opts.timeout, WsClient::connect(&url, &headers))
        .await
        .map_err(|_| CoreError::Timeout("连接 WebSocket 超时".to_string()))??;
    let mut state = SessionState::default();

    ws.send_binary(&proto::start_task(&task_id)).await?;
    pump_until(
        &mut ws,
        &mut state,
        Duration::from_millis(START_TASK_GAP_MS),
    )
    .await?;
    if !state.closed {
        ws.send_binary(&proto::start_session(&opts.app_name))
            .await?;
        pump_until(
            &mut ws,
            &mut state,
            Duration::from_millis(START_SESSION_GAP_MS),
        )
        .await?;
    }
    if !state.closed {
        for (index, packet) in packets.iter().enumerate() {
            if state.closed {
                break;
            }
            let seq = index as u64 + 1;
            let frame = proto::task_request(&task_id, seq, now_unix_ms(), packet);
            ws.send_binary(&frame).await?;
            let duration = packet_pace(opus_duration_ms(packet), opts.upload_speed);
            pump_until(&mut ws, &mut state, duration).await?;
        }
    }
    if !state.closed {
        ws.send_binary(&proto::finish_session(&task_id)).await?;
    }

    if !state.closed && !state.session_finished {
        let deadline = tokio::time::Instant::now() + opts.timeout;
        loop {
            if state.session_finished || state.closed {
                break;
            }
            if tokio::time::Instant::now() >= deadline {
                break;
            }
            let outcome = tokio::select! {
                biased;
                message = ws.read_message() => Some(message),
                _ = tokio::time::sleep_until(deadline) => None,
            };
            match outcome {
                None => break,
                Some(Ok(Some(event))) => handle_ws_event(&mut ws, &mut state, event).await?,
                Some(Ok(None)) => {
                    state.closed = true;
                    break;
                }
                Some(Err(err)) => return Err(err),
            }
        }
    }
    if state.session_finished && !state.closed {
        let grace = tokio::time::Instant::now() + Duration::from_millis(FINISH_GRACE_MS);
        loop {
            if state.closed || tokio::time::Instant::now() >= grace {
                break;
            }
            let outcome = tokio::select! {
                biased;
                message = ws.read_message() => Some(message),
                _ = tokio::time::sleep_until(grace) => None,
            };
            match outcome {
                None => break,
                Some(Ok(Some(event))) => handle_ws_event(&mut ws, &mut state, event).await?,
                Some(Ok(None)) => {
                    state.closed = true;
                    break;
                }
                Some(Err(err)) => return Err(err),
            }
        }
    }
    ws.close().await;

    let duration_ms = packets
        .iter()
        .map(|packet| opus_duration_ms(packet))
        .sum::<f64>()
        .round() as u64;
    let final_result = state.final_text.is_some();
    let interim = state.interim;
    let text = pick_text(state.final_text.as_deref(), &interim);
    Ok(Transcription {
        text,
        final_result,
        interim,
        modify_pairs: state.modify_pairs,
        events: state.events,
        acks: state.acks,
        duration_ms,
        elapsed_ms: started.elapsed().as_millis() as u64,
    })
}

/// 音频（wav / WebM / MP4，按魔数嗅探）→ 解码为 16 kHz 单声道 → Opus 包 → 识别。
pub async fn transcribe_audio(audio: &[u8], opts: &TranscribeOptions) -> Result<Transcription> {
    let packets = crate::audio::audio_to_opus_packets(audio)?;
    transcribe_packets(&packets, opts).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packet_pace_scales_with_upload_speed() {
        let realtime = packet_pace(20.0, 1.0);
        assert_eq!(realtime, Duration::from_millis(20));
        assert_eq!(packet_pace(20.0, 4.0), Duration::from_millis(5));
        assert_eq!(packet_pace(20.0, 10.0), Duration::from_millis(2));
        assert_eq!(packet_pace(40.0, 2.0), Duration::from_millis(20));
        assert!(packet_pace(20.0, 8.0) < realtime);
    }

    #[test]
    fn packet_pace_clamps_out_of_range_speed() {
        assert_eq!(packet_pace(20.0, 0.0), packet_pace(20.0, 0.1));
        assert_eq!(packet_pace(20.0, -5.0), packet_pace(20.0, 0.1));
        assert_eq!(packet_pace(20.0, 1e9), packet_pace(20.0, 100.0));
        assert_eq!(packet_pace(20.0, f64::NAN), packet_pace(20.0, 1.0));
        assert_eq!(packet_pace(20.0, f64::INFINITY), packet_pace(20.0, 1.0));
    }

    #[test]
    fn pick_text_prefers_non_empty_final() {
        assert_eq!(pick_text(Some("最终文本"), "增量"), "最终文本");
        assert_eq!(pick_text(Some("喂喂"), ""), "喂喂");
    }

    #[test]
    fn pick_text_falls_back_to_interim_when_final_empty() {
        // 短语音两遍解码最终帧为空、增量有字（2026-12-28 实测「喂」→ 增量「喂喂」、最终 ""）。
        assert_eq!(pick_text(Some(""), "喂喂"), "喂喂");
        assert_eq!(pick_text(None, "增量"), "增量");
    }

    #[test]
    fn pick_text_empty_when_both_empty() {
        // 负控：噪声/点击/静音的增量与最终都为空，回落结果仍为空。
        assert_eq!(pick_text(Some(""), ""), "");
        assert_eq!(pick_text(None, ""), "");
    }
}
