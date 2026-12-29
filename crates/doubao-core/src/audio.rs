//! 音频：解码（wav 走本模块 `decode_wav`，WebM / MP4 走 [`crate::decode`]）→ 16 kHz 单声道 → Opus 20 ms 包
//! （16 kHz 单声道 64 kbps）。
//!
//! 协议依据：动 §8（TOC 0xbb = CELT WB 20 ms；单帧 20 ms 包实测可识别）。

use std::io::Cursor;

use hound::{SampleFormat, WavReader};

use crate::error::{CoreError, Result};

/// 输入采样率下限（Hz）：过低会在重采样到 16 kHz 时被成倍放大（如 1 Hz 放大 16000 倍）。
const MIN_INPUT_RATE: u32 = 8_000;
/// 输入采样率上限（Hz）。
const MAX_INPUT_RATE: u32 = 192_000;
/// 重采样前音频时长上限（秒）：防止异常采样率或高压缩比输入耗尽内存。
const MAX_INPUT_SECONDS: u64 = 600;

/// Opus 目标采样率。
const TARGET_RATE: u32 = 16000;
/// 每包采样数（20 ms @ 16 kHz）。
const SAMPLES_PER_PACKET: usize = 320;
/// 低通 FIR 抽头数。
const LOWPASS_TAPS: usize = 31;

/// 解码 wav：返回 (采样率, 声道数, 单声道混音后的 f32 采样，范围 [-1, 1])。
pub fn decode_wav(bytes: &[u8]) -> Result<(u32, u16, Vec<f32>)> {
    let mut reader = WavReader::new(Cursor::new(bytes))
        .map_err(|e| CoreError::Audio(format!("解析 wav 失败：{e}")))?;
    let spec = reader.spec();
    if spec.channels == 0 {
        return Err(CoreError::Audio("wav 声道数为 0".to_string()));
    }
    if spec.sample_rate == 0 {
        return Err(CoreError::Audio("wav 采样率为 0".to_string()));
    }
    let raw: Vec<f32> = match spec.sample_format {
        SampleFormat::Float => {
            if spec.bits_per_sample != 32 {
                return Err(CoreError::Audio(format!(
                    "不支持的浮点位深：{}",
                    spec.bits_per_sample
                )));
            }
            reader
                .samples::<f32>()
                .map(|sample| sample.map(|v| v.clamp(-1.0, 1.0)))
                .collect::<std::result::Result<Vec<_>, _>>()
                .map_err(|e| CoreError::Audio(format!("读取 wav 采样失败：{e}")))?
        }
        SampleFormat::Int => {
            let bits = spec.bits_per_sample;
            if !(1..=32).contains(&bits) {
                return Err(CoreError::Audio(format!("不支持的整数位深：{bits}")));
            }
            let scale = (1u64 << (bits - 1)) as f32;
            reader
                .samples::<i32>()
                .map(|sample| sample.map(|v| v as f32 / scale))
                .collect::<std::result::Result<Vec<_>, _>>()
                .map_err(|e| CoreError::Audio(format!("读取 wav 采样失败：{e}")))?
        }
    };
    let channels = spec.channels as usize;
    let mono = if channels == 1 {
        raw
    } else {
        raw.chunks_exact(channels)
            .map(|frame| frame.iter().copied().sum::<f32>() / channels as f32)
            .collect()
    };
    Ok((spec.sample_rate, spec.channels, mono))
}

/// 抗混叠低通（Hamming 窗 sinc FIR）；只在降采样时使用。
fn lowpass(input: &[f32], in_rate: f64, cutoff_hz: f64) -> Vec<f32> {
    let fc = cutoff_hz / in_rate;
    if !(0.0..0.5).contains(&fc) {
        return input.to_vec();
    }
    let half = (LOWPASS_TAPS / 2) as isize;
    let mut kernel = vec![0f32; LOWPASS_TAPS];
    let mut sum = 0f64;
    for (i, slot) in kernel.iter_mut().enumerate() {
        let n = i as f64 - half as f64;
        let x = 2.0 * fc * n;
        let sinc = if x.abs() < 1e-12 {
            1.0
        } else {
            let px = std::f64::consts::PI * x;
            px.sin() / px
        };
        let window =
            0.54 - 0.46 * (2.0 * std::f64::consts::PI * i as f64 / (LOWPASS_TAPS - 1) as f64).cos();
        let value = 2.0 * fc * sinc * window;
        *slot = value as f32;
        sum += value;
    }
    if sum.abs() > 1e-12 {
        for slot in &mut kernel {
            *slot = (*slot as f64 / sum) as f32;
        }
    }
    let mut out = vec![0f32; input.len()];
    for (i, slot) in out.iter_mut().enumerate() {
        let mut acc = 0f32;
        for (j, &tap) in kernel.iter().enumerate() {
            let src = i as isize + j as isize - half;
            if src >= 0 && (src as usize) < input.len() {
                acc += input[src as usize] * tap;
            }
        }
        *slot = acc;
    }
    out
}

/// 重采样到 16 kHz（带抗混叠低通的插值；输入已是 16 kHz 时原样返回）。
pub fn resample_to_16k(mono: &[f32], in_rate: u32) -> Vec<f32> {
    if mono.is_empty() || in_rate == TARGET_RATE {
        return mono.to_vec();
    }
    if in_rate == 0 {
        return Vec::new();
    }
    let filtered;
    let source: &[f32] = if in_rate > TARGET_RATE {
        filtered = lowpass(mono, f64::from(in_rate), f64::from(TARGET_RATE) * 0.45);
        &filtered
    } else {
        mono
    };
    let out_len = (source.len() as u64 * u64::from(TARGET_RATE) / u64::from(in_rate)) as usize;
    if out_len == 0 {
        return Vec::new();
    }
    let step = f64::from(in_rate) / f64::from(TARGET_RATE);
    let last = source.len() - 1;
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let pos = i as f64 * step;
        let idx = pos.floor() as usize;
        let frac = (pos - idx as f64) as f32;
        let a = source[idx.min(last)];
        let b = source[(idx + 1).min(last)];
        out.push(a + (b - a) * frac);
    }
    out
}

/// 把 16 kHz 单声道 f32 采样编码为 Opus 20 ms 包（320 采样/包，64 kbps，voip；末包不足补零）。
pub fn encode_opus_20ms(pcm_16k: &[f32]) -> Result<Vec<Vec<u8>>> {
    if pcm_16k.is_empty() {
        return Ok(Vec::new());
    }
    let mut encoder = opus::Encoder::new(16000, opus::Channels::Mono, opus::Application::Voip)
        .map_err(|e| CoreError::Audio(format!("创建 Opus 编码器失败：{e}")))?;
    encoder
        .set_bitrate(opus::Bitrate::Bits(64000))
        .map_err(|e| CoreError::Audio(format!("设置 Opus 码率失败：{e}")))?;
    let mut packets = Vec::with_capacity(pcm_16k.len().div_ceil(SAMPLES_PER_PACKET));
    let mut frame = [0f32; SAMPLES_PER_PACKET];
    for chunk in pcm_16k.chunks(SAMPLES_PER_PACKET) {
        frame.fill(0.0);
        frame[..chunk.len()].copy_from_slice(chunk);
        let packet = encoder
            .encode_vec_float(&frame, 4000)
            .map_err(|e| CoreError::Audio(format!("Opus 编码失败：{e}")))?;
        packets.push(packet);
    }
    Ok(packets)
}

/// wav 字节 → Opus 包序列。
pub fn wav_to_opus_packets(wav: &[u8]) -> Result<Vec<Vec<u8>>> {
    let (rate, _ch, mono) = decode_wav(wav)?;
    mono_to_opus_packets(rate, &mono)
}

/// 任意受支持音频（wav / WebM / MP4，按魔数嗅探，见 [`crate::decode`]）→ Opus 包序列。
pub fn audio_to_opus_packets(bytes: &[u8]) -> Result<Vec<Vec<u8>>> {
    let (rate, _ch, mono) = crate::decode::decode_audio(bytes)?;
    mono_to_opus_packets(rate, &mono)
}

/// 重采样前的输入校验：采样率在 8–192 kHz，时长不超过 600 秒。
fn validate_pcm(rate: u32, frames: usize) -> Result<()> {
    if !(MIN_INPUT_RATE..=MAX_INPUT_RATE).contains(&rate) {
        return Err(CoreError::Audio(format!(
            "不支持的采样率：{rate} Hz（支持 {MIN_INPUT_RATE}–{MAX_INPUT_RATE} Hz）"
        )));
    }
    let limit = u64::from(rate) * MAX_INPUT_SECONDS;
    if frames as u64 > limit {
        return Err(CoreError::Audio(format!(
            "音频过长：超过 {MAX_INPUT_SECONDS} 秒上限"
        )));
    }
    Ok(())
}

/// 单声道采样（任意受支持采样率）→ 校验 → 16 kHz → Opus 20 ms 包。
fn mono_to_opus_packets(rate: u32, mono: &[f32]) -> Result<Vec<Vec<u8>>> {
    validate_pcm(rate, mono.len())?;
    let pcm = resample_to_16k(mono, rate);
    encode_opus_20ms(&pcm)
}

/// Opus 包时长（毫秒）：按 TOC config/code 计算（20 ms 帧 = 20；双帧 = 40）。
pub fn opus_duration_ms(pkt: &[u8]) -> f64 {
    let Some(&toc) = pkt.first() else {
        return 20.0;
    };
    let config = toc >> 3;
    let code = toc & 0x03;
    let frame_ms = if config < 12 {
        [10.0, 20.0, 40.0, 60.0][usize::from(config & 3)]
    } else if config < 16 {
        [10.0, 20.0][usize::from(config & 1)]
    } else {
        [2.5, 5.0, 10.0, 20.0][usize::from(config & 3)]
    };
    let frames = match code {
        0 => 1,
        1 | 2 => 2,
        _ => {
            let count = pkt.get(1).copied().unwrap_or(1) & 0x3F;
            u64::from(count.max(1))
        }
    };
    frame_ms * frames as f64
}
