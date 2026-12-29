//! 设备信息与握手参数构造。
//!
//! - `device_id`：配置 `device_id` 非空时用它（须为非零整数）；留空时在 `%APPDATA%\doubao-speech\device_id.txt`
//!   随机生成 16 位数字并保存复用（不复用豆包输入法的设备号，避免开源后共用一个设备身份）；
//! - 设备信息（brand/model/os_version/region/screen_*）：服务端不校验（实测乱填也可识别），
//!   有系统值用系统值，否则用配置/默认值；
//! - [`build_url`] 按 16 键字典序拼 query（静 §8.2）；[`build_headers`] 生成握手自定义头（动 §2.2）。

use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::config::BridgeConfig;
use crate::error::{CoreError, Result};
use crate::proto::{AID, APP_VERSION, WS_URL};
use crate::ws;

/// 默认 BIOS 厂商/机型（注册表缺失时回退）。
const DEFAULT_DEVICE_BRAND: &str = "PC";
/// 默认机型（注册表缺失时回退）。
const DEFAULT_DEVICE_MODEL: &str = "PC";
/// 默认系统版本（注册表缺失时回退）。
const DEFAULT_OS_VERSION: &str = "10.0";
/// 默认地区（注册表缺失时回退）。
const DEFAULT_REGION: &str = "CN";
/// 默认主屏宽度。
const DEFAULT_SCREEN_WIDTH: u32 = 1920;
/// 默认主屏高度。
const DEFAULT_SCREEN_HEIGHT: u32 = 1080;

/// 握手 URL 的 query 与请求头用到的设备信息。
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct DeviceInfo {
    pub device_id: String,
    pub device_brand: String,
    pub device_model: String,
    pub os_version: String,
    pub region: String,
    pub screen_width: u32,
    pub screen_height: u32,
}

/// 本地随机设备号文件名（位于 `%APPDATA%\doubao-speech\`）。
pub const LOCAL_DEVICE_ID_FILE: &str = "device_id.txt";

/// 设备号是否会被服务端接受：非空纯数字且能解析为非零 u64（服务端按整数解析 userID，协议规格 §4）。
pub fn is_valid_device_id(id: &str) -> bool {
    !id.is_empty()
        && id.bytes().all(|b| b.is_ascii_digit())
        && id.parse::<u64>().map(|n| n != 0).unwrap_or(false)
}

/// 本地随机设备号文件路径：`%APPDATA%\doubao-speech\device_id.txt`（APPDATA 未设置时为 None）。
pub fn local_device_id_path() -> Option<PathBuf> {
    crate::config::appdata_dir().map(|dir| dir.join(LOCAL_DEVICE_ID_FILE))
}

/// 生成一个 16 位非零随机数字串（范围 10^15–10^16-1）。
pub fn generate_device_id() -> Result<String> {
    let bytes =
        ws::random_bytes(8).map_err(|e| CoreError::Device(format!("生成随机设备号失败：{e}")))?;
    let mut buf = [0u8; 8];
    buf.copy_from_slice(&bytes);
    let n = u64::from_le_bytes(buf) % 9_000_000_000_000_000 + 1_000_000_000_000_000;
    Ok(n.to_string())
}

fn read_device_id_file(path: &Path) -> Result<String> {
    let text = std::fs::read_to_string(path).map_err(|e| {
        CoreError::Device(format!("读取本地设备号文件 {} 失败：{e}", path.display()))
    })?;
    let id = text.trim().to_string();
    if !is_valid_device_id(&id) {
        return Err(CoreError::Device(format!(
            "本地设备号文件 {} 内容非法：{id:?}（需为非零整数）；请删除该文件以重新生成，或在配置里填写 device_id",
            path.display()
        )));
    }
    Ok(id)
}

/// 只读查看本地设备号文件（不创建）：文件不存在返回 `None`，存在则返回校验结果。
pub(crate) fn peek_device_id_at(path: &Path) -> Option<Result<String>> {
    if path.is_file() {
        Some(read_device_id_file(path))
    } else {
        None
    }
}

/// 只读查看 `%APPDATA%\doubao-speech\device_id.txt`（不创建；APPDATA 未设置或文件不存在返回 `None`）。
pub fn peek_local_device_id() -> Option<Result<String>> {
    let path = local_device_id_path()?;
    peek_device_id_at(&path)
}

/// 在指定路径读取或创建本地随机设备号（首次 `create_new` 创建，并发时以先写者为准）。
pub(crate) fn load_or_create_device_id_at(path: &Path) -> Result<String> {
    if let Some(existing) = peek_device_id_at(path) {
        return existing;
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| CoreError::Device(format!("创建目录 {} 失败：{e}", parent.display())))?;
    }
    let id = generate_device_id()?;
    match OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(mut file) => file
            .write_all(format!("{id}\n").as_bytes())
            .map(|_| id)
            .map_err(|e| {
                CoreError::Device(format!("写入本地设备号文件 {} 失败：{e}", path.display()))
            }),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => read_device_id_file(path),
        Err(e) => Err(CoreError::Device(format!(
            "创建本地设备号文件 {} 失败：{e}",
            path.display()
        ))),
    }
}

/// 读取或创建 `%APPDATA%\doubao-speech\device_id.txt` 里的本地随机设备号。
pub fn load_or_create_local_device_id() -> Result<String> {
    let path = local_device_id_path().ok_or_else(|| {
        CoreError::Device(
            "未设置 APPDATA 环境变量，无法读取或保存本地随机设备号；请在配置里填写 device_id"
                .to_string(),
        )
    })?;
    load_or_create_device_id_at(&path)
}

/// 设备号来源。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceIdSource {
    /// 配置 `device_id` 已填写。
    Config,
    /// 本地随机生成并保存在 `%APPDATA%\doubao-speech\device_id.txt`。
    LocalRandom,
}

impl DeviceIdSource {
    /// 中文来源标签（status / doctor / UI 共用）。
    pub fn label(self) -> &'static str {
        match self {
            Self::Config => "配置 device_id",
            Self::LocalRandom => "本地随机",
        }
    }
}

/// 只读查看的设备号状态（不创建文件；供 status / doctor / `--check` / UI 展示）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceIdState {
    /// 配置 `device_id` 已填写且合法。
    Config(String),
    /// 本地随机号文件存在且合法。
    LocalRandom(String),
    /// 本地随机号尚未生成（首次识别时创建）。
    NotGenerated,
    /// 配置或本地文件非法，或 APPDATA 未设置。
    Invalid(String),
}

/// 只读查看生效设备号状态：配置非空优先，否则看本地随机文件是否存在（不创建文件）。
pub fn inspect_device_id(cfg: &BridgeConfig) -> DeviceIdState {
    let cfg_id = cfg.device_id.trim();
    if !cfg_id.is_empty() {
        return if is_valid_device_id(cfg_id) {
            DeviceIdState::Config(cfg_id.to_string())
        } else {
            DeviceIdState::Invalid(format!(
                "配置里的 device_id 非法：{cfg_id:?}（需为非零整数；留空 = 本地随机生成）"
            ))
        };
    }
    if local_device_id_path().is_none() {
        return DeviceIdState::Invalid(
            "未设置 APPDATA 环境变量，无法读取或保存本地随机设备号；请在配置里填写 device_id"
                .to_string(),
        );
    }
    match peek_local_device_id() {
        None => DeviceIdState::NotGenerated,
        Some(Ok(id)) => DeviceIdState::LocalRandom(id),
        Some(Err(err)) => DeviceIdState::Invalid(err.to_string()),
    }
}

/// 生效的设备号与来源：配置非空优先（须为合法整数），否则读取或创建本地随机设备号。
pub fn effective_device_id(cfg: &BridgeConfig) -> Result<(String, DeviceIdSource)> {
    match inspect_device_id(cfg) {
        DeviceIdState::Config(id) => Ok((id, DeviceIdSource::Config)),
        DeviceIdState::LocalRandom(id) => Ok((id, DeviceIdSource::LocalRandom)),
        DeviceIdState::NotGenerated => Ok((
            load_or_create_local_device_id()?,
            DeviceIdSource::LocalRandom,
        )),
        DeviceIdState::Invalid(msg) => Err(CoreError::Device(msg)),
    }
}

#[cfg(windows)]
fn reg_string(root: winreg::HKEY, path: &str, name: &str) -> Option<String> {
    let key = winreg::RegKey::predef(root).open_subkey(path).ok()?;
    let value: String = key.get_value(name).ok()?;
    let value = value.trim();
    if value.is_empty() {
        None
    } else {
        Some(value.to_string())
    }
}

#[cfg(windows)]
fn reg_u32(root: winreg::HKEY, path: &str, name: &str) -> Option<u32> {
    let key = winreg::RegKey::predef(root).open_subkey(path).ok()?;
    key.get_value(name).ok()
}

/// 把 `LocaleName`（如 `zh-CN`）转成地区码（如 `CN`）。
#[cfg(any(windows, test))]
fn region_from_locale(locale: &str) -> Option<String> {
    let locale = locale.trim();
    if locale.is_empty() {
        return None;
    }
    if let Some((_, country)) = locale.rsplit_once('-') {
        if !country.is_empty() {
            return Some(country.to_ascii_uppercase());
        }
    }
    if let Some((_, country)) = locale.rsplit_once('_') {
        if !country.is_empty() {
            return Some(country.to_ascii_uppercase());
        }
    }
    if locale.len() == 2 {
        return Some(locale.to_ascii_uppercase());
    }
    None
}

/// 系统设备信息（注册表读取 + 默认值；非 Windows 返回默认值）。
pub fn system_info() -> DeviceInfo {
    let mut info = DeviceInfo {
        device_id: String::new(),
        device_brand: DEFAULT_DEVICE_BRAND.to_string(),
        device_model: DEFAULT_DEVICE_MODEL.to_string(),
        os_version: DEFAULT_OS_VERSION.to_string(),
        region: DEFAULT_REGION.to_string(),
        screen_width: DEFAULT_SCREEN_WIDTH,
        screen_height: DEFAULT_SCREEN_HEIGHT,
    };
    #[cfg(windows)]
    {
        use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
        const BIOS_PATH: &str = "HARDWARE\\DESCRIPTION\\System\\BIOS";
        const VERSION_PATH: &str = "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion";
        const INTL_PATH: &str = "Control Panel\\International";
        if let Some(v) = reg_string(HKEY_LOCAL_MACHINE, BIOS_PATH, "SystemManufacturer") {
            info.device_brand = v;
        }
        if let Some(v) = reg_string(HKEY_LOCAL_MACHINE, BIOS_PATH, "SystemProductName") {
            info.device_model = v;
        }
        let major = reg_u32(
            HKEY_LOCAL_MACHINE,
            VERSION_PATH,
            "CurrentMajorVersionNumber",
        )
        .unwrap_or(10);
        let minor = reg_u32(
            HKEY_LOCAL_MACHINE,
            VERSION_PATH,
            "CurrentMinorVersionNumber",
        )
        .unwrap_or(0);
        info.os_version = match reg_string(HKEY_LOCAL_MACHINE, VERSION_PATH, "CurrentBuildNumber") {
            Some(build) => format!("{major}.{minor}.{build}"),
            None => format!("{major}.{minor}"),
        };
        if let Some(locale) = reg_string(HKEY_CURRENT_USER, INTL_PATH, "LocaleName") {
            if let Some(region) = region_from_locale(&locale) {
                info.region = region;
            }
        }
    }
    info
}

/// 合并配置与系统信息：`cfg` 非空字段优先，其次系统值，最后默认值；`device_id` 取 [`effective_device_id`]。
pub fn resolve_device(cfg: &BridgeConfig) -> Result<DeviceInfo> {
    let sys = system_info();
    let pick = |cfg_value: &str, sys_value: &str, default: &str| -> String {
        let cfg_value = cfg_value.trim();
        if !cfg_value.is_empty() {
            return cfg_value.to_string();
        }
        let sys_value = sys_value.trim();
        if !sys_value.is_empty() {
            return sys_value.to_string();
        }
        default.to_string()
    };
    let device_id = effective_device_id(cfg)?.0;
    let screen_width = if cfg.screen_width != 0 {
        cfg.screen_width
    } else if sys.screen_width != 0 {
        sys.screen_width
    } else {
        DEFAULT_SCREEN_WIDTH
    };
    let screen_height = if cfg.screen_height != 0 {
        cfg.screen_height
    } else if sys.screen_height != 0 {
        sys.screen_height
    } else {
        DEFAULT_SCREEN_HEIGHT
    };
    Ok(DeviceInfo {
        device_id,
        device_brand: pick(&cfg.device_brand, &sys.device_brand, DEFAULT_DEVICE_BRAND),
        device_model: pick(&cfg.device_model, &sys.device_model, DEFAULT_DEVICE_MODEL),
        os_version: pick(&cfg.os_version, &sys.os_version, DEFAULT_OS_VERSION),
        region: pick(&cfg.region, &sys.region, DEFAULT_REGION),
        screen_width,
        screen_height,
    })
}

/// 与 Python `urllib.parse.urlencode` 一致的百分号编码（空格→`+`，保留 `A-Za-z0-9_.-~`）。
fn encode_query(input: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(input.len());
    for &b in input.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'.' | b'-' | b'~' => {
                out.push(b as char);
            }
            b' ' => out.push('+'),
            _ => {
                out.push('%');
                out.push(HEX[(b >> 4) as usize] as char);
                out.push(HEX[(b & 0x0F) as usize] as char);
            }
        }
    }
    out
}

/// 握手 URL：`wss://frontier-audio-ime-ws.doubao.com/ocean/api/v1/ws?<16 键字典序 query>`。
pub fn build_url(dev: &DeviceInfo) -> String {
    let mut pairs: Vec<(&str, String)> = vec![
        ("aid", AID.to_string()),
        ("app_name", "ImeService".to_string()),
        ("app_version", APP_VERSION.to_string()),
        ("cellularProvider", String::new()),
        ("channel", "release".to_string()),
        ("device_brand", dev.device_brand.clone()),
        ("device_id", dev.device_id.clone()),
        ("device_model", dev.device_model.clone()),
        ("device_platform", "windows".to_string()),
        ("device_type", "Windows".to_string()),
        ("os", "windows".to_string()),
        ("os_version", dev.os_version.clone()),
        ("region", dev.region.clone()),
        ("screen_height", dev.screen_height.to_string()),
        ("screen_width", dev.screen_width.to_string()),
        ("version_name", APP_VERSION.to_string()),
    ];
    pairs.sort_by(|a, b| a.0.cmp(b.0));
    let query = pairs
        .iter()
        .map(|(k, v)| format!("{}={}", encode_query(k), encode_query(v)))
        .collect::<Vec<_>>()
        .join("&");
    format!("{WS_URL}?{query}")
}

/// 握手自定义头：proto-version/sdk-version/x-custom-keepalive/x-keepalive-interval/x-keepalive-timeout/x-tt-e-k。
pub fn build_headers(dev: &DeviceInfo) -> Vec<(String, String)> {
    vec![
        ("proto-version".to_string(), "v2".to_string()),
        ("sdk-version".to_string(), "2".to_string()),
        ("x-custom-keepalive".to_string(), "true".to_string()),
        ("x-keepalive-interval".to_string(), "3".to_string()),
        ("x-keepalive-timeout".to_string(), "3600".to_string()),
        ("x-tt-e-k".to_string(), format!("{}+W", dev.device_id)),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn region_from_locale_parses_country() {
        assert_eq!(region_from_locale("zh-CN").as_deref(), Some("CN"));
        assert_eq!(region_from_locale("en-US").as_deref(), Some("US"));
        assert_eq!(region_from_locale("zh_CN").as_deref(), Some("CN"));
        assert_eq!(region_from_locale("CN").as_deref(), Some("CN"));
        assert_eq!(region_from_locale("  "), None);
    }

    #[test]
    fn encode_query_matches_urlencode() {
        assert_eq!(encode_query("ThinkPad X1"), "ThinkPad+X1");
        assert_eq!(encode_query("a/b?c&d=e"), "a%2Fb%3Fc%26d%3De");
        assert_eq!(encode_query("A-Z_a.z~0"), "A-Z_a.z~0");
        assert_eq!(encode_query("联想"), "%E8%81%94%E6%83%B3");
        assert_eq!(encode_query("+"), "%2B");
    }

    #[test]
    fn device_id_validation_matches_server_parsing() {
        for ok in [
            "1",
            "12345",
            "0000000000000001",
            "9876543210987654",
            "18446744073709551615",
        ] {
            assert!(is_valid_device_id(ok), "device_id={ok} 应合法");
        }
        for bad in [
            "",
            "0",
            "000",
            "123abc",
            "abc",
            "-1",
            "18446744073709551616",
            "1 2",
        ] {
            assert!(!is_valid_device_id(bad), "device_id={bad} 应非法");
        }
    }

    #[test]
    fn generate_device_id_is_16_digit_nonzero() {
        for _ in 0..20 {
            let id = generate_device_id().expect("应能生成随机设备号");
            assert_eq!(id.len(), 16, "id={id}");
            assert!(is_valid_device_id(&id), "id={id}");
            assert_ne!(id.as_bytes()[0], b'0', "首位不应为 0：{id}");
        }
    }

    #[test]
    fn load_or_create_device_id_persists_and_rejects_garbage() {
        let dir =
            std::env::temp_dir().join(format!("doubao-device-id-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("nested").join("device_id.txt");
        let first = load_or_create_device_id_at(&path).expect("首次应生成");
        assert!(is_valid_device_id(&first), "first={first}");
        let text = std::fs::read_to_string(&path).expect("文件应已创建");
        assert_eq!(text.trim(), first);
        let second = load_or_create_device_id_at(&path).expect("再次应读取同一值");
        assert_eq!(second, first, "同一文件应复用同一设备号");
        std::fs::write(&path, "not-a-number\n").expect("写坏内容");
        let err = load_or_create_device_id_at(&path).expect_err("非法内容应报错");
        assert!(err.to_string().contains("内容非法"), "err={err}");
        std::fs::write(&path, "0\n").expect("写 0");
        assert!(load_or_create_device_id_at(&path).is_err(), "0 应被拒");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn peek_device_id_is_read_only_and_reports_state() {
        let dir =
            std::env::temp_dir().join(format!("doubao-device-peek-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("建目录");
        let path = dir.join("device_id.txt");
        assert!(peek_device_id_at(&path).is_none(), "不存在应返回 None");
        assert!(!path.exists(), "peek 不应创建文件");
        std::fs::write(&path, "1234567890123456\n").expect("写合法值");
        let peeked = peek_device_id_at(&path).expect("应存在").expect("应合法");
        assert_eq!(peeked, "1234567890123456");
        std::fs::write(&path, "abc\n").expect("写非法值");
        assert!(peek_device_id_at(&path).expect("应存在").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn inspect_device_id_prefers_config_and_rejects_garbage() {
        let cfg = BridgeConfig {
            device_id: " 12345 ".to_string(),
            ..BridgeConfig::default()
        };
        assert_eq!(
            inspect_device_id(&cfg),
            DeviceIdState::Config("12345".into())
        );
        let cfg = BridgeConfig {
            device_id: "abc".to_string(),
            ..BridgeConfig::default()
        };
        assert!(matches!(inspect_device_id(&cfg), DeviceIdState::Invalid(_)));
    }
}
