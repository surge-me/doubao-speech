//! 多容器音频解码：按文件头魔数嗅探 WAV / WebM / MP4，统一解码为单声道 f32。
//!
//! 背景：Codex 桌面端（Chromium MediaRecorder）听写停止后把整段录音以 `audio/mp4;codecs=opus`
//! （Windows 实测）或 `audio/webm;codecs=opus` 的 multipart `file` 发到客户端自己的转写接口，
//! 客户端再原样转发到本桥 `POST /v1/audio/transcriptions`。只认 WAV 会让真实听写必然 502。
//!
//! - WAV：委托 [`crate::audio::decode_wav`]（hound，PCM/float，混单声道）。
//! - WebM / MP4：symphonia 解复用（`mkv` / `isomp4`）；Opus 轨用 `opus::Decoder` 解码（固定 48 kHz 输出，
//!   按 OpusHead pre-skip 裁头），AAC 轨用 symphonia 解码（`aac`）；结果混单声道。
//! - 容器只按字节魔数判定，不信任 `Content-Type` 或文件名。

use std::io::{Cursor, ErrorKind};
use std::panic::{AssertUnwindSafe, catch_unwind};

use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{CODEC_TYPE_AAC, CODEC_TYPE_OPUS, CodecParameters, DecoderOptions};
use symphonia::core::errors::Error as SymError;
use symphonia::core::formats::{FormatOptions, FormatReader};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

use crate::audio::decode_wav;
use crate::error::{CoreError, Result};

/// Opus 解码输出采样率（Opus 规范固定 48 kHz）。
pub const OPUS_OUTPUT_RATE: u32 = 48_000;
/// 单包最大采样数（每声道）：120 ms @ 48 kHz。
const OPUS_MAX_SAMPLES_PER_CHANNEL: usize = 5_760;
/// 解码时长上限（秒）：防止高压缩比输入解出超长音频耗尽内存。
const MAX_DECODED_SECONDS: u64 = 600;
/// 错误文案里展示的文件头字节数。
const SNIFF_PREVIEW_BYTES: usize = 8;
/// OpusHead 最短长度（`OpusHead` 魔数 8 + version 1 + channels 1 + pre-skip 2 + rate 4 + gain 2 + mapping 1）。
const OPUS_HEAD_MIN_LEN: usize = 19;

/// 输入容器类型（按魔数判定）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioFormat {
    /// RIFF/WAVE（`decode_wav` 支持的全部 PCM/float 变体）。
    Wav,
    /// EBML（WebM / Matroska）。
    WebM,
    /// ISO BMFF（MP4 / M4A）。
    Mp4,
}

impl AudioFormat {
    /// 日志/错误文案里的名字。
    pub fn label(self) -> &'static str {
        match self {
            AudioFormat::Wav => "WAV",
            AudioFormat::WebM => "WebM",
            AudioFormat::Mp4 => "MP4",
        }
    }
}

/// 按文件头魔数嗅探容器类型；不认识的返回 `None`。
pub fn sniff_format(bytes: &[u8]) -> Option<AudioFormat> {
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WAVE" {
        return Some(AudioFormat::Wav);
    }
    if bytes.len() >= 4 && bytes[0..4] == [0x1A, 0x45, 0xDF, 0xA3] {
        return Some(AudioFormat::WebM);
    }
    if bytes.len() >= 12 && &bytes[4..8] == b"ftyp" {
        return Some(AudioFormat::Mp4);
    }
    None
}

/// 解码任意受支持音频：返回 `(采样率, 声道数, 单声道 f32 采样)`。
pub fn decode_audio(bytes: &[u8]) -> Result<(u32, u16, Vec<f32>)> {
    let format = sniff_format(bytes).ok_or_else(|| {
        let preview: Vec<String> = bytes
            .iter()
            .take(SNIFF_PREVIEW_BYTES)
            .map(|b| format!("{b:02X}"))
            .collect();
        let shown = if preview.is_empty() {
            "（空）".to_string()
        } else {
            format!("文件头 {}", preview.join(" "))
        };
        CoreError::Audio(format!(
            "无法识别的音频格式（{shown}）；支持 wav、WebM/Opus、MP4（Opus 或 AAC）"
        ))
    })?;
    match format {
        AudioFormat::Wav => decode_wav(bytes),
        AudioFormat::WebM | AudioFormat::Mp4 => decode_container(bytes, format),
    }
}

/// 容器解码入口：在 `catch_unwind` 边界内调用 symphonia。
///
/// symphonia 0.5.5 的 mkv 解复用对畸形 EBML 有断言 panic（`ebml.rs` 的 `invalid position`，
/// 头部删 1 字节即可触发）。这里把 panic 转成普通 `CoreError::Audio`：桥返回干净的 502，CLI 退出码 1 而不是 101。
fn decode_container(bytes: &[u8], format: AudioFormat) -> Result<(u32, u16, Vec<f32>)> {
    let label = format.label();
    match catch_unwind(AssertUnwindSafe(|| decode_container_inner(bytes, format))) {
        Ok(result) => result,
        Err(_) => Err(CoreError::Audio(format!(
            "解析 {label} 音频失败：解码器内部错误（已拦截 panic）"
        ))),
    }
}

/// symphonia 解复用 WebM / MP4，再按音轨编码（Opus / AAC）解码。
fn decode_container_inner(bytes: &[u8], format: AudioFormat) -> Result<(u32, u16, Vec<f32>)> {
    let label = format.label();
    let mss = MediaSourceStream::new(Box::new(Cursor::new(bytes.to_vec())), Default::default());
    let mut hint = Hint::new();
    hint.with_extension(match format {
        AudioFormat::WebM => "webm",
        AudioFormat::Mp4 => "mp4",
        AudioFormat::Wav => "wav",
    });
    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|e| CoreError::Audio(format!("解析 {label} 容器失败：{e}")))?;
    let mut reader = probed.format;
    let (track_id, params) = {
        let track = reader
            .tracks()
            .iter()
            .find(|t| matches!(t.codec_params.codec, CODEC_TYPE_OPUS | CODEC_TYPE_AAC))
            .ok_or_else(|| CoreError::Audio(format!("{label} 中没有 Opus/AAC 音轨")))?;
        (track.id, track.codec_params.clone())
    };
    match params.codec {
        CODEC_TYPE_OPUS => decode_opus_track(reader.as_mut(), track_id, &params),
        _ => decode_symphonia_track(reader.as_mut(), track_id, &params, label),
    }
}

/// 取 OpusHead 识别头（WebM 的 CodecPrivate / MP4 的 `dOps` 由 symphonia 还原成带魔数的 OpusHead）。
fn opus_head(params: &CodecParameters) -> Option<&[u8]> {
    params
        .extra_data
        .as_deref()
        .filter(|data| data.len() >= OPUS_HEAD_MIN_LEN && &data[..8] == b"OpusHead")
}

/// 读下一个数据包；流结束返回 `None`，其余错误带上下文返回。
fn next_packet(
    reader: &mut dyn FormatReader,
    label: &str,
) -> Result<Option<symphonia::core::formats::Packet>> {
    match reader.next_packet() {
        Ok(packet) => Ok(Some(packet)),
        Err(SymError::IoError(err)) if err.kind() == ErrorKind::UnexpectedEof => Ok(None),
        // 无 seek 目标时无法继续；按流结束处理（已解码部分照常返回）。
        Err(SymError::ResetRequired) => Ok(None),
        Err(err) => Err(CoreError::Audio(format!("读取 {label} 数据包失败：{err}"))),
    }
}

/// 时长上限检查：`frames` 为单声道采样数。
fn check_too_long(frames: usize, rate: u32) -> Result<()> {
    let limit = u64::from(rate) * MAX_DECODED_SECONDS;
    if frames as u64 > limit {
        return Err(CoreError::Audio(format!(
            "音频过长：解码后超过 {MAX_DECODED_SECONDS} 秒上限"
        )));
    }
    Ok(())
}

/// Opus 音轨：`opus::Decoder` 逐包解码（固定 48 kHz），按 OpusHead 的声道数/ pre-skip 处理，混单声道。
fn decode_opus_track(
    reader: &mut dyn FormatReader,
    track_id: u32,
    params: &CodecParameters,
) -> Result<(u32, u16, Vec<f32>)> {
    let head = opus_head(params);
    let channels = head
        .map(|h| usize::from(h[9]))
        .or_else(|| params.channels.map(|c| c.count()))
        .ok_or_else(|| CoreError::Audio("Opus 音轨缺少声道信息".to_string()))?;
    let layout = match channels {
        1 => opus::Channels::Mono,
        2 => opus::Channels::Stereo,
        other => {
            return Err(CoreError::Audio(format!(
                "不支持的 Opus 声道数：{other}（仅支持 1/2）"
            )));
        }
    };
    let pre_skip = head.map_or(0, |h| usize::from(u16::from_le_bytes([h[10], h[11]])));
    let mut decoder = opus::Decoder::new(OPUS_OUTPUT_RATE, layout)
        .map_err(|e| CoreError::Audio(format!("创建 Opus 解码器失败：{e}")))?;
    let mut scratch = vec![0f32; OPUS_MAX_SAMPLES_PER_CHANNEL * channels];
    let mut mono: Vec<f32> = Vec::new();
    let mut packets = 0usize;
    let mut bad_packets = 0usize;
    while let Some(packet) = next_packet(reader, "Opus")? {
        if packet.track_id() != track_id || packet.data.is_empty() {
            continue;
        }
        packets += 1;
        let decoded = match decoder.decode_float(&packet.data, &mut scratch, false) {
            Ok(samples) => samples,
            Err(_) => {
                bad_packets += 1;
                continue;
            }
        };
        if channels == 1 {
            mono.extend_from_slice(&scratch[..decoded]);
        } else {
            mono.extend((0..decoded).map(|i| (scratch[2 * i] + scratch[2 * i + 1]) * 0.5));
        }
        check_too_long(mono.len(), OPUS_OUTPUT_RATE)?;
    }
    if mono.is_empty() {
        return Err(CoreError::Audio(format!(
            "Opus 音轨没有可解码的音频（数据包 {packets} 个，损坏 {bad_packets} 个）"
        )));
    }
    if pre_skip > 0 && pre_skip < mono.len() {
        mono.drain(..pre_skip);
    }
    Ok((OPUS_OUTPUT_RATE, channels as u16, mono))
}

/// AAC 等 symphonia 自带解码器的音轨：逐包解码并混单声道。
fn decode_symphonia_track(
    reader: &mut dyn FormatReader,
    track_id: u32,
    params: &CodecParameters,
    label: &str,
) -> Result<(u32, u16, Vec<f32>)> {
    let mut decoder = symphonia::default::get_codecs()
        .make(params, &DecoderOptions::default())
        .map_err(|e| CoreError::Audio(format!("创建 {label} 音轨解码器失败：{e}")))?;
    let mut rate = params.sample_rate.unwrap_or(0);
    let mut channels = 0usize;
    let mut mono: Vec<f32> = Vec::new();
    let mut bad_packets = 0usize;
    while let Some(packet) = next_packet(reader, label)? {
        if packet.track_id() != track_id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(decoded) => decoded,
            Err(SymError::DecodeError(_)) | Err(SymError::IoError(_)) => {
                bad_packets += 1;
                continue;
            }
            Err(SymError::ResetRequired) => {
                decoder.reset();
                bad_packets += 1;
                continue;
            }
            Err(err) => return Err(CoreError::Audio(format!("解码 {label} 数据包失败：{err}"))),
        };
        let spec = *decoded.spec();
        let count = spec.channels.count();
        if count == 0 || spec.rate == 0 {
            continue;
        }
        rate = spec.rate;
        channels = count;
        let mut buffer = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
        buffer.copy_interleaved_ref(decoded);
        let samples = buffer.samples();
        if count == 1 {
            mono.extend_from_slice(samples);
        } else {
            mono.extend(
                samples
                    .chunks_exact(count)
                    .map(|frame| frame.iter().sum::<f32>() / count as f32),
            );
        }
        check_too_long(mono.len(), rate)?;
    }
    if mono.is_empty() || rate == 0 || channels == 0 {
        return Err(CoreError::Audio(format!(
            "{label} 音轨没有可解码的音频（损坏数据包 {bad_packets} 个）"
        )));
    }
    Ok((rate, channels.min(u16::MAX as usize) as u16, mono))
}
