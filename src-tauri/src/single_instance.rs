//! One AlphaDisk per user session: a named mutex, plus a way to bring the running one to the front.

use std::path::Path;
use windows_sys::core::BOOL;
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, HANDLE, HWND, LPARAM};
use windows_sys::Win32::System::Threading::{CreateMutexW, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};
use windows_sys::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowTextW, GetWindowThreadProcessId, IsIconic, SetForegroundWindow, ShowWindow, SW_RESTORE};

const MUTEX_NAME: &str = "Local\\AlphaDisk.uy";
const WINDOW_TITLE: &str = "AlphaDisk";

/// Keeps the named mutex alive; the instance exists while this handle is open.
pub struct InstanceGuard(HANDLE);

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Becomes the only instance, retrying for up to `wait_ms` while a previous one is still closing (relaunch).
pub fn acquire(wait_ms: u32) -> Option<InstanceGuard> {
    acquire_named(MUTEX_NAME, wait_ms)
}

/// Same as `acquire` with a given mutex name (tests use their own).
///
/// Existence is the signal, not ownership: a mutex is recursive for the thread that owns it, but the
/// kernel object only goes away once every handle is closed, which is what a closing instance does. So
/// every failed attempt closes its own handle right away, or it would keep the old mutex alive itself.
/// An instance running elevated owns a mutex this process may not open (access denied): that also
/// means "another one exists".
fn acquire_named(name: &str, wait_ms: u32) -> Option<InstanceGuard> {
    let name = wide(name);
    let start = std::time::Instant::now();
    loop {
        // SAFETY: `name` is NUL terminated; a handle that is not kept is closed before the next attempt.
        unsafe {
            let handle = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
            if handle.is_null() {
                if GetLastError() != ERROR_ACCESS_DENIED {
                    return None;
                }
            } else if GetLastError() != ERROR_ALREADY_EXISTS {
                return Some(InstanceGuard(handle));
            } else {
                CloseHandle(handle);
            }
        }
        if start.elapsed().as_millis() >= wait_ms as u128 {
            return None;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
}

/// Whether a top-level window titled `title`, of the program `image` (full path), is AlphaDisk's own window:
/// the title alone is not enough (an Explorer window on a folder called «AlphaDisk» has it too), the program
/// must be an `own_exe` as well (any installed version).
fn is_ours(title: &str, image: &str, own_exe: &str) -> bool {
    title == WINDOW_TITLE && Path::new(image).file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(own_exe))
}

/// Full path of the program of process `pid` (also for an elevated one: limited query rights are enough).
fn image_of(pid: u32) -> Option<String> {
    // SAFETY: the handle is closed before returning; `buf` holds `len` units.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len);
        CloseHandle(h);
        (ok != 0).then(|| String::from_utf16_lossy(&buf[..len as usize]))
    }
}

/// The top-level window of another AlphaDisk process.
fn find_window(own_exe: &str) -> Option<HWND> {
    struct Search<'a> {
        own_exe: &'a str,
        me: u32,
        found: HWND,
    }
    unsafe extern "system" fn each(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: `lparam` is the `Search` below, alive for the whole enumeration.
        let s = unsafe { &mut *(lparam as *mut Search) };
        let mut buf = [0u16; 64];
        // SAFETY: `buf` is a valid buffer of its length.
        let n = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
        let title = String::from_utf16_lossy(&buf[..n.max(0) as usize]);
        if title != WINDOW_TITLE {
            return 1;
        }
        let mut pid = 0u32;
        // SAFETY: plain query of a window handle given by the enumeration.
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        if pid == 0 || pid == s.me {
            return 1;
        }
        if image_of(pid).is_some_and(|img| is_ours(&title, &img, s.own_exe)) {
            s.found = hwnd;
            return 0; // found: stop
        }
        1
    }
    let mut s = Search { own_exe, me: std::process::id(), found: std::ptr::null_mut() };
    // SAFETY: the callback only reads windows and writes into `s`, which outlives the call.
    unsafe { EnumWindows(Some(each), &mut s as *mut Search as LPARAM) };
    (!s.found.is_null()).then_some(s.found)
}

/// Brings the window of the running AlphaDisk to the front.
pub fn focus_existing() {
    let own = std::env::current_exe().ok().and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_else(|| "alphadisk.exe".into());
    let Some(hwnd) = find_window(&own) else { return };
    // SAFETY: a window handle found just now (if it closed meanwhile, these calls fail harmlessly).
    unsafe {
        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        }
        SetForegroundWindow(hwnd);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_window_of_alphadisk_itself_is_ours() {
        // An Explorer window on the repo's folder has the same title.
        assert!(!is_ours("AlphaDisk", r"C:\Windows\explorer.exe", "alphadisk.exe"));
        assert!(is_ours("AlphaDisk", r"C:\Users\b\AppData\Local\AlphaDisk\versiones\0.1.0\alphadisk.exe", "alphadisk.exe"));
        assert!(is_ours("AlphaDisk", r"C:\dev\target\debug\ALPHADISK.EXE", "alphadisk.exe"));
        assert!(!is_ours("AlphaDisk - Notas", r"C:\x\alphadisk.exe", "alphadisk.exe"));
        assert!(!is_ours("AlphaDisk", r"C:\x\alphadisk.exe.bak", "alphadisk.exe"));
    }

    #[test]
    fn looking_through_the_desktop_windows_finds_no_stranger() {
        // Walks every top-level window of the session (whatever is open) and only takes a program of that name.
        assert!(find_window("ningun-programa-se-llama-asi.exe").is_none());
    }

    #[test]
    fn second_acquire_fails_while_first_held() {
        let name = format!("Local\\AlphaDisk.test.{}", std::process::id());
        let first = acquire_named(&name, 0);
        assert!(first.is_some());
        assert!(acquire_named(&name, 0).is_none());
        drop(first);
        assert!(acquire_named(&name, 0).is_some());
    }

    /// Holds the mutex on another thread (the guard is not `Send`) until the returned sender is used.
    fn hold(name: &str) -> (std::sync::mpsc::Sender<()>, std::thread::JoinHandle<()>) {
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        let name = name.to_string();
        let t = std::thread::spawn(move || {
            let g = acquire_named(&name, 0).expect("first instance");
            ready_tx.send(()).unwrap();
            let _ = release_rx.recv();
            drop(g);
        });
        ready_rx.recv().unwrap();
        (release_tx, t)
    }

    #[test]
    fn replace_waits_for_the_old_instance_to_close() {
        let name = format!("Local\\AlphaDisk.test.replace.{}", std::process::id());
        let (release, t) = hold(&name);
        let closer = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(300));
            release.send(()).unwrap();
        });
        let start = std::time::Instant::now();
        // Every failed attempt closes its own handle, so the mutex goes away once the old one closes.
        let g = acquire_named(&name, 5000);
        assert!(g.is_some(), "--replace never got the mutex");
        assert!(start.elapsed() >= std::time::Duration::from_millis(250), "it did not wait for the old instance");
        closer.join().unwrap();
        t.join().unwrap();
    }

    #[test]
    fn failed_waits_leave_no_mutex_behind() {
        let name = format!("Local\\AlphaDisk.test.timeout.{}", std::process::id());
        let (release, t) = hold(&name);
        assert!(acquire_named(&name, 150).is_none(), "the first instance still holds it");
        release.send(()).unwrap();
        t.join().unwrap();
        assert!(acquire_named(&name, 0).is_some(), "the timed-out attempts kept the mutex alive");
    }
}
