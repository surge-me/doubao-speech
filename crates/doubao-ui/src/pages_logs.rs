//! 日志页：`tail_log` 末尾 40 行 + 刷新。

use egui::{Label, RichText, Ui};

use crate::app::App;
use crate::theme;

const LOG_LINES: usize = 40;

fn is_problem_line(line: &str) -> bool {
    let upper = line.to_ascii_uppercase();
    upper.contains("ERROR")
        || upper.contains("WARN")
        || upper.contains("PANIC")
        || line.contains("失败")
}

impl App {
    /// 页头操作栏：次按钮「刷新」。
    pub(crate) fn logs_actions(&mut self, ui: &mut Ui) {
        let theme = self.theme.clone();
        let ctx = ui.ctx().clone();
        let busy = self.logs_inflight;
        let tip_text = format!("重新读取日志文件末尾 {LOG_LINES} 行；只读，不会改动文件");
        if theme::header_button(
            ui,
            &theme,
            "刷新",
            theme::ButtonKind::Secondary,
            !busy,
            &tip_text,
        ) {
            self.logs = None;
            self.spawn_logs_load(&ctx);
        }
    }

    pub(crate) fn show_logs(&mut self, ui: &mut Ui) {
        let theme = self.theme.clone();
        let log_path = self.cfg.log_path(&self.config_path).display().to_string();
        ui.add_space(20.0);
        let path_resp = ui.add(Label::new(theme::mono_value(&theme, &log_path)).truncate());
        theme::tip(path_resp, &theme, format!("日志文件完整路径：{log_path}"));

        let lines = match &self.logs {
            None => {
                theme::section_header(ui, &theme, "最近日志", |_| ());
                theme::row(
                    ui,
                    &theme,
                    "正在读取…",
                    "正在读取日志文件末尾，稍等片刻",
                    None,
                    0.0,
                    |_| (),
                );
                return;
            }
            Some(Err(e)) => {
                theme::section_header(ui, &theme, "最近日志", |_| ());
                let desc = format!("读取日志失败：{e}");
                theme::row(ui, &theme, "读取失败", &desc, None, 0.0, |_| ());
                return;
            }
            Some(Ok(lines)) => lines,
        };
        let title = format!("末尾 {LOG_LINES} 行（共 {} 行）", lines.len());
        theme::section_header(ui, &theme, &title, |_| ());
        if lines.is_empty() {
            theme::row(
                ui,
                &theme,
                "暂无日志",
                "日志文件不存在或还没有写入内容",
                None,
                0.0,
                |_| (),
            );
            return;
        }
        let frame = egui::Frame::new()
            .fill(theme.field)
            .stroke(egui::Stroke::new(1.0, theme.line))
            .corner_radius(egui::CornerRadius::same(8))
            .inner_margin(egui::Margin::symmetric(12, 10));
        frame.show(ui, |ui| {
            ui.set_width(ui.available_width());
            for line in lines {
                let color = if is_problem_line(line) {
                    theme.danger
                } else {
                    theme.ink
                };
                let text = RichText::new(line).monospace().size(12.5).color(color);
                ui.add(Label::new(text).wrap().selectable(true));
                ui.add_space(2.0);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn problem_lines_are_highlighted() {
        assert!(is_problem_line("[12:00:00] ERROR upstream failed"));
        assert!(is_problem_line("panic at something"));
        assert!(is_problem_line("请求失败"));
        assert!(!is_problem_line(
            "[12:00:00] POST /v1/audio/transcriptions 200 3420ms text_len=12"
        ));
    }
}
