//! 运行配置（`config/doubao-speech.toml`）。
//!
//! 相对路径一律相对「配置文件所在目录」解析。

use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{CoreError, Result};

/// `%APPDATA%\doubao-speech` 目录（取自环境变量，不写死用户名）。
pub fn appdata_dir() -> Option<PathBuf> {
    std::env::var_os("APPDATA")
        .filter(|v| !v.is_empty())
        .map(|v| PathBuf::from(v).join("doubao-speech"))
}

/// `%LOCALAPPDATA%\doubao-speech` 目录。
pub fn localappdata_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .filter(|v| !v.is_empty())
        .map(|v| PathBuf::from(v).join("doubao-speech"))
}

/// 配置指针文件 `%APPDATA%\doubao-speech\config-path.txt`：UI 首次选择配置后写入，discover 读取。
pub fn config_pointer_path() -> Option<PathBuf> {
    appdata_dir().map(|dir| dir.join("config-path.txt"))
}

/// 可注入的配置发现环境（单测不改进程环境变量）。
#[derive(Debug, Clone, Default)]
pub struct DiscoveryEnv {
    pub config_env: Option<PathBuf>,
    pub cwd: Option<PathBuf>,
    pub exe: Option<PathBuf>,
    pub appdata: Option<PathBuf>,
    pub localappdata: Option<PathBuf>,
}

impl DiscoveryEnv {
    /// 从当前进程环境构造。
    pub fn from_process() -> Self {
        Self {
            config_env: std::env::var_os("DOUBAO_SPEECH_CONFIG")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from),
            cwd: std::env::current_dir().ok(),
            exe: std::env::current_exe().ok(),
            appdata: std::env::var_os("APPDATA")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from),
            localappdata: std::env::var_os("LOCALAPPDATA")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from),
        }
    }
}

/// 配置文件名（`config/` 下的固定文件名与 exe 同级文件名）。
const CONFIG_FILE: &str = "doubao-speech.toml";

fn pointer_target(path: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(path).ok()?;
    let line = text.trim();
    if line.is_empty() {
        None
    } else {
        Some(PathBuf::from(line))
    }
}

/// 桥服务运行配置（字段与 `config/doubao-speech.toml` 一一对应，`deny_unknown_fields`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BridgeConfig {
    /// 监听地址（仅回环）。
    pub host: String,
    /// 监听端口。
    pub port: u16,
    /// StartSession 上报的前台应用名。
    pub app_name: String,
    /// 等待最终结果的超时（秒）。
    pub timeout_secs: u64,
    /// 音频包上传节奏倍率：1.0 = 按包时长实时发送（原节奏）；>1 按倍率加速，范围 0.1–100。
    pub upload_speed: f64,
    /// 上传音频大小上限（字节）。
    pub max_body_bytes: usize,
    /// 设备号；留空 = 运行时在 `%APPDATA%\doubao-speech\device_id.txt` 随机生成并复用（不读输入法设备号）；
    /// 填写时须为非零整数（服务端按整数解析 userID）。
    pub device_id: String,
    /// 握手 query 的设备信息（留空 = 读系统/默认值）。
    pub device_brand: String,
    pub device_model: String,
    pub os_version: String,
    pub region: String,
    pub screen_width: u32,
    pub screen_height: u32,
    /// 日志文件（相对配置文件目录）；留空 = `../logs/doubao-speech.log`。
    pub log_file: String,
}

impl Default for BridgeConfig {
    fn default() -> Self {
        Self {
            host: "127.0.0.1".to_string(),
            port: 18765,
            app_name: "doubao-ime-speech".to_string(),
            timeout_secs: 20,
            upload_speed: 1.0,
            max_body_bytes: 30 * 1024 * 1024,
            device_id: String::new(),
            device_brand: String::new(),
            device_model: String::new(),
            os_version: String::new(),
            region: String::new(),
            screen_width: 1920,
            screen_height: 1080,
            log_file: "../logs/doubao-speech.log".to_string(),
        }
    }
}

impl BridgeConfig {
    /// 校验字段合法性（host/port/timeout_secs/upload_speed/device_id/max_body_bytes/app_name）。
    pub fn validate(&self) -> Result<()> {
        if self.host.trim().is_empty() {
            return Err(CoreError::Config("host 不能为空".to_string()));
        }
        if self.port == 0 {
            return Err(CoreError::Config("port 不能为 0".to_string()));
        }
        if self.timeout_secs == 0 {
            return Err(CoreError::Config("timeout_secs 必须大于 0".to_string()));
        }
        if !self.upload_speed.is_finite() || !(0.1..=100.0).contains(&self.upload_speed) {
            return Err(CoreError::Config(
                "upload_speed 必须是 0.1–100 之间的数字".to_string(),
            ));
        }
        let device_id = self.device_id.trim();
        if !device_id.is_empty() && !crate::device::is_valid_device_id(device_id) {
            return Err(CoreError::Config(
                "device_id 必须是非零整数（服务端按整数解析；留空 = 本地随机生成）".to_string(),
            ));
        }
        if self.max_body_bytes == 0 {
            return Err(CoreError::Config("max_body_bytes 必须大于 0".to_string()));
        }
        if self.app_name.trim().is_empty() {
            return Err(CoreError::Config("app_name 不能为空".to_string()));
        }
        Ok(())
    }

    /// 对外的 OpenAI 兼容基址，如 `http://127.0.0.1:18765`。
    pub fn base_url(&self) -> String {
        format!("http://{}:{}", self.host, self.port)
    }

    /// 监听地址，如 `127.0.0.1:18765`。
    pub fn listen_addr(&self) -> String {
        format!("{}:{}", self.host, self.port)
    }

    /// 读取并校验配置文件。
    pub fn load(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| CoreError::Config(format!("读取配置失败 {}：{e}", path.display())))?;
        let cfg: Self = toml::from_str(&text)
            .map_err(|e| CoreError::Config(format!("解析配置失败 {}：{e}", path.display())))?;
        cfg.validate()?;
        Ok(cfg)
    }

    /// 文件存在则读取，不存在返回默认配置。
    pub fn load_or_default(path: &Path) -> Result<Self> {
        if path.is_file() {
            Self::load(path)
        } else {
            Ok(Self::default())
        }
    }

    /// 校验后写回 TOML（必要时创建父目录）。
    pub fn save(&self, path: &Path) -> Result<()> {
        self.validate()?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| CoreError::Config(format!("创建配置目录失败：{e}")))?;
        }
        let text = toml::to_string_pretty(self)
            .map_err(|e| CoreError::Config(format!("序列化配置失败：{e}")))?;
        std::fs::write(path, text)
            .map_err(|e| CoreError::Config(format!("写入配置失败 {}：{e}", path.display())))?;
        Ok(())
    }

    /// 候选配置路径（优先级从高到低）：`DOUBAO_SPEECH_CONFIG` → 当前目录 `config/doubao-speech.toml`
    /// → exe 目录/上级目录 `config/doubao-speech.toml` → `%APPDATA%\doubao-speech\config.toml`
    /// → `%LOCALAPPDATA%\doubao-speech\config\doubao-speech.toml`
    /// → `%APPDATA%\doubao-speech\config-path.txt` 指向的路径 → exe 同目录 `doubao-speech.toml`。
    pub fn candidates() -> Vec<PathBuf> {
        candidates_in(&DiscoveryEnv::from_process())
    }

    /// 发现并读取配置：显式路径优先（不回退），否则按 [`Self::candidates`] 顺序。
    pub fn discover(explicit: Option<&Path>) -> Result<(PathBuf, Self)> {
        discover_in(&DiscoveryEnv::from_process(), explicit)
    }

    /// 日志文件绝对路径：相对配置所在目录解析；留空用 `../logs/doubao-speech.log`。
    pub fn log_path(&self, config_path: &Path) -> PathBuf {
        let base = config_path.parent().unwrap_or_else(|| Path::new("."));
        let raw = self.log_file.trim();
        let raw = if raw.is_empty() {
            "../logs/doubao-speech.log"
        } else {
            raw
        };
        let p = PathBuf::from(raw);
        if p.is_absolute() {
            normalize(&p)
        } else {
            normalize(&base.join(p))
        }
    }
}

/// 词法归一化 `..`/`.`，不访问文件系统。
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// 候选配置路径（按 `env` 计算，顺序见 [`BridgeConfig::candidates`]）。
pub fn candidates_in(env: &DiscoveryEnv) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    let mut push = |p: PathBuf| {
        if !out.contains(&p) {
            out.push(p);
        }
    };
    if let Some(p) = &env.config_env {
        push(p.clone());
    }
    if let Some(cwd) = &env.cwd {
        push(cwd.join("config").join(CONFIG_FILE));
    }
    if let Some(exe) = &env.exe
        && let Some(dir) = exe.parent()
    {
        push(dir.join("config").join(CONFIG_FILE));
        if let Some(parent) = dir.parent() {
            push(parent.join("config").join(CONFIG_FILE));
        }
    }
    if let Some(appdata) = &env.appdata {
        push(appdata.join("doubao-speech").join("config.toml"));
    }
    if let Some(local) = &env.localappdata {
        push(local.join("doubao-speech").join("config").join(CONFIG_FILE));
    }
    if let Some(appdata) = &env.appdata
        && let Some(target) = pointer_target(&appdata.join("doubao-speech").join("config-path.txt"))
    {
        push(target);
    }
    if let Some(exe) = &env.exe
        && let Some(dir) = exe.parent()
    {
        push(dir.join(CONFIG_FILE));
    }
    out
}

/// 发现并读取配置（按 `env` 计算）。
pub fn discover_in(env: &DiscoveryEnv, explicit: Option<&Path>) -> Result<(PathBuf, BridgeConfig)> {
    if let Some(path) = explicit {
        if !path.is_file() {
            return Err(CoreError::Config(format!(
                "配置文件不存在：{}（显式指定的路径不回退到其它候选）",
                path.display()
            )));
        }
        return Ok((path.to_path_buf(), BridgeConfig::load(path)?));
    }
    let mut tried: Vec<PathBuf> = Vec::new();
    for cand in candidates_in(env) {
        if cand.is_file() {
            return Ok((cand.clone(), BridgeConfig::load(&cand)?));
        }
        tried.push(cand);
    }
    let list = tried
        .iter()
        .map(|p| p.display().to_string())
        .collect::<Vec<_>>()
        .join("；");
    Err(CoreError::Config(format!(
        "找不到配置文件（用 --config 或环境变量 DOUBAO_SPEECH_CONFIG 指定），已尝试：{list}"
    )))
}

/// 把配置路径写入 `%APPDATA%\doubao-speech\config-path.txt`（相对路径按当前目录转绝对），返回写入的绝对路径。
pub fn write_config_pointer(path: &Path) -> Result<PathBuf> {
    let pointer = config_pointer_path().ok_or_else(|| {
        CoreError::Config("未设置 APPDATA 环境变量，无法写入配置指针".to_string())
    })?;
    write_pointer(&pointer, path)
}

/// 把 `target` 写入 `pointer` 文件（单行；必要时创建目录）。
pub fn write_pointer(pointer: &Path, target: &Path) -> Result<PathBuf> {
    let abs = if target.is_absolute() {
        target.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(target))
            .unwrap_or_else(|_| target.to_path_buf())
    };
    if let Some(dir) = pointer.parent() {
        std::fs::create_dir_all(dir).map_err(|e| {
            CoreError::Config(format!("创建配置指针目录失败 {}：{e}", dir.display()))
        })?;
    }
    std::fs::write(pointer, format!("{}\n", abs.display()))
        .map_err(|e| CoreError::Config(format!("写入配置指针失败 {}：{e}", pointer.display())))?;
    Ok(abs)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "doubao-core-config-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("创建临时目录");
        dir
    }

    fn write_cfg(path: &Path, port: u16) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("创建配置目录");
        }
        let cfg = BridgeConfig {
            port,
            ..BridgeConfig::default()
        };
        cfg.save(path).expect("写测试配置");
    }

    fn env_with(appdata: PathBuf) -> DiscoveryEnv {
        DiscoveryEnv {
            config_env: None,
            cwd: Some(temp_dir("cwd")),
            exe: Some(temp_dir("exe").join("bin").join("doubao-speech.exe")),
            appdata: Some(appdata),
            localappdata: None,
        }
    }

    #[test]
    fn candidates_follow_documented_order() {
        let root = temp_dir("order");
        let appdata = root.join("appdata");
        let env = env_with(appdata.clone());
        let exe = env.exe.clone().expect("exe");
        let dir = exe.parent().expect("exe parent");
        let list = candidates_in(&env);
        let expected = vec![
            env.cwd
                .clone()
                .expect("cwd")
                .join("config")
                .join(CONFIG_FILE),
            dir.join("config").join(CONFIG_FILE),
            dir.parent()
                .expect("parent")
                .join("config")
                .join(CONFIG_FILE),
            appdata.join("doubao-speech").join("config.toml"),
            dir.join(CONFIG_FILE),
        ];
        assert_eq!(list, expected);
    }

    #[test]
    fn env_var_wins_over_cwd() {
        let root = temp_dir("envvar");
        let env_var_cfg = root.join("env.toml");
        write_cfg(&env_var_cfg, 19001);
        let mut env = env_with(root.join("appdata"));
        env.config_env = Some(env_var_cfg.clone());
        let (path, cfg) = discover_in(&env, None).expect("应命中环境变量配置");
        assert_eq!(path, env_var_cfg);
        assert_eq!(cfg.port, 19001);
        assert_eq!(candidates_in(&env)[0], env_var_cfg);
    }

    #[test]
    fn cwd_config_beats_exe_config() {
        let root = temp_dir("cwd");
        let env = env_with(root.join("appdata"));
        let cwd_cfg = env
            .cwd
            .clone()
            .expect("cwd")
            .join("config")
            .join(CONFIG_FILE);
        let exe_cfg = env
            .exe
            .clone()
            .expect("exe")
            .parent()
            .expect("dir")
            .join("config")
            .join(CONFIG_FILE);
        write_cfg(&cwd_cfg, 19002);
        write_cfg(&exe_cfg, 19003);
        let (path, cfg) = discover_in(&env, None).expect("应命中 cwd 配置");
        assert_eq!(path, cwd_cfg);
        assert_eq!(cfg.port, 19002);
    }

    #[test]
    fn exe_dir_config_found_when_cwd_has_none() {
        let root = temp_dir("exedir");
        let env = env_with(root.join("appdata"));
        let exe_cfg = env
            .exe
            .clone()
            .expect("exe")
            .parent()
            .expect("dir")
            .join("config")
            .join(CONFIG_FILE);
        write_cfg(&exe_cfg, 19004);
        let (path, cfg) = discover_in(&env, None).expect("应命中 exe 目录配置");
        assert_eq!(path, exe_cfg);
        assert_eq!(cfg.port, 19004);
    }

    #[test]
    fn appdata_config_and_pointer_are_used_in_order() {
        let root = temp_dir("pointer");
        let appdata = root.join("appdata");
        let mut env = env_with(appdata.clone());
        let appdata_cfg = appdata.join("doubao-speech").join("config.toml");
        let target = root.join("somewhere").join("picked.toml");
        write_cfg(&target, 19005);
        let pointer = appdata.join("doubao-speech").join("config-path.txt");
        write_pointer(&pointer, &target).expect("写指针");
        // 只有指针目标存在 → 命中指针
        let (path, cfg) = discover_in(&env, None).expect("应命中指针目标");
        assert_eq!(path, target);
        assert_eq!(cfg.port, 19005);
        // appdata/config.toml 存在时优先于指针
        write_cfg(&appdata_cfg, 19006);
        let (path, cfg) = discover_in(&env, None).expect("应命中 appdata 配置");
        assert_eq!(path, appdata_cfg);
        assert_eq!(cfg.port, 19006);
        // 去掉 appdata 配置后：localappdata 存在时优先于指针
        std::fs::remove_file(&appdata_cfg).expect("删 appdata 配置");
        let local = root.join("local");
        let local_cfg = local.join("doubao-speech").join("config").join(CONFIG_FILE);
        write_cfg(&local_cfg, 19007);
        env.localappdata = Some(local);
        let (path, cfg) = discover_in(&env, None).expect("应命中 localappdata 配置");
        assert_eq!(path, local_cfg);
        assert_eq!(cfg.port, 19007);
    }

    #[test]
    fn exe_sibling_config_is_last_candidate() {
        let root = temp_dir("sibling");
        let env = env_with(root.join("appdata"));
        let sibling = env
            .exe
            .clone()
            .expect("exe")
            .parent()
            .expect("dir")
            .join(CONFIG_FILE);
        write_cfg(&sibling, 19008);
        let (path, cfg) = discover_in(&env, None).expect("应命中 exe 同级配置");
        assert_eq!(path, sibling);
        assert_eq!(cfg.port, 19008);
    }

    #[test]
    fn missing_pointer_target_is_listed_in_error() {
        let root = temp_dir("missing");
        let appdata = root.join("appdata");
        let env = env_with(appdata.clone());
        let pointer = appdata.join("doubao-speech").join("config-path.txt");
        write_pointer(&pointer, &root.join("gone.toml")).expect("写指针");
        let err = discover_in(&env, None).expect_err("应报找不到配置");
        let text = err.to_string();
        assert!(text.contains("找不到配置文件"), "{text}");
        assert!(text.contains("gone.toml"), "{text}");
        assert!(text.contains("doubao-speech.toml"), "{text}");
    }

    #[test]
    fn explicit_missing_does_not_fall_back() {
        let root = temp_dir("explicit");
        let env = env_with(root.join("appdata"));
        write_cfg(
            &env.cwd
                .clone()
                .expect("cwd")
                .join("config")
                .join(CONFIG_FILE),
            19009,
        );
        let missing = root.join("nope.toml");
        let err = discover_in(&env, Some(&missing)).expect_err("显式缺失应报错");
        assert!(err.to_string().contains("配置文件不存在"), "{err}");
    }

    #[test]
    fn explicit_existing_is_loaded() {
        let root = temp_dir("explicit-ok");
        let env = env_with(root.join("appdata"));
        let picked = root.join("picked.toml");
        write_cfg(&picked, 19010);
        let (path, cfg) = discover_in(&env, Some(&picked)).expect("显式存在应加载");
        assert_eq!(path, picked);
        assert_eq!(cfg.port, 19010);
    }

    #[test]
    fn write_pointer_creates_parent_and_trims_on_read() {
        let root = temp_dir("ptr");
        let pointer = root.join("deep").join("config-path.txt");
        let target = root.join("cfg.toml");
        let written = write_pointer(&pointer, &target).expect("写指针");
        assert_eq!(written, target);
        let text = std::fs::read_to_string(&pointer).expect("读指针");
        assert_eq!(text.trim(), target.display().to_string());
        assert_eq!(pointer_target(&pointer), Some(target));
        std::fs::write(&pointer, "  \n").expect("写空指针");
        assert_eq!(pointer_target(&pointer), None);
    }

    #[test]
    fn upload_speed_validation_bounds() {
        let mut cfg = BridgeConfig::default();
        assert_eq!(cfg.upload_speed, 1.0, "默认应为实时节奏 1.0");
        assert!(cfg.validate().is_ok());
        for ok in [0.1_f64, 1.0, 8.0, 100.0] {
            cfg.upload_speed = ok;
            assert!(cfg.validate().is_ok(), "upload_speed={ok} 应合法");
        }
        for bad in [0.0_f64, -1.0, 0.05, 100.5, f64::NAN, f64::INFINITY] {
            cfg.upload_speed = bad;
            let err = cfg.validate().expect_err("越界 upload_speed 应报错");
            assert!(err.to_string().contains("upload_speed"), "err={err}");
        }
    }

    #[test]
    fn old_toml_without_upload_speed_loads_realtime_and_new_value_roundtrips() {
        let root = temp_dir("speed");
        let old = root.join("old.toml");
        std::fs::write(&old, "port = 19011\n").expect("写旧配置");
        let cfg = BridgeConfig::load(&old).expect("旧配置（无 upload_speed）应可加载");
        assert_eq!(cfg.port, 19011);
        assert_eq!(cfg.upload_speed, 1.0);

        let new = root.join("new.toml");
        let fast = BridgeConfig {
            upload_speed: 8.0,
            ..BridgeConfig::default()
        };
        fast.save(&new).expect("写新配置");
        let loaded = BridgeConfig::load(&new).expect("新配置应可读");
        assert_eq!(loaded.upload_speed, 8.0);
    }

    #[test]
    fn device_id_validation_accepts_numeric_and_rejects_garbage() {
        let mut cfg = BridgeConfig::default();
        assert!(cfg.validate().is_ok(), "留空应合法（本地随机生成）");
        for ok in ["1", "12345", "0000000000000001", "9876543210987654"] {
            cfg.device_id = ok.to_string();
            assert!(cfg.validate().is_ok(), "device_id={ok} 应合法");
        }
        for bad in ["abc", "0", "123abc", "-1", "123456789012345678901234567890"] {
            cfg.device_id = bad.to_string();
            let err = cfg.validate().expect_err("非法 device_id 应报错");
            assert!(err.to_string().contains("device_id"), "err={err}");
        }
    }
}
