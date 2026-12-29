//! 音频链路测试：wav 合成 → 解码 → 重采样 → Opus 20 ms 编码 → 解码校验。

use std::f32::consts::TAU;
use std::io::Cursor;

use doubao_core::CoreError;
use doubao_core::audio::{
    audio_to_opus_packets, decode_wav, encode_opus_20ms, opus_duration_ms, resample_to_16k,
    wav_to_opus_packets,
};
use hound::{SampleFormat, WavSpec, WavWriter};

const RATE_44K: u32 = 44100;
const FRAMES_44K: usize = 22050; // 0.5 秒

fn synth_stereo_44k_wav() -> Vec<u8> {
    let spec = WavSpec {
        channels: 2,
        sample_rate: RATE_44K,
        bits_per_sample: 16,
        sample_format: SampleFormat::Int,
    };
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = WavWriter::new(&mut cursor, spec).expect("创建 wav writer");
        for i in 0..FRAMES_44K {
            let t = i as f32 / RATE_44K as f32;
            let left = (TAU * 440.0 * t).sin() * 0.5;
            let right = (TAU * 660.0 * t).sin() * 0.4;
            writer.write_sample((left * 32767.0) as i16).unwrap();
            writer.write_sample((right * 32767.0) as i16).unwrap();
        }
        writer.finalize().expect("写入 wav 尾部");
    }
    cursor.into_inner()
}

fn synth_float_wav(samples: &[f32]) -> Vec<u8> {
    let spec = WavSpec {
        channels: 1,
        sample_rate: 16000,
        bits_per_sample: 32,
        sample_format: SampleFormat::Float,
    };
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = WavWriter::new(&mut cursor, spec).expect("创建 float wav writer");
        for &sample in samples {
            writer.write_sample(sample).unwrap();
        }
        writer.finalize().expect("写入 float wav 尾部");
    }
    cursor.into_inner()
}

#[test]
fn decode_wav_reads_pcm16_stereo_and_downmixes() {
    let wav = synth_stereo_44k_wav();
    let (rate, channels, mono) = decode_wav(&wav).expect("解码 wav");
    assert_eq!(rate, RATE_44K);
    assert_eq!(channels, 2);
    assert_eq!(mono.len(), FRAMES_44K);
    assert!(
        mono.iter()
            .all(|s| s.is_finite() && (-1.0..=1.0).contains(s))
    );
    let peak = mono.iter().fold(0f32, |acc, s| acc.max(s.abs()));
    assert!(peak > 0.1, "混音后应保留有效信号，峰值 {peak}");
}

#[test]
fn decode_wav_reads_float32() {
    let wav = synth_float_wav(&[0.25, -0.5, 0.75, -1.0]);
    let (rate, channels, mono) = decode_wav(&wav).expect("解码 float wav");
    assert_eq!(rate, 16000);
    assert_eq!(channels, 1);
    assert_eq!(mono.len(), 4);
    assert!((mono[0] - 0.25).abs() < 1e-6);
    assert!((mono[1] + 0.5).abs() < 1e-6);
    assert!((mono[2] - 0.75).abs() < 1e-6);
    assert!((mono[3] + 1.0).abs() < 1e-6);
}

#[test]
fn decode_wav_rejects_invalid_bytes() {
    let err = decode_wav(b"definitely not a wav file").unwrap_err();
    assert!(matches!(err, CoreError::Audio(_)));
}

#[test]
fn resample_16k_is_identity_and_downsampling_preserves_signal() {
    let mono = vec![0.1f32, -0.2, 0.3, -0.4];
    assert_eq!(resample_to_16k(&mono, 16000), mono);
    assert!(resample_to_16k(&[], 44100).is_empty());

    let wav = synth_stereo_44k_wav();
    let (rate, _ch, mono) = decode_wav(&wav).unwrap();
    let resampled = resample_to_16k(&mono, rate);
    let expected = FRAMES_44K * 16000 / RATE_44K as usize;
    assert!((resampled.len() as isize - expected as isize).abs() <= 1);
    assert!(resampled.iter().all(|s| s.is_finite()));
    let peak = resampled.iter().fold(0f32, |acc, s| acc.max(s.abs()));
    assert!(peak > 0.05 && peak < 1.5, "重采样后峰值异常：{peak}");
}

#[test]
fn encode_opus_20ms_produces_decodable_packets() {
    let wav = synth_stereo_44k_wav();
    let packets = wav_to_opus_packets(&wav).expect("wav → opus");
    // 0.5 秒 @ 16 kHz = 8000 采样 = 25 个 20 ms 包。
    assert_eq!(packets.len(), 25);
    let mut decoder = opus::Decoder::new(16000, opus::Channels::Mono).expect("创建解码器");
    let mut output = vec![0i16; 5760];
    let mut total_abs: i64 = 0;
    for (index, packet) in packets.iter().enumerate() {
        assert!(!packet.is_empty(), "第 {index} 包为空");
        assert_eq!(opus_duration_ms(packet), 20.0, "第 {index} 包应为 20 ms");
        let decoded = decoder
            .decode(packet, &mut output, false)
            .unwrap_or_else(|e| panic!("第 {index} 包解码失败：{e}"));
        assert_eq!(decoded, 320, "第 {index} 包应解出 320 采样");
        total_abs += output[..decoded]
            .iter()
            .map(|s| i64::from(s.abs()))
            .sum::<i64>();
    }
    assert!(total_abs > 0, "解码后的音频不应全静音");
}

#[test]
fn encode_opus_pads_last_partial_frame() {
    let pcm = vec![0.1f32; 321];
    let packets = encode_opus_20ms(&pcm).expect("编码 321 采样");
    assert_eq!(packets.len(), 2);
    let mut decoder = opus::Decoder::new(16000, opus::Channels::Mono).unwrap();
    let mut output = vec![0i16; 5760];
    for packet in &packets {
        assert_eq!(decoder.decode(packet, &mut output, false).unwrap(), 320);
    }

    assert_eq!(encode_opus_20ms(&[0.1f32; 320]).unwrap().len(), 1);
    assert!(encode_opus_20ms(&[]).unwrap().is_empty());
}

#[test]
fn opus_duration_ms_by_toc() {
    // 金样本：0xbb 0x42 = CELT WB 20 ms × 2 帧 = 40 ms；0xb8 = 单帧 20 ms。
    assert_eq!(opus_duration_ms(&[0xBB, 0x42]), 40.0);
    assert_eq!(opus_duration_ms(&[0xB8]), 20.0);
    assert_eq!(opus_duration_ms(&[0xBB, 0x03]), 60.0);
    assert_eq!(opus_duration_ms(&[0xBB, 0x00]), 20.0);
    // SILK NB 10 ms；CELT NB 2.5 ms。
    assert_eq!(opus_duration_ms(&[0x00]), 10.0);
    assert_eq!(opus_duration_ms(&[0x80]), 2.5);
    assert_eq!(opus_duration_ms(&[]), 20.0);
}

#[test]
fn audio_to_opus_packets_rejects_absurd_sample_rate() {
    // 采样率 1 Hz 的 wav 若直接重采样会被放大 16000 倍（复核 F2）；必须在重采样前拒绝。
    let spec = WavSpec {
        channels: 1,
        sample_rate: 1,
        bits_per_sample: 16,
        sample_format: SampleFormat::Int,
    };
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = WavWriter::new(&mut cursor, spec).expect("创建 wav writer");
        for _ in 0..100 {
            writer.write_sample(0i16).unwrap();
        }
        writer.finalize().expect("写入 wav 尾部");
    }
    let err = audio_to_opus_packets(&cursor.into_inner()).unwrap_err();
    assert!(
        matches!(&err, CoreError::Audio(m) if m.contains("不支持的采样率：1 Hz")),
        "{err:?}"
    );
}

#[test]
fn audio_to_opus_packets_rejects_over_600_seconds() {
    // 8 kHz 单声道 601 秒 = 4 808 000 采样（约 9.6 MB PCM16），超过 600 秒上限（复核 F2）。
    let spec = WavSpec {
        channels: 1,
        sample_rate: 8000,
        bits_per_sample: 16,
        sample_format: SampleFormat::Int,
    };
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = WavWriter::new(&mut cursor, spec).expect("创建 wav writer");
        for _ in 0..(601 * 8000) {
            writer.write_sample(0i16).unwrap();
        }
        writer.finalize().expect("写入 wav 尾部");
    }
    let err = audio_to_opus_packets(&cursor.into_inner()).unwrap_err();
    assert!(
        matches!(&err, CoreError::Audio(m) if m.contains("超过 600 秒上限")),
        "{err:?}"
    );
}
