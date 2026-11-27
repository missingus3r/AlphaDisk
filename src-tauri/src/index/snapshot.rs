//! The saved index of a volume (`data_dir\index\<serial-hex>.bin`), and what to do with it at startup.
//!
//! File: a fixed header (magic `ADSK`, format version, volume serial, mode, USN journal position, date),
//! then the index as `Index::write_to` lays it out (tombstones dropped), then a 64-bit checksum (XXH3) of
//! everything before it. It is written to `<name>.tmp` and renamed over the old one, so a reader never
//! sees half a file. `load` checks the checksum over the whole file before decoding anything, so a
//! damaged or cut file is rejected without trusting any of its counts.
use crate::index::mft::usn::JournalState;
use crate::index::Index;
use crate::model::Mode;
use std::fs::{self, File};
use std::hash::Hasher;
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;
use twox_hash::XxHash3_64;

pub const MAGIC: [u8; 4] = *b"ADSK";
pub const VERSION: u32 = 2;
/// Bytes of the fixed header.
pub const HEADER_LEN: usize = 40;
/// Bytes of the checksum at the end.
pub const CHECKSUM_LEN: usize = 8;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SnapshotHeader {
    pub version: u32,
    pub volume_serial: u32,
    /// How the index was built (an MFT index carries the record map the USN journal needs).
    pub mode: Mode,
    /// MFT mode, journal followed: the journal and the USN the index has every change up to.
    pub journal: Option<JournalState>,
    /// Unix seconds.
    pub saved_at: i64,
}

impl SnapshotHeader {
    /// A header for now, in the current format version.
    pub fn new(volume_serial: u32, mode: Mode, journal: Option<JournalState>) -> Self {
        let saved_at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        SnapshotHeader { version: VERSION, volume_serial, mode, journal, saved_at }
    }
}

/// What a volume does at startup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartupPlan {
    /// Nothing usable saved: a full pass.
    FullScan,
    /// The saved index is shown and the journal brings it up to date from `from_usn`.
    LoadThenCatchUp { from_usn: i64 },
    /// The saved index is shown (it may be out of date) while a full pass replaces it.
    LoadThenRescan,
}

/// Write buffer of `save` and read buffer of `load`.
const BUF: usize = 1 << 20;

fn bad(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("saved index: {msg}"))
}

fn checksum() -> XxHash3_64 {
    XxHash3_64::with_seed(0)
}

impl SnapshotHeader {
    /// Magic, version, serial, mode, journal (present, id, next USN), date: `HEADER_LEN` bytes.
    fn encode(&self) -> [u8; HEADER_LEN] {
        let mut b = [0u8; HEADER_LEN];
        b[0..4].copy_from_slice(&MAGIC);
        b[4..8].copy_from_slice(&VERSION.to_le_bytes());
        b[8..12].copy_from_slice(&self.volume_serial.to_le_bytes());
        b[12] = match self.mode {
            Mode::Mft => 0,
            Mode::Walk => 1,
        };
        if let Some(j) = self.journal {
            b[13] = 1;
            b[16..24].copy_from_slice(&j.journal_id.to_le_bytes());
            b[24..32].copy_from_slice(&j.next_usn.to_le_bytes());
        }
        b[32..40].copy_from_slice(&self.saved_at.to_le_bytes());
        b
    }

    fn decode(b: &[u8; HEADER_LEN]) -> io::Result<Self> {
        let u32_at = |o: usize| u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
        let u64_at = |o: usize| u64::from_le_bytes(std::array::from_fn(|i| b[o + i]));
        if b[0..4] != MAGIC {
            return Err(bad("not an AlphaDisk index"));
        }
        let version = u32_at(4);
        if version != VERSION {
            return Err(bad(&format!("format version {version}, this build reads {VERSION}")));
        }
        let mode = match b[12] {
            0 => Mode::Mft,
            1 => Mode::Walk,
            _ => return Err(bad("mode")),
        };
        let journal = match b[13] {
            0 => None,
            1 => Some(JournalState { journal_id: u64_at(16), next_usn: u64_at(24) as i64 }),
            _ => return Err(bad("journal flag")),
        };
        Ok(SnapshotHeader { version, volume_serial: u32_at(8), mode, journal, saved_at: u64_at(32) as i64 })
    }
}

/// Hashes everything written through it.
struct HashingWriter<W: Write> {
    inner: W,
    hash: XxHash3_64,
}

impl<W: Write> Write for HashingWriter<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = self.inner.write(buf)?;
        self.hash.write(&buf[..n]);
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// Writes `idx` under `h` to `path` atomically: everything goes to `<path>.tmp`, which then replaces
/// `path` in one step (`fs::rename`: `MoveFileExW` with `MOVEFILE_REPLACE_EXISTING`, or its POSIX-rename
/// equivalent). The folder is created if needed. The index is streamed (no copy of it is built in memory).
/// Not flushed to the disk before the rename (closing must be quick): after a power cut the file may be
/// damaged, which `load` sees, and the volume is scanned again.
pub fn save(path: &Path, h: &SnapshotHeader, idx: &Index) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = tmp_path(path);
    let written = (|| -> io::Result<()> {
        let mut w = HashingWriter { inner: BufWriter::with_capacity(BUF, File::create(&tmp)?), hash: checksum() };
        w.write_all(&h.encode())?;
        idx.write_to(&mut w)?;
        let sum = w.hash.finish();
        let mut f = w.inner;
        f.write_all(&sum.to_le_bytes())?;
        f.into_inner().map_err(|e| e.into_error())?;
        Ok(())
    })();
    match written.and_then(|()| fs::rename(&tmp, path)) {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            Err(e)
        }
    }
}

/// Reads a saved index. `Err` when the magic, the version, the checksum or the length do not match: the
/// checksum is verified over the whole file first (a streaming pass), so nothing is decoded from a damaged
/// file; then the index is decoded and must end exactly where the checksum starts.
pub fn load(path: &Path) -> io::Result<(SnapshotHeader, Index)> {
    let mut f = File::open(path)?;
    let len = f.metadata()?.len();
    if len < (HEADER_LEN + CHECKSUM_LEN) as u64 {
        return Err(bad("too short"));
    }
    let body = len - CHECKSUM_LEN as u64;
    // 1. Checksum of everything before the last 8 bytes.
    {
        let mut hash = checksum();
        let mut buf = vec![0u8; BUF];
        let mut left = body;
        while left > 0 {
            let k = left.min(BUF as u64) as usize;
            f.read_exact(&mut buf[..k])?;
            hash.write(&buf[..k]);
            left -= k as u64;
        }
        let mut sum = [0u8; CHECKSUM_LEN];
        f.read_exact(&mut sum)?;
        if u64::from_le_bytes(sum) != hash.finish() {
            return Err(bad("checksum does not match"));
        }
    }
    // 2. Header and index, which must use up exactly the bytes before the checksum.
    f.seek(SeekFrom::Start(0))?;
    let mut r = BufReader::with_capacity(BUF, f).take(body);
    let mut hb = [0u8; HEADER_LEN];
    r.read_exact(&mut hb)?;
    let h = SnapshotHeader::decode(&hb)?;
    let idx = Index::read_from(&mut r)?;
    if r.limit() != 0 {
        return Err(bad("bytes left after the index"));
    }
    Ok((h, idx))
}

/// What to do with a volume at startup, from its saved header (if any), its journal now (`None`: not
/// active, or not an MFT volume), the mode it runs in now and its serial.
pub fn startup_plan(saved: Option<&SnapshotHeader>, live: Option<&JournalState>, mode: Mode, volume_serial: u32) -> StartupPlan {
    let Some(s) = saved.filter(|s| s.volume_serial == volume_serial) else {
        return StartupPlan::FullScan;
    };
    match (mode, s.mode, s.journal, live) {
        (Mode::Mft, Mode::Mft, Some(j), Some(l)) if j.journal_id == l.journal_id && j.next_usn <= l.next_usn => StartupPlan::LoadThenCatchUp { from_usn: j.next_usn },
        _ => StartupPlan::LoadThenRescan,
    }
}

/// `path` with `.tmp` added: where `save` writes before the rename.
pub fn tmp_path(path: &Path) -> std::path::PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(".tmp");
    s.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::{EntryId, Flags, NewEntry, ROOT};
    use crate::testutil::fake_index;

    const T: i64 = 1_790_000_000;

    fn add(idx: &mut Index, parent: EntryId, name: &str, size: u64, dir: bool, record: u64) -> EntryId {
        let flags = Flags(if dir { Flags::DIR } else { 0 });
        let id = idx.add(NewEntry { parent, name, size, alloc: size.div_ceil(4096) * 4096, mtime: T + record as i64, flags });
        idx.set_record(id, record);
        id
    }

    /// An MFT-like index with tombstones: folders and files with their records, a hard link, names whose
    /// lowercase differs (ASCII, accents, one whose lowercase is longer), then live changes: a folder
    /// removed with its files, a file removed, a rename and move, a grown file, a new hidden file.
    fn sample() -> Index {
        let mut idx = Index::with_unit("C:", 4096);
        idx.set_record(ROOT, 5);
        let users = add(&mut idx, ROOT, "Users", 0, true, 100);
        let br = add(&mut idx, users, "usuario", 0, true, 101);
        let desk = add(&mut idx, br, "Desktop", 0, true, 102);
        add(&mut idx, desk, "Foto Ñandú.JPG", 5000, false, 103);
        let ist = add(&mut idx, desk, "İstanbul.txt", 10, false, 104);
        let tmp = add(&mut idx, ROOT, "Temp", 0, true, 105);
        add(&mut idx, tmp, "a.log", 100, false, 106);
        add(&mut idx, tmp, "b.log", 200, false, 107);
        let win = add(&mut idx, ROOT, "Windows", 0, true, 108);
        add(&mut idx, win, "notepad.exe", 70_000, false, 109);
        let link = idx.add(NewEntry { parent: desk, name: "notepad.exe", size: 70_000, alloc: 73_728, mtime: T, flags: Flags(Flags::LINK_SECONDARY) });
        idx.set_record(link, 109);
        let video = add(&mut idx, desk, "clip.mp4", 1 << 20, false, 111);
        idx.add(NewEntry { parent: desk, name: "old.txt", size: 10, alloc: 4096, mtime: -5, flags: Flags(0) });
        idx.finalize();
        let new = idx.insert(NewEntry { parent: desk, name: "Nuevo.PDF", size: 3000, alloc: 4096, mtime: T + 9, flags: Flags(Flags::HIDDEN) });
        idx.set_record(new, 110);
        idx.remove(tmp);
        idx.remove(video);
        idx.rename(ist, users, "estambul.TXT");
        idx.update_size(new, 9000, 12_288, T + 10);
        idx
    }

    #[test]
    fn compacted_keeps_live_entries_in_order() {
        let idx = sample();
        assert!(idx.tombstones() > 0 && idx.dead_bytes() > 0, "the sample removes and renames");
        let back = idx.compacted().unwrap();
        let live = live_ids(&idx);
        assert_eq!(back.len(), live.len());
        assert!(!back.needs_compaction() && back.tombstones() == 0 && back.dead_bytes() == 0);
        assert_eq!(back.unit(), idx.unit());
        // Same order, new ids: the n-th live entry is entry n.
        for (new, &old) in live.iter().enumerate() {
            let new = new as EntryId;
            assert_eq!(back.path(new), idx.path(old));
            assert_eq!(back.name_lower(new), idx.name_lower(old));
            assert_eq!((back.size(new), back.alloc(new), back.mtime(new)), (idx.size(old), idx.alloc(old), idx.mtime(old)));
            assert_eq!((back.category(new), back.is_dir(new)), (idx.category(old), idx.is_dir(old)));
            if back.is_dir(new) {
                assert_eq!(back.subtree(new), idx.subtree(old), "{}", idx.path(old));
                assert_eq!(back.children(new).len(), idx.children(old).len(), "{}", idx.path(old));
            }
        }
    }

    fn live_ids(idx: &Index) -> Vec<EntryId> {
        (0..idx.len() as EntryId).filter(|&id| idx.is_live(id)).collect()
    }

    fn child_names(idx: &Index, id: EntryId) -> Vec<String> {
        let mut v: Vec<String> = idx.children(id).iter().map(|&c| idx.name(c).to_string()).collect();
        v.sort();
        v
    }

    /// A fixed header (`new` stamps the clock, which can tick between two calls).
    fn header() -> SnapshotHeader {
        let journal = Some(JournalState { journal_id: 0x01D9_0000_1234, next_usn: 77_000_000 });
        SnapshotHeader { saved_at: T, ..SnapshotHeader::new(0xABCD_0123, Mode::Mft, journal) }
    }

    /// `sample()` saved in a temp folder: (folder, path, file bytes).
    fn saved_sample() -> (tempfile::TempDir, std::path::PathBuf, Vec<u8>) {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("index").join("abcd0123.bin");
        save(&path, &header(), &sample()).unwrap();
        let bytes = fs::read(&path).unwrap();
        (d, path, bytes)
    }

    /// The bytes with the checksum recomputed: a file whose damage only the decoder can see.
    fn reseal(mut body: Vec<u8>) -> Vec<u8> {
        let mut h = XxHash3_64::with_seed(0);
        h.write(&body);
        body.extend_from_slice(&h.finish().to_le_bytes());
        body
    }

    #[test]
    fn roundtrip_preserves_entries_and_aggregates() {
        let idx = sample();
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("index").join("abcd0123.bin");
        save(&path, &header(), &idx).unwrap();
        assert!(path.exists() && !tmp_path(&path).exists(), "written through a temporary file, renamed");
        let (h, back) = load(&path).unwrap();
        assert_eq!(h, header());
        assert_eq!(back.unit(), 4096);
        assert_eq!(back.mtime(back.find_path("C:\\Users\\usuario\\Desktop\\old.txt").unwrap()), 0, "a date before 1970 is stored as 0");

        // Tombstones compacted: the live entries, in the same order, with nothing else.
        let live = live_ids(&idx);
        assert!(live.len() < idx.len());
        assert_eq!(back.len(), live.len());
        for (new, &old) in live.iter().enumerate() {
            let new = new as EntryId;
            assert!(back.is_live(new));
            assert_eq!(back.path(new), idx.path(old));
            assert_eq!(back.name_lower(new), idx.name_lower(old), "{}", idx.path(old));
            assert_eq!(
                (back.size(new), back.alloc(new), back.mtime(new), back.flags(new), back.category(new), back.is_dir(new)),
                (idx.size(old), idx.alloc(old), idx.mtime(old), idx.flags(old), idx.category(old), idx.is_dir(old)),
                "{}",
                idx.path(old)
            );
            assert_eq!(back.record_of(new), idx.record_of(old), "{}", idx.path(old));
            if idx.is_dir(old) {
                assert_eq!(back.subtree(new), idx.subtree(old), "{}", idx.path(old));
                assert_eq!(child_names(&back, new), child_names(&idx, old), "{}", idx.path(old));
            }
        }
        assert_eq!(back.subtree(ROOT).files, 5, "photo, estambul, notepad once, nuevo, old");
        assert!(back.find_path("C:\\Temp").is_none() && back.find_path("C:\\Users\\usuario\\Desktop\\clip.mp4").is_none());
        assert_eq!(back.name_lower(back.find_path("C:\\Users\\estambul.txt").unwrap()), "estambul.txt");

        // The MFT record map: the same entries per record, the counted hard link first.
        let paths = |i: &Index, r: u64| i.entries_for_record(r).iter().map(|&e| i.path(e)).collect::<Vec<_>>();
        for r in [5, 100, 102, 103, 104, 106, 109, 110, 111] {
            assert_eq!(paths(&back, r), paths(&idx, r), "record {r}");
        }
        assert_eq!(paths(&back, 109), ["C:\\Windows\\notepad.exe", "C:\\Users\\usuario\\Desktop\\notepad.exe"]);

        // Live changes go on as before on the loaded index.
        let mut back = back;
        let desk = back.find_path("C:\\Users\\usuario\\Desktop").unwrap();
        let before = back.subtree(ROOT).alloc;
        let id = back.insert(NewEntry { parent: desk, name: "otro.png", size: 1, alloc: 4096, mtime: T, flags: Flags(0) });
        assert_eq!(back.subtree(ROOT).alloc, before + 4096);
        assert_eq!(back.path(id), "C:\\Users\\usuario\\Desktop\\otro.png");
        assert_eq!(back.children(desk).len(), child_names(&idx, idx.find_path("C:\\Users\\usuario\\Desktop").unwrap()).len() + 1);

        // A walked index (no record map) too.
        let walked = fake_index(&[("C:\\a\\x.mp4", 4096, 1), ("C:\\a\\b\\Y.png", 8192, 2), ("C:\\z.txt", 3, 3)]);
        let wpath = d.path().join("index").join("walk.bin");
        let wh = SnapshotHeader::new(7, Mode::Walk, None);
        save(&wpath, &wh, &walked).unwrap();
        let (wh2, wback) = load(&wpath).unwrap();
        assert_eq!(wh2, wh);
        assert_eq!(wback.len(), walked.len());
        for id in 0..walked.len() as EntryId {
            assert_eq!((wback.path(id), wback.record_of(id)), (walked.path(id), None));
            assert_eq!(wback.subtree(id), walked.subtree(id));
        }
        assert!(wback.entries_for_record(5).is_empty());
    }

    #[test]
    fn truncated_snapshot_is_rejected() {
        let (d, _path, bytes) = saved_sample();
        let n = bytes.len();
        assert!(n > HEADER_LEN + CHECKSUM_LEN + 100, "{n}");
        for cut in [0, 3, 7, HEADER_LEN - 1, HEADER_LEN + 9, n / 2, n - 1] {
            let p = d.path().join(format!("cut-{cut}.bin"));
            fs::write(&p, &bytes[..cut]).unwrap();
            assert!(load(&p).is_err(), "cut to {cut} of {n} bytes");
        }
        // The length has to close: a valid checksum over a payload with bytes left over is not enough.
        let mut body = bytes[..n - CHECKSUM_LEN].to_vec();
        body.extend_from_slice(&[0u8; 16]);
        let p = d.path().join("longer.bin");
        fs::write(&p, reseal(body)).unwrap();
        assert!(load(&p).is_err(), "bytes after the index");
        // And the payload cut short under a valid checksum.
        let p = d.path().join("shorter.bin");
        fs::write(&p, reseal(bytes[..n - CHECKSUM_LEN - 5].to_vec())).unwrap();
        assert!(load(&p).is_err(), "index cut short");
    }

    #[test]
    fn corrupted_byte_is_rejected() {
        let (d, path, bytes) = saved_sample();
        assert!(load(&path).is_ok());
        let n = bytes.len();
        for at in [0, 5, 9, 20, HEADER_LEN + 2, n / 3, n / 2, n - CHECKSUM_LEN - 1, n - 1] {
            let mut b = bytes.clone();
            b[at] ^= 0x40;
            let p = d.path().join(format!("flip-{at}.bin"));
            fs::write(&p, &b).unwrap();
            assert!(load(&p).is_err(), "byte {at} of {n} flipped");
        }
        // Magic and version are checked even under a valid checksum.
        let body = &bytes[..n - CHECKSUM_LEN];
        let mut magic = body.to_vec();
        magic[..4].copy_from_slice(b"ADSX");
        let mut version = body.to_vec();
        version[4..8].copy_from_slice(&(VERSION + 1).to_le_bytes());
        let mut old = body.to_vec();
        old[4..8].copy_from_slice(&(VERSION - 1).to_le_bytes());
        for (name, b) in [("magic", magic), ("version", version), ("old-version", old)] {
            let p = d.path().join(format!("{name}.bin"));
            fs::write(&p, reseal(b)).unwrap();
            assert!(load(&p).is_err(), "wrong {name}");
        }
    }

    #[test]
    fn startup_plan_cases() {
        let j = |id: u64, usn: i64| JournalState { journal_id: id, next_usn: usn };
        let mft = SnapshotHeader::new(42, Mode::Mft, Some(j(9, 1000)));
        let walk = SnapshotHeader::new(42, Mode::Walk, None);
        let no_journal = SnapshotHeader::new(42, Mode::Mft, None);
        let live = j(9, 5000);
        // Nothing saved, or saved for another volume.
        assert_eq!(startup_plan(None, Some(&live), Mode::Mft, 42), StartupPlan::FullScan);
        assert_eq!(startup_plan(Some(&mft), Some(&live), Mode::Mft, 43), StartupPlan::FullScan);
        assert_eq!(startup_plan(Some(&walk), None, Mode::Walk, 43), StartupPlan::FullScan);
        // MFT, same journal, saved position not past the live one: caught up from there.
        assert_eq!(startup_plan(Some(&mft), Some(&live), Mode::Mft, 42), StartupPlan::LoadThenCatchUp { from_usn: 1000 });
        assert_eq!(startup_plan(Some(&mft), Some(&j(9, 1000)), Mode::Mft, 42), StartupPlan::LoadThenCatchUp { from_usn: 1000 });
        // Another journal (re-created), or a saved position the journal never reached.
        assert_eq!(startup_plan(Some(&mft), Some(&j(10, 5000)), Mode::Mft, 42), StartupPlan::LoadThenRescan);
        assert_eq!(startup_plan(Some(&mft), Some(&j(9, 999)), Mode::Mft, 42), StartupPlan::LoadThenRescan);
        // Saved in walk mode.
        assert_eq!(startup_plan(Some(&walk), None, Mode::Walk, 42), StartupPlan::LoadThenRescan);
        // The mode changed.
        assert_eq!(startup_plan(Some(&walk), Some(&live), Mode::Mft, 42), StartupPlan::LoadThenRescan);
        assert_eq!(startup_plan(Some(&mft), None, Mode::Walk, 42), StartupPlan::LoadThenRescan);
        // No journal now, or none when it was saved.
        assert_eq!(startup_plan(Some(&mft), None, Mode::Mft, 42), StartupPlan::LoadThenRescan);
        assert_eq!(startup_plan(Some(&no_journal), Some(&live), Mode::Mft, 42), StartupPlan::LoadThenRescan);
    }

    /// Linux: what the process holds now and at its peak (`VmRSS`, `VmHWM`), in MB.
    #[cfg(not(windows))]
    fn commit_mb() -> (f64, f64) {
        let text = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
        let kb = |k: &str| text.lines().find_map(|l| l.strip_prefix(k)).and_then(|v| v.trim().trim_end_matches("kB").trim().parse::<f64>().ok()).unwrap_or(0.0);
        (kb("VmRSS:") * 1024.0 / MB, kb("VmHWM:") * 1024.0 / MB)
    }

    /// Commit charge of this process now and at its peak, in MB.
    #[cfg(windows)]
    fn commit_mb() -> (f64, f64) {
        use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
        use windows_sys::Win32::System::Threading::GetCurrentProcess;
        // SAFETY: a zeroed PROCESS_MEMORY_COUNTERS with its size set is a valid out buffer.
        unsafe {
            let mut c: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
            c.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
            K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb);
            (c.PagefileUsage as f64 / MB, c.PeakPagefileUsage as f64 / MB)
        }
    }

    const MB: f64 = 1024.0 * 1024.0;

    /// Release only: `cargo test --release --lib snapshot_load_4_8m -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn snapshot_load_4_8m_under_1500ms() {
        use std::time::Instant;
        const N: usize = 4_800_000;
        let t = Instant::now();
        let idx = crate::testutil::realistic_index(N);
        let (files, folders_alloc, heap) = (idx.subtree(ROOT).files, idx.subtree(ROOT).alloc, idx.heap_bytes());
        println!("built {} entries ({files} files) in {} ms; index heap {:.1} MB; commit {:?} MB", idx.len(), t.elapsed().as_millis(), heap as f64 / MB, commit_mb());

        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("index").join("abcd0123.bin");
        let before = commit_mb().0;
        let t = Instant::now();
        save(&path, &header(), &idx).unwrap();
        let save_ms = t.elapsed().as_millis();
        let bytes = fs::metadata(&path).unwrap().len();
        println!("save: {save_ms} ms, {bytes} bytes ({:.1} MB, {:.1} B per entry); commit before {before:.1} MB, after {:.1} MB", bytes as f64 / MB, bytes as f64 / N as f64, commit_mb().0);
        let sample: Vec<(String, u64)> = (0..N as EntryId).step_by(99_991).map(|id| (idx.path(id), idx.alloc(id))).collect();
        drop(idx);

        let base = commit_mb().0;
        let mut best = u128::MAX;
        for round in 1..=3 {
            let t = Instant::now();
            let (h, back) = load(&path).unwrap();
            let ms = t.elapsed().as_millis();
            best = best.min(ms);
            println!("load {round}: {ms} ms; index heap {:.1} MB; commit {:.1} MB over the base {base:.1} MB", back.heap_bytes() as f64 / MB, commit_mb().0 - base);
            assert_eq!(h, header());
            assert_eq!(back.len(), N);
            assert_eq!((back.subtree(ROOT).files, back.subtree(ROOT).alloc), (files, folders_alloc));
            for (id, (p, alloc)) in (0..N as EntryId).step_by(99_991).zip(&sample) {
                assert_eq!((&back.path(id), back.alloc(id)), (p, *alloc));
            }
        }
        println!("peak commit of the test {:.1} MB", commit_mb().1);
        assert!(best < 1500, "load took {best} ms (goal < 1500 ms)");
    }
}
