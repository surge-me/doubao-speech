//! doubao-ctl：doubao-speech 控制台库（CLI 与 doubao-speech-ui 共用）。
//!
//! 退出码约定：0 成功；1 检查/操作失败；2 用法或配置错误。

pub(crate) mod clipboard;
pub mod commands;
pub mod service;
pub(crate) mod spawn;

use std::path::PathBuf;

use clap::{Parser, Subcommand};

/// 控制台错误。
#[derive(Debug, thiserror::Error)]
pub enum CtlError {
    #[error("配置错误：{0}")]
    Config(String),
    #[error("{0}")]
    Other(String),
    #[error(transparent)]
    Core(#[from] doubao_core::CoreError),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

impl CtlError {
    /// 配置类错误。
    pub fn config(msg: impl Into<String>) -> Self {
        CtlError::Config(msg.into())
    }

    /// 进程退出码：配置/用法错误 2，其余失败 1。
    pub fn exit_code(&self) -> u8 {
        match self {
            CtlError::Config(_) => 2,
            _ => 1,
        }
    }
}

/// 控制台结果别名。
pub type CtlResult<T> = std::result::Result<T, CtlError>;

#[derive(Debug, Parser)]
#[command(
    name = "doubao-speech",
    version,
    about = "doubao-speech 控制台：本地语音识别桥服务生命周期与配置",
    propagate_version = true
)]
pub struct Cli {
    /// 配置文件路径（缺省按 BridgeConfig::discover 查找）
    #[arg(long, global = true, value_name = "PATH")]
    pub config: Option<PathBuf>,
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, PartialEq, Eq, Subcommand)]
pub enum Command {
    /// 显示配置、服务与设备号概览
    Status,
    /// 运行环境体检（有 FAIL 时退出码 1）
    Doctor,
    /// 后台启动桥服务并等待 /health
    Start {
        /// 临时覆盖监听端口
        #[arg(long)]
        port: Option<u16>,
    },
    /// 停止桥服务
    Stop,
    /// 重启桥服务
    Restart {
        /// 临时覆盖监听端口
        #[arg(long)]
        port: Option<u16>,
    },
    /// 前台运行桥服务（调试用）
    Serve {
        /// 临时覆盖监听端口
        #[arg(long)]
        port: Option<u16>,
    },
    /// 查看服务日志末尾
    Logs {
        /// 显示最后 N 行
        #[arg(short = 'n', long = "lines", default_value_t = 40)]
        n: usize,
    },
    /// 用本地音频文件（wav / webm / mp4 / m4a）直接调一次识别（不经过桥服务）
    Test {
        /// 音频文件路径
        audio: PathBuf,
        /// 输出 JSON
        #[arg(long)]
        json: bool,
    },
    /// 查看或修改配置
    Config {
        #[command(subcommand)]
        cmd: ConfigCmd,
    },
    /// 打印 OpenAI 风格接口地址（`http://host:port/v1`，给支持自定义 base_url 的客户端复制）
    Url {
        /// 同时写入系统剪贴板（Windows）
        #[arg(long)]
        copy: bool,
    },
}

#[derive(Debug, PartialEq, Eq, Subcommand)]
pub enum ConfigCmd {
    /// 打印当前配置（TOML）
    Show,
    /// 打印配置文件路径
    Path,
    /// 修改配置项（key 为 TOML 字段名）
    Set { key: String, value: String },
    /// 记住配置文件路径（写入 %APPDATA%\doubao-speech\config-path.txt，供任意目录/双击启动使用）
    Use {
        /// 配置文件路径
        path: PathBuf,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn parses_status_and_global_config() {
        let cli = Cli::try_parse_from(["doubao-speech", "status"]).expect("解析 status");
        assert!(cli.config.is_none());
        assert_eq!(cli.command, Command::Status);

        let cli = Cli::try_parse_from([
            "doubao-speech",
            "--config",
            "config/doubao-speech.toml",
            "url",
        ])
        .expect("解析 url");
        assert_eq!(
            cli.config.as_deref(),
            Some(Path::new("config/doubao-speech.toml"))
        );
        assert_eq!(cli.command, Command::Url { copy: false });
        let cli = Cli::try_parse_from(["doubao-speech", "url", "--copy"]).expect("解析 url --copy");
        assert_eq!(cli.command, Command::Url { copy: true });

        let cli = Cli::try_parse_from(["doubao-speech", "status", "--config", "a.toml"])
            .expect("全局参数后置");
        assert_eq!(cli.config.as_deref(), Some(Path::new("a.toml")));
        assert_eq!(cli.command, Command::Status);
    }

    #[test]
    fn parses_doctor_and_lifecycle_commands() {
        assert_eq!(
            Cli::try_parse_from(["doubao-speech", "doctor"])
                .expect("解析 doctor")
                .command,
            Command::Doctor
        );
        assert_eq!(
            Cli::try_parse_from(["doubao-speech", "stop"])
                .expect("解析 stop")
                .command,
            Command::Stop
        );
        assert_eq!(
            Cli::try_parse_from(["doubao-speech", "start"])
                .expect("解析 start")
                .command,
            Command::Start { port: None }
        );
        assert_eq!(
            Cli::try_parse_from(["doubao-speech", "start", "--port", "19000"])
                .expect("解析 start --port")
                .command,
            Command::Start { port: Some(19000) }
        );
        assert_eq!(
            Cli::try_parse_from(["doubao-speech", "restart", "--port", "19001"])
                .expect("解析 restart --port")
                .command,
            Command::Restart { port: Some(19001) }
        );
        assert_eq!(
            Cli::try_parse_from(["doubao-speech", "serve", "--port", "19002"])
                .expect("解析 serve --port")
                .command,
            Command::Serve { port: Some(19002) }
        );
    }

    #[test]
    fn parses_logs_lines() {
        assert_eq!(
            Cli::try_parse_from(["doubao-speech", "logs"])
                .expect("解析 logs")
                .command,
            Command::Logs { n: 40 }
        );
        assert_eq!(
            Cli::try_parse_from(["doubao-speech", "logs", "-n", "5"])
                .expect("解析 logs -n")
                .command,
            Command::Logs { n: 5 }
        );
        assert_eq!(
            Cli::try_parse_from(["doubao-speech", "logs", "--lines", "7"])
                .expect("解析 logs --lines")
                .command,
            Command::Logs { n: 7 }
        );
    }

    #[test]
    fn parses_test_command() {
        assert_eq!(
            Cli::try_parse_from(["doubao-speech", "test", "sample.wav"])
                .expect("解析 test")
                .command,
            Command::Test {
                audio: PathBuf::from("sample.wav"),
                json: false
            }
        );
        assert_eq!(
            Cli::try_parse_from(["doubao-speech", "test", "sample.wav", "--json"])
                .expect("解析 test --json")
                .command,
            Command::Test {
                audio: PathBuf::from("sample.wav"),
                json: true
            }
        );
    }

    #[test]
    fn parses_config_subcommands() {
        assert_eq!(
            Cli::try_parse_from(["doubao-speech", "config", "show"])
                .expect("解析 config show")
                .command,
            Command::Config {
                cmd: ConfigCmd::Show
            }
        );
        assert_eq!(
            Cli::try_parse_from(["doubao-speech", "config", "path"])
                .expect("解析 config path")
                .command,
            Command::Config {
                cmd: ConfigCmd::Path
            }
        );
        assert_eq!(
            Cli::try_parse_from(["doubao-speech", "config", "set", "port", "19000"])
                .expect("解析 config set")
                .command,
            Command::Config {
                cmd: ConfigCmd::Set {
                    key: "port".to_string(),
                    value: "19000".to_string()
                }
            }
        );
        assert_eq!(
            Cli::try_parse_from([
                "doubao-speech",
                "config",
                "use",
                "config/doubao-speech.toml"
            ])
            .expect("解析 config use")
            .command,
            Command::Config {
                cmd: ConfigCmd::Use {
                    path: PathBuf::from("config/doubao-speech.toml")
                }
            }
        );
    }

    #[test]
    fn rejects_invalid_usage() {
        assert!(Cli::try_parse_from(["doubao-speech"]).is_err());
        assert!(Cli::try_parse_from(["doubao-speech", "nope"]).is_err());
        assert!(Cli::try_parse_from(["doubao-speech", "start", "--port", "abc"]).is_err());
        assert!(Cli::try_parse_from(["doubao-speech", "start", "--port", "70000"]).is_err());
        assert!(Cli::try_parse_from(["doubao-speech", "test"]).is_err());
        assert!(Cli::try_parse_from(["doubao-speech", "config"]).is_err());
        assert!(Cli::try_parse_from(["doubao-speech", "logs", "-n", "-1"]).is_err());
    }
}
