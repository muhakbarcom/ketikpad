//! Looks for a newer release on GitHub, downloads it and swaps it in for the running exe.
//!
//! Every release carries `CHANGELOG.md`, whose first heading names the version it belongs to,
//! `slash-pad.exe`, and `slash-pad.exe.sha256`. Nothing about the user or their pages is sent.

use std::{
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
    sync::mpsc::{channel, Receiver, Sender},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows::{
    core::{w, HSTRING, PCWSTR},
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        Networking::WinHttp::*,
        Security::Cryptography::{BCryptHash, BCRYPT_SHA256_ALG_HANDLE},
        UI::WindowsAndMessaging::{PostMessageW, WM_APP},
    },
};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const CHANGELOG: &str = include_str!("../CHANGELOG.md");
/// Sent to the window when `Updater::poll` has something new.
pub const WM_UPDATE: u32 = WM_APP + 1;

/// Fixed when the app is built, so nothing on the user's PC can point it elsewhere.
/// Trying out updates needs a build of its own, made with `SLASHPAD_UPDATE_URL` set.
const RELEASES: &str = match option_env!("SLASHPAD_UPDATE_URL") {
    Some(url) => url,
    None => "https://github.com/muhakbarcom/slash-pad/releases",
};
const DAY: u64 = 86_400;

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Idle,
    Checking,
    Latest,
    /// A newer version is out; `found` tells which.
    Available,
    /// How much has arrived, in percent.
    Downloading(u32),
    /// Verified and waiting next to the exe.
    Ready,
    Failed(String),
    /// This is the first start after an update.
    Updated,
}

enum News {
    Checked(Result<String, String>),
    Progress(u32),
    Downloaded(Result<(), String>),
}

pub struct Updater {
    pub state: State,
    pub exe: PathBuf,
    /// The newer version, and the part of the changelog since this one.
    /// Kept when a download fails, so it can be tried again.
    found: Option<(String, String)>,
    /// Nobody asked for this check, so its failure is nobody's business.
    quiet: bool,
    tried: Option<Instant>,
    hwnd: HWND,
    news: (Sender<News>, Receiver<News>),
}

impl Updater {
    pub fn new(hwnd: HWND) -> Self {
        Self {
            state: State::Idle,
            exe: std::env::current_exe().unwrap_or_default(),
            found: None,
            quiet: false,
            tried: None,
            hwnd,
            news: channel(),
        }
    }

    pub fn busy(&self) -> bool {
        matches!(self.state, State::Checking | State::Downloading(_) | State::Ready)
    }

    pub fn check(&mut self) {
        self.quiet = false;
        if !self.busy() {
            self.start_check();
        }
    }

    /// Checks unasked, at most once a day. `last` is when a check last found nothing newer.
    pub fn check_daily(&mut self, last: Option<u64>) {
        let recent = last.is_some_and(|t| now().abs_diff(t) < DAY);
        // Being offline should not mean trying again at every click on the window.
        let tried = self.tried.is_some_and(|t| t.elapsed() < Duration::from_secs(3600));
        if matches!(self.state, State::Idle | State::Latest | State::Updated) && !recent && !tried {
            self.quiet = true;
            self.start_check();
        }
    }

    fn start_check(&mut self) {
        self.state = State::Checking;
        self.tried = Some(Instant::now());
        self.run(|_| {
            let log = fetch(&format!("{RELEASES}/latest/download/CHANGELOG.md"), 1 << 20, |_| {});
            News::Checked(log.map(|b| String::from_utf8_lossy(&b).into_owned()))
        });
    }

    pub fn download(&mut self) {
        let Some((version, _)) = self.found.clone().filter(|_| !self.busy()) else { return };
        self.state = State::Downloading(0);
        let to = beside(&self.exe, "new");
        self.run(move |tell| {
            let url = format!("{RELEASES}/download/v{version}/slash-pad.exe");
            let mut last = 0;
            let exe = fetch(&url, 64 << 20, |percent| {
                if percent != last {
                    last = percent;
                    tell(News::Progress(percent));
                }
            });
            let sum = fetch(&format!("{url}.sha256"), 1 << 12, |_| {});
            News::Downloaded(exe.and_then(|exe| {
                verify(&exe, &String::from_utf8_lossy(&sum?))?;
                fs::write(&to, exe).map_err(|e| cannot_write(&to, e))
            }))
        });
    }

    /// Does slow work on a thread of its own; news reaches the window as a message.
    fn run(&self, work: impl FnOnce(&dyn Fn(News)) -> News + Send + 'static) {
        let (sender, hwnd) = (self.news.0.clone(), self.hwnd.0 as usize);
        std::thread::spawn(move || {
            let tell = |news| {
                let _ = sender.send(news);
                let _ = unsafe { PostMessageW(Some(HWND(hwnd as _)), WM_UPDATE, WPARAM(0), LPARAM(0)) };
            };
            let last = work(&tell);
            tell(last);
        });
    }

    /// Takes in whatever the threads have found out. Returns true once nothing newer was found.
    pub fn poll(&mut self) -> bool {
        let mut latest = false;
        while let Ok(news) = self.news.1.try_recv() {
            self.state = match news {
                News::Checked(Ok(log)) => match newest(&log) {
                    Some(version) if number(version) > number(VERSION) => {
                        self.found = Some((version.to_string(), since(&log, VERSION)));
                        State::Available
                    }
                    Some(_) => {
                        latest = true;
                        State::Latest
                    }
                    None => State::Failed("The list of versions could not be read".into()),
                },
                News::Checked(Err(_)) if self.quiet => State::Idle,
                News::Checked(Err(e)) | News::Downloaded(Err(e)) => State::Failed(e),
                News::Progress(percent) => State::Downloading(percent),
                News::Downloaded(Ok(())) => State::Ready,
            };
        }
        latest
    }

    /// Whether a newer version is known, even if installing it has failed.
    pub fn found(&self) -> Option<&(String, String)> {
        self.found.as_ref()
    }

    /// Puts the downloaded exe in place of the running one, which Windows allows to be renamed.
    pub fn swap(&mut self) -> bool {
        let done = swap(&self.exe);
        if let Err(e) = &done {
            self.state = State::Failed(cannot_write(&self.exe, io::Error::new(e.kind(), e.to_string())));
        }
        done.is_ok()
    }
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |t| t.as_secs())
}

fn cannot_write(path: &Path, e: io::Error) -> String {
    format!("Could not write to {}: {e}", path.parent().unwrap_or(path).display())
}

/// `slash-pad.exe.new` for `slash-pad.exe`, whatever the exe is called.
fn beside(exe: &Path, what: &str) -> PathBuf {
    let mut name = OsString::from(exe);
    name.push(".");
    name.push(what);
    name.into()
}

fn swap(exe: &Path) -> io::Result<()> {
    let old = beside(exe, "old");
    fs::rename(exe, &old)?;
    fs::rename(beside(exe, "new"), exe).inspect_err(|_| {
        let _ = fs::rename(&old, exe);
    })
}

/// Goes back to the previous exe, for when the new one will not start.
pub fn undo_swap(exe: &Path) -> io::Result<()> {
    fs::rename(beside(exe, "old"), exe)
}

/// Removes what an update left behind. The old exe may still be closing, so this is patient.
pub fn clean_up(exe: PathBuf) {
    let left: Vec<PathBuf> = ["old", "new"].iter().map(|w| beside(&exe, w)).filter(|p| p.exists()).collect();
    if !left.is_empty() {
        std::thread::spawn(move || {
            for _ in 0..20 {
                if left.iter().filter(|p| p.exists()).all(|p| fs::remove_file(p).is_ok()) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(250));
            }
        });
    }
}

/// `1.2.3` as numbers. Anything else is refused, also because it ends up in an address.
fn number(version: &str) -> Option<[u32; 3]> {
    let mut parts = version.split('.').map(|p| p.bytes().all(|b| b.is_ascii_digit()).then(|| p.parse().ok())?);
    let v = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(v)
}

fn heading(line: &str) -> Option<&str> {
    line.strip_prefix("## ")?.split_whitespace().next().filter(|v| number(v).is_some())
}

/// The version a changelog belongs to: the first one in it.
fn newest(log: &str) -> Option<&str> {
    log.lines().find_map(heading)
}

/// The part of a changelog about versions after this one.
fn since(log: &str, version: &str) -> String {
    let lines = log.lines().skip_while(|l| heading(l).is_none());
    lines.take_while(|l| heading(l).is_none_or(|v| number(v) > number(version))).map(|l| format!("{l}\n")).collect()
}

fn verify(exe: &[u8], sum: &str) -> Result<(), String> {
    let mut hash = [0; 32];
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, exe, &mut hash) }.ok().map_err(|e| e.message())?;
    let hash: String = hash.iter().map(|b| format!("{b:02x}")).collect();
    let expected = sum.split_whitespace().next().unwrap_or_default();
    if exe.starts_with(b"MZ") && expected.eq_ignore_ascii_case(&hash) {
        Ok(())
    } else {
        Err("The download was damaged; nothing was changed".into())
    }
}

/// Closes a WinHTTP handle when it goes out of use.
struct Handle(*mut core::ffi::c_void);

impl Handle {
    fn new(raw: *mut core::ffi::c_void) -> windows::core::Result<Self> {
        if raw.is_null() { Err(windows::core::Error::from_thread()) } else { Ok(Self(raw)) }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

/// Downloads a file of at most `limit` bytes, reporting how much has arrived in percent.
fn fetch(url: &str, limit: usize, mut progress: impl FnMut(u32)) -> Result<Vec<u8>, String> {
    let offline = |_| "Could not reach GitHub; check your internet connection".to_string();
    let (scheme, rest) = url.split_once("://").ok_or("Bad address")?;
    let (host, path) = rest.split_once('/').ok_or("Bad address")?;
    let secure = scheme == "https";
    let (host, port) = host.split_once(':').unwrap_or((host, if secure { "443" } else { "80" }));
    let port = port.parse().map_err(|_| "Bad address")?;
    unsafe {
        let session = WinHttpOpen(w!("SlashPad"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0);
        let session = Handle::new(session).map_err(offline)?;
        let _ = WinHttpSetTimeouts(session.0, 10_000, 10_000, 20_000, 20_000);
        let connection = Handle::new(WinHttpConnect(session.0, &HSTRING::from(host), port, 0)).map_err(offline)?;
        let flags = if secure { WINHTTP_FLAG_SECURE } else { WINHTTP_OPEN_REQUEST_FLAGS(0) };
        let path = HSTRING::from(format!("/{path}"));
        // Redirects are followed, but never from a secure address to an insecure one.
        let request =
            WinHttpOpenRequest(connection.0, w!("GET"), &path, PCWSTR::null(), PCWSTR::null(), std::ptr::null(), flags);
        let request = Handle::new(request).map_err(offline)?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0).map_err(offline)?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).map_err(offline)?;

        let header = |which: u32| {
            let (mut value, mut size) = (0u32, 4u32);
            let what = which | WINHTTP_QUERY_FLAG_NUMBER;
            let value_at = Some(&mut value as *mut u32 as _);
            WinHttpQueryHeaders(request.0, what, PCWSTR::null(), value_at, &mut size, std::ptr::null_mut()).ok().map(|_| value)
        };
        match header(WINHTTP_QUERY_STATUS_CODE) {
            Some(200) => {}
            Some(404) => return Err("This release has no files for updating".into()),
            status => return Err(format!("GitHub answered with error {}", status.unwrap_or_default())),
        }
        let total = header(WINHTTP_QUERY_CONTENT_LENGTH).map(|n| n as usize);
        let mut out = Vec::new();
        let mut part = vec![0u8; 32 << 10];
        loop {
            let mut n = 0;
            WinHttpReadData(request.0, part.as_mut_ptr() as _, part.len() as u32, &mut n)
                .map_err(|_| "The download was interrupted".to_string())?;
            if n == 0 {
                break;
            }
            out.extend_from_slice(&part[..n as usize]);
            if out.len() > limit {
                return Err("The download is larger than expected".into());
            }
            if let Some(total) = total.filter(|&t| t > 0) {
                progress((out.len() * 100 / total).min(100) as u32);
            }
        }
        if total.is_some_and(|t| t != out.len()) {
            return Err("The download was interrupted".into());
        }
        Ok(out)
    }
}

#[cfg(test)]
impl Updater {
    /// Pretends the changelog of the latest release has arrived.
    pub fn pretend(&mut self, log: Result<&str, &str>) -> bool {
        self.news.0.send(News::Checked(log.map(Into::into).map_err(Into::into))).unwrap();
        self.poll()
    }

    pub fn pretend_download(&mut self, done: Result<(), &str>) {
        self.news.0.send(News::Downloaded(done.map_err(Into::into))).unwrap();
        self.poll();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    #[test]
    fn the_changelog_starts_with_this_version() {
        assert_eq!(newest(CHANGELOG), Some(VERSION));
    }

    #[test]
    fn only_newer_versions_count_and_their_notes_are_collected() {
        let log = "# Changelog\n\n## 0.10.0\n\n- ten\n\n## 0.9.1 (May)\n- nine\n\n## 0.9.0\n- old\n";
        assert_eq!(newest(log), Some("0.10.0"));
        assert!(number("0.10.0") > number("0.9.1") && number("0.9.1") > number("0.9.0"));
        assert_eq!(since(log, "0.9.0"), "## 0.10.0\n\n- ten\n\n## 0.9.1 (May)\n- nine\n\n");
        for bad in ["1.2", "1.2.3.4", "1.2.x", "1..2", "../1.2.3", "+1.2.3", ""] {
            assert_eq!(number(bad), None, "{bad}");
        }
        assert_eq!(newest("<html>Not found</html>"), None);
    }

    #[test]
    fn a_damaged_download_is_refused() {
        let sum = "f3f79c0f8d2f0d9b5ab2f2fd3a4c4a2d3b1f";
        assert!(verify(b"MZ exe", sum).is_err());
        let hash = |data: &[u8]| {
            let mut h = [0; 32];
            unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut h) }.ok().unwrap();
            h.iter().map(|b| format!("{b:02X}")).collect::<String>()
        };
        assert_eq!(hash(b"abc"), "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD");
        assert!(verify(b"MZ exe", &format!("{} *slash-pad.exe\n", hash(b"MZ exe"))).is_ok());
        assert!(verify(b"MZ exe!", &hash(b"MZ exe")).is_err());
        assert!(verify(b"<html>", &hash(b"<html>")).is_err(), "it has to be a program");
    }

    #[test]
    fn swapping_replaces_the_exe_or_leaves_it_alone() {
        let dir = std::env::temp_dir().join(format!("slash-pad-swap-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("My notes.exe");
        fs::write(&exe, "one").unwrap();
        assert!(swap(&exe).is_err());
        assert_eq!(fs::read_to_string(&exe).unwrap(), "one", "without a download nothing changes");
        fs::write(dir.join("My notes.exe.new"), "two").unwrap();
        fs::write(dir.join("My notes.exe.old"), "zero").unwrap();
        swap(&exe).unwrap();
        assert_eq!(fs::read_to_string(&exe).unwrap(), "two");
        undo_swap(&exe).unwrap();
        assert_eq!(fs::read_to_string(&exe).unwrap(), "one");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn files_are_fetched_and_errors_told_apart() {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://{}", server.local_addr().unwrap());
        let body = vec![7u8; 100_000];
        let sent = body.clone();
        let serve = std::thread::spawn(move || {
            for stream in server.incoming().take(4) {
                let mut stream = stream.unwrap();
                let (mut request, mut buf) = (Vec::new(), [0; 1024]);
                while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                    let n = stream.read(&mut buf).unwrap();
                    request.extend_from_slice(&buf[..n]);
                }
                let path = String::from_utf8_lossy(&request).split(' ').nth(1).unwrap().to_string();
                let (status, length, body) = match path.as_str() {
                    "/moved" => ("302 Found\r\nLocation: /file", 0, &[][..]),
                    "/file" => ("200 OK", sent.len(), &sent[..]),
                    "/cut" => ("200 OK", sent.len(), &sent[..500]),
                    _ => ("404 Not Found", 0, &[][..]),
                };
                let head = format!("HTTP/1.1 {status}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n");
                stream.write_all(head.as_bytes()).unwrap();
                stream.write_all(body).unwrap();
            }
        });
        let mut seen = 0;
        assert_eq!(fetch(&format!("{at}/moved"), 1 << 20, |p| seen = p).unwrap(), body);
        assert_eq!(seen, 100);
        assert!(fetch(&format!("{at}/none"), 1 << 20, |_| {}).unwrap_err().contains("no files"));
        assert!(fetch(&format!("{at}/cut"), 1 << 20, |_| {}).unwrap_err().contains("interrupted"));
        serve.join().unwrap();
        assert!(fetch(&format!("{at}/file"), 1 << 20, |_| {}).unwrap_err().contains("connection"));
    }
}
