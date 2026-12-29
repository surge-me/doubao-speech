//! 命令行参数解析（`--config/--host/--port/--check/--help`）与 `--check` 摘要。

use std::path::{Path, PathBuf};

use doubao_core::config::BridgeConfig;

/// 帮助文本。
pub const USAGE: &str = "\
doubao-server — 豆包输入法语音识别的本机 OpenAI 兼容桥

用法：
  doubao-server [选项]

选项：
  --config PATH   配置文件路径（缺省按 DOUBAO_SPEECH_CONFIG、./config/doubao-speech.toml、
                  exe 同级/上级 config/、%APPDATA%\\doubao-speech\\config.toml 查找）
  --host H        覆盖监听地址（默认取配置 host）
  --port N        覆盖监听端口（默认取配置 port）
  --check         打印配置摘要后退出 0
  -h, --help      显示本帮助
";

/// 解析后的命令行参数。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cli {
    pub config: Option<PathBuf>,
    pub host: Option<String>,
    pub port: Option<u16>,
    pub check: bool,
    pub help: bool,
}

/// 解析参数列表（不含 argv[0]）。`--help` 优先于其他参数。
pub fn parse_args<I>(args: I) -> Result<Cli, String>
where
    I: IntoIterator<Item = String>,
{
    let args: Vec<String> = args.into_iter().collect();
    if args.iter().any(|a| a == "-h" || a == "--help") {
        return Ok(Cli {
            help: true,
            ..Cli::default()
        });
    }

    let mut cli = Cli::default();
    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        if let Some(value) = arg.strip_prefix("--config=") {
            if value.is_empty() {
                return Err("参数 --config 缺少值".to_string());
            }
            cli.config = Some(PathBuf::from(value));
        } else if let Some(value) = arg.strip_prefix("--host=") {
            if value.is_empty() {
                return Err("参数 --host 缺少值".to_string());
            }
            cli.host = Some(value.to_string());
        } else if let Some(value) = arg.strip_prefix("--port=") {
            cli.port = Some(parse_port(value)?);
        } else {
            match arg.as_str() {
                "--check" => cli.check = true,
                "--config" => cli.config = Some(PathBuf::from(next_value(&mut iter, "--config")?)),
                "--host" => cli.host = Some(next_value(&mut iter, "--host")?),
                "--port" => cli.port = Some(parse_port(&next_value(&mut iter, "--port")?)?),
                other => return Err(format!("未知参数：{other}")),
            }
        }
    }
    Ok(cli)
}

fn next_value<I>(iter: &mut I, flag: &str) -> Result<String, String>
where
    I: Iterator<Item = String>,
{
    match iter.next() {
        Some(v) if !v.is_empty() && !v.starts_with("--") => Ok(v),
        _ => Err(format!("参数 {flag} 缺少值")),
    }
}

fn parse_port(raw: &str) -> Result<u16, String> {
    let port: u16 = raw.trim().parse().map_err(|_| format!("无效端口：{raw}"))?;
    if port == 0 {
        return Err("端口不能为 0".to_string());
    }
    Ok(port)
}

/// `--check` 摘要（不打印设备号原文，只说明来源）。
pub fn render_summary(cfg: &BridgeConfig, config_path: &Path) -> String {
    format!(
        "配置：{}\n监听：{}\n基址：{}\n日志：{}\n超时：{} 秒\n上传上限：{} 字节\n设备号：{}\n",
        config_path.display(),
        cfg.listen_addr(),
        cfg.base_url(),
        cfg.log_path(config_path).display(),
        cfg.timeout_secs,
        cfg.max_body_bytes,
        device_source(cfg),
    )
}

fn device_source(cfg: &BridgeConfig) -> &'static str {
    use doubao_core::device::DeviceIdState;
    match doubao_core::device::inspect_device_id(cfg) {
        DeviceIdState::Config(_) => "配置（device_id 已填写）",
        DeviceIdState::LocalRandom(_) => "本地随机（%APPDATA%\\doubao-speech\\device_id.txt）",
        DeviceIdState::NotGenerated => {
            "本地随机（首次识别时生成，%APPDATA%\\doubao-speech\\device_id.txt）"
        }
        DeviceIdState::Invalid(_) => "不可用（请检查配置 device_id 或 APPDATA）",
    }
}
