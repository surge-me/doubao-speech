//! OpenAI 风格错误响应：`{"error":{"message","type","param":null,"code":null}}`。

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Serialize;

/// API 错误（统一转成 OpenAI 风格错误体）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiError {
    pub status: StatusCode,
    pub error_type: &'static str,
    pub message: String,
}

impl ApiError {
    pub fn new(status: StatusCode, error_type: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            error_type,
            message: message.into(),
        }
    }

    pub fn bad_request(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "invalid_request_error", message)
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, "invalid_request_error", message)
    }

    pub fn method_not_allowed(message: impl Into<String>) -> Self {
        Self::new(
            StatusCode::METHOD_NOT_ALLOWED,
            "invalid_request_error",
            message,
        )
    }

    pub fn payload_too_large(message: impl Into<String>) -> Self {
        Self::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "invalid_request_error",
            message,
        )
    }

    pub fn bad_gateway(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_GATEWAY, "upstream_error", message)
    }

    pub fn gateway_timeout(message: impl Into<String>) -> Self {
        Self::new(StatusCode::GATEWAY_TIMEOUT, "upstream_timeout", message)
    }

    /// 把 `transcribe` 闭包返回的错误文案映射为 502 或 504。
    ///
    /// 约定：core 的 `CoreError::Timeout` 以 `timeout:` 前缀传出；其余文案里出现
    /// `timeout`/`timed out`/`超时` 也按超时处理（504 超时无结果）。
    pub fn from_upstream(raw: &str) -> Self {
        if is_timeout_text(raw) {
            Self::gateway_timeout(format!("upstream timeout without result: {raw}"))
        } else {
            Self::bad_gateway(format!("upstream failed: {raw}"))
        }
    }
}

/// 上游错误文案是否表示超时。
pub fn is_timeout_text(raw: &str) -> bool {
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();
    lower.starts_with("timeout") || lower.contains("timed out") || trimmed.contains("超时")
}

#[derive(Serialize)]
struct ErrorEnvelope {
    error: ErrorBody,
}

#[derive(Serialize)]
struct ErrorBody {
    message: String,
    #[serde(rename = "type")]
    kind: &'static str,
    param: Option<String>,
    code: Option<String>,
}

/// 错误响应扩展：原始错误文案，供访问日志中间件写出失败原因（如 `error="upstream failed: ..."`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErrorNote(pub String);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let note = ErrorNote(self.message.clone());
        let envelope = ErrorEnvelope {
            error: ErrorBody {
                message: self.message,
                kind: self.error_type,
                param: None,
                code: None,
            },
        };
        let mut response = (self.status, Json(envelope)).into_response();
        response.extensions_mut().insert(note);
        response
    }
}
