//! Ketikpad: a lightweight, native notepad for Windows that types like Notion.
#![windows_subsystem = "windows"]

mod app;
mod autostart;
mod canvas;
mod clipboard;
mod editor;
mod markdown;
mod menu;
mod model;
mod picture;
mod quick;
mod store;
mod table;
mod update;
mod view;

use app::{App, Cursor, Mods, Request};
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
};
use store::Store;
use windows::{
    core::*,
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        System::{Com::*, LibraryLoader::GetModuleHandleW, Registry::*, Threading::CreateMutexW},
        UI::{Controls::WM_MOUSELEAVE, HiDpi::*, Input::Ime::*, Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
    },
};

const TIMER_SAVE: usize = 1;
const TIMER_CARET: usize = 2;
const TIMER_TIP: usize = 3;
/// Posted to ourselves to ask for picture files.
const WM_PICK: u32 = WM_APP + 2;
/// The app was called SlashPad up to 0.4. This and the mark in `main` keep that name, so that
/// an old copy and a new one never write to the same pages.
const CLASS: PCWSTR = w!("SlashPadWindow");

struct Window {
    app: App,
    /// First half of a character outside the basic plane, waiting for the second.
    high: Option<u16>,
    save_pending: bool,
    title: String,
    dark_frame: Option<bool>,
    on_top: bool,
    /// The global keys in use, as an index into `HOTKEYS`.
    hotkey: Option<usize>,
    started: bool,
    /// Set while the window is the small one.
    small: Option<quick::Before>,
    /// The hidden window fills the screen once it is shown again.
    show_max: bool,
    /// Really close, instead of staying next to the clock.
    quit: bool,
}

impl Window {
    fn set_autostart(&mut self, on: bool) {
        let done = std::env::current_exe().map_err(Error::from).and_then(|exe| autostart::set(on, &exe));
        self.app.autostart = Some(autostart::is_on());
        if let Err(e) = done {
            self.app.autostart_failed(e.message());
        }
    }

    /// Brings the window in step with the app after any event.
    fn sync(&mut self, hwnd: HWND) {
        unsafe {
            let _ = InvalidateRect(Some(hwnd), None, false);
            if self.app.dirty() && !self.save_pending {
                self.save_pending = true;
                SetTimer(Some(hwnd), TIMER_SAVE, 600, None);
            }
            if std::mem::take(&mut self.app.tip_wait) {
                SetTimer(Some(hwnd), TIMER_TIP, 450, None);
            }
            // Posted, so these run after this handler has let go of the state.
            let request = self.app.request.take();
            if request == Some(Request::PickPictures) {
                let _ = PostMessageW(Some(hwnd), WM_PICK, WPARAM(0), LPARAM(0));
            } else if matches!(request, Some(Request::Small | Request::Expand)) {
                let how = if request == Some(Request::Small) { quick::SMALL } else { quick::EXPAND };
                let _ = PostMessageW(Some(hwnd), quick::WM_CHANGE, WPARAM(how), LPARAM(0));
            } else if request == Some(Request::Autostart) {
                self.set_autostart(self.app.autostart != Some(true));
            } else if let Some(request) = request {
                let command = match request {
                    Request::Minimize => SC_MINIMIZE,
                    Request::Maximize if self.app.maximized => SC_RESTORE,
                    Request::Maximize => SC_MAXIMIZE,
                    _ => SC_CLOSE,
                };
                let _ = PostMessageW(Some(hwnd), WM_SYSCOMMAND, WPARAM(command as usize), LPARAM(0));
            }
            quick::sync_hotkey(hwnd, &mut self.app, &mut self.hotkey, !self.started);
            self.started = true;
            if self.hotkey.is_none() && self.app.autostart == Some(true) {
                self.set_autostart(false);
            }
            if self.app.on_top() != self.on_top {
                self.on_top = !self.on_top;
                let layer = if self.on_top { HWND_TOPMOST } else { HWND_NOTOPMOST };
                let _ = SetWindowPos(hwnd, Some(layer), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
            let title = self.app.title();
            if title != self.title {
                let _ = SetWindowTextW(hwnd, &HSTRING::from(&title));
                self.title = title;
            }
            let dark = self.app.view.is_dark();
            if self.dark_frame != Some(dark) {
                self.dark_frame = Some(dark);
                let on = BOOL::from(dark);
                let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &on as *const _ as _, 4);
            }
        }
    }
}

fn mods() -> Mods {
    let down = |k: VIRTUAL_KEY| unsafe { GetKeyState(k.0 as i32) < 0 };
    Mods { ctrl: down(VK_CONTROL), shift: down(VK_SHIFT), alt: down(VK_MENU) }
}

fn scale_of(hwnd: HWND) -> f32 {
    unsafe { GetDpiForWindow(hwnd).max(96) as f32 / 96.0 }
}

fn point(hwnd: HWND, l: LPARAM) -> (f32, f32) {
    let s = scale_of(hwnd);
    (l.0 as i16 as f32 / s, (l.0 >> 16) as i16 as f32 / s)
}

/// Thickness of the invisible edge used for resizing, in pixels.
fn frame_size(hwnd: HWND) -> i32 {
    unsafe {
        let dpi = GetDpiForWindow(hwnd).max(96);
        GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi)
    }
}

/// Lets the page reach the top edge, where Windows would put its title bar.
/// The other three edges, the shadow and the animations stay standard.
unsafe fn remove_title_bar(hwnd: HWND, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let rect = lp.0 as *mut RECT;
    let top = (*rect).top;
    let r = DefWindowProcW(hwnd, WM_NCCALCSIZE, wp, lp);
    // A maximized window hangs over the screen edge by the thickness of its frame.
    (*rect).top = top + if IsZoomed(hwnd).as_bool() { frame_size(hwnd) } else { 0 };
    r
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_NCCALCSIZE && wp.0 != 0 {
        return remove_title_bar(hwnd, wp, lp);
    }
    let cell = (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<Window>).as_ref();
    if msg == quick::WM_CHANGE || msg == WM_HOTKEY {
        if let Some(cell) = cell {
            quick::change(hwnd, cell, if msg == WM_HOTKEY { quick::SMALL } else { wp.0 });
        }
        return LRESULT(0);
    }
    if msg == quick::WM_TRAY {
        let hotkey = cell.and_then(|c| c.try_borrow().ok()).and_then(|w| w.hotkey);
        let chosen = match lp.0 as u32 {
            WM_LBUTTONUP => Some(quick::OPEN),
            WM_RBUTTONUP => quick::tray_menu(hwnd, hotkey),
            _ => None,
        };
        match (chosen, cell) {
            (Some(quick::QUIT), Some(cell)) => {
                if let Ok(mut win) = cell.try_borrow_mut() {
                    win.quit = true;
                }
                let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            (Some(what), Some(cell)) => quick::change(hwnd, cell, what),
            _ => {}
        }
        return LRESULT(0);
    }
    if msg == WM_PICK {
        // The window goes on painting while this is open, so nothing may be borrowed.
        let files = pick_pictures(hwnd).unwrap_or_default();
        if let Some(mut win) = cell.and_then(|c| c.try_borrow_mut().ok()) {
            win.app.add_files(&files);
            win.sync(hwnd);
        }
        return LRESULT(0);
    }
    // Some calls below make Windows send further messages before they return.
    // The state is busy then, and the default handling is right for those.
    if let Some(mut win) = cell.and_then(|c| c.try_borrow_mut().ok()) {
        if let Some(r) = handle(&mut win, hwnd, msg, wp, lp) {
            return r;
        }
    }
    if msg == quick::taskbar_created() && cell.is_some_and(|c| c.try_borrow().is_ok_and(|w| w.hotkey.is_some())) {
        quick::show_tray(hwnd);
    }
    if msg == WM_DESTROY {
        quick::hide_tray(hwnd);
        PostQuitMessage(0);
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

fn pick_pictures(hwnd: HWND) -> Result<Vec<PathBuf>> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        let types = w!("*.png;*.jpg;*.jpeg;*.gif;*.bmp;*.webp;*.tif;*.tiff");
        dialog.SetFileTypes(&[Common::COMDLG_FILTERSPEC { pszName: w!("Pictures"), pszSpec: types }])?;
        dialog.SetOptions(dialog.GetOptions()? | FOS_ALLOWMULTISELECT | FOS_FORCEFILESYSTEM | FOS_FILEMUSTEXIST)?;
        dialog.Show(Some(hwnd))?;
        let chosen = dialog.GetResults()?;
        let mut files = Vec::new();
        for n in 0..chosen.GetCount()? {
            let name = chosen.GetItemAt(n)?.GetDisplayName(SIGDN_FILESYSPATH)?;
            files.push(PathBuf::from(HSTRING::from_wide(name.as_wide()).to_os_string()));
            CoTaskMemFree(Some(name.0 as _));
        }
        Ok(files)
    }
}

unsafe fn handle(win: &mut Window, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    let app = &mut win.app;
    match msg {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut ps);
            if app.paint().is_ok() {
                app.view.canvas().blit(dc);
            }
            let _ = EndPaint(hwnd, &ps);
            return Some(LRESULT(0));
        }
        WM_NCHITTEST => {
            let hit = DefWindowProcW(hwnd, msg, wp, lp);
            if hit.0 as u32 != HTCLIENT {
                return Some(hit);
            }
            let mut p = POINT { x: lp.0 as i16 as i32, y: (lp.0 >> 16) as i16 as i32 };
            let _ = ScreenToClient(hwnd, &mut p);
            let s = scale_of(hwnd);
            let area = if !IsZoomed(hwnd).as_bool() && p.y < frame_size(hwnd) / 2 {
                HTTOP
            } else if app.is_title_bar(p.x as f32 / s, p.y as f32 / s) {
                HTCAPTION
            } else {
                HTCLIENT
            };
            return Some(LRESULT(area as isize));
        }
        WM_ERASEBKGND => return Some(LRESULT(1)),
        WM_SIZE => {
            if wp.0 as u32 != SIZE_MINIMIZED {
                app.maximized = wp.0 as u32 == SIZE_MAXIMIZED;
                app.view.resize((lp.0 & 0xFFFF) as i32, (lp.0 >> 16 & 0xFFFF) as i32, scale_of(hwnd));
            }
        }
        WM_DPICHANGED => {
            let r = *(lp.0 as *const RECT);
            let mut c = RECT::default();
            let flags = SWP_NOZORDER | SWP_NOACTIVATE;
            let _ = SetWindowPos(hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, flags);
            let _ = GetClientRect(hwnd, &mut c);
            app.view.resize(c.right, c.bottom, scale_of(hwnd));
        }
        WM_GETMINMAXINFO => {
            let s = scale_of(hwnd);
            let info = &mut *(lp.0 as *mut MINMAXINFO);
            let (w, h) = if app.is_small() { (330.0, 240.0) } else { (560.0, 360.0) };
            info.ptMinTrackSize = POINT { x: (w * s) as i32, y: (h * s) as i32 };
            return Some(LRESULT(0));
        }
        // A double click on its bar opens the full window rather than a small one that fills the screen.
        WM_NCLBUTTONDBLCLK if app.is_small() => app.request = Some(Request::Expand),
        WM_SETTINGCHANGE => app.system_theme_changed(system_dark()),

        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let used = app.on_key(VIRTUAL_KEY(wp.0 as u16), mods());
            win.sync(hwnd);
            // Alt+F4 and friends still belong to Windows.
            return (used && msg == WM_KEYDOWN).then_some(LRESULT(0));
        }
        WM_CHAR => {
            let unit = wp.0 as u16;
            if (0xD800..0xDC00).contains(&unit) {
                win.high = Some(unit);
            } else {
                let units: Vec<u16> = win.high.take().into_iter().chain([unit]).collect();
                for c in char::decode_utf16(units).flatten() {
                    app.on_char(c);
                }
            }
        }
        WM_IME_STARTCOMPOSITION => {
            let (x, y) = app.caret_point();
            let s = scale_of(hwnd);
            let imc = ImmGetContext(hwnd);
            let form = COMPOSITIONFORM {
                dwStyle: CFS_POINT,
                ptCurrentPos: POINT { x: (x * s) as i32, y: (y * s) as i32 },
                ..Default::default()
            };
            let _ = ImmSetCompositionWindow(imc, &form);
            let _ = ImmReleaseContext(hwnd, imc);
            return None;
        }

        WM_MOUSEMOVE => {
            let (x, y) = point(hwnd, lp);
            app.on_mouse_move(x, y);
            let mut track = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                ..Default::default()
            };
            let _ = TrackMouseEvent(&mut track);
        }
        WM_MOUSELEAVE => app.on_mouse_leave(),
        WM_LBUTTONDOWN => {
            let (x, y) = point(hwnd, lp);
            SetCapture(hwnd);
            app.on_mouse_down(x, y, mods(), GetMessageTime() as u32);
        }
        WM_LBUTTONUP => {
            app.on_mouse_up();
            let _ = ReleaseCapture();
        }
        WM_DROPFILES => {
            let list = HDROP(wp.0 as _);
            let mut p = POINT::default();
            let _ = DragQueryPoint(list, &mut p);
            let files = clipboard::dropped(list);
            DragFinish(list);
            let s = scale_of(hwnd);
            app.drop_files(&files, p.x as f32 / s, p.y as f32 / s);
        }
        WM_MBUTTONDOWN => {
            let (x, y) = point(hwnd, lp);
            app.on_middle_click(x, y);
        }
        WM_XBUTTONDOWN => app.on_side_button((wp.0 >> 16) as u16 == XBUTTON1),
        WM_CAPTURECHANGED => app.cancel_drag(),
        WM_MOUSEWHEEL => {
            let mut p = POINT { x: lp.0 as i16 as i32, y: (lp.0 >> 16) as i16 as i32 };
            let _ = ScreenToClient(hwnd, &mut p);
            app.on_wheel(p.x as f32 / scale_of(hwnd), (wp.0 >> 16) as i16 as f32 / 120.0);
        }
        WM_SETCURSOR if (lp.0 & 0xFFFF) as u32 == HTCLIENT => {
            let id = match app.cursor() {
                Cursor::Arrow => IDC_ARROW,
                Cursor::Hand => IDC_HAND,
                Cursor::Text => IDC_IBEAM,
                Cursor::Wide => IDC_SIZEWE,
            };
            SetCursor(LoadCursorW(None, id).ok());
            return Some(LRESULT(1));
        }

        update::WM_UPDATE => app.updates_changed(),
        WM_TIMER if wp.0 == TIMER_SAVE => {
            let _ = KillTimer(Some(hwnd), TIMER_SAVE);
            win.save_pending = false;
            app.save();
        }
        WM_TIMER if wp.0 == TIMER_TIP => {
            let _ = KillTimer(Some(hwnd), TIMER_TIP);
            app.show_tip();
        }
        WM_TIMER if wp.0 == TIMER_CARET => app.caret_on = !app.caret_on,
        WM_SETFOCUS => {
            app.focused = true;
            app.caret_on = true;
            app.refresh_from_disk();
            app.check_daily();
            SetTimer(Some(hwnd), TIMER_CARET, GetCaretBlinkTime().clamp(200, 2000), None);
        }
        WM_KILLFOCUS => {
            app.focused = false;
            app.save();
            let _ = KillTimer(Some(hwnd), TIMER_CARET);
        }
        WM_CLOSE => {
            save_placement(win, hwnd);
            let app = &mut win.app;
            let leaving = app.restart || win.quit;
            if !leaving && win.small.is_some() {
                let _ = PostMessageW(Some(hwnd), quick::WM_CHANGE, WPARAM(quick::LEAVE), LPARAM(0));
                return Some(LRESULT(0));
            }
            if !leaving && win.hotkey.is_some() {
                if app.save() {
                    let _ = PostMessageW(Some(hwnd), quick::WM_CHANGE, WPARAM(quick::HIDE), LPARAM(0));
                }
                win.sync(hwnd);
                return Some(LRESULT(0));
            }
            if !app.save() {
                let text = w!("This page could not be saved. Close anyway and lose the latest changes?");
                if MessageBoxW(Some(hwnd), text, w!("Ketikpad"), MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2) != IDYES {
                    app.restart = false;
                    win.quit = false;
                    win.sync(hwnd);
                    return Some(LRESULT(0));
                }
            }
            return None;
        }
        // Windows is shutting down or signing out.
        WM_ENDSESSION if wp.0 != 0 => {
            app.save();
        }
        _ => return None,
    }
    win.sync(hwnd);
    Some(LRESULT(0))
}

/// Remembers where the full window is, or was before the small one took its place.
fn save_placement(win: &mut Window, hwnd: HWND) {
    let p = win.small.as_ref().map_or_else(|| quick::placement(hwnd), |b| b.placement);
    let r = p.rcNormalPosition;
    if r.right > r.left {
        let max = (quick::is_max(&p) || win.show_max) as i32;
        win.app.store.set("window", format!("{},{},{},{},{max}", r.left, r.top, r.right, r.bottom));
    }
}

/// The remembered window rectangle, unless its monitor is gone.
fn saved_placement(store: &Store, key: &str) -> Option<(RECT, bool)> {
    let n: Vec<i32> = store.get(key)?.split(',').filter_map(|v| v.parse().ok()).collect();
    let &[left, top, right, bottom, max] = n.as_slice() else { return None };
    let r = RECT { left, top, right, bottom };
    let seen = unsafe { !MonitorFromRect(&r, MONITOR_DEFAULTTONULL).is_invalid() };
    (seen && right > left && bottom > top).then_some((r, max == 1))
}

fn system_dark() -> bool {
    let (mut light, mut size) = (1u32, 4u32);
    unsafe {
        let _ = RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut light as *mut _ as _),
            Some(&mut size),
        );
    }
    light == 0
}

/// `KETIKPAD_DATA`, else a `data` folder next to the exe (portable use), else Documents\Ketikpad.
fn data_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("KETIKPAD_DATA") {
        return Some(dir.into());
    }
    let beside = std::env::current_exe().ok()?.with_file_name("data");
    if beside.is_dir() {
        return Some(beside);
    }
    unsafe {
        let path = SHGetKnownFolderPath(&FOLDERID_Documents, KF_FLAG_DEFAULT, None).ok()?;
        let dir = path.to_string().ok();
        CoTaskMemFree(Some(path.0 as _));
        Some(pages_in(Path::new(&dir?)))
    }
}

/// The folder for pages in Documents. The one from when the app was called SlashPad is renamed;
/// if that is not possible right now it is used as it is, and the next start tries again.
fn pages_in(documents: &Path) -> PathBuf {
    let (old, new) = (documents.join("SlashPad"), documents.join("Ketikpad"));
    // Other programs go by the old name too, so look for something of ours in it.
    let ours = |e: std::fs::DirEntry| e.file_name() == "settings.txt" || e.path().extension().is_some_and(|x| x == "md");
    let moves = !new.exists() && std::fs::read_dir(&old).is_ok_and(|d| d.flatten().any(ours));
    if moves && std::fs::rename(&old, &new).is_err() {
        return old;
    }
    new
}

/// Draws the app icon, a white slash on a dark rounded tile, so no .ico file is needed.
fn make_icon(size: i32) -> Option<HICON> {
    unsafe {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size,
                biHeight: -size,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let color = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
        let px = std::slice::from_raw_parts_mut(bits as *mut [u8; 4], (size * size) as usize);
        let s = size as f32;
        for (i, p) in px.iter_mut().enumerate() {
            let (x, y) = ((i as i32 % size) as f32 + 0.5, (i as i32 / size) as f32 + 0.5);
            // Signed distances, turned into coverage for smooth edges.
            let r = s * 0.22;
            let (dx, dy) = (((x - s / 2.0).abs() - s / 2.0 + r).max(0.0), ((y - s / 2.0).abs() - s / 2.0 + r).max(0.0));
            let tile = (r - dx.hypot(dy) + 0.5).clamp(0.0, 1.0);
            let ((ax, ay), (bx, by)) = ((s * 0.38, s * 0.76), (s * 0.62, s * 0.24));
            let t = (((x - ax) * (bx - ax) + (y - ay) * (by - ay)) / ((bx - ax).powi(2) + (by - ay).powi(2))).clamp(0.0, 1.0);
            let away = (x - ax - t * (bx - ax)).hypot(y - ay - t * (by - ay));
            let slash = (s * 0.065 - away + 0.5).clamp(0.0, 1.0);
            let mix = |dark: f32| (dark + (255.0 - dark) * slash) as u8;
            *p = [mix(47.0), mix(53.0), mix(55.0), (tile * 255.0) as u8];
        }
        let mask = CreateBitmap(size, size, 1, 1, None);
        let ii = ICONINFO { fIcon: TRUE, hbmMask: mask, hbmColor: color, ..Default::default() };
        let icon = CreateIconIndirect(&ii).ok();
        let _ = DeleteObject(color.into());
        let _ = DeleteObject(mask.into());
        icon
    }
}

fn fail(text: &str) {
    unsafe {
        MessageBoxW(None, &HSTRING::from(text), w!("Ketikpad"), MB_OK | MB_ICONERROR);
    }
}

fn main() -> Result<()> {
    unsafe {
        let quiet = std::env::args().any(|a| a == autostart::HIDDEN);
        // Two copies writing the same pages would trip over each other; show the first one instead.
        let mutex = CreateMutexW(None, false, w!("Local\\SlashPadSingleInstance"))?;
        let running = GetLastError() == ERROR_ALREADY_EXISTS;
        // A copy that was given its own folder cannot clash.
        if running && std::env::var_os("KETIKPAD_DATA").is_none() {
            if let Some(other) = FindWindowW(CLASS, None).ok().filter(|_| !quiet) {
                let mut id = 0;
                GetWindowThreadProcessId(other, Some(&mut id));
                let _ = AllowSetForegroundWindow(id);
                if IsWindowVisible(other).as_bool() {
                    if IsIconic(other).as_bool() {
                        let _ = ShowWindow(other, SW_RESTORE);
                    }
                    let _ = SetForegroundWindow(other);
                }
                let _ = PostMessageW(Some(other), quick::WM_CHANGE, WPARAM(quick::OPEN), LPARAM(0));
            }
            return Ok(());
        }
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);

        let Some(dir) = data_dir() else {
            fail("Could not find a folder to keep your pages in.");
            return Ok(());
        };
        let store = match Store::open(dir.clone()) {
            Ok(s) => s,
            Err(e) => {
                fail(&format!("Could not open {}:\n{e}", dir.display()));
                return Ok(());
            }
        };
        let placement = saved_placement(&store, "window");
        let exe = std::env::current_exe().unwrap_or_default();
        update::clean_up(exe.clone());

        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wnd_proc),
            hInstance: instance,
            hIcon: make_icon(48).unwrap_or_default(),
            hIconSm: make_icon(16 * GetDpiForSystem() as i32 / 96).unwrap_or_default(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            CLASS,
            w!("Ketikpad"),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            None,
            None,
            Some(instance),
            None,
        )?;

        let mut app = App::new(hwnd, store, system_dark())?;
        // Windows would start a copy that was given its own folder without telling it which.
        if std::env::var_os("KETIKPAD_DATA").is_none() {
            autostart::repair(&exe);
            app.autostart = Some(autostart::is_on());
        }
        let quiet = quiet && app.hotkey().is_some();
        let state = Box::new(RefCell::new(Window {
            app,
            high: None,
            save_pending: false,
            title: String::new(),
            dark_frame: None,
            on_top: false,
            hotkey: None,
            started: false,
            small: None,
            show_max: false,
            quit: false,
        }));
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, &*state as *const _ as isize);
        DragAcceptFiles(hwnd, true);

        // Apply the frame without a title bar before measuring anything.
        let keep = SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE;
        let _ = SetWindowPos(hwnd, None, 0, 0, 0, 0, keep | SWP_FRAMECHANGED);
        let mut show = SW_SHOWNORMAL;
        if let Some((r, max)) = placement {
            let mut p = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
            p.rcNormalPosition = r;
            p.showCmd = SW_HIDE.0 as u32;
            let _ = SetWindowPlacement(hwnd, &p);
            if max {
                show = SW_SHOWMAXIMIZED;
            }
        } else {
            let s = scale_of(hwnd);
            let flags = SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOMOVE;
            let _ = SetWindowPos(hwnd, None, 0, 0, (1080.0 * s) as i32, (760.0 * s) as i32, flags);
        }
        let mut c = RECT::default();
        let _ = GetClientRect(hwnd, &mut c);
        {
            let mut win = state.borrow_mut();
            win.app.view.resize(c.right, c.bottom, scale_of(hwnd));
            win.sync(hwnd);
        }
        if quiet {
            state.borrow_mut().show_max = show == SW_SHOWMAXIMIZED;
        } else {
            let _ = ShowWindow(hwnd, show);
        }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        if state.borrow().app.restart {
            // Let go of the single-instance mark first, or the new copy would leave again.
            let _ = CloseHandle(mutex);
            if let Err(e) = std::process::Command::new(&exe).spawn() {
                let back = update::undo_swap(&exe).is_ok();
                let now = if back { "The previous version is back in place." } else { "Please download Ketikpad again." };
                fail(&format!("The new version could not be started: {e}\n{now}"));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::pages_in;
    use std::fs;

    #[test]
    fn pages_move_to_the_new_folder_once() {
        let dir = std::env::temp_dir().join(format!("ketikpad-documents-{}", std::process::id()));
        let (old, new) = (dir.join("SlashPad"), dir.join("Ketikpad"));
        fs::create_dir_all(&dir).unwrap();
        assert_eq!(pages_in(&dir), new, "a first start");
        // A folder of another program by that name is left alone.
        fs::create_dir_all(&old).unwrap();
        fs::write(old.join("theirs.txt"), "x").unwrap();
        assert_eq!(pages_in(&dir), new);
        assert!(old.exists() && !new.exists());
        fs::create_dir_all(old.join("images")).unwrap();
        fs::write(old.join("images/1.png"), "picture").unwrap();
        fs::write(old.join("1.md"), "# Mine").unwrap();
        // While a file is open, the pages are found either way.
        let busy = fs::File::open(old.join("1.md")).unwrap();
        let first = pages_in(&dir);
        assert_eq!(fs::read_to_string(first.join("1.md")).unwrap(), "# Mine");
        drop(busy);
        assert_eq!(pages_in(&dir), new);
        assert_eq!(fs::read_to_string(new.join("1.md")).unwrap(), "# Mine");
        assert_eq!(fs::read_to_string(new.join("images/1.png")).unwrap(), "picture");
        assert!(!old.exists());
        // Never on top of pages that are already there.
        fs::create_dir_all(&old).unwrap();
        fs::write(old.join("2.md"), "# Later").unwrap();
        assert_eq!(pages_in(&dir), new);
        assert!(old.join("2.md").exists() && !new.join("2.md").exists());
        fs::remove_dir_all(&dir).unwrap();
    }
}
