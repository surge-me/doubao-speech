//! doubao-server 单元测试：路由（oneshot）、multipart 解析、CLI 解析、日志与错误映射。

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::response::Response;
use doubao_core::client::Transcription;
use doubao_core::config::BridgeConfig;
use tower::ServiceExt;

use crate::app::{AppState, build_router};
use crate::cli::{parse_args, render_summary};
use crate::error::ApiError;
use crate::log::{LineFormat, LogSink};
use crate::multipart::{MultipartError, parse_multipart};

// ---------- 测试辅助 ----------

fn state_with<F>(max_body_bytes: usize, f: F) -> AppState
where
    F: Fn(&[u8]) -> Result<Transcription, String> + Send + Sync + 'static,
{
    AppState::new(Arc::new(f), max_body_bytes)
}

fn ok_text(text: &str) -> Transcription {
    Transcription {
        text: text.to_string(),
        final_result: true,
        duration_ms: 3500,
        ..Transcription::default()
    }
}

fn multipart_body(boundary: &str, parts: &[(&str, Option<&str>, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    for (name, filename, data) in parts {
        out.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        match filename {
            Some(file) => out.extend_from_slice(
                format!("Content-Disposition: form-data; name=\"{name}\"; filename=\"{file}\"\r\n")
                    .as_bytes(),
            ),
            None => out.extend_from_slice(
                format!("Content-Disposition: form-data; name=\"{name}\"\r\n").as_bytes(),
            ),
        }
        out.extend_from_slice(b"Content-Type: application/octet-stream\r\n\r\n");
        out.extend_from_slice(data);
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    out
}

fn transcription_request(content_type: &str, body: Vec<u8>) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri("/v1/audio/transcriptions")
        .header("content-type", content_type)
        .body(Body::from(body))
        .unwrap()
}

fn mp_request(boundary: &str, parts: &[(&str, Option<&str>, &[u8])]) -> Request<Body> {
    transcription_request(
        &format!("multipart/form-data; boundary={boundary}"),
        multipart_body(boundary, parts),
    )
}

fn get_request(path: &str) -> Request<Body> {
    Request::builder().uri(path).body(Body::empty()).unwrap()
}

async fn send(app: Router, req: Request<Body>) -> Response {
    app.oneshot(req).await.expect("router 不应返回错误")
}

async fn body_bytes(resp: Response) -> Vec<u8> {
    axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .expect("读取响应体失败")
        .to_vec()
}

async fn body_json(resp: Response) -> serde_json::Value {
    let bytes = body_bytes(resp).await;
    serde_json::from_slice(&bytes).expect("响应体不是合法 JSON")
}

fn content_type(resp: &Response) -> String {
    resp.headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string()
}

// ---------- 路由：health / models ----------

#[tokio::test]
async fn health_returns_ok_json() {
    let app = build_router(state_with(4096, |_| Ok(ok_text("x"))));
    let resp = send(app, get_request("/health")).await;
    assert_eq!(resp.status(), StatusCode::OK);
    assert!(content_type(&resp).starts_with("application/json"));
    let v = body_json(resp).await;
    assert_eq!(v["ok"], true);
    assert_eq!(v["service"], "doubao-speech");
    assert_eq!(v["version"], "0.1.0");
}

#[tokio::test]
async fn models_returns_openai_list() {
    let app = build_router(state_with(4096, |_| Ok(ok_text("x"))));
    let resp = send(app, get_request("/v1/models")).await;
    assert_eq!(resp.status(), StatusCode::OK);
    assert!(content_type(&resp).starts_with("application/json"));
    let v = body_json(resp).await;
    assert_eq!(v["object"], "list");
    assert_eq!(v["data"][0]["id"], "doubao-ime-asr");
    assert_eq!(v["data"][0]["object"], "model");
    assert_eq!(v["data"][0]["owned_by"], "doubao-speech");
}

// ---------- 路由：transcriptions 三种格式 ----------

#[tokio::test]
async fn transcribe_json_default_format() {
    let seen: Arc<Mutex<Vec<Vec<u8>>>> = Arc::new(Mutex::new(Vec::new()));
    let seen_in = seen.clone();
    let app = build_router(state_with(4096, move |wav| {
        seen_in.lock().unwrap().push(wav.to_vec());
        Ok(ok_text("你好世界"))
    }));
    let resp = send(
        app,
        mp_request("bnd", &[("file", Some("a.wav"), b"RIFF-data")]),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::OK);
    assert!(content_type(&resp).starts_with("application/json"));
    let v = body_json(resp).await;
    assert_eq!(v["text"], "你好世界");
    assert_eq!(seen.lock().unwrap().len(), 1);
    assert_eq!(seen.lock().unwrap()[0], b"RIFF-data".to_vec());
}

#[tokio::test]
async fn transcribe_text_format() {
    let app = build_router(state_with(4096, |_| Ok(ok_text("你好世界"))));
    let resp = send(
        app,
        mp_request(
            "bnd",
            &[
                ("file", Some("a.wav"), b"RIFF"),
                ("response_format", None, b"text"),
            ],
        ),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(content_type(&resp), "text/plain; charset=utf-8");
    assert_eq!(body_bytes(resp).await, "你好世界".as_bytes());
}

#[tokio::test]
async fn transcribe_verbose_json_format() {
    let app = build_router(state_with(4096, |_| Ok(ok_text("你好"))));
    let resp = send(
        app.clone(),
        mp_request(
            "bnd",
            &[
                ("file", Some("a.wav"), b"RIFF"),
                ("response_format", None, b"verbose_json"),
            ],
        ),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::OK);
    assert!(content_type(&resp).starts_with("application/json"));
    let v = body_json(resp).await;
    assert_eq!(v["task"], "transcribe");
    assert_eq!(v["language"], "zh");
    assert_eq!(v["duration"].as_f64(), Some(3.5));
    assert_eq!(v["text"], "你好");
    assert_eq!(v["segments"][0]["id"], 0);
    assert_eq!(v["segments"][0]["text"], "你好");

    // 显式 language 覆盖默认 zh
    let resp = send(
        app,
        mp_request(
            "bnd",
            &[
                ("file", Some("a.wav"), b"RIFF"),
                ("response_format", None, b"verbose_json"),
                ("language", None, b"en"),
            ],
        ),
    )
    .await;
    let v = body_json(resp).await;
    assert_eq!(v["language"], "en");
}

#[tokio::test]
async fn transcribe_interim_fallback_text_returns_200() {
    let app = build_router(state_with(4096, |_| {
        Ok(Transcription {
            text: "增量".to_string(),
            final_result: false,
            ..Transcription::default()
        })
    }));
    let resp = send(app, mp_request("bnd", &[("file", Some("a.wav"), b"RIFF")])).await;
    assert_eq!(resp.status(), StatusCode::OK);
    let v = body_json(resp).await;
    assert_eq!(v["text"], "增量");
}

// ---------- 路由：错误分支 ----------

#[tokio::test]
async fn missing_file_returns_400() {
    let called = Arc::new(Mutex::new(false));
    let called_in = called.clone();
    let app = build_router(state_with(4096, move |_| {
        *called_in.lock().unwrap() = true;
        Ok(ok_text("x"))
    }));
    let resp = send(
        app,
        mp_request("bnd", &[("response_format", None, b"json")]),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    assert!(content_type(&resp).starts_with("application/json"));
    let v = body_json(resp).await;
    assert_eq!(v["error"]["type"], "invalid_request_error");
    assert!(v["error"]["message"].as_str().unwrap().contains("file"));
    assert!(v["error"]["param"].is_null());
    assert!(v["error"]["code"].is_null());
    assert!(!*called.lock().unwrap());
}

#[tokio::test]
async fn invalid_multipart_returns_400() {
    let app = build_router(state_with(4096, |_| Ok(ok_text("x"))));

    // Content-Type 不是 multipart
    let resp = send(
        app.clone(),
        transcription_request("application/json", b"{}".to_vec()),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    let v = body_json(resp).await;
    assert_eq!(v["error"]["type"], "invalid_request_error");

    // 缺 boundary
    let resp = send(
        app.clone(),
        transcription_request("multipart/form-data", b"whatever".to_vec()),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);

    // 有 boundary 但请求体没有边界
    let resp = send(
        app,
        transcription_request("multipart/form-data; boundary=bnd", b"garbage".to_vec()),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn empty_file_returns_400() {
    let app = build_router(state_with(4096, |_| Ok(ok_text("x"))));
    let resp = send(app, mp_request("bnd", &[("file", Some("a.wav"), b"")])).await;
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    let v = body_json(resp).await;
    assert_eq!(v["error"]["type"], "invalid_request_error");
}

#[tokio::test]
async fn oversized_body_returns_413() {
    let app = build_router(state_with(64, |_| Ok(ok_text("x"))));
    let big = vec![b'a'; 512];
    let resp = send(
        app.clone(),
        mp_request("bnd", &[("file", Some("a.wav"), big.as_slice())]),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::PAYLOAD_TOO_LARGE);
    let v = body_json(resp).await;
    assert_eq!(v["error"]["type"], "invalid_request_error");

    // 声明 Content-Length 超限：不读请求体直接 413
    let req = Request::builder()
        .method("POST")
        .uri("/v1/audio/transcriptions")
        .header("content-type", "multipart/form-data; boundary=bnd")
        .header("content-length", "100000")
        .body(Body::empty())
        .unwrap();
    let resp = send(app, req).await;
    assert_eq!(resp.status(), StatusCode::PAYLOAD_TOO_LARGE);
}

#[tokio::test]
async fn upstream_failure_returns_502() {
    let app = build_router(state_with(4096, |_| Err("连接上游失败".to_string())));
    let resp = send(app, mp_request("bnd", &[("file", Some("a.wav"), b"RIFF")])).await;
    assert_eq!(resp.status(), StatusCode::BAD_GATEWAY);
    assert!(content_type(&resp).starts_with("application/json"));
    let v = body_json(resp).await;
    assert_eq!(v["error"]["type"], "upstream_error");
    let message = v["error"]["message"].as_str().unwrap();
    assert!(message.contains("upstream failed"));
    assert!(message.contains("连接上游失败"));
}

#[tokio::test]
async fn upstream_timeout_returns_504() {
    // 1) 核心库超时无结果：final_result=false 且 text 为空
    let app = build_router(state_with(4096, |_| Ok(Transcription::default())));
    let resp = send(app, mp_request("bnd", &[("file", Some("a.wav"), b"RIFF")])).await;
    assert_eq!(resp.status(), StatusCode::GATEWAY_TIMEOUT);
    let v = body_json(resp).await;
    assert_eq!(v["error"]["type"], "upstream_timeout");

    // 2) 闭包返回超时文案（core 的 CoreError::Timeout 以 timeout: 前缀传出）
    let app = build_router(state_with(4096, |_| {
        Err("timeout: 等待最终结果超时".to_string())
    }));
    let resp = send(app, mp_request("bnd", &[("file", Some("a.wav"), b"RIFF")])).await;
    assert_eq!(resp.status(), StatusCode::GATEWAY_TIMEOUT);
    let v = body_json(resp).await;
    assert_eq!(v["error"]["type"], "upstream_timeout");
}

#[tokio::test]
async fn unknown_path_returns_404() {
    let app = build_router(state_with(4096, |_| Ok(ok_text("x"))));
    let resp = send(app.clone(), get_request("/nope")).await;
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    assert!(content_type(&resp).starts_with("application/json"));
    let v = body_json(resp).await;
    assert_eq!(v["error"]["type"], "invalid_request_error");
    assert!(v["error"]["message"].as_str().unwrap().contains("/nope"));

    let req = Request::builder()
        .method("POST")
        .uri("/v1/unknown")
        .body(Body::empty())
        .unwrap();
    let resp = send(app, req).await;
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn wrong_method_returns_405() {
    let app = build_router(state_with(4096, |_| Ok(ok_text("x"))));
    let resp = send(app.clone(), get_request("/v1/audio/transcriptions")).await;
    assert_eq!(resp.status(), StatusCode::METHOD_NOT_ALLOWED);
    assert!(content_type(&resp).starts_with("application/json"));
    let v = body_json(resp).await;
    assert_eq!(v["error"]["type"], "invalid_request_error");
    assert!(
        v["error"]["message"]
            .as_str()
            .unwrap()
            .contains("method not allowed")
    );

    let req = Request::builder()
        .method("POST")
        .uri("/health")
        .body(Body::empty())
        .unwrap();
    let resp = send(app, req).await;
    assert_eq!(resp.status(), StatusCode::METHOD_NOT_ALLOWED);
}

// ---------- multipart 解析 ----------

#[test]
fn multipart_parses_file_and_fields() {
    let body = multipart_body(
        "bnd-1",
        &[
            ("file", Some("test.wav"), b"\x00\x01RIFF\r\n\xff"),
            ("response_format", None, b"verbose_json"),
            ("language", None, b" en "),
            ("model", None, b"doubao-ime-asr"),
        ],
    );
    let form = parse_multipart("multipart/form-data; boundary=bnd-1", &body).unwrap();
    assert_eq!(
        form.file().unwrap().data.as_slice(),
        b"\x00\x01RIFF\r\n\xff"
    );
    assert_eq!(
        form.field("response_format").as_deref(),
        Some("verbose_json")
    );
    assert_eq!(form.field("language").as_deref(), Some("en"));
    assert_eq!(form.field("model").as_deref(), Some("doubao-ime-asr"));
    assert_eq!(form.field("missing"), None);
}

#[test]
fn multipart_handles_quoted_boundary_and_preamble() {
    let mut body = b"preamble text\r\n".to_vec();
    body.extend_from_slice(&multipart_body("a b", &[("file", None, b"data")]));
    let form = parse_multipart(
        "multipart/form-data; boundary=\"a b\"; charset=utf-8",
        &body,
    )
    .unwrap();
    assert_eq!(form.file().unwrap().data.as_slice(), b"data");
}

#[test]
fn multipart_data_may_contain_boundary_prefix() {
    let data = b"aaa\r\n--bndXYZ\r\nbbb";
    let body = multipart_body("bnd", &[("file", Some("a.wav"), data)]);
    let form = parse_multipart("multipart/form-data; boundary=bnd", &body).unwrap();
    assert_eq!(form.file().unwrap().data.as_slice(), data.as_slice());
}

#[test]
fn multipart_last_duplicate_field_wins() {
    let body = multipart_body(
        "bnd",
        &[
            ("file", Some("a.wav"), b"one"),
            ("file", Some("b.wav"), b"two"),
        ],
    );
    let form = parse_multipart("multipart/form-data; boundary=bnd", &body).unwrap();
    assert_eq!(form.file().unwrap().data.as_slice(), b"two");
}

#[test]
fn multipart_unquoted_name_param() {
    let body = b"--bnd\r\nContent-Disposition: form-data; name=file; filename=x.wav\r\n\r\nabc\r\n--bnd--\r\n";
    let form = parse_multipart("multipart/form-data; boundary=bnd", body).unwrap();
    assert_eq!(form.file().unwrap().data.as_slice(), b"abc");
}

#[test]
fn multipart_lf_only_line_endings() {
    let body = b"--bnd\nContent-Disposition: form-data; name=\"file\"\n\ndata\n--bnd--\n";
    let form = parse_multipart("multipart/form-data; boundary=bnd", body).unwrap();
    assert_eq!(form.file().unwrap().data.as_slice(), b"data");
}

#[test]
fn multipart_rejects_bad_content_type() {
    assert_eq!(
        parse_multipart("application/json", b"{}"),
        Err(MultipartError::NotMultipart)
    );
    assert_eq!(
        parse_multipart("multipart/form-data", b""),
        Err(MultipartError::MissingBoundary)
    );
    assert_eq!(
        parse_multipart("multipart/form-data; boundary=", b""),
        Err(MultipartError::MissingBoundary)
    );
    assert!(matches!(
        parse_multipart("multipart/form-data; boundary=bnd", b"no boundary here"),
        Err(MultipartError::Malformed(_))
    ));
    let body = b"--bnd\r\nContent-Disposition: form-data; name=\"file\"\r\n\r\nabc";
    assert!(matches!(
        parse_multipart("multipart/form-data; boundary=bnd", body),
        Err(MultipartError::Malformed(_))
    ));
}

// ---------- CLI 解析与摘要 ----------

#[test]
fn parse_args_space_and_equals_forms() {
    let cli = parse_args(vec![
        "--config".to_string(),
        "cfg/doubao.toml".to_string(),
        "--host".to_string(),
        "127.0.0.2".to_string(),
        "--port".to_string(),
        "19000".to_string(),
        "--check".to_string(),
    ])
    .unwrap();
    assert_eq!(cli.config, Some(PathBuf::from("cfg/doubao.toml")));
    assert_eq!(cli.host.as_deref(), Some("127.0.0.2"));
    assert_eq!(cli.port, Some(19000));
    assert!(cli.check);
    assert!(!cli.help);

    let cli = parse_args(vec![
        "--config=a.toml".to_string(),
        "--host=0.0.0.0".to_string(),
        "--port=8080".to_string(),
    ])
    .unwrap();
    assert_eq!(cli.config, Some(PathBuf::from("a.toml")));
    assert_eq!(cli.host.as_deref(), Some("0.0.0.0"));
    assert_eq!(cli.port, Some(8080));
    assert!(!cli.check);
}

#[test]
fn parse_args_help_wins() {
    let cli = parse_args(vec!["--help".to_string(), "--bogus".to_string()]).unwrap();
    assert!(cli.help);
    let cli = parse_args(vec!["-h".to_string()]).unwrap();
    assert!(cli.help);
}

#[test]
fn parse_args_rejects_bad_input() {
    assert!(parse_args(vec!["--bogus".to_string()]).is_err());
    assert!(parse_args(vec!["--config".to_string()]).is_err());
    assert!(parse_args(vec!["--config".to_string(), "--host".to_string()]).is_err());
    assert!(parse_args(vec!["--host".to_string()]).is_err());
    assert!(parse_args(vec!["--port".to_string()]).is_err());
    assert!(parse_args(vec!["--port".to_string(), "0".to_string()]).is_err());
    assert!(parse_args(vec!["--port".to_string(), "70000".to_string()]).is_err());
    assert!(parse_args(vec!["--port".to_string(), "abc".to_string()]).is_err());
    assert!(parse_args(vec!["--config=".to_string()]).is_err());
}

#[test]
fn summary_hides_device_id() {
    let cfg = BridgeConfig {
        host: "127.0.0.1".to_string(),
        port: 19999,
        device_id: "9876543210987654".to_string(),
        ..BridgeConfig::default()
    };
    let text = render_summary(&cfg, Path::new("config/doubao-speech.toml"));
    assert!(text.contains("127.0.0.1:19999"));
    assert!(text.contains("配置（device_id 已填写）"));
    assert!(text.contains("doubao-speech.log"));
    assert!(!text.contains("9876543210987654"));
}

// ---------- 错误映射 ----------

#[test]
fn upstream_error_classification() {
    assert_eq!(
        ApiError::from_upstream("timeout: 超时").status,
        StatusCode::GATEWAY_TIMEOUT
    );
    assert_eq!(
        ApiError::from_upstream("等待最终结果超时").status,
        StatusCode::GATEWAY_TIMEOUT
    );
    assert_eq!(
        ApiError::from_upstream("Timed out waiting for server").status,
        StatusCode::GATEWAY_TIMEOUT
    );
    assert_eq!(
        ApiError::from_upstream("connection refused").status,
        StatusCode::BAD_GATEWAY
    );
    assert_eq!(
        ApiError::from_upstream("connection refused").error_type,
        "upstream_error"
    );
    assert_eq!(
        ApiError::from_upstream("timeout").error_type,
        "upstream_timeout"
    );
}

// ---------- 日志 ----------

#[test]
fn log_sink_writes_file() {
    use std::io::Write;
    use tracing_subscriber::fmt::MakeWriter;

    let dir = std::env::temp_dir().join(format!("doubao-server-log-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let path = dir.join("nested").join("server.log");
    let sink = LogSink::open(&path);
    {
        let mut writer = sink.make_writer();
        writer
            .write_all(b"[12:00:00] GET /health 200 0ms text_len=0\n")
            .unwrap();
        writer.flush().unwrap();
    }
    let content = std::fs::read_to_string(&path).unwrap();
    assert_eq!(content, "[12:00:00] GET /health 200 0ms text_len=0\n");
    let _ = std::fs::remove_dir_all(&dir);
}

#[derive(Clone, Default)]
struct SharedBuf(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for SharedBuf {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for SharedBuf {
    type Writer = SharedBuf;

    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

#[test]
fn access_log_line_matches_spec() {
    let buf = SharedBuf::default();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(buf.clone())
        .event_format(LineFormat)
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);
    let line = "POST /v1/audio/transcriptions 200 3420ms text_len=12";
    tracing::info!(target: "access", "{line}");
    let output = String::from_utf8(buf.0.lock().unwrap().clone()).unwrap();
    let output = output.trim_end_matches('\n');
    let bytes = output.as_bytes();
    // `[HH:MM:SS] ` 前缀 11 字节
    assert_eq!(bytes.len(), 11 + line.len());
    assert_eq!(bytes[0], b'[');
    assert_eq!(bytes[3], b':');
    assert_eq!(bytes[6], b':');
    assert_eq!(bytes[9], b']');
    assert_eq!(bytes[10], b' ');
    assert!(bytes[1..3].iter().all(|b| b.is_ascii_digit()));
    assert!(bytes[4..6].iter().all(|b| b.is_ascii_digit()));
    assert!(bytes[7..9].iter().all(|b| b.is_ascii_digit()));
    assert_eq!(&output[11..], line);
}

fn capture_access_lines<F>(future: F) -> Vec<String>
where
    F: std::future::Future<Output = ()>,
{
    let buf = SharedBuf::default();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(buf.clone())
        .event_format(LineFormat)
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);
    futures_block_on(future);
    let output = String::from_utf8(buf.0.lock().unwrap().clone()).unwrap();
    output.lines().map(str::to_string).collect()
}

fn futures_block_on<F: std::future::Future<Output = ()>>(future: F) {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("建 tokio 运行时")
        .block_on(future);
}

#[test]
fn access_log_appends_error_detail_on_failure() {
    let lines = capture_access_lines(async {
        let app = build_router(state_with(4096, |_| {
            Err("音频错误：解析 wav 失败：Ill-formed WAVE file: no RIFF tag found".to_string())
        }));
        let resp = send(
            app,
            mp_request("bnd", &[("file", Some("codex.mp4"), b"webm-bytes")]),
        )
        .await;
        assert_eq!(resp.status(), StatusCode::BAD_GATEWAY);
    });
    let line = lines
        .iter()
        .find(|l| l.contains("POST /v1/audio/transcriptions"))
        .unwrap_or_else(|| panic!("没有访问日志行：{lines:?}"));
    assert!(line.contains(" 502 "), "{line}");
    assert!(
        line.ends_with(
            "text_len=0 error=\"upstream failed: 音频错误：解析 wav 失败：Ill-formed WAVE file: no RIFF tag found\""
        ),
        "{line}"
    );
}

#[test]
fn access_log_error_detail_is_single_line_and_truncated() {
    // 含引号、换行、ESC 控制序列（\u{1b}[31m）与超长内容：必须单行、去引号、控制字符变空格、截断加省略号。
    let long_message = format!(
        "上游失败：\"引号\"\n第二行\r\n\u{1b}[31m{}",
        "长".repeat(260)
    );
    let lines = capture_access_lines(async {
        let app = build_router(state_with(4096, move |_| Err(long_message.clone())));
        let resp = send(app, mp_request("bnd", &[("file", Some("a.wav"), b"RIFF")])).await;
        assert_eq!(resp.status(), StatusCode::BAD_GATEWAY);
    });
    assert_eq!(lines.len(), 1, "错误原因必须留在同一行：{lines:?}");
    let line = &lines[0];
    assert!(
        line.contains("error=\"upstream failed: 上游失败：'引号' 第二行   [31m"),
        "{line}"
    );
    assert!(!line.contains('\u{1b}'), "ESC 控制字符必须被替换：{line:?}");
    assert!(line.ends_with("…\""), "超长错误应截断并加省略号：{line}");
    let detail = line.split("error=\"").nth(1).expect("带 error= 字段");
    assert!(
        detail.chars().count() <= 203,
        "错误原因过长：{}",
        detail.chars().count()
    );
}

#[test]
fn access_log_omits_error_detail_on_success() {
    let lines = capture_access_lines(async {
        let app = build_router(state_with(4096, |_| Ok(ok_text("你好"))));
        let resp = send(app, mp_request("bnd", &[("file", Some("a.wav"), b"RIFF")])).await;
        assert_eq!(resp.status(), StatusCode::OK);
    });
    let line = lines
        .iter()
        .find(|l| l.contains("POST /v1/audio/transcriptions"))
        .unwrap_or_else(|| panic!("没有访问日志行：{lines:?}"));
    assert!(line.ends_with("text_len=2"), "{line}");
    assert!(!line.contains("error="), "{line}");
}
