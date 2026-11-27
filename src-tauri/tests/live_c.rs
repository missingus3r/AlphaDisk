//! (Windows only: the whole file is skipped on other systems.)
#![cfg(windows)]
//! Live tests on the real C: (admin; ignored by default). The volume is only read, through a
//! `GENERIC_READ` handle (raw reads, and the read-only USN journal and file record queries). The only
//! thing written is a fresh folder under %TEMP% per test that needs files, deleted at the end even when
//! the test fails.
//!
//! Build without running (never compile as admin), then run the test exe elevated:
//!   cargo test --release --test live_c --no-run         (prints the path of the exe)
//!   node scripts/run-elevated.mjs "<exe>" --ignored --nocapture --test-threads=1
use alphadisk_lib::elevation::is_elevated;
use alphadisk_lib::engine::{Engine, Sink};
use alphadisk_lib::index::mft::live::{NtfsVolumeData, VolumeHandle, VolumeReader};
use alphadisk_lib::index::mft::usn::{file_record, query_journal, read_record};
use alphadisk_lib::index::mft::{decode_runlist, has_raw_fixups, scan_mft, MftMeta, NtfsGeometry};
use alphadisk_lib::index::walk::scan_walk;
use alphadisk_lib::index::{EntryId, Flags, Index, ROOT};
use alphadisk_lib::model::{Mode, Phase, SortKey, VolumeStatus};
use alphadisk_lib::query::{parse, Clock};
use alphadisk_lib::search;
use std::cell::Cell;
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Write;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::{Duration, Instant};

const MB: f64 = 1024.0 * 1024.0;
const MIB: u64 = 1 << 20;

const LIVE_QUERIES: [&str; 5] = ["e", "foto", "ext:mp4 tamaño:>100mb", "Microsoft", "system32\\drivers"];
/// The p95 of each of `LIVE_QUERIES` on this C: with the 0.1.3 index (`docs/es/Verification.md`, «Línea de base de
/// la 0.2»): 0.2 may be at most 10 % slower.
const BASELINE_P95_MS: [f64; 5] = [321.3, 11.5, 3.3, 25.8, 227.3];
/// The 0.2 goal for the index, in bytes per entry.
const MAX_B_PER_ENTRY: f64 = 70.0;

fn need_admin() {
    assert!(
        is_elevated(),
        "live tests read \\\\.\\C: and need admin: node scripts/run-elevated.mjs <live_c exe> --ignored --nocapture --test-threads=1"
    );
}

/// Peak working set and peak private commit of this process, in MB.
fn peak_mb() -> (f64, f64) {
    use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    // SAFETY: a zeroed PROCESS_MEMORY_COUNTERS with its size set is a valid out buffer.
    unsafe {
        let mut c: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
        c.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb);
        (c.PeakWorkingSetSize as f64 / MB, c.PeakPagefileUsage as f64 / MB)
    }
}

struct Scan {
    idx: Index,
    meta: MftMeta,
    /// Whole scan, and until the last chunk was merged (the rest is building the tree).
    ms: u128,
    read_ms: u128,
    /// NTFS's own numbers, taken right after the scan.
    nv: NtfsVolumeData,
}

fn scan_c() -> Scan {
    let h = Arc::new(VolumeHandle::open("C:").expect("open \\\\.\\C: read-only"));
    let before = h.ntfs_data().expect("FSCTL_GET_NTFS_VOLUME_DATA");
    let cancel = AtomicBool::new(false);
    let last = Cell::new(0u128);
    let t0 = Instant::now();
    let mut reader = VolumeReader::new(h.clone(), before.bytes_per_sector);
    let (idx, meta) = scan_mft(&mut reader, "C:", &|_| last.set(t0.elapsed().as_millis()), &cancel).expect("MFT scan of C:");
    let ms = t0.elapsed().as_millis();
    let nv = h.ntfs_data().expect("FSCTL_GET_NTFS_VOLUME_DATA");
    Scan { idx, meta, ms, read_ms: last.get(), nv }
}

fn round_up(n: u64, c: u64) -> u64 {
    n.div_ceil(c) * c
}

fn find(idx: &Index, path: &str) -> EntryId {
    idx.find_path(path).unwrap_or_else(|| panic!("not in the MFT index: {path}"))
}

/// Allocated bytes of an entry: the subtree for a folder.
fn alloc_of(idx: &Index, id: EntryId) -> u64 {
    if idx.is_dir(id) {
        idx.subtree(id).alloc
    } else {
        idx.alloc(id)
    }
}

#[test]
#[ignore]
fn live_c_mft_scan_under_15s_and_matches_used() {
    need_admin();
    let s = scan_c();
    let (idx, nv) = (&s.idx, &s.nv);
    let t = idx.subtree(ROOT);
    let used = nv.used_bytes();
    let diff = (t.alloc as f64 - used as f64) / used as f64;
    let dirs = (0..idx.len() as EntryId).filter(|&i| idx.is_dir(i)).count();
    let (peak_ws, peak_commit) = peak_mb();
    println!("C: MFT scan: {} ms ({} ms reading and parsing, {} ms building the tree)", s.ms, s.read_ms, s.ms.saturating_sub(s.read_ms));
    println!("  files {}  entries {}  folders {}", t.files, idx.len(), dirs);
    println!("  MFT records {}  unused {}  bad {}  record size {}  cluster {}", s.meta.records, s.meta.unused, s.meta.bad, s.meta.geometry.record_size, s.meta.geometry.cluster_size);
    println!(
        "  of the bad: {} whole but not parsed (in-use files missing from the index); in use kept without runs: {}",
        s.meta.bad_in_use, s.meta.lost_runs
    );
    println!("  heap_bytes {:.1} MB  peak working set {:.1} MB  peak commit {:.1} MB", idx.heap_bytes() as f64 / MB, peak_ws, peak_commit);
    println!(
        "  alloc(ROOT) {} ({:.2} GB)  NTFS used {} ({:.2} GB)  diff {:+.3} %",
        t.alloc,
        t.alloc as f64 / MB / 1024.0,
        used,
        used as f64 / MB / 1024.0,
        diff * 100.0
    );
    println!("  NTFS: total clusters {}  free {}  reserved {}  logical size {}", nv.total_clusters, nv.free_clusters, nv.total_reserved, t.size);
    println!("  system files (records 0-15):");
    for r in 0..16u64 {
        if let Some(&id) = idx.entries_for_record(r).first() {
            println!("    {:>2} {:<12} size {:>14}  alloc {:>14}", r, idx.name(id), idx.size(id), alloc_of(idx, id));
        }
    }
    if let Some(ext) = idx.find_path("C:\\$Extend") {
        for c in idx.children(ext) {
            println!("    $Extend\\{:<20} alloc {:>14}", idx.name(c), alloc_of(idx, c));
        }
    }
    let mut top: Vec<(u64, String)> = idx.children(ROOT).into_iter().map(|c| (alloc_of(idx, c), idx.name(c).to_string())).collect();
    top.sort_unstable_by(|a, b| b.cmp(a));
    println!("  largest at the root:");
    for (a, n) in top.iter().take(12) {
        println!("    {:<40} {:>10.2} GB", n, *a as f64 / MB / 1024.0);
    }
    assert!(s.ms < 15_000, "full MFT scan of C: took {} ms (goal < 15 s)", s.ms);
    assert!(diff.abs() < 0.02, "alloc(ROOT) is {:+.3} % off what NTFS reports as used", diff * 100.0);
}

/// `relative path (lowercase) → (is folder, logical size)` of every live entry under `top`.
fn listing(idx: &Index, top: EntryId) -> BTreeMap<String, (bool, u64)> {
    let mut out = BTreeMap::new();
    let mut stack = vec![(top, String::new())];
    while let Some((dir, rel)) = stack.pop() {
        for c in idx.children(dir) {
            let r = if rel.is_empty() { idx.name_lower(c).to_string() } else { format!("{rel}\\{}", idx.name_lower(c)) };
            out.insert(r.clone(), (idx.is_dir(c), if idx.is_dir(c) { 0 } else { idx.size(c) }));
            if idx.is_dir(c) {
                stack.push((c, r));
            }
        }
    }
    out
}

#[test]
#[ignore]
fn live_c_folder_matches_walk() {
    need_admin();
    // The repo's own frontend folder: it exists wherever this runs (on C:, the only disk this test reads).
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("repo root").join("src").to_string_lossy().into_owned();
    let folder = folder.as_str();
    let s = scan_c();
    let top = find(&s.idx, folder);
    let walk = scan_walk(Path::new(folder), folder, 4096, false, false, &|_| {}, &AtomicBool::new(false)).expect("walk");
    let (m, w) = (listing(&s.idx, top), listing(&walk, ROOT));
    let only_mft: Vec<_> = m.iter().filter(|(k, v)| w.get(*k) != Some(v)).take(20).collect();
    let only_walk: Vec<_> = w.iter().filter(|(k, v)| m.get(*k) != Some(v)).take(20).collect();
    println!("{folder}: MFT {} entries, walk {} entries", m.len(), w.len());
    println!("  differ (MFT side): {only_mft:?}");
    println!("  differ (walk side): {only_walk:?}");
    let (mt, wt) = (s.idx.subtree(top), walk.subtree(ROOT));
    println!("  files {} / {}  logical bytes {} / {}", mt.files, wt.files, mt.size, wt.size);
    assert!(only_mft.is_empty() && only_walk.is_empty(), "the MFT and the walk disagree");
    assert_eq!((mt.files, mt.size), (wt.files, wt.size));
}

// ---- known files in a temp folder ----

/// The temp folder; deleted on drop, so also when an assertion fails.
struct TempTree(PathBuf);

impl Drop for TempTree {
    fn drop(&mut self) {
        match fs::remove_dir_all(&self.0) {
            Ok(()) => println!("deleted {}", self.0.display()),
            Err(e) => eprintln!("could not delete {}: {e}", self.0.display()),
        }
    }
}

fn bytes(len: usize, seed: u8) -> Vec<u8> {
    (0..len).map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed)).collect()
}

fn put(p: &Path, len: usize) {
    let mut f = File::create(p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
    f.write_all(&bytes(len, 7)).unwrap();
    f.sync_all().unwrap();
}

fn ioctl(f: &File, code: u32, input: Option<&[u8]>) {
    use windows_sys::Win32::System::IO::DeviceIoControl;
    let (ptr, len) = input.map_or((std::ptr::null(), 0), |b| (b.as_ptr() as *const _, b.len() as u32));
    let mut ret = 0u32;
    // SAFETY: the handle is the open file; the input buffer lives through the call; no output.
    let ok = unsafe { DeviceIoControl(f.as_raw_handle() as _, code, ptr, len, std::ptr::null_mut(), 0, &mut ret, std::ptr::null_mut()) };
    assert!(ok != 0, "DeviceIoControl {code:#x}: {}", std::io::Error::last_os_error());
}

/// 10 MiB logical, only the first 64 KiB written; the rest is a sparse hole.
fn make_sparse(p: &Path) {
    use windows_sys::Win32::System::Ioctl::{FILE_ZERO_DATA_INFORMATION, FSCTL_SET_SPARSE, FSCTL_SET_ZERO_DATA};
    let mut f = File::create(p).unwrap();
    f.write_all(&bytes(64 << 10, 3)).unwrap();
    ioctl(&f, FSCTL_SET_SPARSE, None);
    f.set_len(10 * MIB).unwrap();
    let z = FILE_ZERO_DATA_INFORMATION { FileOffset: 64 << 10, BeyondFinalZero: (10 * MIB) as i64 };
    // SAFETY: plain old data viewed as bytes for the call.
    let raw = unsafe { std::slice::from_raw_parts(&z as *const _ as *const u8, std::mem::size_of::<FILE_ZERO_DATA_INFORMATION>()) };
    ioctl(&f, FSCTL_SET_ZERO_DATA, Some(raw));
    f.sync_all().unwrap();
}

/// `%TEMP%\alphadisk-live-<pid>-<nanos>`, as a plain `C:\…` path with the real names (no 8.3).
fn temp_root(prefix: &str) -> PathBuf {
    let base = fs::canonicalize(std::env::temp_dir()).expect("temp folder");
    let s = base.to_string_lossy();
    let plain = s.strip_prefix(r"\\?\").unwrap_or(&s).to_string();
    assert!(plain.to_ascii_uppercase().starts_with("C:\\"), "the temp folder must be on C: ({plain})");
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().subsec_nanos();
    PathBuf::from(plain).join(format!("{prefix}-{}-{nanos}", std::process::id()))
}

const UNICODE: &str = "año-ñandú-😀.txt";
const MANY_LINKS: usize = 60;
const MANY_FILES: usize = 2000;

/// Every known file (the 4 + 61 hard-link names each listed) with its logical size, relative to the temp
/// folder; `deleted.txt` was created and deleted.
struct Known {
    want: Vec<(String, u64)>,
    links3: Vec<String>,
    many_links: Vec<String>,
}

/// Creates the edge cases as normal files under `root` (no disk tools: std and two FSCTLs on the file).
fn make_known_files(root: &Path) -> Known {
    let r = |rel: &str| root.join(rel);
    // 1. Three folders deep (non-resident: too big for the record).
    fs::create_dir_all(r(r"a\b\c")).unwrap();
    put(&r(r"a\b\c\deep.txt"), 1234);
    // 2. Resident data.
    put(&r("tiny.txt"), 100);
    // 3. A plain big file.
    put(&r("big.bin"), 5_000_000);
    // 4. Two files grown in turns, 64 KiB at a time, so their clusters interleave.
    {
        let (mut a, mut b) = (File::create(r("fragmented.bin")).unwrap(), File::create(r("other.bin")).unwrap());
        for i in 0..16 {
            a.write_all(&bytes(64 << 10, i)).unwrap();
            a.sync_data().unwrap();
            b.write_all(&bytes(64 << 10, i + 100)).unwrap();
            b.sync_data().unwrap();
        }
        a.sync_all().unwrap();
        b.sync_all().unwrap();
    }
    // 5. Hard links in other folders.
    put(&r("link-target.txt"), 5000);
    let links3: Vec<String> = [r"h1\link-a.txt", r"h2\link-b.txt", r"h3\deeper\link-c.txt"].iter().map(|s| s.to_string()).collect();
    for l in &links3 {
        fs::create_dir_all(r(l).parent().unwrap()).unwrap();
        fs::hard_link(r("link-target.txt"), r(l)).unwrap();
    }
    // 6. 61 names: the $FILE_NAMEs do not fit in one record, so they spread over an $ATTRIBUTE_LIST.
    put(&r("many-links.txt"), 3000);
    fs::create_dir(r("links")).unwrap();
    let many_links: Vec<String> = (0..MANY_LINKS).map(|i| format!(r"links\link-{i:02}.txt")).collect();
    for l in &many_links {
        fs::hard_link(r("many-links.txt"), r(l)).unwrap();
    }
    // 7. A name outside the BMP.
    put(&r(UNICODE), 321);
    // 8. An alternate data stream: adds to the allocation, not to the size, and is no entry of its own.
    put(&r("withstream.txt"), 12);
    {
        let mut f = File::create(r("withstream.txt:extra")).unwrap();
        f.write_all(&bytes(2000, 9)).unwrap();
        f.sync_all().unwrap();
    }
    // 9. Sparse.
    make_sparse(&r("sparse.bin"));
    // 10. Many small files in one folder.
    fs::create_dir(r("many")).unwrap();
    for i in 0..MANY_FILES {
        fs::write(r(&format!(r"many\f{i:04}.txt")), b"0123456789").unwrap();
    }
    // 11. Created and deleted.
    put(&r("deleted.txt"), 500);
    fs::remove_file(r("deleted.txt")).unwrap();
    // Flush the link targets again, now that their records hold every name.
    for t in ["link-target.txt", "many-links.txt"] {
        File::options().append(true).open(r(t)).unwrap().sync_all().unwrap();
    }

    let mut want: Vec<(String, u64)> = vec![
        (r"a\b\c\deep.txt".into(), 1234),
        ("tiny.txt".into(), 100),
        ("big.bin".into(), 5_000_000),
        ("fragmented.bin".into(), MIB),
        ("other.bin".into(), MIB),
        ("link-target.txt".into(), 5000),
        ("many-links.txt".into(), 3000),
        (UNICODE.into(), 321),
        ("withstream.txt".into(), 12),
        ("sparse.bin".into(), 10 * MIB),
    ];
    want.extend(links3.iter().map(|l| (l.clone(), 5000)));
    want.extend(many_links.iter().map(|l| (l.clone(), 3000)));
    want.extend((0..MANY_FILES).map(|i| (format!(r"many\f{i:04}.txt"), 10)));
    Known { want, links3, many_links }
}

/// Bytes on disk of a file's main stream (`GetCompressedFileSizeW`: what a sparse file really takes).
fn on_disk(p: &Path) -> u64 {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetCompressedFileSizeW;
    let w: Vec<u16> = p.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let mut high = 0u32;
    // SAFETY: `w` is NUL terminated and `high` a valid out pointer.
    let low = unsafe { GetCompressedFileSizeW(w.as_ptr(), &mut high) };
    ((high as u64) << 32) | low as u64
}

/// The setup of `live_c_known_files_in_temp` checked through the normal file API (no admin needed), so a
/// broken setup shows up before an elevated run.
#[test]
#[ignore]
fn known_files_setup_without_admin() {
    let root = temp_root("alphadisk-live");
    fs::create_dir(&root).unwrap();
    let _cleanup = TempTree(root.clone());
    let k = make_known_files(&root);
    for (rel, size) in &k.want {
        assert_eq!(fs::metadata(root.join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}")).len(), *size, "{rel}");
    }
    assert_eq!(fs::read(root.join("withstream.txt:extra")).unwrap().len(), 2000);
    assert!(on_disk(&root.join("sparse.bin")) < MIB, "sparse.bin takes {} bytes", on_disk(&root.join("sparse.bin")));
    assert!(!root.join("deleted.txt").exists());
    assert_eq!(fs::read_dir(root.join("links")).unwrap().count(), MANY_LINKS);
    // The helper of the USN tests: folders open too, and the names of one file share its record.
    let (top, link) = (record_of_path(&root), record_of_path(&root.join("link-target.txt")));
    assert!(top > 15 && link > 15 && top != link, "{top} {link}");
    assert_eq!(record_of_path(&root.join(&k.links3[2])), link);
    assert_ne!(record_of_path(&root.join("links")), top);
    println!("{} names checked in {}; its record {top}", k.want.len(), root.display());
}

#[test]
#[ignore]
fn live_c_known_files_in_temp() {
    need_admin();
    let root = temp_root("alphadisk-live");
    fs::create_dir(&root).unwrap();
    let _cleanup = TempTree(root.clone());
    println!("temp folder {}", root.display());
    let Known { want, links3, many_links } = make_known_files(&root);
    assert_eq!(fs::metadata(root.join("withstream.txt")).unwrap().len(), 12);

    // A raw read sees what NTFS has written to the disk, which lags a little behind its cache, so the
    // scan is repeated until every name is there with its size.
    let base = root.to_string_lossy().to_string();
    let full = |rel: &str| format!("{base}\\{rel}");
    let deleted = full("deleted.txt");
    let mut attempt = 0;
    let s = loop {
        attempt += 1;
        std::thread::sleep(Duration::from_secs(if attempt == 1 { 3 } else { 10 }));
        let s = scan_c();
        let stale: Vec<&str> = want.iter().filter(|(p, n)| s.idx.find_path(&full(p)).map(|id| s.idx.size(id)) != Some(*n)).map(|(p, _)| p.as_str()).collect();
        let ghost = s.idx.find_path(&deleted).is_some();
        println!("scan {attempt}: {} ms, {} of {} names not on disk yet, deleted.txt {}", s.ms, stale.len(), want.len(), if ghost { "still there" } else { "gone" });
        if (stale.is_empty() && !ghost) || attempt == 4 {
            if !stale.is_empty() {
                println!("  still missing or stale: {:?}", &stale[..stale.len().min(20)]);
            }
            break s;
        }
    };
    let idx = &s.idx;
    let cluster = s.meta.geometry.cluster_size;
    let size_alloc = |rel: &str| {
        let id = find(idx, &full(rel));
        (idx.size(id), idx.alloc(id))
    };

    // Paths resolve in any case.
    let deep = find(idx, &full(r"A\B\C\DEEP.TXT"));
    assert_eq!((idx.size(deep), idx.alloc(deep)), (1234, cluster));
    assert_eq!(size_alloc("tiny.txt"), (100, 0), "resident data takes no clusters");
    assert_eq!(size_alloc("big.bin"), (5_000_000, round_up(5_000_000, cluster)));
    assert_eq!(size_alloc("fragmented.bin"), (MIB, MIB));
    assert_eq!(size_alloc("other.bin"), (MIB, MIB));

    // Hard links: every name found, one primary, one record, the size on each.
    let check_links = |names: &[String], size: u64| -> EntryId {
        let ids: Vec<EntryId> = names.iter().map(|n| find(idx, &full(n))).collect();
        let primaries: Vec<EntryId> = ids.iter().copied().filter(|&i| !idx.flags(i).has(Flags::LINK_SECONDARY)).collect();
        assert_eq!(primaries.len(), 1, "exactly one primary among {names:?}");
        let rec = idx.record_of(ids[0]).expect("an MFT record");
        assert!(ids.iter().all(|&i| idx.record_of(i) == Some(rec)), "one record for every name");
        let mut of_rec = idx.entries_for_record(rec);
        of_rec.sort_unstable();
        let mut sorted = ids.clone();
        sorted.sort_unstable();
        assert_eq!(of_rec, sorted, "entries_for_record gives exactly these names");
        assert!(ids.iter().all(|&i| idx.size(i) == size), "the size on every name");
        primaries[0]
    };
    let mut four = vec!["link-target.txt".to_string()];
    four.extend(links3.iter().map(|s| s.to_string()));
    check_links(&four, 5000);
    let mut sixty_one = vec!["many-links.txt".to_string()];
    sixty_one.extend(many_links.iter().cloned());
    let primary = check_links(&sixty_one, 3000);
    let links_dir = find(idx, &full("links"));
    let in_links = idx.parent(primary) == links_dir;
    assert_eq!(idx.subtree(links_dir).files, in_links as u64, "links\\ counts the file only if its primary lives there");

    let u = find(idx, &full(UNICODE));
    assert_eq!(idx.name(u), UNICODE);
    assert_eq!(idx.size(u), 321);

    let (ws_size, ws_alloc) = size_alloc("withstream.txt");
    assert_eq!(ws_size, 12, "the stream adds no size");
    let stream = round_up(2000, cluster);
    assert!(ws_alloc >= stream && ws_alloc <= stream + cluster, "the stream adds its clusters: alloc {ws_alloc}");
    assert!(idx.find_path(&full("withstream.txt:extra")).is_none(), "a stream is not an entry");

    let (sp_size, sp_alloc) = size_alloc("sparse.bin");
    assert_eq!(sp_size, 10 * MIB);
    assert!(sp_alloc < MIB, "sparse.bin allocates {sp_alloc} bytes");

    let many = find(idx, &full("many"));
    assert_eq!(idx.children(many).len(), MANY_FILES);
    assert_eq!(idx.subtree(many).files, MANY_FILES as u64);

    assert!(idx.find_path(&deleted).is_none(), "a deleted file is not in the index");

    // The whole folder counts every file once, hard links included.
    let top = find(idx, &base);
    let files = 10 + MANY_FILES as u64;
    let size = 1234 + 100 + 5_000_000 + 2 * MIB + 5000 + 3000 + 321 + 12 + 10 * MIB + MANY_FILES as u64 * 10;
    let t = idx.subtree(top);
    println!("temp folder: {} files, {} bytes, {} allocated; sparse.bin allocates {sp_alloc}; withstream.txt {ws_alloc}", t.files, t.size, t.alloc);
    println!(
        "MFT: {} records, {} bad ({} whole but not parsed), {} kept without runs; scans needed: {attempt}",
        s.meta.records, s.meta.bad, s.meta.bad_in_use, s.meta.lost_runs
    );
    assert_eq!((t.files, t.size), (files, size));
}

// ---- live changes (USN journal) ----

/// File references: record number in the low 48 bits.
const REF_RECORD: u64 = 0x0000_FFFF_FFFF_FFFF;

fn geometry(nv: &NtfsVolumeData) -> NtfsGeometry {
    NtfsGeometry {
        bytes_per_sector: nv.bytes_per_sector,
        cluster_size: nv.bytes_per_cluster as u64,
        mft_lcn: nv.mft_start_lcn,
        record_size: nv.bytes_per_record,
    }
}

/// A FILE record (fixups applied) attribute by attribute, for the log: the header, then per attribute its type,
/// name, form and flags; for non-resident ones the VCNs, the header offsets, the sizes and the mapping pairs in
/// hex with what the decoder makes of them.
fn dump_record(rec: &[u8]) -> Vec<String> {
    let r16 = |b: &[u8], o: usize| b.get(o..o + 2).map_or(0, |s| u16::from_le_bytes([s[0], s[1]]) as u64);
    let r32 = |b: &[u8], o: usize| b.get(o..o + 4).map_or(0, |s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]) as u64);
    let r64 = |b: &[u8], o: usize| b.get(o..o + 8).map_or(0, |s| u64::from_le_bytes(s.try_into().unwrap()));
    let hex = |b: &[u8]| b.iter().map(|x| format!("{x:02X}")).collect::<Vec<_>>().join(" ");
    let mut out = vec![format!(
        "header: usa {:#x}/{} seq {} links {} first attr {:#x} flags {:#06x} used {} of {} base {:#x}",
        r16(rec, 4),
        r16(rec, 6),
        r16(rec, 0x10),
        r16(rec, 0x12),
        r16(rec, 0x14),
        r16(rec, 0x16),
        r32(rec, 0x18),
        r32(rec, 0x1C),
        r64(rec, 0x20)
    )];
    let mut off = r16(rec, 0x14) as usize;
    for _ in 0..64 {
        let ty = r32(rec, off);
        if ty == 0xFFFF_FFFF || off + 0x18 > rec.len() {
            out.push(format!("@{off:#x}: end ({ty:#x})"));
            break;
        }
        let len = r32(rec, off + 4) as usize;
        let Some(a) = rec.get(off..off + len).filter(|_| len >= 0x18) else {
            out.push(format!("@{off:#x}: type {ty:#x} with length {len}: past the record"));
            break;
        };
        let (name_len, name_off, flags) = (a[9] as usize, r16(a, 0x0A) as usize, r16(a, 0x0C));
        let units: Vec<u16> = a.get(name_off..name_off + 2 * name_len).unwrap_or(&[]).chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        let name = String::from_utf16_lossy(&units);
        if a[8] == 0 {
            out.push(format!("@{off:#x}: type {ty:#x} {name:?} resident, flags {flags:#06x}, len {len}, value {} bytes at {:#x}", r32(a, 0x10), r16(a, 0x14)));
        } else {
            let run_off = r16(a, 0x20) as usize;
            let runs = a.get(run_off..).unwrap_or(&[]);
            let decoded = match decode_runlist(runs) {
                Ok(v) => format!("{} runs, {} clusters", v.len(), v.iter().map(|e| e.clusters).sum::<u64>()),
                Err(e) => format!("error: {e}"),
            };
            out.push(format!(
                "@{off:#x}: type {ty:#x} {name:?} non-resident, flags {flags:#06x}, len {len}, name at {name_off:#x}, vcn {}..{}, runs at {run_off:#x}, cu {}, alloc {} size {} init {} total@0x40 {}",
                r64(a, 0x10),
                r64(a, 0x18),
                a.get(0x22).copied().unwrap_or(0),
                r64(a, 0x28),
                r64(a, 0x30),
                r64(a, 0x38),
                if len >= 0x48 { r64(a, 0x40).to_string() } else { "-".into() }
            ));
            out.push(format!("      runs: {}  -> {decoded}", hex(runs)));
        }
        off += len;
    }
    out
}

/// MFT record of a file or folder (its file reference without the sequence number).
fn record_of_path(p: &Path) -> u64 {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_FLAG_BACKUP_SEMANTICS, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE,
        FILE_SHARE_READ, FILE_SHARE_WRITE,
    };
    // Attributes only, no data access, sharing everything; a folder only opens with backup semantics.
    let f = File::options()
        .access_mode(FILE_READ_ATTRIBUTES)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(p)
        .unwrap_or_else(|e| panic!("{}: {e}", p.display()));
    // SAFETY: a zeroed BY_HANDLE_FILE_INFORMATION is a valid out buffer; the handle is open.
    let info = unsafe {
        let mut info: BY_HANDLE_FILE_INFORMATION = std::mem::zeroed();
        assert!(GetFileInformationByHandle(f.as_raw_handle() as _, &mut info) != 0, "{}", std::io::Error::last_os_error());
        info
    };
    (((info.nFileIndexHigh as u64) << 32) | info.nFileIndexLow as u64) & REF_RECORD
}

#[test]
#[ignore]
fn live_usn_read_record_on_real_records() {
    need_admin();
    let h = VolumeHandle::open("C:").expect("open \\\\.\\C: read-only");
    let nv = h.ntfs_data().expect("FSCTL_GET_NTFS_VOLUME_DATA");
    let geo = geometry(&nv);
    let journal = query_journal(&h).expect("FSCTL_QUERY_USN_JOURNAL");
    println!("USN journal: {journal:?}");
    assert!(journal.is_some(), "C: has an active USN journal");

    // System records.
    let mft = read_record(&h, 0, &geo).expect("FSCTL_GET_NTFS_FILE_RECORD").expect("record 0 is in use");
    assert_eq!(mft.names.first().map(|n| n.name.as_str()), Some("$MFT"));
    println!("$MFT: size {} (MftValidDataLength {}), {} data pieces", mft.size, nv.mft_valid_data_length, mft.data_runs.len());
    let root = read_record(&h, 5, &geo).unwrap().expect("record 5 is in use");
    assert!(root.is_dir && root.names.iter().any(|n| n.name == "."), "{root:?}");

    // How NTFS hands records out (ruling R7: fixups already applied). Every one must parse either way, with
    // its runs; any that does not is dumped attribute by attribute.
    const SAMPLE: u64 = 65_536;
    let (mut raw, mut fixed, mut in_use, mut errors, mut lost) = (0u32, 0u32, 0u32, Vec::new(), Vec::new());
    let mut dumps: Vec<(u64, String, Vec<u8>)> = Vec::new();
    for r in 0..SAMPLE {
        let bytes = match file_record(&h, r, geo.record_size) {
            Ok(Some(b)) => b,
            Ok(None) => continue,
            Err(e) => {
                errors.push(format!("{r}: {e}"));
                continue;
            }
        };
        if has_raw_fixups(&bytes, geo.bytes_per_sector) {
            raw += 1;
        } else {
            fixed += 1;
        }
        let problem = match read_record(&h, r, &geo) {
            Ok(Some(rec)) => {
                in_use += 1;
                rec.lost_runs.then(|| {
                    lost.push(r);
                    "kept without its runs (lost_runs)".to_string()
                })
            }
            Ok(None) => None,
            Err(e) => {
                errors.push(format!("{r}: {e}"));
                Some(e.to_string())
            }
        };
        if let Some(p) = problem.filter(|_| dumps.len() < 16) {
            dumps.push((r, p, bytes));
        }
    }
    println!("records 0..{SAMPLE} through FSCTL_GET_NTFS_FILE_RECORD: {in_use} in use; fixups still raw in {raw}, applied in {fixed}");
    println!("  failed to parse: {}  kept without runs: {}", errors.len(), lost.len());
    for (r, why, bytes) in &dumps {
        println!("  record {r}: {why}");
        for line in dump_record(bytes) {
            println!("    {line}");
        }
    }
    assert!(errors.is_empty(), "{} records failed: {:?}", errors.len(), &errors[..errors.len().min(10)]);
    assert!(lost.is_empty(), "{} records lost runs: {:?}", lost.len(), &lost[..lost.len().min(10)]);

    // Known files: names, sizes and parents, by their file reference.
    let dir = temp_root("alphadisk-usn-rec");
    fs::create_dir_all(dir.join("sub")).unwrap();
    let _cleanup = TempTree(dir.clone());
    // A name long enough to cross the end of the record's first 512 bytes.
    let long = format!("{}.txt", "n".repeat(150));
    let files: Vec<(String, u64)> = vec![("short.txt".into(), 100), ("big.bin".into(), 3 * MIB), (long.clone(), 4321)];
    for (n, len) in &files {
        put(&dir.join(n), *len as usize);
    }
    put(&dir.join("a.txt"), 777);
    fs::hard_link(dir.join("a.txt"), dir.join("sub").join("b.txt")).unwrap();
    let (dir_rec, sub_rec) = (record_of_path(&dir), record_of_path(&dir.join("sub")));
    let folder = read_record(&h, dir_rec, &geo).unwrap().expect("the temp folder's record");
    assert!(folder.is_dir);
    for (n, len) in &files {
        let r = record_of_path(&dir.join(n));
        let bytes = file_record(&h, r, geo.record_size).unwrap().expect("in use");
        let rec = read_record(&h, r, &geo).unwrap().expect("in use");
        let names: Vec<(u64, &str)> = rec.names.iter().map(|x| (x.parent_record, x.name.as_str())).collect();
        let fixups = if has_raw_fixups(&bytes, geo.bytes_per_sector) { "raw" } else { "applied" };
        println!("  record {r}: {} bytes, fixups {fixups}, name lengths {:?}", rec.size, names.iter().map(|x| x.1.len()).collect::<Vec<_>>());
        assert!(names.contains(&(dir_rec, n.as_str())), "{n}: {names:?}");
        assert_eq!(rec.size, *len, "{n}");
        assert!(rec.in_use && !rec.is_dir && rec.base.is_none());
    }
    let a = read_record(&h, record_of_path(&dir.join("a.txt")), &geo).unwrap().expect("in use");
    let mut links: Vec<(u64, &str)> = a.names.iter().map(|x| (x.parent_record, x.name.as_str())).collect();
    links.sort_unstable();
    let mut want = vec![(dir_rec, "a.txt"), (sub_rec, "b.txt")];
    want.sort_unstable();
    assert_eq!(links, want, "both hard links");
    assert_eq!(a.size, 777);
    // A deleted file's record is no longer in use (or already holds another file).
    let gone = record_of_path(&dir.join("short.txt"));
    fs::remove_file(dir.join("short.txt")).unwrap();
    let after = read_record(&h, gone, &geo).unwrap();
    assert!(after.is_none_or(|r| !r.names.iter().any(|x| x.name == "short.txt")), "short.txt is gone");
}

struct Quiet;
impl Sink for Quiet {
    fn progress(&self, _: &VolumeStatus) {}
    fn changed(&self, _: &str) {}
    fn reset(&self, _: &str) {}
}

/// Polls `f` until it gives `Some`, up to `limit`.
fn wait_for<T>(limit: Duration, mut f: impl FnMut() -> Option<T>) -> Option<T> {
    let t = Instant::now();
    loop {
        if let Some(v) = f() {
            return Some(v);
        }
        if t.elapsed() > limit {
            return None;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
#[ignore]
fn live_usn_reflects_create_grow_delete_under_2s() {
    need_admin();
    let dir = temp_root("alphadisk-usn");
    fs::create_dir(&dir).unwrap();
    let _cleanup = TempTree(dir.clone());
    // The engine's own data folder (settings, bench log) is a fresh one too; C: is only read.
    let data = temp_root("alphadisk-usn-data");
    fs::create_dir(&data).unwrap();
    let _data_cleanup = TempTree(data.clone());
    let bench = data.join("bench.jsonl");
    let e = Engine::new(data.clone(), Arc::new(Quiet), true);
    e.set_bench(Some(bench.clone()));
    let t0 = Instant::now();
    e.set_volumes(vec!["C:".to_string()]);
    let ready = wait_for(Duration::from_secs(120), || e.status().volumes.into_iter().find(|v| v.letter == "C:" && v.phase == Phase::Ready));
    let st = ready.unwrap_or_else(|| panic!("C: never got ready: {:?}", e.status()));
    println!("C: ready in {} ms: mode {:?}, up to date {}, {} files", t0.elapsed().as_millis(), st.mode, st.up_to_date, st.files);
    assert_eq!(st.mode, Mode::Mft, "fast mode");
    assert!(st.up_to_date, "the USN journal is followed");
    // Damaged records re-read and the end of the journal replayed, right after the scan.
    let catch_up = wait_for(Duration::from_secs(60), || fs::read_to_string(&bench).ok()?.lines().find(|l| l.contains("usn catch-up")).map(String::from));
    println!("{}", catch_up.as_deref().unwrap_or("no catch-up line in the bench log"));
    for l in fs::read_to_string(&bench).unwrap_or_default().lines() {
        println!("  bench: {l}");
    }

    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().subsec_nanos();
    let name = format!("alphadisk-usn-{}{nanos}.bin", std::process::id());
    let file = dir.join(&name);
    // The size the index has for the file; `None` when it is not there.
    let size_now = || {
        let p = e.search(&name, SortKey::Match);
        p.rows.first().map(|r| r.size).filter(|_| p.total == 1)
    };
    let until = |want: Option<u64>| -> u128 {
        let t = Instant::now();
        wait_for(Duration::from_secs(10), || (size_now() == want).then_some(())).map_or(u128::MAX, |_| t.elapsed().as_millis())
    };

    // 1. Created, 1 MiB.
    {
        let mut f = File::create(&file).unwrap();
        f.write_all(&bytes(MIB as usize, 1)).unwrap();
    }
    let create = until(Some(MIB));
    let row = e.search(&name, SortKey::Match).rows.first().cloned();
    println!("created: {create} ms  {:?}", row.as_ref().map(|r| (&r.dir, r.size, r.alloc)));
    // 2. Grown to 2 MiB.
    {
        let mut f = File::options().append(true).open(&file).unwrap();
        f.write_all(&bytes(MIB as usize, 2)).unwrap();
    }
    let grow = until(Some(2 * MIB));
    let grown = e.search(&name, SortKey::Match).rows.first().cloned();
    println!("grown: {grow} ms  {:?}", grown.as_ref().map(|r| (r.id, r.size, r.alloc)));
    // 3. Deleted.
    fs::remove_file(&file).unwrap();
    let delete = until(None);
    println!("deleted: {delete} ms");
    println!("latencies: create {create} ms, grow {grow} ms, delete {delete} ms (goal < 2000 each)");

    let row = row.expect("the new file was found");
    assert_eq!(row.dir.to_lowercase(), dir.to_string_lossy().to_lowercase(), "the file sits in its folder");
    assert_eq!(grown.map(|r| r.id), Some(row.id), "growing keeps the id");
    let old = e.with_index_rows("C:", |_, _, rows| rows(&[row.id])).unwrap_or_default();
    assert!(old.first().is_some_and(|r| r.deleted && r.name == name), "the old row reads deleted: {old:?}");
    e.shutdown();
    assert!(create < 2000 && grow < 2000 && delete < 2000, "create {create} ms, grow {grow} ms, delete {delete} ms");
}

// ---- saved index (task 11) ----

/// The bench lines whose event starts with one of `prefixes`.
fn bench_events(log: &Path, prefixes: &[&str]) -> Vec<String> {
    fs::read_to_string(log).unwrap_or_default().lines().filter(|l| prefixes.iter().any(|p| l.contains(&format!("\"event\":\"{p}")))).map(String::from).collect()
}

/// C: by the MFT, closed (the index is saved), changed while closed, opened again: the saved index answers
/// at once and the journal catches it up from the saved position. The engine's data folder (settings, the
/// saved index, the bench log) is a fresh temp folder.
#[test]
#[ignore]
fn live_snapshot_reopens_c_and_catches_up() {
    need_admin();
    let dir = temp_root("alphadisk-snap");
    fs::create_dir(&dir).unwrap();
    let _cleanup = TempTree(dir.clone());
    let data = temp_root("alphadisk-snap-data");
    fs::create_dir(&data).unwrap();
    let _data_cleanup = TempTree(data.clone());
    let bench = data.join("bench.jsonl");
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().subsec_nanos();
    let gone = format!("alphadisk-snap-gone-{}{nanos}.bin", std::process::id());
    let born = format!("alphadisk-snap-born-{}{nanos}.bin", std::process::id());
    put(&dir.join(&gone), 4096);
    let count = |e: &Engine, name: &str| e.search(name, SortKey::Match).total;

    // 1. First run: indexed, then closed.
    {
        let e = Engine::new(data.clone(), Arc::new(Quiet), true);
        e.set_bench(Some(bench.clone()));
        e.set_volumes(vec!["C:".to_string()]);
        let ready = wait_for(Duration::from_secs(120), || e.status().volumes.into_iter().find(|v| v.letter == "C:" && v.phase == Phase::Ready));
        let st = ready.unwrap_or_else(|| panic!("C: never got ready: {:?}", e.status()));
        assert_eq!((st.mode, st.up_to_date), (Mode::Mft, true), "fast mode, journal followed");
        assert!(wait_for(Duration::from_secs(10), || (count(&e, &gone) == 1).then_some(())).is_some(), "{gone} indexed before closing");
        let t = Instant::now();
        e.shutdown();
        println!("first run closed (index saved) in {} ms", t.elapsed().as_millis());
    }
    let saved: Vec<PathBuf> = fs::read_dir(data.join("index")).unwrap().map(|x| x.unwrap().path()).collect();
    println!("saved: {:?} ({} bytes)", saved, saved.first().map_or(0, |p| fs::metadata(p).map_or(0, |m| m.len())));
    assert_eq!(saved.len(), 1);

    // 2. While closed: one file deleted, one created.
    fs::remove_file(dir.join(&gone)).unwrap();
    put(&dir.join(&born), MIB as usize);

    // 3. Second run: data at once, then caught up through the journal.
    let e = Engine::new(data.clone(), Arc::new(Quiet), true);
    e.set_bench(Some(bench.clone()));
    let t0 = Instant::now();
    e.set_volumes(vec!["C:".to_string()]);
    let shown = wait_for(Duration::from_secs(20), || (count(&e, "explorer.exe") > 0).then(|| t0.elapsed().as_millis()));
    let at_shown = e.status().volumes.into_iter().find(|v| v.letter == "C:");
    println!("second run: data in {shown:?} ms; status then {at_shown:?}");
    let caught = wait_for(Duration::from_secs(120), || {
        e.status().volumes.into_iter().find(|v| v.letter == "C:" && v.phase == Phase::Ready && v.up_to_date).map(|_| t0.elapsed().as_millis())
    });
    println!("caught up (Ready, up to date) in {caught:?} ms");
    let born_found = wait_for(Duration::from_secs(10), || (count(&e, &born) == 1).then_some(()));
    let gone_left = count(&e, &gone);
    println!("created while closed: {}; deleted while closed still listed: {gone_left}", if born_found.is_some() { "found" } else { "missing" });
    for l in bench_events(&bench, &["snapshot", "usn", "index C:"]) {
        println!("  bench: {l}");
    }
    let st = e.status().volumes.remove(0);
    e.shutdown();
    let shown = shown.expect("the saved index never answered");
    assert!(caught.is_some(), "never caught up: {st:?}");
    assert_eq!(st.mode, Mode::Mft);
    assert!(bench_events(&bench, &["usn resume C:"]).len() == 1, "caught up through the journal, not rescanned");
    assert!(born_found.is_some(), "{born} (created while closed) is in");
    assert_eq!(gone_left, 0, "{gone} (deleted while closed) is out");
    assert!(shown < 2000, "data on screen in {shown} ms (goal < 2000)");
}

// ---- open and reveal from an elevated process ----

/// Whether process `pid` runs elevated, read from its token (`None`: it could not be opened).
fn process_elevated(pid: u32) -> Option<bool> {
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
    use windows_sys::Win32::System::Threading::{OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION};
    // SAFETY: plain handle calls; every handle opened here is closed here.
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if p.is_null() {
            return None;
        }
        let mut tok: HANDLE = std::ptr::null_mut();
        let ok = OpenProcessToken(p, TOKEN_QUERY, &mut tok);
        CloseHandle(p);
        if ok == 0 {
            return None;
        }
        let mut e = TOKEN_ELEVATION { TokenIsElevated: 0 };
        let mut len = 0u32;
        let ok = GetTokenInformation(tok, TokenElevation, &mut e as *mut _ as *mut _, std::mem::size_of::<TOKEN_ELEVATION>() as u32, &mut len);
        CloseHandle(tok);
        (ok != 0).then_some(e.TokenIsElevated != 0)
    }
}

/// Visible top-level windows whose title contains `needle`: (window, title, owning process).
fn windows_titled(needle: &str) -> Vec<(isize, String, u32)> {
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible};
    struct Acc(String, Vec<(isize, String, u32)>);
    unsafe extern "system" fn each(hwnd: HWND, l: LPARAM) -> i32 {
        // SAFETY: `l` is the `Acc` passed below, alive for the whole EnumWindows call.
        let acc = &mut *(l as *mut Acc);
        if IsWindowVisible(hwnd) != 0 {
            let mut buf = [0u16; 512];
            let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
            let title = String::from_utf16_lossy(&buf[..n.max(0) as usize]);
            if title.contains(&acc.0) {
                let mut pid = 0u32;
                GetWindowThreadProcessId(hwnd, &mut pid);
                acc.1.push((hwnd as isize, title, pid));
            }
        }
        1
    }
    let mut acc = Acc(needle.to_string(), Vec::new());
    // SAFETY: the callback only reads window text and pids into `acc`.
    unsafe { EnumWindows(Some(each), &mut acc as *mut Acc as LPARAM) };
    acc.1
}

/// What Ctrl+↵ and ↵ do in an elevated AlphaDisk: open a file with its program and show it in Explorer. Neither
/// may run elevated. The «file» is a .cmd that writes `whoami /groups` (integrity SIDs: medium S-1-16-8192,
/// high S-1-16-12288, the same in every language) and exits; the Explorer window is checked through its process
/// token, then closed (only that window, which this test opened).
#[test]
#[ignore]
fn live_open_and_reveal_from_admin_are_not_elevated() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};
    need_admin();
    let root = temp_root("alphadisk-open");
    fs::create_dir_all(&root).unwrap();
    let _tree = TempTree(root.clone());
    let out = root.join("groups.txt");
    let cmd = root.join("check.cmd");
    fs::write(&cmd, format!("@echo off\r\nwhoami /groups > \"{}\"\r\n", out.display())).unwrap();

    // Ctrl+↵: open with its program.
    alphadisk_lib::shell::open_unelevated(&cmd.to_string_lossy()).expect("open");
    let t = Instant::now();
    let mut text = String::new();
    while t.elapsed() < Duration::from_secs(15) {
        if let Ok(s) = fs::read_to_string(&out) {
            if s.contains("S-1-16-") {
                text = s;
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    assert!(!text.is_empty(), "the opened program did not run within 15 s");
    let medium = text.contains("S-1-16-8192");
    let high = text.contains("S-1-16-12288");
    println!("open: program ran in {} ms; integrity medium {medium}, high {high}", t.elapsed().as_millis());
    assert!(medium && !high, "what Ctrl+↵ opens must not be elevated");

    // ↵: show it selected in Explorer.
    let folder = root.file_name().unwrap().to_string_lossy().to_string();
    alphadisk_lib::shell::reveal_unelevated(&out.to_string_lossy()).expect("reveal");
    let t = Instant::now();
    let mut found = Vec::new();
    while t.elapsed() < Duration::from_secs(15) && found.is_empty() {
        found = windows_titled(&folder);
        std::thread::sleep(Duration::from_millis(200));
    }
    assert!(!found.is_empty(), "no Explorer window on {folder} within 15 s");
    for (hwnd, title, pid) in &found {
        let elevated = process_elevated(*pid);
        println!("reveal: window «{title}» of process {pid}, elevated {elevated:?}, in {} ms", t.elapsed().as_millis());
        assert_eq!(elevated, Some(false), "the Explorer window must not be elevated");
        // SAFETY: a message to a window this test opened.
        unsafe { PostMessageW(*hwnd as _, WM_CLOSE, 0, 0) };
    }
    std::thread::sleep(Duration::from_millis(800));
}

/// Memory per entry and search speed on the real index. No goal asserts yet (task 12 adds them).
#[test]
#[ignore]
fn live_c_index_bytes_and_search_p95() {
    need_admin();
    let idx = scan_c().idx;
    let heap = idx.heap_bytes();
    let per_entry = heap as f64 / idx.len() as f64;
    println!("{} entries, index {:.1} MB, {per_entry:.1} B per entry (goal {MAX_B_PER_ENTRY})", idx.len(), heap as f64 / MB);
    let clock = Clock { now: 1_795_629_600, utc_offset_secs: -10_800 };
    // Every query is measured and printed before any goal is checked, so one miss does not hide the rest.
    let mut slow = Vec::new();
    for (query, base) in LIVE_QUERIES.iter().zip(BASELINE_P95_MS) {
        let q = parse(query, &clock);
        let mut hits = search::search(&idx, &q, SortKey::Match, &|| false).expect("warm-up run").len();
        let mut times: Vec<f64> = Vec::new();
        for _ in 0..20 {
            let t = Instant::now();
            hits = search::search(&idx, &q, SortKey::Match, &|| false).expect("search").len();
            times.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        times.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let p95 = times[18];
        println!(
            "{query:>24}: {hits} hits, min {:.1} ms, median {:.1} ms, p95 {p95:.1} ms ({:.2}x the 0.1 baseline {base} ms; goal 50 ms)",
            times[0],
            times[10],
            p95 / base
        );
        assert!(hits > 0, "{query}");
        if p95 > 1.10 * base {
            slow.push(format!("{query}: p95 {p95:.1} ms > 1.10 x {base} ms"));
        }
    }
    assert!(per_entry <= MAX_B_PER_ENTRY, "index {per_entry:.1} B per entry (goal {MAX_B_PER_ENTRY})");
    assert!(slow.is_empty(), "slower than 0.1: {slow:?}");
}
