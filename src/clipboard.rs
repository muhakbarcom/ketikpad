//! Plain text in and out of the Windows clipboard.

use windows::Win32::{
    Foundation::*,
    System::{DataExchange::*, Memory::*},
};

const CF_UNICODETEXT: u32 = 13;

struct Guard;

impl Guard {
    /// Another program may hold the clipboard for a moment, so try a few times.
    fn open(hwnd: HWND) -> Option<Self> {
        for _ in 0..8 {
            if unsafe { OpenClipboard(Some(hwnd)) }.is_ok() {
                return Some(Self);
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        None
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

pub fn write(hwnd: HWND, text: &str) -> bool {
    let Some(_guard) = Guard::open(hwnd) else { return false };
    let wide: Vec<u16> = text.replace('\n', "\r\n").encode_utf16().chain([0]).collect();
    unsafe {
        let Ok(mem) = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2) else { return false };
        let dst = GlobalLock(mem) as *mut u16;
        if dst.is_null() {
            let _ = GlobalFree(Some(mem));
            return false;
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), dst, wide.len());
        let _ = GlobalUnlock(mem);
        let ok = EmptyClipboard().is_ok() && SetClipboardData(CF_UNICODETEXT, Some(HANDLE(mem.0))).is_ok();
        if !ok {
            let _ = GlobalFree(Some(mem));
        }
        ok
    }
}

/// Clipboard text with `\n` line ends and no control characters.
pub fn read(hwnd: HWND) -> Option<String> {
    let _guard = Guard::open(hwnd)?;
    unsafe {
        let mem = HGLOBAL(GetClipboardData(CF_UNICODETEXT).ok()?.0);
        let src = GlobalLock(mem) as *const u16;
        if src.is_null() {
            return None;
        }
        let wide = std::slice::from_raw_parts(src, GlobalSize(mem) / 2);
        let len = wide.iter().position(|&c| c == 0).unwrap_or(wide.len());
        let text = String::from_utf16_lossy(&wide[..len]);
        let _ = GlobalUnlock(mem);
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        Some(text.chars().filter(|&c| c == '\n' || c == '\t' || !c.is_control()).collect())
    }
}
