//! OpenAI 兼容接入信息（给客户端复制用）：接口地址、占位 API Key、模型名。
//!
//! - 接口地址是 OpenAI 风格的 `{base}/v1`（客户端再拼 `/audio/transcriptions` 等端点）；
//! - 服务端不校验 API Key（Authorization 头可有可无、任意值均可），[`PLACEHOLDER_API_KEY`] 只给要求必填的客户端用。

/// 模型 id（`/v1/models` 返回的唯一模型）。
pub const MODEL_ID: &str = "doubao-ime-asr";
/// 占位 API Key（服务端不校验；客户端要求必填时填它，也可留空）。
pub const PLACEHOLDER_API_KEY: &str = "sk-doubao-speech";

/// OpenAI 风格接口地址：`{base}/v1`（去掉 base 末尾多余的 `/`）。
pub fn openai_base_url(base_url: &str) -> String {
    format!("{}/v1", base_url.trim().trim_end_matches('/'))
}

/// 「复制全部」文本：`base_url` / `api_key` / `model` 三行，粘贴到配置或聊天里都能直接读。
pub fn access_snippet(base_url: &str) -> String {
    format!(
        "base_url: {}\napi_key: {}\nmodel: {}",
        openai_base_url(base_url),
        PLACEHOLDER_API_KEY,
        MODEL_ID
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn openai_base_url_appends_v1_once() {
        assert_eq!(
            openai_base_url("http://127.0.0.1:18765"),
            "http://127.0.0.1:18765/v1"
        );
        assert_eq!(
            openai_base_url("http://127.0.0.1:18765/"),
            "http://127.0.0.1:18765/v1"
        );
        assert_eq!(
            openai_base_url("  http://127.0.0.1:18765  "),
            "http://127.0.0.1:18765/v1"
        );
    }

    #[test]
    fn access_snippet_lists_base_url_key_and_model() {
        let text = access_snippet("http://127.0.0.1:18765");
        assert_eq!(
            text,
            "base_url: http://127.0.0.1:18765/v1\napi_key: sk-doubao-speech\nmodel: doubao-ime-asr"
        );
    }
}
