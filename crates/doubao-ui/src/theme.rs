//! 主题：深色界面（底 `#2d2d2b` / 文字 `#f9f9f7` / 强调 `#cc7d5e`）。
//!
//! 调色板以 `surface` 为基准按亮度加减派生（侧栏 −4、悬停 +6、选中 +12、分隔线 +17、输入框 −6、
//! 次按钮描边 +29）；次要/弱化文字取 `ink` 的 70% / 55% 透明度；accent 只用于主按钮与强调。

use std::path::PathBuf;
use std::sync::Arc;

use egui::{
    Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, RichText, Stroke,
    TextStyle, Vec2, Visuals, style::WidgetVisuals,
};

const DEFAULT_SURFACE_COLOR: Color32 = Color32::from_rgb(0x2d, 0x2d, 0x2b);
const DEFAULT_INK_COLOR: Color32 = Color32::from_rgb(0xf9, 0xf9, 0xf7);
const DEFAULT_ACCENT_COLOR: Color32 = Color32::from_rgb(0xcc, 0x7d, 0x5e);
const DEFAULT_ADDED_COLOR: Color32 = Color32::from_rgb(0x00, 0xc8, 0x53);
const DEFAULT_REMOVED_COLOR: Color32 = Color32::from_rgb(0xff, 0x5f, 0x38);
const DEFAULT_SANS_SIZE: f32 = 14.0;
const DEFAULT_CODE_SIZE: f32 = 13.0;

/// 半粗字体族（优先 `msyhbd.ttc` / `msyhsb.ttc`，缺失时回落到正文字体）。
pub const BOLD_FAMILY: &str = "semibold";
pub(crate) const ROW_PAD_Y: f32 = 14.0;
pub(crate) const COL_GAP: f32 = 24.0;

fn shift(color: Color32, delta: i16) -> Color32 {
    let apply = |channel: u8| -> u8 { (i16::from(channel) + delta).clamp(0, 255) as u8 };
    Color32::from_rgb(apply(color.r()), apply(color.g()), apply(color.b()))
}

fn with_alpha(color: Color32, alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), alpha)
}

/// 派生后的界面主题。
#[derive(Debug, Clone, PartialEq)]
pub struct Theme {
    pub surface: Color32,
    pub sidebar: Color32,
    pub hover: Color32,
    pub selected: Color32,
    pub card: Color32,
    pub raised: Color32,
    pub field: Color32,
    pub line: Color32,
    pub button_border: Color32,
    pub ink: Color32,
    pub text_secondary: Color32,
    pub text_weak: Color32,
    pub accent: Color32,
    pub success: Color32,
    pub danger: Color32,
    pub danger_bg: Color32,
    pub danger_ink: Color32,
    pub sans_size: f32,
    pub code_size: f32,
}

impl Default for Theme {
    fn default() -> Self {
        let surface = DEFAULT_SURFACE_COLOR;
        let ink = DEFAULT_INK_COLOR;
        let accent = DEFAULT_ACCENT_COLOR;
        let danger = DEFAULT_REMOVED_COLOR;
        Self {
            surface,
            sidebar: shift(surface, -4),
            hover: shift(surface, 6),
            selected: shift(surface, 12),
            card: shift(surface, 10),
            raised: shift(surface, 26),
            field: shift(surface, -6),
            line: shift(surface, 17),
            button_border: shift(surface, 29),
            ink,
            text_secondary: with_alpha(ink, 178),
            text_weak: with_alpha(ink, 140),
            accent,
            success: DEFAULT_ADDED_COLOR,
            danger,
            danger_bg: surface.lerp_to_gamma(danger, 0.18),
            danger_ink: danger.lerp_to_gamma(ink, 0.3),
            sans_size: DEFAULT_SANS_SIZE,
            code_size: DEFAULT_CODE_SIZE,
        }
    }
}

impl Theme {
    /// 应用字体与全局 `Visuals`/`Style`。
    pub fn apply(&self, ctx: &egui::Context) {
        setup_fonts(ctx);
        let mut v = Visuals::dark();
        v.override_text_color = Some(self.ink);
        v.weak_text_color = Some(self.text_secondary);
        v.hyperlink_color = self.accent;
        v.error_fg_color = self.danger;
        v.warn_fg_color = self.accent;
        v.panel_fill = self.surface;
        v.window_fill = self.card;
        v.window_stroke = Stroke::new(1.0, self.line);
        v.window_corner_radius = CornerRadius::same(10);
        v.menu_corner_radius = CornerRadius::same(8);
        v.faint_bg_color = self.card;
        v.extreme_bg_color = self.field;
        v.code.bg_color = self.card;
        v.code.stroke = Stroke::NONE;
        v.code.corner_radius = CornerRadius::same(6);
        v.selection.bg_fill = self.surface.lerp_to_gamma(self.accent, 0.45);
        v.selection.stroke = Stroke::new(1.0, self.ink);
        let widget = |fill: Color32, border: Color32| WidgetVisuals {
            bg_fill: fill,
            weak_bg_fill: fill,
            bg_stroke: Stroke::new(1.0, border),
            corner_radius: CornerRadius::same(8),
            fg_stroke: Stroke::new(1.0, self.ink),
            expansion: 0.0,
        };
        v.widgets.noninteractive = widget(self.surface, self.line);
        v.widgets.inactive = widget(self.field, self.line);
        v.widgets.hovered = widget(self.hover, self.button_border);
        v.widgets.active = widget(self.selected, self.accent);
        v.widgets.open = widget(self.field, self.line);
        ctx.set_theme(egui::ThemePreference::Dark);
        let theme = self.clone();
        ctx.all_styles_mut(move |style| {
            style.visuals = v.clone();
            style.spacing.item_spacing = Vec2::new(8.0, 6.0);
            style.spacing.button_padding = Vec2::new(12.0, 6.0);
            style.spacing.interact_size.y = 28.0;
            style.spacing.scroll.bar_width = 8.0;
            style.text_styles.extend([
                (TextStyle::Body, FontId::proportional(theme.sans_size)),
                (TextStyle::Button, FontId::proportional(theme.sans_size)),
                (TextStyle::Small, FontId::proportional(12.0)),
                (TextStyle::Heading, font_bold(20.0)),
                (TextStyle::Monospace, FontId::monospace(theme.code_size)),
            ]);
        });
    }
}

/// 注册中文字体：`msyh.ttc` 作为 Proportional 首选、Monospace 末尾回退；
/// `msyhbd.ttc`（半粗）注册为 [`BOLD_FAMILY`]。找不到文件时退回 egui 默认字体（不崩）。
fn setup_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let root = std::env::var_os("SystemRoot").or_else(|| std::env::var_os("windir"));
    let read = |name: &str| {
        root.as_ref()
            .and_then(|r| std::fs::read(PathBuf::from(r).join("Fonts").join(name)).ok())
    };
    if let Some(bytes) = read("msyh.ttc") {
        fonts
            .font_data
            .insert("msyh".into(), Arc::new(FontData::from_owned(bytes)));
        let prop = FontFamily::Proportional;
        fonts
            .families
            .entry(prop)
            .or_default()
            .insert(0, "msyh".into());
        let mono = FontFamily::Monospace;
        fonts.families.entry(mono).or_default().push("msyh".into());
    }
    if let Some(bytes) = ["msyhbd.ttc", "msyhsb.ttc"].into_iter().find_map(read) {
        fonts
            .font_data
            .insert("semibold".into(), Arc::new(FontData::from_owned(bytes)));
        let bold = FontFamily::Name(BOLD_FAMILY.into());
        fonts
            .families
            .entry(bold)
            .or_default()
            .insert(0, "semibold".into());
    }
    let fallback = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    let bold = fonts
        .families
        .entry(FontFamily::Name(BOLD_FAMILY.into()))
        .or_default();
    let missing: Vec<String> = fallback.into_iter().filter(|n| !bold.contains(n)).collect();
    bold.extend(missing);
    ctx.set_fonts(fonts);
}

// ---- 字号与文字 ----

pub fn font_bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(BOLD_FAMILY.into()))
}

pub fn bold(text: impl Into<String>, size: f32, color: Color32) -> RichText {
    RichText::new(text.into())
        .font(font_bold(size))
        .color(color)
}

pub fn value(theme: &Theme, text: impl Into<String>) -> RichText {
    RichText::new(text.into())
        .size(13.0)
        .color(theme.text_secondary)
}

pub fn mono_value(theme: &Theme, text: impl Into<String>) -> RichText {
    RichText::new(text.into())
        .monospace()
        .size(12.5)
        .color(theme.text_secondary)
}

pub use crate::widgets::*;

#[cfg(test)]
mod tests {
    use eframe::egui::Color32;

    use super::*;

    #[test]
    fn default_palette_matches_dark_theme() {
        let t = Theme::default();
        assert_eq!(t.surface, Color32::from_rgb(0x2d, 0x2d, 0x2b));
        assert_eq!(t.ink, Color32::from_rgb(0xf9, 0xf9, 0xf7));
        assert_eq!(t.accent, Color32::from_rgb(0xcc, 0x7d, 0x5e));
        assert_eq!(t.sidebar, shift(t.surface, -4));
        assert_eq!(t.field, shift(t.surface, -6));
        assert_eq!(t.line, shift(t.surface, 17));
        assert_eq!(t.button_border, shift(t.surface, 29));
        assert_eq!((t.text_secondary.a(), t.text_weak.a()), (178, 140));
        assert_eq!((t.sans_size, t.code_size), (14.0, 13.0));
        assert_eq!(shift(Color32::from_rgb(2, 2, 2), -4), Color32::BLACK);
        assert_eq!(shift(Color32::from_rgb(250, 250, 250), 10), Color32::WHITE);
    }
}
