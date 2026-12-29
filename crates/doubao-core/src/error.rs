//! 核心库错误类型。

/// doubao-core 统一错误。
#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    #[error("配置错误：{0}")]
    Config(String),
    #[error("设备号缺失：{0}")]
    Device(String),
    #[error("音频错误：{0}")]
    Audio(String),
    #[error("协议错误：{0}")]
    Protocol(String),
    #[error("网络错误：{0}")]
    Network(String),
    #[error("超时：{0}")]
    Timeout(String),
    #[error("IO 错误：{0}")]
    Io(#[from] std::io::Error),
}

/// 核心库结果别名。
pub type Result<T> = std::result::Result<T, CoreError>;
