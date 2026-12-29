//! 设置页：`BridgeConfig` 全字段表单、保存（先备份 `<path>.bak-<时间戳>`）与重新加载。

use std::path::{Path, PathBuf};

use chrono::{DateTime, Local};
use doubao_core::config::BridgeConfig;
use egui::{Label, RichText, Ui};

use crate::app::App;
use crate::theme;

/// 设置表单：数字字段保留字符串，便于编辑中间态并在保存时给出明确报错。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsForm {
    pub host: String,
    pub port: String,
    pub app_name: String,
    pub timeout_secs: String,
    pub upload_speed: String,
    pub max_body_bytes: String,
    pub device_id: String,
    pub device_brand: String,
    pub device_model: String,
    pub os_version: String,
    pub region: String,
    pub screen_width: String,
    pub screen_height: String,
    pub log_file: String,
}

impl SettingsForm {
    pub fn from_config(cfg: &BridgeConfig) -> Self {
        Self {
            host: cfg.host.clone(),
            port: cfg.port.to_string(),
            app_name: cfg.app_name.clone(),
            timeout_secs: cfg.timeout_secs.to_string(),
            upload_speed: cfg.upload_speed.to_string(),
            max_body_bytes: cfg.max_body_bytes.to_string(),
            device_id: cfg.device_id.clone(),
            device_brand: cfg.device_brand.clone(),
            device_model: cfg.device_model.clone(),
            os_version: cfg.os_version.clone(),
            region: cfg.region.clone(),
            screen_width: cfg.screen_width.to_string(),
            screen_height: cfg.screen_height.to_string(),
            log_file: cfg.log_file.clone(),
        }
    }

    /// 解析并校验表单；任何字段非法都返回中文错误。
    pub fn to_config(&self) -> Result<BridgeConfig, String> {
        let cfg = BridgeConfig {
            host: self.host.trim().to_string(),
            port: parse_field("port", &self.port, "0–65535")?,
            app_name: self.app_name.trim().to_string(),
            timeout_secs: parse_field("timeout_secs", &self.timeout_secs, "大于 0 的整数")?,
            upload_speed: parse_float_field("upload_speed", &self.upload_speed, "0.1–100")?,
            max_body_bytes: parse_field("max_body_bytes", &self.max_body_bytes, "大于 0 的整数")?,
            device_id: self.device_id.trim().to_string(),
            device_brand: self.device_brand.trim().to_string(),
            device_model: self.device_model.trim().to_string(),
            os_version: self.os_version.trim().to_string(),
            region: self.region.trim().to_string(),
            screen_width: parse_field("screen_width", &self.screen_width, "0–4294967295")?,
            screen_height: parse_field("screen_height", &self.screen_height, "0–4294967295")?,
            log_file: self.log_file.trim().to_string(),
        };
        cfg.validate().map_err(|e| e.to_string())?;
        Ok(cfg)
    }
}

fn parse_field<T: std::str::FromStr>(name: &str, raw: &str, expect: &str) -> Result<T, String> {
    raw.trim()
        .parse::<T>()
        .map_err(|_| format!("{name} 取值非法：需要 {expect} 的整数（当前：{raw:?}）"))
}

/// 浮点字段（`upload_speed`）：只接受有限数字，范围由 `BridgeConfig::validate` 复核。
fn parse_float_field(name: &str, raw: &str, expect: &str) -> Result<f64, String> {
    let value = raw
        .trim()
        .parse::<f64>()
        .map_err(|_| format!("{name} 取值非法：需要 {expect} 的数字（当前：{raw:?}）"))?;
    if !value.is_finite() {
        return Err(format!(
            "{name} 取值非法：需要 {expect} 的数字（当前：{raw:?}）"
        ));
    }
    Ok(value)
}

/// 保存成功后的结果：新配置与备份文件（原文件不存在时为 `None`）。
pub struct SavedConfig {
    pub cfg: BridgeConfig,
    pub backup: Option<PathBuf>,
}

fn candidate_backup(path: &Path, stamp: &str, seq: Option<u32>) -> PathBuf {
    let mut name = path
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_default();
    name.push(format!(".bak-{stamp}"));
    if let Some(seq) = seq {
        name.push(format!("-{seq}"));
    }
    match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join(name),
        _ => PathBuf::from(name),
    }
}

/// 备份路径：`<path>.bak-<YYYYMMDD-HHMMSS>`；同一秒内重复保存时追加 `-2`、`-3`… 避免覆盖旧备份。
pub(crate) fn backup_path(path: &Path, now: DateTime<Local>) -> PathBuf {
    let stamp = now.format("%Y%m%d-%H%M%S").to_string();
    let first = candidate_backup(path, &stamp, None);
    if !first.exists() {
        return first;
    }
    for seq in 2..=999u32 {
        let next = candidate_backup(path, &stamp, Some(seq));
        if !next.exists() {
            return next;
        }
    }
    first
}

/// 保存配置：原文件存在则先备份，再校验并写回 TOML。
pub(crate) fn save_config_with_backup(
    path: &Path,
    cfg: &BridgeConfig,
) -> Result<SavedConfig, String> {
    let backup = if path.is_file() {
        let target = backup_path(path, Local::now());
        std::fs::copy(path, &target)
            .map_err(|e| format!("备份原配置到 {} 失败：{e}", target.display()))?;
        Some(target)
    } else {
        None
    };
    cfg.save(path).map_err(|e| format!("写入配置失败：{e}"))?;
    Ok(SavedConfig {
        cfg: cfg.clone(),
        backup,
    })
}

struct FieldSpec {
    label: &'static str,
    key: &'static str,
    desc: &'static str,
    hint: &'static str,
    mono: bool,
}

const F_HOST: FieldSpec = FieldSpec {
    label: "监听地址",
    key: "host",
    desc: "桥服务绑定的本地地址，仅回环使用",
    hint: "127.0.0.1",
    mono: true,
};
const F_PORT: FieldSpec = FieldSpec {
    label: "监听端口",
    key: "port",
    desc: "OpenAI 兼容接口监听的本地端口（1–65535）",
    hint: "18765",
    mono: true,
};
const F_APP_NAME: FieldSpec = FieldSpec {
    label: "应用名",
    key: "app_name",
    desc: "StartSession 上报给上游的前台应用名（服务端不校验）",
    hint: "doubao-ime-speech",
    mono: false,
};
const F_TIMEOUT: FieldSpec = FieldSpec {
    label: "超时（秒）",
    key: "timeout_secs",
    desc: "等待最终识别结果的超时时间（秒）",
    hint: "20",
    mono: true,
};
const F_UPLOAD_SPEED: FieldSpec = FieldSpec {
    label: "上传倍率",
    key: "upload_speed",
    desc: "音频包上行节奏倍率：1 = 按包时长实时发送，>1 按倍率加速（0.1–100）",
    hint: "16",
    mono: true,
};
const F_MAX_BODY: FieldSpec = FieldSpec {
    label: "请求体上限（字节）",
    key: "max_body_bytes",
    desc: "POST /v1/audio/transcriptions 允许的最大上传大小（字节）",
    hint: "31457280",
    mono: true,
};
const F_LOG_FILE: FieldSpec = FieldSpec {
    label: "日志文件",
    key: "log_file",
    desc: "相对配置文件目录解析；留空 = ../logs/doubao-speech.log",
    hint: "../logs/doubao-speech.log",
    mono: true,
};
const F_DEVICE_ID: FieldSpec = FieldSpec {
    label: "设备号",
    key: "device_id",
    desc: "留空 = 本地随机生成 16 位数字并保存在 %APPDATA%\\doubao-speech\\device_id.txt；填写须为非零整数",
    hint: "留空本地随机",
    mono: true,
};
const F_DEVICE_BRAND: FieldSpec = FieldSpec {
    label: "设备品牌",
    key: "device_brand",
    desc: "握手 query 上报；留空 = 读系统/默认值",
    hint: "留空自动",
    mono: false,
};
const F_DEVICE_MODEL: FieldSpec = FieldSpec {
    label: "设备型号",
    key: "device_model",
    desc: "握手 query 上报；留空 = 读系统/默认值",
    hint: "留空自动",
    mono: false,
};
const F_OS_VERSION: FieldSpec = FieldSpec {
    label: "系统版本",
    key: "os_version",
    desc: "握手 query 上报；留空 = 读系统/默认值",
    hint: "留空自动",
    mono: false,
};
const F_REGION: FieldSpec = FieldSpec {
    label: "地区",
    key: "region",
    desc: "握手 query 上报；留空 = 读系统/默认值",
    hint: "留空自动",
    mono: false,
};
const F_SCREEN_W: FieldSpec = FieldSpec {
    label: "屏幕宽",
    key: "screen_width",
    desc: "屏幕宽度（像素）",
    hint: "1920",
    mono: true,
};
const F_SCREEN_H: FieldSpec = FieldSpec {
    label: "屏幕高",
    key: "screen_height",
    desc: "屏幕高度（像素）",
    hint: "1080",
    mono: true,
};

fn text_row(ui: &mut Ui, theme: &theme::Theme, busy: bool, spec: &FieldSpec, value: &mut String) {
    let tip_text = format!(
        "{}（{}）：{}；修改后点右上角「保存」写入，保存前自动备份原配置",
        spec.label, spec.key, spec.desc
    );
    theme::row_tip(
        ui,
        theme,
        spec.label,
        spec.desc,
        Some(spec.key),
        &tip_text,
        330.0,
        |ui| {
            let resp = ui
                .add_enabled_ui(!busy, |ui| {
                    theme::text_input(
                        ui,
                        theme,
                        value,
                        310.0,
                        spec.hint,
                        spec.mono,
                        ("cfg", spec.key),
                    )
                })
                .inner;
            theme::tip(resp, theme, &tip_text);
        },
    );
}

impl App {
    pub(crate) fn settings_actions(&mut self, ui: &mut Ui) {
        let theme = self.theme.clone();
        let ctx = ui.ctx().clone();
        let busy = self.busy.is_some();
        let busy_note = self
            .busy
            .as_ref()
            .map(|b| format!("正在执行：{b}…，完成后可操作"));
        let with_busy = |normal: String| match &busy_note {
            Some(note) => format!("{normal}（{note}）"),
            None => normal,
        };
        let path_text = self.config_path.display().to_string();
        let reload_tip = with_busy(format!("重新读取配置文件 {path_text}，丢弃未保存的修改"));
        if theme::header_button(
            ui,
            &theme,
            "重新加载",
            theme::ButtonKind::Secondary,
            !busy,
            &reload_tip,
        ) {
            self.reload_config(&ctx);
        }
        let save_tip = with_busy(format!(
            "校验并保存配置到 {path_text}；保存前把原文件备份为 <文件名>.bak-<YYYYMMDD-HHMMSS>"
        ));
        let save_text = if self.busy.as_deref() == Some("保存配置") {
            "保存中…"
        } else {
            "保存"
        };
        let save = ui
            .add_enabled_ui(!busy, |ui| theme::primary_button(ui, save_text, &theme))
            .inner;
        if theme::tip(save, &theme, &save_tip).clicked() {
            self.spawn_save_config(&ctx);
        }
    }

    pub(crate) fn show_settings(&mut self, ui: &mut Ui) {
        let theme = self.theme.clone();
        let busy = self.busy.is_some();
        let path_text = self.config_path.display().to_string();
        ui.add_space(20.0);
        let path_resp = ui.add(Label::new(theme::mono_value(&theme, &path_text)).truncate());
        theme::tip(path_resp, &theme, format!("配置文件完整路径：{path_text}"));
        ui.add_space(6.0);
        let note = ui.add(
            Label::new(
                RichText::new(
                    "修改后点右上角「保存」写入；保存前会把原文件备份为 <文件名>.bak-<YYYYMMDD-HHMMSS>，重新加载会丢弃未保存的修改",
                )
                .size(13.0)
                .color(theme.text_secondary),
            )
            .wrap(),
        );
        theme::tip(
            note,
            &theme,
            "保存流程：解析并校验字段 → 备份原配置 → 写回 TOML；写回后自动刷新服务状态",
        );

        theme::section_header(ui, &theme, "服务", |_| ());
        text_row(ui, &theme, busy, &F_HOST, &mut self.form.host);
        text_row(ui, &theme, busy, &F_PORT, &mut self.form.port);
        text_row(ui, &theme, busy, &F_APP_NAME, &mut self.form.app_name);
        text_row(ui, &theme, busy, &F_TIMEOUT, &mut self.form.timeout_secs);
        text_row(
            ui,
            &theme,
            busy,
            &F_UPLOAD_SPEED,
            &mut self.form.upload_speed,
        );
        text_row(ui, &theme, busy, &F_MAX_BODY, &mut self.form.max_body_bytes);
        text_row(ui, &theme, busy, &F_LOG_FILE, &mut self.form.log_file);

        theme::section_header(ui, &theme, "设备信息", |_| ());
        text_row(ui, &theme, busy, &F_DEVICE_ID, &mut self.form.device_id);
        text_row(
            ui,
            &theme,
            busy,
            &F_DEVICE_BRAND,
            &mut self.form.device_brand,
        );
        text_row(
            ui,
            &theme,
            busy,
            &F_DEVICE_MODEL,
            &mut self.form.device_model,
        );
        text_row(ui, &theme, busy, &F_OS_VERSION, &mut self.form.os_version);
        text_row(ui, &theme, busy, &F_REGION, &mut self.form.region);
        text_row(ui, &theme, busy, &F_SCREEN_W, &mut self.form.screen_width);
        text_row(ui, &theme, busy, &F_SCREEN_H, &mut self.form.screen_height);
    }
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;

    #[test]
    fn form_roundtrips_config() {
        let cfg = BridgeConfig {
            host: "127.0.0.1".into(),
            port: 19000,
            app_name: "demo".into(),
            timeout_secs: 15,
            upload_speed: 4.0,
            max_body_bytes: 1024,
            device_id: "123456".into(),
            device_brand: "Brand".into(),
            device_model: "Model".into(),
            os_version: "11".into(),
            region: "CN".into(),
            screen_width: 1280,
            screen_height: 720,
            log_file: "../logs/x.log".into(),
        };
        let form = SettingsForm::from_config(&cfg);
        assert_eq!(form.to_config().expect("表单应能还原配置"), cfg);
    }

    #[test]
    fn form_rejects_bad_numbers_and_empty_host() {
        let mut form = SettingsForm::from_config(&BridgeConfig::default());
        form.port = "not-a-port".into();
        let err = form.to_config().expect_err("非法端口应报错");
        assert!(err.contains("port"), "err={err}");
        form.port = "18765".into();
        form.host = "   ".into();
        let err = form.to_config().expect_err("空 host 应报错");
        assert!(err.contains("host"), "err={err}");
        form.host = "127.0.0.1".into();
        form.max_body_bytes = "0".into();
        assert!(form.to_config().is_err());
        form.max_body_bytes = "1024".into();
        for bad in ["0", "-1", "101", "abc", "NaN", "inf"] {
            form.upload_speed = bad.into();
            let err = form.to_config().expect_err("非法 upload_speed 应报错");
            assert!(err.contains("upload_speed"), "bad={bad} err={err}");
        }
        form.upload_speed = "8".into();
        assert_eq!(form.to_config().expect("8 应合法").upload_speed, 8.0);
    }

    #[test]
    fn backup_path_appends_timestamp_and_avoids_collision() {
        let dir =
            std::env::temp_dir().join(format!("doubao-ui-backup-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("应能创建临时目录");
        let path = dir.join("doubao-speech.toml");
        let now = Local
            .with_ymd_and_hms(2026, 12, 27, 1, 2, 3)
            .single()
            .expect("固定时间应合法");
        let first = backup_path(&path, now);
        assert_eq!(first, dir.join("doubao-speech.toml.bak-20261227-010203"));
        std::fs::write(&first, "old").expect("应能写入占位备份");
        let second = backup_path(&path, now);
        assert_eq!(second, dir.join("doubao-speech.toml.bak-20261227-010203-2"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_config_with_backup_copies_old_file_and_writes_new() {
        let dir = std::env::temp_dir().join(format!("doubao-ui-save-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("应能创建临时目录");
        let path = dir.join("doubao-speech.toml");
        let old = BridgeConfig::default();
        old.save(&path).expect("应能写入原配置");
        let new_cfg = BridgeConfig {
            port: 19001,
            ..BridgeConfig::default()
        };
        let saved = save_config_with_backup(&path, &new_cfg).expect("保存应成功");
        let backup = saved.backup.expect("原文件存在时应产生备份");
        assert_eq!(backup.parent(), Some(dir.as_path()));
        let backup_name = backup
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_string();
        assert!(
            backup_name.starts_with("doubao-speech.toml.bak-"),
            "name={backup_name}"
        );
        assert_eq!(BridgeConfig::load(&backup).expect("备份应可读"), old);
        assert_eq!(BridgeConfig::load(&path).expect("新配置应可读"), new_cfg);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
