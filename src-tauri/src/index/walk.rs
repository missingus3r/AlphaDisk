//! No-admin indexing source: parallel directory walk plus live updates by path.
//!
//! `scan_walk` lists folders on a rayon pool (`FindFirstFileExW` with large fetch and the `\\?\`
//! prefix) while the calling thread is the only writer of the `Index`: it receives each listing,
//! adds the entries (so it can hand out parent ids) and queues the sub-folders.
use super::{EntryId, Flags, Index, NewEntry, ScanProgress, ROOT};
use crate::categories::classify_ext;
use crate::model::Category;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;

pub(crate) use sys::set_background;
use sys::{list_dir, stat_path_sys, VolumeId};

const PROGRESS_EVERY: u64 = 50_000;

fn round_up(size: u64, unit: u64) -> u64 {
    if unit == 0 || size == 0 {
        size
    } else {
        size.div_ceil(unit).saturating_mul(unit)
    }
}

/// Category of a file by its extension, lowercased on the stack: no allocation per file of the walk.
pub(crate) fn category_of(name: &str) -> Category {
    let ext = match name.rfind('.') {
        Some(p) if p > 0 => &name[p + 1..],
        _ => "",
    };
    let mut buf = [0u8; 16];
    if ext.len() <= buf.len() && ext.is_ascii() {
        let low = &mut buf[..ext.len()];
        low.copy_from_slice(ext.as_bytes());
        low.make_ascii_lowercase();
        classify_ext(std::str::from_utf8(low).unwrap_or_default())
    } else {
        classify_ext(&ext.to_lowercase())
    }
}

/// One entry of a folder listing, as the system gave it.
struct Raw {
    name: String,
    /// `Flags` bits: `DIR`, `HIDDEN`, `SYSTEM`, and `REPARSE` for a folder that is not followed (a junction or
    /// link on Windows; another file system mounted there on Linux).
    flags: u8,
    size: u64,
    /// Allocated bytes, rounded up to the index's unit and computed on the lister's thread; 0 for folders.
    alloc: u64,
    mtime: i64,
    /// Linux: a file with more than one hard link, by its inode: counted once.
    link: Option<u64>,
}

impl Raw {
    fn is_dir(&self) -> bool {
        self.flags & Flags::DIR != 0
    }
    fn followed(&self) -> bool {
        self.is_dir() && self.flags & Flags::REPARSE == 0
    }
}

struct Listing {
    parent: EntryId,
    path: PathBuf,
    entries: Vec<Raw>,
    denied: bool,
}

/// Windows: `FindFirstFileExW` with large fetch and the `\\?\` prefix; sizes rounded to the index's unit, and the
/// real on-disk size for sparse, compressed and cloud files.
#[cfg(windows)]
mod sys {
    use super::{round_up, Flags, PathMeta, Raw};
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::fs::MetadataExt;
    use std::path::Path;
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_ACCESS_DENIED, INVALID_HANDLE_VALUE, NO_ERROR};
    use windows_sys::Win32::Storage::FileSystem::{
        FindClose, FindExInfoBasic, FindExSearchNameMatch, FindFirstFileExW, FindNextFileW, GetCompressedFileSizeW,
        FILE_ATTRIBUTE_COMPRESSED, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_OFFLINE,
        FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, FILE_ATTRIBUTE_RECALL_ON_OPEN, FILE_ATTRIBUTE_REPARSE_POINT,
        FILE_ATTRIBUTE_SPARSE_FILE, FILE_ATTRIBUTE_SYSTEM, FIND_FIRST_EX_LARGE_FETCH, INVALID_FILE_SIZE, WIN32_FIND_DATAW,
    };

    /// Seconds between 1601-01-01 and 1970-01-01.
    const FILETIME_UNIX_DELTA: i64 = 11_644_473_600;

    /// Files whose logical size says nothing about the space they take: sparse, compressed, or a cloud placeholder
    /// whose data is not (all) on the disk.
    pub(crate) const PHYSICAL_ATTRS: u32 =
        FILE_ATTRIBUTE_SPARSE_FILE | FILE_ATTRIBUTE_COMPRESSED | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS | FILE_ATTRIBUTE_OFFLINE;

    /// Bytes the file's data takes on the disk (`GetCompressedFileSizeW` on the `\\?\` path): metadata only, the data
    /// is never read. `None` when it fails.
    pub(crate) fn on_disk_size(p: &Path) -> Option<u64> {
        let mut w: Vec<u16> = p.as_os_str().encode_wide().collect();
        let prefix: Vec<u16> = r"\\?\".encode_utf16().collect();
        if !w.starts_with(&prefix) {
            w.splice(0..0, prefix);
        }
        w.push(0);
        let mut high = 0u32;
        // SAFETY: `w` is a NUL-terminated wide path that lives through the call; `high` is a valid out pointer.
        unsafe {
            let low = GetCompressedFileSizeW(w.as_ptr(), &mut high);
            if low == INVALID_FILE_SIZE && GetLastError() != NO_ERROR {
                return None;
            }
            Some(((high as u64) << 32) | low as u64)
        }
    }

    /// Whether the disk has to be asked for this file's real size. Never for `RECALL_ON_OPEN` ones: opening one could
    /// bring it down from the cloud.
    fn asks_disk(attrs: u32) -> bool {
        attrs & PHYSICAL_ATTRS != 0 && attrs & FILE_ATTRIBUTE_RECALL_ON_OPEN == 0
    }

    /// Allocated bytes of a file, rounded up to `unit`: what it takes on the disk for sparse, compressed and cloud
    /// files (`asks_disk`), else its logical size.
    fn file_alloc(path: &Path, attrs: u32, size: u64, unit: u64) -> u64 {
        let bytes = if asks_disk(attrs) { on_disk_size(path).unwrap_or(size) } else { size };
        round_up(bytes, unit)
    }

    /// Nothing to tell volumes apart by: Windows walks never cross into another drive (junctions are not followed).
    #[derive(Clone, Copy)]
    pub struct VolumeId;

    impl VolumeId {
        pub fn of(_root: &Path) -> std::io::Result<VolumeId> {
            std::fs::metadata(_root).map(|_| VolumeId)
        }
    }

    fn wide_pattern(dir: &Path) -> Vec<u16> {
        let mut w: Vec<u16> = dir.as_os_str().encode_wide().collect();
        while w.last() == Some(&(b'\\' as u16)) {
            w.pop();
        }
        let prefix: Vec<u16> = r"\\?\".encode_utf16().collect();
        let mut out = if w.starts_with(&prefix) { vec![] } else { prefix };
        out.extend(w);
        out.extend(r"\*".encode_utf16());
        out.push(0);
        out
    }

    fn attr_flags(attrs: u32) -> u8 {
        let mut f = 0;
        if attrs & FILE_ATTRIBUTE_DIRECTORY != 0 {
            f |= Flags::DIR;
        }
        if attrs & FILE_ATTRIBUTE_HIDDEN != 0 {
            f |= Flags::HIDDEN;
        }
        if attrs & FILE_ATTRIBUTE_SYSTEM != 0 {
            f |= Flags::SYSTEM;
        }
        if attrs & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            f |= Flags::REPARSE;
        }
        f
    }

    /// Lists one folder, with each file's allocated bytes in `unit`s. `Err(true)` means access denied, `Err(false)`
    /// any other failure (gone, etc.).
    pub fn list_dir(dir: &Path, unit: u64, _vol: VolumeId) -> Result<Vec<Raw>, bool> {
        let pat = wide_pattern(dir);
        // SAFETY: `fd` is a valid out buffer for the whole search; the handle is closed before returning.
        unsafe {
            let mut fd: WIN32_FIND_DATAW = std::mem::zeroed();
            let h = FindFirstFileExW(pat.as_ptr(), FindExInfoBasic, &mut fd as *mut _ as *mut _, FindExSearchNameMatch, std::ptr::null(), FIND_FIRST_EX_LARGE_FETCH);
            if h == INVALID_HANDLE_VALUE {
                return Err(GetLastError() == ERROR_ACCESS_DENIED);
            }
            let mut out = Vec::new();
            loop {
                let len = fd.cFileName.iter().position(|&c| c == 0).unwrap_or(fd.cFileName.len());
                let name = String::from_utf16_lossy(&fd.cFileName[..len]);
                if name != "." && name != ".." {
                    let ft = ((fd.ftLastWriteTime.dwHighDateTime as u64) << 32) | fd.ftLastWriteTime.dwLowDateTime as u64;
                    let attrs = fd.dwFileAttributes;
                    let flags = attr_flags(attrs);
                    let is_dir = flags & Flags::DIR != 0;
                    let size = if is_dir { 0 } else { ((fd.nFileSizeHigh as u64) << 32) | fd.nFileSizeLow as u64 };
                    let alloc = if is_dir {
                        0
                    } else if asks_disk(attrs) {
                        file_alloc(&dir.join(&name), attrs, size, unit)
                    } else {
                        round_up(size, unit)
                    };
                    out.push(Raw { name, flags, size, alloc, mtime: (ft / 10_000_000) as i64 - FILETIME_UNIX_DELTA, link: None });
                }
                if FindNextFileW(h, &mut fd) == 0 {
                    break; // ERROR_NO_MORE_FILES, or an error that ends the listing with what was read
                }
            }
            FindClose(h);
            Ok(out)
        }
    }

    /// Background mode for the calling thread (`THREAD_MODE_BACKGROUND_BEGIN`: low CPU and I/O priority), or
    /// back to normal.
    pub(crate) fn set_background(on: bool) {
        use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN, THREAD_MODE_BACKGROUND_END};
        // SAFETY: affects only the calling thread.
        unsafe {
            SetThreadPriority(GetCurrentThread(), if on { THREAD_MODE_BACKGROUND_BEGIN } else { THREAD_MODE_BACKGROUND_END });
        }
    }

    pub fn stat_path_sys(p: &Path, unit: u64) -> Option<PathMeta> {
        let m = std::fs::symlink_metadata(p).ok()?;
        let attrs = m.file_attributes();
        let is_dir = attrs & FILE_ATTRIBUTE_DIRECTORY != 0;
        let size = if is_dir { 0 } else { m.len() };
        let reparse = attrs & FILE_ATTRIBUTE_REPARSE_POINT != 0;
        let alloc = if is_dir { 0 } else { file_alloc(p, attrs, size, unit) };
        Some(PathMeta { is_dir, size, alloc, mtime: super::mtime_of(&m), reparse })
    }
}

/// Linux: `read_dir` plus an `lstat` per entry (links are never followed). Sizes are the blocks each file takes
/// (sparse files count what they use), rounded up to the index's unit like on Windows, and a folder on another
/// file system (a disk mounted inside the volume, `/proc`, `/sys`…) is listed but not walked into.
#[cfg(not(windows))]
mod sys {
    use super::{round_up, Flags, PathMeta, Raw};
    use std::os::unix::fs::MetadataExt;
    use std::path::Path;

    /// The device of the volume's root: folders on another one are mount points.
    #[derive(Clone, Copy)]
    pub struct VolumeId(u64);

    impl VolumeId {
        pub fn of(root: &Path) -> std::io::Result<VolumeId> {
            std::fs::metadata(root).map(|m| VolumeId(m.dev()))
        }
    }

    fn raw_of(name: String, m: &std::fs::Metadata, unit: u64, vol: VolumeId) -> Raw {
        let is_dir = m.file_type().is_dir();
        let mut flags = if is_dir { Flags::DIR } else { 0 };
        if is_dir && m.dev() != vol.0 {
            flags |= Flags::REPARSE;
        }
        let (size, alloc) = if is_dir { (0, 0) } else { (m.len(), round_up(m.blocks() * 512, unit)) };
        let link = (!is_dir && m.nlink() > 1).then_some(m.ino());
        Raw { name, flags, size, alloc, mtime: m.mtime(), link }
    }

    /// Lists one folder. `Err(true)` means permission denied, `Err(false)` any other failure (gone, etc.). Names
    /// that are not UTF-8 are shown with replacement characters (and cannot be opened from the app).
    pub fn list_dir(dir: &Path, unit: u64, vol: VolumeId) -> Result<Vec<Raw>, bool> {
        let rd = std::fs::read_dir(dir).map_err(|e| e.kind() == std::io::ErrorKind::PermissionDenied)?;
        let mut out = Vec::new();
        for e in rd.flatten() {
            // `DirEntry::metadata` is an `lstat` relative to the open folder.
            let Ok(m) = e.metadata() else { continue };
            out.push(raw_of(e.file_name().to_string_lossy().into_owned(), &m, unit, vol));
        }
        Ok(out)
    }

    const IOPRIO_WHO_PROCESS: libc::c_int = 1;
    const IOPRIO_CLASS_SHIFT: libc::c_int = 13;
    const IOPRIO_CLASS_IDLE: libc::c_int = 3;

    /// Background mode for the calling thread: idle I/O class and `SCHED_BATCH`, or back to the defaults. (Nice
    /// values or `SCHED_IDLE` could not be undone without privileges.)
    pub(crate) fn set_background(on: bool) {
        let prio = if on { IOPRIO_CLASS_IDLE << IOPRIO_CLASS_SHIFT } else { 0 };
        // SAFETY: plain system calls on the calling thread (`who` 0) with valid arguments.
        unsafe {
            libc::syscall(libc::SYS_ioprio_set, IOPRIO_WHO_PROCESS, 0, prio);
            let param = libc::sched_param { sched_priority: 0 };
            libc::sched_setscheduler(0, if on { libc::SCHED_BATCH } else { libc::SCHED_OTHER }, &param);
        }
    }

    /// `reparse`: a folder on another file system than its parent (a mount point).
    pub fn stat_path_sys(p: &Path, unit: u64) -> Option<PathMeta> {
        let m = std::fs::symlink_metadata(p).ok()?;
        let is_dir = m.file_type().is_dir();
        let reparse = is_dir && p.parent().and_then(|d| std::fs::metadata(d).ok()).is_some_and(|d| d.dev() != m.dev());
        let size = if is_dir { 0 } else { m.len() };
        Some(PathMeta { is_dir, size, alloc: if is_dir { 0 } else { round_up(m.blocks() * 512, unit) }, mtime: super::mtime_of(&m), reparse })
    }
}

/// Google Drive's hidden folder at the drive root: a copy of My Drive's folder tree with no files. Slow to list
/// and it doubles every folder name in the search, so cloud volumes do not index it.
const CLOUD_INTERNAL: &str = ".Encrypted";

fn is_cloud_internal(name: &str) -> bool {
    name.eq_ignore_ascii_case(CLOUD_INTERNAL)
}

/// True when `p` is the cloud drive's internal folder at `root` or anything under it.
pub fn under_cloud_internal(root: &Path, p: &Path) -> bool {
    rel_components(root, p).is_some_and(|c| c.first().is_some_and(|n| is_cloud_internal(n)))
}

/// Walks `root` with a thread pool and returns a finalized index named `root_name`. `background`: the pool's
/// threads run at background priority (the caller sets its own). `cloud`: the volume is a cloud drive, whose
/// internal `.Encrypted` folder at the root is skipped.
pub fn scan_walk(root: &Path, root_name: &str, unit: u64, background: bool, cloud: bool, progress: &dyn Fn(ScanProgress), cancel: &AtomicBool) -> io::Result<Index> {
    let interrupted = || io::Error::new(io::ErrorKind::Interrupted, "scan cancelled");
    if cancel.load(Ordering::Relaxed) {
        return Err(interrupted());
    }
    let vol = VolumeId::of(root)?;
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(2, 8);
    let mut builder = rayon::ThreadPoolBuilder::new().num_threads(threads);
    if background {
        builder = builder.start_handler(|_| set_background(true));
    }
    let pool = builder.build().map_err(io::Error::other)?;
    // Bounded: listers wait when the single writer below is behind, instead of queueing the whole disk's
    // listings in memory.
    let (tx, rx) = mpsc::sync_channel::<Listing>(2 * threads);
    let spawn = |parent: EntryId, path: PathBuf| {
        let tx = tx.clone();
        pool.spawn(move || {
            let (entries, denied) = match list_dir(&path, unit, vol) {
                Ok(e) => (e, false),
                Err(d) => (Vec::new(), d),
            };
            let _ = tx.send(Listing { parent, path, entries, denied });
        });
    };

    // The index keeps `alloc` in the same units the listing rounds to (unit 1 would cap a file at 4 GiB).
    let mut idx = Index::with_unit(root_name, unit.max(1));
    let mut prog = ScanProgress::default();
    let mut next_report = PROGRESS_EVERY;
    let mut pending = 1usize;
    let mut linked: HashSet<u64> = HashSet::new();
    spawn(ROOT, root.to_path_buf());
    while pending > 0 {
        let l = rx.recv().map_err(|_| io::Error::other("walk workers vanished"))?;
        pending -= 1;
        if cancel.load(Ordering::Relaxed) {
            return Err(interrupted());
        }
        if l.denied {
            idx.add_flags(l.parent, Flags::NO_ACCESS);
        }
        for r in l.entries {
            if cloud && l.parent == ROOT && r.is_dir() && is_cloud_internal(&r.name) {
                continue;
            }
            // A file with several hard links takes its blocks once: the other names count 0.
            let alloc = match r.link {
                Some(ino) if !linked.insert(ino) => 0,
                _ => r.alloc,
            };
            let id = idx.add(NewEntry { parent: l.parent, name: &r.name, size: r.size, alloc, mtime: r.mtime, flags: Flags(r.flags) });
            if r.is_dir() {
                if r.followed() {
                    pending += 1;
                    spawn(id, l.path.join(&r.name));
                }
            } else {
                prog.files += 1;
                prog.bytes += alloc;
                prog.by_cat[category_of(&r.name) as usize] += alloc;
                if prog.files >= next_report {
                    next_report += PROGRESS_EVERY;
                    progress(prog.clone());
                }
            }
        }
    }
    progress(prog);
    idx.finalize();
    Ok(idx)
}

#[derive(Clone, Debug)]
pub struct PathMeta {
    pub is_dir: bool,
    pub size: u64,
    pub alloc: u64,
    pub mtime: i64,
    /// A junction or link: its contents are not followed.
    pub reparse: bool,
}

fn mtime_of(m: &std::fs::Metadata) -> i64 {
    match m.modified() {
        Ok(t) => match t.duration_since(std::time::UNIX_EPOCH) {
            Ok(d) => d.as_secs() as i64,
            Err(e) => -(e.duration().as_secs() as i64),
        },
        Err(_) => 0,
    }
}

/// Metadata of a path without following links (`None` when it does not exist or cannot be read).
pub fn stat_path(p: &Path, unit: u64) -> Option<PathMeta> {
    stat_path_sys(p, unit)
}

/// The entries of folder `dir` with their metadata, from the disk (empty when it cannot be read).
pub fn list_dir_metas(dir: &Path, unit: u64) -> Vec<(String, PathMeta)> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    rd.flatten().filter_map(|e| Some((e.file_name().to_string_lossy().into_owned(), stat_path(&e.path(), unit)?))).collect()
}

/// What each changed path is now on the disk (`None`: gone). Read without the index's lock.
pub fn stat_all(changed: &[PathBuf], unit: u64) -> HashMap<PathBuf, Option<PathMeta>> {
    changed.iter().map(|p| (p.clone(), stat_path(p, unit))).collect()
}

/// The changed paths that are folders on the disk (not links) the index does not hold as folders: their
/// contents have to be read. Needs only a read of the index.
pub fn new_dirs(idx: &Index, root: &Path, metas: &HashMap<PathBuf, Option<PathMeta>>) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = metas
        .iter()
        .filter(|(_, m)| m.as_ref().is_some_and(|m| m.is_dir && !m.reparse))
        .filter(|(p, _)| {
            let Some(comps) = rel_components(root, p).filter(|c| !c.is_empty()) else { return false };
            let mut cur = ROOT;
            for c in &comps {
                match idx.find_child(cur, c) {
                    Some(id) if idx.is_dir(id) => cur = id,
                    _ => return true,
                }
            }
            false
        })
        .map(|(p, _)| p.clone())
        .collect();
    out.sort();
    out
}

/// The listings of `dirs` and of every folder under them (not following links), from the disk. Read without
/// the index's lock.
pub fn list_trees(dirs: &[PathBuf], unit: u64) -> HashMap<PathBuf, Vec<(String, PathMeta)>> {
    let mut out = HashMap::new();
    let mut todo: Vec<PathBuf> = dirs.to_vec();
    while let Some(d) = todo.pop() {
        if out.contains_key(&d) {
            continue;
        }
        let entries = list_dir_metas(&d, unit);
        todo.extend(entries.iter().filter(|(_, m)| m.is_dir && !m.reparse).map(|(n, _)| d.join(n)));
        out.insert(d, entries);
    }
    out
}

/// Path components below `root` (on Windows any case matches; Unix names are compared exactly); `None` when
/// outside it.
fn rel_components(root: &Path, p: &Path) -> Option<Vec<String>> {
    let key = |c: std::path::Component| {
        let s = c.as_os_str().to_string_lossy();
        if cfg!(windows) {
            s.to_lowercase()
        } else {
            s.into_owned()
        }
    };
    let mut rc = root.components();
    let mut pc = p.components();
    loop {
        match (rc.next(), pc.next()) {
            (None, first) => {
                return Some(first.into_iter().chain(pc).map(|c| c.as_os_str().to_string_lossy().to_string()).collect());
            }
            (Some(a), Some(b)) if key(a) == key(b) => {}
            _ => return None,
        }
    }
}

fn flags_of(meta: &PathMeta) -> Flags {
    let mut bits = if meta.is_dir { Flags::DIR } else { 0 };
    if meta.is_dir && meta.reparse {
        bits |= Flags::REPARSE;
    }
    Flags(bits)
}

/// Inserts the contents of an already inserted folder, from `list` (its entries with their metadata).
fn rescan_dir(idx: &mut Index, id: EntryId, path: &Path, list: &dyn Fn(&Path) -> Vec<(String, PathMeta)>) {
    for (name, meta) in list(path) {
        let cid = idx.insert(NewEntry { parent: id, name: &name, size: meta.size, alloc: meta.alloc, mtime: meta.mtime, flags: flags_of(&meta) });
        if meta.is_dir && !meta.reparse {
            rescan_dir(idx, cid, &path.join(&name), list);
        }
    }
}

/// The children of the folders a batch touches, by name as the file system compares it (lowercase on Windows,
/// exact on Unix): each folder is listed once per batch, not once per changed name (thousands of new names in
/// one folder were a full scan of it for each one).
#[derive(Default)]
struct Kids(HashMap<EntryId, HashMap<String, EntryId>>);

fn key_of(idx: &Index, id: EntryId) -> Cow<'_, str> {
    if idx.case_sensitive() {
        Cow::Borrowed(idx.name(id))
    } else {
        idx.name_lower(id)
    }
}

impl Kids {
    fn get(&mut self, idx: &Index, dir: EntryId, name: &str) -> Option<EntryId> {
        let map = self.0.entry(dir).or_insert_with(|| idx.children(dir).into_iter().map(|c| (key_of(idx, c).into_owned(), c)).collect());
        if idx.case_sensitive() {
            map.get(name).copied()
        } else {
            map.get(&name.to_lowercase()).copied()
        }
    }

    fn added(&mut self, idx: &Index, dir: EntryId, id: EntryId) {
        if let Some(m) = self.0.get_mut(&dir) {
            m.insert(key_of(idx, id).into_owned(), id);
        }
    }

    fn removed(&mut self, idx: &Index, dir: EntryId, id: EntryId) {
        if let Some(m) = self.0.get_mut(&dir) {
            m.remove(key_of(idx, id).as_ref());
        }
        self.0.remove(&id);
    }
}

/// Applies changed paths (created, modified, deleted) to a live index. `stat` says what each path is now and
/// `list` what a new folder holds: the engine reads both from the disk before it takes the write lock
/// (`stat_all`, `new_dirs`, `list_trees`), so nothing here waits on the disk. Returns true if anything changed.
pub fn apply_path_changes(
    idx: &mut Index,
    root: &Path,
    changed: &[PathBuf],
    stat: &dyn Fn(&Path) -> Option<PathMeta>,
    list: &dyn Fn(&Path) -> Vec<(String, PathMeta)>,
    cloud: bool,
) -> bool {
    let mut work: Vec<(Vec<String>, &PathBuf)> = changed.iter().filter_map(|p| rel_components(root, p).map(|c| (c, p))).filter(|(c, _)| !c.is_empty()).collect();
    if cloud {
        work.retain(|(c, _)| !is_cloud_internal(&c[0]));
    }
    // Parents before children.
    work.sort_by(|a, b| a.0.len().cmp(&b.0.len()).then_with(|| a.1.cmp(b.1)));
    work.dedup_by(|a, b| a.1 == b.1);
    let mut any = false;
    let mut kids = Kids::default();
    for (comps, path) in work {
        let (name, dirs) = comps.split_last().expect("non-empty");
        let mut parent = ROOT;
        let mut ok = true;
        for d in dirs {
            match kids.get(idx, parent, d) {
                Some(c) if idx.is_dir(c) => parent = c,
                _ => {
                    ok = false;
                    break;
                }
            }
        }
        if !ok {
            continue; // unknown parent: its own change event will bring it
        }
        let existing = kids.get(idx, parent, name);
        let Some(meta) = stat(path) else {
            if let Some(id) = existing {
                kids.removed(idx, parent, id);
                idx.remove(id);
                any = true;
            }
            continue;
        };
        if let Some(id) = existing {
            if idx.is_dir(id) == meta.is_dir {
                if !meta.is_dir && (idx.size(id) != meta.size || idx.alloc(id) != meta.alloc || idx.mtime(id) != meta.mtime) {
                    idx.update_size(id, meta.size, meta.alloc, meta.mtime);
                    any = true;
                }
                continue;
            }
            // A file became a folder or the other way around.
            kids.removed(idx, parent, id);
            idx.remove(id);
        }
        let id = idx.insert(NewEntry { parent, name, size: meta.size, alloc: meta.alloc, mtime: meta.mtime, flags: flags_of(&meta) });
        kids.added(idx, parent, id);
        if meta.is_dir && !meta.reparse {
            rescan_dir(idx, id, path, list);
        }
        any = true;
    }
    any
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::ROOT;
    use std::fs;
    #[cfg(windows)]
    use std::process::Command;

    /// `root` joined with `rel` (written with `\\`) in this system's separator.
    fn at(root: &str, rel: &str) -> String {
        format!("{root}{}{}", std::path::MAIN_SEPARATOR, rel.replace('\\', std::path::MAIN_SEPARATOR_STR))
    }

    fn scan(root: &Path, unit: u64) -> Index {
        let name = root.to_string_lossy().to_string();
        scan_walk(root, &name, unit, false, false, &|_| {}, &AtomicBool::new(false)).unwrap()
    }

    #[test]
    fn walk_counts_files_and_sizes() {
        let t = tempfile::tempdir().unwrap();
        fs::create_dir_all(t.path().join("a").join("b")).unwrap();
        fs::write(t.path().join("a").join("b").join("c.txt"), vec![0u8; 1000]).unwrap();
        fs::write(t.path().join("d.bin"), vec![0u8; 5000]).unwrap();
        let idx = scan(t.path(), 4096);
        let c = idx.find_path(&at(idx.root_name(), "a\\b\\c.txt")).unwrap();
        let d = idx.find_child(ROOT, "d.bin").unwrap();
        assert_eq!(idx.size(c), 1000);
        assert_eq!(idx.alloc(c), 4096);
        assert_eq!(idx.alloc(d), 8192);
        assert_eq!(idx.subtree(ROOT).files, 2);
        assert_eq!(idx.subtree(ROOT).alloc, 4096 + 8192);
        assert!(idx.mtime(c) > 1_600_000_000);
        assert_eq!(idx.path(c), t.path().join("a").join("b").join("c.txt").to_string_lossy());
    }

    #[cfg(windows)]
    /// `DeviceIoControl` on an open file, with no output buffer; false when it fails.
    fn ioctl(f: &fs::File, code: u32, input: &[u8]) -> bool {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::IO::DeviceIoControl;
        let (ptr, len) = if input.is_empty() { (std::ptr::null(), 0) } else { (input.as_ptr() as *const _, input.len() as u32) };
        let mut ret = 0u32;
        // SAFETY: the handle is the open file; the input buffer lives through the call; no output.
        unsafe { DeviceIoControl(f.as_raw_handle() as _, code, ptr, len, std::ptr::null_mut(), 0, &mut ret, std::ptr::null_mut()) != 0 }
    }

    #[test]
    #[cfg(windows)]
    fn sparse_and_compressed_files_count_what_they_take() {
        use sys::on_disk_size;
        use std::io::Write;
        use windows_sys::Win32::System::Ioctl::{FILE_ZERO_DATA_INFORMATION, FSCTL_SET_COMPRESSION, FSCTL_SET_SPARSE, FSCTL_SET_ZERO_DATA};
        const MIB: u64 = 1 << 20;
        let t = tempfile::tempdir().unwrap();
        let (sparse, comp, plain) = (t.path().join("sparse.bin"), t.path().join("comp.bin"), t.path().join("plain.bin"));
        {
            // 10 MiB logical, only the first 64 KiB written; the rest is a hole.
            let mut f = fs::File::create(&sparse).unwrap();
            f.write_all(&vec![7u8; 64 << 10]).unwrap();
            assert!(ioctl(&f, FSCTL_SET_SPARSE, &[]), "FSCTL_SET_SPARSE: {}", io::Error::last_os_error());
            f.set_len(10 * MIB).unwrap();
            let z = FILE_ZERO_DATA_INFORMATION { FileOffset: 64 << 10, BeyondFinalZero: (10 * MIB) as i64 };
            // SAFETY: plain old data viewed as bytes for the call.
            let raw = unsafe { std::slice::from_raw_parts(&z as *const _ as *const u8, std::mem::size_of::<FILE_ZERO_DATA_INFORMATION>()) };
            assert!(ioctl(&f, FSCTL_SET_ZERO_DATA, raw), "FSCTL_SET_ZERO_DATA: {}", io::Error::last_os_error());
            f.sync_all().unwrap();
        }
        let compressed = {
            // FSCTL_SET_COMPRESSION needs read and write access to the file.
            let mut f = fs::OpenOptions::new().read(true).write(true).create(true).truncate(true).open(&comp).unwrap();
            let format: u16 = 1; // COMPRESSION_FORMAT_DEFAULT
            let ok = ioctl(&f, FSCTL_SET_COMPRESSION, &format.to_le_bytes());
            if !ok {
                println!("FSCTL_SET_COMPRESSION falló ({}): se saltea la parte comprimida", io::Error::last_os_error());
            }
            f.write_all(&vec![0u8; MIB as usize]).unwrap();
            f.sync_all().unwrap();
            ok
        };
        fs::write(&plain, vec![1u8; MIB as usize]).unwrap();

        let idx = scan(t.path(), 4096);
        assert_eq!(idx.unit(), 4096, "the walk keeps alloc in the volume's units");
        let id = |n: &str| idx.find_child(ROOT, n).unwrap();
        let s = on_disk_size(&sparse).expect("on-disk size of the sparse file");
        assert_eq!(idx.alloc(id("sparse.bin")), round_up(s, 4096));
        assert!(idx.alloc(id("sparse.bin")) < MIB, "sparse: {}", idx.alloc(id("sparse.bin")));
        assert_eq!(idx.size(id("sparse.bin")), 10 * MIB);
        if compressed {
            let c = on_disk_size(&comp).expect("on-disk size of the compressed file");
            assert_eq!(idx.alloc(id("comp.bin")), round_up(c, 4096));
            assert!(idx.alloc(id("comp.bin")) < 512 << 10, "compressed: {}", idx.alloc(id("comp.bin")));
        }
        assert_eq!(idx.size(id("comp.bin")), MIB);
        assert_eq!((idx.size(id("plain.bin")), idx.alloc(id("plain.bin"))), (MIB, MIB));
        for (p, n) in [(&sparse, "sparse.bin"), (&comp, "comp.bin"), (&plain, "plain.bin")] {
            assert_eq!(stat_path(p, 4096).unwrap().alloc, idx.alloc(id(n)), "live changes see the same size: {n}");
        }
    }

    #[test]
    #[cfg(windows)]
    fn onedrive_placeholders_stay_online_only() {
        use std::os::windows::fs::MetadataExt;
        use sys::on_disk_size;
        use windows_sys::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, FILE_ATTRIBUTE_RECALL_ON_OPEN, FILE_ATTRIBUTE_REPARSE_POINT};
        let Some(root) = std::env::var_os("OneDrive").map(PathBuf::from).filter(|p| p.is_dir()) else {
            println!("sin OneDrive: se saltea");
            return;
        };
        // Up to 20 online-only files, looking at most at 2000 entries and 3 levels (metadata only).
        let (mut found, mut seen, mut level) = (Vec::new(), 0usize, vec![root]);
        for _ in 0..3 {
            let mut next = Vec::new();
            for dir in level {
                let Ok(rd) = fs::read_dir(&dir) else { continue };
                for e in rd.flatten() {
                    seen += 1;
                    if seen > 2000 || found.len() >= 20 {
                        break;
                    }
                    let Ok(m) = e.metadata() else { continue };
                    let a = m.file_attributes();
                    if a & FILE_ATTRIBUTE_DIRECTORY != 0 {
                        if a & FILE_ATTRIBUTE_REPARSE_POINT == 0 {
                            next.push(e.path());
                        }
                    } else if a & FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS != 0 && a & FILE_ATTRIBUTE_RECALL_ON_OPEN == 0 {
                        found.push(e.path());
                    }
                }
            }
            level = next;
        }
        if found.is_empty() {
            println!("sin marcadores de OneDrive: se saltea");
            return;
        }
        for p in &found {
            assert_eq!(stat_path(p, 4096).unwrap().alloc, round_up(on_disk_size(p).unwrap(), 4096), "{}", p.display());
            let after = fs::symlink_metadata(p).unwrap().file_attributes();
            assert!(after & FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS != 0, "{} was brought down", p.display());
        }
    }

    #[test]
    #[cfg(not(windows))]
    fn walk_does_not_follow_links_nor_other_disks() {
        let t = tempfile::tempdir().unwrap();
        fs::write(t.path().join("f.txt"), b"x").unwrap();
        std::os::unix::fs::symlink(t.path(), t.path().join("loop")).unwrap();
        let idx = scan(t.path(), 4096);
        let l = idx.find_child(ROOT, "loop").unwrap();
        assert!(!idx.is_dir(l), "a link is listed as itself, never walked into");
        assert!(idx.children(l).is_empty());
    }

    #[test]
    #[cfg(not(windows))]
    fn mount_points_are_listed_but_not_walked() {
        let entries = sys::list_dir(Path::new("/"), 4096, sys::VolumeId::of(Path::new("/")).unwrap()).unwrap();
        let proc_ = entries.iter().find(|r| r.name == "proc").expect("/proc");
        assert!(proc_.is_dir() && !proc_.followed(), "/proc is another file system");
        let usr = entries.iter().find(|r| r.name == "usr").expect("/usr");
        assert!(usr.followed());
    }

    #[test]
    #[cfg(windows)]
    fn walk_skips_junction_loop() {
        let t = tempfile::tempdir().unwrap();
        fs::write(t.path().join("f.txt"), b"x").unwrap();
        let st = Command::new("cmd").args(["/c", "mklink", "/J"]).arg(t.path().join("loop")).arg(t.path()).output().unwrap();
        assert!(st.status.success(), "{st:?}");
        let idx = scan(t.path(), 4096);
        let l = idx.find_child(ROOT, "loop").unwrap();
        assert!(idx.flags(l).has(Flags::REPARSE));
        assert!(idx.flags(l).has(Flags::DIR));
        assert!(idx.children(l).is_empty());
        assert_eq!(idx.subtree(ROOT).files, 1);
    }

    #[test]
    #[cfg(not(windows))]
    fn walk_marks_no_access_dirs() {
        use std::os::unix::fs::PermissionsExt;
        let t = tempfile::tempdir().unwrap();
        let locked = t.path().join("locked");
        fs::create_dir(&locked).unwrap();
        fs::write(locked.join("secret.txt"), b"x").unwrap();
        fs::write(t.path().join("ok.txt"), b"x").unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        let idx = scan(t.path(), 4096);
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
        let l = idx.find_child(ROOT, "locked").unwrap();
        assert!(idx.flags(l).has(Flags::NO_ACCESS));
        assert!(idx.children(l).is_empty());
        assert!(idx.find_child(ROOT, "ok.txt").is_some());
    }

    #[test]
    #[cfg(windows)]
    fn walk_marks_no_access_dirs() {
        let t = tempfile::tempdir().unwrap();
        fs::create_dir(t.path().join("locked")).unwrap();
        fs::write(t.path().join("locked").join("secret.txt"), b"x").unwrap();
        fs::write(t.path().join("ok.txt"), b"x").unwrap();
        let who = Command::new("whoami").output().unwrap();
        let user = String::from_utf8_lossy(&who.stdout).trim().to_string();
        let locked = t.path().join("locked");
        let deny = Command::new("icacls").arg(&locked).args(["/deny", &format!("{user}:(OI)(CI)(RD)")]).output().unwrap();
        assert!(deny.status.success(), "{deny:?}");
        let idx = scan(t.path(), 4096);
        // Restore before asserting so the tempdir can be removed even if an assert fails.
        let _ = Command::new("icacls").arg(&locked).args(["/remove:d", &user]).output();
        let l = idx.find_child(ROOT, "locked").unwrap();
        assert!(idx.flags(l).has(Flags::NO_ACCESS));
        assert!(idx.children(l).is_empty());
        assert!(idx.find_child(ROOT, "ok.txt").is_some());
    }

    #[test]
    fn category_from_the_extension_without_lowercasing_the_name() {
        for name in ["FOTO.JPG", "video.Mp4", "archivo", ".gitignore", "Ñandú año.PDF", "x.ÑAÑ", "a.b.C", "punto.", "largo.ABCDEFGHIJKLMNOPQRSTUVWXYZ"] {
            let low = name.to_lowercase();
            let ext = match low.rfind('.') {
                Some(p) if p > 0 => &low[p + 1..],
                _ => "",
            };
            assert_eq!(category_of(name), classify_ext(ext), "{name}");
        }
    }

    #[test]
    fn walk_cancels() {
        let t = tempfile::tempdir().unwrap();
        fs::write(t.path().join("f.txt"), b"x").unwrap();
        let cancel = AtomicBool::new(true);
        let r = scan_walk(t.path(), "x", 4096, false, false, &|_| {}, &cancel);
        assert_eq!(r.err().map(|e| e.kind()), Some(io::ErrorKind::Interrupted));
    }

    /// No folder listings: new folders come in empty.
    fn no_listing(_: &Path) -> Vec<(String, PathMeta)> {
        Vec::new()
    }

    #[test]
    fn a_burst_into_one_folder_is_applied_in_one_pass() {
        let root = PathBuf::from("C:\\fake");
        let mut idx = Index::new("C:\\fake");
        idx.add(NewEntry { parent: ROOT, name: "lote", size: 0, alloc: 0, mtime: 0, flags: Flags(Flags::DIR) });
        idx.finalize();
        // `npm install`, an extracted archive: thousands of new names in the same folder in one batch.
        let paths: Vec<PathBuf> = (0..20_000).map(|i| root.join("lote").join(format!("f{i:05}.tmp"))).collect();
        let stat = |_: &Path| Some(PathMeta { is_dir: false, size: 1, alloc: 4096, mtime: 5, reparse: false });
        let t = std::time::Instant::now();
        assert!(apply_path_changes(&mut idx, &root, &paths, &stat, &no_listing, false));
        assert_eq!(idx.subtree(ROOT).files, 20_000);
        // Every name is found again (one look at the folder per batch, not one per name).
        assert!(!apply_path_changes(&mut idx, &root, &paths, &stat, &no_listing, false));
        assert!(t.elapsed() < std::time::Duration::from_secs(3), "{:?}", t.elapsed());
    }

    #[test]
    fn a_new_folder_is_filled_from_its_listing() {
        let root = PathBuf::from("C:\\fake");
        let mut idx = Index::new("C:\\fake");
        idx.finalize();
        let dir = |p: &str| (root.join(p), PathMeta { is_dir: true, size: 0, alloc: 0, mtime: 5, reparse: false });
        let file = |n: &str, size| (n.to_string(), PathMeta { is_dir: false, size, alloc: size, mtime: 5, reparse: false });
        let metas: HashMap<PathBuf, PathMeta> = [dir("nueva")].into_iter().collect();
        let listings: HashMap<PathBuf, Vec<(String, PathMeta)>> = [
            (root.join("nueva"), vec![file("a.txt", 10), ("sub".to_string(), dir("x").1)]),
            (root.join("nueva").join("sub"), vec![file("b.txt", 20)]),
        ]
        .into_iter()
        .collect();
        let stat = |p: &Path| metas.get(p).cloned();
        let list = |p: &Path| listings.get(p).cloned().unwrap_or_default();
        assert!(apply_path_changes(&mut idx, &root, &[root.join("nueva")], &stat, &list, false));
        assert_eq!(idx.subtree(ROOT).files, 2);
        assert_eq!(idx.subtree(ROOT).alloc, 30);
        assert!(idx.find_path("C:\\fake\\nueva\\sub\\b.txt").is_some());
    }

    #[test]
    fn the_disk_is_read_before_the_index_is_locked() {
        let t = tempfile::tempdir().unwrap();
        fs::write(t.path().join("viejo.txt"), b"x").unwrap();
        let mut idx = scan(t.path(), 4096);
        fs::create_dir_all(t.path().join("nueva").join("sub")).unwrap();
        fs::write(t.path().join("nueva").join("sub").join("c.txt"), vec![0u8; 100]).unwrap();
        fs::write(t.path().join("viejo.txt"), b"xyz").unwrap();
        let changed = [t.path().join("nueva"), t.path().join("viejo.txt"), t.path().join("borrado.txt")];
        // Without the index: what each path is now. With it (a read is enough): which folders are new.
        let metas = stat_all(&changed, 4096);
        assert_eq!(metas.len(), 3);
        assert!(metas[&t.path().join("borrado.txt")].is_none());
        let fresh = new_dirs(&idx, t.path(), &metas);
        assert_eq!(fresh, [t.path().join("nueva")]);
        // Without the index again: those folders, all the way down.
        let listings = list_trees(&fresh, 4096);
        assert!(listings.contains_key(&t.path().join("nueva").join("sub")));
        // The write lock only applies what was read: no disk access in there.
        let stat = |p: &Path| metas.get(p).cloned().flatten();
        let list = |p: &Path| listings.get(p).cloned().unwrap_or_else(|| panic!("read under the lock: {p:?}"));
        assert!(apply_path_changes(&mut idx, t.path(), &changed, &stat, &list, false));
        assert_eq!(idx.subtree(ROOT).files, 2);
        assert_eq!(idx.size(idx.find_child(ROOT, "viejo.txt").unwrap()), 3);
    }

    #[test]
    fn apply_path_changes_add_update_remove() {
        let root = PathBuf::from("C:\\fake");
        let mut idx = Index::new("C:\\fake");
        idx.finalize();
        let mut metas: HashMap<PathBuf, PathMeta> = HashMap::new();
        let m = |is_dir, size, alloc| PathMeta { is_dir, size, alloc, mtime: 5, reparse: false };
        let f1 = root.join("sub").join("a.txt");
        metas.insert(root.join("sub"), m(true, 0, 0));
        metas.insert(f1.clone(), m(false, 10, 4096));
        let stat = |p: &Path| metas.get(p).cloned();
        assert!(apply_path_changes(&mut idx, &root, &[f1.clone(), root.join("sub")], &stat, &no_listing, false));
        assert_eq!(idx.subtree(ROOT).alloc, 4096);
        assert_eq!(idx.subtree(ROOT).files, 1);
        assert_eq!(idx.path(idx.find_path("C:\\fake\\sub\\a.txt").unwrap()), "C:\\fake\\sub\\a.txt");

        metas.insert(f1.clone(), m(false, 5000, 8192));
        let stat = |p: &Path| metas.get(p).cloned();
        assert!(apply_path_changes(&mut idx, &root, &[f1.clone()], &stat, &no_listing, false));
        assert_eq!(idx.subtree(ROOT).alloc, 8192);
        // Nothing changed: reports false.
        assert!(!apply_path_changes(&mut idx, &root, &[f1.clone()], &stat, &no_listing, false));

        metas.remove(&f1);
        let stat = |p: &Path| metas.get(p).cloned();
        assert!(apply_path_changes(&mut idx, &root, &[f1.clone()], &stat, &no_listing, false));
        assert_eq!(idx.subtree(ROOT).alloc, 0);
        assert_eq!(idx.subtree(ROOT).files, 0);
    }

    #[test]
    fn apply_path_changes_new_dir_rescans_branch() {
        let t = tempfile::tempdir().unwrap();
        let mut idx = scan(t.path(), 4096);
        fs::create_dir_all(t.path().join("n").join("m")).unwrap();
        fs::write(t.path().join("n").join("m").join("z.txt"), vec![0u8; 100]).unwrap();
        let stat = |p: &Path| stat_path(p, 4096);
        assert!(apply_path_changes(&mut idx, t.path(), &[t.path().join("n")], &stat, &|p| list_dir_metas(p, 4096), false));
        assert_eq!(idx.subtree(ROOT).files, 1);
        assert_eq!(idx.subtree(ROOT).alloc, 4096);
    }

    fn drive_like_tree() -> tempfile::TempDir {
        let t = tempfile::tempdir().unwrap();
        fs::create_dir_all(t.path().join(".Encrypted").join("Docs")).unwrap();
        fs::create_dir_all(t.path().join("Docs").join(".Encrypted")).unwrap();
        fs::create_dir_all(t.path().join(".shortcut-targets-by-id")).unwrap();
        fs::write(t.path().join("a.txt"), b"1").unwrap();
        t
    }

    #[test]
    fn cloud_walk_skips_the_root_encrypted_folder() {
        let t = drive_like_tree();
        let name = t.path().to_string_lossy().to_string();
        let idx = scan_walk(t.path(), &name, 4096, false, true, &|_| {}, &AtomicBool::new(false)).unwrap();
        assert!(idx.find_path(&at(&name, r".Encrypted")).is_none(), "the drive's internal copy is not indexed");
        assert!(idx.find_path(&at(&name, r".Encrypted\Docs")).is_none());
        assert!(idx.find_path(&at(&name, r"Docs\.Encrypted")).is_some(), "only the one at the root");
        assert!(idx.find_path(&at(&name, r".shortcut-targets-by-id")).is_some());
    }

    #[test]
    fn local_walk_keeps_the_encrypted_folder() {
        let t = drive_like_tree();
        let name = t.path().to_string_lossy().to_string();
        let idx = scan_walk(t.path(), &name, 4096, false, false, &|_| {}, &AtomicBool::new(false)).unwrap();
        assert!(idx.find_path(&at(&name, r".Encrypted\Docs")).is_some());
    }

    #[test]
    fn cloud_live_changes_under_the_root_encrypted_folder_are_ignored() {
        let t = drive_like_tree();
        let name = t.path().to_string_lossy().to_string();
        let mut idx = scan_walk(t.path(), &name, 4096, false, true, &|_| {}, &AtomicBool::new(false)).unwrap();
        fs::write(t.path().join(".Encrypted").join("x"), b"zz").unwrap();
        fs::create_dir_all(t.path().join(".Encrypted").join("n").join("m")).unwrap();
        let stat = |p: &Path| stat_path(p, 4096);
        let changed = [t.path().join(".Encrypted").join("x"), t.path().join(".encrypted"), t.path().join(".Encrypted").join("n")];
        assert!(!apply_path_changes(&mut idx, t.path(), &changed, &stat, &|p| list_dir_metas(p, 4096), true));
        assert!(idx.find_path(&at(&name, r".Encrypted")).is_none());
        // A normal drive keeps following it.
        let mut local = scan_walk(t.path(), &name, 4096, false, false, &|_| {}, &AtomicBool::new(false)).unwrap();
        fs::write(t.path().join(".Encrypted").join("y"), b"zz").unwrap();
        assert!(apply_path_changes(&mut local, t.path(), &[t.path().join(".Encrypted").join("y")], &stat, &|p| list_dir_metas(p, 4096), false));
    }
}
