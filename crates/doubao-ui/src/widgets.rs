//! 通用小部件：线框图标、分隔线、行布局、按钮、输入框、导航项与横幅。
//!
//! 由 `theme.rs` 拆出；`theme` 末尾 `pub use crate::widgets::*;` 保持调用点统一写 `theme::…`。

use egui::{
    Align, Color32, CornerRadius, CursorIcon, FontId, Frame, Label, Layout, Margin, Painter, Pos2,
    Rect, Response, RichText, Sense, Shape, Stroke, StrokeKind, TextEdit, Ui, Vec2,
};

use crate::theme::{COL_GAP, ROW_PAD_Y, Theme, bold, font_bold};

// ---- 线框图标（16px 网格，1.5px 线宽） ----

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Home,
    Sliders,
    Mic,
    List,
}

fn paint_icon(painter: &Painter, rect: Rect, kind: Icon, color: Color32) {
    let s = rect.width() / 16.0;
    let stroke = Stroke::new(1.5, color);
    let p = |x: f32, y: f32| rect.min + Vec2::new(x, y) * s;
    let line = |pts: &[(f32, f32)]| {
        let points: Vec<Pos2> = pts.iter().map(|&(x, y)| p(x, y)).collect();
        painter.add(Shape::line(points, stroke));
    };
    let circle = |cx: f32, cy: f32, r: f32| painter.circle_stroke(p(cx, cy), r * s, stroke);
    match kind {
        Icon::Home => {
            line(&[(2., 7.5), (8., 2.), (14., 7.5)]);
            line(&[(3.5, 6.8), (3.5, 14.), (12.5, 14.), (12.5, 6.8)]);
            line(&[(6.5, 14.), (6.5, 10.), (9.5, 10.), (9.5, 14.)]);
        }
        Icon::Sliders => {
            for (y, kx) in [(3.5, 10.5), (8., 5.5), (12.5, 11.5)] {
                line(&[(1.5, y), (kx - 2.2, y)]);
                line(&[(kx + 2.2, y), (14.5, y)]);
                circle(kx, y, 2.);
            }
        }
        Icon::Mic => {
            line(&[(6.2, 5.2), (7.0, 3.6), (8.0, 3.0), (9.0, 3.6), (9.8, 5.2)]);
            line(&[(6.2, 5.2), (6.2, 8.6), (7.0, 9.8), (8.0, 10.2)]);
            line(&[(9.8, 5.2), (9.8, 8.6), (9.0, 9.8), (8.0, 10.2)]);
            line(&[
                (4.4, 8.4),
                (4.6, 10.0),
                (6.0, 11.4),
                (8.0, 12.0),
                (10.0, 11.4),
                (11.4, 10.0),
                (11.6, 8.4),
            ]);
            line(&[(8.0, 12.0), (8.0, 14.2)]);
            line(&[(5.8, 14.2), (10.2, 14.2)]);
        }
        Icon::List => {
            for y in [3.5, 8., 12.5] {
                painter.circle_filled(p(2.6, y), s, color);
                line(&[(5.4, y), (14., y)]);
            }
        }
    }
}

// ---- 通用布局 ----

/// 1px 行分隔线。
pub fn rule(ui: &mut Ui, theme: &Theme) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::ZERO, theme.line);
}

/// 页头 + 右侧操作栏：左侧 26px 半粗标题与 14px 次要色副标题（在剩余宽度内换行），
/// 右侧顶部对齐操作按钮（按钮间距 8；调用方按视觉从右往左添加，例如先次按钮后主按钮）。
pub fn page_header_with<R>(
    ui: &mut Ui,
    theme: &Theme,
    title: &str,
    subtitle: &str,
    actions: impl FnOnce(&mut Ui) -> R,
) -> R {
    let full = ui.available_width();
    let actions_w = 240.0_f32.min(full * 0.5);
    let title_w = (full - actions_w - 24.0).max(160.0);
    let mut out = None;
    ui.allocate_ui_with_layout(Vec2::new(full, 0.0), Layout::top_down(Align::LEFT), |ui| {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.allocate_ui_with_layout(
                Vec2::new(title_w, 0.0),
                Layout::top_down(Align::LEFT),
                |ui| {
                    ui.set_width(title_w);
                    ui.add(Label::new(bold(title, 26.0, theme.ink)));
                    ui.add_space(8.0);
                    let sub = RichText::new(subtitle)
                        .size(14.0)
                        .color(theme.text_secondary);
                    ui.add(Label::new(sub).wrap());
                },
            );
            ui.add_space(24.0);
            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                out = Some(actions(ui));
            });
        });
    });
    out.expect("页头操作栏闭包必须被调用")
}

/// 分组标题行：上间距 24、标题 14px 半粗、右侧可选控件、下间距 8 + 首行上方分隔线。
pub fn section_header<R>(
    ui: &mut Ui,
    theme: &Theme,
    title: &str,
    right: impl FnOnce(&mut Ui) -> R,
) -> R {
    ui.add_space(24.0);
    let mut out = None;
    let full = ui.available_width();
    ui.allocate_ui_with_layout(Vec2::new(full, 0.0), Layout::top_down(Align::LEFT), |ui| {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.add(Label::new(bold(title, 14.0, theme.ink)));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                out = Some(right(ui));
            });
        });
        ui.add_space(8.0);
        rule(ui, theme);
    });
    out.expect("分组标题右侧闭包必须被调用")
}

/// 通用行：左列标签 + 说明（+ 可选灰色小字提示），右列右对齐控件，上下留白 14，底部 1px 分隔线。
pub fn row_custom<R>(
    ui: &mut Ui,
    theme: &Theme,
    right_width: f32,
    add_left: impl FnOnce(&mut Ui),
    add_right: impl FnOnce(&mut Ui) -> R,
) -> Option<R> {
    let full = ui.available_width();
    let gap = if right_width > 0.0 { COL_GAP } else { 0.0 };
    let left_w = (full - right_width - gap).max(140.0);
    let mut out = None;
    ui.allocate_ui_with_layout(Vec2::new(full, 0.0), Layout::top_down(Align::LEFT), |ui| {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        ui.add_space(ROW_PAD_Y);
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let left = ui.allocate_ui_with_layout(
                Vec2::new(left_w, 0.0),
                Layout::top_down(Align::LEFT),
                |ui| {
                    ui.set_width(left_w);
                    add_left(ui);
                },
            );
            if right_width > 0.0 {
                ui.add_space(gap);
                let height = left.response.rect.height().max(30.0);
                let right = ui.allocate_ui_with_layout(
                    Vec2::new(right_width, height),
                    Layout::right_to_left(Align::Center),
                    |ui| {
                        ui.set_width(right_width);
                        add_right(ui)
                    },
                );
                out = Some(right.inner);
            }
        });
        ui.add_space(ROW_PAD_Y);
        rule(ui, theme);
    });
    out
}

/// 与 [`row_tip`] 相同，左列每段文字都挂上悬停说明。
fn left_text_tip(
    ui: &mut Ui,
    theme: &Theme,
    label: &str,
    desc: &str,
    hint: Option<&str>,
    tip_text: &str,
) {
    let title = ui.add(Label::new(bold(label, 14.0, theme.ink)).wrap());
    tip(title, theme, tip_text);
    if !desc.is_empty() {
        ui.add_space(4.0);
        let text = RichText::new(desc).size(13.0).color(theme.text_secondary);
        let resp = ui.add(Label::new(text).wrap());
        tip(resp, theme, tip_text);
    }
    if let Some(hint) = hint.filter(|hint| !hint.is_empty()) {
        ui.add_space(3.0);
        let text = RichText::new(hint)
            .monospace()
            .size(12.0)
            .color(theme.text_weak);
        let resp = ui.add(Label::new(text).wrap());
        tip(resp, theme, tip_text);
    }
}

/// 普通文本行（无右列时传 `right_width = 0.0` 与 `|_| ()`）。
pub fn row<R>(
    ui: &mut Ui,
    theme: &Theme,
    label: &str,
    desc: &str,
    hint: Option<&str>,
    right_width: f32,
    add_right: impl FnOnce(&mut Ui) -> R,
) -> Option<R> {
    row_custom(
        ui,
        theme,
        right_width,
        |ui| left_text_tip(ui, theme, label, desc, hint, ""),
        add_right,
    )
}

/// 带悬停提示的通用行：左列文字悬停时显示 `tip_text`；右列控件各自再挂提示。
#[allow(clippy::too_many_arguments)]
pub fn row_tip<R>(
    ui: &mut Ui,
    theme: &Theme,
    label: &str,
    desc: &str,
    hint: Option<&str>,
    tip_text: &str,
    right_width: f32,
    add_right: impl FnOnce(&mut Ui) -> R,
) -> Option<R> {
    row_custom(
        ui,
        theme,
        right_width,
        |ui| left_text_tip(ui, theme, label, desc, hint, tip_text),
        add_right,
    )
}

/// 分组标题右侧的带提示按钮（禁用时同样显示提示）；返回是否被点击。
pub fn header_button(
    ui: &mut Ui,
    theme: &Theme,
    text: &str,
    kind: ButtonKind,
    enabled: bool,
    tip_text: &str,
) -> bool {
    let resp = ui
        .add_enabled_ui(enabled, |ui| button(ui, theme, text, kind))
        .inner;
    tip(resp, theme, tip_text).clicked()
}

/// 统一悬停说明：自绘 tooltip 样式（底 `raised`、1px `line` 描边、圆角 8、内边距 10×8、
/// 13px `ink`、最大宽 380 自动换行）；空文本不显示；禁用控件同样能显示说明。
pub fn tip(resp: Response, theme: &Theme, text: impl Into<String>) -> Response {
    let text = text.into();
    if text.is_empty() {
        return resp;
    }
    let frame = Frame::new()
        .fill(theme.raised)
        .stroke(Stroke::new(1.0, theme.line))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(10, 8));
    let ink = theme.ink;
    let content = move |ui: &mut Ui| {
        ui.set_max_width(380.0);
        ui.add(Label::new(RichText::new(&text).size(13.0).color(ink)).wrap());
    };
    let mut tooltip = if resp.enabled() {
        egui::Tooltip::for_enabled(&resp)
    } else {
        egui::Tooltip::for_disabled(&resp)
    };
    tooltip.popup = tooltip.popup.frame(frame).width(380.0);
    tooltip.show(content);
    resp
}

// ---- 小部件 ----

/// 圆角徽章（状态、结果类型等）。
pub fn badge(ui: &mut Ui, theme: &Theme, text: &str, color: Color32) -> Response {
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), font_bold(12.0), color);
    let size = galley.size() + Vec2::new(16.0, 6.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter();
    let fill = theme.surface.lerp_to_gamma(color, 0.2);
    painter.rect_filled(rect, CornerRadius::same(6), fill);
    painter.galley(rect.center() - galley.size() / 2.0, galley, color);
    response
}

pub fn status_dot(ui: &mut Ui, color: Color32, size: f32) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    ui.painter().circle_filled(rect.center(), size / 2.0, color);
    response
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonKind {
    Primary,
    Secondary,
    Danger,
}

/// 自绘按钮：主按钮 = accent 底深色字；次按钮 = 透明底 + 1px 描边 + ink 字；
/// 危险按钮 = 暗红底 + 提亮 danger 字。高度 30。
pub fn button(ui: &mut Ui, theme: &Theme, text: &str, kind: ButtonKind) -> Response {
    let enabled = ui.is_enabled();
    let fg = match kind {
        ButtonKind::Primary => theme.surface,
        ButtonKind::Secondary => theme.ink,
        ButtonKind::Danger => theme.danger_ink,
    };
    let fg = if enabled { fg } else { theme.text_weak };
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), font_bold(14.0), fg);
    let size = Vec2::new((galley.size().x + 28.0).max(30.0), 30.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let painter = ui.painter();
    let hovered = enabled && response.hovered();
    let fill = match kind {
        ButtonKind::Primary if !enabled => theme.raised,
        ButtonKind::Primary if hovered => theme.accent.lerp_to_gamma(theme.ink, 0.12),
        ButtonKind::Primary => theme.accent,
        ButtonKind::Secondary if hovered => theme.hover,
        ButtonKind::Secondary => Color32::TRANSPARENT,
        ButtonKind::Danger if !enabled => theme.raised,
        ButtonKind::Danger if hovered => theme.danger_bg.lerp_to_gamma(theme.danger, 0.1),
        ButtonKind::Danger => theme.danger_bg,
    };
    let fill = if enabled && response.is_pointer_button_down_on() {
        fill.lerp_to_gamma(theme.surface, 0.16)
    } else {
        fill
    };
    let stroke = match kind {
        ButtonKind::Secondary => Stroke::new(1.0, theme.button_border),
        _ => Stroke::NONE,
    };
    if fill != Color32::TRANSPARENT {
        painter.rect_filled(rect, CornerRadius::same(8), fill);
    }
    if stroke != Stroke::NONE {
        painter.rect_stroke(rect, CornerRadius::same(8), stroke, StrokeKind::Inside);
    }
    painter.galley(rect.center() - galley.size() / 2.0, galley, fg);
    if enabled {
        response.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        response
    }
}

pub fn primary_button(ui: &mut Ui, text: &str, theme: &Theme) -> Response {
    button(ui, theme, text, ButtonKind::Primary)
}

pub fn secondary_button(ui: &mut Ui, text: &str, theme: &Theme) -> Response {
    button(ui, theme, text, ButtonKind::Secondary)
}

pub fn danger_button(ui: &mut Ui, text: &str, theme: &Theme) -> Response {
    button(ui, theme, text, ButtonKind::Danger)
}

fn field_frame(theme: &Theme, radius: u8, pad_x: i8, pad_y: i8) -> Frame {
    Frame::new()
        .fill(theme.field)
        .stroke(Stroke::new(1.0, theme.line))
        .corner_radius(CornerRadius::same(radius))
        .inner_margin(Margin::symmetric(pad_x, pad_y))
}

fn focus_ring(ui: &Ui, rect: Rect, radius: u8, theme: &Theme) {
    let stroke = Stroke::new(1.0, theme.accent);
    ui.painter()
        .rect_stroke(rect, CornerRadius::same(radius), stroke, StrokeKind::Inside);
}

/// 文本输入框：底 `field`、圆角 8、1px `line` 描边（聚焦时 accent）、内边距 8×10、14px ink。
pub fn text_input(
    ui: &mut Ui,
    theme: &Theme,
    value: &mut String,
    width: f32,
    hint: &str,
    mono: bool,
    salt: impl std::hash::Hash + std::fmt::Debug,
) -> Response {
    let font = if mono {
        FontId::monospace(theme.code_size)
    } else {
        FontId::proportional(theme.sans_size)
    };
    let edit = TextEdit::singleline(value)
        .id_salt(("input", salt))
        .frame(field_frame(theme, 8, 10, 8))
        .hint_text(RichText::new(hint).size(14.0).color(theme.text_weak))
        .desired_width(width)
        .font(font)
        .text_color(theme.ink);
    let response = ui.add(edit);
    if response.has_focus() {
        focus_ring(ui, response.rect, 8, theme);
    }
    response
}

/// 侧栏导航项：选中或悬停时高亮底；左侧 16px 线框图标 + 14px 文字。
pub fn nav_item(ui: &mut Ui, theme: &Theme, page: crate::app::Page, selected: bool) -> Response {
    let desired = Vec2::new(ui.available_width(), 36.0);
    let (rect, response) = ui.allocate_exact_size(desired, Sense::click());
    if selected || response.hovered() {
        let fill = [theme.hover, theme.selected][usize::from(selected)];
        ui.painter().rect_filled(rect, CornerRadius::same(8), fill);
    }
    let color = [theme.ink.gamma_multiply(0.85), theme.ink][usize::from(selected)];
    let icon_rect = egui::Rect::from_min_size(
        egui::pos2(rect.left() + 10.0, rect.center().y - 8.0),
        Vec2::splat(16.0),
    );
    paint_icon(ui.painter(), icon_rect, page.icon(), color);
    let galley = ui.painter().layout_no_wrap(
        page.nav_label().to_string(),
        FontId::proportional(14.0),
        color,
    );
    let pos = egui::pos2(rect.left() + 34.0, rect.center().y - galley.size().y / 2.0);
    ui.painter().galley(pos, galley, color);
    response.on_hover_cursor(CursorIcon::PointingHand)
}

/// 顶部操作结果横幅：居中胶囊（成功 = 深绿底、失败 = 危险底、ink 字）；超宽截断，悬停看全文。
pub fn banner_widget(ui: &mut Ui, theme: &Theme, text: &str, is_error: bool) {
    let ok = theme.surface.lerp_to_gamma(theme.success, 0.26);
    let err = (theme.danger_bg, theme.danger_ink);
    let (fill, dot) = [(ok, theme.success), err][usize::from(is_error)];
    let full = ui.available_width();
    ui.allocate_ui_with_layout(
        Vec2::new(full, 0.0),
        Layout::top_down(Align::Center),
        |ui| {
            ui.set_max_width(full);
            let frame = Frame::new().fill(fill);
            let frame = frame.corner_radius(CornerRadius::same(17));
            frame.inner_margin(Margin::symmetric(18, 8)).show(ui, |ui| {
                ui.set_max_width((full - 36.0).max(120.0));
                ui.horizontal(|ui| {
                    status_dot(ui, dot, 8.0);
                    let r = ui.add(
                        Label::new(RichText::new(text).size(13.0).color(theme.ink)).truncate(),
                    );
                    tip(r, theme, text);
                });
            });
        },
    );
}
