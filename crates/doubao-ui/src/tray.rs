//! 桌面集成：系统托盘、代码生成 32×32 图标、关窗隐藏到托盘、单实例唤起信号。
//!
//! 托盘事件在 `App::logic` 里轮询 `TrayIconEvent::receiver()` 与 `MenuEvent::receiver()`；
//! 非 Windows 平台 `cfg` 降级为无托盘（不创建图标与菜单）。
//! `--smoke-render` 路径不创建托盘。

use eframe::egui;

use crate::app::{App, ServiceAction};
use crate::instance;

const MENU_SHOW_MAIN: &str = "doubao.show-main";
const MENU_START: &str = "doubao.start";
const MENU_STOP: &str = "doubao.stop";
const MENU_RESTART: &str = "doubao.restart";
const MENU_QUIT: &str = "doubao.quit";

/// 托盘/窗口图标边长（像素）。
pub const ICON_SIZE: u32 = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    ShowMain,
    Start,
    Stop,
    Restart,
    Quit,
}

/// 托盘图标与菜单的持有者：`TrayIcon` 释放时移除托盘图标，菜单项需与菜单同寿命。
pub struct TrayHandle {
    #[cfg(target_os = "windows")]
    _tray: tray_icon::TrayIcon,
    #[cfg(target_os = "windows")]
    _menu: tray_icon::menu::Menu,
    #[cfg(target_os = "windows")]
    _items: Vec<tray_icon::menu::MenuItem>,
}

/// 生成 32×32 RGBA 图标：深色圆角底 + 暖色声波竖条（不依赖外部资源文件）。
pub fn icon_rgba() -> Vec<u8> {
    let size = ICON_SIZE as i32;
    let mut out = vec![0u8; (size * size * 4) as usize];
    let center = (ICON_SIZE as f32 - 1.0) / 2.0;
    let (br, bg, bb) = (0x2du8, 0x2du8, 0x2bu8);
    let (fr, fg, fb) = (0xccu8, 0x7du8, 0x5eu8);
    // 五根声波竖条：(x 偏移, 半高)。
    let bars = [
        (-9.0_f32, 3.5_f32),
        (-4.5, 7.0),
        (0.0, 10.5),
        (4.5, 7.0),
        (9.0, 3.5),
    ];
    for y in 0..size {
        for x in 0..size {
            let fx = x as f32 - center;
            let fy = y as f32 - center;
            // 圆角方形 SDF（半边长 15、圆角 7）。
            let qx = (fx.abs() - 8.0).max(0.0);
            let qy = (fy.abs() - 8.0).max(0.0);
            let dist = (qx * qx + qy * qy).sqrt() - 7.0;
            let alpha = (0.5 - dist).clamp(0.0, 1.0);
            if alpha <= 0.0 {
                continue;
            }
            let wave = bars
                .iter()
                .any(|&(bx, bh)| (fx - bx).abs() <= 1.6 && fy.abs() <= bh);
            let (r, g, b) = if wave { (fr, fg, fb) } else { (br, bg, bb) };
            let idx = ((y * size + x) * 4) as usize;
            out[idx] = r;
            out[idx + 1] = g;
            out[idx + 2] = b;
            out[idx + 3] = (alpha * 255.0).round() as u8;
        }
    }
    out
}

/// 主窗口图标（与托盘同一份 RGBA）。
pub fn window_icon() -> egui::IconData {
    egui::IconData {
        rgba: icon_rgba(),
        width: ICON_SIZE,
        height: ICON_SIZE,
    }
}

/// 菜单 id → 动作；未知 id 返回 `None`。
pub fn action_for_menu_id(id: &str) -> Option<TrayAction> {
    match id {
        MENU_SHOW_MAIN => Some(TrayAction::ShowMain),
        MENU_START => Some(TrayAction::Start),
        MENU_STOP => Some(TrayAction::Stop),
        MENU_RESTART => Some(TrayAction::Restart),
        MENU_QUIT => Some(TrayAction::Quit),
        _ => None,
    }
}

#[cfg(target_os = "windows")]
pub fn create_tray() -> Option<TrayHandle> {
    use tray_icon::menu::{Menu, MenuItem, PredefinedMenuItem};
    use tray_icon::{Icon, TrayIconBuilder};

    // 创建顺序决定 WM_COMMAND 命令号（muda 从 1000 起顺序分配，分隔符也占一号）：
    // show=1000, start=1001, stop=1002, restart=1003, separator=1004, quit=1005。
    let show = MenuItem::with_id(MENU_SHOW_MAIN, "显示主窗口", true, None);
    let start = MenuItem::with_id(MENU_START, "启动服务", true, None);
    let stop = MenuItem::with_id(MENU_STOP, "停止服务", true, None);
    let restart = MenuItem::with_id(MENU_RESTART, "重启服务", true, None);
    let sep = PredefinedMenuItem::separator();
    let quit = MenuItem::with_id(MENU_QUIT, "退出", true, None);
    let menu = Menu::new();
    if let Err(e) = menu.append_items(&[&show, &start, &stop, &restart, &sep, &quit]) {
        eprintln!("doubao-speech-ui: 创建托盘菜单失败：{e}");
        return None;
    }
    let icon = match Icon::from_rgba(icon_rgba(), ICON_SIZE, ICON_SIZE) {
        Ok(icon) => icon,
        Err(e) => {
            eprintln!("doubao-speech-ui: 生成托盘图标失败：{e}");
            return None;
        }
    };
    let built = TrayIconBuilder::new()
        .with_menu(Box::new(menu.clone()))
        .with_tooltip("Doubao Speech")
        .with_icon(icon)
        .with_menu_on_left_click(false)
        .with_menu_on_right_click(true)
        .build();
    match built {
        Ok(tray) => Some(TrayHandle {
            _tray: tray,
            _menu: menu,
            _items: vec![show, start, stop, restart, quit],
        }),
        Err(e) => {
            eprintln!("doubao-speech-ui: 创建托盘图标失败：{e}");
            None
        }
    }
}

#[cfg(not(target_os = "windows"))]
pub fn create_tray() -> Option<TrayHandle> {
    None
}

/// 取出托盘点击与菜单事件（左键单击托盘 = 显示主窗口）。
pub fn poll_events() -> Vec<TrayAction> {
    let mut actions = Vec::new();
    #[cfg(target_os = "windows")]
    {
        use tray_icon::menu::MenuEvent;
        use tray_icon::{MouseButton, MouseButtonState, TrayIconEvent};
        while let Ok(event) = TrayIconEvent::receiver().try_recv() {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                actions.push(TrayAction::ShowMain);
            }
        }
        while let Ok(event) = MenuEvent::receiver().try_recv() {
            if let Some(action) = action_for_menu_id(&event.id.0) {
                actions.push(action);
            }
        }
    }
    actions
}

/// 主循环每帧调用：关窗隐藏到托盘、处理托盘动作与第二实例的唤起信号、安排唤醒节拍。
pub fn desktop_logic(app: &mut App, ctx: &egui::Context) {
    if app.smoke.is_some() {
        return;
    }
    // 关闭窗口按钮 = 隐藏到托盘；仅托盘「退出」真正退出。无托盘时按系统默认关闭。
    if !app.quitting && app.tray.is_some() && ctx.input(|i| i.viewport().close_requested()) {
        ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
    }
    for action in poll_events() {
        apply_tray_action(app, ctx, action);
    }
    // 第二实例写入 ui.show → 显示/置前主窗口。
    if instance::take_show_signal() {
        show_main(ctx);
    }
    if app.tray.is_some() {
        let hidden = !ctx.input(|i| i.viewport().visible().unwrap_or(true));
        let delay = if hidden { 250 } else { 500 };
        ctx.request_repaint_after(std::time::Duration::from_millis(delay));
    }
}

/// 处理单个托盘动作：显示主窗口 / 启动 / 停止 / 重启服务（复用概览页同一套后台动作）/ 退出。
fn apply_tray_action(app: &mut App, ctx: &egui::Context, action: TrayAction) {
    match action {
        TrayAction::ShowMain => show_main(ctx),
        TrayAction::Start => app.spawn_service_action(ctx, ServiceAction::Start),
        TrayAction::Stop => app.spawn_service_action(ctx, ServiceAction::Stop),
        TrayAction::Restart => app.spawn_service_action(ctx, ServiceAction::Restart),
        TrayAction::Quit => {
            app.quitting = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            ctx.request_repaint();
        }
    }
}

fn show_main(ctx: &egui::Context) {
    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
    ctx.request_repaint();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_rgba_has_expected_size_and_accent_pixels() {
        let rgba = icon_rgba();
        assert_eq!(rgba.len(), (ICON_SIZE * ICON_SIZE * 4) as usize);
        let opaque = rgba.chunks_exact(4).filter(|px| px[3] > 0).count();
        assert!(opaque > 500, "不透明像素过少：{opaque}");
        let accent = rgba
            .chunks_exact(4)
            .filter(|px| px[0] == 0xcc && px[1] == 0x7d && px[2] == 0x5e)
            .count();
        assert!(accent > 50, "强调色像素过少：{accent}");
        // 四角应为透明（圆角）。
        assert_eq!(rgba[3], 0);
        assert_eq!(rgba[rgba.len() - 1], 0);
        let icon = window_icon();
        assert_eq!((icon.width, icon.height), (ICON_SIZE, ICON_SIZE));
        assert_eq!(icon.rgba.len(), rgba.len());
    }

    #[test]
    fn menu_ids_map_to_actions() {
        assert_eq!(
            action_for_menu_id(MENU_SHOW_MAIN),
            Some(TrayAction::ShowMain)
        );
        assert_eq!(action_for_menu_id(MENU_START), Some(TrayAction::Start));
        assert_eq!(action_for_menu_id(MENU_STOP), Some(TrayAction::Stop));
        assert_eq!(action_for_menu_id(MENU_RESTART), Some(TrayAction::Restart));
        assert_eq!(action_for_menu_id(MENU_QUIT), Some(TrayAction::Quit));
        assert_eq!(action_for_menu_id("other"), None);
    }
}
