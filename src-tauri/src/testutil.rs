//! Test helpers shared by unit tests of other modules.
use crate::index::{EntryId, Flags, Index, NewEntry, ROOT};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

/// The system allocator, counting the allocations (and reallocations) of the threads `allocations_in` marks.
struct Counting;

static ALLOCATIONS: AtomicU64 = AtomicU64::new(0);

thread_local! {
    /// Constant and without a destructor: reading it never allocates, so the allocator can.
    static COUNTED: Cell<bool> = const { Cell::new(false) };
}

fn count_one() {
    if COUNTED.try_with(Cell::get).unwrap_or(false) {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
    }
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count_one();
        unsafe { System.alloc(layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count_one();
        unsafe { System.alloc_zeroed(layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        count_one();
        unsafe { System.realloc(ptr, layout, new_size) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

/// One count at a time: the counter is shared.
static ONE_COUNT: Mutex<()> = Mutex::new(());

fn mark(on: bool) {
    COUNTED.with(|c| c.set(on));
}

/// Allocations `f` makes on the calling thread and on a 2-thread rayon pool it runs in (`pool.install`).
pub fn allocations_in<R: Send>(f: impl FnOnce() -> R + Send) -> (R, u64) {
    let _one = ONE_COUNT.lock().unwrap_or_else(|e| e.into_inner());
    let pool = rayon::ThreadPoolBuilder::new().num_threads(2).start_handler(|_| mark(true)).build().expect("a 2-thread pool");
    // Every worker has started (and is marked) before counting begins.
    pool.broadcast(|_| ());
    mark(true);
    let before = ALLOCATIONS.load(Ordering::SeqCst);
    let out = pool.install(f);
    let n = ALLOCATIONS.load(Ordering::SeqCst) - before;
    mark(false);
    pool.broadcast(|_| mark(false));
    (out, n)
}

/// Builds a finalized index with root `"C:"` from `(path, size, mtime)` files (alloc = size).
/// Paths look like `C:\a\b\f.txt`; intermediate folders are created.
pub fn fake_index(files: &[(&str, u64, i64)]) -> Index {
    fake_index_at("C:", files)
}

/// `fake_index` with another root (`"G:"`); the first part of each path is the root.
pub fn fake_index_at(root: &str, files: &[(&str, u64, i64)]) -> Index {
    let mut idx = Index::new(root);
    let mut dirs: HashMap<(u32, String), u32> = HashMap::new();
    for (path, size, mtime) in files {
        // Unix roots (`/`, `/home`) split on `/`, drives on `\\`.
        let sep = if root.is_empty() || root.starts_with('/') { '/' } else { '\\' };
        let rest = if sep == '/' { path.strip_prefix(root.trim_end_matches('/')).unwrap_or(path) } else { path };
        let parts: Vec<&str> = rest.split(sep).skip(usize::from(sep == '\\')).filter(|p| !p.is_empty()).collect();
        let Some((file, folders)) = parts.split_last() else { continue };
        let mut parent = ROOT;
        for d in folders {
            let key = (parent, d.to_lowercase());
            parent = match dirs.get(&key) {
                Some(&id) => id,
                None => {
                    let id = idx.add(NewEntry { parent, name: d, size: 0, alloc: 0, mtime: *mtime, flags: Flags(Flags::DIR) });
                    dirs.insert(key, id);
                    id
                }
            };
        }
        idx.add(NewEntry { parent, name: file, size: *size, alloc: *size, mtime: *mtime, flags: Flags(0) });
    }
    idx.finalize();
    idx
}

/// Queries the memory and speed tests run on `realistic_index`.
pub const SYNTH_QUERIES: [&str; 5] = ["e", "foto", "ext:mp4 tamaño:>100mb", "Reporte", "a\\img_"];

/// C:-like index for memory and speed tests, deterministic: `n / 6` folders in a tree about 7 levels deep,
/// names with capitals and accents, uppercase extensions, 1 % second hard links, and an MFT record per entry
/// with the gaps of free records a real volume has.
pub fn realistic_index(n: usize) -> Index {
    const NOW: i64 = 1_790_000_000;
    const ROOTS: [&str; 16] = [
        "Microsoft.Windows.", "IMG_", "datos_", "Thumbs", "libcrypto-", "System.Core.", "node-", "Reporte año ", "Program", "setup_",
        "WindowsApps.", "index-", "Música ", "chrome_", "Ñandú ", "README.",
    ];
    const EXTS: [&str; 10] = ["dll", "jpg", "json", "db", "so", "xml", "js", "pdf", "mp4", "png"];
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    let mut rng = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let record = |id: EntryId| 16 + id as u64 + id as u64 / 28;
    let mut idx = Index::with_unit("C:", 4096);
    idx.set_record(ROOT, 5);
    let folders = n / 6;
    let mut dirs: Vec<EntryId> = Vec::with_capacity(folders);
    dirs.push(ROOT);
    for k in 1..folders {
        let name = format!("{}{k:x}", ROOTS[k % ROOTS.len()]);
        let id = idx.add(NewEntry { parent: dirs[k / 8], name: &name, size: 0, alloc: 0, mtime: NOW - (rng() % (3 * 365 * 86_400)) as i64, flags: Flags(Flags::DIR) });
        idx.set_record(id, record(id));
        dirs.push(id);
    }
    for i in 0..n - folders {
        let mut name = String::from(ROOTS[i % ROOTS.len()]);
        for _ in 0..2 + rng() % 5 {
            name.push((b'a' + (rng() % 26) as u8) as char);
        }
        if i % 100 == 50 {
            name.push_str("Foto");
        }
        name.push_str(&format!("{i:x}."));
        let ext = EXTS[i % EXTS.len()];
        name.push_str(&if i % 5 == 0 { ext.to_uppercase() } else { ext.to_string() });
        let size = if i % 10_000 == 9_999 { (5u64 << 30) + rng() % (1 << 30) } else { rng() % (400 << 20) };
        let link = i % 100 == 99;
        let flags = Flags(if link { Flags::LINK_SECONDARY } else { 0 });
        let mtime = NOW - (rng() % (3 * 365 * 86_400)) as i64;
        let parent = dirs[(rng() % dirs.len() as u64) as usize];
        let id = idx.add(NewEntry { parent, name: &name, size, alloc: size.div_ceil(4096) * 4096, mtime, flags });
        idx.set_record(id, record(if link { id - 1 } else { id }));
    }
    idx.finalize();
    idx
}
