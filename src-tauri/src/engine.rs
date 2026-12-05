//! The engine: one index per selected volume, scans and watchers on background threads, progress
//! events through a `Sink`, and search/paging over all volumes.
//!
//! Lifecycle: `Engine::new` only builds the engine (nothing is started, so tests never touch real
//! volumes). The app calls `start()` once to launch the volumes of `settings.json`; on the first run it
//! only preselects the default volumes and nothing is indexed until the drive picker calls
//! `set_volumes`. Tests use `add_root` with temp folders. `set_volumes` persists the selection and
//! starts/stops volumes. Volume slots are append-only: `pos` (the `vol_idx` of an `EntryRow.key`) never
//! changes or gets reused, a deselected volume just becomes inactive.
//!
//! Modes: an elevated engine reads the MFT of local NTFS volumes (`Mode::Mft`); everything else, and an
//! MFT volume that cannot be opened, is walked (`Mode::Walk`). Live changes: MFT volumes follow the USN
//! journal (changed records re-read through NTFS and reconciled into the index; a lost journal means a
//! new full pass, no journal a new pass every 10 minutes); walked volumes use the folder watcher
//! (`index::watch`), started before the walk so nothing that changes while the folders are read is missed.
//! When the watcher reports lost changes (its buffer overflowed, or Windows ended the watch) the volume is
//! walked again at background priority; cloud drives are walked again every 15 minutes anyway, because their
//! file system does not report what changed elsewhere (spec 5.3).
//!
//! Saved index: each volume's index is written to `data_dir\index\<serial-hex>.bin` when the app closes
//! (`shutdown`) and every 10 minutes, under the read lock (searches go on). At startup it is loaded and
//! shown before anything else, then brought up to date: an MFT volume reads the journal from the saved
//! position (`StartupPlan::LoadThenCatchUp`); otherwise a full pass replaces it.
//!
//! Index replacement (ruling R6): every time a volume's whole index is replaced (a new full pass over a
//! saved or older index) its `epoch` goes up. Rows kept by `search`/`page` from an older epoch come back
//! `deleted` with nothing of the new index in them, and the window gets `index-changed` with `reset`.
#[cfg(windows)]
use crate::index::mft::live::{VolumeHandle, VolumeReader};
#[cfg(windows)]
use crate::index::mft::usn::{gather, gather_counted, query_journal, recent_changes, watch_usn, UsnEnd};
use crate::index::mft::usn::JournalState;
#[cfg(windows)]
use crate::index::mft::{scan_mft, MftError, MftMeta, NtfsGeometry};
#[cfg(windows)]
use crate::index::reconcile::{apply_batch, Fresh};
use crate::index::snapshot::{self, SnapshotHeader};
#[cfg(windows)]
use crate::index::snapshot::{startup_plan, StartupPlan};
use crate::index::walk::{apply_path_changes, list_dir_metas, list_trees, new_dirs, scan_walk, set_background, stat_all, stat_path, under_cloud_internal};
use crate::index::watch::{watch_walk, WalkEvent};
use crate::index::{EntryId, Index, ScanProgress, ROOT};
use crate::model::{AppStatus, Category, EntryRow, Mode, Phase, SearchPage, SortKey, VolumeInfo, VolumeStatus, CATEGORY_COUNT};
use crate::query::{parse, Clock};
use crate::search::{merge, search};
use crate::settings::Settings;
use crate::volumes::{alloc_unit, capacity_free, cluster_size, default_selection, list_volumes, norm_letter, root_of, volume_now, volume_serial};
#[cfg(windows)]
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

/// Rows returned by `search` itself; the rest come through `page`.
pub const FIRST_PAGE: usize = 200;
const PROGRESS_MS: u64 = 100;
const CHANGED_MS: u64 = 500;
const RESCAN_SECS: u64 = 15 * 60;
#[cfg(windows)]
/// An MFT volume without a USN journal gets a new full pass this often.
const NO_JOURNAL_RESCAN_SECS: u64 = 10 * 60;
#[cfg(windows)]
/// After the scan, the end of the journal before it is replayed (what NTFS may not have written yet).
const REPLAY_BYTES: i64 = 1 << 20;
#[cfg(windows)]
/// Folders unknown to the index are read up to this many levels up.
const PARENT_ROUNDS: usize = 8;
/// A journal lost within this long of being followed waits this long before the new full pass. Walked volumes
/// wait this long after losing changes before walking again (a burst that overflows the watcher is usually
/// not over yet).
const LOST_PAUSE_SECS: u64 = 60;
/// The indexes are saved this often (and when the app closes).
const SAVE_SECS: u64 = 10 * 60;
/// A selected volume that is not there (a drive not mounted yet, a USB disk out) is looked for this often.
const MISSING_RETRY_SECS: u64 = 60;
/// An index is compacted only after the window has been unfocused this long (and nothing is marked).
const COMPACT_IDLE_SECS: u64 = 120;
/// How often `housekeeping` checks whether an index needs compacting.
const COMPACT_CHECK_SECS: u64 = 15;

/// How following a walked volume ended.
enum Live {
    /// The volume was stopped.
    Stopped,
    /// A new full pass: changes were lost, or it is a cloud drive's time.
    Again,
}

/// How a fast-mode pass ended.
#[cfg(windows)]
enum Pass {
    /// The journal was lost, or there is none: a new full pass.
    Again,
    /// The volume was stopped (or its live changes cannot go on).
    Done,
    /// The MFT cannot be read: the volume is walked instead.
    Failed(MftError),
}

/// Receives the engine's events (the Tauri side emits them to the window).
pub trait Sink: Send + Sync {
    fn progress(&self, s: &VolumeStatus);
    /// Entries of the volume changed (ids kept).
    fn changed(&self, letter: &str);
    /// The volume's whole index was replaced: rows kept from before read `deleted`, views start over.
    fn reset(&self, letter: &str);
}

/// Lets an event through at most once per interval.
pub struct Throttle {
    interval: u64,
    last: Option<u64>,
}

impl Throttle {
    pub fn new(ms: u64) -> Self {
        Throttle { interval: ms, last: None }
    }
    pub fn ready(&mut self, now_ms: u64) -> bool {
        match self.last {
            Some(l) if now_ms < l.saturating_add(self.interval) => false,
            _ => {
                self.last = Some(now_ms);
                true
            }
        }
    }
}

struct Run {
    cancel: Arc<AtomicBool>,
}

/// What the installed index came from, for its snapshot's header.
struct Source {
    mode: Mode,
    /// MFT mode, journal followed: its id and the USN the index has every change up to (the watcher keeps
    /// it current).
    journal: Option<(u64, Arc<AtomicI64>)>,
}

/// An index as last saved or loaded: one that still matches is not written again.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Mark {
    epoch: u64,
    change: u64,
    journal: Option<JournalState>,
}

/// Every epoch of every volume comes from this one counter, so an epoch never repeats during the process's life:
/// a volume deselected and selected again cannot be mistaken for its old self by the tab cache or by the rows
/// a search kept (`rows_of`).
fn next_epoch() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::SeqCst)
}

struct Vol {
    pos: u32,
    letter: String,
    root: PathBuf,
    root_name: String,
    cloud: bool,
    /// Names the saved index (`volume_serial`).
    serial: u32,
    active: AtomicBool,
    index: RwLock<Option<Index>>,
    /// Goes up every time `index` gets a whole new index; only changed under the index's write lock.
    epoch: AtomicU64,
    /// Locked after `index` when both are taken, never the other way round.
    source: Mutex<Source>,
    saved: Mutex<Option<Mark>>,
    status: Mutex<VolumeStatus>,
    run: Mutex<Run>,
    /// Its root was not there (`set_missing`): `retry_missing` starts it again when it is.
    missing: AtomicBool,
}

struct LastSearch {
    gen: u64,
    hits: Arc<Vec<(u32, EntryId)>>,
    /// The epoch of each volume's index the hits came from, by volume `pos`.
    epochs: Arc<Vec<(u32, u64)>>,
}

pub struct Engine {
    data_dir: PathBuf,
    sink: Arc<dyn Sink>,
    elevated: bool,
    first_run: AtomicBool,
    selected: Mutex<Vec<String>>,
    vols: Mutex<Vec<Arc<Vol>>>,
    gen: AtomicU64,
    last: Mutex<LastSearch>,
    /// `--bench <file>` / `ALPHADISK_BENCH`: one JSON line per indexed volume.
    bench: Mutex<Option<PathBuf>>,
    /// Set by `shutdown`: the periodic save stops.
    closing: AtomicBool,
    /// One save at a time (the periodic one and the one at exit write the same files).
    saving: Mutex<()>,
    /// Cloud drives are walked again this often (milliseconds; shorter in tests).
    rescan_ms: AtomicU64,
    /// Since when the window has been unfocused; `None` while it has the focus (it starts focused).
    unfocused_since: Mutex<Option<Instant>>,
    /// The window has something marked: no compaction then (it would drop the marks).
    marked: AtomicBool,
    /// Unfocused time before a compaction (milliseconds; shorter in tests).
    idle_ms: AtomicU64,
    /// Tests: runs between building a compacted copy and swapping it in (to change the index meanwhile).
    #[cfg(test)]
    before_swap: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    /// Tests: volumes wait before their scan (after loading their saved index) while this is set.
    #[cfg(test)]
    hold_scans: AtomicBool,
    /// Tests: the folder watchers' changes are dropped while this is set (a drive that does not report them).
    #[cfg(test)]
    mute_watch: AtomicBool,
    /// Tests: a walked volume waits between its walk and installing the new index while this is set, and says
    /// so in `install_held`.
    #[cfg(test)]
    hold_installs: AtomicBool,
    #[cfg(test)]
    install_held: AtomicBool,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn read<T>(l: &RwLock<T>) -> std::sync::RwLockReadGuard<'_, T> {
    l.read().unwrap_or_else(|e| e.into_inner())
}

fn write<T>(l: &RwLock<T>) -> std::sync::RwLockWriteGuard<'_, T> {
    l.write().unwrap_or_else(|e| e.into_inner())
}

/// System time plus the local offset from UTC in seconds, DST included (`localtime_r`'s `tm_gmtoff`).
#[cfg(not(windows))]
pub(crate) fn system_clock() -> Clock {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    // SAFETY: a zeroed `tm` is a valid out buffer and `t` lives through the call.
    let off = unsafe {
        let t = now as libc::time_t;
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&t, &mut tm).is_null() {
            0
        } else {
            tm.tm_gmtoff as i32
        }
    };
    Clock { now, utc_offset_secs: off }
}

/// What this process holds that is its own (`RssAnon` + `VmSwap` of `/proc/self/status`): the Linux side of
/// Windows' `PrivateUsage`.
#[cfg(not(windows))]
fn private_bytes() -> u64 {
    let text = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let kb = |key: &str| text.lines().find_map(|l| l.strip_prefix(key)).and_then(|v| v.trim().trim_end_matches("kB").trim().parse::<u64>().ok()).unwrap_or(0);
    (kb("RssAnon:") + kb("VmSwap:")) * 1024
}

/// System time plus the local offset from UTC in seconds, DST included.
#[cfg(windows)]
pub(crate) fn system_clock() -> Clock {
    use windows_sys::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    // SAFETY: a zeroed TIME_ZONE_INFORMATION is a valid out buffer.
    let (id, tz) = unsafe {
        let mut tz: TIME_ZONE_INFORMATION = std::mem::zeroed();
        (GetTimeZoneInformation(&mut tz), tz)
    };
    let extra = match id {
        1 => tz.StandardBias, // TIME_ZONE_ID_STANDARD
        2 => tz.DaylightBias, // TIME_ZONE_ID_DAYLIGHT
        _ => 0,
    };
    Clock { now, utc_offset_secs: -((tz.Bias + extra) * 60) }
}

/// What this process has committed (`PrivateUsage`): with the page file off, what counts against the limit.
#[cfg(windows)]
fn private_bytes() -> u64 {
    use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    // SAFETY: a zeroed counters struct of the size given is a valid out buffer.
    unsafe {
        let mut c: PROCESS_MEMORY_COUNTERS_EX = std::mem::zeroed();
        c.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        if K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c as *mut _ as *mut PROCESS_MEMORY_COUNTERS, c.cb) == 0 {
            return 0;
        }
        c.PrivateUsage as u64
    }
}

fn root_name_of(root: &Path) -> String {
    // `C:\` → `C:`, `/home/` → `/home`, and `/` → `` (the Unix root, like `Index::new`).
    root.to_string_lossy().trim_end_matches(['\\', '/']).to_string()
}

/// Row for `id`. Never panics: deleted ids give a `deleted` row (ids are never reused) and ids out of
/// range give `None`.
fn entry_row(idx: &Index, vol: &Vol, id: EntryId) -> Option<EntryRow> {
    if id as usize >= idx.len() {
        return None;
    }
    let is_dir = idx.is_dir(id);
    let (size, alloc, cat) = if is_dir {
        let t = idx.subtree(id);
        let dominant = t.by_cat.iter().enumerate().filter(|(_, &b)| b > 0).max_by_key(|(_, &b)| b).map(|(i, _)| i as u8);
        (t.size, t.alloc, dominant.unwrap_or(idx.category(id) as u8))
    } else {
        (idx.size(id), idx.alloc(id), idx.category(id) as u8)
    };
    Some(EntryRow {
        key: ((vol.pos as u64) << 32) | id as u64,
        id,
        // The root row is named as its path: `C:`, `/home`, and `/` for the Unix root (whose root name is empty).
        name: if id == ROOT { idx.path(ROOT) } else { idx.name(id).to_string() },
        dir: if id == ROOT { String::new() } else { idx.path(idx.parent(id)) },
        is_dir,
        size,
        alloc,
        mtime: idx.mtime(id),
        cat,
        volume: vol.letter.clone(),
        cloud: vol.cloud,
        deleted: !idx.is_live(id),
    })
}

/// Row for an id of an index that was replaced since it was found: deleted, and nothing in it comes from
/// the index there is now (its ids are other files).
fn gone_row(vol: &Vol, id: EntryId) -> EntryRow {
    EntryRow {
        key: ((vol.pos as u64) << 32) | id as u64,
        id,
        name: String::new(),
        dir: String::new(),
        is_dir: false,
        size: 0,
        alloc: 0,
        mtime: 0,
        cat: Category::Other as u8,
        volume: vol.letter.clone(),
        cloud: vol.cloud,
        deleted: true,
    }
}

/// Fast mode (the MFT) needs admin, NTFS and a local volume; everything else is walked.
/// Linux has no fast mode (an NTFS disk there is walked like any other).
pub fn pick_mode(elevated: bool, fs: &str, cloud: bool) -> Mode {
    if cfg!(windows) && elevated && !cloud && fs.eq_ignore_ascii_case("NTFS") {
        Mode::Mft
    } else {
        Mode::Walk
    }
}

fn mode_name(m: Mode) -> &'static str {
    match m {
        Mode::Mft => "mft",
        Mode::Walk => "walk",
    }
}

impl Engine {
    /// Where benchmark lines go (`None`: nowhere).
    pub fn set_bench(&self, path: Option<PathBuf>) {
        *lock(&self.bench) = path;
    }

    /// Appends `{event, ms, files, heapBytes, privateBytes}` to the benchmark log, if there is one.
    fn bench(&self, event: &str, ms: u64, files: u64, heap_bytes: usize) {
        self.bench_line(serde_json::json!({ "event": event, "ms": ms, "files": files, "heapBytes": heap_bytes, "privateBytes": private_bytes() }));
    }

    /// A timing line for work the tabs do (`files`: entries of the index it ran over).
    pub fn bench_event(&self, event: &str, ms: u64, files: u64) {
        self.bench_line(serde_json::json!({ "event": event, "ms": ms, "files": files }));
    }

    /// `bench` plus `bytes` (the size of a saved index).
    fn bench_bytes(&self, event: &str, ms: u64, files: u64, heap_bytes: usize, bytes: u64) {
        self.bench_line(serde_json::json!({ "event": event, "ms": ms, "files": files, "heapBytes": heap_bytes, "bytes": bytes, "privateBytes": private_bytes() }));
    }

    fn bench_line(&self, line: serde_json::Value) {
        use std::io::Write;
        let Some(path) = lock(&self.bench).clone() else { return };
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = writeln!(f, "{line}");
        }
    }

    pub fn new(data_dir: PathBuf, sink: Arc<dyn Sink>, elevated: bool) -> Arc<Self> {
        let settings = Settings::load(&data_dir);
        Arc::new(Engine {
            data_dir,
            sink,
            elevated,
            first_run: AtomicBool::new(!settings.first_run_done),
            selected: Mutex::new(Vec::new()),
            vols: Mutex::new(Vec::new()),
            gen: AtomicU64::new(0),
            last: Mutex::new(LastSearch { gen: 0, hits: Arc::new(Vec::new()), epochs: Arc::new(Vec::new()) }),
            bench: Mutex::new(None),
            closing: AtomicBool::new(false),
            saving: Mutex::new(()),
            rescan_ms: AtomicU64::new(RESCAN_SECS * 1000),
            unfocused_since: Mutex::new(None),
            marked: AtomicBool::new(false),
            idle_ms: AtomicU64::new(COMPACT_IDLE_SECS * 1000),
            #[cfg(test)]
            before_swap: Mutex::new(None),
            #[cfg(test)]
            hold_scans: AtomicBool::new(false),
            #[cfg(test)]
            mute_watch: AtomicBool::new(false),
            #[cfg(test)]
            hold_installs: AtomicBool::new(false),
            #[cfg(test)]
            install_held: AtomicBool::new(false),
        })
    }

    /// Starts the volumes of `settings.json`. On the first run nothing is indexed: the default selection
    /// is only preselected for the drive picker, whose «Empezar» calls `set_volumes`.
    pub fn start(self: &Arc<Self>) {
        let settings = Settings::load(&self.data_dir);
        if settings.first_run_done {
            self.apply_selection(settings.volumes);
        } else {
            *lock(&self.selected) = default_selection(&list_volumes());
        }
        let me = self.clone();
        std::thread::spawn(move || me.housekeeping());
    }

    /// The 1 s tick `start` launches, until `shutdown`: saves the indexes every `SAVE_SECS` and looks for the
    /// missing volumes every `MISSING_RETRY_SECS`.
    fn housekeeping(self: Arc<Self>) {
        let mut tick: u64 = 0;
        loop {
            std::thread::sleep(Duration::from_secs(1));
            if self.closing.load(Ordering::Relaxed) {
                return;
            }
            tick += 1;
            if tick % MISSING_RETRY_SECS == 0 {
                self.retry_missing();
            }
            if tick % COMPACT_CHECK_SECS == 0 {
                self.compact_if_idle();
            }
            if tick % SAVE_SECS == 0 {
                self.save_snapshots();
            }
        }
    }

    /// The window got or lost the focus (`WindowEvent::Focused`).
    pub fn set_focused(&self, focused: bool) {
        let mut since = lock(&self.unfocused_since);
        if focused {
            *since = None;
        } else if since.is_none() {
            *since = Some(Instant::now());
        }
    }

    /// The window has something marked (`any`) or nothing.
    pub fn set_marked(&self, any: bool) {
        self.marked.store(any, Ordering::SeqCst);
    }

    /// Compacts every index that needs it (`Index::needs_compaction`), only while nobody is using the window: it
    /// has been unfocused for `idle_ms` and nothing is marked, and only volumes with no pass running (`Ready`).
    /// The copy is built under the read lock (searches go on) and swapped in under the write lock as a new epoch,
    /// unless the index changed meanwhile: then the copy is dropped and the next check tries again. Returns how
    /// many were compacted.
    pub(crate) fn compact_if_idle(&self) -> usize {
        let idle = lock(&self.unfocused_since).is_some_and(|t| t.elapsed().as_millis() as u64 >= self.idle_ms.load(Ordering::Relaxed));
        if !idle || self.marked.load(Ordering::SeqCst) {
            return 0;
        }
        let mut done = 0;
        for v in self.active_vols() {
            if lock(&v.status).phase != Phase::Ready {
                continue;
            }
            let started = Instant::now();
            let (copy, epoch, change, tombstones, dead) = {
                let g = read(&v.index);
                let Some(idx) = g.as_ref() else { continue };
                if !idx.needs_compaction() {
                    continue;
                }
                let (epoch, change) = (v.epoch.load(Ordering::SeqCst), idx.change_count());
                match idx.compacted() {
                    Ok(c) => (c, epoch, change, idx.tombstones(), idx.dead_bytes()),
                    Err(e) => {
                        self.bench(&format!("compact failed {} ({e})", v.letter), started.elapsed().as_millis() as u64, 0, 0);
                        continue;
                    }
                }
            };
            #[cfg(test)]
            if let Some(f) = lock(&self.before_swap).take() {
                f();
            }
            let (files, heap) = (copy.subtree(ROOT).files, copy.heap_bytes());
            let old = {
                let mut g = write(&v.index);
                let same = v.epoch.load(Ordering::SeqCst) == epoch && g.as_ref().is_some_and(|i| i.change_count() == change);
                if !same {
                    continue;
                }
                v.epoch.store(next_epoch(), Ordering::SeqCst);
                g.replace(copy)
            };
            // The old index is freed outside the lock.
            drop(old);
            self.sink.reset(&v.letter);
            self.bench(&format!("compact {}: - {tombstones} tombstones, {dead} dead bytes", v.letter), started.elapsed().as_millis() as u64, files, heap);
            done += 1;
        }
        done
    }

    /// The volume's root is not there (a drive not mounted, a folder gone): Error «no disponible», never up to
    /// date. An index on screen stays, marked `stale`. `retry_missing` looks for it again.
    fn set_missing(&self, vol: &Vol) {
        vol.missing.store(true, Ordering::SeqCst);
        let shown = read(&vol.index).is_some();
        let s = self.update(vol, |s| {
            s.phase = Phase::Error;
            s.error = Some("no disponible".to_string());
            s.up_to_date = false;
            s.stale = shown;
        });
        self.sink.progress(&s);
    }

    /// Every missing volume that is there now starts again from scratch (`add_volume`), with its info read anew:
    /// serial (which names its saved index), whether it is a cloud drive, and so its mode. Its index, if it had
    /// one, is saved first, and the window is told its rows are gone (`reset`). A volume's own root (`X:\`, or a
    /// mount point on Linux: `root_of` its name) must be among the mounted volumes and still selected (an
    /// unmounted mount point can leave its empty folder behind); any other root (a folder, in tests) is there
    /// when the folder exists. Returns how many started.
    pub(crate) fn retry_missing(self: &Arc<Self>) -> usize {
        let missing: Vec<Arc<Vol>> = self.active_vols().into_iter().filter(|v| v.missing.load(Ordering::SeqCst)).collect();
        if missing.is_empty() {
            return 0;
        }
        let known = list_volumes();
        let selected = lock(&self.selected).clone();
        let mut started = 0;
        for v in missing {
            let drive_root = v.root == root_of(&v.letter);
            let (cloud, mode) = if drive_root {
                if !selected.iter().any(|s| norm_letter(s) == v.letter) {
                    continue;
                }
                let Some((cloud, fs)) = volume_now(&known, &v.letter) else { continue };
                (cloud, pick_mode(self.elevated, &fs, cloud))
            } else {
                if !v.root.is_dir() {
                    continue;
                }
                (v.cloud, lock(&v.status).mode)
            };
            let had_index = read(&v.index).is_some();
            if had_index {
                self.save_volume(&v);
            }
            self.add_volume(&v.letter, v.root.clone(), cloud, mode);
            if had_index {
                self.sink.reset(&v.letter);
            }
            started += 1;
        }
        started
    }

    /// Tests: the volume's root went away while it was indexed (its thread stops, the index stays).
    #[cfg(test)]
    pub(crate) fn lose_for_test(&self, letter: &str) {
        let v = self.find_active(letter).expect("an active volume");
        lock(&v.run).cancel.store(true, Ordering::Relaxed);
        self.set_missing(&v);
    }

    pub fn volumes(&self) -> Vec<VolumeInfo> {
        let sel = lock(&self.selected).clone();
        let mut v = list_volumes();
        for x in &mut v {
            x.selected = sel.iter().any(|s| s.eq_ignore_ascii_case(&x.letter));
        }
        v
    }

    pub fn set_volumes(self: &Arc<Self>, letters: Vec<String>) {
        let letters = self.apply_selection(letters);
        self.first_run.store(false, Ordering::Relaxed);
        let _ = Settings { volumes: letters, first_run_done: true }.save(&self.data_dir);
    }

    fn apply_selection(self: &Arc<Self>, letters: Vec<String>) -> Vec<String> {
        let mut want: Vec<String> = Vec::new();
        for l in letters {
            let l = norm_letter(&l);
            if !l.is_empty() && !want.contains(&l) {
                want.push(l);
            }
        }
        *lock(&self.selected) = want.clone();
        for v in self.active_vols() {
            if !want.contains(&norm_letter(&v.letter)) {
                Self::stop(&v);
            }
        }
        let known = list_volumes();
        for l in &want {
            if self.find_active(l).is_none() {
                let info = known.iter().find(|k| k.letter.eq_ignore_ascii_case(l));
                let cloud = info.is_some_and(|k| k.cloud);
                let mode = pick_mode(self.elevated, info.map_or("", |k| k.fs.as_str()), cloud);
                self.add_volume(l, root_of(l), cloud, mode);
            }
        }
        want
    }

    pub fn status(&self) -> AppStatus {
        let volumes = self.active_vols().iter().map(|v| lock(&v.status).clone()).collect();
        AppStatus { elevated: self.elevated, first_run: self.first_run.load(Ordering::Relaxed), volumes }
    }

    fn active_vols(&self) -> Vec<Arc<Vol>> {
        lock(&self.vols).iter().filter(|v| v.active.load(Ordering::Relaxed)).cloned().collect()
    }

    fn find_active(&self, letter: &str) -> Option<Arc<Vol>> {
        self.active_vols().into_iter().find(|v| v.letter.eq_ignore_ascii_case(letter))
    }

    pub fn with_index<R>(&self, letter: &str, f: impl FnOnce(&Index) -> R) -> Option<R> {
        let v = self.find_active(letter)?;
        let g = read(&v.index);
        g.as_ref().map(f)
    }

    /// The volume's index with its epoch (it goes up when the whole index is replaced), read together.
    pub fn with_index_epoch<R>(&self, letter: &str, f: impl FnOnce(&Index, u64) -> R) -> Option<R> {
        let v = self.find_active(letter)?;
        let g = read(&v.index);
        let epoch = v.epoch.load(Ordering::SeqCst);
        g.as_ref().map(|idx| f(idx, epoch))
    }

    /// The volume's index and its epoch, plus `rows`, which builds the rows of ids of that same index. This
    /// is the only way a command gets rows for ids: the ids and their rows come from one read guard, so an
    /// index replaced in between can never turn them into other files. `rows` takes no lock (a second read
    /// lock of the same index while a writer waits would deadlock), so never call `with_index*` inside `f`.
    pub fn with_index_rows<R>(&self, letter: &str, f: impl FnOnce(&Index, u64, &dyn Fn(&[EntryId]) -> Vec<EntryRow>) -> R) -> Option<R> {
        let v = self.find_active(letter)?;
        let g = read(&v.index);
        let idx = g.as_ref()?;
        let epoch = v.epoch.load(Ordering::SeqCst);
        let rows = |ids: &[EntryId]| ids.iter().filter_map(|&id| entry_row(idx, &v, id)).collect();
        Some(f(idx, epoch, &rows))
    }

    /// Rows of `hits`, found in the indexes of `epochs`: an id of an index replaced since then is a gone row.
    fn rows_of(&self, hits: &[(u32, EntryId)], epochs: &[(u32, u64)]) -> Vec<EntryRow> {
        let vols = lock(&self.vols).clone();
        hits.iter()
            .filter_map(|&(pos, id)| {
                let v = vols.get(pos as usize)?;
                let g = read(&v.index);
                let idx = g.as_ref()?;
                let found_in = epochs.iter().find(|e| e.0 == pos).map(|e| e.1);
                if found_in != Some(v.epoch.load(Ordering::SeqCst)) {
                    return Some(gone_row(v, id));
                }
                entry_row(idx, v, id)
            })
            .collect()
    }

    /// Bumps the generation (cancelling the previous search), searches every active volume and keeps
    /// the ids for `page`. Returns the first rows.
    ///
    /// Lock order: this is the only place that holds several volumes' index locks at once, always for reading
    /// and taken in ascending slot order (`active_vols` is in slot order). No writer holds one index lock while
    /// it waits for another, so this cannot deadlock.
    pub fn search(&self, q: &str, sort: SortKey) -> SearchPage {
        let gen = self.gen.fetch_add(1, Ordering::SeqCst) + 1;
        let query = parse(q, &system_clock());
        let cancelled = || self.gen.load(Ordering::SeqCst) != gen;
        let empty = SearchPage { gen, total: 0, rows: Vec::new() };
        let vols = self.active_vols();
        let guards: Vec<_> = vols.iter().map(|v| read(&v.index)).collect();
        let mut per: Vec<(u32, &Index, Vec<EntryId>)> = Vec::new();
        let mut epochs: Vec<(u32, u64)> = Vec::new();
        for (v, g) in vols.iter().zip(&guards) {
            let Some(idx) = g.as_ref() else { continue };
            // Read under the same lock as the ids: they belong to this epoch's index.
            epochs.push((v.pos, v.epoch.load(Ordering::SeqCst)));
            match search(idx, &query, sort, &cancelled) {
                None => return empty,
                Some(ids) if !ids.is_empty() => per.push((v.pos, idx, ids)),
                Some(_) => {}
            }
        }
        let Some(hits) = merge(&per, &query, sort, &cancelled) else { return empty };
        if cancelled() {
            return empty;
        }
        // The first rows from the same guards as the hits.
        let first: Vec<EntryRow> = hits[..hits.len().min(FIRST_PAGE)]
            .iter()
            .filter_map(|&(pos, id)| {
                let i = vols.iter().position(|v| v.pos == pos)?;
                entry_row(guards[i].as_ref()?, &vols[i], id)
            })
            .collect();
        drop(per);
        drop(guards);
        let total = hits.len() as u64;
        let mut last = lock(&self.last);
        if self.gen.load(Ordering::SeqCst) == gen {
            *last = LastSearch { gen, hits: Arc::new(hits), epochs: Arc::new(epochs) };
        }
        SearchPage { gen, total, rows: first }
    }

    /// Rows `offset..offset+limit` of the last search; empty when `gen` is not the current one.
    pub fn page(&self, gen: u64, offset: usize, limit: usize) -> Vec<EntryRow> {
        let (hits, epochs) = {
            let last = lock(&self.last);
            if last.gen != gen || self.gen.load(Ordering::SeqCst) != gen {
                return Vec::new();
            }
            (last.hits.clone(), last.epochs.clone())
        };
        let start = offset.min(hits.len());
        self.rows_of(&hits[start..start.saturating_add(limit).min(hits.len())], &epochs)
    }

    /// Cancels every scan and watcher (each ends within ~100 ms) and saves the indexes that changed (blocking).
    pub fn shutdown(&self) {
        self.closing.store(true, Ordering::Relaxed);
        for v in lock(&self.vols).iter() {
            lock(&v.run).cancel.store(true, Ordering::Relaxed);
        }
        // Cancelled first: nothing replaces an index while it is written.
        self.save_snapshots();
    }

    fn snapshot_path(&self, serial: u32) -> PathBuf {
        self.data_dir.join("index").join(format!("{serial:08x}.bin"))
    }

    /// Writes the index of every active volume that changed since it was last saved or loaded (blocking).
    pub fn save_snapshots(&self) {
        let _one = lock(&self.saving);
        for v in self.active_vols() {
            self.save_volume(&v);
        }
    }

    /// Saves under the read lock: searches go on, live changes wait for the write to end.
    fn save_volume(&self, vol: &Vol) {
        let t = Instant::now();
        let g = read(&vol.index);
        let Some(idx) = g.as_ref() else { return };
        let (header, mark) = {
            let src = lock(&vol.source);
            // Read under the index lock: the watcher stores its position after applying, so the position
            // is never ahead of the index (at worst a batch already in is applied again, which changes nothing).
            let journal = src.journal.as_ref().map(|(id, at)| JournalState { journal_id: *id, next_usn: at.load(Ordering::SeqCst) });
            (SnapshotHeader::new(vol.serial, src.mode, journal), Mark { epoch: vol.epoch.load(Ordering::SeqCst), change: idx.change_count(), journal })
        };
        if lock(&vol.saved).as_ref() == Some(&mark) {
            return;
        }
        let path = self.snapshot_path(vol.serial);
        let saved = snapshot::save(&path, &header, idx);
        let (files, heap) = (idx.subtree(ROOT).files, idx.heap_bytes());
        drop(g);
        let ms = t.elapsed().as_millis() as u64;
        match saved {
            Ok(()) => {
                *lock(&vol.saved) = Some(mark);
                let bytes = std::fs::metadata(&path).map_or(0, |m| m.len());
                self.bench_bytes(&format!("snapshot save {}", vol.letter), ms, files, heap, bytes);
            }
            Err(e) => self.bench(&format!("snapshot save failed {} ({e})", vol.letter), ms, files, heap),
        }
    }

    fn stop(v: &Arc<Vol>) {
        v.active.store(false, Ordering::Relaxed);
        // The volume's thread drops its watcher when it sees this.
        lock(&v.run).cancel.store(true, Ordering::Relaxed);
        *write(&v.index) = None;
    }

    /// Indexes `root` under `letter` (walk mode). The root name is the path without the trailing backslash.
    pub fn add_root(self: &Arc<Self>, letter: &str, root: PathBuf, cloud: bool) {
        self.add_volume(letter, root, cloud, Mode::Walk);
    }

    /// Indexes `root` under `letter` in `mode`; an MFT volume that cannot be read is walked instead.
    fn add_volume(self: &Arc<Self>, letter: &str, root: PathBuf, cloud: bool, mode: Mode) {
        let letter = norm_letter(letter);
        if let Some(old) = self.find_active(&letter) {
            Self::stop(&old);
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let vol = {
            let mut vols = lock(&self.vols);
            let (capacity, free) = capacity_free(&root.to_string_lossy());
            let vol = Arc::new(Vol {
                pos: vols.len() as u32,
                letter: letter.clone(),
                root_name: root_name_of(&root),
                serial: volume_serial(&root),
                root,
                cloud,
                active: AtomicBool::new(true),
                index: RwLock::new(None),
                epoch: AtomicU64::new(next_epoch()),
                source: Mutex::new(Source { mode, journal: None }),
                saved: Mutex::new(None),
                status: Mutex::new(VolumeStatus {
                    letter,
                    mode,
                    phase: Phase::Scanning,
                    files: 0,
                    bytes: 0,
                    by_cat: [0; CATEGORY_COUNT],
                    capacity,
                    free,
                    up_to_date: false,
                    stale: false,
                    error: None,
                }),
                run: Mutex::new(Run { cancel: cancel.clone() }),
                missing: AtomicBool::new(false),
            });
            vols.push(vol.clone());
            vol
        };
        let first = lock(&vol.status).clone();
        self.sink.progress(&first);
        let me = self.clone();
        std::thread::spawn(move || me.run_volume(vol, cancel));
    }

    /// Updates the status and returns a copy with fresh capacity/free.
    fn update(&self, v: &Vol, f: impl FnOnce(&mut VolumeStatus)) -> VolumeStatus {
        let mut s = lock(&v.status);
        f(&mut s);
        let (c, fr) = capacity_free(&v.root.to_string_lossy());
        if c > 0 {
            s.capacity = c;
            s.free = fr;
        }
        s.clone()
    }

    fn non_cloud_settled(&self) -> bool {
        self.active_vols().iter().filter(|v| !v.cloud).all(|v| matches!(lock(&v.status).phase, Phase::Ready | Phase::Error))
    }

    fn run_volume(self: Arc<Self>, vol: Arc<Vol>, cancel: Arc<AtomicBool>) {
        // Not there (a drive not mounted yet): nothing is loaded, since its serial cannot be read either.
        if !vol.root.exists() {
            self.set_missing(&vol);
            return;
        }
        // The saved index goes on screen first, before anything is read from the volume.
        #[cfg_attr(not(windows), allow(unused_mut, unused_variables))]
        let mut saved = self.load_snapshot(&vol, &cancel);
        #[cfg(test)]
        while self.hold_scans.load(Ordering::SeqCst) && !cancel.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(10));
        }
        if vol.cloud {
            // Cloud drives go after the local ones, at background priority (this thread and the walk's pool).
            set_background(true);
            while !cancel.load(Ordering::Relaxed) && !self.non_cloud_settled() {
                std::thread::sleep(Duration::from_millis(200));
            }
        }
        let mut walks = 0u32;
        loop {
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            let started = Instant::now();
            let throttle = Mutex::new(Throttle::new(PROGRESS_MS));
            let on_progress = |p: ScanProgress| {
                // While an index is on screen (a saved one, or the one this pass replaces) its totals stay.
                if read(&vol.index).is_some() {
                    return;
                }
                let s = self.update(&vol, |s| {
                    s.files = p.files;
                    s.bytes = p.bytes;
                    s.by_cat = p.by_cat;
                });
                if lock(&throttle).ready(started.elapsed().as_millis() as u64) {
                    self.sink.progress(&s);
                }
            };
            // Copied out first: the status lock must not be held while scanning (progress takes it).
            #[cfg_attr(not(windows), allow(unused_variables))]
            let mode = lock(&vol.status).mode;
            // Linux never picks the MFT (`pick_mode`): every volume is walked.
            #[cfg(windows)]
            if mode == Mode::Mft {
                match self.mft_pass(&vol, &cancel, &on_progress, started, saved.take()) {
                    Pass::Again => continue,
                    Pass::Done => return,
                    Pass::Failed(e) => {
                        // No MFT after all (not admin, not NTFS, unreadable): this volume is walked from now on.
                        self.bench(&format!("mft failed {} ({e})", vol.letter), started.elapsed().as_millis() as u64, 0, 0);
                        let shown = read(&vol.index).is_some();
                        let s = self.update(&vol, |s| {
                            s.mode = Mode::Walk;
                            if !shown {
                                s.files = 0;
                                s.bytes = 0;
                                s.by_cat = [0; CATEGORY_COUNT];
                            }
                        });
                        self.sink.progress(&s);
                    }
                }
            }
            self.scanning(&vol);
            // The watcher starts before the walk: what changes while the folders are read waits in the channel
            // and goes into the new index right after it is installed (a change the walk already saw changes
            // nothing, `apply_path_changes` looks at the disk).
            let (tx, rx) = mpsc::channel::<WalkEvent>();
            let watcher = watch_walk(vol.root.clone(), move |ev| {
                let _ = tx.send(ev);
            });
            // A new pass over a volume already indexed (changes were lost) runs at background priority, like
            // every pass of a cloud drive.
            let background = vol.cloud || walks > 0;
            if background && !vol.cloud {
                set_background(true);
            }
            let scanned = scan_walk(&vol.root, &vol.root_name, alloc_unit(cluster_size(&vol.root), vol.cloud), background, vol.cloud, &on_progress, &cancel);
            if background && !vol.cloud {
                set_background(false);
            }
            walks += 1;
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            #[cfg(test)]
            {
                self.install_held.store(self.hold_installs.load(Ordering::SeqCst), Ordering::SeqCst);
                while self.hold_installs.load(Ordering::SeqCst) && !cancel.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(10));
                }
                self.install_held.store(false, Ordering::SeqCst);
            }
            let idx = match scanned {
                Ok(i) => i,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    self.set_missing(&vol);
                    return;
                }
                Err(e) => {
                    let s = self.update(&vol, |s| {
                        s.phase = Phase::Error;
                        s.error = Some(e.to_string());
                    });
                    self.sink.progress(&s);
                    return;
                }
            };
            if !self.install(&vol, &cancel, idx, started, watcher.is_ok(), None) {
                return;
            }
            let rescan = vol.cloud.then(|| Duration::from_millis(self.rescan_ms.load(Ordering::Relaxed)));
            match watcher {
                Ok(_watching) => match self.follow_walk(&vol, &cancel, &rx, rescan) {
                    Live::Stopped => return,
                    Live::Again => {}
                },
                // A cloud drive without live changes is only walked again.
                Err(_) if vol.cloud => {
                    if !Self::pause_for(&cancel, rescan.unwrap_or_default()) {
                        return;
                    }
                }
                // Linux: inotify could not watch every folder (the user's watch limit): the volume is walked
                // again every 15 minutes instead of following it live.
                #[cfg(not(windows))]
                Err(e) => {
                    self.bench(&format!("watch failed {} ({e})", vol.letter), 0, 0, 0);
                    if !Self::pause(&cancel, RESCAN_SECS) {
                        return;
                    }
                }
                #[cfg(windows)]
                Err(_) => return,
            }
        }
    }

    /// Reports a full pass starting.
    fn scanning(&self, vol: &Vol) {
        let s = self.update(vol, |s| {
            s.phase = Phase::Scanning;
            s.up_to_date = false;
            s.error = None;
        });
        self.sink.progress(&s);
    }

    /// Puts the volume's saved index in place when it has a valid one: searchable at once, not `up_to_date`
    /// until the journal catches it up (`CatchingUp`) or a new pass replaces it (`Scanning`). Returns its
    /// header; `None` (no file, damaged, saved for another volume or root) leaves the volume as it was.
    fn load_snapshot(&self, vol: &Vol, cancel: &AtomicBool) -> Option<SnapshotHeader> {
        let path = self.snapshot_path(vol.serial);
        let bytes = std::fs::metadata(&path).ok()?.len();
        let s = self.update(vol, |s| s.phase = Phase::Loading);
        self.sink.progress(&s);
        let t = Instant::now();
        let loaded = snapshot::load(&path).and_then(|(h, idx)| {
            if h.volume_serial != vol.serial || idx.root_name() != vol.root_name {
                return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "saved for another volume"));
            }
            Ok((h, idx))
        });
        let (h, idx) = match loaded {
            Ok(x) => x,
            Err(e) => {
                self.bench(&format!("snapshot rejected {} ({e})", vol.letter), t.elapsed().as_millis() as u64, 0, 0);
                let s = self.update(vol, |s| s.phase = Phase::Scanning);
                self.sink.progress(&s);
                return None;
            }
        };
        let (files, heap) = (idx.subtree(ROOT).files, idx.heap_bytes());
        {
            let mut g = write(&vol.index);
            if cancel.load(Ordering::Relaxed) || g.is_some() {
                return None;
            }
            *g = Some(idx);
            let epoch = next_epoch();
            vol.epoch.store(epoch, Ordering::SeqCst);
            // As saved: written again unchanged, it gives the same header.
            let journal = h.journal.map(|j| (j.journal_id, Arc::new(AtomicI64::new(j.next_usn))));
            *lock(&vol.source) = Source { mode: h.mode, journal };
            *lock(&vol.saved) = Some(Mark { epoch, change: 0, journal: h.journal });
        }
        self.bench_bytes(&format!("snapshot load {}", vol.letter), t.elapsed().as_millis() as u64, files, heap, bytes);
        // Whether the journal can really bring it up to date is known once the volume is open (`mft_pass`).
        let catching_up = lock(&vol.status).mode == Mode::Mft && h.mode == Mode::Mft && h.journal.is_some();
        let s = self.update(vol, |s| {
            Self::fill_from_index(s, vol);
            s.phase = if catching_up { Phase::CatchingUp } else { Phase::Scanning };
            s.up_to_date = false;
            s.stale = true;
        });
        self.sink.progress(&s);
        self.sink.changed(&vol.letter);
        Some(h)
    }

    /// Puts a freshly built index in place and reports the volume `Ready` (`up_to_date` when its changes are
    /// followed live), after the bench line. `journal`: the journal it follows and the position it has every
    /// change up to. Replacing an index (a saved one, or the previous pass's) starts a new epoch and tells the
    /// window to start over. False when the volume was stopped meanwhile.
    fn install(&self, vol: &Vol, cancel: &AtomicBool, idx: Index, started: Instant, live: bool, journal: Option<(u64, Arc<AtomicI64>)>) -> bool {
        let (files, heap) = (idx.subtree(ROOT).files, idx.heap_bytes());
        let mode = lock(&vol.status).mode;
        let old = {
            let mut g = write(&vol.index);
            if cancel.load(Ordering::Relaxed) {
                return false;
            }
            let old = g.replace(idx);
            vol.epoch.store(next_epoch(), Ordering::SeqCst);
            *lock(&vol.source) = Source { mode, journal };
            old
        };
        let replaced = old.is_some();
        drop(old); // freed outside the lock
        self.bench(&format!("index {} {}", vol.letter, mode_name(mode)), started.elapsed().as_millis() as u64, files, heap);
        let s = self.update(vol, |s| {
            Self::fill_from_index(s, vol);
            s.phase = Phase::Ready;
            s.up_to_date = live;
            s.stale = false;
        });
        self.sink.progress(&s); // the final Ready status is never throttled
        if replaced {
            self.sink.reset(&vol.letter);
        }
        true
    }

    /// Tests: replaces the volume's index with a new full pass, right now.
    #[cfg(all(test, feature = "tauri-app"))]
    pub(crate) fn rescan_for_test(&self, letter: &str) {
        let v = self.find_active(letter).expect("an active volume");
        let idx = scan_walk(&v.root, &v.root_name, alloc_unit(cluster_size(&v.root), v.cloud), false, v.cloud, &|_| {}, &AtomicBool::new(false)).expect("a pass");
        let cancel = lock(&v.run).cancel.clone();
        assert!(self.install(&v, &cancel, idx, Instant::now(), true, None));
    }

    /// Sleeps `d` in steps of 100 ms; false when the volume was stopped meanwhile.
    fn pause_for(cancel: &AtomicBool, d: Duration) -> bool {
        let until = Instant::now() + d;
        while Instant::now() < until {
            if cancel.load(Ordering::Relaxed) {
                return false;
            }
            std::thread::sleep(Duration::from_millis(100).min(until.saturating_duration_since(Instant::now())));
        }
        !cancel.load(Ordering::Relaxed)
    }

    /// Sleeps `secs` seconds, one at a time; false when the volume was stopped meanwhile.
    fn pause(cancel: &AtomicBool, secs: u64) -> bool {
        for _ in 0..secs {
            if cancel.load(Ordering::Relaxed) {
                return false;
            }
            std::thread::sleep(Duration::from_secs(1));
        }
        !cancel.load(Ordering::Relaxed)
    }

    #[cfg(windows)]
    /// Fast mode. A saved index the journal can bring up to date (`saved` with `LoadThenCatchUp`) is caught
    /// up from its position; otherwise the MFT is read and installed. Then the journal is followed until the
    /// volume is stopped (`Done`), the journal is lost or missing (`Again`), or the MFT cannot be read
    /// (`Failed`).
    fn mft_pass(self: &Arc<Self>, vol: &Arc<Vol>, cancel: &Arc<AtomicBool>, progress: &dyn Fn(ScanProgress), started: Instant, saved: Option<SnapshotHeader>) -> Pass {
        let opened = (|| -> Result<_, MftError> {
            let h = Arc::new(VolumeHandle::open(&vol.letter)?);
            let data = h.ntfs_data()?;
            Ok((h, data))
        })();
        let (h, data) = match opened {
            Ok(x) => x,
            Err(_) if cancel.load(Ordering::Relaxed) => return Pass::Done,
            Err(e) => return Pass::Failed(e),
        };
        // Taken before the scan: whatever changes while the MFT is read is replayed from here.
        let journal = query_journal(&h).unwrap_or_else(|e| {
            self.bench(&format!("usn unavailable {} ({e})", vol.letter), 0, 0, 0);
            None
        });
        if let StartupPlan::LoadThenCatchUp { from_usn } = startup_plan(saved.as_ref(), journal.as_ref(), Mode::Mft, vol.serial) {
            // The loaded index's own position (`load_snapshot`), so a save during the catch-up keeps its progress.
            let at = lock(&vol.source).journal.as_ref().map(|(_, at)| at.clone());
            if let (Some(live), Some(at)) = (journal, at) {
                let from = JournalState { journal_id: live.journal_id, next_usn: from_usn };
                return self.follow(vol, h, data.geometry(), from, at, cancel, Some(live.next_usn));
            }
        }
        self.scanning(vol);
        let mut reader = VolumeReader::new(h.clone(), data.bytes_per_sector);
        let (idx, meta) = match scan_mft(&mut reader, &vol.root_name, progress, cancel) {
            Ok(x) => x,
            Err(_) if cancel.load(Ordering::Relaxed) => return Pass::Done,
            Err(e) => return Pass::Failed(e),
        };
        let applied = journal.map(|j| Arc::new(AtomicI64::new(j.next_usn)));
        let followed = journal.zip(applied.clone()).map(|(j, at)| (j.journal_id, at));
        if !self.install(vol, cancel, idx, started, journal.is_some(), followed) {
            return Pass::Done;
        }
        let (Some(state), Some(at)) = (journal, applied) else {
            // No journal (it is never created): a new full pass every 10 minutes.
            return if Self::pause(cancel, NO_JOURNAL_RESCAN_SECS) { Pass::Again } else { Pass::Done };
        };
        let geo = meta.geometry;
        self.catch_up(vol, &h, &geo, &state, &meta);
        self.follow(vol, h, geo, state, at, cancel, None)
    }

    #[cfg(windows)]
    /// Follows the journal from `from`, reconciling what changed, until the volume is stopped (`Done`) or the
    /// journal is lost (`Again`: a new full pass). `at` is kept at the USN the index has every change up to
    /// (what a save writes). `catch_up_to`: a saved index being brought up to date; it is reported `Ready` and
    /// `up_to_date` once the journal is read up to there, and a journal lost before that means a full pass
    /// right away.
    #[allow(clippy::too_many_arguments)]
    fn follow(
        self: &Arc<Self>,
        vol: &Arc<Vol>,
        h: Arc<VolumeHandle>,
        geo: NtfsGeometry,
        from: JournalState,
        at: Arc<AtomicI64>,
        cancel: &Arc<AtomicBool>,
        catch_up_to: Option<i64>,
    ) -> Pass {
        let watched = Instant::now();
        let caught = Arc::new(AtomicBool::new(catch_up_to.is_none()));
        let (me, v, hh, pos, done) = (self.clone(), vol.clone(), h.clone(), at.clone(), caught.clone());
        let mut throttle = Throttle::new(CHANGED_MS);
        let mut pending = false;
        let mut records = 0u64;
        let apply = move |batch: Vec<Fresh>| {
            records += batch.len() as u64;
            if !batch.is_empty() && me.reconcile_usn(&v, &hh, &geo, batch) {
                pending = true;
            }
            // `pos` is where the reads before this one ended: once it reaches the target, all of it is in.
            if let Some(target) = catch_up_to.filter(|_| !done.load(Ordering::Relaxed)) {
                if pos.load(Ordering::SeqCst) >= target {
                    done.store(true, Ordering::Relaxed);
                    me.bench(&format!("usn resume {} - {records} changed records", v.letter), watched.elapsed().as_millis() as u64, records, 0);
                    pending = false;
                    let s = me.update(&v, |s| {
                        Self::fill_from_index(s, &v);
                        s.phase = Phase::Ready;
                        s.up_to_date = true;
                        s.stale = false;
                    });
                    me.sink.progress(&s);
                    me.sink.changed(&v.letter);
                    return;
                }
            }
            if pending && throttle.ready(watched.elapsed().as_millis() as u64) {
                pending = false;
                let s = me.update(&v, |s| Self::fill_from_index(s, &v));
                me.sink.progress(&s);
                me.sink.changed(&v.letter);
            }
        };
        match watch_usn(h, geo, from, cancel.clone(), at, apply).join() {
            Ok(UsnEnd::Cancelled) => Pass::Done,
            Ok(UsnEnd::Lost(e)) => {
                // Deleted, re-created or wrapped past where it was read: changes may have been missed.
                self.bench(&format!("usn lost {} ({e})", vol.letter), watched.elapsed().as_millis() as u64, 0, 0);
                // The index no longer follows the journal: saved from now on, it gets a full pass next time.
                lock(&vol.source).journal = None;
                let s = self.update(vol, |s| {
                    s.up_to_date = false;
                    s.stale = true;
                });
                self.sink.progress(&s);
                if !caught.load(Ordering::Relaxed) {
                    // A saved index the journal cannot bring up to date: a full pass replaces it now.
                    return Pass::Again;
                }
                // A journal that keeps failing does not cost a full pass every few seconds.
                let wait = if watched.elapsed() < Duration::from_secs(LOST_PAUSE_SECS) { LOST_PAUSE_SECS } else { 0 };
                if Self::pause(cancel, wait) {
                    Pass::Again
                } else {
                    Pass::Done
                }
            }
            Err(_) => {
                // The watcher panicked: this volume is no longer followed live (its index stays).
                lock(&vol.source).journal = None;
                let s = self.update(vol, |s| {
                    s.phase = Phase::Ready;
                    s.up_to_date = false;
                });
                self.sink.progress(&s);
                Pass::Done
            }
        }
    }

    #[cfg(windows)]
    /// Right after the scan: re-reads through NTFS the records it could not parse (written while it read
    /// them) and the files it put under the root because their folder was one of those, then replays the
    /// end of the journal before the scan (changes NTFS may not have written to the disk yet).
    fn catch_up(&self, vol: &Vol, h: &VolumeHandle, geo: &NtfsGeometry, state: &JournalState, meta: &MftMeta) {
        let t = Instant::now();
        let as_changed = |records: &[u64]| records.iter().map(|&r| (r, false)).collect::<Vec<_>>();
        let (damaged, unreadable) = gather_counted(h, geo, &as_changed(&meta.bad_records));
        let in_use = damaged.iter().filter(|f| f.rec.is_some()).count();
        let mut changed = self.reconcile_usn(vol, h, geo, damaged);
        // Their folders are in now: the files the scan put under the root go back in place.
        changed |= self.reconcile_usn(vol, h, geo, gather(h, geo, &as_changed(&meta.bad_children)));
        let replay = recent_changes(h, geo, state, REPLAY_BYTES);
        let replayed = replay.len();
        changed |= self.reconcile_usn(vol, h, geo, replay);
        let event = format!(
            "usn catch-up {} - {} damaged records ({} whole but not parsed), re-read: {in_use} in use, {unreadable} unreadable; \
             {} kept without runs; {} files under damaged folders; {replayed} recent changes",
            vol.letter,
            meta.bad_records.len(),
            meta.bad_in_use,
            meta.lost_runs,
            meta.bad_children.len()
        );
        self.bench(&event, t.elapsed().as_millis() as u64, in_use as u64, 0);
        if changed {
            let s = self.update(vol, |s| Self::fill_from_index(s, vol));
            self.sink.progress(&s);
            self.sink.changed(&vol.letter);
        }
    }

    #[cfg(windows)]
    /// Applies re-read records under the write lock. Folders the index does not know yet are read as well
    /// (up to `PARENT_ROUNDS` levels), and the names waiting for them under the root go back in place.
    fn reconcile_usn(&self, vol: &Vol, h: &VolumeHandle, geo: &NtfsGeometry, mut batch: Vec<Fresh>) -> bool {
        let mut changed = false;
        let mut tried: HashSet<u64> = HashSet::new();
        for _ in 0..PARENT_ROUNDS {
            if batch.is_empty() {
                break;
            }
            let (c, missing) = {
                let mut g = write(&vol.index);
                let Some(idx) = g.as_mut() else { return changed };
                apply_batch(idx, &batch)
            };
            changed |= c;
            let missing: Vec<u64> = missing.into_iter().filter(|&r| tried.insert(r)).collect();
            if missing.is_empty() {
                break;
            }
            let waiting: Vec<Fresh> = batch
                .into_iter()
                .filter(|f| f.rec.as_ref().is_some_and(|r| r.names.iter().any(|n| missing.contains(&n.parent_record))))
                .map(|f| Fresh { died: false, ..f })
                .collect();
            let folders: Vec<(u64, bool)> = missing.iter().map(|&r| (r, false)).collect();
            batch = gather(h, geo, &folders);
            batch.extend(waiting);
        }
        changed
    }

    fn fill_from_index(s: &mut VolumeStatus, vol: &Vol) {
        let g = read(&vol.index);
        if let Some(idx) = g.as_ref() {
            let t = idx.subtree(ROOT);
            s.files = t.files;
            s.bytes = t.alloc;
            s.by_cat = t.by_cat;
        }
    }

    /// Follows a walked volume after its pass until it is stopped (`Stopped`) or needs a new pass (`Again`):
    /// changes were lost (`LOST_PAUSE_SECS` later, so the burst that overflowed the watcher can end first), or
    /// `rescan` went by (cloud drives). Paths are batched for up to a second, applied under the write lock, and
    /// the window hears about it at most every 500 ms.
    fn follow_walk(&self, vol: &Vol, cancel: &AtomicBool, rx: &mpsc::Receiver<WalkEvent>, rescan: Option<Duration>) -> Live {
        let cluster = alloc_unit(cluster_size(&vol.root), vol.cloud);
        let started = Instant::now();
        let mut throttle = Throttle::new(CHANGED_MS);
        let mut pending = false;
        let mut lost: Option<Instant> = None;
        let lose = |lost: &mut Option<Instant>| {
            if lost.is_none() {
                *lost = Some(Instant::now());
                self.bench(&format!("watch lost {}", vol.letter), started.elapsed().as_millis() as u64, 0, 0);
                let s = self.update(vol, |s| {
                    s.up_to_date = false;
                    s.stale = true;
                });
                self.sink.progress(&s);
            }
        };
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Live::Stopped;
            }
            if lost.is_some_and(|t| t.elapsed() >= Duration::from_secs(LOST_PAUSE_SECS)) || rescan.is_some_and(|r| started.elapsed() >= r) {
                return Live::Again;
            }
            let mut batch: Vec<PathBuf> = Vec::new();
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(WalkEvent::Changed(paths)) => {
                    batch = paths;
                    let t0 = Instant::now();
                    while t0.elapsed() < Duration::from_secs(1) {
                        match rx.recv_timeout(Duration::from_millis(150)) {
                            Ok(WalkEvent::Changed(more)) => batch.extend(more),
                            Ok(WalkEvent::Lost) => lose(&mut lost),
                            Err(_) => break,
                        }
                    }
                }
                Ok(WalkEvent::Lost) => lose(&mut lost),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    // The watcher ended (it said changes were lost first).
                    lose(&mut lost);
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
            #[cfg(test)]
            if self.mute_watch.load(Ordering::SeqCst) {
                batch.clear();
            }
            // Closing (or stopped): nothing more goes into the index once its last save may have started.
            if cancel.load(Ordering::Relaxed) {
                return Live::Stopped;
            }
            if vol.cloud {
                batch.retain(|p| !under_cloud_internal(&vol.root, p));
            }
            if !batch.is_empty() {
                // The disk is read first, without the lock (a read of the index to know which folders are new):
                // the write lock only applies what was read, so searches never wait on the disk.
                let metas = stat_all(&batch, cluster);
                let fresh = read(&vol.index).as_ref().map(|idx| new_dirs(idx, &vol.root, &metas)).unwrap_or_default();
                let listings = list_trees(&fresh, cluster);
                // Something that changed in between (rare) is read under the lock; its own event comes too.
                let stat = |p: &Path| metas.get(p).cloned().unwrap_or_else(|| stat_path(p, cluster));
                let list = |p: &Path| listings.get(p).cloned().unwrap_or_else(|| list_dir_metas(p, cluster));
                let mut g = write(&vol.index);
                if let Some(idx) = g.as_mut() {
                    if apply_path_changes(idx, &vol.root, &batch, &stat, &list, vol.cloud) {
                        pending = true;
                    }
                }
            }
            if pending && throttle.ready(started.elapsed().as_millis() as u64) {
                pending = false;
                let s = self.update(vol, |s| Self::fill_from_index(s, vol));
                self.sink.progress(&s);
                self.sink.changed(&vol.letter);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[derive(Default)]
    struct Rec {
        progress: Mutex<Vec<VolumeStatus>>,
        changed: Mutex<Vec<String>>,
        resets: Mutex<Vec<String>>,
    }
    impl Sink for Rec {
        fn progress(&self, s: &VolumeStatus) {
            self.progress.lock().unwrap().push(s.clone());
        }
        fn changed(&self, l: &str) {
            self.changed.lock().unwrap().push(l.to_string());
        }
        fn reset(&self, l: &str) {
            self.resets.lock().unwrap().push(l.to_string());
        }
    }

    fn engine() -> (Arc<Engine>, Arc<Rec>, tempfile::TempDir) {
        let data = tempfile::tempdir().unwrap();
        let rec = Arc::new(Rec::default());
        (Engine::new(data.path().to_path_buf(), rec.clone(), false), rec, data)
    }

    fn wait_phase(e: &Engine, letter: &str, phase: Phase) -> VolumeStatus {
        wait_status(e, letter, |s| s.phase == phase)
    }

    fn wait_status(e: &Engine, letter: &str, ok: impl Fn(&VolumeStatus) -> bool) -> VolumeStatus {
        for _ in 0..200 {
            if let Some(s) = e.status().volumes.into_iter().find(|v| v.letter == letter && ok(v)) {
                return s;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("{letter} never got there: {:?}", e.status());
    }

    /// The benchmark lines whose event starts with `prefix`.
    fn bench_lines(log: &Path, prefix: &str) -> Vec<serde_json::Value> {
        let text = fs::read_to_string(log).unwrap_or_default();
        text.lines().map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap()).filter(|v| v["event"].as_str().is_some_and(|e| e.starts_with(prefix))).collect()
    }

    #[test]
    fn engine_loads_snapshot_before_scanning() {
        let data = tempfile::tempdir().unwrap();
        let log = data.path().join("bench.jsonl");
        let t = tempfile::tempdir().unwrap();
        fs::create_dir_all(t.path().join("pics")).unwrap();
        fs::write(t.path().join("pics").join("foto1.jpg"), vec![0u8; 5000]).unwrap();
        fs::write(t.path().join("otra.txt"), b"x").unwrap();
        // First run: the folder is indexed, and closing saves the index.
        {
            let e = Engine::new(data.path().to_path_buf(), Arc::new(Rec::default()), false);
            e.set_bench(Some(log.clone()));
            e.add_root("T:", t.path().to_path_buf(), false);
            wait_phase(&e, "T:", Phase::Ready);
            e.shutdown();
        }
        let saved: Vec<PathBuf> = fs::read_dir(data.path().join("index")).expect("index folder").map(|x| x.unwrap().path()).collect();
        assert_eq!(saved.len(), 1, "{saved:?}");
        assert_eq!(saved[0].extension().and_then(|x| x.to_str()), Some("bin"));
        let save = bench_lines(&log, "snapshot save T:");
        assert_eq!(save.len(), 1, "{save:?}");
        assert!(save[0]["bytes"].as_u64().unwrap() > 0 && save[0]["ms"].is_u64() && save[0]["files"] == 2);
        assert!(save[0]["privateBytes"].as_u64().unwrap() > 0);

        // Second run: the saved index answers while the folder is walked again.
        let rec = Arc::new(Rec::default());
        let e = Engine::new(data.path().to_path_buf(), rec.clone(), false);
        e.set_bench(Some(log.clone()));
        e.hold_scans.store(true, Ordering::SeqCst);
        e.add_root("T:", t.path().to_path_buf(), false);
        let s = wait_status(&e, "T:", |s| s.files == 2);
        assert!(matches!(s.phase, Phase::Loading | Phase::Scanning), "{s:?}");
        assert!(!s.up_to_date, "{s:?}");
        assert!(s.stale, "a saved index is on screen: it can be behind the disk {s:?}");
        let page = e.search("foto", SortKey::Match);
        assert_eq!(page.total, 1);
        assert_eq!((page.rows[0].name.as_str(), page.rows[0].deleted), ("foto1.jpg", false));
        assert_eq!(page.rows[0].dir, format!("{}{}pics", root_name_of(t.path()), std::path::MAIN_SEPARATOR));
        let s = e.status().volumes.remove(0);
        assert!(matches!(s.phase, Phase::Loading | Phase::Scanning) && !s.up_to_date, "still before the scan: {s:?}");
        let load = bench_lines(&log, "snapshot load T:");
        assert_eq!(load.len(), 1, "{load:?}");
        assert!(load[0]["bytes"].as_u64() == save[0]["bytes"].as_u64() && load[0]["files"] == 2);

        // The new pass finds what changed while closed and replaces the loaded index.
        fs::write(t.path().join("foto2.jpg"), b"2").unwrap();
        e.hold_scans.store(false, Ordering::SeqCst);
        let s = wait_phase(&e, "T:", Phase::Ready);
        assert!(s.up_to_date && !s.stale, "{s:?}");
        assert_eq!(s.files, 3);
        assert_eq!(e.search("foto", SortKey::Match).total, 2);
        assert_eq!(rec.resets.lock().unwrap().as_slice(), ["T:"], "the loaded index was replaced");
        e.shutdown();
    }

    #[test]
    fn replaced_index_marks_old_rows_deleted() {
        let (e, rec, _d) = engine();
        let a = tempfile::tempdir().unwrap();
        for i in 0..3 {
            fs::write(a.path().join(format!("foto{i}.jpg")), b"1").unwrap();
        }
        e.add_root("T:", a.path().to_path_buf(), false);
        wait_phase(&e, "T:", Phase::Ready);
        let p = e.search("foto", SortKey::Name);
        assert_eq!(p.total, 3);
        assert!(rec.resets.lock().unwrap().is_empty(), "the first index replaces nothing");
        // A whole new index for the volume (a new pass), whose ids are other files.
        let v = e.find_active("T:").unwrap();
        let mut other = Index::new(&v.root_name);
        for name in ["zeta.txt", "yuca.txt", "xilo.txt", "wok.txt"] {
            other.add(crate::index::NewEntry { parent: ROOT, name, size: 9, alloc: 9, mtime: 0, flags: crate::index::Flags(0) });
        }
        other.finalize();
        let cancel = lock(&v.run).cancel.clone();
        assert!(e.install(&v, &cancel, other, Instant::now(), true, None));
        // Rows kept from before never show another file.
        let rows = e.page(p.gen, 0, FIRST_PAGE);
        assert_eq!(rows.len(), 3);
        for (r, before) in rows.iter().zip(&p.rows) {
            assert_eq!(r.key, before.key);
            assert!(r.deleted, "{r:?}");
            assert!(r.name.is_empty() && r.dir.is_empty() && r.size == 0 && r.alloc == 0, "{r:?}");
        }
        // The window is told to start over (`index-changed` with `reset: true`).
        assert_eq!(rec.resets.lock().unwrap().as_slice(), ["T:"]);
        let q = e.search("txt", SortKey::Name);
        assert_eq!(q.total, 4);
        assert!(q.rows.iter().all(|r| !r.deleted));
        assert_eq!(q.rows[0].name, "wok.txt");
        e.shutdown();
    }

    #[test]
    fn rows_for_ids_come_from_the_index_the_ids_were_found_in() {
        let (e, rec, _d) = engine();
        let a = tempfile::tempdir().unwrap();
        for i in 0..3 {
            fs::write(a.path().join(format!("foto{i}.jpg")), b"1").unwrap();
        }
        e.add_root("T:", a.path().to_path_buf(), false);
        wait_phase(&e, "T:", Phase::Ready);
        let v = e.find_active("T:").unwrap();
        let mut other = Index::new(&v.root_name);
        for name in ["zeta.txt", "yuca.txt", "xilo.txt", "wok.txt"] {
            other.add(crate::index::NewEntry { parent: ROOT, name, size: 9, alloc: 9, mtime: 0, flags: crate::index::Flags(0) });
        }
        other.finalize();
        let cancel = lock(&v.run).cancel.clone();
        let mut installer = None;
        let (epoch, rows) = e
            .with_index_rows("T:", |idx, epoch, rows| {
                let ids: Vec<EntryId> = (1..idx.len() as EntryId).collect();
                // A whole new index arrives between finding the ids and building their rows.
                let (e2, v2, c2) = (e.clone(), v.clone(), cancel.clone());
                installer = Some(std::thread::spawn(move || e2.install(&v2, &c2, other, Instant::now(), true, None)));
                std::thread::sleep(Duration::from_millis(200));
                (epoch, rows(&ids))
            })
            .unwrap();
        assert!(installer.unwrap().join().unwrap(), "the new index goes in once the rows are built");
        let names: Vec<&str> = rows.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names.len(), 3);
        assert!(names.iter().all(|n| n.starts_with("foto")) && rows.iter().all(|r| !r.deleted), "{rows:?}");
        assert_eq!(rec.resets.lock().unwrap().as_slice(), ["T:"]);
        assert!(e.with_index_rows("T:", |_, now, _| now).unwrap() > epoch);
        e.shutdown();
    }

    /// Waits until `f` holds (live changes are applied in batches).
    fn eventually(what: &str, f: impl Fn() -> bool) {
        for _ in 0..100 {
            if f() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("never happened: {what}");
    }

    #[test]
    fn changes_while_the_volume_is_walked_are_not_lost() {
        let (e, _r, _d) = engine();
        let t = tempfile::tempdir().unwrap();
        fs::write(t.path().join("temprano.txt"), b"1").unwrap();
        fs::write(t.path().join("queda.txt"), b"1").unwrap();
        e.hold_installs.store(true, Ordering::SeqCst);
        e.add_root("T:", t.path().to_path_buf(), false);
        eventually("the walk is done and waits", || e.install_held.load(Ordering::SeqCst));
        // While the walked index waits to go in: a new file, a deleted one, a new folder with a file inside.
        fs::write(t.path().join("tarde.txt"), b"2").unwrap();
        fs::remove_file(t.path().join("temprano.txt")).unwrap();
        fs::create_dir(t.path().join("nueva")).unwrap();
        fs::write(t.path().join("nueva").join("adentro.txt"), b"3").unwrap();
        e.hold_installs.store(false, Ordering::SeqCst);
        let s = wait_phase(&e, "T:", Phase::Ready);
        assert!(s.up_to_date, "{s:?}");
        eventually("the changes made during the walk are in", || {
            e.search("tarde", SortKey::Match).total == 1 && e.search("temprano", SortKey::Match).total == 0 && e.search("adentro", SortKey::Match).total == 1
        });
        assert_eq!(e.search("queda", SortKey::Match).total, 1);
        e.shutdown();
    }

    #[test]
    fn cloud_drives_are_walked_again_even_when_nothing_was_reported() {
        let (e, rec, _d) = engine();
        e.rescan_ms.store(1500, Ordering::SeqCst);
        let (local, cloud) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        fs::write(local.path().join("local.txt"), b"1").unwrap();
        fs::write(cloud.path().join("nube.txt"), b"1").unwrap();
        e.add_root("T:", local.path().to_path_buf(), false);
        e.add_root("U:", cloud.path().to_path_buf(), true);
        wait_phase(&e, "T:", Phase::Ready);
        wait_phase(&e, "U:", Phase::Ready);
        // Changed elsewhere: the drive's file system says nothing.
        e.mute_watch.store(true, Ordering::SeqCst);
        fs::write(cloud.path().join("desde-el-celular.txt"), b"2").unwrap();
        eventually("the next pass finds it", || e.search("celular", SortKey::Match).total == 1);
        let resets = rec.resets.lock().unwrap().clone();
        assert!(!resets.is_empty() && resets.iter().all(|l| l == "U:"), "only the cloud drive starts over: {resets:?}");
        e.shutdown();
    }

    #[test]
    fn shutdown_saves_only_what_changed() {
        let (e, _r, d) = engine();
        let log = d.path().join("bench.jsonl");
        e.set_bench(Some(log.clone()));
        let a = tempfile::tempdir().unwrap();
        fs::write(a.path().join("foto.jpg"), b"1").unwrap();
        e.add_root("T:", a.path().to_path_buf(), false);
        wait_phase(&e, "T:", Phase::Ready);
        e.shutdown();
        e.shutdown();
        assert_eq!(bench_lines(&log, "snapshot save T:").len(), 1, "the second close has nothing new to write");
    }

    #[test]
    fn throttle_limits_rate() {
        let mut t = Throttle::new(100);
        assert!(t.ready(0));
        assert!(!t.ready(50));
        assert!(!t.ready(99));
        assert!(t.ready(100));
        assert!(!t.ready(150));
        assert!(t.ready(250));
    }

    #[test]
    fn engine_indexes_temp_root_and_searches() {
        let (e, rec, _d) = engine();
        let t = tempfile::tempdir().unwrap();
        fs::create_dir_all(t.path().join("pics")).unwrap();
        fs::write(t.path().join("pics").join("foto1.jpg"), vec![0u8; 5000]).unwrap();
        fs::write(t.path().join("otra.txt"), b"x").unwrap();
        e.add_root("T:", t.path().to_path_buf(), false);
        let s = wait_phase(&e, "T:", Phase::Ready);
        assert_eq!(s.files, 2);
        assert!(s.up_to_date);
        assert_eq!(rec.progress.lock().unwrap().last().unwrap().phase, Phase::Ready);
        // A first pass has nothing old on screen: never «puede estar desactualizado».
        assert!(rec.progress.lock().unwrap().iter().all(|s| !s.stale));
        let page = e.search("foto", SortKey::Match);
        assert_eq!(page.total, 1);
        let r = &page.rows[0];
        assert_eq!(r.volume, "T:");
        assert_eq!(r.name, "foto1.jpg");
        assert_eq!(r.dir, format!("{}{}pics", root_name_of(t.path()), std::path::MAIN_SEPARATOR));
        assert!(!r.cloud && !r.deleted);
        let d = e.search("pics", SortKey::Match);
        assert!(d.rows[0].is_dir && d.rows[0].alloc >= 5000);
        e.shutdown();
    }

    #[test]
    fn search_merges_volumes_and_tags_cloud() {
        let (e, _r, _d) = engine();
        let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        fs::write(a.path().join("foto_a.jpg"), b"1").unwrap();
        fs::write(b.path().join("foto_b.jpg"), b"2").unwrap();
        e.add_root("T:", a.path().to_path_buf(), false);
        e.add_root("U:", b.path().to_path_buf(), true);
        wait_phase(&e, "T:", Phase::Ready);
        wait_phase(&e, "U:", Phase::Ready);
        let page = e.search("foto", SortKey::Name);
        assert_eq!(page.rows.len(), 2);
        assert_eq!(page.rows[0].name, "foto_a.jpg");
        assert!(!page.rows[0].cloud);
        assert!(page.rows[1].cloud && page.rows[1].volume == "U:");
        assert_ne!(page.rows[0].key >> 32, page.rows[1].key >> 32);
        e.shutdown();
    }

    #[test]
    fn search_orders_hits_across_volumes() {
        let (e, _r, _d) = engine();
        let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        fs::write(a.path().join("informe viejo.pdf"), vec![0u8; 9000]).unwrap();
        fs::write(a.path().join("mi informe.txt"), vec![0u8; 8000]).unwrap();
        fs::write(a.path().join("informes.zip"), b"1").unwrap();
        fs::write(a.path().join("b.txt"), b"1").unwrap();
        fs::write(a.path().join("d.txt"), b"1").unwrap();
        fs::write(b.path().join("informe"), b"1").unwrap();
        fs::write(b.path().join("a.txt"), b"1").unwrap();
        fs::write(b.path().join("c.txt"), b"1").unwrap();
        e.add_root("T:", a.path().to_path_buf(), false);
        e.add_root("U:", b.path().to_path_buf(), true);
        wait_phase(&e, "T:", Phase::Ready);
        wait_phase(&e, "U:", Phase::Ready);
        let names = |q: &str, sort: SortKey| e.search(q, sort).rows.into_iter().map(|r| r.name).collect::<Vec<_>>();
        // The exact name on the cloud drive first, then the prefixes (largest first), then the rest.
        assert_eq!(names("informe", SortKey::Match), ["informe", "informe viejo.pdf", "informes.zip", "mi informe.txt"]);
        assert_eq!(names("txt", SortKey::Name), ["a.txt", "b.txt", "c.txt", "d.txt", "mi informe.txt"]);
        e.shutdown();
    }

    #[test]
    fn missing_volume_starts_when_it_appears() {
        let data = tempfile::tempdir().unwrap();
        let log = data.path().join("bench.jsonl");
        let parent = tempfile::tempdir().unwrap();
        let (root, away) = (parent.path().join("drive"), parent.path().join("drive-fuera"));
        fs::create_dir_all(root.join("pics")).unwrap();
        fs::write(root.join("a.txt"), b"a").unwrap();
        fs::write(root.join("pics").join("foto.jpg"), vec![0u8; 5000]).unwrap();
        // A: indexed as a cloud drive, saved on close.
        {
            let e = Engine::new(data.path().to_path_buf(), Arc::new(Rec::default()), false);
            e.add_root("G:", root.clone(), true);
            wait_phase(&e, "G:", Phase::Ready);
            e.shutdown();
        }
        // B starts while the drive is not there.
        rename_retrying(&root, &away);
        let e = Engine::new(data.path().to_path_buf(), Arc::new(Rec::default()), false);
        e.set_bench(Some(log.clone()));
        e.hold_scans.store(true, Ordering::SeqCst);
        e.add_root("G:", root.clone(), true);
        let s = wait_phase(&e, "G:", Phase::Error);
        assert_eq!(s.error.as_deref(), Some("no disponible"));
        assert!(!s.stale, "nothing was loaded: {s:?}");
        assert_eq!(e.retry_missing(), 0, "still not there");
        // It comes back: it starts again, its saved index on screen first.
        rename_retrying(&away, &root);
        assert_eq!(e.retry_missing(), 1);
        let s = wait_status(&e, "G:", |s| s.files == 2);
        assert!(matches!(s.phase, Phase::Loading | Phase::Scanning), "{s:?}");
        assert_eq!(bench_lines(&log, "snapshot load G:").len(), 1);
        e.hold_scans.store(false, Ordering::SeqCst);
        let s = wait_phase(&e, "G:", Phase::Ready);
        assert!(s.up_to_date, "{s:?}");
        let page = e.search("foto", SortKey::Match);
        assert_eq!(page.total, 1);
        assert!(page.rows[0].cloud);
        assert_eq!(e.status().volumes.len(), 1);
        e.shutdown();
    }

    #[test]
    fn a_volume_that_goes_away_keeps_its_index_stale() {
        let (e, rec, _d) = engine();
        let t = tempfile::tempdir().unwrap();
        fs::write(t.path().join("foto.jpg"), b"1").unwrap();
        e.add_root("T:", t.path().to_path_buf(), false);
        wait_phase(&e, "T:", Phase::Ready);
        e.lose_for_test("T:");
        let s = e.status().volumes.into_iter().find(|v| v.letter == "T:").unwrap();
        assert_eq!((s.phase, s.error.as_deref(), s.stale), (Phase::Error, Some("no disponible"), true), "{s:?}");
        assert_eq!(e.search("foto", SortKey::Match).total, 1, "the index stays on screen");
        assert_eq!(e.retry_missing(), 1, "the folder is there");
        let s = wait_phase(&e, "T:", Phase::Ready);
        assert!(!s.stale, "{s:?}");
        assert!(rec.resets.lock().unwrap().iter().any(|l| l == "T:"), "the old slot's rows are gone");
        assert_eq!(e.status().volumes.len(), 1);
        assert_eq!(e.search("foto", SortKey::Match).total, 1);
        e.shutdown();
    }

    /// Changes a volume's index under its write lock (what a live change does).
    fn with_index_mut(e: &Engine, letter: &str, f: impl FnOnce(&mut Index)) {
        let v = e.find_active(letter).expect("an active volume");
        let mut g = write(&v.index);
        f(g.as_mut().expect("an index"));
    }

    /// T: with `foto0.jpg` … `foto39.jpg`, indexed; the folder is returned with the engine.
    fn forty_photos() -> (Arc<Engine>, Arc<Rec>, tempfile::TempDir, tempfile::TempDir) {
        let (e, rec, d) = engine();
        let t = tempfile::tempdir().unwrap();
        for i in 0..40 {
            fs::write(t.path().join(format!("foto{i}.jpg")), b"x").unwrap();
        }
        e.add_root("T:", t.path().to_path_buf(), false);
        wait_phase(&e, "T:", Phase::Ready);
        (e, rec, d, t)
    }

    /// Removes `foto{i}.jpg` for every `i` in `range` from T:'s index (the files stay on the disk).
    fn remove_photos(e: &Engine, range: std::ops::Range<usize>) {
        with_index_mut(e, "T:", |idx| {
            for i in range {
                let id = idx.find_child(ROOT, &format!("foto{i}.jpg")).unwrap();
                idx.remove(id);
            }
        });
    }

    fn photo_names(e: &Engine) -> Vec<String> {
        let mut v: Vec<String> = e.search("foto", SortKey::Name).rows.iter().map(|r| r.name.clone()).collect();
        v.sort();
        v
    }

    #[test]
    fn idle_compaction_gives_the_same_listing_with_new_ids() {
        let (e, rec, _d, _t) = forty_photos();
        remove_photos(&e, 0..15);
        let want = photo_names(&e);
        assert_eq!(want.len(), 25);
        let epoch = e.with_index_epoch("T:", |_, ep| ep).unwrap();
        rec.resets.lock().unwrap().clear();
        e.set_focused(false);
        e.idle_ms.store(0, Ordering::SeqCst);
        assert_eq!(e.compact_if_idle(), 1);
        assert_eq!(photo_names(&e), want);
        assert!(e.with_index_epoch("T:", |_, ep| ep).unwrap() > epoch, "a new epoch: old ids are gone");
        assert_eq!(e.with_index("T:", |idx| idx.len()).unwrap(), 26);
        assert_eq!(rec.resets.lock().unwrap().as_slice(), ["T:"]);
        e.shutdown();
    }

    #[test]
    fn compaction_waits_for_focus_marks_and_scans() {
        let (e, _rec, _d, _t) = forty_photos();
        e.idle_ms.store(0, Ordering::SeqCst);
        e.set_focused(false);
        remove_photos(&e, 0..9);
        assert_eq!(e.compact_if_idle(), 0, "9 tombstones of 41 slots");
        remove_photos(&e, 9..15);
        e.set_focused(true);
        assert_eq!(e.compact_if_idle(), 0, "the window has the focus");
        e.set_focused(false);
        e.set_marked(true);
        assert_eq!(e.compact_if_idle(), 0, "something is marked");
        e.set_marked(false);
        let v = e.find_active("T:").unwrap();
        e.update(&v, |s| s.phase = Phase::Scanning);
        assert_eq!(e.compact_if_idle(), 0, "a pass is running");
        e.update(&v, |s| s.phase = Phase::Ready);
        assert_eq!(e.compact_if_idle(), 1);
        e.shutdown();
    }

    #[test]
    fn a_change_during_compaction_keeps_the_index() {
        use crate::index::{Flags, NewEntry};
        let (e, rec, _d, _t) = forty_photos();
        remove_photos(&e, 0..15);
        rec.resets.lock().unwrap().clear();
        let e2 = e.clone();
        *lock(&e.before_swap) = Some(Box::new(move || {
            with_index_mut(&e2, "T:", |idx| {
                idx.insert(NewEntry { parent: ROOT, name: "nuevo.jpg", size: 1, alloc: 1, mtime: 0, flags: Flags::default() });
            });
        }));
        e.set_focused(false);
        e.idle_ms.store(0, Ordering::SeqCst);
        assert_eq!(e.compact_if_idle(), 0, "the copy is older than the index: dropped");
        assert_eq!(e.search("nuevo", SortKey::Match).total, 1);
        assert!(rec.resets.lock().unwrap().is_empty());
        e.shutdown();
    }

    /// `fs::rename`, retried for a few seconds: a watcher that just stopped can keep the folder open a moment.
    fn rename_retrying(from: &Path, to: &Path) {
        for _ in 0..100 {
            if fs::rename(from, to).is_ok() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        fs::rename(from, to).unwrap();
    }

    #[test]
    fn missing_cloud_volume_is_not_an_error_for_search() {
        let (e, _r, _d) = engine();
        let a = tempfile::tempdir().unwrap();
        fs::write(a.path().join("foto.jpg"), b"1").unwrap();
        e.add_root("T:", a.path().to_path_buf(), false);
        e.add_root("G:", a.path().join("no-existe"), true);
        let g = wait_phase(&e, "G:", Phase::Error);
        assert_eq!(g.error.as_deref(), Some("no disponible"));
        wait_phase(&e, "T:", Phase::Ready);
        assert_eq!(e.search("foto", SortKey::Match).total, 1);
        e.shutdown();
    }

    #[test]
    fn page_with_stale_gen_is_empty() {
        let (e, _r, _d) = engine();
        let a = tempfile::tempdir().unwrap();
        for i in 0..5 {
            fs::write(a.path().join(format!("foto{i}.jpg")), b"1").unwrap();
        }
        e.add_root("T:", a.path().to_path_buf(), false);
        wait_phase(&e, "T:", Phase::Ready);
        let p1 = e.search("foto", SortKey::Name);
        assert_eq!(e.page(p1.gen, 2, 2).len(), 2);
        assert_eq!(e.page(p1.gen, 4, 10).len(), 1);
        let p2 = e.search("foto", SortKey::Name);
        assert!(e.page(p1.gen, 0, 10).is_empty());
        assert_eq!(e.page(p2.gen, 0, 10).len(), 5);
        e.shutdown();
    }

    #[test]
    fn rapid_searches_only_latest_gen_pages() {
        let (e, _r, _d) = engine();
        let a = tempfile::tempdir().unwrap();
        fs::write(a.path().join("foto.jpg"), b"1").unwrap();
        e.add_root("T:", a.path().to_path_buf(), false);
        wait_phase(&e, "T:", Phase::Ready);
        let gens: Vec<u64> = (0..50).map(|_| e.search("foto", SortKey::Match).gen).collect();
        for g in &gens[..49] {
            assert!(e.page(*g, 0, 10).is_empty());
        }
        assert_eq!(e.page(gens[49], 0, 10).len(), 1);
        e.shutdown();
    }

    #[test]
    fn stale_ids_never_panic_and_removals_show_as_deleted() {
        let (e, _r, _d) = engine();
        let a = tempfile::tempdir().unwrap();
        fs::write(a.path().join("foto.jpg"), b"1").unwrap();
        e.add_root("T:", a.path().to_path_buf(), false);
        wait_phase(&e, "T:", Phase::Ready);
        let id = e.search("foto", SortKey::Match).rows[0].id;
        fs::remove_file(a.path().join("foto.jpg")).unwrap();
        let mut deleted = false;
        let rows = |ids: &[EntryId]| e.with_index_rows("T:", |_, _, rows| rows(ids)).unwrap();
        for _ in 0..60 {
            deleted = rows(&[id]).first().is_some_and(|r| r.deleted);
            if deleted {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        assert!(deleted, "watcher should mark the file deleted");
        assert!(rows(&[9_999_999]).is_empty());
        e.shutdown();
    }

    #[test]
    fn page_after_remove_marks_deleted() {
        let (e, _r, _d) = engine();
        let a = tempfile::tempdir().unwrap();
        for i in 0..4 {
            fs::write(a.path().join(format!("foto{i}.jpg")), b"1").unwrap();
        }
        e.add_root("T:", a.path().to_path_buf(), false);
        wait_phase(&e, "T:", Phase::Ready);
        let p = e.search("foto", SortKey::Name);
        assert_eq!(p.total, 4);
        let gone = p.rows[1].clone();
        {
            let v = e.find_active("T:").unwrap();
            write(&v.index).as_mut().unwrap().remove(gone.id);
        }
        let rows = e.page(p.gen, 0, FIRST_PAGE);
        assert_eq!(rows.len(), 4, "the page keeps the removed row");
        for (r, before) in rows.iter().zip(&p.rows) {
            assert_eq!((r.key, &r.name, &r.dir, r.size), (before.key, &before.name, &before.dir, before.size));
            assert_eq!(r.deleted, r.id == gone.id, "{}", r.name);
        }
        e.shutdown();
    }

    /// A mount point with nothing behind it.
    #[cfg(not(windows))]
    fn free_letter() -> String {
        format!("/alphadisk-no-existe-{}", std::process::id())
    }

    /// A drive letter with no volume behind it.
    #[cfg(windows)]
    fn free_letter() -> String {
        // SAFETY: plain query without arguments.
        let mask = unsafe { windows_sys::Win32::Storage::FileSystem::GetLogicalDrives() };
        let c = (b'D'..=b'Z').rev().find(|c| mask & (1 << (c - b'A')) == 0).expect("a free drive letter");
        format!("{}:", c as char)
    }

    #[test]
    #[cfg(windows)]
    fn mode_is_mft_only_for_elevated_local_ntfs() {
        assert_eq!(pick_mode(true, "NTFS", false), Mode::Mft);
        assert_eq!(pick_mode(true, "ntfs", false), Mode::Mft);
        assert_eq!(pick_mode(false, "NTFS", false), Mode::Walk, "no admin: slow mode");
        assert_eq!(pick_mode(true, "FAT32", false), Mode::Walk);
        assert_eq!(pick_mode(true, "exFAT", false), Mode::Walk);
        assert_eq!(pick_mode(true, "NTFS", true), Mode::Walk, "cloud drives are always walked");
        assert_eq!(pick_mode(true, "", false), Mode::Walk, "unknown file system");
    }

    #[test]
    fn first_run_indexes_nothing_until_the_picker() {
        let (e, rec, d) = engine();
        e.start();
        let st = e.status();
        assert!(st.first_run);
        assert!(st.volumes.is_empty(), "nothing is indexed before «Empezar»: {:?}", st.volumes);
        assert!(rec.progress.lock().unwrap().is_empty());
        // The picker still starts from the default selection (C: plus the cloud drives).
        let sel: Vec<String> = e.volumes().into_iter().filter(|v| v.selected).map(|v| v.letter).collect();
        assert_eq!(sel, default_selection(&list_volumes()));
        // «Empezar» starts what was chosen.
        let l = free_letter();
        e.set_volumes(vec![l.clone()]);
        assert_eq!(e.status().volumes.len(), 1);
        wait_phase(&e, &l, Phase::Error);
        assert!(!e.status().first_run);
        assert!(Settings::load(d.path()).first_run_done);
        e.shutdown();
    }

    #[test]
    fn later_runs_start_the_saved_volumes() {
        let data = tempfile::tempdir().unwrap();
        let l = free_letter();
        Settings { volumes: vec![l.clone()], first_run_done: true }.save(data.path()).unwrap();
        let e = Engine::new(data.path().to_path_buf(), Arc::new(Rec::default()), false);
        e.start();
        let st = e.status();
        assert!(!st.first_run);
        assert_eq!(st.volumes.iter().map(|v| v.letter.as_str()).collect::<Vec<_>>(), [l.as_str()]);
        assert_eq!(st.volumes[0].mode, Mode::Walk);
        wait_phase(&e, &l, Phase::Error);
        e.shutdown();
    }

    #[test]
    #[cfg(windows)]
    fn mft_volume_that_cannot_be_opened_falls_back_to_walk() {
        let data = tempfile::tempdir().unwrap();
        let rec = Arc::new(Rec::default());
        let e = Engine::new(data.path().to_path_buf(), rec.clone(), true);
        let t = tempfile::tempdir().unwrap();
        fs::write(t.path().join("foto.jpg"), b"1").unwrap();
        // No volume behind the letter (and no admin in tests): the MFT cannot be read.
        let l = free_letter();
        e.add_volume(&l, t.path().to_path_buf(), false, Mode::Mft);
        assert_eq!(rec.progress.lock().unwrap()[0].mode, Mode::Mft, "the status says MFT while it tries");
        let s = wait_phase(&e, &l, Phase::Ready);
        assert_eq!((s.mode, s.files), (Mode::Walk, 1));
        assert_eq!(e.search("foto", SortKey::Match).total, 1);
        e.shutdown();
    }

    #[test]
    fn bench_line_written_when_a_volume_is_indexed() {
        let (e, _r, d) = engine();
        let log = d.path().join("bench.jsonl");
        e.set_bench(Some(log.clone()));
        let t = tempfile::tempdir().unwrap();
        fs::write(t.path().join("a.txt"), b"hola").unwrap();
        fs::write(t.path().join("b.txt"), b"chau").unwrap();
        e.add_root("T:", t.path().to_path_buf(), false);
        wait_phase(&e, "T:", Phase::Ready);
        let text = fs::read_to_string(&log).expect("bench log");
        let lines: Vec<serde_json::Value> = text.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(lines.len(), 1, "{text}");
        assert_eq!(lines[0]["event"], "index T: walk");
        assert_eq!(lines[0]["files"], 2);
        assert!(lines[0]["ms"].is_u64());
        assert!(lines[0]["heapBytes"].as_u64().unwrap() > 0);
        // What the process has committed, to compare with the index's own heap.
        assert!(lines[0]["privateBytes"].as_u64().unwrap() > lines[0]["heapBytes"].as_u64().unwrap());
        e.shutdown();
    }

    #[test]
    fn set_volumes_persists_and_stops_deselected() {
        let (e, _r, d) = engine();
        let a = tempfile::tempdir().unwrap();
        e.add_root("T:", a.path().to_path_buf(), false);
        wait_phase(&e, "T:", Phase::Ready);
        assert!(e.status().first_run);
        e.set_volumes(vec![]);
        assert!(e.status().volumes.is_empty());
        assert!(!e.status().first_run);
        assert!(Settings::load(d.path()).first_run_done);
        e.shutdown();
    }
}
