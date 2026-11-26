//! Running as admin: whether this process is elevated, relaunching it elevated (Windows shows its UAC
//! prompt) and the arguments that carry what the elevated copy cannot inherit. An elevated process
//! started through the shell gets a fresh environment, so everything it needs goes on its command line.
//!
//! Linux has no fast mode to elevate for (every volume is walked as the user): `is_elevated` only says whether
//! it runs as root, and the app never relaunches itself there.
#[cfg(windows)]
use std::ffi::OsStr;
#[cfg(windows)]
use std::os::windows::ffi::OsStrExt;
#[cfg(windows)]
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_CANCELLED, HANDLE};
#[cfg(windows)]
use windows_sys::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
#[cfg(windows)]
use windows_sys::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE};
#[cfg(windows)]
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
#[cfg(windows)]
use windows_sys::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW};
#[cfg(windows)]
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

/// Skips the relaunch (development and tests).
pub const NO_ELEVATE_ENV: &str = "ALPHADISK_NO_ELEVATE";
pub const NO_ELEVATE_ARG: &str = "--no-elevate";
/// The new instance waits for the old one to close instead of handing over to it.
pub const REPLACE_ARG: &str = "--replace";
/// Benchmark log, also given by the environment (which an elevated copy does not get).
pub const BENCH_ARG: &str = "--bench";
pub const BENCH_ENV: &str = "ALPHADISK_BENCH";

/// How a relaunch went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Relaunch {
    /// The elevated copy is starting: this one should leave.
    Started,
    /// The user said no to the prompt.
    Cancelled,
    Failed(String),
}

/// True when this process runs as root.
#[cfg(not(windows))]
pub fn is_elevated() -> bool {
    // SAFETY: plain query without arguments.
    unsafe { libc::geteuid() == 0 }
}

/// Linux never relaunches itself: there is nothing an elevated copy would read faster.
#[cfg(not(windows))]
pub fn relaunch_elevated(_args: &[String]) -> Relaunch {
    Relaunch::Failed("En Linux la app no se abre como administrador.".into())
}

/// True when this process runs with an elevated token (`TokenElevation`).
#[cfg(windows)]
pub fn is_elevated() -> bool {
    // SAFETY: the token handle is closed before returning and `e` is a valid out buffer of its size.
    unsafe {
        let mut token: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return false;
        }
        let mut e = TOKEN_ELEVATION { TokenIsElevated: 0 };
        let mut len = 0u32;
        let ok = GetTokenInformation(token, TokenElevation, &mut e as *mut _ as *mut _, std::mem::size_of::<TOKEN_ELEVATION>() as u32, &mut len);
        CloseHandle(token);
        ok != 0 && e.TokenIsElevated != 0
    }
}

/// `--no-elevate` among the arguments, or `ALPHADISK_NO_ELEVATE` set to anything but empty or `0`.
pub fn no_elevate(args: &[String], env: Option<&str>) -> bool {
    args.iter().any(|a| a == NO_ELEVATE_ARG) || env.is_some_and(|v| !v.is_empty() && v != "0")
}

/// `no_elevate` with this process's environment.
pub fn skip_elevation(args: &[String]) -> bool {
    no_elevate(args, std::env::var(NO_ELEVATE_ENV).ok().as_deref())
}

/// Value of `name N` or `name=N` (the first one).
pub fn arg_value(args: &[String], name: &str) -> Option<String> {
    let eq = format!("{name}=");
    args.iter().enumerate().find_map(|(i, a)| match a.strip_prefix(&eq) {
        Some(v) => Some(v.to_string()),
        None if a == name => args.get(i + 1).cloned(),
        None => None,
    })
}

/// Arguments for the elevated copy: this process's own (`--cdp-port`, `--bench`, …), the benchmark log
/// of the environment as `--bench`, and `--replace` so it waits for this instance to close.
pub fn relaunch_args(args: &[String], env_bench: Option<String>) -> Vec<String> {
    let mut out = args.to_vec();
    if arg_value(args, BENCH_ARG).is_none() {
        if let Some(b) = env_bench.filter(|b| !b.is_empty()) {
            out.push(BENCH_ARG.to_string());
            out.push(b);
        }
    }
    if !args.iter().any(|a| a == REPLACE_ARG) {
        out.push(REPLACE_ARG.to_string());
    }
    out
}

/// One argument as `CommandLineToArgvW` (and Rust's `std::env::args`) reads it back.
pub fn quote_arg(a: &str) -> String {
    if !a.is_empty() && !a.contains([' ', '\t', '\n', '\x0b', '"']) {
        return a.to_string();
    }
    let mut out = String::from('"');
    let mut slashes = 0usize;
    for c in a.chars() {
        match c {
            '\\' => slashes += 1,
            '"' => {
                // Backslashes before a quote are doubled, and the quote itself escaped.
                out.extend(std::iter::repeat_n('\\', slashes * 2 + 1));
                out.push('"');
                slashes = 0;
            }
            _ => {
                out.extend(std::iter::repeat_n('\\', slashes));
                out.push(c);
                slashes = 0;
            }
        }
    }
    // Trailing backslashes are doubled so the closing quote stays a quote.
    out.extend(std::iter::repeat_n('\\', slashes * 2));
    out.push('"');
    out
}

pub fn join_args(args: &[String]) -> String {
    args.iter().map(|a| quote_arg(a)).collect::<Vec<_>>().join(" ")
}

#[cfg(windows)]
fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

/// Starts this same executable elevated (`ShellExecuteExW` with the verb `runas`) with `args`, from the
/// current folder. Blocks while Windows shows its prompt; `ERROR_CANCELLED` (1223) means the user said no.
#[cfg(windows)]
pub fn relaunch_elevated(args: &[String]) -> Relaunch {
    let exe = match std::env::current_exe() {
        Ok(p) => p,
        Err(e) => return Relaunch::Failed(e.to_string()),
    };
    let file = wide(exe.as_os_str());
    let params = wide(OsStr::new(&join_args(args)));
    let verb = wide(OsStr::new("runas"));
    let dir = std::env::current_dir().ok().map(|d| wide(d.as_os_str()));
    // The shell may hand the launch to COM objects: give this thread an apartment while it runs.
    // SAFETY: balanced below when it succeeded (S_OK or S_FALSE); a thread in another mode is left as is.
    let com = unsafe { CoInitializeEx(std::ptr::null(), (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32) };
    // SAFETY: zeroed is a valid SHELLEXECUTEINFOW, and every string outlives the call.
    let (ok, err) = unsafe {
        let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOASYNC;
        info.lpVerb = verb.as_ptr();
        info.lpFile = file.as_ptr();
        info.lpParameters = params.as_ptr();
        info.lpDirectory = dir.as_ref().map_or(std::ptr::null(), |d| d.as_ptr());
        info.nShow = SW_SHOWNORMAL;
        let ok = ShellExecuteExW(&mut info) != 0;
        (ok, if ok { 0 } else { GetLastError() })
    };
    if com >= 0 {
        // SAFETY: matches the successful CoInitializeEx above on this thread.
        unsafe { CoUninitialize() };
    }
    match (ok, err) {
        (true, _) => Relaunch::Started,
        (false, ERROR_CANCELLED) => Relaunch::Cancelled,
        (false, e) => Relaunch::Failed(std::io::Error::from_raw_os_error(e as i32).to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn is_elevated_false_in_tests() {
        // Claude Code (and `cargo test` in general here) runs without admin.
        assert!(!is_elevated());
    }

    #[test]
    fn no_elevate_by_flag_or_env() {
        assert!(no_elevate(&s(&["--no-elevate"]), None));
        assert!(no_elevate(&[], Some("1")));
        assert!(!no_elevate(&[], Some("")));
        assert!(!no_elevate(&[], Some("0")));
        assert!(!no_elevate(&s(&["--cdp-port", "9333"]), None));
    }

    #[test]
    fn arg_value_reads_both_forms() {
        let a = s(&["--cdp-port", "9333", "--bench=C:\\b.jsonl"]);
        assert_eq!(arg_value(&a, "--cdp-port").as_deref(), Some("9333"));
        assert_eq!(arg_value(&a, "--bench").as_deref(), Some("C:\\b.jsonl"));
        assert_eq!(arg_value(&a, "--replace"), None);
        assert_eq!(arg_value(&s(&["--bench"]), "--bench"), None, "a flag without its value");
    }

    #[test]
    fn relaunch_args_forward_state_and_replace() {
        let a = s(&["--cdp-port", "9333"]);
        assert_eq!(relaunch_args(&a, None), s(&["--cdp-port", "9333", "--replace"]));
        // The environment does not reach the elevated copy: its benchmark log becomes an argument.
        assert_eq!(relaunch_args(&a, Some("C:\\t\\b.jsonl".into())), s(&["--cdp-port", "9333", "--bench", "C:\\t\\b.jsonl", "--replace"]));
        // An explicit --bench wins, and --replace is never doubled.
        let b = s(&["--bench", "x.jsonl", "--replace"]);
        assert_eq!(relaunch_args(&b, Some("y.jsonl".into())), b);
        assert_eq!(relaunch_args(&[], Some(String::new())), s(&["--replace"]));
    }

    #[test]
    fn quote_arg_follows_windows_rules() {
        assert_eq!(quote_arg("--cdp-port"), "--cdp-port");
        assert_eq!(quote_arg("C:\\dir\\x.jsonl"), "C:\\dir\\x.jsonl");
        assert_eq!(quote_arg(""), "\"\"");
        assert_eq!(quote_arg("C:\\my dir\\b.jsonl"), "\"C:\\my dir\\b.jsonl\"");
        assert_eq!(quote_arg("C:\\my dir\\"), "\"C:\\my dir\\\\\"");
        assert_eq!(quote_arg("a\"b"), "\"a\\\"b\"");
        assert_eq!(quote_arg("a\\\"b"), "\"a\\\\\\\"b\"");
        assert_eq!(quote_arg("año ñandú"), "\"año ñandú\"");
        assert_eq!(join_args(&s(&["--bench", "C:\\a b\\x", "--replace"])), "--bench \"C:\\a b\\x\" --replace");
    }
}
