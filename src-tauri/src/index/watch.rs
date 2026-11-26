//! Live changes of a walked volume: one recursive `ReadDirectoryChangesW` on the root, read on a thread of its
//! own. Unlike a generic watcher it says when changes were lost: Windows returns no bytes when its buffer
//! overflowed (a burst like `npm install`) and `ERROR_NOTIFY_ENUM_DIR` when there were too many changes, and
//! any other error ends the watch. The engine then walks the volume again (spec 5.3).
use std::ffi::OsString;
use std::io;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_INVALID_PARAMETER, ERROR_NOTIFY_ENUM_DIR, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, ReadDirectoryChangesW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OVERLAPPED, FILE_LIST_DIRECTORY, FILE_NOTIFY_CHANGE_ATTRIBUTES,
    FILE_NOTIFY_CHANGE_CREATION, FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE,
    FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows_sys::Win32::System::Threading::{CreateEventW, ResetEvent, SetEvent, WaitForMultipleObjects, INFINITE};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};

/// Room for the changes between two reads (Windows keeps them meanwhile). Volumes that refuse it (network-like
/// file systems take at most 64 KiB) get the small one.
const BIG_BUFFER: usize = 1 << 20;
const SMALL_BUFFER: usize = 64 << 10;
const FILTER: u32 = FILE_NOTIFY_CHANGE_FILE_NAME
    | FILE_NOTIFY_CHANGE_DIR_NAME
    | FILE_NOTIFY_CHANGE_ATTRIBUTES
    | FILE_NOTIFY_CHANGE_SIZE
    | FILE_NOTIFY_CHANGE_LAST_WRITE
    | FILE_NOTIFY_CHANGE_CREATION;

/// What the watcher reports.
#[derive(Debug, PartialEq, Eq)]
pub enum WalkEvent {
    /// Paths that changed: created, written, deleted, renamed (the old and the new name).
    Changed(Vec<PathBuf>),
    /// Changes were lost: the index can be behind the disk until the volume is walked again.
    Lost,
}

/// What one completed read means.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ReadOutcome {
    Changed(Vec<PathBuf>),
    /// Changes were lost, but the watch goes on.
    Lost,
    /// Windows ended the watch (the folder is gone, the volume went away…): changes are lost from here.
    Ended,
}

/// A completed read: `err` is its error code (0 for success) and `bytes` how much of `buf` Windows filled.
pub(crate) fn outcome(err: u32, bytes: u32, buf: &[u8], root: &Path) -> ReadOutcome {
    match err {
        // No bytes: the changes did not fit in the buffer and Windows dropped them.
        0 if bytes == 0 => ReadOutcome::Lost,
        0 => ReadOutcome::Changed(parse_notify(&buf[..(bytes as usize).min(buf.len())], root)),
        ERROR_NOTIFY_ENUM_DIR => ReadOutcome::Lost,
        _ => ReadOutcome::Ended,
    }
}

fn le_u32(buf: &[u8], at: usize) -> Option<u32> {
    let b = buf.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// The paths of the `FILE_NOTIFY_INFORMATION` records in `buf`, below `root`. A malformed record ends the list.
pub(crate) fn parse_notify(buf: &[u8], root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut at = 0usize;
    loop {
        let (Some(next), Some(len)) = (le_u32(buf, at), le_u32(buf, at + 8)) else { break };
        let Some(name) = (at + 12).checked_add(len as usize).and_then(|end| buf.get(at + 12..end)) else { break };
        let wide: Vec<u16> = name.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        out.push(root.join(OsString::from_wide(&wide)));
        // Records are 4-byte aligned and go forward; anything else is garbage.
        if next == 0 || next < 12 || next % 4 != 0 {
            break;
        }
        at += next as usize;
    }
    out
}

/// A handle that is closed when dropped.
struct Owned(HANDLE);
// SAFETY: kernel handles can be used and closed from any thread.
unsafe impl Send for Owned {}
impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: the handle is owned and closed once.
        unsafe { CloseHandle(self.0) };
    }
}

fn event() -> io::Result<Owned> {
    // SAFETY: plain manual-reset event, not signaled.
    let h = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
    if h.is_null() {
        Err(io::Error::last_os_error())
    } else {
        Ok(Owned(h))
    }
}

/// One watch: the root folder, the read in flight and its buffer (both stay at the same address while a read
/// is pending, so they are on the heap).
struct Watch {
    root: PathBuf,
    dir: Owned,
    done: Owned,
    ov: Box<OVERLAPPED>,
    buf: Vec<u32>,
    /// A read is in flight: Windows may still write to `buf`.
    pending: bool,
}

// SAFETY: the OVERLAPPED only holds the watch's own event handle; the watch moves to its thread once and stays there.
unsafe impl Send for Watch {}

impl Drop for Watch {
    fn drop(&mut self) {
        if self.pending {
            self.cancel();
        }
    }
}

impl Watch {
    /// Starts the next read. Windows keeps the changes from the first read on, also between two reads.
    fn arm(&mut self) -> Result<(), u32> {
        // SAFETY: `dir` is an open folder handle with overlapped I/O; `ov` and `buf` outlive the read (it is
        // completed or cancelled before they are dropped or reused).
        unsafe {
            ResetEvent(self.done.0);
            *self.ov = std::mem::zeroed();
            self.ov.hEvent = self.done.0;
            let ok = ReadDirectoryChangesW(self.dir.0, self.buf.as_mut_ptr().cast(), (self.buf.len() * 4) as u32, 1, FILTER, std::ptr::null_mut(), &mut *self.ov, None);
            if ok == 0 {
                Err(GetLastError())
            } else {
                self.pending = true;
                Ok(())
            }
        }
    }

    /// Cancels the read in flight and waits until Windows lets go of the buffer.
    fn cancel(&mut self) {
        let mut n = 0u32;
        // SAFETY: the read was started on `dir` with `ov`; waiting for it makes the buffer free again.
        unsafe {
            CancelIoEx(self.dir.0, &*self.ov);
            GetOverlappedResult(self.dir.0, &*self.ov, &mut n, 1);
        }
        self.pending = false;
    }

    fn bytes(&self) -> &[u8] {
        // SAFETY: a `u32` buffer seen as bytes (same memory, alignment 4 >= 1).
        unsafe { std::slice::from_raw_parts(self.buf.as_ptr().cast(), self.buf.len() * 4) }
    }

    /// Reads until `stop` is signaled or Windows ends the watch.
    fn run(mut self, stop: HANDLE, on_event: impl Fn(WalkEvent)) {
        loop {
            let both = [self.done.0, stop];
            // SAFETY: two valid event handles.
            let woke = unsafe { WaitForMultipleObjects(2, both.as_ptr(), 0, INFINITE) };
            if woke != WAIT_OBJECT_0 {
                return; // stopped (dropping the watch cancels the read)
            }
            self.pending = false;
            let mut bytes = 0u32;
            // SAFETY: the read completed (its event is signaled).
            let err = unsafe {
                if GetOverlappedResult(self.dir.0, &*self.ov, &mut bytes, 0) != 0 {
                    0
                } else {
                    GetLastError()
                }
            };
            // Copied out before the buffer is handed back to Windows.
            let got = outcome(err, bytes, self.bytes(), &self.root);
            if got == ReadOutcome::Ended {
                on_event(WalkEvent::Lost);
                return;
            }
            let armed = self.arm();
            match got {
                ReadOutcome::Changed(paths) if !paths.is_empty() => on_event(WalkEvent::Changed(paths)),
                ReadOutcome::Changed(_) => {}
                _ => on_event(WalkEvent::Lost),
            }
            if armed.is_err() {
                on_event(WalkEvent::Lost);
                return;
            }
        }
    }
}

/// Watches the folder tree of a root until dropped.
pub struct FolderWatcher {
    stop: Owned,
    thread: Option<JoinHandle<()>>,
}

impl Drop for FolderWatcher {
    fn drop(&mut self) {
        // SAFETY: the event lives until after the thread is joined.
        unsafe { SetEvent(self.stop.0) };
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Watches `root` and everything under it. The first read is started before this returns, so whatever
/// changes after it is reported (or reported lost), even while the caller is still walking the folders.
pub fn watch_walk(root: PathBuf, on_event: impl Fn(WalkEvent) + Send + 'static) -> io::Result<FolderWatcher> {
    let wide: Vec<u16> = root.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    // SAFETY: a NUL-terminated path; a folder needs FILE_FLAG_BACKUP_SEMANTICS.
    let dir = unsafe {
        CreateFileW(
            wide.as_ptr(),
            FILE_LIST_DIRECTORY,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
            std::ptr::null_mut(),
        )
    };
    if dir == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    let dir = Owned(dir);
    // SAFETY: a zeroed OVERLAPPED is valid before its first use.
    let ov = Box::new(unsafe { std::mem::zeroed::<OVERLAPPED>() });
    let stop = event()?;
    let mut w = Watch { root, dir, done: event()?, ov, buf: vec![0u32; BIG_BUFFER / 4], pending: false };
    match w.arm() {
        Ok(()) => {}
        Err(ERROR_INVALID_PARAMETER) => {
            w.buf = vec![0u32; SMALL_BUFFER / 4];
            w.arm().map_err(|e| io::Error::from_raw_os_error(e as i32))?;
        }
        Err(e) => return Err(io::Error::from_raw_os_error(e as i32)),
    }
    let stop_h = stop.0 as usize;
    let thread = std::thread::Builder::new().name("alphadisk-watch".into()).spawn(move || w.run(stop_h as HANDLE, on_event))?;
    Ok(FolderWatcher { stop, thread: Some(thread) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_NOTIFY_ENUM_DIR};

    /// A `FILE_NOTIFY_INFORMATION` record for `name`, `last` when no record follows.
    fn record(action: u32, name: &str, last: bool) -> Vec<u8> {
        let wide: Vec<u16> = name.encode_utf16().collect();
        let len = 12 + wide.len() * 2;
        let padded = len.div_ceil(4) * 4;
        let mut out = Vec::with_capacity(padded);
        out.extend_from_slice(&(if last { 0 } else { padded as u32 }).to_le_bytes());
        out.extend_from_slice(&action.to_le_bytes());
        out.extend_from_slice(&((wide.len() * 2) as u32).to_le_bytes());
        for w in wide {
            out.extend_from_slice(&w.to_le_bytes());
        }
        out.resize(padded, 0);
        out
    }

    #[test]
    fn a_read_with_no_bytes_lost_changes() {
        // The buffer overflowed: Windows says nothing about what changed.
        assert_eq!(outcome(0, 0, &[0; 64], Path::new("C:\\")), ReadOutcome::Lost);
        assert_eq!(outcome(ERROR_NOTIFY_ENUM_DIR, 0, &[], Path::new("C:\\")), ReadOutcome::Lost);
        assert_eq!(outcome(ERROR_ACCESS_DENIED, 0, &[], Path::new("C:\\")), ReadOutcome::Ended);
    }

    #[test]
    fn records_become_paths_below_the_root() {
        let mut buf = record(1, "nuevo.txt", false);
        buf.extend(record(4, "carpeta\\viejo nombre.txt", false));
        buf.extend(record(5, "carpeta\\año ñandú😀.txt", true));
        let n = buf.len() as u32;
        buf.extend([0xAB; 32]); // what is past `bytes` is not read
        let root = Path::new("C:\\raiz");
        let want: Vec<PathBuf> = ["nuevo.txt", "carpeta\\viejo nombre.txt", "carpeta\\año ñandú😀.txt"].iter().map(|p| root.join(p)).collect();
        assert_eq!(outcome(0, n, &buf, root), ReadOutcome::Changed(want.clone()));
        assert_eq!(parse_notify(&buf[..n as usize], root), want);
    }

    #[test]
    fn malformed_records_never_panic() {
        let root = Path::new("C:\\");
        let good = record(1, "a.txt", true);
        for cut in 0..good.len() {
            let _ = parse_notify(&good[..cut], root);
        }
        // A name longer than the buffer, an offset past the end, an offset that loops.
        let mut bad = record(1, "a.txt", true);
        bad[8..12].copy_from_slice(&4000u32.to_le_bytes());
        assert!(parse_notify(&bad, root).is_empty());
        let mut far = record(1, "a.txt", false);
        far[0..4].copy_from_slice(&4000u32.to_le_bytes());
        assert_eq!(parse_notify(&far, root), [root.join("a.txt")]);
        let mut odd = record(1, "a.txt", false);
        odd[0..4].copy_from_slice(&2u32.to_le_bytes());
        assert_eq!(parse_notify(&odd, root), [root.join("a.txt")]);
    }

    #[test]
    fn watch_reports_changes_and_stops_when_dropped() {
        let t = tempfile::tempdir().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let w = watch_walk(t.path().to_path_buf(), move |e| {
            let _ = tx.send(e);
        })
        .unwrap();
        std::fs::create_dir(t.path().join("sub")).unwrap();
        std::fs::write(t.path().join("sub").join("nuevo.txt"), b"hola").unwrap();
        let want = t.path().join("sub").join("nuevo.txt");
        let mut seen = false;
        while let Ok(WalkEvent::Changed(paths)) = rx.recv_timeout(std::time::Duration::from_secs(5)) {
            if paths.contains(&want) {
                seen = true;
                break;
            }
        }
        assert!(seen, "the new file in a subfolder is reported");
        let t0 = std::time::Instant::now();
        drop(w);
        assert!(t0.elapsed() < std::time::Duration::from_secs(2));
        // The thread is gone: the sender went with it.
        while rx.try_recv().is_ok() {}
        assert!(matches!(rx.try_recv(), Err(std::sync::mpsc::TryRecvError::Disconnected)));
    }

    #[test]
    fn a_missing_root_cannot_be_watched() {
        let t = tempfile::tempdir().unwrap();
        assert!(watch_walk(t.path().join("no-existe"), |_| {}).is_err());
    }
}
