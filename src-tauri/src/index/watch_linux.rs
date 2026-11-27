//! Live changes of a walked volume on Linux: inotify, one watch per folder (inotify is not recursive).
//!
//! `watch_walk` puts a watch on every folder of the volume **before it returns** (folders only, on the same file
//! system: a disk mounted inside is not followed), so the engine's walk, which starts right after, sees every
//! change either itself or through the watcher. New folders get their watches as they appear; a folder moved
//! away loses them and gets new ones where it lands.
//!
//! Like the Windows watcher it says when changes were lost: the kernel's queue overflowed (`IN_Q_OVERFLOW`), the
//! root went away, or the user's watch limit (`fs.inotify.max_user_watches`) ran out for a new folder. When the
//! limit does not even fit the volume at the start, `watch_walk` fails and the engine walks the volume again from
//! time to time instead.
use std::collections::HashMap;
use std::ffi::{CString, OsStr};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;

/// What the watcher reports.
#[derive(Debug, PartialEq, Eq)]
pub enum WalkEvent {
    /// Paths that changed: created, written, deleted, renamed (the old and the new name).
    Changed(Vec<PathBuf>),
    /// Changes were lost: the index can be behind the disk until the volume is walked again.
    Lost,
}

const MASK: u32 = libc::IN_CREATE
    | libc::IN_DELETE
    | libc::IN_MODIFY
    | libc::IN_CLOSE_WRITE
    | libc::IN_MOVED_FROM
    | libc::IN_MOVED_TO
    | libc::IN_ATTRIB
    | libc::IN_DELETE_SELF
    | libc::IN_MOVE_SELF
    | libc::IN_ONLYDIR
    | libc::IN_DONT_FOLLOW
    | libc::IN_EXCL_UNLINK;

/// Room for the events of one read (the kernel queues up to `max_queued_events` meanwhile).
const BUF: usize = 256 << 10;

/// An owned file descriptor, closed when dropped.
struct Fd(libc::c_int);
impl Drop for Fd {
    fn drop(&mut self) {
        // SAFETY: owned and closed once.
        unsafe { libc::close(self.0) };
    }
}

/// The inotify instance and which folder each watch is.
struct Watches {
    fd: Fd,
    dev: u64,
    paths: HashMap<i32, PathBuf>,
    /// A new folder could not be watched (limit reached): changes in it are lost.
    full: bool,
}

impl Watches {
    fn add(&mut self, dir: &Path) -> io::Result<()> {
        let c = CString::new(dir.as_os_str().as_bytes()).map_err(io::Error::other)?;
        // SAFETY: a valid inotify descriptor and a NUL-terminated path.
        let wd = unsafe { libc::inotify_add_watch(self.fd.0, c.as_ptr(), MASK) };
        if wd < 0 {
            return Err(io::Error::last_os_error());
        }
        self.paths.insert(wd, dir.to_path_buf());
        Ok(())
    }

    /// Watches `top` and every folder under it on the volume's file system. Only running out of watches is an
    /// error: folders that cannot be read or are gone are skipped.
    fn add_tree(&mut self, top: &Path) -> io::Result<()> {
        let mut todo = vec![top.to_path_buf()];
        while let Some(d) = todo.pop() {
            match self.add(&d) {
                Ok(()) => {}
                Err(e) if e.raw_os_error() == Some(libc::ENOSPC) => return Err(e),
                Err(_) => continue,
            }
            let Ok(rd) = std::fs::read_dir(&d) else { continue };
            for e in rd.flatten() {
                if !e.file_type().is_ok_and(|t| t.is_dir()) {
                    continue;
                }
                let p = e.path();
                if e.metadata().is_ok_and(|m| m.dev() == self.dev) {
                    todo.push(p);
                }
            }
        }
        Ok(())
    }

    /// Drops the watches of `dir` and of every folder under it (it was moved away).
    fn remove_tree(&mut self, dir: &Path) {
        let gone: Vec<i32> = self.paths.iter().filter(|(_, p)| p.starts_with(dir)).map(|(&wd, _)| wd).collect();
        for wd in gone {
            self.paths.remove(&wd);
            // SAFETY: a watch of this instance (it may be gone already: the call then fails harmlessly).
            unsafe { libc::inotify_rm_watch(self.fd.0, wd) };
        }
    }
}

/// One event read from the kernel.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct RawEvent {
    pub wd: i32,
    pub mask: u32,
    pub name: Vec<u8>,
}

/// The `inotify_event` records in `buf` (`wd`, `mask`, `cookie`, `len`, then a NUL-padded name). A truncated
/// record ends the list.
pub(crate) fn parse_events(buf: &[u8]) -> Vec<RawEvent> {
    let mut out = Vec::new();
    let mut at = 0usize;
    let rd = |o: usize| buf.get(o..o + 4).map(|b| [b[0], b[1], b[2], b[3]]);
    while let (Some(wd), Some(mask), Some(len)) = (rd(at), rd(at + 4), rd(at + 12)) {
        let len = u32::from_ne_bytes(len) as usize;
        let Some(name) = buf.get(at + 16..at + 16 + len) else { break };
        let end = name.iter().position(|&b| b == 0).unwrap_or(name.len());
        out.push(RawEvent { wd: i32::from_ne_bytes(wd), mask: u32::from_ne_bytes(mask), name: name[..end].to_vec() });
        at += 16 + len;
    }
    out
}

/// Watches the folder tree of a root until dropped.
pub struct FolderWatcher {
    stop: Fd,
    thread: Option<JoinHandle<()>>,
}

impl Drop for FolderWatcher {
    fn drop(&mut self) {
        let one: u64 = 1;
        // SAFETY: an eventfd takes an 8-byte counter.
        unsafe { libc::write(self.stop.0, &one as *const u64 as *const libc::c_void, 8) };
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Watches `root` and every folder under it. All the watches are in place before this returns, so whatever
/// changes after it is reported (or reported lost), even while the caller is still walking the folders.
pub fn watch_walk(root: PathBuf, on_event: impl Fn(WalkEvent) + Send + 'static) -> io::Result<FolderWatcher> {
    let dev = std::fs::metadata(&root)?.dev();
    // SAFETY: plain system calls; the descriptors are owned right away.
    let fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    let mut w = Watches { fd: Fd(fd), dev, paths: HashMap::new(), full: false };
    w.add(&root)?;
    w.add_tree(&root)?;
    // SAFETY: as above.
    let stop = unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) };
    if stop < 0 {
        return Err(io::Error::last_os_error());
    }
    let stop = Fd(stop);
    let stop_fd = stop.0;
    let thread = std::thread::Builder::new().name("alphadisk-watch".into()).spawn(move || run(w, root, stop_fd, on_event))?;
    Ok(FolderWatcher { stop, thread: Some(thread) })
}

fn run(mut w: Watches, root: PathBuf, stop: libc::c_int, on_event: impl Fn(WalkEvent)) {
    let mut buf = vec![0u8; BUF];
    loop {
        let mut fds = [libc::pollfd { fd: w.fd.0, events: libc::POLLIN, revents: 0 }, libc::pollfd { fd: stop, events: libc::POLLIN, revents: 0 }];
        // SAFETY: two valid pollfds.
        let n = unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) };
        if n < 0 {
            if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                continue;
            }
            on_event(WalkEvent::Lost);
            return;
        }
        if fds[1].revents != 0 {
            return; // stopped
        }
        if fds[0].revents & libc::POLLIN == 0 {
            continue;
        }
        // SAFETY: `buf` is writable for its whole length.
        let got = unsafe { libc::read(w.fd.0, buf.as_mut_ptr() as *mut libc::c_void, buf.len()) };
        if got <= 0 {
            continue; // EAGAIN between poll and read
        }
        let mut changed: Vec<PathBuf> = Vec::new();
        let mut lost = false;
        let mut ended = false;
        for ev in parse_events(&buf[..got as usize]) {
            if ev.mask & libc::IN_Q_OVERFLOW != 0 {
                lost = true;
                continue;
            }
            let Some(dir) = w.paths.get(&ev.wd).cloned() else { continue };
            if ev.mask & libc::IN_IGNORED != 0 {
                w.paths.remove(&ev.wd);
                if dir == root {
                    ended = true;
                }
                continue;
            }
            if ev.mask & (libc::IN_DELETE_SELF | libc::IN_MOVE_SELF) != 0 {
                if dir == root {
                    ended = true;
                }
                continue; // the parent's own event says it
            }
            if ev.name.is_empty() {
                continue;
            }
            let path = dir.join(OsStr::from_bytes(&ev.name));
            if ev.mask & libc::IN_ISDIR != 0 {
                if ev.mask & libc::IN_MOVED_FROM != 0 {
                    w.remove_tree(&path);
                } else if ev.mask & (libc::IN_CREATE | libc::IN_MOVED_TO) != 0 && w.add_tree(&path).is_err() {
                    w.full = true;
                }
            }
            if !changed.contains(&path) {
                changed.push(path);
            }
        }
        if !changed.is_empty() {
            on_event(WalkEvent::Changed(changed));
        }
        if lost || std::mem::take(&mut w.full) {
            on_event(WalkEvent::Lost);
        }
        if ended {
            on_event(WalkEvent::Lost);
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    fn event(wd: i32, mask: u32, name: &str) -> Vec<u8> {
        let mut padded = name.as_bytes().to_vec();
        if !padded.is_empty() {
            padded.resize((padded.len() + 1).div_ceil(16) * 16, 0);
        }
        let mut v = Vec::new();
        v.extend(wd.to_ne_bytes());
        v.extend(mask.to_ne_bytes());
        v.extend(0u32.to_ne_bytes());
        v.extend((padded.len() as u32).to_ne_bytes());
        v.extend(padded);
        v
    }

    #[test]
    fn events_are_parsed_and_truncated_ones_never_panic() {
        let mut buf = event(1, libc::IN_CREATE, "a.txt");
        buf.extend(event(2, libc::IN_DELETE | libc::IN_ISDIR, "carpeta con espacios"));
        let evs = parse_events(&buf);
        assert_eq!(evs.len(), 2);
        assert_eq!((evs[0].wd, evs[0].name.as_slice()), (1, b"a.txt".as_slice()));
        assert_eq!(evs[1].name, b"carpeta con espacios");
        for cut in 0..buf.len() {
            let _ = parse_events(&buf[..cut]);
        }
    }

    /// Waits for a `Changed` that holds `want`.
    fn wait_for(rx: &mpsc::Receiver<WalkEvent>, want: &Path) -> bool {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(5) {
            if let Ok(WalkEvent::Changed(ps)) = rx.recv_timeout(Duration::from_millis(200)) {
                if ps.iter().any(|p| p == want) {
                    return true;
                }
            }
        }
        false
    }

    #[test]
    fn watch_reports_changes_deep_and_in_new_folders_and_stops_when_dropped() {
        let t = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(t.path().join("a").join("b")).unwrap();
        let (tx, rx) = mpsc::channel();
        let w = watch_walk(t.path().to_path_buf(), move |e| {
            let _ = tx.send(e);
        })
        .unwrap();
        let deep = t.path().join("a").join("b").join("c.txt");
        std::fs::write(&deep, b"1").unwrap();
        assert!(wait_for(&rx, &deep), "a file deep in the tree");
        let fresh = t.path().join("nueva");
        std::fs::create_dir(&fresh).unwrap();
        assert!(wait_for(&rx, &fresh));
        // Give the watcher its moment to watch the new folder, then write inside it.
        std::thread::sleep(Duration::from_millis(200));
        let inside = fresh.join("x.bin");
        std::fs::write(&inside, b"22").unwrap();
        assert!(wait_for(&rx, &inside), "a file in a folder made after the watch started");
        // A folder moved: what happens in it afterwards has its new path.
        let moved = t.path().join("movida");
        std::fs::rename(&fresh, &moved).unwrap();
        assert!(wait_for(&rx, &moved));
        std::thread::sleep(Duration::from_millis(200));
        let after = moved.join("y.txt");
        std::fs::write(&after, b"3").unwrap();
        assert!(wait_for(&rx, &after), "events under the moved folder carry its new name");
        drop(w);
    }

    #[test]
    fn a_missing_root_cannot_be_watched() {
        assert!(watch_walk(PathBuf::from("/no/existe/esta/carpeta"), |_| {}).is_err());
    }
}
