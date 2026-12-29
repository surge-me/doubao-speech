//! 子命令实现与分发。

use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::process::{Command as ProcessCommand, Stdio};
use std::time::{Duration, Instant};

use doubao_core::CoreError;
use doubao_core::config::BridgeConfig;
use doubao_core::device::{
    DeviceIdState, inspect_device_id, local_device_id_path, peek_local_device_id,
};

use crate::clipboard::copy_to_clipboard;
use crate::service::{
    run_transcribe, server_binary, service_status, start_service, stop_service, tail_log,
};
use crate::{Cli, Command, ConfigCmd, CtlError, CtlResult};

/// 执行子命令，返回进程退出码。
pub fn run(cli: Cli) -> CtlResult<u8> {
    let Cli { config, command } = cli;
    let explicit = config.as_deref();
    match command {
        Command::Status => {
            let (path, cfg) = load_config(explicit)?;
            cmd_status(&path, &cfg)
        }
        Command::Doctor => cmd_doctor(explicit),
        Command::Start { port } => cmd_start(explicit, port),
        Command::Stop => {
            let (path, cfg) = load_config(explicit)?;
            cmd_stop(&path, &cfg)
        }
        Command::Restart { port } => cmd_restart(explicit, port),
        Command::Serve { port } => cmd_serve(explicit, port),
        Command::Logs { n } => {
            let (path, cfg) = load_config(explicit)?;
            cmd_logs(&path, &cfg, n)
        }
        Command::Test { audio, json } => {
            let (_path, cfg) = load_config(explicit)?;
            cmd_test(&cfg, &audio, json)
        }
        Command::Config { cmd } => cmd_config(explicit, cmd),
        Command::Url { copy } => {
            let (_path, cfg) = load_config(explicit)?;
            cmd_url(&cfg, copy)
        }
    }
}

fn load_config(explicit: Option<&Path>) -> CtlResult<(PathBuf, BridgeConfig)> {
    BridgeConfig::discover(explicit).map_err(map_core_error)
}

fn map_core_error(err: CoreError) -> CtlError {
    match err {
        CoreError::Config(msg) => CtlError::config(msg),
        other => CtlError::Core(other),
    }
}

fn apply_port_override(cfg: &mut BridgeConfig, port: Option<u16>) -> CtlResult<()> {
    if let Some(port) = port {
        cfg.port = port;
        cfg.validate().map_err(map_core_error)?;
    }
    Ok(())
}

fn pid_text(pid: Option<u32>) -> String {
    pid.map(|p| p.to_string())
        .unwrap_or_else(|| "-".to_string())
}

// ---------------------------------------------------------------------------
// status / url
// ---------------------------------------------------------------------------

fn cmd_status(config_path: &Path, cfg: &BridgeConfig) -> CtlResult<u8> {
    let status = service_status(config_path, cfg);
    let state = if status.health || status.running {
        "running"
    } else {
        "stopped"
    };
    let health = if status.health { "ok" } else { "down" };
    println!("config: {}", config_path.display());
    println!(
        "base_url: {}",
        doubao_core::api::openai_base_url(&status.base_url)
    );
    println!(
        "api_key: {}（任意值均可，可留空）",
        doubao_core::api::PLACEHOLDER_API_KEY
    );
    println!("model: {}", doubao_core::api::MODEL_ID);
    println!(
        "service: {state}（pid {}，health {health}，port {}）",
        pid_text(status.pid),
        status.port
    );
    println!(
        "pid_file: {}",
        crate::service::pid_file(config_path).display()
    );
    println!("log: {}", cfg.log_path(config_path).display());
    match inspect_device_id(cfg) {
        DeviceIdState::Config(id) => println!("device_id: {id}（来源：配置 device_id）"),
        DeviceIdState::LocalRandom(id) => println!("device_id: {id}（来源：本地随机）"),
        DeviceIdState::NotGenerated => {
            println!("device_id: （未生成，首次识别时随机生成）（来源：本地随机）")
        }
        DeviceIdState::Invalid(err) => println!("device_id: （不可用）（{err}）"),
    }
    if let Some(path) = local_device_id_path() {
        let state = match peek_local_device_id() {
            None => "未生成（首次识别时随机生成）",
            Some(Ok(_)) => "存在",
            Some(Err(_)) => "存在但内容非法",
        };
        println!("local_device_id: {}（{state}）", path.display());
    }
    Ok(0)
}

fn cmd_url(cfg: &BridgeConfig, copy: bool) -> CtlResult<u8> {
    let url = doubao_core::api::openai_base_url(&cfg.base_url());
    if copy {
        copy_to_clipboard(&url)?;
        println!("已复制接口地址到剪贴板：{url}");
        println!(
            "API Key：{}（任意值均可，可留空）；模型：{}",
            doubao_core::api::PLACEHOLDER_API_KEY,
            doubao_core::api::MODEL_ID
        );
    } else {
        println!("{url}");
    }
    Ok(0)
}

// ---------------------------------------------------------------------------
// doctor
// ---------------------------------------------------------------------------

struct CheckReport {
    failed: usize,
}

impl CheckReport {
    fn check(&mut self, ok: bool, name: &str, detail: impl AsRef<str>) {
        let detail = detail.as_ref();
        if ok {
            println!("[OK]   {name}: {detail}");
        } else {
            println!("[FAIL] {name}: {detail}");
            self.failed += 1;
        }
    }
}

fn cmd_doctor(explicit: Option<&Path>) -> CtlResult<u8> {
    let mut report = CheckReport { failed: 0 };
    let resolved = match BridgeConfig::discover(explicit) {
        Ok((path, cfg)) => {
            report.check(
                true,
                "配置合法",
                format!("{}（host {}，port {}）", path.display(), cfg.host, cfg.port),
            );
            Some((path, cfg))
        }
        Err(e) => {
            report.check(false, "配置合法", e.to_string());
            None
        }
    };

    if let Some((_, cfg)) = &resolved {
        match inspect_device_id(cfg) {
            DeviceIdState::Config(id) => {
                report.check(true, "设备号可得", format!("配置 device_id={id}"))
            }
            DeviceIdState::LocalRandom(id) => {
                report.check(true, "设备号可得", format!("本地随机 device_id={id}"))
            }
            DeviceIdState::NotGenerated => {
                report.check(true, "设备号可得", "本地随机（首次识别时生成）")
            }
            DeviceIdState::Invalid(err) => report.check(false, "设备号可得", err),
        }
    }
    if let Some(path) = local_device_id_path() {
        let (ok, state) = match peek_local_device_id() {
            None => (true, "未生成（首次识别时随机生成）"),
            Some(Ok(_)) => (true, "存在（合法）"),
            Some(Err(_)) => (false, "存在但内容非法（请删除该文件以重新生成）"),
        };
        report.check(
            ok,
            "本地设备号文件",
            format!("{}（{state}）", path.display()),
        );
    }

    let exe = server_binary();
    if exe.is_file() {
        report.check(true, "doubao-server 可执行存在", exe.display().to_string());
    } else {
        report.check(
            false,
            "doubao-server 可执行存在",
            format!("{} 不存在（先 cargo build --workspace）", exe.display()),
        );
    }

    if let Some((config_path, cfg)) = &resolved {
        let status = service_status(config_path, cfg);
        if status.health {
            report.check(
                true,
                "服务健康",
                format!("GET {}/health 200", status.base_url),
            );
        } else {
            report.check(
                false,
                "服务健康",
                format!("{} 不可达（pid {}）", status.base_url, pid_text(status.pid)),
            );
        }
        match probe_tcp(
            "frontier-audio-ime-ws.doubao.com:443",
            Duration::from_secs(5),
        ) {
            Ok(peer) => report.check(
                true,
                "上游连通",
                format!("frontier-audio-ime-ws.doubao.com:443（{peer}）"),
            ),
            Err(err) => report.check(
                false,
                "上游连通",
                format!("frontier-audio-ime-ws.doubao.com:443：{err}"),
            ),
        }
    }

    let silence = [0.0_f32; 320];
    match doubao_core::audio::encode_opus_20ms(&silence) {
        Ok(packets) if !packets.is_empty() && packets.iter().all(|p| !p.is_empty()) => report
            .check(
                true,
                "Opus 编码自检",
                format!(
                    "静音 20 ms → {} 包（首包 {} 字节）",
                    packets.len(),
                    packets[0].len()
                ),
            ),
        Ok(packets) => report.check(
            false,
            "Opus 编码自检",
            format!("输出包异常：{} 包", packets.len()),
        ),
        Err(err) => report.check(false, "Opus 编码自检", err.to_string()),
    }

    println!();
    if report.failed == 0 {
        println!("体检通过：全部 OK");
        Ok(0)
    } else {
        println!("体检失败：{} 项 FAIL", report.failed);
        Ok(1)
    }
}

fn probe_tcp(host_port: &str, timeout: Duration) -> Result<String, String> {
    let addrs = host_port
        .to_socket_addrs()
        .map_err(|e| format!("解析地址失败：{e}"))?;
    let deadline = Instant::now() + timeout;
    let mut last_err = "没有可用地址".to_string();
    for addr in addrs {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            last_err = "连接超时".to_string();
            break;
        }
        match TcpStream::connect_timeout(&addr, remaining) {
            Ok(stream) => {
                let peer = stream
                    .peer_addr()
                    .map(|a| a.to_string())
                    .unwrap_or_else(|_| addr.to_string());
                return Ok(peer);
            }
            Err(err) => last_err = err.to_string(),
        }
    }
    Err(last_err)
}

// ---------------------------------------------------------------------------
// start / stop / restart / serve
// ---------------------------------------------------------------------------

fn cmd_start(explicit: Option<&Path>, port: Option<u16>) -> CtlResult<u8> {
    let (config_path, mut cfg) = load_config(explicit)?;
    apply_port_override(&mut cfg, port)?;
    let before = service_status(&config_path, &cfg);
    if before.health {
        println!(
            "服务已在运行：pid {}，接入地址 {}",
            pid_text(before.pid),
            doubao_core::api::openai_base_url(&before.base_url)
        );
        return Ok(0);
    }
    let status = start_service(&config_path, &cfg)?;
    println!(
        "服务已启动：pid {}，接入地址 {}（health ok；api_key 任意，model {}）",
        pid_text(status.pid),
        doubao_core::api::openai_base_url(&status.base_url),
        doubao_core::api::MODEL_ID
    );
    Ok(0)
}

fn cmd_stop(config_path: &Path, cfg: &BridgeConfig) -> CtlResult<u8> {
    let stopped = stop_service(config_path, cfg)?;
    if stopped {
        println!("服务已停止");
    } else {
        println!("服务未在运行");
    }
    Ok(0)
}

fn cmd_restart(explicit: Option<&Path>, port: Option<u16>) -> CtlResult<u8> {
    let (config_path, mut cfg) = load_config(explicit)?;
    apply_port_override(&mut cfg, port)?;
    let status = crate::service::restart_service(&config_path, &cfg)?;
    println!(
        "服务已重启：pid {}，接入地址 {}（health ok；api_key 任意，model {}）",
        pid_text(status.pid),
        doubao_core::api::openai_base_url(&status.base_url),
        doubao_core::api::MODEL_ID
    );
    Ok(0)
}

fn cmd_serve(explicit: Option<&Path>, port: Option<u16>) -> CtlResult<u8> {
    let (config_path, mut cfg) = load_config(explicit)?;
    apply_port_override(&mut cfg, port)?;
    let exe = server_binary();
    if !exe.is_file() {
        return Err(CtlError::Other(format!(
            "找不到 doubao-server 可执行文件：{}（先 cargo build --workspace）",
            exe.display()
        )));
    }
    let abs_config = absolutize(&config_path);
    let status = ProcessCommand::new(&exe)
        .arg("--config")
        .arg(&abs_config)
        .arg("--host")
        .arg(&cfg.host)
        .arg("--port")
        .arg(cfg.port.to_string())
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status()
        .map_err(|e| CtlError::Other(format!("启动 {} 失败：{e}", exe.display())))?;
    if status.success() {
        Ok(0)
    } else {
        Err(CtlError::Other(format!("doubao-server 异常退出：{status}")))
    }
}

// ---------------------------------------------------------------------------
// logs / test
// ---------------------------------------------------------------------------

fn cmd_logs(config_path: &Path, cfg: &BridgeConfig, n: usize) -> CtlResult<u8> {
    let lines = tail_log(cfg, config_path, n);
    if lines.is_empty() {
        println!(
            "（日志为空或不存在：{}）",
            cfg.log_path(config_path).display()
        );
    } else {
        for line in lines {
            println!("{line}");
        }
    }
    Ok(0)
}

fn cmd_test(cfg: &BridgeConfig, audio: &Path, json: bool) -> CtlResult<u8> {
    if !audio.is_file() {
        return Err(CtlError::Other(format!(
            "音频文件不存在：{}",
            audio.display()
        )));
    }
    let started = Instant::now();
    let result = run_transcribe(cfg, audio)?;
    let wall_ms = started.elapsed().as_millis() as u64;
    if json {
        let value = serde_json::json!({
            "text": &result.text,
            "final_result": result.final_result,
            "interim": &result.interim,
            "modify_pairs": &result.modify_pairs,
            "events": &result.events,
            "acks": result.acks,
            "duration_ms": result.duration_ms,
            "elapsed_ms": result.elapsed_ms,
            "wall_ms": wall_ms,
        });
        let text = serde_json::to_string_pretty(&value)
            .map_err(|e| CtlError::Other(format!("序列化 JSON 失败：{e}")))?;
        println!("{text}");
    } else {
        println!("text: {}", result.text);
        println!("final_result: {}", result.final_result);
        if !result.interim.is_empty() && result.interim != result.text {
            println!("interim: {}", result.interim);
        }
        if !result.events.is_empty() {
            println!("events: {}", result.events.join(", "));
        }
        println!("acks: {}", result.acks);
        println!("duration_ms: {}", result.duration_ms);
        println!("elapsed_ms: {}", result.elapsed_ms);
        if !result.modify_pairs.is_empty() {
            println!("modify_pairs:");
            for pair in &result.modify_pairs {
                let from = if pair.dst.is_empty() {
                    &pair.ori_dst
                } else {
                    &pair.dst
                };
                let to = if pair.src.is_empty() {
                    &pair.ori_src
                } else {
                    &pair.src
                };
                println!("  {from} -> {to}（{}）", pair.kinds.join(","));
            }
        }
    }
    Ok(if result.final_result { 0 } else { 1 })
}

// ---------------------------------------------------------------------------
// config
// ---------------------------------------------------------------------------

fn cmd_config(explicit: Option<&Path>, cmd: ConfigCmd) -> CtlResult<u8> {
    match cmd {
        ConfigCmd::Show => {
            let (_path, cfg) = load_config(explicit)?;
            let text = toml::to_string_pretty(&cfg)
                .map_err(|e| CtlError::Other(format!("序列化配置失败：{e}")))?;
            print!("{text}");
            Ok(0)
        }
        ConfigCmd::Path => {
            let (path, _cfg) = load_config(explicit)?;
            println!("{}", path.display());
            Ok(0)
        }
        ConfigCmd::Set { key, value } => cmd_config_set(explicit, &key, &value),
        ConfigCmd::Use { path } => cmd_config_use(&path),
    }
}

/// `config use <path>`：校验配置后把路径写入 `%APPDATA%\doubao-speech\config-path.txt`。
fn cmd_config_use(path: &Path) -> CtlResult<u8> {
    let abs = absolutize(path);
    let _cfg = BridgeConfig::load(&abs).map_err(map_core_error)?;
    let pointer = doubao_core::config::config_pointer_path()
        .ok_or_else(|| CtlError::config("未设置 APPDATA 环境变量，无法写入配置指针"))?;
    let written = doubao_core::config::write_pointer(&pointer, &abs).map_err(map_core_error)?;
    println!(
        "已记住配置路径：{}（写入 {}）",
        written.display(),
        pointer.display()
    );
    Ok(0)
}

fn cmd_config_set(explicit: Option<&Path>, key: &str, value: &str) -> CtlResult<u8> {
    let (config_path, mut cfg) = match explicit {
        Some(path) => {
            let cfg = BridgeConfig::load_or_default(path).map_err(map_core_error)?;
            (path.to_path_buf(), cfg)
        }
        None => load_config(None)?,
    };
    set_config_field(&mut cfg, key, value).map_err(CtlError::config)?;
    cfg.validate().map_err(map_core_error)?;
    let backup = if config_path.is_file() {
        Some(backup_config_file(&config_path)?)
    } else {
        None
    };
    cfg.save(&config_path).map_err(map_core_error)?;
    match backup {
        Some(backup) => println!(
            "已更新 {key} = {value}（配置：{}，备份：{}）",
            config_path.display(),
            backup.display()
        ),
        None => println!("已更新 {key} = {value}（配置：{}）", config_path.display()),
    }
    Ok(0)
}

/// 按字段类型解析并设置单个配置项（纯函数，不读写文件）。
pub fn set_config_field(cfg: &mut BridgeConfig, key: &str, value: &str) -> Result<(), String> {
    let value = value.trim();
    match key {
        "host" => cfg.host = value.to_string(),
        "port" => cfg.port = parse_field::<u16>("port", value)?,
        "app_name" => cfg.app_name = value.to_string(),
        "timeout_secs" => cfg.timeout_secs = parse_field::<u64>("timeout_secs", value)?,
        "upload_speed" => cfg.upload_speed = parse_float_field("upload_speed", value)?,
        "max_body_bytes" => cfg.max_body_bytes = parse_field::<usize>("max_body_bytes", value)?,
        "device_id" => cfg.device_id = value.to_string(),
        "device_brand" => cfg.device_brand = value.to_string(),
        "device_model" => cfg.device_model = value.to_string(),
        "os_version" => cfg.os_version = value.to_string(),
        "region" => cfg.region = value.to_string(),
        "screen_width" => cfg.screen_width = parse_field::<u32>("screen_width", value)?,
        "screen_height" => cfg.screen_height = parse_field::<u32>("screen_height", value)?,
        "log_file" => cfg.log_file = value.to_string(),
        other => {
            return Err(format!(
                "未知配置项：{other}（可用：host, port, app_name, timeout_secs, upload_speed, max_body_bytes, device_id, device_brand, device_model, os_version, region, screen_width, screen_height, log_file）"
            ));
        }
    }
    Ok(())
}

fn parse_field<T>(name: &str, value: &str) -> Result<T, String>
where
    T: std::str::FromStr,
{
    value
        .parse::<T>()
        .map_err(|_| format!("配置项 {name} 的值非法：{value:?}（需要整数）"))
}

fn parse_float_field(name: &str, value: &str) -> Result<f64, String> {
    match value.parse::<f64>() {
        Ok(v) if v.is_finite() => Ok(v),
        _ => Err(format!("配置项 {name} 的值非法：{value:?}（需要有限数字）")),
    }
}

/// 写配置前的备份：复制到 `<path>.bak-<YYYYMMDD-HHMMSS>`，返回备份路径。
pub fn backup_config_file(path: &Path) -> CtlResult<PathBuf> {
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let mut backup_name = path.as_os_str().to_os_string();
    backup_name.push(format!(".bak-{stamp}"));
    let backup = PathBuf::from(backup_name);
    std::fs::copy(path, &backup).map_err(|e| {
        CtlError::Other(format!(
            "备份配置失败 {} -> {}：{e}",
            path.display(),
            backup.display()
        ))
    })?;
    Ok(backup)
}

fn absolutize(path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique_temp_dir(tag: &str) -> PathBuf {
        let mut dir = std::env::temp_dir();
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        dir.push(format!(
            "doubao-ctl-cmd-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("创建临时目录");
        dir
    }

    #[test]
    fn set_config_field_parses_strings_and_integers() {
        let mut cfg = BridgeConfig::default();
        set_config_field(&mut cfg, "host", "127.0.0.2").expect("host");
        set_config_field(&mut cfg, "port", "19000").expect("port");
        set_config_field(&mut cfg, "app_name", "my app").expect("app_name");
        set_config_field(&mut cfg, "timeout_secs", "35").expect("timeout_secs");
        set_config_field(&mut cfg, "upload_speed", "8").expect("upload_speed");
        set_config_field(&mut cfg, "max_body_bytes", "1048576").expect("max_body_bytes");
        set_config_field(&mut cfg, "device_id", "12345").expect("device_id");
        set_config_field(&mut cfg, "device_brand", "LENOVO").expect("device_brand");
        set_config_field(&mut cfg, "device_model", "ThinkPad").expect("device_model");
        set_config_field(&mut cfg, "os_version", "10.0.26200").expect("os_version");
        set_config_field(&mut cfg, "region", "CN").expect("region");
        set_config_field(&mut cfg, "screen_width", "2560").expect("screen_width");
        set_config_field(&mut cfg, "screen_height", "1440").expect("screen_height");
        set_config_field(&mut cfg, "log_file", "../logs/x.log").expect("log_file");

        assert_eq!(cfg.host, "127.0.0.2");
        assert_eq!(cfg.port, 19000);
        assert_eq!(cfg.app_name, "my app");
        assert_eq!(cfg.timeout_secs, 35);
        assert_eq!(cfg.upload_speed, 8.0);
        assert_eq!(cfg.max_body_bytes, 1_048_576);
        assert_eq!(cfg.device_id, "12345");
        assert_eq!(cfg.device_brand, "LENOVO");
        assert_eq!(cfg.device_model, "ThinkPad");
        assert_eq!(cfg.os_version, "10.0.26200");
        assert_eq!(cfg.region, "CN");
        assert_eq!(cfg.screen_width, 2560);
        assert_eq!(cfg.screen_height, 1440);
        assert_eq!(cfg.log_file, "../logs/x.log");
        cfg.validate().expect("配置应合法");
    }

    #[test]
    fn set_config_field_trims_whitespace() {
        let mut cfg = BridgeConfig::default();
        set_config_field(&mut cfg, "host", "  127.0.0.9  ").expect("host");
        set_config_field(&mut cfg, "port", " 19001 ").expect("port");
        set_config_field(&mut cfg, "device_id", "\t123\n").expect("device_id");
        assert_eq!(cfg.host, "127.0.0.9");
        assert_eq!(cfg.port, 19001);
        assert_eq!(cfg.device_id, "123");
    }

    #[test]
    fn set_config_field_rejects_bad_values_without_mutation() {
        let mut cfg = BridgeConfig::default();
        let original = cfg.clone();
        assert!(set_config_field(&mut cfg, "port", "abc").is_err());
        assert!(set_config_field(&mut cfg, "port", "70000").is_err());
        assert!(set_config_field(&mut cfg, "port", "-1").is_err());
        assert!(set_config_field(&mut cfg, "timeout_secs", "-1").is_err());
        assert!(set_config_field(&mut cfg, "upload_speed", "abc").is_err());
        assert!(set_config_field(&mut cfg, "upload_speed", "NaN").is_err());
        assert!(set_config_field(&mut cfg, "max_body_bytes", "1.5").is_err());
        assert!(set_config_field(&mut cfg, "screen_width", "").is_err());
        assert!(set_config_field(&mut cfg, "screen_height", "99999999999999999999").is_err());
        assert!(set_config_field(&mut cfg, "nope", "1").is_err());
        assert_eq!(cfg, original);

        // 0 能解析但 validate 拒绝
        set_config_field(&mut cfg, "port", "0").expect("0 可解析");
        assert!(cfg.validate().is_err());
        cfg.port = 18765;
        set_config_field(&mut cfg, "upload_speed", "0").expect("0 可解析");
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn config_set_creates_updates_and_backs_up() {
        let dir = unique_temp_dir("config-set");
        let path = dir.join("config.toml");

        assert_eq!(
            cmd_config_set(Some(&path), "port", "19001").expect("首次写入"),
            0
        );
        assert!(path.is_file());
        let cfg = BridgeConfig::load(&path).expect("读取配置");
        assert_eq!(cfg.port, 19001);

        assert_eq!(
            cmd_config_set(Some(&path), "timeout_secs", "30").expect("二次写入"),
            0
        );
        let cfg = BridgeConfig::load(&path).expect("再次读取");
        assert_eq!(cfg.port, 19001);
        assert_eq!(cfg.timeout_secs, 30);

        let backups: Vec<PathBuf> = std::fs::read_dir(&dir)
            .expect("列目录")
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.path())
            .filter(|p| {
                p.file_name()
                    .map(|n| n.to_string_lossy().contains(".bak-"))
                    .unwrap_or(false)
            })
            .collect();
        assert_eq!(backups.len(), 1, "第二次写入前应生成一份备份");
        let backup_text = std::fs::read_to_string(&backups[0]).expect("读备份");
        let backup_cfg: BridgeConfig = toml::from_str(&backup_text).expect("备份是合法 TOML");
        assert_eq!(backup_cfg.port, 19001);
        assert_eq!(
            backup_cfg.timeout_secs,
            BridgeConfig::default().timeout_secs
        );

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn config_set_invalid_input_fails_with_exit_code_2_and_no_write() {
        let dir = unique_temp_dir("config-invalid");
        let path = dir.join("config.toml");

        let err = cmd_config_set(Some(&path), "port", "0").expect_err("port 0 应失败");
        assert_eq!(err.exit_code(), 2);
        assert!(!path.exists());

        let err = cmd_config_set(Some(&path), "unknown_key", "1").expect_err("未知键应失败");
        assert_eq!(err.exit_code(), 2);
        assert!(!path.exists());

        let err = cmd_config_set(Some(&path), "port", "abc").expect_err("非整数应失败");
        assert_eq!(err.exit_code(), 2);
        assert!(!path.exists());

        let err = cmd_config_set(Some(&path), "upload_speed", "101").expect_err("越界倍率应失败");
        assert_eq!(err.exit_code(), 2);
        assert!(!path.exists());

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn backup_config_file_uses_timestamp_suffix() {
        let dir = unique_temp_dir("backup");
        let path = dir.join("doubao-speech.toml");
        std::fs::write(&path, "port = 18765\n").expect("写原文件");

        let backup = backup_config_file(&path).expect("备份");
        let name = backup
            .file_name()
            .expect("备份文件名")
            .to_string_lossy()
            .to_string();
        assert!(name.starts_with("doubao-speech.toml.bak-"), "实际：{name}");
        let suffix = name.strip_prefix("doubao-speech.toml.bak-").expect("后缀");
        assert_eq!(suffix.len(), 15, "YYYYMMDD-HHMMSS 应为 15 字符");
        assert_eq!(suffix.as_bytes()[8], b'-');
        assert!(suffix[..8].bytes().all(|b| b.is_ascii_digit()));
        assert!(suffix[9..].bytes().all(|b| b.is_ascii_digit()));
        assert_eq!(
            std::fs::read_to_string(&backup).expect("读备份"),
            "port = 18765\n"
        );

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn load_config_missing_explicit_is_config_error() {
        let dir = unique_temp_dir("missing");
        let path = dir.join("missing.toml");
        let err = load_config(Some(&path)).expect_err("不存在的配置应失败");
        assert_eq!(err.exit_code(), 2);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn apply_port_override_sets_and_validates() {
        let mut cfg = BridgeConfig::default();
        apply_port_override(&mut cfg, Some(19002)).expect("覆盖端口");
        assert_eq!(cfg.port, 19002);
        let err = apply_port_override(&mut cfg, Some(0)).expect_err("port 0 应失败");
        assert_eq!(err.exit_code(), 2);
        assert_eq!(cfg.port, 0);
        apply_port_override(&mut cfg, None).expect("None 不改动");
        assert_eq!(cfg.port, 0);
    }
}
