//! 多容器解码测试：真实 Chromium MediaRecorder 样本（audio/mp4、audio/webm，均为 Opus）与 ffmpeg 样本（AAC、live WebM）。

use std::f32::consts::TAU;
use std::io::Cursor;

use doubao_core::CoreError;
use doubao_core::audio::{audio_to_opus_packets, decode_wav, opus_duration_ms};
use doubao_core::decode::{AudioFormat, OPUS_OUTPUT_RATE, decode_audio, sniff_format};
use hound::{SampleFormat, WavSpec, WavWriter};

/// 本机 Edge 159 headless `new MediaRecorder(stream, {mimeType:"audio/mp4"})` 录出的 `audio/mp4;codecs=opus`（约 3 秒测试语音）。
const RECORDER_MP4: &[u8] = include_bytes!("fixtures/media-recorder-opus.mp4");
/// 同一方式录出的 `audio/webm;codecs=opus`。
const RECORDER_WEBM: &[u8] = include_bytes!("fixtures/media-recorder-opus.webm");
/// ffmpeg `-c:a libopus -f webm -live 1`（未知长度 Segment，模拟流式写出）。
const FFMPEG_LIVE_WEBM: &[u8] = include_bytes!("fixtures/ffmpeg-live-opus.webm");
/// ffmpeg `-c:a aac -f mp4`（AAC-LC，单声道 48 kHz）。
const FFMPEG_AAC_M4A: &[u8] = include_bytes!("fixtures/ffmpeg-aac.m4a");

fn synth_wav(rate: u32, channels: u16, frames: usize) -> Vec<u8> {
    let spec = WavSpec {
        channels,
        sample_rate: rate,
        bits_per_sample: 16,
        sample_format: SampleFormat::Int,
    };
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = WavWriter::new(&mut cursor, spec).expect("创建 wav writer");
        for i in 0..frames {
            let t = i as f32 / rate as f32;
            let sample = ((TAU * 440.0 * t).sin() * 0.5 * 32767.0) as i16;
            for _ in 0..channels {
                writer.write_sample(sample).unwrap();
            }
        }
        writer.finalize().expect("写入 wav 尾部");
    }
    cursor.into_inner()
}

/// 断言解码结果是「有语音信号的约 N 秒单声道」。
fn assert_speech_like(mono: &[f32], min_secs: f64, max_secs: f64, label: &str) {
    let secs = mono.len() as f64 / f64::from(OPUS_OUTPUT_RATE);
    assert!(
        secs >= min_secs && secs <= max_secs,
        "{label}: 解码时长 {secs:.3}s 不在 [{min_secs}, {max_secs}] 秒内"
    );
    assert!(
        mono.iter().all(|s| s.is_finite()),
        "{label}: 解码结果含非有限值"
    );
    let peak = mono.iter().fold(0f32, |acc, s| acc.max(s.abs()));
    let rms = (mono.iter().map(|s| s * s).sum::<f32>() / mono.len() as f32).sqrt();
    assert!(peak > 0.05, "{label}: 峰值过低 {peak}，疑似静音");
    assert!(rms > 0.01, "{label}: RMS 过低 {rms}，疑似静音");
}

#[test]
fn sniff_format_uses_magic_bytes() {
    assert_eq!(sniff_format(RECORDER_MP4), Some(AudioFormat::Mp4));
    assert_eq!(sniff_format(RECORDER_WEBM), Some(AudioFormat::WebM));
    assert_eq!(sniff_format(FFMPEG_LIVE_WEBM), Some(AudioFormat::WebM));
    assert_eq!(sniff_format(FFMPEG_AAC_M4A), Some(AudioFormat::Mp4));
    let wav = synth_wav(16000, 1, 160);
    assert_eq!(sniff_format(&wav), Some(AudioFormat::Wav));
    assert_eq!(sniff_format(b"hello world, not audio"), None);
    assert_eq!(sniff_format(b""), None);
    assert_eq!(sniff_format(b"RIFF\0\0\0\0WAVE"), Some(AudioFormat::Wav));
    assert_eq!(sniff_format(b"RIFF\0\0\0\0AVI "), None);
    assert_eq!(sniff_format(b"\x1a\x45\xdf\xa3"), Some(AudioFormat::WebM));
    assert_eq!(AudioFormat::Mp4.label(), "MP4");
}

#[test]
fn decode_audio_reads_wav_through_same_entry() {
    let wav = synth_wav(16000, 2, 3200);
    let (rate, channels, mono) = decode_audio(&wav).expect("解码 wav");
    let (wav_rate, wav_channels, wav_mono) = decode_wav(&wav).expect("decode_wav");
    assert_eq!((rate, channels), (wav_rate, wav_channels));
    assert_eq!(mono, wav_mono);
    assert_eq!(rate, 16000);
    assert_eq!(channels, 2);
}

#[test]
fn decode_audio_reads_media_recorder_mp4_opus() {
    let (rate, channels, mono) = decode_audio(RECORDER_MP4).expect("解码 MediaRecorder MP4/Opus");
    assert_eq!(rate, OPUS_OUTPUT_RATE);
    assert_eq!(channels, 2);
    assert_speech_like(&mono, 2.5, 3.6, "MediaRecorder MP4");
}

#[test]
fn decode_audio_reads_media_recorder_webm_opus() {
    let (rate, channels, mono) = decode_audio(RECORDER_WEBM).expect("解码 MediaRecorder WebM/Opus");
    assert_eq!(rate, OPUS_OUTPUT_RATE);
    assert_eq!(channels, 2);
    assert_speech_like(&mono, 2.5, 3.6, "MediaRecorder WebM");
}

#[test]
fn decode_audio_reads_live_webm_opus() {
    let (rate, channels, mono) = decode_audio(FFMPEG_LIVE_WEBM).expect("解码 live WebM/Opus");
    assert_eq!(rate, OPUS_OUTPUT_RATE);
    assert_eq!(channels, 1);
    assert_speech_like(&mono, 3.3, 3.7, "live WebM");
}

#[test]
fn decode_audio_reads_aac_mp4() {
    let (rate, channels, mono) = decode_audio(FFMPEG_AAC_M4A).expect("解码 AAC/M4A");
    assert_eq!(rate, OPUS_OUTPUT_RATE);
    assert_eq!(channels, 1);
    assert_speech_like(&mono, 3.3, 3.7, "AAC M4A");
}

#[test]
fn decode_audio_rejects_unknown_and_truncated_input() {
    let err = decode_audio(b"hello world, not audio").unwrap_err();
    match err {
        CoreError::Audio(message) => {
            assert!(message.contains("无法识别的音频格式"), "{message}");
            assert!(
                message.contains("68 65 6C 6C 6F"),
                "应带文件头十六进制：{message}"
            );
        }
        other => panic!("期望 Audio 错误，得到 {other:?}"),
    }

    let truncated_mp4 = decode_audio(&RECORDER_MP4[..16]).unwrap_err();
    assert!(
        matches!(&truncated_mp4, CoreError::Audio(m) if m.contains("MP4")),
        "截断 MP4 应报 MP4 容器错误：{truncated_mp4:?}"
    );

    let truncated_webm = decode_audio(&RECORDER_WEBM[..8]).unwrap_err();
    assert!(
        matches!(&truncated_webm, CoreError::Audio(m) if m.contains("WebM")),
        "截断 WebM 应报 WebM 容器错误：{truncated_webm:?}"
    );

    let empty = decode_audio(b"").unwrap_err();
    assert!(
        matches!(&empty, CoreError::Audio(m) if m.contains("无法识别的音频格式（（空））")),
        "空输入应报错并注明（空）：{empty:?}"
    );
}

#[test]
fn decode_audio_turns_malformed_webm_panic_into_error() {
    // 头部偏移 112 删 1 字节会让 symphonia 0.5.5 的 mkv 解复用断言 panic（ebml.rs `invalid position`）；
    // decode_audio 必须在 catch_unwind 边界把它转成普通 Audio 错误（测试进程仍会打印 panic 钩子输出，属正常）。
    let mut mutated = RECORDER_WEBM.to_vec();
    mutated.remove(112);
    let err = decode_audio(&mutated).unwrap_err();
    match err {
        CoreError::Audio(message) => {
            assert!(message.contains("WebM"), "{message}");
            assert!(
                message.contains("已拦截 panic") || message.contains("WebM"),
                "应带上下文：{message}"
            );
        }
        other => panic!("期望 Audio 错误，得到 {other:?}"),
    }
}

#[test]
fn decode_audio_keeps_complete_fragments_when_truncated_at_fragment_boundary() {
    // 语义说明：在分片边界（首个 moof+mdat 结束处）截断时，已完整的分片照常解码为部分音频；
    // 其它截断点（如 641 B，首分片不完整）报错。见 devlog 011「未验证项/边界」。
    let partial = decode_audio(&RECORDER_MP4[..21048]).expect("分片边界截断应解出前段");
    assert_eq!(partial.0, OPUS_OUTPUT_RATE);
    assert!(partial.2.len() > 48_000, "应解出至少 1 秒前段音频");
    assert!(decode_audio(&RECORDER_MP4[..641]).is_err());
}

#[test]
fn audio_to_opus_packets_covers_mp4_webm_and_aac() {
    let cases: [(&[u8], &str); 3] = [
        (RECORDER_MP4, "MediaRecorder MP4"),
        (RECORDER_WEBM, "MediaRecorder WebM"),
        (FFMPEG_AAC_M4A, "AAC M4A"),
    ];
    for (bytes, label) in cases {
        let (rate, _ch, mono) = decode_audio(bytes).expect("解码");
        let expected_ms = mono.len() as f64 * 1000.0 / f64::from(rate);
        let packets = audio_to_opus_packets(bytes).expect("转 Opus 包");
        assert!(!packets.is_empty(), "{label}: 没有 Opus 包");
        let total_ms: f64 = packets.iter().map(|p| opus_duration_ms(p)).sum();
        assert!(
            (total_ms - expected_ms).abs() <= 20.0,
            "{label}: Opus 包总时长 {total_ms:.1}ms 与解码时长 {expected_ms:.1}ms 相差超过 20ms"
        );
        assert!(
            packets.iter().all(|p| !p.is_empty()),
            "{label}: 存在空 Opus 包"
        );
    }
}
