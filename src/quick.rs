//! The small window, the keys that open it from any app, and the icon next to the clock.

use crate::{app::App, make_icon, menu::HOTKEYS, saved_placement, scale_of, Window};
use std::cell::RefCell;
use windows::{
    core::*,
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        UI::{Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
    },
};

/// Changes the window; `WPARAM` is one of the constants below. Posted, since showing, hiding and
/// moving a window sends it messages that need the state.
pub const WM_CHANGE: u32 = WM_APP + 3;
/// Go to the small window, or away from it if it is there already.
pub const SMALL: usize = 0;
/// Leave the small window for the full one, keeping its page.
pub const EXPAND: usize = 1;
/// Put the small window away.
pub const LEAVE: usize = 2;
/// Keep running next to the clock only.
pub const HIDE: usize = 3;
/// Bring the full window up. Also sent by a second copy that was started.
pub const OPEN: usize = 4;
/// What the mouse did to the icon next to the clock.
pub const WM_TRAY: u32 = WM_APP + 4;
const HOTKEY_ID: i32 = 1;
const TRAY_ID: u32 = 1;

/// How everything was when the small window came up.
pub struct Before {
    pub placement: WINDOWPLACEMENT,
    visible: bool,
    /// The window that was in use.
    front: HWND,
}

pub fn placement(hwnd: HWND) -> WINDOWPLACEMENT {
    let mut p = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
    let _ = unsafe { GetWindowPlacement(hwnd, &mut p) };
    p
}

fn keys(n: usize) -> (HOT_KEY_MODIFIERS, VIRTUAL_KEY) {
    let (m, k) = [
        (MOD_CONTROL | MOD_ALT, VK_N),
        (MOD_CONTROL | MOD_ALT, VK_SPACE),
        (MOD_CONTROL | MOD_SHIFT, VK_SPACE),
        (MOD_ALT | MOD_SHIFT, VK_N),
    ][n];
    (m | MOD_NOREPEAT, k)
}

fn tray(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: hwnd, uID: TRAY_ID, ..Default::default() }
}

fn copy_text(to: &mut [u16], text: &str) {
    let room = to.len() - 1;
    for (to, c) in to[..room].iter_mut().zip(text.encode_utf16()) {
        *to = c;
    }
}

/// Puts the icon next to the clock, again if need be.
pub fn show_tray(hwnd: HWND) {
    unsafe {
        let mut t = tray(hwnd);
        t.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
        t.uCallbackMessage = WM_TRAY;
        let size = GetSystemMetrics(SM_CXSMICON).max(16);
        let icon = make_icon(size);
        t.hIcon = icon.unwrap_or_default();
        copy_text(&mut t.szTip, "Ketikpad");
        let _ = Shell_NotifyIconW(NIM_ADD, &t);
        if let Some(icon) = icon {
            let _ = DestroyIcon(icon);
        }
    }
}

/// Sent by Explorer when it starts again, having forgotten every icon.
pub fn taskbar_created() -> u32 {
    static ID: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *ID.get_or_init(|| unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) })
}

pub fn hide_tray(hwnd: HWND) {
    let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &tray(hwnd)) };
}

/// Brings the global keys and the icon in step with the setting.
pub fn sync_hotkey(hwnd: HWND, app: &mut App, now: &mut Option<usize>, starting: bool) {
    let want = app.hotkey();
    if want == *now {
        return;
    }
    unsafe {
        if now.is_some() {
            let _ = UnregisterHotKey(Some(hwnd), HOTKEY_ID);
        }
        if let Some(n) = want {
            let register = |n: usize| {
                let (m, k) = keys(n);
                RegisterHotKey(Some(hwnd), HOTKEY_ID, m, k.0 as u32).is_ok()
            };
            if !register(n) {
                // Taken only for now, perhaps, if it worked before.
                app.hotkey_taken(n, if starting { want } else { *now });
                if let (false, Some(old)) = (starting, *now) {
                    register(old);
                }
            }
        }
    }
    *now = app.hotkey();
    match *now {
        Some(_) => show_tray(hwnd),
        None => hide_tray(hwnd),
    }
}

type Cell<'a> = &'a RefCell<Window>;

pub fn change(hwnd: HWND, cell: Cell, what: usize) {
    let small = cell.try_borrow().is_ok_and(|w| w.small.is_some());
    match what {
        // From any app, the keys first bring a small window forward that is behind others.
        SMALL if small && unsafe { GetForegroundWindow() } == hwnd => leave(hwnd, cell, LEAVE),
        SMALL => enter(hwnd, cell),
        LEAVE | EXPAND if small => leave(hwnd, cell, what),
        HIDE => hide(hwnd, cell),
        OPEN if small => leave(hwnd, cell, OPEN),
        OPEN => show(hwnd, cell),
        _ => {}
    }
}

fn enter(hwnd: HWND, cell: Cell) {
    unsafe {
        let front = GetForegroundWindow();
        let place = {
            let Ok(mut win) = cell.try_borrow_mut() else { return };
            if win.small.is_none() {
                let before = Before { placement: placement(hwnd), visible: IsWindowVisible(hwnd).as_bool(), front };
                win.small = Some(before);
                let place = saved_placement(&win.app.store, "small").map_or_else(|| corner(hwnd), |p| p.0);
                win.app.enter_small();
                Some(place)
            } else {
                // It may be from yesterday.
                win.app.enter_small();
                None
            }
        };
        if let Some(r) = place {
            let p = WINDOWPLACEMENT {
                length: size_of::<WINDOWPLACEMENT>() as u32,
                rcNormalPosition: r,
                showCmd: SW_SHOWNORMAL.0 as u32,
                ..Default::default()
            };
            let _ = SetWindowPlacement(hwnd, &p);
        } else if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let _ = SetForegroundWindow(hwnd);
        step(hwnd, cell);
    }
}

fn leave(hwnd: HWND, cell: Cell, how: usize) {
    unsafe {
        let (before, max) = {
            let Ok(mut win) = cell.try_borrow_mut() else { return };
            if !win.app.leave_small(how == EXPAND) {
                win.sync(hwnd);
                return;
            }
            let r = placement(hwnd).rcNormalPosition;
            win.app.store.set("small", format!("{},{},{},{},0", r.left, r.top, r.right, r.bottom));
            let Some(before) = win.small.take() else { return };
            let max = is_max(&before.placement) || win.show_max;
            win.show_max = max && !before.visible && how == LEAVE;
            (before, max)
        };
        let mut p = before.placement;
        p.showCmd = match how {
            LEAVE if !before.visible => SW_HIDE,
            LEAVE if p.showCmd == SW_SHOWMINIMIZED.0 as u32 => SW_SHOWMINNOACTIVE,
            _ if max => SW_SHOWMAXIMIZED,
            _ => SW_SHOWNORMAL,
        }
        .0 as u32;
        let _ = SetWindowPlacement(hwnd, &p);
        step(hwnd, cell);
        if how != LEAVE {
            let _ = SetForegroundWindow(hwnd);
        } else if before.front != hwnd && IsWindow(Some(before.front)).as_bool() {
            // Back to what was being done, with our window right behind it.
            let _ = SetForegroundWindow(before.front);
        }
    }
}

/// Whether the window is as large as the screen, or will be once it is no longer minimized.
pub fn is_max(p: &WINDOWPLACEMENT) -> bool {
    let minimized = p.showCmd == SW_SHOWMINIMIZED.0 as u32;
    p.showCmd == SW_SHOWMAXIMIZED.0 as u32 || minimized && p.flags.contains(WPF_RESTORETOMAXIMIZED)
}

fn hide(hwnd: HWND, cell: Cell) {
    unsafe {
        let _ = ShowWindow(hwnd, SW_HIDE);
        let Ok(mut win) = cell.try_borrow_mut() else { return };
        // Say once where it went.
        if win.app.store.get("told") != Some("yes") {
            win.app.store.set("told", "yes");
            let mut t = tray(hwnd);
            t.uFlags = NIF_INFO;
            t.dwInfoFlags = NIIF_NONE;
            let key = win.app.hotkey().map_or("", |n| HOTKEYS[n]);
            copy_text(&mut t.szInfoTitle, "Ketikpad is still here");
            copy_text(&mut t.szInfo, &format!("Press {key} to write something down. Right-click this icon to quit."));
            let _ = Shell_NotifyIconW(NIM_MODIFY, &t);
        }
    }
}

fn show(hwnd: HWND, cell: Cell) {
    unsafe {
        let max = cell.try_borrow_mut().is_ok_and(|mut w| std::mem::take(&mut w.show_max));
        if max {
            let _ = ShowWindow(hwnd, SW_SHOWMAXIMIZED);
        } else if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        } else {
            let _ = ShowWindow(hwnd, SW_SHOW);
        }
        let _ = SetForegroundWindow(hwnd);
        step(hwnd, cell);
    }
}

/// The window was changed without the state at hand; catch up.
fn step(hwnd: HWND, cell: Cell) {
    if let Ok(mut win) = cell.try_borrow_mut() {
        let mut c = RECT::default();
        let _ = unsafe { GetClientRect(hwnd, &mut c) };
        if c.right > 0 && c.bottom > 0 {
            win.app.view.resize(c.right, c.bottom, scale_of(hwnd));
        }
        win.sync(hwnd);
    }
}

/// Where the small window first shows up: at the bottom right of the screen the mouse is on.
fn corner(hwnd: HWND) -> RECT {
    unsafe {
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromPoint(p, MONITOR_DEFAULTTOPRIMARY), &mut info);
        let (work, all) = (info.rcWork, info.rcMonitor);
        let px = |v: f32| (v * scale_of(hwnd)) as i32;
        // Placements count from the corner of the work area, not of the screen.
        let (right, bottom) = (work.right - (work.left - all.left) - px(20.0), work.bottom - (work.top - all.top) - px(20.0));
        RECT { left: right - px(420.0), top: bottom - px(460.0), right, bottom }
    }
}

/// The menu of the icon next to the clock. Returns what to do.
pub fn tray_menu(hwnd: HWND, hotkey: Option<usize>) -> Option<usize> {
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        let quick = format!("Quick note\t{}", hotkey.map_or("", |n| HOTKEYS[n]));
        let _ = AppendMenuW(menu, MF_STRING, OPEN, w!("Open Ketikpad"));
        let _ = AppendMenuW(menu, MF_STRING, SMALL + 10, &HSTRING::from(quick));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(menu, MF_STRING, QUIT, w!("Quit Ketikpad"));
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        // Without this the menu would stay open after a click elsewhere.
        let _ = SetForegroundWindow(hwnd);
        let chosen = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, p.x, p.y, None, hwnd, None).0 as usize;
        let _ = DestroyMenu(menu);
        match chosen {
            0 => None,
            n if n == SMALL + 10 => Some(SMALL),
            n => Some(n),
        }
    }
}

pub const QUIT: usize = 9;
