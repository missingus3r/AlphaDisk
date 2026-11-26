//! One AlphaDisk per user session (Linux): an exclusive `flock` on a file of the session's runtime folder, plus
//! a Unix socket next to it through which a second launch asks the running one to come to the front.
//!
//! The lock goes away with the process (also when it crashes), so a stale file never blocks a new start. The
//! socket is bound by whoever holds the lock, after removing a leftover one.
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const NAME: &str = "alphadisk";
const FOCUS: &[u8] = b"focus\n";

/// The session's runtime folder (`$XDG_RUNTIME_DIR`, private to the user), else the data folder.
fn runtime_dir() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR").filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(crate::paths::data_dir)
}

/// Holds the lock; the instance exists while this lives.
pub struct InstanceGuard {
    _lock: File,
    sock: PathBuf,
    listener: Option<UnixListener>,
}

impl InstanceGuard {
    /// Calls `on_focus` (on a thread of its own) every time another launch asks this instance to show itself.
    pub fn listen(&mut self, on_focus: impl Fn() + Send + 'static) {
        let Some(l) = self.listener.take() else { return };
        std::thread::spawn(move || {
            for mut s in l.incoming().flatten() {
                let mut buf = [0u8; 16];
                let _ = s.set_read_timeout(Some(Duration::from_millis(500)));
                if s.read(&mut buf).is_ok_and(|n| buf[..n].starts_with(b"focus")) {
                    on_focus();
                }
            }
        });
    }
}

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.sock);
    }
}

fn try_lock(path: &Path) -> Option<File> {
    let f = OpenOptions::new().create(true).truncate(false).write(true).open(path).ok()?;
    // SAFETY: a valid open descriptor; the lock is released when the file is closed.
    let r = unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    (r == 0).then_some(f)
}

/// Becomes the only instance, retrying for up to `wait_ms` while a previous one is still closing.
pub fn acquire(wait_ms: u32) -> Option<InstanceGuard> {
    acquire_in(&runtime_dir(), wait_ms)
}

fn acquire_in(dir: &Path, wait_ms: u32) -> Option<InstanceGuard> {
    let _ = std::fs::create_dir_all(dir);
    let lock = dir.join(format!("{NAME}.lock"));
    let sock = dir.join(format!("{NAME}.sock"));
    let start = Instant::now();
    loop {
        if let Some(f) = try_lock(&lock) {
            let _ = std::fs::remove_file(&sock);
            let listener = UnixListener::bind(&sock).ok();
            return Some(InstanceGuard { _lock: f, sock, listener });
        }
        if start.elapsed().as_millis() >= wait_ms as u128 {
            return None;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

/// Asks the running AlphaDisk to come to the front.
pub fn focus_existing() {
    focus_in(&runtime_dir());
}

fn focus_in(dir: &Path) -> bool {
    let Ok(mut s) = UnixStream::connect(dir.join(format!("{NAME}.sock"))) else { return false };
    s.write_all(FOCUS).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::Arc;

    #[test]
    fn second_acquire_fails_while_first_held_and_asks_it_to_focus() {
        let t = tempfile::tempdir().unwrap();
        let mut first = acquire_in(t.path(), 0).expect("first instance");
        let hits = Arc::new(AtomicU32::new(0));
        let h = hits.clone();
        first.listen(move || {
            h.fetch_add(1, Ordering::SeqCst);
        });
        assert!(acquire_in(t.path(), 0).is_none());
        assert!(focus_in(t.path()));
        let start = Instant::now();
        while hits.load(Ordering::SeqCst) == 0 && start.elapsed() < Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(hits.load(Ordering::SeqCst), 1);
        drop(first);
        assert!(acquire_in(t.path(), 0).is_some(), "the lock goes with the instance");
    }

    #[test]
    fn waits_for_the_old_instance_to_close() {
        let t = tempfile::tempdir().unwrap();
        let first = acquire_in(t.path(), 0).unwrap();
        let closer = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            drop(first);
        });
        let start = Instant::now();
        assert!(acquire_in(t.path(), 5000).is_some());
        assert!(start.elapsed() >= Duration::from_millis(250));
        closer.join().unwrap();
    }
}
