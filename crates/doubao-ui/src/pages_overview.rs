//! 概览页：接入信息（接口地址 / API Key / 模型，一键复制）、服务状态、设备号与来源、启动/停止/重启/刷新。

use doubao_ctl::service::ServiceStatus;
use egui::{Label, RichText, Ui};

use crate::app::{App, ServiceAction};
use crate::theme;

const STATUS_TIP: &str = "本地桥服务当前是否在运行：运行中表示 PID 文件指向的进程存活且 /health 正常；每 1 秒自动检测一次";
const PID_TIP: &str = "桥服务进程号，来自运行目录里的 doubao-server.pid；未运行时显示 —";
const PORT_TIP: &str = "桥服务监听端口，来自配置文件 port（或当前运行中的实际端口）";
const HEALTH_TIP: &str = "对 /health 做 HTTP GET 的结果：正常表示返回 200 且含 ok:true";
const ADDR_TIP: &str =
    "OpenAI 风格接口地址（客户端再拼 /audio/transcriptions）；点「复制」写入剪贴板";
const KEY_TIP: &str =
    "服务端不校验 API Key（Authorization 头可有可无、任意值均可）；客户端要求必填时填它";
const MODEL_TIP: &str = "填到客户端的 model 字段；/v1/models 只列出这一个模型";
const COPY_ALL_TIP: &str =
    "一次复制 base_url / api_key / model 三行，粘贴到客户端配置或聊天里直接可用";
const DEVICE_TIP: &str = "握手 x-tt-e-k 头使用的设备号；配置 device_id 留空时本地随机生成（%APPDATA%\\doubao-speech\\device_id.txt）";
const SOURCE_TIP: &str =
    "配置文件 device_id 优先；留空时用本地随机生成的设备号（不复用输入法设备号）";
const OP_TIP: &str = "启动、停止或重启本地桥服务；操作在后台执行，期间按钮暂时禁用";

impl App {
    pub(crate) fn show_overview(&mut self, ui: &mut Ui) {
        let theme = self.theme.clone();
        let ctx = ui.ctx().clone();
        let busy = self.busy.is_some();
        let busy_note = self
            .busy
            .as_ref()
            .map(|b| format!("正在执行：{b}…，完成后可操作"));
        let snapshot = self.status.clone();
        let cfg = self.cfg.clone();
        let device = self.device.clone();
        let config_path = self.config_path.display().to_string();
        let log_path = self.cfg.log_path(&self.config_path).display().to_string();

        let svc: Option<ServiceStatus> = match &snapshot {
            Some(Ok(status)) => Some(status.clone()),
            _ => None,
        };
        let (status_text, dot_color, status_color) = match &snapshot {
            None => ("正在检测…".to_string(), theme.accent, theme.text_secondary),
            Some(Err(e)) => (format!("检测失败：{e}"), theme.danger, theme.text_secondary),
            Some(Ok(status)) if status.running => ("运行中".to_string(), theme.success, theme.ink),
            Some(Ok(status)) if status.health => (
                "health 正常（未找到 PID）".to_string(),
                theme.accent,
                theme.text_secondary,
            ),
            Some(Ok(_)) => ("已停止".to_string(), theme.text_weak, theme.text_secondary),
        };
        let running = svc.as_ref().is_some_and(|s| s.running || s.health);
        let pid_text = svc
            .as_ref()
            .and_then(|s| s.pid)
            .map_or_else(|| "—".to_string(), |p| p.to_string());
        let port_text = svc
            .as_ref()
            .map(|s| s.port)
            .filter(|p| *p != 0)
            .unwrap_or(cfg.port)
            .to_string();
        let base_url = svc
            .as_ref()
            .map(|s| s.base_url.clone())
            .filter(|u| !u.is_empty())
            .unwrap_or_else(|| cfg.base_url());
        let health_badge = svc.as_ref().map(|s| {
            if s.health {
                ("正常", theme.success)
            } else {
                ("异常", theme.danger)
            }
        });
        let busy_desc = self.busy.as_ref().map_or_else(
            || "启动、停止或重启本地桥服务".to_string(),
            |b| format!("正在执行：{b}…"),
        );
        let openai_base = doubao_core::api::openai_base_url(&base_url);
        let api_key = doubao_core::api::PLACEHOLDER_API_KEY;
        let model_id = doubao_core::api::MODEL_ID;
        let snippet = doubao_core::api::access_snippet(&base_url);
        let mut copy_target: Option<(String, String)> = None;

        theme::section_header(ui, &theme, "接入信息", |_| ());
        theme::row_tip(
            ui,
            &theme,
            "接口地址",
            "填到客户端的 base_url（OpenAI 风格）",
            None,
            ADDR_TIP,
            420.0,
            |ui| {
                let copy = theme::secondary_button(ui, "复制", &theme);
                if theme::tip(copy, &theme, ADDR_TIP).clicked() {
                    copy_target = Some((
                        openai_base.clone(),
                        format!("已复制接口地址：{openai_base}"),
                    ));
                }
                ui.add_space(8.0);
                let resp = ui.add(Label::new(theme::mono_value(&theme, &openai_base)).truncate());
                theme::tip(resp, &theme, format!("接口地址：{openai_base}"));
            },
        );
        theme::row_tip(
            ui,
            &theme,
            "API Key",
            "任意值均可（服务端不校验）",
            None,
            KEY_TIP,
            420.0,
            |ui| {
                let copy = theme::secondary_button(ui, "复制", &theme);
                if theme::tip(copy, &theme, KEY_TIP).clicked() {
                    copy_target = Some((api_key.to_string(), format!("已复制 API Key：{api_key}")));
                }
                ui.add_space(8.0);
                let resp = ui.add(Label::new(theme::mono_value(&theme, api_key)).truncate());
                theme::tip(resp, &theme, KEY_TIP);
            },
        );
        theme::row_tip(
            ui,
            &theme,
            "模型",
            "填到客户端的 model",
            None,
            MODEL_TIP,
            420.0,
            |ui| {
                let copy = theme::secondary_button(ui, "复制", &theme);
                if theme::tip(copy, &theme, MODEL_TIP).clicked() {
                    copy_target = Some((model_id.to_string(), format!("已复制模型：{model_id}")));
                }
                ui.add_space(8.0);
                let resp = ui.add(Label::new(theme::mono_value(&theme, model_id)).truncate());
                theme::tip(resp, &theme, MODEL_TIP);
            },
        );
        theme::row_tip(
            ui,
            &theme,
            "一键复制",
            "base_url / api_key / model 三行",
            None,
            COPY_ALL_TIP,
            420.0,
            |ui| {
                let btn = theme::primary_button(ui, "复制接入信息", &theme);
                if theme::tip(btn, &theme, COPY_ALL_TIP).clicked() {
                    copy_target = Some((
                        snippet.clone(),
                        "已复制接入信息（base_url / api_key / model）".to_string(),
                    ));
                }
            },
        );

        theme::section_header(ui, &theme, "本地服务", |_| ());
        theme::row_tip(ui, &theme, "状态", "", None, STATUS_TIP, 320.0, |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let label = ui.add(Label::new(
                RichText::new(&status_text).size(13.0).color(status_color),
            ));
            theme::tip(label, &theme, STATUS_TIP);
            let dot = theme::status_dot(ui, dot_color, 8.0);
            theme::tip(dot, &theme, STATUS_TIP);
        });
        theme::row_tip(ui, &theme, "PID", "", None, PID_TIP, 320.0, |ui| {
            let resp = ui.add(Label::new(theme::mono_value(&theme, &pid_text)));
            theme::tip(resp, &theme, PID_TIP);
        });
        theme::row_tip(ui, &theme, "端口", "", None, PORT_TIP, 320.0, |ui| {
            let resp = ui.add(Label::new(theme::mono_value(&theme, &port_text)));
            theme::tip(resp, &theme, PORT_TIP);
        });
        theme::row_tip(
            ui,
            &theme,
            "health",
            "",
            None,
            HEALTH_TIP,
            320.0,
            |ui| match health_badge {
                Some((text, color)) => {
                    let resp = theme::badge(ui, &theme, text, color);
                    theme::tip(resp, &theme, HEALTH_TIP);
                }
                None => {
                    let resp = ui.add(Label::new(theme::value(&theme, "—")));
                    theme::tip(resp, &theme, HEALTH_TIP);
                }
            },
        );
        let mut action: Option<ServiceAction> = None;
        let mut refresh = false;
        theme::row_tip(
            ui,
            &theme,
            "服务操作",
            &busy_desc,
            None,
            OP_TIP,
            360.0,
            |ui| {
                ui.add_enabled_ui(!busy, |ui| {
                    let with_busy = |normal: &str| match &busy_note {
                        Some(note) => format!("{normal}（{note}）"),
                        None => normal.to_string(),
                    };
                    let refresh_btn = theme::secondary_button(ui, "刷新", &theme);
                    if theme::tip(
                        refresh_btn,
                        &theme,
                        with_busy("立即重新检查服务状态（PID 与 /health）"),
                    )
                    .clicked()
                    {
                        refresh = true;
                    }
                    let restart = theme::secondary_button(ui, "重启", &theme);
                    if theme::tip(
                        restart,
                        &theme,
                        with_busy("停止后重新启动本地桥服务；改了监听端口后用它生效"),
                    )
                    .clicked()
                    {
                        action = Some(ServiceAction::Restart);
                    }
                    let stop = if running {
                        theme::danger_button(ui, "停止", &theme)
                    } else {
                        theme::secondary_button(ui, "停止", &theme)
                    };
                    if theme::tip(
                        stop,
                        &theme,
                        with_busy("停止本地桥服务：结束 PID 文件指向的进程并清理 PID 文件"),
                    )
                    .clicked()
                    {
                        action = Some(ServiceAction::Stop);
                    }
                    let start = if running {
                        theme::secondary_button(ui, "启动", &theme)
                    } else {
                        theme::primary_button(ui, "启动", &theme)
                    };
                    if theme::tip(
                        start,
                        &theme,
                        with_busy("启动本地桥服务（doubao-server），并等待 /health 通过"),
                    )
                    .clicked()
                    {
                        action = Some(ServiceAction::Start);
                    }
                });
            },
        );

        theme::section_header(ui, &theme, "设备", |_| ());
        let device_color = if device.available {
            theme.ink
        } else {
            theme.danger
        };
        theme::row_tip(
            ui,
            &theme,
            "设备号",
            "握手时放在 x-tt-e-k 头里（device_id + \"+W\"）",
            None,
            DEVICE_TIP,
            360.0,
            |ui| {
                let text = RichText::new(&device.id)
                    .monospace()
                    .size(12.5)
                    .color(device_color);
                let resp = ui.add(Label::new(text).truncate());
                theme::tip(resp, &theme, format!("设备号：{}", device.id));
            },
        );
        theme::row_tip(
            ui,
            &theme,
            "来源",
            "设备号从哪里读取",
            None,
            SOURCE_TIP,
            360.0,
            |ui| {
                let resp = ui.add(Label::new(theme::value(&theme, &device.source)).wrap());
                theme::tip(resp, &theme, &device.source);
            },
        );

        theme::section_header(ui, &theme, "文件位置", |_| ());
        let config_tip = format!("配置文件完整路径：{config_path}");
        theme::row_tip(
            ui,
            &theme,
            "配置文件",
            "桥服务运行配置（TOML）",
            None,
            &config_tip,
            400.0,
            |ui| {
                let resp = ui.add(Label::new(theme::mono_value(&theme, &config_path)).truncate());
                theme::tip(resp, &theme, &config_tip);
            },
        );
        let log_tip = format!("日志文件完整路径：{log_path}");
        theme::row_tip(
            ui,
            &theme,
            "日志文件",
            "相对配置文件目录解析",
            None,
            &log_tip,
            400.0,
            |ui| {
                let resp = ui.add(Label::new(theme::mono_value(&theme, &log_path)).truncate());
                theme::tip(resp, &theme, &log_tip);
            },
        );

        if let Some((text, message)) = copy_target {
            ui.ctx().copy_text(text);
            self.set_banner(&ctx, message, false);
        }
        if refresh {
            self.status = None;
            self.spawn_status_poll(&ctx);
        }
        if let Some(action) = action {
            self.spawn_service_action(&ctx, action);
        }
    }
}
