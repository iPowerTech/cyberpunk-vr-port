//! THE UPDATE (the launcher's "Check for updates"), the fork's: when the launcher opens, GitHub is asked for the
//! releases of the fork (iPowerTech/cyberpunk-vr-port), whose asset is the one-click installer
//! (cp2077_vrmod_v<X.Y.Z>_oneclick.zip, the installer's .exe inside; an .exe asset is taken as it is). A release
//! published after the installed one is offered in the launcher; on yes the zip is downloaded into
//! %TEMP%\CyberpunkVRPort-update and unpacked there (Windows' own tar), the installer is started (it asks for the
//! administrator's rights itself) and the game's process ends -- the launcher with it. The installer does the rest, as
//! it does for a first installation.
//!
//! For tests: CVR_UPDATE_AS=<tag> takes the installed version to be that release; CVR_UPDATE_DRY=1 stops after the
//! download and the unpacking, without starting the installer or closing the game.
//!
//! "Newer" is by the releases' publication dates, not their tags. Only a build that is itself a published release
//! (cvr_host::RELEASE is its tag) is offered one: a development build (a tag GitHub does not have) is never asked to
//! replace itself.
//!
//! WinHTTP is loaded when first needed (no import of the plugin on it); every request runs on a thread of its own and
//! tells the launcher through a posted message.
use core::ffi::c_void;
use core::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use windows_sys::Win32::Foundation::{CloseHandle, HWND, WAIT_OBJECT_0};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows_sys::Win32::System::Threading::{
    CreateProcessW, GetCurrentProcess, GetExitCodeProcess, TerminateProcess, WaitForSingleObject, CREATE_NO_WINDOW,
    PROCESS_INFORMATION, STARTUPINFOW,
};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, SW_SHOWNORMAL, WM_APP};

use cvr_host::log;

/// The repository whose releases are the fork's (its tags "Version-X.Y.Z", cvr_host::RELEASE).
const REPO: &str = "iPowerTech/cyberpunk-vr-port";
const AGENT: &str = "CyberpunkVRPort-updater";
/// Posted to the launcher whenever the state changes.
pub const WM_UPDATE: u32 = WM_APP + 41;

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Idle,
    Checking,
    UpToDate,
    Available { tag: String, url: String, size: u64 },
    Downloading { tag: String, got: u64, size: u64 },
    /// The installer is running; the game's process ends next.
    Installing { tag: String },
    Failed(String),
}

static STATE: Mutex<State> = Mutex::new(State::Idle);
static NOTIFY: AtomicIsize = AtomicIsize::new(0);
static CANCEL: AtomicBool = AtomicBool::new(false);
static CHECKED: AtomicBool = AtomicBool::new(false);

pub fn state() -> State {
    STATE.lock().unwrap_or_else(|p| p.into_inner()).clone()
}
fn set(s: State) {
    *STATE.lock().unwrap_or_else(|p| p.into_inner()) = s;
    let hwnd = NOTIFY.load(Ordering::Acquire);
    if hwnd != 0 {
        // SAFETY: a window handle the launcher registered; posting to a gone window only fails.
        unsafe { PostMessageW(hwnd as HWND, WM_UPDATE, 0, 0) };
    }
}

// ---- the releases ------------------------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub tag: String,
    /// ISO 8601 (UTC, "Z"): ordered as text.
    pub published: String,
    pub url: String,
    pub size: u64,
}

fn text_of(v: &crate::json::Value) -> String {
    v.as_string().map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default()
}

/// The published releases (neither drafts nor pre-releases) that carry the one-click installer, from GitHub's list.
pub fn releases(json: &[u8]) -> Result<Vec<Release>, String> {
    let root = crate::json::parse(json)?;
    if !root.is_array() {
        return Err("the release list is not a list".into());
    }
    let mut out = Vec::new();
    for i in 0..root.size() {
        let r = root.at(i);
        if r.get(b"draft").as_bool().unwrap_or(true) || r.get(b"prerelease").as_bool().unwrap_or(true) {
            continue;
        }
        let tag = text_of(r.get(b"tag_name"));
        let published = text_of(r.get(b"published_at"));
        if tag.is_empty() || published.is_empty() {
            continue;
        }
        let assets = r.get(b"assets");
        let mut pick: Option<(String, u64)> = None;
        for k in 0..assets.size() {
            let a = assets.at(k);
            let name = text_of(a.get(b"name")).to_ascii_lowercase();
            let url = text_of(a.get(b"browser_download_url"));
            let size = a.get(b"size").as_double().map_or(0, |v| v.max(0.0) as u64);
            if !url.is_empty() && name.starts_with("cp2077_vrmod_") && (name.ends_with("_oneclick.zip") || name.ends_with("_oneclick.exe")) {
                pick = Some((url, size));
                break;
            }
        }
        if let Some((url, size)) = pick {
            out.push(Release { tag, published, url, size });
        }
    }
    Ok(out)
}

/// The release to offer over `current`: the latest published one, when `current` is itself a published release that
/// came out before it.
pub fn newer(list: &[Release], current: &str) -> Option<Release> {
    let latest = list.iter().max_by(|a, b| a.published.cmp(&b.published))?;
    if latest.tag == current {
        return None;
    }
    let installed = list.iter().find(|r| r.tag == current)?;
    (installed.published < latest.published).then(|| latest.clone())
}

/// A tag safe in a file name and a command line.
fn plain(tag: &str) -> bool {
    !tag.is_empty() && tag.len() <= 40 && tag.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'.' || c == b'-' || c == b'_')
}

// ---- WinHTTP, loaded on first use ----------------------------------------------------------------------------------

type H = *mut c_void;
struct Http {
    open: unsafe extern "system" fn(*const u16, u32, *const u16, *const u16, u32) -> H,
    connect: unsafe extern "system" fn(H, *const u16, u16, u32) -> H,
    request: unsafe extern "system" fn(H, *const u16, *const u16, *const u16, *const u16, *const *const u16, u32) -> H,
    send: unsafe extern "system" fn(H, *const u16, u32, *const c_void, u32, u32, usize) -> i32,
    receive: unsafe extern "system" fn(H, *mut c_void) -> i32,
    query: unsafe extern "system" fn(H, u32, *const u16, *mut c_void, *mut u32, *mut u32) -> i32,
    read: unsafe extern "system" fn(H, *mut c_void, u32, *mut u32) -> i32,
    timeouts: unsafe extern "system" fn(H, i32, i32, i32, i32) -> i32,
    close: unsafe extern "system" fn(H) -> i32,
}
// SAFETY: plain function pointers.
unsafe impl Sync for Http {}
unsafe impl Send for Http {}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn http() -> Option<&'static Http> {
    static HTTP: OnceLock<Option<Http>> = OnceLock::new();
    HTTP.get_or_init(|| {
        // SAFETY: winhttp.dll from System32 and its documented exports, each cast to its own signature.
        unsafe {
            let m = LoadLibraryW(wide("winhttp.dll").as_ptr());
            if m.is_null() {
                return None;
            }
            macro_rules! f {
                ($name:literal) => {
                    core::mem::transmute(GetProcAddress(m, concat!($name, "\0").as_ptr())?)
                };
            }
            Some(Http {
                open: f!("WinHttpOpen"),
                connect: f!("WinHttpConnect"),
                request: f!("WinHttpOpenRequest"),
                send: f!("WinHttpSendRequest"),
                receive: f!("WinHttpReceiveResponse"),
                query: f!("WinHttpQueryHeaders"),
                read: f!("WinHttpReadData"),
                timeouts: f!("WinHttpSetTimeouts"),
                close: f!("WinHttpCloseHandle"),
            })
        }
    })
    .as_ref()
}

/// Closes its WinHTTP handles in reverse.
struct Handles<'a>(&'a Http, Vec<H>);
impl Drop for Handles<'_> {
    fn drop(&mut self) {
        for h in self.1.iter().rev() {
            if !h.is_null() {
                // SAFETY: a handle this request opened.
                unsafe { (self.0.close)(*h) };
            }
        }
    }
}

const ACCESS_AUTOMATIC_PROXY: u32 = 4;
const ACCESS_DEFAULT_PROXY: u32 = 0;
const FLAG_SECURE: u32 = 0x0080_0000;
const QUERY_STATUS_CODE: u32 = 19;
const QUERY_CONTENT_LENGTH: u32 = 5;
const QUERY_FLAG_NUMBER: u32 = 0x2000_0000;

/// A GET of an https URL (redirects followed), its body handed to `sink` in pieces with the length the response
/// announced (0 when it did not). Err with the reason.
fn get(url: &str, accept: &str, mut sink: impl FnMut(&[u8], u64) -> Result<(), String>) -> Result<(), String> {
    let http = http().ok_or("WinHTTP is unavailable")?;
    let rest = url.strip_prefix("https://").ok_or("not an https address")?;
    let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let path = if path.is_empty() { "/" } else { path };
    // SAFETY: WinHTTP's documented calls with handles this function owns (closed by Handles).
    unsafe {
        let agent = wide(AGENT);
        let mut session = (http.open)(agent.as_ptr(), ACCESS_AUTOMATIC_PROXY, core::ptr::null(), core::ptr::null(), 0);
        if session.is_null() {
            session = (http.open)(agent.as_ptr(), ACCESS_DEFAULT_PROXY, core::ptr::null(), core::ptr::null(), 0);
        }
        if session.is_null() {
            return Err("no HTTP session".into());
        }
        let mut handles = Handles(http, vec![session]);
        (http.timeouts)(session, 15000, 15000, 30000, 60000);
        let connect = (http.connect)(session, wide(host).as_ptr(), 443, 0);
        if connect.is_null() {
            return Err(format!("cannot reach {host}"));
        }
        handles.1.push(connect);
        let request = (http.request)(connect, wide("GET").as_ptr(), wide(path).as_ptr(), core::ptr::null(), core::ptr::null(), core::ptr::null(), FLAG_SECURE);
        if request.is_null() {
            return Err("cannot open the request".into());
        }
        handles.1.push(request);
        let headers = wide(&format!("Accept: {accept}\r\n"));
        if (http.send)(request, headers.as_ptr(), u32::MAX, core::ptr::null(), 0, 0, 0) == 0 || (http.receive)(request, core::ptr::null_mut()) == 0 {
            return Err(format!("no answer from {host}"));
        }
        let number = |info: u32| -> u32 {
            let (mut v, mut len) = (0u32, 4u32);
            if (http.query)(request, info | QUERY_FLAG_NUMBER, core::ptr::null(), (&raw mut v).cast(), &mut len, core::ptr::null_mut()) == 0 {
                0
            } else {
                v
            }
        };
        let status = number(QUERY_STATUS_CODE);
        if status != 200 {
            return Err(format!("{host} answered {status}"));
        }
        let length = u64::from(number(QUERY_CONTENT_LENGTH));
        let mut buffer = vec![0u8; 64 * 1024];
        loop {
            let mut got = 0u32;
            if (http.read)(request, buffer.as_mut_ptr().cast(), buffer.len() as u32, &mut got) == 0 {
                return Err("the download broke off".into());
            }
            if got == 0 {
                return Ok(());
            }
            sink(&buffer[..got as usize], length)?;
        }
    }
}

// ---- the check ----------------------------------------------------------------------------------------------------

/// Asks GitHub once per launch (on a thread); `hwnd` hears every change of state.
pub fn start_check(hwnd: HWND) {
    attach(hwnd);
    if CHECKED.swap(true, Ordering::AcqRel) {
        return;
    }
    set(State::Checking);
    let _ = std::thread::Builder::new().name("cvr update check".into()).spawn(|| {
        // CVR_UPDATE_AS (tests): the installed version taken to be another release
        let pretend = std::env::var("CVR_UPDATE_AS").ok().filter(|v| plain(v));
        let current = pretend.as_deref().unwrap_or(cvr_host::RELEASE);
        let mut body = Vec::new();
        let url = format!("https://api.github.com/repos/{REPO}/releases?per_page=40");
        let result = get(&url, "application/vnd.github+json", |piece, _| {
            body.extend_from_slice(piece);
            if body.len() > 8 << 20 { Err("the release list is too long".into()) } else { Ok(()) }
        })
        .and_then(|()| releases(&body));
        match result {
            Ok(list) => match newer(&list, current) {
                Some(r) if plain(&r.tag) => {
                    log!("[update] {} is out (installed {current}): {}\n", r.tag, r.url);
                    set(State::Available { tag: r.tag, url: r.url, size: r.size });
                }
                _ => {
                    let known = list.iter().any(|r| r.tag == current);
                    log!("[update] up to date ({current}{})\n", if known { "" } else { ", not a published release" });
                    set(State::UpToDate);
                }
            },
            Err(e) => {
                log!("[update] the check failed: {e}\n");
                set(State::Failed(e));
            }
        }
    });
}

/// The launcher's window hears the changes from now on (0: no more).
pub fn attach(hwnd: HWND) {
    NOTIFY.store(hwnd as isize, Ordering::Release);
}

/// "Later": the offer put away for this launch.
pub fn dismiss() {
    if matches!(state(), State::Available { .. } | State::Failed(_)) {
        set(State::Idle);
    }
}

/// The launcher is going: no more messages to it, and a download under way is abandoned.
pub fn detach() {
    NOTIFY.store(0, Ordering::Release);
    CANCEL.store(true, Ordering::Release);
}

// ---- the install --------------------------------------------------------------------------------------------------

/// %TEMP%\CyberpunkVRPort-update.
fn work_dir() -> PathBuf {
    std::env::temp_dir().join("CyberpunkVRPort-update")
}

/// "Install": the offered release downloaded (its progress told), then its installer started and the game's process
/// ended.
pub fn start_install() {
    let State::Available { tag, url, size } = state() else { return };
    CANCEL.store(false, Ordering::Release);
    set(State::Downloading { tag: tag.clone(), got: 0, size });
    let _ = std::thread::Builder::new().name("cvr update download".into()).spawn(move || {
        match download_and_run(&tag, &url, size) {
            Ok(()) => {
                set(State::Installing { tag: tag.clone() });
                log!("[update] {tag}: the installer runs; the game closes\n");
                cvr_host::log::flush();
                // The launcher is the only window yet; the installer needs the game's files free.
                std::thread::sleep(std::time::Duration::from_millis(700));
                // SAFETY: ending this very process.
                unsafe { TerminateProcess(GetCurrentProcess(), 0) };
            }
            Err(e) if CANCEL.load(Ordering::Acquire) => {
                log!("[update] {tag}: abandoned ({e})\n");
                set(State::Idle);
            }
            Err(e) => {
                log!("[update] {tag}: {e}\n");
                set(State::Failed(e));
            }
        }
    });
}

fn download_and_run(tag: &str, url: &str, size: u64) -> Result<(), String> {
    let dir = work_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot make {}: {e}", dir.display()))?;
    let part = dir.join(format!("CyberpunkVRPort-{tag}.part"));
    let mut file = std::fs::File::create(&part).map_err(|e| format!("cannot write {}: {e}", part.display()))?;
    let mut got = 0u64;
    let mut told = std::time::Instant::now();
    let result = get(url, "application/octet-stream", |piece, length| {
        if CANCEL.load(Ordering::Acquire) {
            return Err("cancelled".into());
        }
        file.write_all(piece).map_err(|e| format!("cannot write the download: {e}"))?;
        got += piece.len() as u64;
        if told.elapsed().as_millis() >= 100 {
            told = std::time::Instant::now();
            set(State::Downloading { tag: tag.to_string(), got, size: if length > 0 { length } else { size } });
        }
        Ok(())
    });
    drop(file);
    if let Err(e) = result {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    if size > 0 && got != size {
        let _ = std::fs::remove_file(&part);
        return Err(format!("the download is {got} bytes, the release says {size}"));
    }
    set(State::Downloading { tag: tag.to_string(), got, size: got });
    let head = std::fs::read(&part).map(|b| b.get(..2).map(<[u8]>::to_vec)).ok().flatten().unwrap_or_default();
    let installer = match head.as_slice() {
        b"PK" => {
            let zip = dir.join(format!("CyberpunkVRPort-{tag}.zip"));
            let _ = std::fs::remove_file(&zip);
            std::fs::rename(&part, &zip).map_err(|e| format!("cannot keep the download: {e}"))?;
            unpack(&zip, &dir.join(tag))?
        }
        b"MZ" => {
            let exe = dir.join(format!("CyberpunkVRPort-{tag}.exe"));
            let _ = std::fs::remove_file(&exe);
            std::fs::rename(&part, &exe).map_err(|e| format!("cannot keep the download: {e}"))?;
            exe
        }
        _ => {
            let _ = std::fs::remove_file(&part);
            return Err("the download is neither a zip nor an installer".into());
        }
    };
    // CVR_UPDATE_DRY (tests): downloaded, unpacked and checked -- and neither started nor the game closed
    if std::env::var_os("CVR_UPDATE_DRY").is_some() {
        log!("[update] {tag}: test run -- {got} bytes, the installer {}, nothing started\n", installer.display());
        return Err(format!("Test run: {tag} downloaded ({:.1} MB) and unpacked; not installed.", got as f64 / 1048576.0));
    }
    log!("[update] {tag}: downloaded {got} bytes; starting {}\n", installer.display());
    let (file_w, dir_w) = (wide(&installer.display().to_string()), wide(&dir.display().to_string()));
    // SAFETY: ShellExecuteW with live wide strings; it asks for the administrator's rights the installer declares.
    let started = unsafe { ShellExecuteW(core::ptr::null_mut(), wide("open").as_ptr(), file_w.as_ptr(), core::ptr::null(), dir_w.as_ptr(), SW_SHOWNORMAL) } as isize;
    if started <= 32 {
        return Err(format!("the installer did not start ({started}); was its permission refused?"));
    }
    Ok(())
}

/// The zip unpacked into `into` by Windows' own tar (bsdtar reads zips); the installer in it, checked.
fn unpack(zip: &std::path::Path, into: &std::path::Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(into).map_err(|e| format!("cannot make {}: {e}", into.display()))?;
    let tar = std::env::var("SystemRoot").map(|r| format!("{r}\\System32\\tar.exe")).unwrap_or_else(|_| "tar.exe".into());
    let mut line = wide(&format!("\"{tar}\" -xf \"{}\" -C \"{}\"", zip.display(), into.display()));
    // SAFETY: CreateProcessW with a writable command line and zeroed start-up structures; the handles closed here.
    unsafe {
        let mut si: STARTUPINFOW = core::mem::zeroed();
        si.cb = size_of::<STARTUPINFOW>() as u32;
        let mut pi: PROCESS_INFORMATION = core::mem::zeroed();
        if CreateProcessW(core::ptr::null(), line.as_mut_ptr(), core::ptr::null(), core::ptr::null(), 0, CREATE_NO_WINDOW, core::ptr::null(), core::ptr::null(), &si, &mut pi) == 0 {
            return Err("cannot unpack the download (tar did not start)".into());
        }
        let done = WaitForSingleObject(pi.hProcess, 300_000) == WAIT_OBJECT_0;
        let mut code = 1u32;
        GetExitCodeProcess(pi.hProcess, &mut code);
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
        if !done || code != 0 {
            return Err(format!("cannot unpack the download (tar: {})", if done { code.to_string() } else { "no end".into() }));
        }
    }
    let exe = std::fs::read_dir(into)
        .map_err(|e| format!("cannot read {}: {e}", into.display()))?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .find(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("exe")))
        .ok_or("the download holds no installer")?;
    let mz = std::fs::read(&exe).map(|b| b.get(..2) == Some(b"MZ")).unwrap_or(false);
    if !mz {
        return Err(format!("{} is not a program", exe.display()));
    }
    Ok(exe)
}

#[cfg(test)]
mod tests {
    use super::*;

    // the fork's releases as GitHub lists them (2.5.31 and 2.5.3 are real; the rest made up)
    const LIST: &str = r#"[
      {"tag_name":"Version-2.5.4","draft":false,"prerelease":false,"published_at":"2026-12-12T10:00:00Z",
       "assets":[{"name":"notes.txt","size":5,"browser_download_url":"https://x/notes.txt"},
                 {"name":"cp2077_vrmod_v2.5.4_oneclick.zip","size":100,"browser_download_url":"https://x/2.5.4.zip"}]},
      {"tag_name":"Version-2.5.5-beta1","draft":false,"prerelease":true,"published_at":"2026-12-13T10:00:00Z",
       "assets":[{"name":"cp2077_vrmod_v2.5.5-beta1_oneclick.zip","size":1,"browser_download_url":"https://x/b.zip"}]},
      {"tag_name":"Version-2.5.31","draft":false,"prerelease":false,"published_at":"2026-11-26T12:05:37Z",
       "assets":[{"name":"cp2077_vrmod_v2.5.31_oneclick.zip","size":90,"browser_download_url":"https://x/2.5.31.zip"}]},
      {"tag_name":"Version-2.5.3","draft":false,"prerelease":false,"published_at":"2026-11-23T09:52:18Z",
       "assets":[{"name":"cp2077_vrmod_v2.5.3_oneclick.exe","size":80,"browser_download_url":"https://x/2.5.3.exe"}]},
      {"tag_name":"Version-2.5.2","draft":false,"prerelease":false,"published_at":"2026-11-12T10:00:00Z",
       "assets":[{"name":"CyberpunkVRPort-0.2.3.zip","size":70,"browser_download_url":"https://x/0.2.3.zip"}]}
    ]"#;

    #[test]
    fn the_latest_published_release_is_offered_by_date() {
        let list = releases(LIST.as_bytes()).unwrap();
        // the pre-release is not one; a release without the installer is not one either
        assert_eq!(list.iter().map(|r| r.tag.as_str()).collect::<Vec<_>>(), ["Version-2.5.4", "Version-2.5.31", "Version-2.5.3"]);
        assert_eq!(list[0].url, "https://x/2.5.4.zip");
        assert_eq!(list[0].size, 100);
        assert_eq!(list[2].url, "https://x/2.5.3.exe");
        assert_eq!(newer(&list, "Version-2.5.31").unwrap().tag, "Version-2.5.4");
        // 2.5.3 is older than 2.5.31 although it reads as a smaller number
        assert_eq!(newer(&list, "Version-2.5.3").unwrap().tag, "Version-2.5.4");
        // the latest itself, and a development build GitHub does not know, are left alone
        assert!(newer(&list, "Version-2.5.4").is_none());
        assert!(newer(&list, "0.2.8.5").is_none());
        assert!(newer(&[], "Version-2.5.31").is_none());
    }

    #[test]
    fn a_tag_is_used_only_when_plain() {
        assert!(plain("0.2.7"));
        assert!(plain("Version-2.5.4"));
        assert!(!plain("0.2.7 & del"));
        assert!(!plain(""));
        assert!(!plain("..\\x"));
    }
}
