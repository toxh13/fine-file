//! The end of the Windows session (sign-out, shutdown, restart) while a job or
//! a plan is under way.
//!
//! What Microsoft says ("Shutdown Changes for Windows Vista", WM_QUERYENDSESSION,
//! WM_ENDSESSION): each window is asked first and answers at once; cleaning up
//! belongs to WM_ENDSESSION. When that takes over 5 seconds, a program with a
//! visible window is shown to the user with its reason, who goes on or cancels;
//! one without is ended there. So the hidden main window is shown when it is
//! asked, with a reason, but only for work that cannot be done again. The
//! cleaning up itself is lib.rs's `RunEvent::Exit`, which tao calls inside
//! WM_ENDSESSION. Windows may still end the app: the user can choose to, and a
//! critical shutdown asks nobody.

use crate::win::wide;
use std::sync::atomic::{AtomicBool, Ordering};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::Shutdown::{ShutdownBlockReasonCreate, ShutdownBlockReasonDestroy};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    IsWindowVisible, ShowWindow, SW_HIDE, SW_SHOWNOACTIVATE, WM_ENDSESSION, WM_QUERYENDSESSION,
};

/// Names this module's window subclass among the others on the window (shellmenu.rs).
const SUBCLASS_ID: usize = 0x6666_7365;
const REASON: &str = "하던 파일 작업을 안전하게 멈추고 있어요";

/// The window was hidden and is shown for the end of the session only.
static SHOWN: AtomicBool = AtomicBool::new(false);

/// Has `hwnd`, the main window, hold up the end of the session while `busy`
/// says so. On the window's own thread, once.
pub fn watch(hwnd: HWND, busy: fn() -> bool) {
    unsafe { SetWindowSubclass(hwnd, Some(session_proc), SUBCLASS_ID, busy as *const () as usize) };
}

/// The user has the window now: it stays when the session does not end after all.
pub fn shown_for_good() {
    SHOWN.store(false, Ordering::SeqCst);
}

/// Must not panic (it is called from Windows).
unsafe extern "system" fn session_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM, _id: usize, data: usize) -> LRESULT {
    match msg {
        WM_QUERYENDSESSION => {
            // What `watch` was given.
            let busy: fn() -> bool = unsafe { std::mem::transmute(data as *const ()) };
            if busy() {
                hold(hwnd);
            }
        }
        // The session goes on: the user cancelled, or another program did.
        WM_ENDSESSION if wparam == 0 => release(hwnd),
        _ => {}
    }
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

/// Windows itself is asked, not Tauri: this comes inside a message from another process.
fn hold(hwnd: HWND) {
    let reason = wide(REASON);
    unsafe {
        ShutdownBlockReasonCreate(hwnd, reason.as_ptr());
        if IsWindowVisible(hwnd) == 0 {
            SHOWN.store(true, Ordering::SeqCst);
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
    }
}

fn release(hwnd: HWND) {
    unsafe {
        ShutdownBlockReasonDestroy(hwnd);
        if SHOWN.swap(false, Ordering::SeqCst) {
            ShowWindow(hwnd, SW_HIDE);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ptr::null_mut;
    use windows_sys::Win32::System::Shutdown::ShutdownBlockReasonQuery;
    use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, SendMessageW, WS_EX_TOOLWINDOW, WS_POPUP};

    /// A hidden window of no size, and what it is told as a session ends.
    struct Window(HWND);

    impl Window {
        fn new(busy: fn() -> bool) -> Window {
            let class = wide("STATIC");
            let hwnd = unsafe {
                CreateWindowExW(WS_EX_TOOLWINDOW, class.as_ptr(), null_mut(), WS_POPUP, 0, 0, 0, 0, null_mut(), null_mut(), null_mut(), null_mut())
            };
            assert!(!hwnd.is_null());
            watch(hwnd, busy);
            Window(hwnd)
        }

        fn asked(&self) -> LRESULT {
            unsafe { SendMessageW(self.0, WM_QUERYENDSESSION, 0, 0) }
        }

        fn goes_on(&self) {
            unsafe { SendMessageW(self.0, WM_ENDSESSION, 0, 0) };
        }

        fn visible(&self) -> bool {
            unsafe { IsWindowVisible(self.0) != 0 }
        }

        fn reason(&self) -> Option<String> {
            let mut text = [0u16; 256];
            let mut len = text.len() as u32;
            let there = unsafe { ShutdownBlockReasonQuery(self.0, text.as_mut_ptr(), &mut len) } != 0;
            there.then(|| String::from_utf16_lossy(text.split(|&c| c == 0).next().unwrap()))
        }
    }

    impl Drop for Window {
        fn drop(&mut self) {
            unsafe { DestroyWindow(self.0) };
        }
    }

    /// One test: `SHOWN` is one for the process.
    #[test]
    fn a_hidden_window_with_work_is_shown_with_a_reason_until_the_session_goes_on() {
        let idle = Window::new(|| false);
        assert_eq!((idle.asked(), idle.visible(), idle.reason()), (1, false, None), "nothing to wait for");

        let busy = Window::new(|| true);
        // Asked twice, as when the user cancels only the second time.
        for _ in 0..2 {
            assert_eq!((busy.asked(), busy.visible(), busy.reason().as_deref()), (1, true, Some(REASON)));
        }
        busy.goes_on();
        assert_eq!((busy.visible(), busy.reason()), (false, None));

        // Brought forward by the user meanwhile: it stays.
        busy.asked();
        shown_for_good();
        busy.goes_on();
        assert_eq!((busy.visible(), busy.reason()), (true, None));

        // Seen before it was asked: it stays too.
        busy.asked();
        busy.goes_on();
        assert!(busy.visible());
    }
}
