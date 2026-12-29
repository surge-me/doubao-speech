//! axum 路由与处理：`GET /health`、`GET /v1/models`、`POST /v1/audio/transcriptions`。

use std::sync::Arc;
use std::time::Instant;

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::header::{CONTENT_LENGTH, CONTENT_TYPE};
use axum::http::{HeaderMap, HeaderValue, Method, Uri};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use doubao_core::CoreError;
use doubao_core::client::{TranscribeOptions, Transcription, transcribe_audio};
use doubao_core::config::BridgeConfig;
use serde::Serialize;

use crate::error::{ApiError, ErrorNote};
use crate::log::ACCESS_TARGET;
use crate::multipart::{MultipartError, parse_multipart};

/// 识别函数签名：输入音频字节（wav / WebM / MP4），输出识别结果或错误文案（测试可注入假实现）。
pub type TranscribeFn = Arc<dyn Fn(&[u8]) -> Result<Transcription, String> + Send + Sync>;

pub const SERVICE_NAME: &str = "doubao-speech";
pub const MODEL_ID: &str = doubao_core::api::MODEL_ID;
pub const MODEL_OWNER: &str = "doubao-speech";
pub const DEFAULT_LANGUAGE: &str = "zh";
pub const DEFAULT_RESPONSE_FORMAT: &str = "json";

/// 路由共享状态。
#[derive(Clone)]
pub struct AppState {
    pub transcribe: TranscribeFn,
    pub max_body_bytes: usize,
}

impl AppState {
    pub fn new(transcribe: TranscribeFn, max_body_bytes: usize) -> Self {
        Self {
            transcribe,
            max_body_bytes,
        }
    }

    /// 真实实现：闭包内调 `doubao_core::client::transcribe_audio`（wav / WebM / MP4 按魔数嗅探）。
    pub fn with_real_transcribe(cfg: BridgeConfig) -> Self {
        let max_body_bytes = cfg.max_body_bytes;
        let transcribe: TranscribeFn = Arc::new(move |audio: &[u8]| real_transcribe(&cfg, audio));
        Self::new(transcribe, max_body_bytes)
    }
}

/// 同步闭包桥接异步 core：每次调用建 current-thread 运行时（在 `spawn_blocking` 线程里执行）。
fn real_transcribe(cfg: &BridgeConfig, audio: &[u8]) -> Result<Transcription, String> {
    let opts = TranscribeOptions::from_config(cfg).map_err(|err| err.to_string())?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|err| format!("创建 tokio 运行时失败：{err}"))?;
    match runtime.block_on(transcribe_audio(audio, &opts)) {
        Ok(transcription) => Ok(transcription),
        Err(CoreError::Timeout(msg)) => Err(format!("timeout: {msg}")),
        Err(err) => Err(err.to_string()),
    }
}

/// 组装路由（含访问日志中间件、404/405 JSON 兜底）。
pub fn build_router(state: AppState) -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/v1/models", get(models))
        .route("/v1/audio/transcriptions", post(transcriptions))
        .fallback(not_found)
        .method_not_allowed_fallback(method_not_allowed)
        .layer(middleware::from_fn(access_log))
        .with_state(state)
}

/// 访问日志扩展：识别文本字符数，供中间件写 `text_len=`。
#[derive(Debug, Clone, Copy)]
struct TextLen(usize);

async fn access_log(req: Request, next: Next) -> Response {
    let method = req.method().clone();
    let path = req.uri().path().to_string();
    let start = Instant::now();
    let mut response = next.run(req).await;
    let elapsed_ms = start.elapsed().as_millis();
    let status = response.status().as_u16();
    let text_len = response
        .extensions_mut()
        .remove::<TextLen>()
        .map_or(0, |t| t.0);
    let error_note = response.extensions_mut().remove::<ErrorNote>();
    let mut line = format!("{method} {path} {status} {elapsed_ms}ms text_len={text_len}");
    if let Some(note) = error_note {
        line.push_str(" error=\"");
        line.push_str(&log_error_detail(&note.0));
        line.push('"');
    }
    tracing::info!(target: ACCESS_TARGET, "{line}");
    response
}

/// 访问日志里的错误原因：单行、去引号与控制字符（含 ESC 等，防终端控制序列），最多保留 200 个字符（超长截断并加 `…`）。
fn log_error_detail(message: &str) -> String {
    const MAX_CHARS: usize = 200;
    let cleaned: String = message
        .chars()
        .map(|c| match c {
            c if c.is_control() => ' ',
            '"' => '\'',
            other => other,
        })
        .collect();
    if cleaned.chars().count() <= MAX_CHARS {
        cleaned
    } else {
        let mut out: String = cleaned.chars().take(MAX_CHARS).collect();
        out.push('…');
        out
    }
}

async fn not_found(uri: Uri) -> ApiError {
    ApiError::not_found(format!("not found: {}", uri.path()))
}

async fn method_not_allowed(method: Method, uri: Uri) -> ApiError {
    ApiError::method_not_allowed(format!("method not allowed: {method} {}", uri.path()))
}

#[derive(Serialize)]
struct HealthResponse {
    ok: bool,
    service: &'static str,
    version: &'static str,
}

async fn health() -> Json<HealthResponse> {
    Json(HealthResponse {
        ok: true,
        service: SERVICE_NAME,
        version: env!("CARGO_PKG_VERSION"),
    })
}

#[derive(Serialize)]
struct ModelsResponse {
    object: &'static str,
    data: Vec<ModelInfo>,
}

#[derive(Serialize)]
struct ModelInfo {
    id: &'static str,
    object: &'static str,
    owned_by: &'static str,
}

async fn models() -> Json<ModelsResponse> {
    Json(ModelsResponse {
        object: "list",
        data: vec![ModelInfo {
            id: MODEL_ID,
            object: "model",
            owned_by: MODEL_OWNER,
        }],
    })
}

#[derive(Serialize)]
struct JsonResponse<'a> {
    text: &'a str,
}

#[derive(Serialize)]
struct VerboseJsonResponse<'a> {
    task: &'static str,
    language: &'a str,
    duration: f64,
    text: &'a str,
    segments: Vec<SegmentResponse<'a>>,
}

#[derive(Serialize)]
struct SegmentResponse<'a> {
    id: u32,
    text: &'a str,
}

async fn transcriptions(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Body,
) -> Result<Response, ApiError> {
    let content_type = headers
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let max_body_bytes = state.max_body_bytes;

    // 先看 Content-Length，超限直接 413（不必读请求体）
    let declared_len = headers
        .get(CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok());
    if let Some(len) = declared_len {
        if len > max_body_bytes as u64 {
            return Err(ApiError::payload_too_large(format!(
                "request body too large: {len} bytes exceeds limit of {max_body_bytes} bytes"
            )));
        }
    }

    // 读取请求体（带大小上限；分块传输超限同样在此报错）
    let raw = match axum::body::to_bytes(body, max_body_bytes).await {
        Ok(bytes) => bytes,
        Err(err) => {
            return Err(match declared_len {
                Some(len) if len <= max_body_bytes as u64 => {
                    ApiError::bad_request(format!("failed to read request body: {err}"))
                }
                _ => ApiError::payload_too_large(format!(
                    "request body exceeds limit of {max_body_bytes} bytes"
                )),
            });
        }
    };

    let form = parse_multipart(content_type, &raw).map_err(|err| {
        let message = match &err {
            MultipartError::NotMultipart | MultipartError::MissingBoundary => err.to_string(),
            MultipartError::Malformed(detail) => format!("invalid multipart/form-data: {detail}"),
        };
        ApiError::bad_request(message)
    })?;

    let file = form
        .file()
        .ok_or_else(|| ApiError::bad_request("missing multipart field 'file'"))?;
    if file.data.is_empty() {
        return Err(ApiError::bad_request("empty audio file"));
    }

    let response_format = form
        .field("response_format")
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let response_format = if response_format.is_empty() {
        DEFAULT_RESPONSE_FORMAT.to_string()
    } else {
        response_format
    };
    let language = form
        .field("language")
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_LANGUAGE.to_string());
    // `model` 与 `prompt` 字段按规格忽略

    let audio = file.data.clone();
    let transcribe = state.transcribe.clone();
    let joined = tokio::task::spawn_blocking(move || transcribe(audio.as_slice()))
        .await
        .map_err(|err| ApiError::bad_gateway(format!("upstream failed: {err}")))?;
    let transcription = match joined {
        Ok(transcription) => transcription,
        Err(message) => return Err(ApiError::from_upstream(&message)),
    };

    // 超时且无最终结果（核心库回落后的结果仍为空）→ 504
    if !transcription.final_result && transcription.text.is_empty() {
        return Err(ApiError::gateway_timeout("upstream timeout without result"));
    }

    let text = transcription.text.as_str();
    let text_len = text.chars().count();
    let mut response = match response_format.as_str() {
        "text" => {
            let mut resp = Response::new(Body::from(text.to_string()));
            resp.headers_mut().insert(
                CONTENT_TYPE,
                HeaderValue::from_static("text/plain; charset=utf-8"),
            );
            resp
        }
        "verbose_json" => {
            let duration = transcription.duration_ms as f64 / 1000.0;
            let payload = VerboseJsonResponse {
                task: "transcribe",
                language: &language,
                duration,
                text,
                segments: vec![SegmentResponse { id: 0, text }],
            };
            Json(payload).into_response()
        }
        // json 以及未知格式（与 Python 桥一致，回落 json）
        _ => Json(JsonResponse { text }).into_response(),
    };
    response.extensions_mut().insert(TextLen(text_len));
    Ok(response)
}
