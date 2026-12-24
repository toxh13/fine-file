//! The app that stays: the tray icon with its hover card and quick panel, the
//! key combination that opens the panel from anywhere, starting with Windows,
//! and what closing the window does.
//!
//! One rule runs through all of it: the app is never left running where
//! nobody can reach it. The window hides only while the tray icon is known to
//! be there, and a hidden window comes back when the icon stays away
//! (`Worker::watch_tray`).
//!
//! The two popup windows belong to one thread (`Worker`). The tray, the
//! hotkey and the pages only send it messages, so showing and hiding happen
//! in the order they were asked for, and no window is ever built on the UI
//! thread inside an event (WebView2 would wait there for messages that thread
//! no longer takes).

use crate::places::{reg_string, save_to};
use crate::session;
use crate::win::wide;
use serde::{Deserialize, Serialize};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use std::{fs, io};
use tauri::ipc::Invoke;
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::webview::PageLoadEvent;
use tauri::{AppHandle, Emitter, Manager, Resource, ResourceId, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Modifiers, Shortcut, ShortcutEvent, ShortcutState};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows_sys::Win32::Foundation::{
    ERROR_FILE_NOT_FOUND, ERROR_LOCK_VIOLATION, ERROR_SHARING_VIOLATION, HWND, LPARAM, POINT, RECT, TRUE,
};
use windows_sys::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND};
use windows_sys::Win32::System::Registry::{
    RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_BINARY,
};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DestroyWindow, EnumThreadWindows, GetAncestor, GetClassNameW, GetClientRect, GetCursorPos, GetForegroundWindow, GetWindowRect, SetWindowPos, GA_ROOTOWNER, HWND_TOPMOST,
    SWP_HIDEWINDOW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW,
};

pub const MAIN: &str = "main";
const CARD: &str = "tray-card";
const QUICK: &str = "quick";
const TRAY: &str = "main";
/// The argument of a start that shows no window (autostart).
pub const HIDDEN_ARG: &str = "--hidden";

/// Sizes at 100% scale. The card's page says how high it is (`card_height`).
const CARD_WIDTH: f64 = 300.0;
const CARD_HEIGHT: f64 = 200.0;
const QUICK_SIZE: (f64, f64) = (380.0, 520.0);
/// Between a popup and the taskbar, and the edges of the screen (pixels).
const GAP: i32 = 8;

/// How long the mouse rests on the icon before the card shows.
const HOVER_WAIT: Duration = Duration::from_millis(250);
/// A popup nobody opened for this long gives its memory back.
const POPUP_IDLE: Duration = Duration::from_secs(300);
/// A new popup shows when its page has loaded, or after this long without.
const LOAD_WAIT: Duration = Duration::from_secs(3);
/// How long a loaded card may take to say its height before it shows anyway.
const HEIGHT_WAIT: Duration = Duration::from_millis(300);
/// How often the mouse is looked at while it is on the icon...
const HOVER_TICK: Duration = Duration::from_millis(100);
/// ...and the foreground window while the panel is open.
const QUICK_TICK: Duration = Duration::from_millis(250);
/// A panel just shown is not hidden for want of the focus before this.
const SETTLE: Duration = Duration::from_millis(300);
/// How often a hidden app checks that its icon is still there, and how often
/// (and how many times) once it is not. Explorer restarting is over by then.
const TRAY_CHECK: Duration = Duration::from_secs(30);
const TRAY_RECHECK: Duration = Duration::from_secs(5);
const TRAY_MISSES: u32 = 3;

/// Tries at an app.json another program has open, and the time between them.
/// Few, since the app starts meanwhile.
const READ_TRIES: u32 = 5;
const READ_AGAIN: Duration = Duration::from_millis(100);
/// How long a popup's window that was just let go may take to be gone.
const TEARDOWN: Duration = Duration::from_millis(100);

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// Where Windows keeps what Task Manager's startup list turned off.
const RUN_APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";

const HOTKEY_BAD: &str = "쓸 수 없는 단축키예요. Ctrl, Alt, Win 중 하나와 다른 키를 함께 눌러 주세요";
const HOTKEY_EDITING: &str = "Ctrl과 키 하나는 복사, 붙여넣기처럼 다른 프로그램에서 쓰는 단축키예요. Alt나 Shift도 함께 눌러 주세요";
const HOTKEY_TAKEN: &str = "다른 프로그램이 이미 쓰고 있는 단축키예요. 다른 조합으로 바꿔 주세요";
const UNREAD_BUSY: &str = "다른 프로그램이 앱 설정 파일을 쓰고 있어서 읽지 못했어요.";
const UNREAD_SETTINGS: &str = "바꾼 설정은 저장하지 않았어요. fine-file을 완전히 끄고 다시 켠 뒤에 바꿔 주세요";
const UNREAD_HOTKEY: &str = "단축키는 켜지 않았어요. fine-file을 완전히 끄고 다시 켜 주세요";
const NO_TRAY: &str = "알림 영역에 아이콘이 없어서 창을 숨기지 않았어요";
const NOT_MAIN: &str = "이 화면에서는 할 수 없는 일이에요";

/// The app's commands each popup may call: those its page uses, no other
/// (tests/commands.test.ts keeps the two the same). The main window may call all.
const CARD_COMMANDS: &[&str] = &["card_height", "get_drives", "jobs", "plan_running"];
const QUICK_COMMANDS: &[&str] = &[
    "get_drives",
    "hide_quick",
    "jobs",
    "live_status",
    "open_path",
    "open_settings",
    "path_kind",
    "plan_running",
    "quit_app",
    "search",
    "show_main",
    "sync_drive",
];

fn may_call(label: &str, command: &str) -> bool {
    match label {
        MAIN => true,
        CARD => CARD_COMMANDS.contains(&command),
        QUICK => QUICK_COMMANDS.contains(&command),
        _ => false,
    }
}

/// `commands`, each only for the windows that may call it.
pub fn guarded(commands: impl Fn(Invoke) -> bool + Send + Sync + 'static) -> impl Fn(Invoke) -> bool + Send + Sync + 'static {
    move |invoke| {
        if may_call(invoke.message.webview_ref().label(), invoke.message.command()) {
            return commands(invoke);
        }
        invoke.resolver.reject(NOT_MAIN);
        true
    }
}

// ---- app.json --------------------------------------------------------------------

/// What `app.json` holds.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct AppSettings {
    /// Whether closing the window leaves the app in the tray; None: not asked yet.
    pub close_to_tray: Option<bool>,
    /// The key combination that opens the quick panel; None: turned off.
    pub hotkey: Option<String>,
}

impl Default for AppSettings {
    fn default() -> Self {
        AppSettings { close_to_tray: None, hotkey: Some("Ctrl+Alt+F".into()) }
    }
}

fn config_path() -> PathBuf {
    crate::scan::data_dir().join("app.json")
}

/// The saved settings; the defaults when there are none. A file that cannot
/// be read as settings is kept aside (`app.json.bad`) and the defaults used.
fn load_from(path: &Path) -> io::Result<AppSettings> {
    let bytes = match fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(AppSettings::default()),
        Err(e) => return Err(e),
    };
    // Notepad may have saved it with a BOM.
    let json = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
    Ok(serde_json::from_slice(json).unwrap_or_else(|_| {
        let _ = fs::rename(path, path.with_extension("json.bad"));
        AppSettings::default()
    }))
}

/// `load_from`, tried again for a moment while another program (a backup, an
/// antivirus) has the file open. Any other error stays what it is, and the
/// app does not wait for it. An error comes as what to tell the user.
fn load_patiently(path: &Path) -> Result<AppSettings, String> {
    let busy = |e: &io::Error| matches!(e.raw_os_error().map(|code| code as u32), Some(ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION));
    let mut read = load_from(path);
    for _ in 1..READ_TRIES {
        if !read.as_ref().is_err_and(busy) {
            break;
        }
        std::thread::sleep(READ_AGAIN);
        read = load_from(path);
    }
    read.map_err(|e| {
        if busy(&e) { UNREAD_BUSY.into() } else { format!("앱 설정 파일을 읽지 못했어요 ({e}). {} 파일의 권한을 확인해 주세요.", path.display()) }
    })
}

/// Saves the settings, but never over a file that could not be read
/// (`unread` says why): what the user had chosen is still in it.
fn save_settings(path: &Path, unread: Option<&str>, new: &AppSettings) -> Result<(), String> {
    if let Some(why) = unread {
        return Err(format!("{why} {UNREAD_SETTINGS}"));
    }
    save_to(path, new).map_err(|e| format!("앱 설정을 저장하지 못했어요: {e}"))
}

// ---- where a popup goes -----------------------------------------------------------

/// A rectangle on the desktop in physical pixels.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    fn new((left, top): (i32, i32), (width, height): (u32, u32)) -> Rect {
        Rect { left, top, right: left + width as i32, bottom: top + height as i32 }
    }

    fn has(&self, (x, y): (i32, i32)) -> bool {
        (self.left..self.right).contains(&x) && (self.top..self.bottom).contains(&y)
    }

    fn middle(&self) -> (i32, i32) {
        ((self.left + self.right) / 2, (self.top + self.bottom) / 2)
    }
}

/// The top left corner for a popup of `size` that belongs to `anchor` (the
/// tray icon): beside the taskbar the icon is on, centred on the icon, and
/// inside `work`, the part of the screen the taskbar leaves free. An icon
/// inside `work` (the overflow panel, a taskbar that hides itself) gets the
/// popup above it, or below it when there is no room.
pub fn place(anchor: Rect, size: (i32, i32), work: Rect) -> (i32, i32) {
    let (w, h) = size;
    let (mid_x, mid_y) = anchor.middle();
    let (x, y) = if anchor.top >= work.bottom {
        (mid_x - w / 2, work.bottom - GAP - h)
    } else if anchor.bottom <= work.top {
        (mid_x - w / 2, work.top + GAP)
    } else if anchor.right <= work.left {
        (work.left + GAP, mid_y - h / 2)
    } else if anchor.left >= work.right {
        (work.right - GAP - w, mid_y - h / 2)
    } else if anchor.top - GAP - h >= work.top {
        (mid_x - w / 2, anchor.top - GAP - h)
    } else {
        (mid_x - w / 2, anchor.bottom + GAP)
    };
    (inside(x, w, work.left, work.right), inside(y, h, work.top, work.bottom))
}

/// `at` moved so that `len` from it stays between `from` and `to`, with GAP
/// to spare where there is room for it; `from` when `len` does not fit at all.
fn inside(at: i32, len: i32, from: i32, to: i32) -> i32 {
    let gap = if to - from >= len + 2 * GAP { GAP } else { 0 };
    at.min(to - gap - len).max(from + gap)
}

/// An empty anchor for a popup without a tray icon: the corner of the screen
/// the clock and the tray are in, which depends on where the taskbar is.
fn corner(monitor: Rect, work: Rect) -> Rect {
    let x = if work.left > monitor.left { work.left } else { work.right };
    let y = if work.top > monitor.top { work.top } else { work.bottom };
    Rect { left: x, top: y, right: x, bottom: y }
}

/// Where a popup belongs: beside `anchor`, on the screen that `on` is on. The
/// two are kept apart since a corner's anchor lies on the edge of the work
/// area, which is already off that screen (on the next one, or on none).
#[derive(Clone, Copy, Debug, PartialEq, Default)]
struct Spot {
    anchor: Rect,
    on: (i32, i32),
}

impl Spot {
    fn icon(icon: Rect) -> Spot {
        Spot { anchor: icon, on: icon.middle() }
    }

    /// The notification corner of the screen the mouse is on.
    fn corner(mouse: (i32, i32), monitor: Rect, work: Rect) -> Spot {
        Spot { anchor: corner(monitor, work), on: mouse }
    }
}

/// The free part of the screen `at` is on, that whole screen, and its scale.
fn screen(app: &AppHandle, at: (i32, i32)) -> Option<(Rect, Rect, f64)> {
    let found = app.monitor_from_point(at.0 as f64, at.1 as f64).ok().flatten();
    let m = found.or_else(|| app.primary_monitor().ok().flatten())?;
    let work = m.work_area();
    let work = Rect::new((work.position.x, work.position.y), (work.size.width, work.size.height));
    let whole = Rect::new((m.position().x, m.position().y), (m.size().width, m.size().height));
    Some((work, whole, m.scale_factor()))
}

fn cursor() -> Option<(i32, i32)> {
    let mut p = POINT { x: 0, y: 0 };
    (unsafe { GetCursorPos(&mut p) } != 0).then_some((p.x, p.y))
}

// ---- starting with Windows --------------------------------------------------------

/// The app's entry among the programs Windows starts at sign-in. Never
/// stored elsewhere: the registry is what counts, and others change it too.
struct Autostart {
    run: String,
    approved: String,
    name: String,
    command: String,
}

fn hidden_command(exe: &str) -> String {
    format!("\"{exe}\" {HIDDEN_ARG}")
}

/// The entry's name: the product's, and for a build with another identifier
/// (a QA copy beside the real app) that identifier too, so neither touches
/// the other's.
fn value_name(product: &str, identifier: &str) -> String {
    if identifier.rsplit('.').next() == Some(product) { product.into() } else { format!("{product} ({identifier})") }
}

fn set_value(key: &str, name: &str, kind: u32, data: &[u8]) -> Result<(), String> {
    let (key, name) = (wide(key), wide(name));
    let set = unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), kind, data.as_ptr().cast(), data.len() as u32) };
    if set == 0 { Ok(()) } else { Err(autostart_error(set)) }
}

fn delete_value(key: &str, name: &str) -> Result<(), String> {
    let (key, name) = (wide(key), wide(name));
    match unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) } {
        0 | ERROR_FILE_NOT_FOUND => Ok(()),
        code => Err(autostart_error(code)),
    }
}

fn autostart_error(code: u32) -> String {
    format!("Windows 시작 때 자동 실행을 바꾸지 못했어요: {}", io::Error::from_raw_os_error(code as i32))
}

impl Autostart {
    fn of(app: &AppHandle) -> Result<Autostart, String> {
        let exe = std::env::current_exe().map_err(|e| format!("실행 파일 위치를 알아내지 못했어요: {e}"))?;
        let config = app.config();
        let product = config.product_name.as_deref().unwrap_or("fine-file");
        Ok(Autostart {
            run: RUN.into(),
            approved: RUN_APPROVED.into(),
            name: value_name(product, &config.identifier),
            command: hidden_command(&exe.to_string_lossy()),
        })
    }

    fn command_now(&self) -> Option<String> {
        reg_string(&self.run, &self.name)
    }

    /// Whether Task Manager's startup list has the entry turned off: the
    /// first byte of its record is odd then.
    fn turned_off(&self) -> bool {
        let (key, name) = (wide(&self.approved), wide(&self.name));
        let mut data = [0u8; 64];
        let mut size = data.len() as u32;
        let read = unsafe {
            RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), RRF_RT_REG_BINARY, null_mut(), data.as_mut_ptr().cast(), &mut size)
        };
        read == 0 && size > 0 && data[0] & 1 == 1
    }

    fn enabled(&self) -> bool {
        self.command_now().is_some() && !self.turned_off()
    }

    /// Writes only what changes, so an entry turned off in Task Manager stays
    /// as it is until the user turns it on here.
    fn set(&self, on: bool) -> Result<(), String> {
        if !on {
            return if self.enabled() { delete_value(&self.run, &self.name) } else { Ok(()) };
        }
        if self.turned_off() {
            delete_value(&self.approved, &self.name)?;
        }
        if self.command_now().as_ref() == Some(&self.command) {
            return Ok(());
        }
        let text: Vec<u8> = wide(&self.command).iter().flat_map(|c| c.to_le_bytes()).collect();
        set_value(&self.run, &self.name, REG_SZ, &text)
    }
}

// ---- state and commands -----------------------------------------------------------

pub struct Resident {
    settings: Mutex<AppSettings>,
    /// Why app.json, which is there, could not be read at the start: nothing is saved over it then.
    unread: OnceLock<String>,
    /// Held while settings are changed, so two changes do not mix. Never
    /// taken on the UI thread, which a change waits for (the hotkey).
    changing: Mutex<()>,
    hotkey: Mutex<Hotkey>,
    /// The settings are taking down a new hotkey: the one there is now goes
    /// to them (`hotkey-pressed`) instead of opening the panel.
    recording: AtomicBool,
    /// The page was sent `close-asked` and has not answered.
    close_asked: AtomicBool,
    page: Mutex<Page>,
    mark: Mutex<Option<ResourceId>>,
    to_worker: Sender<Msg>,
    /// Taken by the worker when it starts; what is sent before then waits.
    from_app: Mutex<Option<Receiver<Msg>>>,
}

impl Default for Resident {
    fn default() -> Self {
        let (to_worker, from_app) = channel();
        Resident {
            settings: Mutex::default(),
            unread: OnceLock::new(),
            changing: Mutex::default(),
            hotkey: Mutex::default(),
            recording: AtomicBool::new(false),
            close_asked: AtomicBool::new(false),
            page: Mutex::default(),
            mark: Mutex::default(),
            to_worker,
            from_app: Mutex::new(Some(from_app)),
        }
    }
}

#[derive(Default)]
struct Hotkey {
    registered: Option<Shortcut>,
    error: Option<String>,
}

/// What the main page has to be told. Until it says it listens (`main_ready`)
/// an event would be lost, so it is kept here for it to fetch.
#[derive(Default)]
struct Page {
    ready: bool,
    path: Option<String>,
    settings: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsView {
    close_to_tray: Option<bool>,
    hotkey: Option<String>,
    /// Why the hotkey does not work now (another program has it).
    hotkey_error: Option<String>,
    autostart: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Waiting {
    path: Option<String>,
    settings: bool,
    close_asked: bool,
}

#[derive(Serialize, Clone)]
struct OpenFolder {
    path: String,
}

fn send(app: &AppHandle, msg: Msg) {
    let _ = app.state::<Resident>().to_worker.send(msg);
}

fn view(app: &AppHandle) -> Result<SettingsView, String> {
    let state = app.state::<Resident>();
    let AppSettings { close_to_tray, hotkey } = state.settings.lock().unwrap().clone();
    let hotkey_error = state.hotkey.lock().unwrap().error.clone();
    Ok(SettingsView { close_to_tray, hotkey, hotkey_error, autostart: Autostart::of(app)?.enabled() })
}

#[tauri::command]
pub async fn app_settings(app: AppHandle) -> Result<SettingsView, String> {
    crate::blocking(move || view(&app)).await?
}

/// Saves the settings and applies them. A hotkey that is not one is refused
/// before anything changes; one another program has is saved, and the answer
/// says so (`hotkeyError`).
#[tauri::command]
pub async fn app_settings_set(
    app: AppHandle,
    close_to_tray: Option<bool>,
    hotkey: Option<String>,
    autostart: bool,
) -> Result<SettingsView, String> {
    crate::blocking(move || {
        let state = app.state::<Resident>();
        let _one = state.changing.lock().unwrap();
        let hotkey = hotkey.map(|h| h.trim().to_string()).filter(|h| !h.is_empty());
        if let Some(h) = &hotkey {
            let saved = state.settings.lock().unwrap().hotkey.clone();
            may_save_hotkey(h, saved.as_deref())?;
        }
        let new = AppSettings { close_to_tray, hotkey };
        save_settings(&config_path(), state.unread.get().map(String::as_str), &new)?;
        *state.settings.lock().unwrap() = new.clone();
        apply_hotkey(&app, new.hotkey.as_deref());
        Autostart::of(&app)?.set(autostart)?;
        view(&app)
    })
    .await?
}

/// Brings the window forward; with a path, the page opens that folder.
#[tauri::command]
pub async fn show_main(app: AppHandle, path: Option<String>) {
    bring_main(&app);
    let Some(path) = path else { return };
    let state = app.state::<Resident>();
    let mut page = state.page.lock().unwrap();
    if page.ready {
        drop(page);
        let _ = app.emit_to(MAIN, "open-folder", OpenFolder { path });
    } else {
        page.path = Some(path);
    }
}

/// Leaves the app in the tray. Refused when there is no icon to come back by.
#[tauri::command]
pub async fn hide_main(app: AppHandle) -> Result<(), String> {
    app.state::<Resident>().close_asked.store(false, Ordering::SeqCst);
    if !tray_there(&app) {
        return Err(NO_TRAY.into());
    }
    conceal_main(&app).map_err(|e| format!("창을 숨기지 못했어요: {e}"))
}

#[tauri::command]
pub async fn quit_app(app: AppHandle) {
    app.state::<Resident>().close_asked.store(false, Ordering::SeqCst);
    quit(&app);
}

/// The user backed out of the question `close-asked` made the page ask.
#[tauri::command]
pub async fn close_cancelled(app: AppHandle) {
    app.state::<Resident>().close_asked.store(false, Ordering::SeqCst);
}

#[tauri::command]
pub async fn hide_quick(app: AppHandle) {
    send(&app, Msg::HideQuick);
}

/// Brings the window forward with the app's settings open.
#[tauri::command]
pub async fn open_settings(app: AppHandle) {
    bring_main(&app);
    let state = app.state::<Resident>();
    let mut page = state.page.lock().unwrap();
    if page.ready {
        drop(page);
        let _ = app.emit_to(MAIN, "open-settings", ());
    } else {
        page.settings = true;
    }
}

/// The main page listens from now on; what came up before is handed over,
/// once. To the main window only: another page would take it away.
#[tauri::command]
pub async fn main_ready(app: AppHandle, window: WebviewWindow) -> Result<Waiting, String> {
    if window.label() != MAIN {
        return Err(NOT_MAIN.into());
    }
    let state = app.state::<Resident>();
    let mut page = state.page.lock().unwrap();
    page.ready = true;
    Ok(Waiting {
        path: page.path.take(),
        settings: std::mem::take(&mut page.settings),
        close_asked: state.close_asked.load(Ordering::SeqCst),
    })
}

/// The settings begin or stop waiting for a new hotkey to be pressed.
/// Windows hands the present one to the app, never to the page, so the page
/// could not tell that it was pressed.
#[tauri::command]
pub async fn hotkey_recording(app: AppHandle, on: bool) {
    app.state::<Resident>().recording.store(on, Ordering::SeqCst);
}

/// The card's page says how high its content is (CSS pixels).
#[tauri::command]
pub async fn card_height(app: AppHandle, height: f64) {
    if height.is_finite() {
        send(&app, Msg::CardHeight(height.clamp(40.0, 2000.0)));
    }
}

// ---- the hotkey -------------------------------------------------------------------

/// A key combination that can be taken from every program at once: one with
/// Ctrl, Alt or Win, since a bare key or Shift with a letter is typing. Ctrl
/// with one key is copying, saving and the like in other programs, and only
/// F1 to F24 go with it alone. Others are left to the registering, which may
/// refuse them (on the PC tried, Ctrl+Shift+Esc and Alt+F4 were). `readHotkey`
/// in src/hotkey.ts has the same rule.
fn parse_hotkey(text: &str) -> Result<Shortcut, String> {
    let key: Shortcut = text.parse().map_err(|_| HOTKEY_BAD)?;
    if !key.mods.intersects(Modifiers::CONTROL | Modifiers::ALT | Modifiers::SUPER) {
        return Err(HOTKEY_BAD.into());
    }
    let function_key = key.key.to_string().strip_prefix('F').is_some_and(|n| n.parse::<u8>().is_ok());
    if key.mods == Modifiers::CONTROL && !function_key {
        return Err(HOTKEY_EDITING.into());
    }
    Ok(key)
}

/// Whether the settings may be saved with the hotkey `wanted`. The one saved
/// already may stay though it is refused (`hotkeyError` says so): the other
/// settings are saved together with it.
fn may_save_hotkey(wanted: &str, saved: Option<&str>) -> Result<(), String> {
    if saved == Some(wanted) { Ok(()) } else { parse_hotkey(wanted).map(|_| ()) }
}

/// Registers `wanted` in place of the hotkey there was. What went wrong is
/// kept for the settings to show; the app works without a hotkey.
fn apply_hotkey(app: &AppHandle, wanted: Option<&str>) {
    let state = app.state::<Resident>();
    let shortcuts = app.global_shortcut();
    let wanted = wanted.map(parse_hotkey).transpose();
    // Not locked while registering, which waits for the UI thread.
    let had = state.hotkey.lock().unwrap().registered;
    if had.is_some() && wanted == Ok(had) {
        return;
    }
    if let Some(old) = had {
        let _ = shortcuts.unregister(old);
    }
    let registered = wanted.and_then(|key| {
        let Some(key) = key else { return Ok(None) };
        let pressed = |app: &AppHandle, _: &Shortcut, event: ShortcutEvent| {
            if event.state != ShortcutState::Pressed {
                return;
            }
            // Only while the settings are in front, so a page that never said it stopped takes nothing.
            let recording = app.state::<Resident>().recording.load(Ordering::SeqCst);
            if recording && app.get_webview_window(MAIN).is_some_and(|w| w.is_focused().unwrap_or(false)) {
                let _ = app.emit_to(MAIN, "hotkey-pressed", ());
            } else {
                send(app, Msg::Hotkey);
            }
        };
        match shortcuts.on_shortcut(key, pressed) {
            Ok(()) => Ok(Some(key)),
            Err(e) if e.to_string().contains("already registered") => Err(HOTKEY_TAKEN.into()),
            Err(e) => Err(format!("단축키를 등록하지 못했어요: {e}")),
        }
    });
    *state.hotkey.lock().unwrap() = match registered {
        Ok(registered) => Hotkey { registered, error: None },
        Err(e) => Hotkey { registered: None, error: Some(e) },
    };
}

// ---- the main window ----------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CloseAction {
    Quit,
    Hide,
    Ask,
}

/// What closing the window does, by the user's choice (None: not made yet)
/// and whether the tray icon is there to come back by.
pub fn on_close(setting: Option<bool>, tray_ok: bool) -> CloseAction {
    match setting {
        _ if !tray_ok => CloseAction::Quit,
        None => CloseAction::Ask,
        Some(true) => CloseAction::Hide,
        Some(false) => CloseAction::Quit,
    }
}

/// Shows the window, out of the tray or the taskbar, in front, its page first
/// (`page_visible`). This and `conceal_main` are the only ways the window is
/// shown and hidden, each in one go on the UI thread: were they mixed, a page
/// that takes itself for hidden could stay behind a window that is seen.
pub fn bring_main(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let Some(window) = handle.get_webview_window(MAIN) else { return };
        session::shown_for_good();
        page_visible(&window, true);
        if window.is_minimized().unwrap_or(false) {
            let _ = window.unminimize();
        }
        let _ = window.show();
        let _ = window.set_focus();
    });
}

/// Hides the window into the tray, and tells its page.
fn conceal_main(app: &AppHandle) -> tauri::Result<()> {
    let handle = app.clone();
    app.run_on_main_thread(move || {
        let Some(window) = handle.get_webview_window(MAIN) else { return };
        if window.hide().is_ok() {
            page_visible(&window, false);
        }
    })
}

/// Whether ending the app now would cut a job or a plan short.
fn work_under_way() -> bool {
    crate::ops::active_jobs() > 0 || crate::plans::running()
}

/// Ends the app, after asking when work is under way.
fn quit(app: &AppHandle) {
    if work_under_way() {
        crate::confirm_close(app, MAIN);
    } else {
        app.exit(0);
    }
}

/// A window was asked to close (its X, Alt+F4, the taskbar), and the caller
/// kept it open: what happens instead. On the UI thread.
pub fn close_requested(app: &AppHandle, label: &str) {
    match label {
        MAIN => {}
        CARD => return,
        _ => return send(app, Msg::HideQuick),
    }
    let state = app.state::<Resident>();
    let setting = state.settings.lock().unwrap().close_to_tray;
    match on_close(setting, tray_there(app)) {
        CloseAction::Quit => quit(app),
        CloseAction::Hide => {
            if conceal_main(app).is_err() {
                quit(app);
            }
        }
        // Asked before and never answered: the page is broken, or the user
        // wants out. The window must close either way.
        CloseAction::Ask if state.close_asked.swap(true, Ordering::SeqCst) => quit(app),
        CloseAction::Ask => {
            // Closed from the taskbar while minimized: the question has to be seen.
            bring_main(app);
            if state.page.lock().unwrap().ready {
                let _ = app.emit_to(MAIN, "close-asked", ());
            }
        }
    }
}

/// The quick panel closes when the user turns to something else.
pub fn focus_lost(app: &AppHandle, label: &str) {
    if label == QUICK {
        send(app, Msg::QuickBlur);
    }
}

/// A window began or finished loading a page.
pub fn page_load(app: &AppHandle, label: &str, event: PageLoadEvent) {
    match (label, event) {
        // A page that loads again listens to nothing until it says so.
        (MAIN, PageLoadEvent::Started) => {
            let state = app.state::<Resident>();
            state.page.lock().unwrap().ready = false;
            state.recording.store(false, Ordering::SeqCst);
        }
        (CARD | QUICK, PageLoadEvent::Finished) => send(app, Msg::Loaded(label.into())),
        _ => {}
    }
}

/// What a restarted app is given: this start's arguments without `--hidden`.
/// The updater and `relaunch` pass them on, and an app the user has just
/// updated has to come back with its window.
pub fn restart_env() -> tauri::Env {
    let mut env = tauri::Env::default();
    env.args_os.retain(|a| a != HIDDEN_ARG);
    env
}

/// Another start of the app, which ends right away: this one comes forward.
/// The window is shown by the worker, since this arrives inside a message
/// from the other process, maybe before there is a window.
pub fn second_start(app: &AppHandle) {
    send(app, Msg::ShowMain);
}

/// Keeps the app to one process: a second start ends and calls `second_start` here.
pub fn single_instance() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    tauri_plugin_single_instance::init(|app, _, _| second_start(app))
}

/// In the app's resource table for one thing: once it is gone,
/// `cleanup_before_exit` ran, and took the single instance's lock with it.
struct Mark;

impl Resource for Mark {}

fn set_mark(app: &AppHandle) {
    let mark = app.resources_table().add(Mark);
    *app.state::<Resident>().mark.lock().unwrap() = Some(mark);
}

/// The updater readied the app to end (`cleanup_before_exit`: the windows
/// hidden, the tray icon and every resource let go), and then its installer did
/// not start. What the app needs of that is made again. The hotkey and the event
/// listeners are no resources and were never gone; the page's update is one,
/// and the page looks for it anew (Updater.tsx `stale`).
///
/// An install that failed before the cleaning up left all in place. The lock
/// is then not taken again: the plugin would find this very app holding it, and
/// end it. It also ends this app when another start took the lock during the UAC
/// prompt. That is meant: `update_prepare` has stopped all work and written the
/// caches, no window of this app is shown yet, and the other one has its own.
pub fn back_after_failed_update(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let mark = *handle.state::<Resident>().mark.lock().unwrap();
        let cleaned = !mark.is_some_and(|m| handle.resources_table().has(m));
        if cleaned {
            // The tray watch may have made a new icon meanwhile; its window would go with the leftovers.
            drop(handle.remove_tray_by_id(TRAY));
            destroy_leftovers(&format!("{}-sic", handle.config().identifier));
            set_mark(&handle);
            if let Err(e) = handle.plugin(single_instance()) {
                eprintln!("single instance: {e}");
            }
        }
        if !tray_there(&handle) {
            remake_tray(&handle);
        }
    });
    bring_main(app);
}

/// Destroys the hidden windows of a tray icon and of the single instance
/// (class `instance`) that the updater dropped on a thread of its own, where
/// Windows does not let them be destroyed. The icon's would put a second icon
/// up when Explorer restarts. On the UI thread, whose windows they are.
fn destroy_leftovers(instance: &str) {
    unsafe extern "system" fn list(hwnd: HWND, found: LPARAM) -> i32 {
        unsafe { (*(found as *mut Vec<HWND>)).push(hwnd) };
        TRUE
    }
    let mut windows: Vec<HWND> = Vec::new();
    unsafe { EnumThreadWindows(GetCurrentThreadId(), Some(list), &raw mut windows as LPARAM) };
    for hwnd in windows {
        let mut name = [0u16; 256];
        let len = unsafe { GetClassNameW(hwnd, name.as_mut_ptr(), name.len() as i32) };
        let name = String::from_utf16_lossy(&name[..len.max(0) as usize]);
        if name == "tray_icon_app" || name == instance {
            unsafe { DestroyWindow(hwnd) };
        }
    }
}

/// At the start of the app, with its window made and still hidden.
pub fn setup(app: &AppHandle) -> io::Result<()> {
    let state = app.state::<Resident>();
    set_mark(app);
    if let Some(hwnd) = app.get_webview_window(MAIN).and_then(|w| w.hwnd().ok()) {
        session::watch(hwnd.0 as HWND, work_under_way);
    }
    let settings = load_patiently(&config_path()).unwrap_or_else(|e| {
        eprintln!("app.json: {e}");
        let _ = state.unread.set(e);
        // Nothing is taken for the user's choice: closing asks, and no key is taken from other programs.
        AppSettings { close_to_tray: None, hotkey: None }
    });
    if let Some(why) = state.unread.get() {
        state.hotkey.lock().unwrap().error = Some(format!("{why} {UNREAD_HOTKEY}"));
    } else {
        apply_hotkey(app, settings.hotkey.as_deref());
    }
    *state.settings.lock().unwrap() = settings;
    let tray = make_tray(app);
    if !tray || !std::env::args().any(|a| a == HIDDEN_ARG) {
        bring_main(app);
    } else {
        // Its window is not shown yet, but its page does not know.
        let _ = conceal_main(app);
    }
    let Some(from_app) = state.from_app.lock().unwrap().take() else { return Ok(()) };
    let worker = Worker::new(app.clone());
    std::thread::Builder::new().name("tray".into()).spawn(move || worker.run(from_app)).map(|_| ())
}

// ---- the tray icon ------------------------------------------------------------------

/// Puts the icon in the notification area. No tooltip: the card is ours.
fn make_tray(app: &AppHandle) -> bool {
    let Some(icon) = app.default_window_icon().cloned() else { return false };
    let made = TrayIconBuilder::with_id(TRAY).icon(icon).on_tray_icon_event(|tray, event| {
        let msg = match event {
            // Move too: an Enter goes missing when the mouse was over the icon only for a moment before.
            TrayIconEvent::Enter { rect, .. } | TrayIconEvent::Move { rect, .. } => Msg::Hover(icon_rect(rect)),
            TrayIconEvent::Leave { .. } => Msg::Unhover,
            TrayIconEvent::Click { button_state: MouseButtonState::Down, .. } => Msg::Press,
            TrayIconEvent::Click { button: MouseButton::Left, .. } => Msg::ToggleMain,
            TrayIconEvent::Click { button: MouseButton::Right, rect, .. } => Msg::Quick(icon_rect(rect)),
            TrayIconEvent::DoubleClick { button: MouseButton::Left, .. } => Msg::DoubleClick,
            _ => return,
        };
        send(tray.app_handle(), msg);
    });
    made.build(app).is_ok()
}

/// The icon made anew, in place of the one there was. On the UI thread.
fn remake_tray(app: &AppHandle) {
    drop(app.remove_tray_by_id(TRAY));
    make_tray(app);
}

fn icon_rect(rect: tauri::Rect) -> Rect {
    let (at, size) = (rect.position.to_physical::<i32>(1.0), rect.size.to_physical::<u32>(1.0));
    Rect::new((at.x, at.y), (size.width, size.height))
}

/// Whether Windows has the icon now. The tray object alone does not say: it
/// is made even when Explorer is not running, and waits for it to start.
/// Setting the (empty) tooltip again fails when there is no icon to set it on.
fn tray_there(app: &AppHandle) -> bool {
    app.tray_by_id(TRAY).is_some_and(|t| t.set_tooltip(None::<&str>).is_ok())
}

// ---- the popups ---------------------------------------------------------------------

enum Msg {
    Hover(Rect),
    Unhover,
    Press,
    DoubleClick,
    ToggleMain,
    ShowMain,
    /// The quick panel beside the icon.
    Quick(Rect),
    /// The quick panel opened or closed, without an icon to put it beside.
    Hotkey,
    HideQuick,
    QuickBlur,
    Loaded(String),
    CardHeight(f64),
}

/// The mouse on the tray icon.
struct Hover {
    icon: Rect,
    since: Instant,
    /// The card was shown for it, or a click said it is not wanted.
    done: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Stage {
    Gone,
    /// Built, and shown at this time at the latest.
    Loading(Instant),
    /// Since when.
    Shown(Instant),
    Hidden(Instant),
}

struct Popup {
    label: &'static str,
    page: &'static str,
    stage: Stage,
    spot: Spot,
    /// At 100% scale.
    size: (f64, f64),
}

impl Popup {
    fn new(label: &'static str, page: &'static str, size: (f64, f64)) -> Popup {
        Popup { label, page, stage: Stage::Gone, spot: Spot::default(), size }
    }

    fn open(&self) -> bool {
        matches!(self.stage, Stage::Loading(_) | Stage::Shown(_))
    }

    fn window(&self, app: &AppHandle) -> Option<WebviewWindow> {
        app.get_webview_window(self.label)
    }

    /// Opens the popup at `spot`: at once when its window is there,
    /// else when the page has loaded, so it never shows empty.
    fn show(&mut self, app: &AppHandle, spot: Spot) {
        self.spot = spot;
        if self.stage != Stage::Gone && self.window(app).is_some() {
            if self.open() {
                self.put(app);
            } else {
                self.reveal(app);
            }
            return;
        }
        // Its window of before may still be on its way out, and has the label until it is.
        match twice(TEARDOWN, || self.build(app)) {
            Ok(()) => {
                self.stage = Stage::Loading(Instant::now() + LOAD_WAIT);
                self.put(app);
            }
            Err(e) => {
                eprintln!("{}: {e}", self.label);
                self.stage = Stage::Gone;
            }
        }
    }

    fn build(&self, app: &AppHandle) -> tauri::Result<()> {
        // The dev server serves the pages itself, and nothing is embedded then.
        if !tauri::is_dev() && !has_page(app.asset_resolver().iter().map(|(name, _)| name), self.page) {
            return Err(tauri::Error::AssetNotFound(self.page.into()));
        }
        WebviewWindowBuilder::new(app, self.label, WebviewUrl::App(self.page.into()))
            .title("fine-file")
            .inner_size(self.size.0, self.size.1)
            .visible(false)
            .focused(false)
            .focusable(self.label != CARD)
            .always_on_top(true)
            .skip_taskbar(true)
            .decorations(false)
            .resizable(false)
            .maximizable(false)
            .minimizable(false)
            .build()
            .map(|window| round_corners(&window))
    }

    /// Moves the window to its place, at the size it has on that screen.
    fn put(&self, app: &AppHandle) {
        let (Some(window), Some((work, _, scale))) = (self.window(app), screen(app, self.spot.on)) else { return };
        let px = |v: f64, room: i32| ((v * scale).round() as i32).min(room - 2 * GAP).max(1);
        let size = (px(self.size.0, work.right - work.left), px(self.size.1, work.bottom - work.top));
        if let Ok(hwnd) = window.hwnd() {
            put_content(hwnd.0 as HWND, place(self.spot.anchor, size, work), size);
        }
    }

    fn reveal(&mut self, app: &AppHandle) {
        let Some(window) = self.window(app) else {
            self.stage = Stage::Gone;
            return;
        };
        self.stage = Stage::Shown(Instant::now());
        // Again for a new window, which Tauri was still sizing the first time.
        self.put(app);
        page_visible(&window, true);
        if self.label == CARD {
            show_without_focus(&window, true);
        } else {
            let _ = window.show();
            let _ = window.set_focus();
            let _ = app.emit_to(QUICK, "quick-shown", ());
        }
    }

    fn hide(&mut self, app: &AppHandle) {
        if !self.open() {
            return;
        }
        self.stage = Stage::Hidden(Instant::now());
        if let Some(window) = self.window(app) {
            if self.label == CARD {
                show_without_focus(&window, false);
            } else {
                let _ = window.hide();
            }
            page_visible(&window, false);
        }
    }

    /// Shows a popup that waited for its page, and lets one go that was not used for long.
    fn tick(&mut self, app: &AppHandle, now: Instant) {
        match self.stage {
            Stage::Loading(by) if now >= by => self.reveal(app),
            Stage::Hidden(since) if now >= since + POPUP_IDLE => {
                self.stage = Stage::Gone;
                if let Some(window) = self.window(app) {
                    let _ = window.destroy();
                }
            }
            _ => {}
        }
    }

    /// When `tick` has something to do next.
    fn due(&self) -> Option<Instant> {
        match self.stage {
            Stage::Loading(by) => Some(by),
            Stage::Hidden(since) => Some(since + POPUP_IDLE),
            _ => None,
        }
    }
}

/// What `work` comes to, the second time when the first one failed.
fn twice<T, E>(wait: Duration, mut work: impl FnMut() -> Result<T, E>) -> Result<T, E> {
    work().or_else(|_| {
        std::thread::sleep(wait);
        work()
    })
}

/// Rounds the window as Windows 11 rounds its flyouts. Windows 10 knows nothing
/// of it and leaves the window square.
fn round_corners(window: &WebviewWindow) {
    let Ok(hwnd) = window.hwnd() else { return };
    let round = DWMWCP_ROUND;
    unsafe {
        DwmSetWindowAttribute(hwnd.0 as HWND, DWMWA_WINDOW_CORNER_PREFERENCE as u32, (&raw const round).cast(), size_of_val(&round) as u32)
    };
}

/// Whether `page` is among the embedded files. Looked for in their list:
/// asked for by name, a page that is missing comes back as index.html, and
/// the popup would show the whole app in a small window.
fn has_page<S: AsRef<str>>(mut files: impl Iterator<Item = S>, page: &str) -> bool {
    files.any(|f| f.as_ref().trim_start_matches('/') == page)
}

/// Moves and sizes a window so that what it shows is at `at` with `size`
/// (physical pixels). Around that a window without a frame keeps an invisible
/// edge, which Tauri's own sizing gets wrong for a window that cannot be
/// resized (it adds a title bar's height).
fn put_content(hwnd: HWND, at: (i32, i32), size: (i32, i32)) {
    let quiet = SWP_NOZORDER | SWP_NOACTIVATE;
    const NONE: RECT = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    let (mut outer, mut inner, mut start) = (NONE, NONE, windows::Win32::Foundation::POINT::default());
    unsafe {
        // Moved first: on a screen with another scale Windows resizes the
        // window as it arrives, edge and all.
        SetWindowPos(hwnd, null_mut(), at.0, at.1, 0, 0, quiet | SWP_NOSIZE);
        let measured = GetWindowRect(hwnd, &mut outer) != 0
            && GetClientRect(hwnd, &mut inner) != 0
            && ClientToScreen(windows::Win32::Foundation::HWND(hwnd), &mut start).as_bool();
        if !measured {
            return;
        }
        let (left, top) = (start.x - outer.left, start.y - outer.top);
        let edges = (outer.right - outer.left - inner.right, outer.bottom - outer.top - inner.bottom);
        SetWindowPos(hwnd, null_mut(), at.0 - left, at.1 - top, size.0 + edges.0, size.1 + edges.1, quiet);
    }
}

/// Shows or hides a window over the others and leaves the focus where it is
/// (Tauri's `show` activates the window).
fn show_without_focus(window: &WebviewWindow, show: bool) {
    let Ok(hwnd) = window.hwnd() else { return };
    let keep = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
    let flags = if show { keep | SWP_SHOWWINDOW } else { keep | SWP_NOZORDER | SWP_HIDEWINDOW };
    unsafe { SetWindowPos(hwnd.0 as HWND, HWND_TOPMOST, 0, 0, 0, 0, flags) };
}

/// Tells the page whether it is seen (`document.visibilityState`), which
/// WebView2 does not find out from its window: a hidden page reads nothing.
fn page_visible(window: &WebviewWindow, visible: bool) {
    let page: &tauri::Webview = window.as_ref();
    let _ = if visible { page.show() } else { page.hide() };
}

struct Worker {
    app: AppHandle,
    hover: Option<Hover>,
    card: Popup,
    quick: Popup,
    /// The window in front when the panel opened, and whether the panel was since.
    front: (usize, bool),
    /// The button press to come belongs to a double click whose first half did the work.
    second_click: bool,
    tray_check: Instant,
    tray_misses: u32,
}

impl Worker {
    fn new(app: AppHandle) -> Worker {
        Worker {
            app,
            hover: None,
            card: Popup::new(CARD, "tray-card.html", (CARD_WIDTH, CARD_HEIGHT)),
            quick: Popup::new(QUICK, "quick.html", QUICK_SIZE),
            front: (0, false),
            second_click: false,
            tray_check: Instant::now(),
            tray_misses: 0,
        }
    }

    fn run(mut self, from_app: Receiver<Msg>) {
        loop {
            let msg = match from_app.recv_timeout(self.wait()) {
                Ok(msg) => Some(msg),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            };
            // The icon works only as long as this thread does: a panic ends one message, not all of them.
            let _ = catch_unwind(AssertUnwindSafe(|| {
                if let Some(msg) = msg {
                    self.handle(msg);
                }
                self.tick();
            }));
        }
    }

    /// How long nothing has to be done if no message comes.
    fn wait(&self) -> Duration {
        let now = Instant::now();
        let mut wait = self.tray_check.saturating_duration_since(now);
        if self.hover.is_some() {
            wait = wait.min(HOVER_TICK);
        }
        if matches!(self.quick.stage, Stage::Shown(_)) {
            wait = wait.min(QUICK_TICK);
        }
        for due in [self.card.due(), self.quick.due()].into_iter().flatten() {
            wait = wait.min(due.saturating_duration_since(now));
        }
        wait
    }

    fn handle(&mut self, msg: Msg) {
        match msg {
            Msg::Hover(icon) => match &mut self.hover {
                Some(h) => h.icon = icon,
                None => self.hover = Some(Hover { icon, since: Instant::now(), done: false }),
            },
            Msg::Unhover => self.unhover(),
            Msg::Press => {
                self.second_click = false;
                self.no_card();
            }
            Msg::DoubleClick => self.second_click = true,
            Msg::ToggleMain => {
                self.no_card();
                if !std::mem::take(&mut self.second_click) {
                    self.toggle_main();
                }
            }
            Msg::ShowMain => bring_main(&self.app),
            Msg::Quick(icon) => {
                self.no_card();
                self.show_quick(Spot::icon(icon));
            }
            Msg::Hotkey if self.quick.open() => self.quick.hide(&self.app),
            Msg::Hotkey => {
                let mouse = cursor().unwrap_or_default();
                if let Some((work, whole, _)) = screen(&self.app, mouse) {
                    self.show_quick(Spot::corner(mouse, whole, work));
                }
            }
            Msg::HideQuick => self.quick.hide(&self.app),
            Msg::QuickBlur => self.check_quick(),
            Msg::Loaded(label) => {
                let now = Instant::now();
                for (popup, more) in [(&mut self.card, HEIGHT_WAIT), (&mut self.quick, Duration::ZERO)] {
                    if popup.label == label && matches!(popup.stage, Stage::Loading(_)) {
                        popup.stage = Stage::Loading(now + more);
                    }
                }
            }
            Msg::CardHeight(height) => {
                self.card.size.1 = height;
                if self.card.open() {
                    self.card.put(&self.app);
                }
                if matches!(self.card.stage, Stage::Loading(_)) {
                    self.card.stage = Stage::Loading(Instant::now());
                }
            }
        }
    }

    fn tick(&mut self) {
        let now = Instant::now();
        // The tray does not always tell that the mouse left (it was on the
        // icon for one move only, the overflow panel closed under it), and a
        // card that stays would be in the way for good.
        if let Some(h) = &mut self.hover {
            if !cursor().is_some_and(|at| h.icon.has(at)) {
                self.unhover();
            } else if !h.done && now >= h.since + HOVER_WAIT {
                h.done = true;
                let icon = h.icon;
                if !self.quick.open() {
                    self.card.show(&self.app, Spot::icon(icon));
                }
            }
        }
        self.card.tick(&self.app, now);
        self.quick.tick(&self.app, now);
        if matches!(self.quick.stage, Stage::Shown(_)) {
            self.check_quick();
        }
        if now >= self.tray_check {
            self.watch_tray(now);
        }
    }

    fn unhover(&mut self) {
        self.hover = None;
        self.card.hide(&self.app);
    }

    /// The icon was clicked: no card until the mouse comes back to it.
    fn no_card(&mut self) {
        if let Some(h) = &mut self.hover {
            h.done = true;
        }
        self.card.hide(&self.app);
    }

    fn toggle_main(&self) {
        let Some(window) = self.app.get_webview_window(MAIN) else { return };
        if window.is_visible().unwrap_or(false) && !window.is_minimized().unwrap_or(false) {
            let _ = conceal_main(&self.app);
        } else {
            bring_main(&self.app);
        }
    }

    fn show_quick(&mut self, spot: Spot) {
        self.front = (unsafe { GetForegroundWindow() } as usize, false);
        self.quick.show(&self.app, spot);
    }

    /// Hides the panel once another window is in front: after the panel was,
    /// or, when Windows did not let it come to the front, after the window
    /// that stayed there. Looked at rather than believed from focus events,
    /// which also come when the focus only moves into the page.
    fn check_quick(&mut self) {
        let Stage::Shown(since) = self.quick.stage else { return };
        let Some(own) = self.quick.window(&self.app).and_then(|w| w.hwnd().ok()).map(|h| h.0 as usize) else {
            self.quick.stage = Stage::Gone;
            return;
        };
        let front = unsafe { GetForegroundWindow() };
        // None while Windows changes from one to the next.
        if front.is_null() {
            return;
        }
        let owner = unsafe { GetAncestor(front, GA_ROOTOWNER) };
        if front as usize == own || owner as usize == own {
            self.front.1 = true;
        } else if since.elapsed() < SETTLE {
            // The focus is still on its way: from the taskbar, or from the panel hidden just before.
        } else if self.front.1 || front as usize != self.front.0 {
            self.quick.hide(&self.app);
        }
    }

    /// A hidden app whose icon is gone cannot be reached. Explorer restarting
    /// is no reason to jump up: tray-icon puts the icon back when Explorer
    /// says it is ready. When it stays away it is made anew, and after a few
    /// tries the window comes back.
    fn watch_tray(&mut self, now: Instant) {
        let hidden = self.app.get_webview_window(MAIN).is_some_and(|w| !w.is_visible().unwrap_or(true));
        if !hidden || tray_there(&self.app) {
            self.tray_misses = 0;
            self.tray_check = now + TRAY_CHECK;
            return;
        }
        self.tray_misses += 1;
        self.tray_check = now + TRAY_RECHECK;
        if self.tray_misses > TRAY_MISSES {
            self.tray_misses = 0;
            bring_main(&self.app);
            return;
        }
        let app = self.app.clone();
        let _ = self.app.run_on_main_thread(move || remake_tray(&app));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Registry::{RegDeleteTreeW, REG_BINARY};

    #[test]
    fn closing_hides_only_into_a_tray_that_is_there() {
        for setting in [None, Some(true), Some(false)] {
            assert_eq!(on_close(setting, false), CloseAction::Quit);
        }
        assert_eq!(on_close(None, true), CloseAction::Ask);
        assert_eq!(on_close(Some(true), true), CloseAction::Hide);
        assert_eq!(on_close(Some(false), true), CloseAction::Quit);
    }

    const SCREEN: Rect = Rect { left: 0, top: 0, right: 1920, bottom: 1080 };
    const PANEL: (i32, i32) = (380, 520);

    fn icon(x: i32, y: i32) -> Rect {
        Rect { left: x, top: y, right: x + 24, bottom: y + 24 }
    }

    #[test]
    fn a_popup_sits_beside_the_taskbar_wherever_that_is() {
        // Bottom: above the taskbar, centred on the icon.
        let work = Rect { bottom: 1032, ..SCREEN };
        assert_eq!(place(icon(1500, 1044), PANEL, work), (1512 - 190, 1032 - 8 - 520));
        // Top.
        let work = Rect { top: 48, ..SCREEN };
        assert_eq!(place(icon(1500, 12), PANEL, work), (1512 - 190, 48 + 8));
        // Left.
        let work = Rect { left: 60, ..SCREEN };
        assert_eq!(place(icon(18, 500), PANEL, work), (60 + 8, 512 - 260));
        // Right.
        let work = Rect { right: 1860, ..SCREEN };
        assert_eq!(place(icon(1878, 500), PANEL, work), (1860 - 8 - 380, 512 - 260));
    }

    #[test]
    fn a_popup_stays_inside_the_work_area() {
        // The icon in the corner of the screen, and on a second monitor to the left of the first.
        let work = Rect { bottom: 1032, ..SCREEN };
        assert_eq!(place(icon(1890, 1044), PANEL, work), (1920 - 8 - 380, 1032 - 8 - 520));
        let second = Rect { left: -1920, top: -200, right: 0, bottom: 832 };
        assert_eq!(place(icon(-1918, 844), PANEL, second), (-1920 + 8, 832 - 8 - 520));
        // An icon inside the work area (the overflow panel, a taskbar that hides itself): over it, or under it without room.
        assert_eq!(place(icon(1000, 900), PANEL, SCREEN), (1012 - 190, 900 - 8 - 520));
        assert_eq!(place(icon(1000, 10), PANEL, SCREEN), (1012 - 190, 34 + 8));
        // Larger than the work area: its start is what shows.
        assert_eq!(place(icon(100, 390), (500, 600), Rect { left: 0, top: 0, right: 400, bottom: 380 }), (0, 0));
    }

    #[test]
    fn without_an_icon_the_popup_goes_to_the_notification_corner() {
        let at = |work: Rect| place(corner(SCREEN, work), PANEL, work);
        assert_eq!(at(Rect { bottom: 1032, ..SCREEN }), (1920 - 8 - 380, 1032 - 8 - 520));
        assert_eq!(at(Rect { top: 48, ..SCREEN }), (1920 - 8 - 380, 48 + 8));
        assert_eq!(at(Rect { left: 60, ..SCREEN }), (60 + 8, 1080 - 8 - 520));
        assert_eq!(at(Rect { right: 1860, ..SCREEN }), (1860 - 8 - 380, 1080 - 8 - 520));
        assert_eq!(at(SCREEN), (1920 - 8 - 380, 1080 - 8 - 520), "a taskbar that hides itself");
    }

    #[test]
    fn a_popup_opens_on_the_screen_it_was_asked_for_on() {
        // The primary between a screen on its left (negative x) and one on its right.
        let screens = [SCREEN, Rect { left: -1920, right: 0, ..SCREEN }, Rect { left: 1920, right: 3840, ..SCREEN }];
        for monitor in screens {
            let bars = [
                ("bottom", Rect { bottom: monitor.bottom - 48, ..monitor }, (monitor.right - 100, monitor.bottom - 36)),
                ("top", Rect { top: monitor.top + 48, ..monitor }, (monitor.right - 100, monitor.top + 12)),
                ("left", Rect { left: monitor.left + 60, ..monitor }, (monitor.left + 18, monitor.bottom - 100)),
                ("right", Rect { right: monitor.right - 60, ..monitor }, (monitor.right - 42, monitor.bottom - 100)),
                ("hidden", monitor, (monitor.right - 100, monitor.bottom - 36)),
            ];
            for (bar, work, at) in bars {
                let mouse = (monitor.left + 5, monitor.top + 5);
                for spot in [Spot::corner(mouse, monitor, work), Spot::icon(icon(at.0, at.1))] {
                    // As Windows looks it up: the screen that has the point, none when no screen does.
                    let found = screens.iter().find(|s| s.has(spot.on));
                    assert_eq!(found, Some(&monitor), "{bar}: {spot:?}");
                    let (x, y) = place(spot.anchor, PANEL, work);
                    assert!(work.has((x, y)) && work.has((x + PANEL.0 - 1, y + PANEL.1 - 1)), "{bar}: {x},{y}");
                }
            }
        }
    }

    #[test]
    fn a_popup_needs_a_page_of_its_own() {
        let files = ["/index.html", "/assets/quick.html.js", "/tray-card.html"];
        assert!(has_page(files.iter(), "tray-card.html"));
        assert!(!has_page(files.iter(), "quick.html"));
    }

    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Dir {
            let dir = std::env::temp_dir().join(format!("ff-resident-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            Dir(dir)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn settings_survive_a_missing_broken_or_newer_file() {
        let dir = Dir::new("settings");
        let file = dir.0.join("app.json");
        let defaults = AppSettings { close_to_tray: None, hotkey: Some("Ctrl+Alt+F".into()) };
        assert_eq!(load_from(&file).unwrap(), defaults.clone());
        assert!(!file.exists(), "reading writes nothing");

        std::fs::write(&file, "{ \"close_to_tray\": tr").unwrap();
        assert_eq!(load_from(&file).unwrap(), defaults.clone());
        assert!(!file.exists());
        assert_eq!(std::fs::read_to_string(dir.0.join("app.json.bad")).unwrap(), "{ \"close_to_tray\": tr");

        std::fs::write(&file, "\u{feff}{ \"close_to_tray\": true, \"from_later\": [1] }").unwrap();
        assert_eq!(load_from(&file).unwrap(), AppSettings { close_to_tray: Some(true), ..defaults });

        // No hotkey is a choice, not a missing one.
        let off = AppSettings { close_to_tray: Some(false), hotkey: None };
        save_to(&file, &off).unwrap();
        assert_eq!(load_from(&file).unwrap(), off);
        assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 2, "no temp file stays");
    }

    /// Open for this test alone, as a backup or an antivirus may have it for a moment.
    fn locked(file: &Path) -> std::fs::File {
        use std::os::windows::fs::OpenOptionsExt;
        std::fs::OpenOptions::new().read(true).share_mode(0).open(file).unwrap()
    }

    #[test]
    fn settings_locked_for_a_moment_are_read_after_it() {
        let dir = Dir::new("moment");
        let file = dir.0.join("app.json");
        let saved = AppSettings { close_to_tray: Some(true), hotkey: None };
        save_to(&file, &saved).unwrap();
        let lock = locked(&file);
        let release = std::thread::spawn(move || {
            std::thread::sleep(READ_AGAIN / 2);
            drop(lock);
        });
        assert_eq!(load_patiently(&file), Ok(saved));
        release.join().unwrap();
    }

    #[test]
    fn settings_that_stay_locked_are_not_written_over() {
        let dir = Dir::new("locked");
        let file = dir.0.join("app.json");
        save_to(&file, &AppSettings { close_to_tray: Some(true), hotkey: None }).unwrap();
        let before = std::fs::read(&file).unwrap();
        let lock = locked(&file);
        let why = load_patiently(&file).unwrap_err();
        assert_eq!(why, UNREAD_BUSY);
        drop(lock);
        let new = AppSettings::default();
        assert_eq!(save_settings(&file, Some(&why), &new), Err(format!("{UNREAD_BUSY} {UNREAD_SETTINGS}")));
        assert_eq!(std::fs::read(&file).unwrap(), before);
        assert_eq!(save_settings(&file, None, &new), Ok(()));
        assert_eq!(load_from(&file).unwrap(), new);
    }

    #[test]
    fn settings_that_cannot_be_read_at_all_are_not_waited_for() {
        let dir = Dir::new("denied");
        // Windows refuses to read a folder as a file (error 5), as it does a file without rights.
        let file = dir.0.join("app.json");
        std::fs::create_dir(&file).unwrap();
        let began = Instant::now();
        let why = load_patiently(&file).unwrap_err();
        assert!(why.contains("권한") && !why.contains(UNREAD_BUSY), "{why}");
        assert!(began.elapsed() < READ_AGAIN, "{:?}", began.elapsed());
    }

    #[test]
    fn the_popups_call_no_more_than_their_own_commands() {
        for command in ["trash_paths", "delete_forever", "plan_execute", "app_settings_set"] {
            assert!(may_call(MAIN, command));
            for label in [CARD, QUICK, "other"] {
                assert!(!may_call(label, command), "{label}: {command}");
            }
        }
        assert!(may_call(CARD, "card_height") && !may_call(QUICK, "card_height"));
        assert!(may_call(QUICK, "quit_app") && !may_call(CARD, "quit_app"));
    }

    #[test]
    fn what_fails_once_is_tried_once_more() {
        let tried = std::cell::Cell::new(0);
        let work = |good: u32| {
            tried.set(0);
            twice(Duration::ZERO, || {
                tried.set(tried.get() + 1);
                if tried.get() >= good { Ok(tried.get()) } else { Err(tried.get()) }
            })
        };
        assert_eq!((work(1), work(2), work(3)), (Ok(1), Ok(2), Err(2)));
    }

    #[test]
    fn a_hotkey_needs_a_modifier_that_typing_does_not_use() {
        let default = AppSettings::default().hotkey.unwrap();
        assert!(parse_hotkey(&default).is_ok());
        for good in ["Ctrl+Shift+Space", "Super+J", "Alt+F9"] {
            assert!(parse_hotkey(good).is_ok(), "{good}");
        }
        for bad in ["", "F", "Shift+F", "F5", "Ctrl+", "Ctrl+Alt", "Ctrl+없음"] {
            assert!(parse_hotkey(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn ctrl_with_one_ordinary_key_is_left_to_the_other_programs() {
        for editing in ["Ctrl+C", "Ctrl+V", "Ctrl+X", "Ctrl+Z", "Ctrl+A", "Ctrl+S", "Ctrl+1", "Ctrl+Space", "Ctrl+Insert", "Ctrl+NumpadAdd"] {
            assert_eq!(parse_hotkey(editing).unwrap_err(), HOTKEY_EDITING, "{editing}");
        }
        for good in ["Ctrl+F1", "Ctrl+F24", "Ctrl+Alt+C", "Ctrl+Shift+C", "Ctrl+Super+C"] {
            assert!(parse_hotkey(good).is_ok(), "{good}");
        }
    }

    #[test]
    fn a_saved_hotkey_that_is_refused_now_does_not_hold_up_the_other_settings() {
        assert_eq!(may_save_hotkey("Ctrl+C", Some("Ctrl+C")), Ok(()));
        assert_eq!(may_save_hotkey("Ctrl+C", Some("Ctrl+Alt+F")), Err(HOTKEY_EDITING.into()));
        assert_eq!(may_save_hotkey("Ctrl+C", None), Err(HOTKEY_EDITING.into()));
        assert_eq!(may_save_hotkey("Ctrl+Alt+G", Some("Ctrl+C")), Ok(()));
    }

    #[test]
    fn autostart_runs_this_exe_hidden_under_a_name_of_its_own() {
        assert_eq!(hidden_command(r"C:\Program Files\fine-file\fine-file.exe"), r#""C:\Program Files\fine-file\fine-file.exe" --hidden"#);
        assert_eq!(value_name("fine-file", "com.toxh13.fine-file"), "fine-file");
        assert_eq!(value_name("fine-file", "com.toxh13.fine-file-qa"), "fine-file (com.toxh13.fine-file-qa)");
    }

    /// A registry key of this test's own, never the real Run key.
    struct Key(String);

    impl Drop for Key {
        fn drop(&mut self) {
            let key = wide(&self.0);
            unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, key.as_ptr()) };
        }
    }

    #[test]
    fn autostart_is_read_back_from_the_registry() {
        let key = Key(format!(r"Software\fine-file-test-{}", std::process::id()));
        let auto = Autostart {
            run: format!(r"{}\Run", key.0),
            approved: format!(r"{}\Approved", key.0),
            name: "fine-file".into(),
            command: hidden_command(r"C:\a b\fine-file.exe"),
        };
        let stored = || reg_string(&auto.run, &auto.name);
        assert!(!auto.enabled());
        auto.set(false).unwrap();
        auto.set(true).unwrap();
        assert!(auto.enabled());
        assert_eq!(stored().as_deref(), Some(r#""C:\a b\fine-file.exe" --hidden"#));

        // Turned off in Task Manager: off here too, and left as the user has it until turned on again.
        set_value(&auto.approved, &auto.name, REG_BINARY, &[3, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8]).unwrap();
        assert!(!auto.enabled());
        auto.set(false).unwrap();
        assert!(stored().is_some());
        auto.set(true).unwrap();
        assert!(auto.enabled());

        auto.set(false).unwrap();
        assert!(!auto.enabled());
        assert_eq!(stored(), None);
    }
}
