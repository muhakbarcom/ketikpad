//! Starting with Windows: an entry in the list of programs Windows runs after signing in.

use std::path::{Path, PathBuf};
use windows::{
    core::*,
    Win32::{Foundation::ERROR_SUCCESS, System::Registry::*},
};

const RUN: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
/// Where Windows notes what was turned off in Task Manager or Settings.
const APPROVED: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run";
const NAME: PCWSTR = w!("Ketikpad");
/// What the entry was called up to version 0.4.
const OLD_NAME: PCWSTR = w!("SlashPad");
/// Tells a copy to wait next to the clock instead of showing its window.
pub const HIDDEN: &str = "--hidden";

pub fn is_on() -> bool {
    is_on_in(RUN, APPROVED)
}

pub fn set(on: bool, exe: &Path) -> Result<()> {
    set_in(RUN, APPROVED, on, exe)
}

/// Points the entry here if the exe it starts is gone, as after moving the app.
/// One under the old name comes along, turned off if it was.
pub fn repair(exe: &Path) {
    let _ = adopt(RUN, APPROVED, exe);
    if entry(RUN).is_some_and(|old| !old.exists()) {
        let _ = write(RUN, exe);
    }
}

fn is_on_in(run: &str, approved: &str) -> bool {
    // An odd first byte means it was turned off there.
    entry(run).is_some() && read(approved, NAME, RRF_RT_REG_BINARY).and_then(|b| b.first().copied()).is_none_or(|b| b % 2 == 0)
}

fn set_in(run: &str, approved: &str, on: bool, exe: &Path) -> Result<()> {
    if on {
        write(run, exe)?;
    } else if entry(run).is_some() {
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(run), NAME) }.ok()?;
    }
    let _ = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(approved), NAME) };
    Ok(())
}

fn adopt(run: &str, approved: &str, exe: &Path) -> Result<()> {
    let Some(old) = read(run, OLD_NAME, RRF_RT_REG_SZ).and_then(started) else { return Ok(()) };
    // Another program by that name is none of our business.
    if !old.file_name().is_some_and(|n| n.to_string_lossy().to_lowercase().contains("slash-pad")) && old != exe {
        return Ok(());
    }
    if entry(run).is_none() {
        if let Some(b) = read(approved, OLD_NAME, RRF_RT_REG_BINARY) {
            let key = HSTRING::from(approved);
            unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, &key, NAME, REG_BINARY.0, Some(b.as_ptr() as _), b.len() as u32) }.ok()?;
        }
        write(run, exe)?;
    }
    for key in [run, approved] {
        let _ = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(key), OLD_NAME) };
    }
    Ok(())
}

fn write(run: &str, exe: &Path) -> Result<()> {
    let text = HSTRING::from(format!("\"{}\" {HIDDEN}", exe.display()));
    let size = (text.len() as u32 + 1) * 2;
    unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(run), NAME, REG_SZ.0, Some(text.as_ptr() as _), size) }.ok()
}

/// The exe our entry starts.
fn entry(run: &str) -> Option<PathBuf> {
    read(run, NAME, RRF_RT_REG_SZ).and_then(started)
}

fn started(value: Vec<u8>) -> Option<PathBuf> {
    let units: Vec<u16> = value.as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes(*b)).collect();
    let text = String::from_utf16_lossy(&units);
    Some(text.trim_start_matches('"').split('"').next()?.into())
}

fn read(key: &str, name: PCWSTR, kind: REG_ROUTINE_FLAGS) -> Option<Vec<u8>> {
    let mut data = vec![0u8; 4096];
    let mut size = data.len() as u32;
    let key = HSTRING::from(key);
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, &key, name, kind, None, Some(data.as_mut_ptr() as _), Some(&mut size)) };
    (r == ERROR_SUCCESS).then(|| {
        data.truncate(size as usize);
        data
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Uses keys of its own, never the real list.
    #[test]
    fn the_entry_comes_and_goes() {
        let base = format!("Software\\KetikpadTest{}", std::process::id());
        let (run, approved) = (format!("{base}\\Run"), format!("{base}\\Approved"));
        let exe = Path::new("C:\\My apps\\ketikpad.exe");
        assert!(!is_on_in(&run, &approved));
        set_in(&run, &approved, false, exe).unwrap();
        set_in(&run, &approved, true, exe).unwrap();
        assert!(is_on_in(&run, &approved));
        assert_eq!(entry(&run).unwrap(), exe);
        let put = |first: u8| unsafe {
            let bytes = [first, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
            let key = HSTRING::from(&approved);
            RegSetKeyValueW(HKEY_CURRENT_USER, &key, NAME, REG_BINARY.0, Some(bytes.as_ptr() as _), 12).ok().unwrap();
        };
        put(3);
        assert!(!is_on_in(&run, &approved), "turned off in Task Manager");
        put(2);
        assert!(is_on_in(&run, &approved));
        put(3);
        set_in(&run, &approved, true, exe).unwrap();
        assert!(is_on_in(&run, &approved), "turned on again here");
        set_in(&run, &approved, false, exe).unwrap();
        assert!(!is_on_in(&run, &approved) && entry(&run).is_none());
        unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(&base)) }.ok().unwrap();
    }

    #[test]
    fn an_entry_under_the_old_name_comes_along() {
        let base = format!("Software\\KetikpadTestOld{}", std::process::id());
        let (run, approved) = (format!("{base}\\Run"), format!("{base}\\Approved"));
        let exe = Path::new("C:\\My apps\\ketikpad.exe");
        let put = |key: &str, kind: REG_VALUE_TYPE, bytes: &[u8]| unsafe {
            let (key, size) = (HSTRING::from(key), bytes.len() as u32);
            RegSetKeyValueW(HKEY_CURRENT_USER, &key, OLD_NAME, kind.0, Some(bytes.as_ptr() as _), size).ok().unwrap();
        };
        let old = |path: &str| -> Vec<u8> {
            format!("\"{path}\" --hidden\0").encode_utf16().flat_map(u16::to_le_bytes).collect()
        };
        adopt(&run, &approved, exe).unwrap();
        assert!(entry(&run).is_none(), "nothing to bring along");
        // Someone else's program with the same name stays as it is.
        put(&run, REG_SZ, &old("C:\\Other\\pad.exe"));
        adopt(&run, &approved, exe).unwrap();
        assert!(entry(&run).is_none() && read(&run, OLD_NAME, RRF_RT_REG_SZ).is_some());
        put(&run, REG_SZ, &old("C:\\My apps\\slash-pad.exe"));
        put(&approved, REG_BINARY, &[3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        adopt(&run, &approved, exe).unwrap();
        assert_eq!(entry(&run).unwrap(), exe);
        assert!(!is_on_in(&run, &approved), "still turned off");
        assert!(read(&run, OLD_NAME, RRF_RT_REG_SZ).is_none() && read(&approved, OLD_NAME, RRF_RT_REG_BINARY).is_none());
        unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(&base)) }.ok().unwrap();
    }
}
