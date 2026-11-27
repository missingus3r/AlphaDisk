//! The only actions that touch the user's files: opening them, showing them in Explorer and sending them
//! to the Recycle Bin.
//!
//! - Opening and showing never run elevated, even when the app is admin: the desktop's own shell is asked
//!   to do it (`IShellWindows` → the desktop's view → `IShellDispatch2::ShellExecute`, the method Raymond
//!   Chen documents). If that fails there is an error, never a fallback to an elevated `ShellExecute`.
//!   Without admin a plain `ShellExecuteExW` is already unelevated.
//! - The Recycle Bin is `IFileOperation` with exactly `RECYCLE_FLAGS`. Nothing is ever deleted for good
//!   by the app: if something does not fit in the bin, Windows asks first. Protected zones are filtered
//!   before, so they never reach the shell.
use crate::elevation;
use crate::protected::{blocked_reason, normalize, ProtectedEnv};
use serde::Serialize;
use std::ffi::OsStr;
use std::mem::ManuallyDrop;
use std::os::windows::ffi::OsStrExt;
use std::sync::Mutex;
use std::time::SystemTime;
use windows::core::{implement, ComObject, Interface, Ref, BSTR, HRESULT, HSTRING, PCWSTR};
use windows::Win32::Foundation::{ERROR_CANCELLED, HWND};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IDispatch, IServiceProvider, CLSCTX_ALL, CLSCTX_LOCAL_SERVER, COINIT_APARTMENTTHREADED,
    COINIT_DISABLE_OLE1DDE,
};
use windows::Win32::System::Variant::{VariantClear, VARIANT, VT_BSTR, VT_I4};
use windows::Win32::UI::Shell::{
    FileOperation, IFileOperation, IFileOperationProgressSink, IFileOperationProgressSink_Impl, IShellBrowser, IShellDispatch2, IShellFolderViewDual, IShellItem,
    IShellWindows, SHCreateItemFromParsingName, ShellWindows, COPYENGINE_E_USER_CANCELLED, CSIDL_DESKTOP, FILEOPERATION_FLAGS, FOFX_RECYCLEONDELETE,
    FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_WANTNUKEWARNING, SIGDN_FILESYSPATH, SID_STopLevelBrowser, SVGIO_BACKGROUND, SWC_DESKTOP, SWFO_NEEDDISPATCH,
};

/// What a recycle did with each path it got (as the caller passed it).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecycleReport {
    /// In the Recycle Bin.
    pub recycled: Vec<String>,
    /// Still where they were, and why (Windows' own words, or one of the reasons below).
    pub failed: Vec<(String, String)>,
    /// Protected zones (`protected.rs`): never handed to the shell.
    pub blocked: Vec<(String, String)>,
    /// Gone for good: they did not fit in the Recycle Bin and the user said yes when Windows asked.
    pub deleted: Vec<String>,
    /// Gone from their place, but Windows did not say where and the Recycle Bin does not have them.
    pub unconfirmed: Vec<String>,
}

/// `FOF_ALLOWUNDO | FOFX_RECYCLEONDELETE | FOF_NOCONFIRMATION | FOF_WANTNUKEWARNING`: to the Recycle Bin
/// without asking (the app already did), and Windows asks before deleting for good what does not fit.
pub const RECYCLE_FLAGS: u32 = FOF_ALLOWUNDO.0 | FOFX_RECYCLEONDELETE.0 | FOF_NOCONFIRMATION.0 | FOF_WANTNUKEWARNING.0;

// Reasons and errors in Spanish (the interface shows them through `t()`).
pub const GONE: &str = "Ya no existe: se borró o se movió.";
pub const CANCELLED: &str = "Se canceló.";
pub const NOT_RECYCLED: &str = "Windows no lo mandó a la papelera.";
pub const NO_DESKTOP: &str = "El escritorio de Windows no respondió, así que no se abrió nada (la app no abre cosas como administrador).";

/// Runs `f` on a new thread with its own single-threaded COM apartment, which the shell objects want,
/// whatever the caller's thread is.
fn in_sta<T: Send>(f: impl FnOnce() -> T + Send) -> T {
    std::thread::scope(|s| {
        s.spawn(|| {
            // SAFETY: balanced below on this same thread when it succeeded; every COM object `f` makes is
            // dropped when `f` returns.
            let ok = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) }.is_ok();
            let out = f();
            if ok {
                unsafe { CoUninitialize() };
            }
            out
        })
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e))
    })
}

fn wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

/// The path to hand to the shell, which does not take more than 260 characters everywhere: a long one
/// goes by its 8.3 short name when the volume has them and that is short enough.
fn shell_path(norm: &str) -> String {
    use windows_sys::Win32::Storage::FileSystem::GetShortPathNameW;
    if norm.encode_utf16().count() < 260 {
        return norm.to_string();
    }
    let v = wide(&format!(r"\\?\{norm}"));
    let mut buf = vec![0u16; 32768];
    // SAFETY: `v` is NUL-terminated and `buf` has the length given.
    let n = unsafe { GetShortPathNameW(v.as_ptr(), buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if n == 0 || n >= buf.len() {
        return norm.to_string();
    }
    let short = String::from_utf16_lossy(&buf[..n]);
    let short = short.strip_prefix(r"\\?\").unwrap_or(&short).to_string();
    if short.encode_utf16().count() < 260 {
        short
    } else {
        norm.to_string()
    }
}

/// `path` normalized, when it is still on the disk.
fn existing(path: &str) -> Result<String, String> {
    let norm = normalize(path).map_err(str::to_string)?;
    if std::fs::symlink_metadata(&norm).is_err() {
        return Err(GONE.to_string());
    }
    Ok(norm)
}

/// `C:\Windows\explorer.exe` (by its full path: never one found in the current folder).
fn explorer() -> String {
    format!(r"{}\explorer.exe", ProtectedEnv::from_system().windows)
}

/// What the shell is asked to run.
struct Launch<'a> {
    file: &'a str,
    args: &'a str,
    dir: &'a str,
    /// Empty: the default verb (what a double click does).
    verb: &'a str,
    /// `SW_SHOWNORMAL`, or `SW_HIDE` for a helper program (its console never shows).
    show: i32,
}

const SHOW: i32 = windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
const HIDE: i32 = windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;

/// Runs `l` without elevation: through the desktop when this process is elevated, directly otherwise.
fn launch(l: Launch) -> Result<(), String> {
    let elevated = elevation::is_elevated();
    in_sta(|| unsafe {
        if elevated {
            launch_from_desktop(&l)
        } else {
            launch_here(&l)
        }
    })
}

/// Opens `path` with its program (a folder opens in Explorer), never elevated.
pub fn open_unelevated(path: &str) -> Result<(), String> {
    let p = shell_path(&existing(path)?);
    let dir = p.rfind('\\').map(|i| &p[..(i + 1).max(3)]).unwrap_or("").to_string();
    launch(Launch { file: &p, args: "", dir: &dir, verb: "", show: SHOW })
}

/// Shows `path` selected in an Explorer window (`explorer.exe /select,"<path>"`), never elevated.
pub fn reveal_unelevated(path: &str) -> Result<(), String> {
    let p = shell_path(&existing(path)?);
    let args = format!("/select,\"{p}\"");
    launch(Launch { file: &explorer(), args: &args, dir: "", verb: "open", show: SHOW })
}

/// Windows' Recycle Bin folder, never elevated.
pub fn open_recycle_bin() -> Result<(), String> {
    launch(Launch { file: &explorer(), args: "shell:RecycleBinFolder", dir: "", verb: "open", show: SHOW })
}

/// Settings › Apps › Installed apps, never elevated.
pub fn open_apps_settings() -> Result<(), String> {
    launch(Launch { file: "ms-settings:appsfeatures", args: "", dir: "", verb: "open", show: SHOW })
}

/// Runs `program` with the command line `args` in `dir`, hidden and never elevated (app-versions' check, which may
/// build: files built as admin would belong to Administrators). `args` is already quoted (`updates::command_line`).
pub fn run_hidden_unelevated(program: &str, args: &str, dir: &str) -> Result<(), String> {
    launch(Launch { file: program, args, dir, verb: "open", show: HIDE })
}

/// A VARIANT that frees what it holds.
struct Var(VARIANT);

impl Var {
    fn empty() -> Self {
        Var(VARIANT::default())
    }
    fn int(v: i32) -> Self {
        let mut x = VARIANT::default();
        // SAFETY: a VT_I4 variant holds its value in `lVal`.
        unsafe {
            (*x.Anonymous.Anonymous).vt = VT_I4;
            (*x.Anonymous.Anonymous).Anonymous.lVal = v;
        }
        Var(x)
    }
    fn text(s: &str) -> Self {
        let mut x = VARIANT::default();
        // SAFETY: a VT_BSTR variant owns its BSTR, which VariantClear frees.
        unsafe {
            (*x.Anonymous.Anonymous).vt = VT_BSTR;
            (*x.Anonymous.Anonymous).Anonymous.bstrVal = ManuallyDrop::new(BSTR::from(s));
        }
        Var(x)
    }
}

impl Drop for Var {
    fn drop(&mut self) {
        // SAFETY: the variant was built above with a type VariantClear knows.
        unsafe {
            let _ = VariantClear(&mut self.0);
        }
    }
}

/// The desktop's `IShellDispatch2` (the `Shell.Application` of Explorer itself, which runs unelevated)
/// and the window of the desktop.
unsafe fn desktop_dispatch() -> windows::core::Result<(IShellDispatch2, i32)> {
    let windows: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER)?;
    let (loc, root) = (Var::int(CSIDL_DESKTOP as i32), Var::empty());
    let mut hwnd = 0i32;
    let disp = windows.FindWindowSW(&loc.0, &root.0, SWC_DESKTOP, &mut hwnd, SWFO_NEEDDISPATCH)?;
    let browser: IShellBrowser = disp.cast::<IServiceProvider>()?.QueryService(&SID_STopLevelBrowser)?;
    let view = browser.QueryActiveShellView()?;
    let background: IDispatch = view.GetItemObject(SVGIO_BACKGROUND)?;
    let folder: IShellFolderViewDual = background.cast()?;
    Ok((folder.Application()?.cast()?, hwnd))
}

/// The chain an elevated app launches through, without launching anything (tests).
pub fn desktop_shell_reachable() -> Result<(), String> {
    in_sta(|| unsafe { desktop_dispatch().map(|_| ()).map_err(|e| e.message()) })
}

unsafe fn launch_from_desktop(l: &Launch) -> Result<(), String> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, GetWindowThreadProcessId};
    let (shell, hwnd) = desktop_dispatch().map_err(|e| format!("{NO_DESKTOP} ({:#010x})", e.code().0))?;
    // Explorer may bring what it opens to the front (this app has the focus, Explorer does not).
    let mut pid = 0u32;
    if GetWindowThreadProcessId(hwnd as isize as _, &mut pid) != 0 && pid != 0 {
        AllowSetForegroundWindow(pid);
    }
    let show = Var::int(l.show);
    shell.ShellExecute(&BSTR::from(l.file), &Var::text(l.args).0, &Var::text(l.dir).0, &Var::text(l.verb).0, &show.0).map_err(|e| e.message())
}

unsafe fn launch_here(l: &Launch) -> Result<(), String> {
    use windows_sys::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW};
    let (file, args, dir, verb) = (wide(l.file), wide(l.args), wide(l.dir), wide(l.verb));
    let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
    info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    info.fMask = SEE_MASK_NOASYNC;
    info.lpVerb = if l.verb.is_empty() { std::ptr::null() } else { verb.as_ptr() };
    info.lpFile = file.as_ptr();
    info.lpParameters = if l.args.is_empty() { std::ptr::null() } else { args.as_ptr() };
    info.lpDirectory = if l.dir.is_empty() { std::ptr::null() } else { dir.as_ptr() };
    info.nShow = l.show;
    if ShellExecuteExW(&mut info) != 0 {
        return Ok(());
    }
    let err = std::io::Error::last_os_error();
    // The user closed Windows' «open with» question: nothing to report.
    if err.raw_os_error() == Some(ERROR_CANCELLED.0 as i32) {
        return Ok(());
    }
    Err(err.to_string())
}

/// Moves `paths` to the Recycle Bin. Protected ones (and repeated ones) never reach the shell.
pub fn recycle(paths: &[String], env: &ProtectedEnv) -> RecycleReport {
    recycle_owned(paths, env, None)
}

/// `recycle`, with Windows' windows (progress, «delete for good?», file in use) in front of `owner`.
pub fn recycle_owned(paths: &[String], env: &ProtectedEnv, owner: Option<isize>) -> RecycleReport {
    let mut report = RecycleReport::default();
    // (as given, normalized)
    let mut todo: Vec<(String, String)> = Vec::new();
    for p in paths {
        if let Some(reason) = blocked_reason(p, env) {
            report.blocked.push((p.clone(), reason.to_string()));
            continue;
        }
        match normalize(p) {
            Ok(norm) => {
                let up = norm.to_uppercase();
                if !todo.iter().any(|(_, n)| n.to_uppercase() == up) {
                    todo.push((p.clone(), norm));
                }
            }
            Err(reason) => report.failed.push((p.clone(), reason.to_string())),
        }
    }
    if todo.is_empty() {
        return report;
    }
    let outcomes = in_sta(|| unsafe { recycle_items(&todo, owner) });
    for ((given, _), outcome) in todo.into_iter().zip(outcomes) {
        match outcome {
            Outcome::Recycled => report.recycled.push(given),
            Outcome::Deleted => report.deleted.push(given),
            Outcome::Failed(why) => report.failed.push((given, why)),
            Outcome::Unconfirmed => report.unconfirmed.push(given),
        }
    }
    report
}

#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    Recycled,
    Deleted,
    /// Gone from its place, but neither Windows nor the bin says it is in the bin.
    Unconfirmed,
    Failed(String),
}

/// Paths handed to the shell, so a test can tell what was never even tried.
#[cfg(test)]
static ATTEMPTED: Mutex<Vec<String>> = Mutex::new(Vec::new());

#[cfg(test)]
fn attempted() -> Vec<String> {
    ATTEMPTED.lock().unwrap().clone()
}

/// What Windows says about `hr`.
fn hr_reason(hr: HRESULT) -> String {
    if hr == COPYENGINE_E_USER_CANCELLED || hr == ERROR_CANCELLED.to_hresult() {
        return CANCELLED.to_string();
    }
    let m = windows::core::Error::from_hresult(hr).message();
    if m.trim().is_empty() {
        format!("Error {:#010x}", hr.0)
    } else {
        m.trim().to_string()
    }
}

fn exists(norm: &str) -> bool {
    std::fs::symlink_metadata(norm).is_ok()
}

/// The file system path of a shell item.
unsafe fn item_path(item: &IShellItem) -> Option<String> {
    let p = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
    let s = p.to_string().ok();
    CoTaskMemFree(Some(p.0 as *const _));
    s
}

/// Hears from the shell how each item went.
#[implement(IFileOperationProgressSink)]
#[derive(Default)]
struct Sink {
    /// Uppercase path, result, and whether it is now in the Recycle Bin.
    done: Mutex<Vec<(String, HRESULT, bool)>>,
}

impl IFileOperationProgressSink_Impl for Sink_Impl {
    fn PostDeleteItem(&self, _flags: u32, item: Ref<IShellItem>, hr: HRESULT, in_bin: Ref<IShellItem>) -> windows::core::Result<()> {
        // SAFETY: the item is valid during the call.
        if let Some(path) = item.as_ref().and_then(|i| unsafe { item_path(i) }) {
            self.done.lock().unwrap().push((path.to_uppercase(), hr, !in_bin.is_null()));
        }
        Ok(())
    }
    fn StartOperations(&self) -> windows::core::Result<()> {
        Ok(())
    }
    fn FinishOperations(&self, _hr: HRESULT) -> windows::core::Result<()> {
        Ok(())
    }
    fn PreRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }
    fn PostRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR, _: HRESULT, _: Ref<IShellItem>) -> windows::core::Result<()> {
        Ok(())
    }
    fn PreMoveItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }
    fn PostMoveItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR, _: HRESULT, _: Ref<IShellItem>) -> windows::core::Result<()> {
        Ok(())
    }
    fn PreCopyItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }
    fn PostCopyItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR, _: HRESULT, _: Ref<IShellItem>) -> windows::core::Result<()> {
        Ok(())
    }
    fn PreDeleteItem(&self, _: u32, _: Ref<IShellItem>) -> windows::core::Result<()> {
        Ok(())
    }
    fn PreNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }
    fn PostNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR, _: &PCWSTR, _: u32, _: HRESULT, _: Ref<IShellItem>) -> windows::core::Result<()> {
        Ok(())
    }
    fn UpdateProgress(&self, _: u32, _: u32) -> windows::core::Result<()> {
        Ok(())
    }
    fn ResetTimer(&self) -> windows::core::Result<()> {
        Ok(())
    }
    fn PauseTimer(&self) -> windows::core::Result<()> {
        Ok(())
    }
    fn ResumeTimer(&self) -> windows::core::Result<()> {
        Ok(())
    }
}

/// One `IFileOperation` for all of `items` (already checked against the protected zones), on a COM
/// thread. Returns how each one went, in order.
unsafe fn recycle_items(items: &[(String, String)], owner: Option<isize>) -> Vec<Outcome> {
    let fail_all = |e: windows::core::Error| items.iter().map(|_| Outcome::Failed(hr_reason(e.code()))).collect();
    let op: IFileOperation = match CoCreateInstance(&FileOperation, None, CLSCTX_ALL) {
        Ok(op) => op,
        Err(e) => return fail_all(e),
    };
    if let Err(e) = op.SetOperationFlags(FILEOPERATION_FLAGS(RECYCLE_FLAGS)) {
        return fail_all(e);
    }
    if let Some(h) = owner {
        let _ = op.SetOwnerWindow(HWND(h as *mut _));
    }
    // What the bin gets from here on is this operation's (file times can be a little behind).
    let since = SystemTime::now() - std::time::Duration::from_secs(2);
    let sink = ComObject::new(Sink::default());
    let cookie = op.Advise(&sink.to_interface::<IFileOperationProgressSink>()).ok();
    let mut out: Vec<Option<Outcome>> = items.iter().map(|_| None).collect();
    // Index of each queued item and the name the shell got for it.
    let mut queued: Vec<(usize, String)> = Vec::new();
    for (i, (_, norm)) in items.iter().enumerate() {
        #[cfg(test)]
        ATTEMPTED.lock().unwrap().push(norm.clone());
        let name = shell_path(norm);
        let item = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(name.as_str()), None);
        match item.and_then(|it| op.DeleteItem(&it, None)) {
            Ok(()) => queued.push((i, name)),
            Err(e) => out[i] = Some(Outcome::Failed(if exists(norm) { hr_reason(e.code()) } else { GONE.to_string() })),
        }
    }
    let run = if queued.is_empty() { Ok(()) } else { op.PerformOperations() };
    let aborted = op.GetAnyOperationsAborted().map(|b| b.as_bool()).unwrap_or(false);
    if let Some(c) = cookie {
        let _ = op.Unadvise(c);
    }
    let done = sink.done.lock().unwrap().clone();
    for (i, name) in queued {
        let norm = &items[i].1;
        let (a, b) = (name.to_uppercase(), norm.to_uppercase());
        let heard = done.iter().find(|(p, _, _)| *p == a || *p == b).map(|&(_, hr, in_bin)| (hr, in_bin));
        out[i] = Some(settle(heard, !exists(norm), || in_recycle_bin(norm, since), aborted, &run));
    }
    out.into_iter().map(|o| o.unwrap_or_else(|| Outcome::Failed(NOT_RECYCLED.to_string()))).collect()
}

/// How one item ended: what the shell said about it (`heard`: its result and whether it is in the bin now),
/// whether it is gone from its place, and, only for a gone item nothing was heard about, whether the Recycle
/// Bin has it (`in_bin`). A gone item the bin does not have is `Unconfirmed`, never assumed recycled: Windows
/// may have deleted it for good after asking.
fn settle(heard: Option<(HRESULT, bool)>, gone: bool, in_bin: impl FnOnce() -> bool, aborted: bool, run: &windows::core::Result<()>) -> Outcome {
    match heard {
        Some((hr, true)) if hr.is_ok() => Outcome::Recycled,
        Some((hr, false)) if hr.is_ok() && gone => Outcome::Deleted,
        Some((hr, _)) if hr.is_err() => Outcome::Failed(hr_reason(hr)),
        _ if gone => {
            if in_bin() {
                Outcome::Recycled
            } else {
                Outcome::Unconfirmed
            }
        }
        _ if aborted => Outcome::Failed(CANCELLED.to_string()),
        _ => Outcome::Failed(run.as_ref().err().map_or_else(|| NOT_RECYCLED.to_string(), |e| hr_reason(e.code()))),
    }
}

/// The original path a `$I…` file of the Recycle Bin keeps: version 1 (Vista to 8.1) in a fixed field of 260
/// units, version 2 (Windows 10 on) after its length. `None` for anything else.
pub(crate) fn dollar_i_path(b: &[u8]) -> Option<String> {
    let version = u64::from_le_bytes(b.get(0..8)?.try_into().ok()?);
    let units = match version {
        1 => b.get(24..24 + 520)?,
        2 => {
            let n = u32::from_le_bytes(b.get(24..28)?.try_into().ok()?) as usize;
            b.get(28..28usize.checked_add(n.checked_mul(2)?)?)?
        }
        _ => return None,
    };
    let path: Vec<u16> = units.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
    (!path.is_empty()).then(|| String::from_utf16_lossy(&path))
}

/// Whether `path` went to the Recycle Bin of its drive since `since`: a `$I…` file written since then keeps it
/// as its original path. Only the bin folders this user can read are looked at (their own).
fn in_recycle_bin(path: &str, since: SystemTime) -> bool {
    let Some(drive) = path.get(..2) else { return false };
    let Ok(folders) = std::fs::read_dir(format!("{drive}\\$Recycle.Bin")) else { return false };
    let want = path.to_uppercase();
    for folder in folders.flatten() {
        let Ok(files) = std::fs::read_dir(folder.path()) else { continue };
        for f in files.flatten() {
            if !f.file_name().to_string_lossy().starts_with("$I") || f.metadata().and_then(|m| m.modified()).map_or(true, |m| m < since) {
                continue;
            }
            if std::fs::read(f.path()).ok().and_then(|b| dollar_i_path(&b)).is_some_and(|p| p.to_uppercase() == want) {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};


    fn env() -> ProtectedEnv {
        ProtectedEnv::from_system()
    }

    #[test]
    fn recycle_flags_are_exactly_the_safe_ones() {
        // FOF_ALLOWUNDO | FOFX_RECYCLEONDELETE | FOF_NOCONFIRMATION | FOF_WANTNUKEWARNING, nothing else.
        assert_eq!(RECYCLE_FLAGS, 0x40 | 0x8_0000 | 0x10 | 0x4000);
    }

    /// The SID of this user, whose Recycle Bin folder is `C:\$Recycle.Bin\<SID>`.
    fn user_sid() -> String {
        let out = std::process::Command::new("whoami").args(["/user", "/fo", "csv", "/nh"]).output().unwrap();
        let line = String::from_utf8_lossy(&out.stdout).to_string();
        let sid = line.trim().rsplit(',').next().unwrap().trim_matches('"').to_string();
        assert!(sid.starts_with("S-1-"), "{line}");
        sid
    }

    /// Original paths stored in the `$I…` files of this user's bin written since `since`.
    fn bin_entries_since(since: SystemTime) -> Vec<String> {
        let dir = PathBuf::from(format!(r"C:\$Recycle.Bin\{}", user_sid()));
        let mut out = Vec::new();
        for e in std::fs::read_dir(&dir).unwrap().flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            let Ok(meta) = e.metadata() else { continue };
            if !name.starts_with("$I") || meta.modified().map_or(true, |m| m < since) {
                continue;
            }
            let b = std::fs::read(e.path()).unwrap();
            // Version 2: header, size, time, length in UTF-16 units (with the NUL) and the path.
            if b.len() < 28 || b[0] != 2 {
                continue;
            }
            let n = u32::from_le_bytes(b[24..28].try_into().unwrap()) as usize;
            let units: Vec<u16> = b[28..].chunks_exact(2).take(n).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            out.push(String::from_utf16_lossy(&units).trim_end_matches('\0').to_string());
        }
        out
    }

    #[test]
    fn recycle_long_unicode_path() {
        let since = SystemTime::now() - std::time::Duration::from_secs(2);
        let root = tempfile::Builder::new().prefix("alphadisk-recycle-").tempdir().unwrap();
        let mut dir = root.path().to_path_buf();
        for i in 0..3 {
            dir.push(format!("carpeta {i} con un nombre bastante largo para pasar de doscientos sesenta caracteres ñandú😀"));
        }
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("año-ñandú😀.txt");
        std::fs::write(&file, "hola").unwrap();
        let path = file.to_str().unwrap().to_string();
        assert!(path.encode_utf16().count() > 260, "{}", path.len());

        let report = recycle(std::slice::from_ref(&path), &env());
        assert_eq!(report.recycled, vec![path.clone()], "{report:?}");
        assert!(report.failed.is_empty() && report.blocked.is_empty() && report.deleted.is_empty(), "{report:?}");
        assert!(!Path::new(&path).exists());
        let entries = bin_entries_since(since);
        assert!(entries.iter().any(|p| p.ends_with("año-ñandú😀.txt")), "{entries:?}");
    }

    #[test]
    fn recycle_blocks_protected_without_touching() {
        let win_ini = r"C:\Windows\win.ini".to_string();
        assert!(Path::new(&win_ini).exists());
        let report = recycle(std::slice::from_ref(&win_ini), &env());
        assert_eq!(report.blocked, vec![(win_ini.clone(), crate::protected::WINDOWS.to_string())]);
        assert!(report.recycled.is_empty() && report.failed.is_empty() && report.deleted.is_empty());
        assert!(Path::new(&win_ini).exists());
        // Never handed to the shell, not even to parse it.
        assert!(!attempted().iter().any(|p| p.eq_ignore_ascii_case(&win_ini)));
    }

    #[test]
    fn what_happened_to_each_item() {
        let ok = HRESULT(0);
        let bad = HRESULT(0x80070020u32 as i32); // in use
        let fine: windows::core::Result<()> = Ok(());
        let settle_ = |heard, gone, in_bin: bool, aborted| settle(heard, gone, || in_bin, aborted, &fine);
        assert_eq!(settle_(Some((ok, true)), true, false, false), Outcome::Recycled);
        assert_eq!(settle_(Some((ok, false)), true, false, false), Outcome::Deleted, "gone, not to the bin: Windows asked and the user said yes");
        assert!(matches!(settle_(Some((bad, false)), false, false, false), Outcome::Failed(_)));
        // Nothing heard about it and it is gone: the bin says whether it is there.
        assert_eq!(settle_(None, true, true, false), Outcome::Recycled);
        assert_eq!(settle_(None, true, false, false), Outcome::Unconfirmed);
        assert_eq!(settle_(None, false, false, true), Outcome::Failed(CANCELLED.to_string()));
        assert_eq!(settle_(None, false, false, false), Outcome::Failed(NOT_RECYCLED.to_string()));
    }

    /// A `$I` file of the Recycle Bin, version 2, for `path`.
    fn dollar_i(path: &str) -> Vec<u8> {
        let units: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
        let mut b = Vec::new();
        b.extend_from_slice(&2u64.to_le_bytes());
        b.extend_from_slice(&1234u64.to_le_bytes());
        b.extend_from_slice(&0u64.to_le_bytes());
        b.extend_from_slice(&(units.len() as u32).to_le_bytes());
        for u in units {
            b.extend_from_slice(&u.to_le_bytes());
        }
        b
    }

    #[test]
    fn the_bin_remembers_where_things_came_from() {
        assert_eq!(dollar_i_path(&dollar_i(r"C:\Users\b\año ñandú😀.txt")).as_deref(), Some(r"C:\Users\b\año ñandú😀.txt"));
        // Version 1: the path in a fixed field of 260 units after the same three numbers.
        let mut v1 = Vec::new();
        v1.extend_from_slice(&1u64.to_le_bytes());
        v1.extend_from_slice(&[0u8; 16]);
        let mut units: Vec<u16> = r"C:\viejo.txt".encode_utf16().collect();
        units.resize(260, 0);
        for u in units {
            v1.extend_from_slice(&u.to_le_bytes());
        }
        assert_eq!(dollar_i_path(&v1).as_deref(), Some(r"C:\viejo.txt"));
        let good = dollar_i(r"C:\a.txt");
        for cut in 0..good.len() - 2 {
            assert!(dollar_i_path(&good[..cut]).is_none(), "{cut}");
        }
        assert!(dollar_i_path(&[9u8; 40]).is_none());
    }

    #[test]
    fn a_name_ending_in_a_dot_is_never_sent_as_another_name() {
        let root = tempfile::Builder::new().prefix("alphadisk-dot-").tempdir().unwrap();
        let other = root.path().join("a");
        std::fs::write(&other, "x").unwrap();
        // `…\a.` would reach Windows as `…\a`, the other file.
        let given = format!("{}.", other.to_str().unwrap());
        let report = recycle(std::slice::from_ref(&given), &env());
        assert_eq!(report.blocked, vec![(given.clone(), crate::protected::BAD_NAME.to_string())], "{report:?}");
        assert!(report.recycled.is_empty() && report.deleted.is_empty(), "{report:?}");
        assert!(other.exists());
        assert!(!attempted().iter().any(|p| p.eq_ignore_ascii_case(other.to_str().unwrap())));
    }

    #[test]
    fn recycle_reports_missing_and_keeps_going() {
        let root = tempfile::Builder::new().prefix("alphadisk-recycle-").tempdir().unwrap();
        let keep = root.path().join("ok.txt");
        std::fs::write(&keep, "x").unwrap();
        let folder = root.path().join("carpeta");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("adentro.txt"), "y").unwrap();
        let missing = root.path().join("no-existe.txt").to_str().unwrap().to_string();
        let ok = keep.to_str().unwrap().to_string();
        let dir = folder.to_str().unwrap().to_string();
        // A repeated path goes once; a protected one never; a missing one fails alone.
        let paths = vec![missing.clone(), r"C:\pagefile.sys".to_string(), ok.clone(), ok.to_uppercase(), dir.clone()];
        let report = recycle(&paths, &env());
        assert_eq!(report.recycled, vec![ok.clone(), dir.clone()], "{report:?}");
        assert_eq!(report.failed, vec![(missing, GONE.to_string())], "{report:?}");
        assert_eq!(report.blocked, vec![(r"C:\pagefile.sys".to_string(), crate::protected::SYSTEM_FILE.to_string())]);
        assert!(!keep.exists() && !folder.exists());
    }

    #[test]
    fn desktop_shell_is_reachable() {
        // The chain an elevated app uses to launch through Explorer, without launching anything.
        desktop_shell_reachable().unwrap();
    }

    #[test]
    fn open_and_reveal_refuse_missing_paths() {
        let root = tempfile::Builder::new().prefix("alphadisk-open-").tempdir().unwrap();
        let missing = root.path().join("no-existe.txt");
        let p = missing.to_str().unwrap();
        assert!(open_unelevated(p).is_err());
        assert!(reveal_unelevated(p).is_err());
    }
}
