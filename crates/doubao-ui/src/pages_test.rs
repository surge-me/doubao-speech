//! 测试页：选择音频文件（rfd：wav / webm / mp4）→ 后台线程 `run_transcribe` → 展示最终文本/增量/修正对/耗时/事件。

use std::path::PathBuf;

use doubao_core::client::Transcription;
use doubao_core::proto::ModifyPair;
use egui::{Label, RichText, Ui};

use crate::app::App;
use crate::theme;

/// 测试页状态：所选音频文件、是否识别中、最近一次结果（成功或错误）。
#[derive(Debug, Default)]
pub struct TranscribeState {
    pub wav: Option<PathBuf>,
    pub running: bool,
    pub result: Option<Result<Transcription, String>>,
}

fn pick_wav() -> Option<PathBuf> {
    rfd::FileDialog::new()
        .set_title("选择要识别的音频文件")
        .add_filter(
            "音频文件（wav / webm / mp4 / m4a）",
            &["wav", "webm", "mp4", "m4a"],
        )
        .pick_file()
}

/// 毫秒 → `123 ms` 或 `1.50 s（1500 ms）`。
pub(crate) fn format_ms(ms: u64) -> String {
    if ms < 1000 {
        format!("{ms} ms")
    } else {
        format!("{:.2} s（{ms} ms）", ms as f64 / 1000.0)
    }
}

/// 修正对：`ori_src ← ori_dst`（正确文本 ← 易混误识），必要时补 src/dst 与 type。
pub(crate) fn format_modify_pair(pair: &ModifyPair) -> String {
    let mut text = format!("{} ← {}", pair.ori_src, pair.ori_dst);
    if pair.src != pair.ori_src || pair.dst != pair.ori_dst {
        text.push_str(&format!("（src={} / dst={}）", pair.src, pair.dst));
    }
    if !pair.kinds.is_empty() {
        text.push_str(&format!("  [{}]", pair.kinds.join(", ")));
    }
    text
}

fn text_block(ui: &mut Ui, theme: &theme::Theme, text: &str, empty_hint: &str) {
    let frame = egui::Frame::new()
        .fill(theme.field)
        .stroke(egui::Stroke::new(1.0, theme.line))
        .corner_radius(egui::CornerRadius::same(8))
        .inner_margin(egui::Margin::symmetric(12, 10));
    frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        if text.is_empty() {
            ui.add(Label::new(
                RichText::new(empty_hint).size(13.0).color(theme.text_weak),
            ));
        } else {
            ui.add(
                Label::new(RichText::new(text).size(16.0).color(theme.ink))
                    .wrap()
                    .selectable(true),
            );
        }
    });
}

impl App {
    /// 页头操作栏：次按钮「选择音频…」+ 主按钮「开始识别」。
    pub(crate) fn test_actions(&mut self, ui: &mut Ui) {
        let theme = self.theme.clone();
        let ctx = ui.ctx().clone();
        let running = self.transcribe.running;
        let has_wav = self.transcribe.wav.is_some();
        let pick_tip = "打开文件选择框，选择一个音频文件：wav（PCM/float）、WebM/Opus、MP4（Opus/AAC，含 m4a）；内部转 16 kHz 单声道";
        if theme::header_button(
            ui,
            &theme,
            "选择音频…",
            theme::ButtonKind::Secondary,
            !running,
            pick_tip,
        ) {
            if let Some(path) = pick_wav() {
                self.transcribe.wav = Some(path);
                self.transcribe.result = None;
            }
        }
        let start_tip = if running {
            "正在识别，请稍候…".to_string()
        } else if has_wav {
            "用当前配置直接调用核心客户端识别所选音频（不经过桥服务）".to_string()
        } else {
            "先选择一个音频文件".to_string()
        };
        let start_text = if running {
            "识别中…"
        } else {
            "开始识别"
        };
        let start = ui
            .add_enabled_ui(!running && has_wav, |ui| {
                theme::primary_button(ui, start_text, &theme)
            })
            .inner;
        if theme::tip(start, &theme, &start_tip).clicked() {
            if let Some(wav) = self.transcribe.wav.clone() {
                self.spawn_transcribe(&ctx, wav);
            }
        }
    }

    pub(crate) fn show_test(&mut self, ui: &mut Ui) {
        let theme = self.theme.clone();
        let running = self.transcribe.running;
        let has_wav = self.transcribe.wav.is_some();
        let wav_text = self
            .transcribe
            .wav
            .as_ref()
            .map_or_else(|| "（未选择）".to_string(), |p| p.display().to_string());
        let result = self.transcribe.result.clone();
        let (state_text, state_color) = if running {
            ("识别中…".to_string(), theme.accent)
        } else {
            match &result {
                None => ("尚未开始".to_string(), theme.text_secondary),
                Some(Ok(t)) if t.final_result => ("已完成".to_string(), theme.success),
                Some(Ok(_)) => ("已完成（未拿到最终结果）".to_string(), theme.accent),
                Some(Err(_)) => ("失败".to_string(), theme.danger),
            }
        };

        theme::section_header(ui, &theme, "音频文件", |_| ());
        theme::row_tip(
            ui,
            &theme,
            "音频文件",
            "",
            None,
            "要识别的本地音频文件（wav / webm / mp4 / m4a）；点右上角「选择音频…」更换",
            420.0,
            |ui| {
                let color = if has_wav { theme.ink } else { theme.text_weak };
                let text = RichText::new(&wav_text).monospace().size(12.5).color(color);
                let resp = ui.add(Label::new(text).truncate());
                theme::tip(resp, &theme, format!("音频文件路径：{wav_text}"));
            },
        );
        theme::row_tip(
            ui,
            &theme,
            "状态",
            "",
            None,
            "当前识别任务状态",
            420.0,
            |ui| {
                let text = RichText::new(&state_text).size(13.0).color(state_color);
                let resp = ui.add(Label::new(text));
                theme::tip(resp, &theme, "当前识别任务状态");
            },
        );

        theme::section_header(ui, &theme, "识别结果", |_| ());
        match &result {
            None if running => {
                theme::row(
                    ui,
                    &theme,
                    "正在识别…",
                    "正在后台调用核心客户端识别所选音频，完成后自动显示结果",
                    None,
                    0.0,
                    |_| (),
                );
            }
            None => {
                theme::row(
                    ui,
                    &theme,
                    "尚未测试",
                    "选择音频文件后点右上角「开始识别」",
                    None,
                    0.0,
                    |_| (),
                );
            }
            Some(Err(e)) => {
                let desc = format!("识别失败：{e}");
                theme::row(ui, &theme, "识别失败", &desc, None, 0.0, |_| ());
            }
            Some(Ok(t)) => {
                let (badge_text, badge_color) = if t.final_result {
                    ("最终结果", theme.success)
                } else {
                    ("回落增量（未拿到最终结果）", theme.accent)
                };
                let badge_tip = "最终结果来自 is_interim:false 的 results[0].text；超时无最终结果时回落为最后一次增量文本";
                theme::row_tip(
                    ui,
                    &theme,
                    "结果类型",
                    "",
                    None,
                    badge_tip,
                    420.0,
                    |ui| {
                        let resp = theme::badge(ui, &theme, badge_text, badge_color);
                        theme::tip(resp, &theme, badge_tip);
                    },
                );
                theme::row(ui, &theme, "最终文本", "", None, 0.0, |_| ());
                text_block(ui, &theme, &t.text, "（空）");
                ui.add_space(10.0);
                let interim_text = if t.interim.is_empty() {
                    "（无）"
                } else {
                    t.interim.as_str()
                };
                theme::row_tip(
                    ui,
                    &theme,
                    "增量文本",
                    "",
                    None,
                    "识别过程中最后一次增量文本（is_interim:true）；最终结果通常已包含修正",
                    480.0,
                    |ui| {
                        let resp = ui.add(
                            Label::new(theme::value(&theme, interim_text))
                                .wrap()
                                .selectable(true),
                        );
                        theme::tip(resp, &theme, format!("增量文本：{interim_text}"));
                    },
                );
                let pairs_text = if t.modify_pairs.is_empty() {
                    "（无）".to_string()
                } else {
                    t.modify_pairs
                        .iter()
                        .map(format_modify_pair)
                        .collect::<Vec<_>>()
                        .join("\n")
                };
                let pairs_tip = "最终帧 fast_modify_pairs：ori_src/src 为正确（最终）文本，ori_dst/dst 为易混误识文本；最终文本 results[0].text 已是修正后的文本";
                theme::row_tip(ui, &theme, "修正对", "", None, pairs_tip, 480.0, |ui| {
                    let resp = ui.add(
                        Label::new(theme::mono_value(&theme, &pairs_text))
                            .wrap()
                            .selectable(true),
                    );
                    theme::tip(resp, &theme, pairs_tip);
                });
                let events_text = if t.events.is_empty() {
                    "（无）".to_string()
                } else {
                    t.events.join(" → ")
                };
                let facts: [(&str, String, &str); 4] = [
                    (
                        "耗时",
                        format_ms(t.elapsed_ms),
                        "端到端耗时：从建连到拿到最终结果或超时",
                    ),
                    (
                        "音频时长",
                        format_ms(t.duration_ms),
                        "按 Opus 包时长累计的音频总时长",
                    ),
                    (
                        "ack 帧数",
                        t.acks.to_string(),
                        "收到的收包确认（心跳 ack）帧数",
                    ),
                    (
                        "事件",
                        events_text,
                        "收到的下行事件名（TaskStarted/SessionStarted/SessionFinished…）",
                    ),
                ];
                for (label, text, tip_text) in facts {
                    theme::row_tip(ui, &theme, label, "", None, tip_text, 480.0, |ui| {
                        let resp = ui.add(
                            Label::new(theme::mono_value(&theme, text.as_str()))
                                .wrap()
                                .selectable(true),
                        );
                        theme::tip(resp, &theme, format!("{label}：{text}"));
                    });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_ms_switches_units() {
        assert_eq!(format_ms(0), "0 ms");
        assert_eq!(format_ms(999), "999 ms");
        assert_eq!(format_ms(1500), "1.50 s（1500 ms）");
    }

    #[test]
    fn modify_pair_formatting_includes_kinds_and_changed_src() {
        let pair = ModifyPair {
            ori_src: "会话".into(),
            ori_dst: "绘画".into(),
            src: "会话".into(),
            dst: "绘画".into(),
            kinds: vec!["homophone".into()],
        };
        assert_eq!(format_modify_pair(&pair), "会话 ← 绘画  [homophone]");
        let changed = ModifyPair {
            src: "A".into(),
            dst: "B".into(),
            kinds: vec![],
            ..pair
        };
        assert_eq!(format_modify_pair(&changed), "会话 ← 绘画（src=A / dst=B）");
    }
}
