//! 协议帧：`WebSocketRequest`（上行）与 `WebSocketResponse`（下行）编解码。
//!
//! 字段表见 `docs/specs/doubao-ime-speech-protocol.md` §2、§3。

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::error::{CoreError, Result};

/// 固定 appkey（静 §1.1）。
pub const APPKEY: &str = "OrnqKvSSrs";
/// 固定 aid。
pub const AID: &str = "685343";
/// 上报版本。
pub const APP_VERSION: &str = "1.1.3";
/// WSS 端点。
pub const WS_URL: &str = "wss://frontier-audio-ime-ws.doubao.com/ocean/api/v1/ws";

/// 自动修正对（下行最终帧 `extra.fast_modify_pairs` 元素）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModifyPair {
    #[serde(default)]
    pub ori_src: String,
    #[serde(default)]
    pub ori_dst: String,
    #[serde(default)]
    pub src: String,
    #[serde(default)]
    pub dst: String,
    #[serde(default, rename = "type")]
    pub kinds: Vec<String>,
}

/// 下行 `results[]` 元素。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ResultItem {
    pub text: String,
    pub is_interim: bool,
    pub is_vad_finished: bool,
    pub stream_asr_finish: bool,
    pub seq_id: Option<u64>,
}

/// 下行结果帧 payload JSON 解析结果。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PayloadInfo {
    pub results: Vec<ResultItem>,
    /// `results` 为 null/缺失（心跳 ack 帧）。
    pub is_ack: bool,
    pub packet_number: Option<u64>,
    pub heartbeat_num: Option<u64>,
    pub vad_start: bool,
    pub seq_id: Option<u64>,
    pub modify_pairs: Vec<ModifyPair>,
}

/// 下行信封 `WebSocketResponse`。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ResponseFrame {
    pub task_id: String,
    pub message_id: String,
    pub namespace: String,
    pub event: String,
    pub status_code: i64,
    pub status_text: String,
    pub payload: String,
    pub seq_id: u64,
    pub log_id: String,
}

/// 无符号 varint 编码。
pub fn varint(mut n: u64) -> Vec<u8> {
    let mut out = Vec::with_capacity(10);
    loop {
        let byte = (n & 0x7F) as u8;
        n >>= 7;
        if n == 0 {
            out.push(byte);
            return out;
        }
        out.push(byte | 0x80);
    }
}

fn push_bytes_field(out: &mut Vec<u8>, field: u32, data: &[u8]) {
    out.extend_from_slice(&varint(u64::from((field << 3) | 2)));
    out.extend_from_slice(&varint(data.len() as u64));
    out.extend_from_slice(data);
}

fn push_str_field(out: &mut Vec<u8>, field: u32, value: &str) {
    push_bytes_field(out, field, value.as_bytes());
}

fn push_varint_field(out: &mut Vec<u8>, field: u32, value: u64) {
    out.extend_from_slice(&varint(u64::from(field << 3)));
    out.extend_from_slice(&varint(value));
}

/// `StartTask` 帧（f2 appkey、f3 ASR、f5 StartTask、f8 task_id）。
pub fn start_task(task_id: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(80);
    push_str_field(&mut out, 2, APPKEY);
    push_str_field(&mut out, 3, "ASR");
    push_str_field(&mut out, 5, "StartTask");
    push_str_field(&mut out, 8, task_id);
    out
}

/// `StartSession` 帧（f2、f3、f5、f6 JSON）。
pub fn start_session(app_name: &str) -> Vec<u8> {
    let asr_params = json!({
        "enable_global_tracking": true,
        "max_asr_result_size": 1500,
        "max_send_text_size": 6000,
    })
    .to_string();
    let vpn_params = json!({
        "max_wait_switch_offline_time": 5000,
        "max_wait_switch_to_cell_time": 3000,
        "offline_wait_online_interval_time": 5000,
        "offline_wait_online_time": 10000,
        "send_ping_interval_time": 10000,
        "switch_network_ping_timeout": 5000,
    });
    let payload = json!({
        "audio_info": {"channel": 1, "format": "speech_opus", "sample_rate": 16000},
        "enable_speech_rejection": true,
        "extra": {
            "app_name": app_name,
            "app_version": APP_VERSION,
            "asr_params": asr_params,
            "asr_vpn_params": vpn_params,
            "cell_compress_rate": 4,
        },
    });
    let body = payload.to_string();
    let mut out = Vec::with_capacity(body.len() + 64);
    push_str_field(&mut out, 2, APPKEY);
    push_str_field(&mut out, 3, "ASR");
    push_str_field(&mut out, 5, "StartSession");
    push_bytes_field(&mut out, 6, body.as_bytes());
    out
}

/// `TaskRequest` 帧（f3 ASR、f5 TaskRequest、f6 timestamp_ms、f7 opus、f8 task_id、f9 seq）。
pub fn task_request(task_id: &str, seq: u64, ts_ms: u64, opus: &[u8]) -> Vec<u8> {
    let body = json!({"timestamp_ms": ts_ms}).to_string();
    let mut out = Vec::with_capacity(opus.len() + 128);
    push_str_field(&mut out, 3, "ASR");
    push_str_field(&mut out, 5, "TaskRequest");
    push_str_field(&mut out, 6, &body);
    push_bytes_field(&mut out, 7, opus);
    push_str_field(&mut out, 8, task_id);
    push_varint_field(&mut out, 9, seq);
    out
}

/// `FinishSession` 帧（f2、f3、f5、f8 task_id）。
pub fn finish_session(task_id: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(80);
    push_str_field(&mut out, 2, APPKEY);
    push_str_field(&mut out, 3, "ASR");
    push_str_field(&mut out, 5, "FinishSession");
    push_str_field(&mut out, 8, task_id);
    out
}

struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn remaining(&self) -> usize {
        self.bytes.len() - self.pos
    }

    fn read_varint(&mut self) -> Result<u64> {
        let mut value: u64 = 0;
        let mut shift: u32 = 0;
        loop {
            let byte = *self
                .bytes
                .get(self.pos)
                .ok_or_else(|| CoreError::Protocol("varint 越界".to_string()))?;
            self.pos += 1;
            if shift >= 64 {
                return Err(CoreError::Protocol("varint 超过 64 位".to_string()));
            }
            value |= u64::from(byte & 0x7F) << shift;
            if byte & 0x80 == 0 {
                return Ok(value);
            }
            shift += 7;
        }
    }

    fn take(&mut self, len: usize) -> Result<&'a [u8]> {
        if len > self.remaining() {
            return Err(CoreError::Protocol(format!(
                "字段长度越界：需要 {len} 字节，剩余 {} 字节",
                self.remaining()
            )));
        }
        let start = self.pos;
        self.pos += len;
        Ok(&self.bytes[start..self.pos])
    }

    fn read_bytes(&mut self) -> Result<&'a [u8]> {
        let raw = self.read_varint()?;
        let len = usize::try_from(raw)
            .map_err(|_| CoreError::Protocol(format!("字段长度溢出：{raw}")))?;
        self.take(len)
    }
}

/// 解析下行 `WebSocketResponse`（未知字段忽略；长度越界报 `CoreError::Protocol`）。
pub fn parse_response(bytes: &[u8]) -> Result<ResponseFrame> {
    let mut reader = Reader { bytes, pos: 0 };
    let mut frame = ResponseFrame::default();
    while reader.remaining() > 0 {
        let tag = reader.read_varint()?;
        let field = tag >> 3;
        let wire = tag & 7;
        if field == 0 {
            return Err(CoreError::Protocol("字段号为 0".to_string()));
        }
        match wire {
            0 => {
                let value = reader.read_varint()?;
                match field {
                    5 => frame.status_code = value as i64,
                    9 => frame.seq_id = value,
                    _ => {}
                }
            }
            1 => {
                let _ = reader.take(8)?;
            }
            2 => {
                let data = reader.read_bytes()?;
                match field {
                    1 => frame.task_id = String::from_utf8_lossy(data).into_owned(),
                    2 => frame.message_id = String::from_utf8_lossy(data).into_owned(),
                    3 => frame.namespace = String::from_utf8_lossy(data).into_owned(),
                    4 => frame.event = String::from_utf8_lossy(data).into_owned(),
                    6 => frame.status_text = String::from_utf8_lossy(data).into_owned(),
                    7 => frame.payload = String::from_utf8_lossy(data).into_owned(),
                    11 => frame.log_id = String::from_utf8_lossy(data).into_owned(),
                    _ => {}
                }
            }
            5 => {
                let _ = reader.take(4)?;
            }
            other => {
                return Err(CoreError::Protocol(format!("不支持的 wire type：{other}")));
            }
        }
    }
    Ok(frame)
}

fn value_u64(value: Option<&Value>) -> Option<u64> {
    value.and_then(Value::as_u64)
}

/// 解析下行结果帧 `payload` JSON。
pub fn parse_payload(json: &str) -> Result<PayloadInfo> {
    let value: Value = serde_json::from_str(json)
        .map_err(|e| CoreError::Protocol(format!("payload JSON 解析失败：{e}")))?;
    let Some(obj) = value.as_object() else {
        return Err(CoreError::Protocol("payload 不是 JSON 对象".to_string()));
    };
    let results_value = obj.get("results");
    let is_ack = match results_value {
        None | Some(Value::Null) => true,
        Some(_) => false,
    };
    let mut results = Vec::new();
    if let Some(Value::Array(items)) = results_value {
        for item in items {
            let Some(item_obj) = item.as_object() else {
                continue;
            };
            let extra = item_obj.get("extra").and_then(Value::as_object);
            results.push(ResultItem {
                text: item_obj
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                is_interim: item_obj
                    .get("is_interim")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                is_vad_finished: item_obj
                    .get("is_vad_finished")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                stream_asr_finish: item_obj
                    .get("stream_asr_finish")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                seq_id: extra.and_then(|e| value_u64(e.get("seq_id"))),
            });
        }
    }
    let extra = obj.get("extra").and_then(Value::as_object);
    let modify_pairs = extra
        .and_then(|e| e.get("fast_modify_pairs"))
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| serde_json::from_value::<ModifyPair>(item.clone()).ok())
                .collect()
        })
        .unwrap_or_default();
    Ok(PayloadInfo {
        results,
        is_ack,
        packet_number: extra.and_then(|e| value_u64(e.get("packet_number"))),
        heartbeat_num: extra.and_then(|e| value_u64(e.get("heartbeat_num"))),
        vad_start: extra
            .and_then(|e| e.get("vad_start"))
            .and_then(Value::as_bool)
            .unwrap_or(false),
        seq_id: extra.and_then(|e| value_u64(e.get("seq_id"))),
        modify_pairs,
    })
}
