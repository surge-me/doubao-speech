//! 应用状态、侧栏外壳、后台任务通道与主循环。
//!
//! 线程模型：耗时的服务操作、状态轮询、日志读取、识别与保存都在后台线程执行，
//! 结果经 `std::sync::mpsc` 回传，在主线程 `logic()` 里应用到 [`App`]。

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use doubao_core::config::BridgeConfig;
use doubao_ctl::service::{self, ServiceStatus};
use egui::{Align, Frame, Label, Layout, Margin, RichText, Stroke, Ui, Vec2};

use crate::pages_settings::{SavedConfig, SettingsForm, save_config_with_backup};
use crate::pages_test::TranscribeState;
use crate::theme::{self, Theme};

/// 左侧导航的四个页面。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Page {
    Overview,
    Settings,
    Test,
    Logs,
}

impl Page {
    pub const ALL: [Page; 4] = [Page::Overview, Page::Settings, Page::Test, Page::Logs];

    /// `--smoke-page` 页面名 → 页面。
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "overview" => Some(Self::Overview),
            "settings" => Some(Self::Settings),
            "test" => Some(Self::Test),
            "logs" => Some(Self::Logs),
            _ => None,
        }
    }

    pub fn nav_label(self) -> &'static str {
        match self {
            Self::Overview => "概览",
            Self::Settings => "设置",
            Self::Test => "测试",
            Self::Logs => "日志",
        }
    }

    pub fn title(self) -> &'static str {
        self.nav_label()
    }

    pub fn subtitle(self) -> &'static str {
        match self {
            Self::Overview => "复制接入信息，查看本地服务状态、设备号与文件位置",
            Self::Settings => "编辑桥服务配置；保存前自动备份原文件",
            Self::Test => "选择一个音频文件（wav / webm / mp4 / m4a），直接调用核心客户端识别一次",
            Self::Logs => "查看桥服务日志文件末尾 40 行",
        }
    }

    pub fn icon(self) -> theme::Icon {
        match self {
            Self::Overview => theme::Icon::Home,
            Self::Settings => theme::Icon::Sliders,
            Self::Test => theme::Icon::Mic,
            Self::Logs => theme::Icon::List,
        }
    }
}

/// 概览页的服务操作。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ServiceAction {
    Start,
    Stop,
    Restart,
}

impl ServiceAction {
    fn label(self) -> &'static str {
        match self {
            Self::Start => "启动",
            Self::Stop => "停止",
            Self::Restart => "重启",
        }
    }
}

/// 设备号与来源摘要（概览页展示）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceSummary {
    pub id: String,
    pub source: String,
    pub available: bool,
}

/// 后台任务回传结果。
pub(crate) enum TaskResult {
    Status(Result<ServiceStatus, String>),
    ServiceAction {
        label: &'static str,
        outcome: Result<String, String>,
        status: Result<ServiceStatus, String>,
    },
    Logs(Result<Vec<String>, String>),
    Transcribe(Result<doubao_core::client::Transcription, String>),
    Saved(Result<Box<SavedConfig>, String>),
}

/// 顶部临时横幅（成功/失败提示，数秒后消失）。
pub struct Banner {
    pub text: String,
    pub is_error: bool,
    pub expires_at: Instant,
}

pub struct App {
    pub(crate) config_path: PathBuf,
    pub(crate) cfg: BridgeConfig,
    pub(crate) theme: Theme,
    pub(crate) page: Page,
    pub(crate) banner: Option<Banner>,
    pub(crate) status: Option<Result<ServiceStatus, String>>,
    pub(crate) device: DeviceSummary,
    pub(crate) last_poll: f64,
    pub(crate) poll_inflight: bool,
    pub(crate) busy: Option<String>,
    pub(crate) logs: Option<Result<Vec<String>, String>>,
    pub(crate) logs_inflight: bool,
    pub(crate) form: SettingsForm,
    pub(crate) transcribe: TranscribeState,
    pub(crate) action_tx: Sender<TaskResult>,
    pub(crate) action_rx: Receiver<TaskResult>,
    pub(crate) smoke: Option<crate::Smoke>,
    pub(crate) tray: Option<crate::tray::TrayHandle>,
    pub(crate) quitting: bool,
    /// 单实例锁守卫：退出时由 Drop 删除 `ui.lock`。
    pub(crate) _instance: Option<crate::instance::InstanceGuard>,
}

impl App {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        config_path: PathBuf,
        cfg: BridgeConfig,
        theme: Theme,
        page: Page,
        smoke: Option<crate::Smoke>,
        instance: Option<crate::instance::InstanceGuard>,
    ) -> Self {
        theme.apply(&cc.egui_ctx);
        let device = device_summary(&cfg);
        let form = SettingsForm::from_config(&cfg);
        let (action_tx, action_rx) = mpsc::channel();
        let tray = if smoke.is_some() {
            None
        } else {
            crate::tray::create_tray()
        };
        let mut app = Self {
            config_path,
            cfg,
            theme,
            page,
            banner: None,
            status: None,
            device,
            last_poll: f64::NEG_INFINITY,
            poll_inflight: false,
            busy: None,
            logs: None,
            logs_inflight: false,
            form,
            transcribe: TranscribeState::default(),
            action_tx,
            action_rx,
            smoke,
            tray,
            quitting: false,
            _instance: instance,
        };
        let ctx = cc.egui_ctx.clone();
        app.spawn_status_poll(&ctx);
        if page == Page::Logs {
            app.spawn_logs_load(&ctx);
        }
        app
    }

    pub(crate) fn set_banner(
        &mut self,
        _ctx: &egui::Context,
        text: impl Into<String>,
        is_error: bool,
    ) {
        self.banner = Some(Banner {
            text: text.into(),
            is_error,
            expires_at: Instant::now() + Duration::from_secs(5),
        });
    }

    /// 在后台线程查询服务状态；已在查询中则跳过。
    pub(crate) fn spawn_status_poll(&mut self, ctx: &egui::Context) {
        if self.poll_inflight {
            return;
        }
        self.poll_inflight = true;
        self.last_poll = ctx.input(|i| i.time);
        let cfg = self.cfg.clone();
        let path = self.config_path.clone();
        let tx = self.action_tx.clone();
        let ctx_bg = ctx.clone();
        std::thread::spawn(move || {
            let status = catch(|| service::service_status(&path, &cfg));
            let _ = tx.send(TaskResult::Status(status));
            ctx_bg.request_repaint();
        });
        ctx.request_repaint();
    }

    /// 后台读取日志末尾 40 行；已在读取中则跳过。
    pub(crate) fn spawn_logs_load(&mut self, ctx: &egui::Context) {
        if self.logs_inflight {
            return;
        }
        self.logs_inflight = true;
        let cfg = self.cfg.clone();
        let path = self.config_path.clone();
        let tx = self.action_tx.clone();
        let ctx_bg = ctx.clone();
        std::thread::spawn(move || {
            let lines = catch(|| service::tail_log(&cfg, &path, 40));
            let _ = tx.send(TaskResult::Logs(lines));
            ctx_bg.request_repaint();
        });
        ctx.request_repaint();
    }

    /// 后台执行启动/停止/重启，随后刷新一次服务状态。
    pub(crate) fn spawn_service_action(&mut self, ctx: &egui::Context, action: ServiceAction) {
        if self.busy.is_some() {
            return;
        }
        let label = action.label();
        self.busy = Some(label.to_string());
        let cfg = self.cfg.clone();
        let path = self.config_path.clone();
        let tx = self.action_tx.clone();
        let ctx_bg = ctx.clone();
        std::thread::spawn(move || {
            let outcome = catch(|| match action {
                ServiceAction::Start => service::start_service(&path, &cfg)
                    .map(|_| "服务已启动".to_string())
                    .map_err(|e| e.to_string()),
                ServiceAction::Stop => service::stop_service(&path, &cfg)
                    .map(|stopped| {
                        if stopped {
                            "服务已停止"
                        } else {
                            "服务未在运行"
                        }
                        .to_string()
                    })
                    .map_err(|e| e.to_string()),
                ServiceAction::Restart => service::restart_service(&path, &cfg)
                    .map(|_| "服务已重启".to_string())
                    .map_err(|e| e.to_string()),
            })
            .and_then(|inner| inner);
            let status = catch(|| service::service_status(&path, &cfg));
            let _ = tx.send(TaskResult::ServiceAction {
                label,
                outcome,
                status,
            });
            ctx_bg.request_repaint();
        });
        ctx.request_repaint();
    }

    /// 后台用当前配置识别一个音频文件（wav / webm / mp4）。
    pub(crate) fn spawn_transcribe(&mut self, ctx: &egui::Context, wav: PathBuf) {
        if self.transcribe.running {
            return;
        }
        self.transcribe.running = true;
        self.transcribe.result = None;
        self.transcribe.wav = Some(wav.clone());
        let cfg = self.cfg.clone();
        let tx = self.action_tx.clone();
        let ctx_bg = ctx.clone();
        std::thread::spawn(move || {
            let result = catch(|| service::run_transcribe(&cfg, &wav))
                .and_then(|inner| inner.map_err(|e| e.to_string()));
            let _ = tx.send(TaskResult::Transcribe(result));
            ctx_bg.request_repaint();
        });
        ctx.request_repaint();
    }

    /// 后台保存配置：校验表单 → 备份原文件 → 写回 TOML。
    pub(crate) fn spawn_save_config(&mut self, ctx: &egui::Context) {
        if self.busy.is_some() {
            return;
        }
        let cfg = match self.form.to_config() {
            Ok(cfg) => cfg,
            Err(e) => {
                self.set_banner(ctx, format!("无法保存：{e}"), true);
                return;
            }
        };
        let path = self.config_path.clone();
        self.busy = Some("保存配置".to_string());
        let tx = self.action_tx.clone();
        let ctx_bg = ctx.clone();
        std::thread::spawn(move || {
            let result = catch(|| save_config_with_backup(&path, &cfg))
                .and_then(|inner| inner.map(Box::new).map_err(|e| e.to_string()));
            let _ = tx.send(TaskResult::Saved(result));
            ctx_bg.request_repaint();
        });
        ctx.request_repaint();
    }

    /// 从磁盘重新加载配置并重置表单（丢弃未保存修改）。
    pub(crate) fn reload_config(&mut self, ctx: &egui::Context) {
        match BridgeConfig::load_or_default(&self.config_path) {
            Ok(cfg) => {
                self.cfg = cfg.clone();
                self.form = SettingsForm::from_config(&cfg);
                self.device = device_summary(&cfg);
                self.status = None;
                self.set_banner(
                    ctx,
                    format!("已重新加载配置：{}", self.config_path.display()),
                    false,
                );
                self.spawn_status_poll(ctx);
                if self.page == Page::Logs {
                    self.logs = None;
                    self.spawn_logs_load(ctx);
                }
            }
            Err(e) => self.set_banner(ctx, format!("重新加载配置失败：{e}"), true),
        }
    }

    pub(crate) fn set_page(&mut self, ctx: &egui::Context, page: Page) {
        if self.page == page {
            return;
        }
        self.page = page;
        match page {
            Page::Logs => {
                self.logs = None;
                self.spawn_logs_load(ctx);
            }
            Page::Overview => self.spawn_status_poll(ctx),
            Page::Settings | Page::Test => {}
        }
        ctx.request_repaint();
    }

    fn apply_result(&mut self, ctx: &egui::Context, result: TaskResult) {
        match result {
            TaskResult::Status(status) => {
                self.poll_inflight = false;
                self.status = Some(status);
            }
            TaskResult::ServiceAction {
                label,
                outcome,
                status,
            } => {
                self.busy = None;
                self.poll_inflight = false;
                self.status = Some(status);
                match outcome {
                    Ok(msg) => self.set_banner(ctx, format!("{label}：{msg}"), false),
                    Err(e) => self.set_banner(ctx, format!("{label} 失败：{e}"), true),
                }
            }
            TaskResult::Logs(lines) => {
                self.logs_inflight = false;
                self.logs = Some(lines);
            }
            TaskResult::Transcribe(result) => {
                self.transcribe.running = false;
                let (text, is_error) = match &result {
                    Ok(t) if t.final_result => (
                        format!(
                            "识别完成：{} 字，耗时 {} ms",
                            t.text.chars().count(),
                            t.elapsed_ms
                        ),
                        false,
                    ),
                    Ok(t) => (
                        format!(
                            "未拿到最终结果，已回落为最后一次增量文本（耗时 {} ms）",
                            t.elapsed_ms
                        ),
                        true,
                    ),
                    Err(e) => (format!("识别失败：{e}"), true),
                };
                self.set_banner(ctx, text, is_error);
                self.transcribe.result = Some(result);
            }
            TaskResult::Saved(result) => {
                self.busy = None;
                match result {
                    Ok(saved) => {
                        self.cfg = saved.cfg.clone();
                        self.device = device_summary(&self.cfg);
                        self.form = SettingsForm::from_config(&self.cfg);
                        let backup = saved.backup.as_ref().map_or_else(
                            || "原文件不存在，未备份".to_string(),
                            |p| p.display().to_string(),
                        );
                        self.set_banner(ctx, format!("已保存配置（备份：{backup}）"), false);
                        self.status = None;
                        self.spawn_status_poll(ctx);
                        if self.page == Page::Logs {
                            self.logs = None;
                            self.spawn_logs_load(ctx);
                        }
                    }
                    Err(e) => self.set_banner(ctx, format!("保存配置失败：{e}"), true),
                }
            }
        }
    }

    fn tick(&mut self, ctx: &egui::Context) {
        if self.smoke.is_some() {
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaintWhileHidden);
            ctx.request_repaint();
        }
        let now = ctx.input(|i| i.time);
        let expired = self
            .banner
            .as_ref()
            .is_some_and(|b| Instant::now() >= b.expires_at);
        if expired {
            self.banner = None;
        }
        let viewport = ctx.input(|i| i.viewport().clone());
        // 获得焦点或可见时轮询；自检截图时窗口通常在后台，也要轮询以反映真实服务状态。
        let active = self.smoke.is_some()
            || viewport.focused.unwrap_or(true)
            || viewport.visible().unwrap_or(true);
        if active && self.busy.is_none() && !self.poll_inflight && now - self.last_poll >= 1.0 {
            self.spawn_status_poll(ctx);
        }
        let delay = if self.banner.is_some() {
            0.1
        } else if self.busy.is_some() || self.transcribe.running {
            0.2
        } else {
            1.0
        };
        ctx.request_repaint_after(Duration::from_secs_f32(delay));
    }

    fn sidebar_status(&self) -> (String, egui::Color32, egui::Color32) {
        let theme = &self.theme;
        match &self.status {
            Some(Ok(status)) if status.running && status.health => {
                ("服务运行中".to_string(), theme.success, theme.ink)
            }
            Some(Ok(status)) if status.running => (
                "服务运行中 · health 异常".to_string(),
                theme.accent,
                theme.text_secondary,
            ),
            Some(Ok(_)) => (
                "服务已停止".to_string(),
                theme.text_weak,
                theme.text_secondary,
            ),
            Some(Err(_)) => (
                "状态检测失败".to_string(),
                theme.danger,
                theme.text_secondary,
            ),
            None => (
                "正在检测服务…".to_string(),
                theme.accent,
                theme.text_secondary,
            ),
        }
    }

    fn show_sidebar(&mut self, ui: &mut Ui) {
        let theme = self.theme.clone();
        let (status_text, dot_color, status_color) = self.sidebar_status();
        let short_path = short_config_path(&self.config_path);
        let full_path = self.config_path.display().to_string();
        let current = self.page;
        let status_tip = "本地桥服务状态，每 1 秒检查一次。运行中表示 doubao-server 已启动，可响应 /v1/audio/transcriptions";
        let frame = Frame::new()
            .fill(theme.sidebar)
            .inner_margin(Margin::symmetric(12, 14));
        let mut clicked: Option<Page> = None;
        let panel = egui::Panel::left("doubao-sidebar")
            .exact_size(260.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(frame)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.add(Label::new(theme::bold("Doubao Speech", 16.0, theme.ink)));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let version = format!("v{}", env!("CARGO_PKG_VERSION"));
                        ui.add(Label::new(
                            RichText::new(version)
                                .size(12.0)
                                .color(theme.text_secondary),
                        ));
                    });
                });
                ui.add_space(18.0);
                for page in Page::ALL {
                    let resp = theme::nav_item(ui, &theme, page, current == page);
                    let resp = theme::tip(resp, &theme, page.subtitle());
                    if resp.clicked() {
                        clicked = Some(page);
                    }
                    ui.add_space(2.0);
                }
                ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    let path_label = ui.add(Label::new(
                        RichText::new(&short_path).size(11.0).color(theme.text_weak),
                    ));
                    theme::tip(
                        path_label,
                        &theme,
                        format!("当前使用的配置文件完整路径：{full_path}"),
                    );
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        let dot = theme::status_dot(ui, dot_color, 8.0);
                        theme::tip(dot, &theme, status_tip);
                        let text = RichText::new(&status_text).size(12.0).color(status_color);
                        let label = ui.add(Label::new(text));
                        theme::tip(label, &theme, status_tip);
                    });
                });
            });
        let rect = panel.response.rect;
        ui.painter().vline(
            rect.right() - 0.5,
            rect.y_range(),
            Stroke::new(1.0, theme.line),
        );
        if let Some(page) = clicked {
            let ctx = ui.ctx().clone();
            self.set_page(&ctx, page);
        }
    }

    fn show_content(&mut self, ui: &mut Ui) {
        let theme = self.theme.clone();
        let page = self.page;
        let frame = Frame::new().fill(theme.surface);
        egui::CentralPanel::default().frame(frame).show(ui, |ui| {
            egui::ScrollArea::vertical()
                .id_salt(("page-content", page))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    let avail = ui.available_width();
                    let col_w = 760.0_f32.min(avail - 96.0).max(320.0);
                    let left = ((avail - col_w) * 0.5).max(0.0);
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        ui.add_space(left);
                        let column = Vec2::new(col_w, 0.0);
                        let layout = Layout::top_down(Align::LEFT);
                        ui.allocate_ui_with_layout(column, layout, |ui| {
                            ui.set_width(col_w);
                            ui.push_id(page, |ui| {
                                ui.add_space(36.0);
                                if let Some(banner) = &self.banner {
                                    theme::banner_widget(ui, &theme, &banner.text, banner.is_error);
                                    ui.add_space(16.0);
                                }
                                theme::page_header_with(
                                    ui,
                                    &theme,
                                    page.title(),
                                    page.subtitle(),
                                    |ui| self.page_actions(ui),
                                );
                                match page {
                                    Page::Overview => self.show_overview(ui),
                                    Page::Settings => self.show_settings(ui),
                                    Page::Test => self.show_test(ui),
                                    Page::Logs => self.show_logs(ui),
                                }
                                ui.add_space(48.0);
                            });
                        });
                    });
                });
        });
    }

    fn page_actions(&mut self, ui: &mut Ui) {
        match self.page {
            Page::Overview => {}
            Page::Settings => self.settings_actions(ui),
            Page::Test => self.test_actions(ui),
            Page::Logs => self.logs_actions(ui),
        }
    }

    /// `--smoke-render` 就绪判据：初始状态（与日志页的日志）已回传，成功或失败都算就绪。
    pub(crate) fn smoke_ready(&self) -> bool {
        let status_ok = self.status.is_some();
        let logs_ok = self.page != Page::Logs || self.logs.is_some();
        status_ok && logs_ok
    }

    fn drive_smoke(&mut self, ctx: &egui::Context) {
        if !self.smoke_ready() {
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaintWhileHidden);
            ctx.request_repaint();
            return;
        }
        let Some(smoke) = &mut self.smoke else {
            return;
        };
        if let Some(result) = smoke.tick(ctx) {
            match result {
                Ok(()) => {
                    println!("doubao-speech-ui: 截图已写入 {}", smoke.output.display());
                    std::process::exit(0);
                }
                Err(e) => {
                    eprintln!("doubao-speech-ui: 截图失败：{e}");
                    std::process::exit(1);
                }
            }
        }
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        while let Ok(result) = self.action_rx.try_recv() {
            self.apply_result(ctx, result);
        }
        self.tick(ctx);
        crate::tray::desktop_logic(self, ctx);
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.show_sidebar(ui);
        self.show_content(ui);
        self.drive_smoke(ui.ctx());
    }
}

/// 设备号与来源（只读查看，不创建文件）：配置里的 `device_id` 优先，留空时用本地随机生成的设备号。
fn device_summary(cfg: &BridgeConfig) -> DeviceSummary {
    use doubao_core::device::DeviceIdState;
    match doubao_core::device::inspect_device_id(cfg) {
        DeviceIdState::Config(id) => DeviceSummary {
            id,
            source: "配置文件 device_id".to_string(),
            available: true,
        },
        DeviceIdState::LocalRandom(id) => DeviceSummary {
            id,
            source: "本地随机（%APPDATA%\\doubao-speech\\device_id.txt）".to_string(),
            available: true,
        },
        DeviceIdState::NotGenerated => DeviceSummary {
            id: "（未生成）".to_string(),
            source: "本地随机：首次识别时生成（%APPDATA%\\doubao-speech\\device_id.txt）"
                .to_string(),
            available: true,
        },
        DeviceIdState::Invalid(err) => DeviceSummary {
            id: "（不可用）".to_string(),
            source: err,
            available: false,
        },
    }
}

/// 在后台线程里执行 `f`，把 panic（例如尚未实现的 `todo!()`）转成错误字符串，避免拖垮界面。
pub(crate) fn catch<T>(f: impl FnOnce() -> T) -> Result<T, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).map_err(|payload| {
        let text = payload
            .downcast_ref::<&str>()
            .map(|s| (*s).to_string())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "未知 panic".to_string());
        format!("内部错误：{text}")
    })
}

/// 侧栏底部显示的配置路径缩写：只保留最后两段。
pub(crate) fn short_config_path(path: &std::path::Path) -> String {
    let parts: Vec<String> = path
        .components()
        .filter_map(|c| match c {
            std::path::Component::Normal(name) => Some(name.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect();
    let len = parts.len();
    match len {
        0 => path.display().to_string(),
        1 => parts[0].clone(),
        _ => format!("{}/{}", parts[len - 2], parts[len - 1]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_config_path_keeps_last_two_segments() {
        let p = std::path::Path::new;
        assert_eq!(
            short_config_path(p("config/doubao-speech.toml")),
            "config/doubao-speech.toml"
        );
        assert_eq!(short_config_path(p("/a/b/c/doubao.toml")), "c/doubao.toml");
        assert_eq!(short_config_path(p("doubao.toml")), "doubao.toml");
    }

    #[test]
    fn smoke_page_names_map_to_pages() {
        assert_eq!(Page::from_name("overview"), Some(Page::Overview));
        assert_eq!(Page::from_name("settings"), Some(Page::Settings));
        assert_eq!(Page::from_name("test"), Some(Page::Test));
        assert_eq!(Page::from_name("logs"), Some(Page::Logs));
        assert_eq!(Page::from_name("bogus"), None);
        assert_eq!(Page::ALL.len(), 4);
    }

    #[test]
    fn device_summary_prefers_config_device_id() {
        let cfg = BridgeConfig {
            device_id: " 123456789 ".to_string(),
            ..BridgeConfig::default()
        };
        let summary = device_summary(&cfg);
        assert_eq!(summary.id, "123456789");
        assert_eq!(summary.source, "配置文件 device_id");
        assert!(summary.available);
    }

    #[test]
    fn device_summary_rejects_non_numeric_config_device_id() {
        let cfg = BridgeConfig {
            device_id: "cfg-device".to_string(),
            ..BridgeConfig::default()
        };
        let summary = device_summary(&cfg);
        assert!(!summary.available);
        assert!(summary.source.contains("device_id"), "{}", summary.source);
    }
}
