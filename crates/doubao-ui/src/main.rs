//! doubao-speech-ui：Doubao Speech 桌面设置界面（eframe/egui 0.38）。
//!
//! 入口：`doubao-speech-ui [--config PATH] [--smoke-render <PNG>] [--smoke-page <overview|settings|test|logs>]`。
//! 普通启动：配置自动发现、系统托盘、关窗隐藏到托盘。
//! `--smoke-render` 渲染若干帧后把窗口内容存成 PNG 并退出 0；20 秒看门狗超时退出 1（不建托盘）。

// release 版按 Windows GUI 子系统链接：双击不再附带控制台黑窗；debug 版保留控制台便于看日志。
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod instance;
mod pages_logs;
mod pages_overview;
mod pages_settings;
mod pages_test;
mod theme;
mod tray;
mod widgets;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use doubao_core::config::BridgeConfig;
use eframe::egui;

use app::{App, Page};
use theme::Theme;

const USAGE: &str = "用法：doubao-speech-ui [--config PATH] [--smoke-render <PNG>] [--smoke-page <overview|settings|test|logs>]";

pub(crate) type SmokeSlot = Arc<Mutex<Option<Result<(), String>>>>;

/// `--smoke-render` 自检状态：渲染若干帧后把窗口内容存成 PNG。
pub struct Smoke {
    pub output: PathBuf,
    pub frames: u32,
    pub requested: bool,
    pub result: SmokeSlot,
}

impl Smoke {
    pub fn new(output: PathBuf) -> Self {
        Self {
            output,
            frames: 0,
            requested: false,
            result: Arc::new(Mutex::new(None)),
        }
    }

    /// 推进一帧；截图完成时返回结果，由调用方退出进程。
    pub fn tick(&mut self, ctx: &egui::Context) -> Option<Result<(), String>> {
        if let Some(result) = self.result.lock().ok().and_then(|guard| guard.clone()) {
            return Some(result);
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaintWhileHidden);
        self.frames += 1;
        if self.frames >= 3 && !self.requested {
            self.requested = true;
            let output = self.output.clone();
            let slot = self.result.clone();
            let ctx_cb = ctx.clone();
            ctx.request_screenshot(move |image| {
                let [width, height] = image.resolution();
                let result = encode_png_rgba(image.as_raw(), width as u32, height as u32).and_then(
                    |bytes| {
                        std::fs::write(&output, &bytes)
                            .map_err(|e| format!("写入 {} 失败：{e}", output.display()))
                    },
                );
                if let Ok(mut guard) = slot.lock() {
                    *guard = Some(result);
                }
                ctx_cb.request_repaint();
            });
        }
        ctx.request_repaint();
        None
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Args {
    config: Option<PathBuf>,
    smoke_render: Option<PathBuf>,
    smoke_page: Option<String>,
}

fn parse_args<I>(raw: I) -> Result<Args, String>
where
    I: IntoIterator<Item = String>,
{
    let mut args = Args::default();
    let mut iter = raw.into_iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--config" => {
                let value = iter.next().ok_or("--config 缺少路径参数")?;
                args.config = Some(PathBuf::from(value));
            }
            "--smoke-render" => {
                let value = iter.next().ok_or("--smoke-render 缺少输出路径")?;
                args.smoke_render = Some(PathBuf::from(value));
            }
            "--smoke-page" => {
                let value = iter.next().ok_or("--smoke-page 缺少页面名")?;
                args.smoke_page = Some(value);
            }
            other => return Err(format!("未知参数：{other}")),
        }
    }
    Ok(args)
}

/// RGBA 像素 → PNG 字节（8 位 RGBA）。
pub(crate) fn encode_png_rgba(rgba: &[u8], width: u32, height: u32) -> Result<Vec<u8>, String> {
    let expected = width as usize * height as usize * 4;
    if rgba.len() != expected {
        return Err(format!(
            "像素字节数不符：期望 {expected}，实际 {}",
            rgba.len()
        ));
    }
    let mut buffer = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut buffer, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder
            .write_header()
            .map_err(|e| format!("PNG 写头失败：{e}"))?;
        writer
            .write_image_data(rgba)
            .map_err(|e| format!("PNG 写数据失败：{e}"))?;
    }
    Ok(buffer)
}

/// 加载配置：`--config` 与 `--smoke-render` 找不到配置直接报错退出；普通启动（双击）找不到配置时
/// 弹出文件选择框，选中后把路径写入 `%APPDATA%\doubao-speech\config-path.txt` 供下次直接使用。
fn resolve_config(explicit: Option<&Path>, smoke: bool) -> Result<(PathBuf, BridgeConfig), String> {
    match BridgeConfig::discover(explicit) {
        Ok(found) => Ok(found),
        Err(e) if explicit.is_none() && !smoke => {
            eprintln!("doubao-speech-ui: 未找到配置，弹出文件选择：{e}");
            let Some(picked) = pick_config_file() else {
                show_info(
                    "Doubao Speech",
                    "未选择配置文件，Doubao Speech 无法启动。\n请重新运行 doubao-speech-ui 并选择 doubao-speech.toml。",
                );
                return Err("未选择配置文件".to_string());
            };
            if let Err(err) = remember_config_path(&picked) {
                eprintln!("doubao-speech-ui: 记住配置路径失败：{err}");
                show_error(
                    "Doubao Speech",
                    &format!("无法记住配置路径：{err}\n本次仍将使用所选配置。"),
                );
            }
            BridgeConfig::discover(Some(&picked)).map_err(|err| {
                let msg = format!("所选配置无法加载：{err}");
                eprintln!("doubao-speech-ui: {msg}");
                show_error("Doubao Speech", &msg);
                msg
            })
        }
        Err(e) => Err(format!("配置加载失败：{e}")),
    }
}

/// 把用户选中的配置路径写入 `%APPDATA%\doubao-speech\config-path.txt`。
fn remember_config_path(path: &Path) -> Result<(), String> {
    doubao_core::config::write_config_pointer(path)
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// 首次启动的配置文件选择框。
fn pick_config_file() -> Option<PathBuf> {
    rfd::FileDialog::new()
        .set_title("选择 doubao-speech 配置文件（doubao-speech.toml）")
        .add_filter("doubao-speech 配置", &["toml"])
        .pick_file()
}

fn message(title: &str, text: &str, level: rfd::MessageLevel) {
    let _ = rfd::MessageDialog::new()
        .set_level(level)
        .set_title(title)
        .set_description(text)
        .set_buttons(rfd::MessageButtons::Ok)
        .show();
}

fn show_info(title: &str, text: &str) {
    message(title, text, rfd::MessageLevel::Info);
}

fn show_error(title: &str, text: &str) {
    message(title, text, rfd::MessageLevel::Error);
}

fn main() {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    if raw.iter().any(|arg| arg == "-h" || arg == "--help") {
        println!("{USAGE}");
        return;
    }
    let args = match parse_args(raw) {
        Ok(args) => args,
        Err(e) => {
            eprintln!("doubao-speech-ui: {e}\n{USAGE}");
            std::process::exit(2);
        }
    };
    let page = match args.smoke_page.as_deref() {
        None => Page::Overview,
        Some(name) => match Page::from_name(name) {
            Some(page) => page,
            None => {
                eprintln!("doubao-speech-ui: 未知 --smoke-page {name:?}\n{USAGE}");
                std::process::exit(2);
            }
        },
    };
    let smoke_mode = args.smoke_render.is_some();
    let instance = instance::instance_guard(smoke_mode);
    let (config_path, cfg) = match resolve_config(args.config.as_deref(), smoke_mode) {
        Ok(found) => found,
        Err(e) => {
            eprintln!("doubao-speech-ui: {e}");
            drop(instance);
            std::process::exit(2);
        }
    };
    let theme = Theme::default();
    let smoke_bundle = args.smoke_render.map(|output| {
        let spawned = std::thread::Builder::new()
            .name("smoke-watchdog".to_string())
            .spawn(|| {
                std::thread::sleep(Duration::from_secs(20));
                eprintln!("doubao-speech-ui: --smoke-render 超时（20 秒）未完成");
                std::process::exit(1);
            });
        if let Err(e) = spawned {
            eprintln!("doubao-speech-ui: 启动看门狗线程失败：{e}");
            std::process::exit(1);
        }
        let smoke = Smoke::new(output.clone());
        (output, smoke.result.clone(), smoke)
    });
    let (smoke_path, smoke_slot, smoke) = match smoke_bundle {
        Some((path, slot, smoke)) => (Some(path), Some(slot), Some(smoke)),
        None => (None, None, None),
    };
    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1280.0, 820.0])
            .with_min_inner_size([980.0, 640.0])
            .with_title("Doubao Speech")
            .with_icon(tray::window_icon()),
        ..Default::default()
    };
    let result = eframe::run_native(
        "Doubao Speech",
        native_options,
        Box::new(move |cc| {
            Ok(Box::new(App::new(
                cc,
                config_path,
                cfg,
                theme,
                page,
                smoke,
                instance,
            )))
        }),
    );
    if let Err(e) = result {
        eprintln!("doubao-speech-ui: 启动界面失败：{e}");
        std::process::exit(1);
    }
    if let Some(slot) = smoke_slot {
        let captured = slot
            .lock()
            .ok()
            .and_then(|guard| guard.clone())
            .is_some_and(|result| result.is_ok());
        let written = smoke_path.as_ref().is_some_and(|path| path.is_file());
        if !captured || !written {
            eprintln!("doubao-speech-ui: 窗口在截图完成前关闭");
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    #[test]
    fn parse_args_accepts_documented_flags() {
        let args = parse_args(strings(&[
            "--config",
            "config/doubao-speech.toml",
            "--smoke-render",
            "out.png",
            "--smoke-page",
            "logs",
        ]))
        .expect("参数应合法");
        assert_eq!(
            args.config,
            Some(PathBuf::from("config/doubao-speech.toml"))
        );
        assert_eq!(args.smoke_render, Some(PathBuf::from("out.png")));
        assert_eq!(args.smoke_page.as_deref(), Some("logs"));
        assert_eq!(
            parse_args(Vec::new()).expect("空参数应合法"),
            Args::default()
        );
    }

    #[test]
    fn parse_args_rejects_unknown_and_missing_values() {
        assert!(parse_args(strings(&["--bogus"])).is_err());
        assert!(parse_args(strings(&["--config"])).is_err());
        assert!(parse_args(strings(&["--smoke-render"])).is_err());
        assert!(parse_args(strings(&["--smoke-page"])).is_err());
    }

    #[test]
    fn encode_png_rgba_writes_valid_signature_and_rejects_bad_length() {
        let rgba = [0x2du8, 0x2d, 0x2b, 0xff];
        let png = encode_png_rgba(&rgba, 1, 1).expect("应能编码 1x1 PNG");
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert!(png.len() > 8);
        assert!(encode_png_rgba(&rgba, 2, 2).is_err());
    }

    #[test]
    fn resolve_config_rejects_missing_explicit_path() {
        let missing =
            std::env::temp_dir().join(format!("doubao-ui-missing-{}.toml", std::process::id()));
        let _ = std::fs::remove_file(&missing);
        assert!(resolve_config(Some(&missing), false).is_err());
        assert!(resolve_config(Some(&missing), true).is_err());
    }

    #[test]
    fn resolve_config_loads_explicit_file() {
        let dir =
            std::env::temp_dir().join(format!("doubao-ui-config-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("应能创建临时目录");
        let path = dir.join("doubao-speech.toml");
        let cfg = BridgeConfig {
            port: 19123,
            ..BridgeConfig::default()
        };
        cfg.save(&path).expect("应能写入测试配置");
        let (found_path, loaded) = resolve_config(Some(&path), false).expect("应能加载显式配置");
        assert_eq!(found_path, path);
        assert_eq!(loaded, cfg);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
