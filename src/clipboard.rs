//! Text in and out of the Windows clipboard, and pictures out of it.

use crate::picture;
use std::path::PathBuf;
use windows::{
    core::w,
    Win32::{
        Foundation::*,
        Graphics::Gdi::HBITMAP,
        System::{DataExchange::*, Memory::*},
        UI::Shell::{DragQueryFileW, HDROP},
    },
};

const CF_BITMAP: u32 = 2;
const CF_UNICODETEXT: u32 = 13;
const CF_HDROP: u32 = 15;

/// Pictures on the clipboard: copied files, or the bytes of a PNG file.
pub enum Pictures {
    Files(Vec<PathBuf>),
    Png(Vec<u8>),
}

pub fn pictures(hwnd: HWND) -> Option<Pictures> {
    let _guard = Guard::open(hwnd)?;
    unsafe {
        if let Ok(files) = GetClipboardData(CF_HDROP) {
            return Some(Pictures::Files(dropped(HDROP(files.0))));
        }
        // Browsers and editors offer this besides a bitmap; it keeps transparency.
        if let Ok(png) = GetClipboardData(RegisterClipboardFormatW(w!("PNG"))) {
            let mem = HGLOBAL(png.0);
            let src = GlobalLock(mem) as *const u8;
            if !src.is_null() {
                let bytes = std::slice::from_raw_parts(src, GlobalSize(mem)).to_vec();
                let _ = GlobalUnlock(mem);
                if bytes.starts_with(b"\x89PNG") {
                    return Some(Pictures::Png(bytes));
                }
            }
        }
        let bitmap = GetClipboardData(CF_BITMAP).ok()?;
        picture::to_png(HBITMAP(bitmap.0)).ok().map(Pictures::Png)
    }
}

/// The files in a list that Windows made for copying or dragging them.
pub fn dropped(list: HDROP) -> Vec<PathBuf> {
    unsafe {
        let count = DragQueryFileW(list, u32::MAX, None);
        let file = |n| {
            let mut name = vec![0; DragQueryFileW(list, n, None) as usize + 1];
            let len = DragQueryFileW(list, n, Some(&mut name)) as usize;
            PathBuf::from(String::from_utf16_lossy(&name[..len]))
        };
        (0..count).map(file).collect()
    }
}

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
