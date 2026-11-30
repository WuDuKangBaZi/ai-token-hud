#[cfg(target_os = "windows")]
use std::ffi::OsStr;
#[cfg(target_os = "windows")]
use std::os::windows::ffi::OsStrExt;
use std::sync::atomic::{AtomicBool, AtomicI8, AtomicU8, Ordering};
use std::sync::Mutex;
use tray_icon::menu::{Menu, MenuId, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
#[cfg(target_os = "windows")]
use windows_sys::Win32::Foundation::HWND;
#[cfg(target_os = "windows")]
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetWindowThreadProcessId, IsWindowVisible, SetForegroundWindow, ShowWindow,
    SW_HIDE, SW_SHOW,
};

use crate::theme::ThemeKind;

pub static OPEN_SETTINGS_FLAG: AtomicBool = AtomicBool::new(false);
/// 托盘菜单请求将 HUD 复位到屏幕顶部居中
pub static RESET_POSITION_FLAG: AtomicBool = AtomicBool::new(false);
/// 托盘菜单请求切换鼠标穿透模式 (开启穿透后用户仍可随时从托盘一键恢复点击)
pub static TOGGLE_CLICK_THROUGH_FLAG: AtomicBool = AtomicBool::new(false);
/// 托盘菜单请求一键切换双视觉主题 (Glass <-> Cyber)
pub static TOGGLE_THEME_FLAG: AtomicBool = AtomicBool::new(false);
/// 托盘菜单请求退出程序（通知主循环先行落盘缓存后退出）
pub static QUIT_APP_FLAG: AtomicBool = AtomicBool::new(false);

/// 非 Windows 平台上的显隐控制信号 (0 = 无, 1 = 显示, 2 = 隐藏)
#[cfg_attr(target_os = "windows", allow(dead_code))]
pub static PENDING_VISIBILITY_CMD: AtomicU8 = AtomicU8::new(0);
/// 非 Windows IPC 打开工作台指定页签 (-1 = 不改页签)
#[cfg_attr(target_os = "windows", allow(dead_code))]
pub static PENDING_SETTINGS_TAB: AtomicI8 = AtomicI8::new(-1);

static PENDING_TRAY_SWITCHES: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

/// 供系统托盘构建的「工具 -> 渠道列表」快速切换菜单数据
#[derive(Debug, Clone)]
pub struct TrayToolMenu {
    pub tool_id: String,
    pub tool_name: String,
    pub profiles: Vec<(String, String, bool)>,
}

pub fn take_pending_switches() -> Vec<(String, String)> {
    if let Ok(mut guard) = PENDING_TRAY_SWITCHES.lock() {
        std::mem::take(&mut *guard)
    } else {
        Vec::new()
    }
}

const MENU_ID_UPDATE: &str = "hud::update";
const MENU_ID_SHOW: &str = "hud::show";
const MENU_ID_SETTINGS: &str = "hud::settings";
const MENU_ID_SWITCHER: &str = "hud::switcher";
const MENU_ID_CLICK_THROUGH: &str = "hud::click_through";
const MENU_ID_THEME: &str = "hud::theme";
const MENU_ID_RESET: &str = "hud::reset";
const MENU_ID_QUIT: &str = "hud::quit";
const SWITCH_ID_PREFIX: &str = "switch::";

static EGUI_CTX: std::sync::OnceLock<eframe::egui::Context> = std::sync::OnceLock::new();
#[cfg(not(target_os = "windows"))]
static HUD_VISIBLE: AtomicBool = AtomicBool::new(true);

pub fn register_context(ctx: eframe::egui::Context) {
    let _ = EGUI_CTX.set(ctx);
}

/// 生成超采样抗锯齿 32x32 仪表盘光环图标 (用于系统托盘与窗口图标)
pub fn build_app_icon_rgba() -> (Vec<u8>, u32, u32) {
    let width = 32u32;
    let height = 32u32;
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let dx = x as f32 - 15.5;
            let dy = y as f32 - 15.5;
            let dist = (dx * dx + dy * dy).sqrt();
            if dist <= 14.8 {
                let edge_aa = ((14.8 - dist) / 1.1).clamp(0.0, 1.0);
                let (r, g, b) = if dist <= 5.2 {
                    // 核心脉冲青蓝
                    (96u8, 165u8, 250u8)
                } else if dist <= 11.4 {
                    // 深曜石底盘
                    (15u8, 23u8, 42u8)
                } else {
                    // 翡翠绿能量外环
                    (52u8, 211u8, 153u8)
                };
                rgba.extend_from_slice(&[r, g, b, (edge_aa * 255.0) as u8]);
            } else {
                rgba.extend_from_slice(&[0, 0, 0, 0]);
            }
        }
    }
    (rgba, width, height)
}

#[cfg(target_os = "windows")]
pub fn find_hud_hwnd() -> HWND {
    let title: Vec<u16> = OsStr::new("AI Token HUD Bar")
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let hwnd = unsafe { FindWindowW(std::ptr::null(), title.as_ptr()) };
    if !hwnd.is_null() {
        let mut pid = 0;
        unsafe {
            GetWindowThreadProcessId(hwnd, &mut pid);
        }
        if pid == std::process::id() {
            return hwnd;
        }
    }
    std::ptr::null_mut()
}

#[cfg(target_os = "windows")]
#[allow(dead_code)]
pub fn is_hud_visible() -> bool {
    let hwnd = find_hud_hwnd();
    if !hwnd.is_null() {
        unsafe { IsWindowVisible(hwnd) != 0 }
    } else {
        true
    }
}

#[cfg(not(target_os = "windows"))]
#[allow(dead_code)]
pub fn is_hud_visible() -> bool {
    HUD_VISIBLE.load(Ordering::SeqCst)
}

#[cfg(target_os = "windows")]
pub fn hide_hud() {
    let hwnd = find_hud_hwnd();
    if !hwnd.is_null() {
        unsafe {
            ShowWindow(hwnd, SW_HIDE);
        }
    }
}

#[cfg(not(target_os = "windows"))]
pub fn hide_hud() {
    HUD_VISIBLE.store(false, Ordering::SeqCst);
    PENDING_VISIBILITY_CMD.store(2, Ordering::SeqCst);
    if let Some(ctx) = EGUI_CTX.get() {
        ctx.send_viewport_cmd_to(
            eframe::egui::ViewportId::ROOT,
            eframe::egui::ViewportCommand::Visible(false),
        );
        ctx.request_repaint();
    }
}

#[cfg(target_os = "windows")]
pub fn show_hud() {
    let hwnd = find_hud_hwnd();
    if !hwnd.is_null() {
        unsafe {
            ShowWindow(hwnd, SW_SHOW);
            SetForegroundWindow(hwnd);
        }
    }
}

#[cfg(not(target_os = "windows"))]
pub fn show_hud() {
    HUD_VISIBLE.store(true, Ordering::SeqCst);
    PENDING_VISIBILITY_CMD.store(1, Ordering::SeqCst);
    if let Some(ctx) = EGUI_CTX.get() {
        ctx.send_viewport_cmd_to(
            eframe::egui::ViewportId::ROOT,
            eframe::egui::ViewportCommand::Visible(true),
        );
        ctx.send_viewport_cmd_to(
            eframe::egui::ViewportId::ROOT,
            eframe::egui::ViewportCommand::Focus,
        );
        ctx.request_repaint();
    }
}

#[cfg(target_os = "windows")]
pub fn toggle_hud_visibility() {
    let hwnd = find_hud_hwnd();
    if !hwnd.is_null() {
        unsafe {
            let visible = IsWindowVisible(hwnd) != 0;
            if visible {
                ShowWindow(hwnd, SW_HIDE);
            } else {
                ShowWindow(hwnd, SW_SHOW);
                SetForegroundWindow(hwnd);
            }
        }
    }
}

#[cfg(not(target_os = "windows"))]
pub fn toggle_hud_visibility() {
    if is_hud_visible() {
        hide_hud();
    } else {
        show_hud();
    }
}

pub fn show_hud_and_open_settings() {
    OPEN_SETTINGS_FLAG.store(true, Ordering::SeqCst);
    show_hud();
}

#[allow(dead_code)]
pub struct SystemTray {
    _tray: TrayIcon,
}

impl SystemTray {
    fn format_labels(
        lang: crate::i18n::Lang,
        click_through: bool,
        theme_kind: ThemeKind,
    ) -> (String, String, String, String, String, String, String) {
        if lang.is_en() {
            let ct = if click_through {
                "✓ Click-Through Mode (Ctrl+Alt+T)".to_string()
            } else {
                "   Click-Through Mode (Ctrl+Alt+T)".to_string()
            };
            let th = match theme_kind {
                ThemeKind::Glass => "Switch Theme: Modern Glass → Cyber OSD".to_string(),
                ThemeKind::Cyber => "Switch Theme: Cyber OSD → Modern Glass".to_string(),
            };
            (
                "Show / Hide HUD Bar (Ctrl+Alt+H)".to_string(),
                ct,
                th,
                "Analytics & Settings Studio".to_string(),
                "Switch Local Provider".to_string(),
                "Reset Position to Top Center".to_string(),
                "Quit AI Token HUD".to_string(),
            )
        } else {
            let ct = if click_through {
                "✓ 鼠标穿透模式 (Ctrl+Alt+T · 点击关闭)".to_string()
            } else {
                "   开启鼠标穿透模式 (Ctrl+Alt+T)".to_string()
            };
            let th = match theme_kind {
                ThemeKind::Glass => "切换主题：当前「极客玻璃」→ 硬核遥测".to_string(),
                ThemeKind::Cyber => "切换主题：当前「硬核遥测」→ 极客玻璃".to_string(),
            };
            (
                "显示 / 隐藏 HUD 悬浮窗 (Ctrl+Alt+H)".to_string(),
                ct,
                th,
                "打开统计与设置工作台".to_string(),
                "快速切换本地渠道".to_string(),
                "复位到屏幕顶部居中".to_string(),
                "退出 AI Token HUD".to_string(),
            )
        }
    }

    fn build_menu(
        lang: crate::i18n::Lang,
        click_through: bool,
        theme_kind: ThemeKind,
        switch_menus: &[TrayToolMenu],
        available_update: Option<&str>,
    ) -> Menu {
        let menu = Menu::new();
        let (show_l, ct_l, th_l, set_l, sw_l, rst_l, quit_l) =
            Self::format_labels(lang, click_through, theme_kind);

        if let Some(ver) = available_update {
            let upd_l = if lang.is_en() {
                format!("⬆ Update Available {} (Click to Update)", ver)
            } else {
                format!("⬆ 发现新版本 {}（点击打开更新）", ver)
            };
            let _ = menu.append(&MenuItem::with_id(
                MenuId::new(MENU_ID_UPDATE),
                upd_l,
                true,
                None,
            ));
            let _ = menu.append(&PredefinedMenuItem::separator());
        }

        let show_item = MenuItem::with_id(MenuId::new(MENU_ID_SHOW), show_l, true, None);
        let settings_item = MenuItem::with_id(MenuId::new(MENU_ID_SETTINGS), set_l, true, None);
        let click_through_item =
            MenuItem::with_id(MenuId::new(MENU_ID_CLICK_THROUGH), ct_l, true, None);
        let theme_item = MenuItem::with_id(MenuId::new(MENU_ID_THEME), th_l, true, None);
        let reset_item = MenuItem::with_id(MenuId::new(MENU_ID_RESET), rst_l, true, None);
        let quit_item = MenuItem::with_id(MenuId::new(MENU_ID_QUIT), quit_l, true, None);

        let switch_submenu = Submenu::new(sw_l, true);
        if switch_menus.is_empty() {
            let none_lbl = if lang.is_en() {
                "(No supported tools installed)"
            } else {
                "（未检测到已安装的受支持工具）"
            };
            let _ = switch_submenu.append(&MenuItem::new(none_lbl, false, None));
        }
        for tm in switch_menus {
            let active_name = tm
                .profiles
                .iter()
                .find(|(_, _, active)| *active)
                .map(|(_, name, _)| name.as_str());
            let tool_label = match active_name {
                Some(n) => format!("{} · {}", tm.tool_name, n),
                None => tm.tool_name.clone(),
            };
            let tool_sub = Submenu::new(tool_label, true);
            if tm.profiles.is_empty() {
                let empty_lbl = if lang.is_en() {
                    "(No profiles yet)"
                } else {
                    "（暂无预设，请打开管理页添加或导入）"
                };
                let _ = tool_sub.append(&MenuItem::new(empty_lbl, false, None));
            } else {
                for (pid, pname, is_active) in &tm.profiles {
                    let prefix = if *is_active { "✓ " } else { "   " };
                    let item_id = MenuId::new(format!("{}{}::{}", SWITCH_ID_PREFIX, tm.tool_id, pid));
                    let item = MenuItem::with_id(item_id, format!("{}{}", prefix, pname), true, None);
                    let _ = tool_sub.append(&item);
                }
            }
            let _ = switch_submenu.append(&tool_sub);
        }
        let _ = switch_submenu.append(&PredefinedMenuItem::separator());
        let manage_lbl = if lang.is_en() {
            "Manage & Import Providers…"
        } else {
            "管理与导入本地渠道…"
        };
        let _ = switch_submenu.append(&MenuItem::with_id(
            MenuId::new(MENU_ID_SWITCHER),
            manage_lbl,
            true,
            None,
        ));

        let _ = menu.append(&show_item);
        let _ = menu.append(&settings_item);
        let _ = menu.append(&switch_submenu);
        let _ = menu.append(&PredefinedMenuItem::separator());
        let _ = menu.append(&click_through_item);
        let _ = menu.append(&theme_item);
        let _ = menu.append(&reset_item);
        let _ = menu.append(&PredefinedMenuItem::separator());
        let _ = menu.append(&quit_item);
        menu
    }

    pub fn sync_state(
        &self,
        lang: crate::i18n::Lang,
        click_through: bool,
        theme_kind: ThemeKind,
        switch_menus: &[TrayToolMenu],
        available_update: Option<&str>,
    ) {
        let menu = Self::build_menu(
            lang,
            click_through,
            theme_kind,
            switch_menus,
            available_update,
        );
        self._tray.set_menu(Some(Box::new(menu)));
    }

    pub fn set_tooltip(&self, tip: &str) {
        let _ = self._tray.set_tooltip(Some(tip));
    }

    pub fn new(
        ctx: eframe::egui::Context,
        lang: crate::i18n::Lang,
        click_through: bool,
        theme_kind: ThemeKind,
        switch_menus: &[TrayToolMenu],
        available_update: Option<&str>,
    ) -> Option<Self> {
        register_context(ctx.clone());
        let (rgba, width, height) = build_app_icon_rgba();
        let icon = tray_icon::Icon::from_rgba(rgba, width, height).ok()?;

        let menu = Self::build_menu(
            lang,
            click_through,
            theme_kind,
            switch_menus,
            available_update,
        );
        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip("AI Token HUD")
            .with_icon(icon)
            .build()
            .ok()?;

        tray_icon::menu::MenuEvent::set_event_handler(Some(move |event: tray_icon::menu::MenuEvent| {
            let id_str = event.id.as_ref();
            if id_str == MENU_ID_QUIT {
                QUIT_APP_FLAG.store(true, Ordering::SeqCst);
            } else if id_str == MENU_ID_SHOW {
                toggle_hud_visibility();
            } else if id_str == MENU_ID_CLICK_THROUGH {
                TOGGLE_CLICK_THROUGH_FLAG.store(true, Ordering::SeqCst);
            } else if id_str == MENU_ID_THEME {
                TOGGLE_THEME_FLAG.store(true, Ordering::SeqCst);
            } else if id_str == MENU_ID_SETTINGS {
                show_hud_and_open_settings();
            } else if id_str == MENU_ID_UPDATE {
                PENDING_SETTINGS_TAB.store(3, Ordering::SeqCst);
                show_hud_and_open_settings();
            } else if id_str == MENU_ID_SWITCHER {
                PENDING_SETTINGS_TAB.store(6, Ordering::SeqCst);
                show_hud_and_open_settings();
            } else if id_str == MENU_ID_RESET {
                RESET_POSITION_FLAG.store(true, Ordering::SeqCst);
                show_hud();
            } else if let Some(rest) = id_str.strip_prefix(SWITCH_ID_PREFIX) {
                if let Some((tool_id, profile_id)) = rest.split_once("::") {
                    if let Ok(mut guard) = PENDING_TRAY_SWITCHES.lock() {
                        guard.push((tool_id.to_string(), profile_id.to_string()));
                    }
                }
            }
            ctx.request_repaint();
        }));

        tray_icon::TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
            match event {
                TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. }
                | TrayIconEvent::DoubleClick { button: MouseButton::Left, .. } => {
                    toggle_hud_visibility();
                }
                _ => {}
            }
        }));

        Some(Self { _tray: tray })
    }
}
