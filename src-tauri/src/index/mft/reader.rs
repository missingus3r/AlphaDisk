//! Full `$MFT` pass: turns a raw NTFS volume (any `Read + Seek`: a volume handle, or a synthetic image in
//! the unit tests) into an `Index`.
//!
//! 1. Boot sector → geometry → record 0 (`$MFT`) → where the MFT lives. A fragmented `$MFT` can have an
//!    `$ATTRIBUTE_LIST`: the rest of its runs sit in extension records, which are read in rounds until
//!    every piece is known (an extension record may itself live in a piece found in an earlier round).
//! 2. The MFT is read in ~4 MB chunks in VCN order on the calling thread; a rayon pool parses them in
//!    parallel, and the calling thread merges each chunk into the index in order (so ids are
//!    deterministic). Only the records of a few chunks are alive at a time.
//! 3. Extension records add their names and sizes to their base record. Parents are resolved at the end:
//!    an entry whose parent is not an in-use folder (or that sits in a loop) goes under `ROOT`.
use super::{parse_attr_list, parse_boot, parse_record, DataRuns, Extent, FileName, MftError, NtfsGeometry, RawRecord};
use crate::categories::classify_ext;
use crate::index::{EntryId, Flags, Index, NewEntry, ScanProgress, ROOT};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{self, Read, Seek, SeekFrom};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;

/// MFT record of the volume's root folder (its entry is `ROOT`).
pub const ROOT_RECORD: u64 = 5;
/// `$BadClus`: its `$Bad` stream spans the whole volume as one sparse run, and NTFS does not always flag it
/// sparse, so its allocated size can read as the volume size. It counts as 0 (a healthy disk has no bad
/// clusters; the few a failing one has are not worth reading the runlist for).
pub(crate) const BADCLUS_RECORD: u64 = 8;
/// The MFT is read and parsed in chunks of about this size (a whole number of records).
const CHUNK_BYTES: u64 = 4 << 20;
/// NTFS caps an attribute list at 256 KiB.
const MAX_ATTR_LIST: u64 = 256 << 10;
/// "No record" in the per-entry parent records.
const NO_RECORD: u32 = u32::MAX;

const FILE_ATTRIBUTE_HIDDEN: u32 = 0x0002;
const FILE_ATTRIBUTE_SYSTEM: u32 = 0x0004;
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;

#[derive(Clone, Debug)]
pub struct MftMeta {
    pub geometry: NtfsGeometry,
    /// FILE record slots in `$MFT` (its data size divided by the record size).
    pub records: u64,
    /// Slots skipped as free: not in use, or never written (no `FILE` signature).
    pub unused: u64,
    /// Slots skipped as damaged: a `FILE`/`BAAD` record that does not parse (torn write, corruption).
    pub bad: u64,
    /// Those damaged slots, by record number. A record being written while it was read can be read again
    /// through NTFS, which hands out a consistent copy.
    pub bad_records: Vec<u64>,
    /// Records of entries that went under the root because their folder is one of `bad_records`: once that
    /// folder is read again they belong back in it.
    pub bad_children: Vec<u64>,
    /// Of `bad`, the slots whose update sequence was fine and whose header says in use: files whose
    /// attributes did not parse, missing from the index (until re-read through NTFS).
    pub bad_in_use: u64,
    /// Records in use kept without some of their runs (`RawRecord::lost_runs`): their names and sizes are in.
    pub lost_runs: u64,
}

/// Reads the whole MFT of an NTFS volume and returns a finalized index whose root is named `root_name`.
/// `progress` gets running totals (files, allocated bytes, bytes by extension category) after every chunk.
pub fn scan_mft<R: Read + Seek>(
    dev: &mut R,
    root_name: &str,
    progress: &dyn Fn(ScanProgress),
    cancel: &AtomicBool,
) -> Result<(Index, MftMeta), MftError> {
    scan_chunked(dev, root_name, progress, cancel, CHUNK_BYTES)
}

/// Builds the index from already parsed records, in any order (pure; what `scan_mft` does per chunk).
pub fn mft_index_from_records(records: impl IntoIterator<Item = RawRecord>, root_name: &str) -> Index {
    let mut b = Builder::new(root_name, 0, 1);
    for r in records {
        b.push(r);
    }
    b.finish(&[]).0
}

fn interrupted() -> MftError {
    MftError::Io(io::Error::new(io::ErrorKind::Interrupted, "scan cancelled"))
}

fn read_at<R: Read + Seek>(dev: &mut R, off: u64, buf: &mut [u8]) -> Result<(), MftError> {
    dev.seek(SeekFrom::Start(off))?;
    dev.read_exact(buf)?;
    Ok(())
}

fn scan_chunked<R: Read + Seek>(
    dev: &mut R,
    root_name: &str,
    progress: &dyn Fn(ScanProgress),
    cancel: &AtomicBool,
    chunk_bytes: u64,
) -> Result<(Index, MftMeta), MftError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(interrupted());
    }
    let mut sector = [0u8; 512];
    read_at(dev, 0, &mut sector)?;
    let geo = parse_boot(&sector)?;
    let rs = geo.record_size as u64;
    let mut first = vec![0u8; rs as usize];
    read_at(dev, geo.mft_lcn.checked_mul(geo.cluster_size).ok_or(MftError::BadBoot)?, &mut first)?;
    let rec0 = parse_record(&mut first, 0, geo.bytes_per_sector)?;
    let map = mft_map(dev, &geo, &rec0)?;
    let records = rec0.size / rs;
    let total = records * rs;
    let chunk = (chunk_bytes / rs).max(1) * rs;
    let mut meta = MftMeta {
        geometry: geo,
        records,
        unused: 0,
        bad: 0,
        bad_records: Vec::new(),
        bad_children: Vec::new(),
        bad_in_use: 0,
        lost_runs: 0,
    };
    let mut b = Builder::new(root_name, records, geo.cluster_size);

    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(2, 4);
    let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().map_err(|e| MftError::Io(io::Error::other(e)))?;
    let (tx, rx) = mpsc::channel::<(u64, Option<Parsed>, Vec<u8>)>();
    let (rsz, bps) = (rs as usize, geo.bytes_per_sector);
    pool.in_place_scope(|s| -> Result<(), MftError> {
        let mut spare: Vec<Vec<u8>> = Vec::new();
        let mut parked: BTreeMap<u64, Parsed> = BTreeMap::new();
        let (mut off, mut sent, mut merged, mut in_flight) = (0u64, 0u64, 0u64, 0usize);
        while off < total || in_flight > 0 {
            // Read ahead while a worker is free; otherwise wait for a parsed chunk.
            if off < total && in_flight <= threads {
                if cancel.load(Ordering::Relaxed) {
                    return Err(interrupted());
                }
                let mut buf = spare.pop().unwrap_or_default();
                buf.resize(chunk.min(total - off) as usize, 0);
                map.read(dev, off, &mut buf)?;
                let (tx, id, first) = (tx.clone(), sent, off / rs);
                s.spawn(move |_| {
                    let parsed = catch_unwind(AssertUnwindSafe(|| parse_chunk(&mut buf, first, rsz, bps))).ok();
                    let _ = tx.send((id, parsed, buf));
                });
                off += chunk.min(total - off);
                sent += 1;
                in_flight += 1;
                continue;
            }
            let (id, parsed, buf) = rx.recv().map_err(|_| MftError::Io(io::Error::other("MFT parser gone")))?;
            in_flight -= 1;
            spare.push(buf);
            parked.insert(id, parsed.ok_or_else(|| MftError::Io(io::Error::other("MFT parser panicked")))?);
            while let Some(p) = parked.remove(&merged) {
                merged += 1;
                meta.unused += p.unused;
                meta.bad += p.bad;
                meta.bad_records.extend(p.bad_records);
                meta.bad_in_use += p.bad_in_use;
                meta.lost_runs += p.lost_runs;
                for r in p.records {
                    b.push(r);
                }
                progress(b.progress.clone());
            }
        }
        Ok(())
    })?;
    if cancel.load(Ordering::Relaxed) {
        return Err(interrupted());
    }
    let (idx, bad_children) = b.finish(&meta.bad_records);
    meta.bad_children = bad_children;
    Ok((idx, meta))
}

/// One parsed chunk: the records in use (base and extension), and how many slots were skipped.
#[derive(Default)]
struct Parsed {
    records: Vec<RawRecord>,
    unused: u64,
    bad: u64,
    bad_records: Vec<u64>,
    bad_in_use: u64,
    lost_runs: u64,
}

/// Header flag of a FILE record in use (the header sits in the first stride, clear of the fixups).
const RECORD_IN_USE: u8 = 0x01;

fn parse_chunk(buf: &mut [u8], first: u64, rs: usize, bps: u32) -> Parsed {
    let mut out = Parsed::default();
    for (i, slot) in buf.chunks_exact_mut(rs).enumerate() {
        let claimed = slot.starts_with(b"FILE") || slot.starts_with(b"BAAD");
        match parse_record(slot, first + i as u64, bps) {
            Ok(mut r) if r.in_use => {
                out.lost_runs += r.lost_runs as u64;
                // Runs only matter for $MFT itself, which was read before the pass.
                r.data_runs = Vec::new();
                r.attr_list_refs = Vec::new();
                r.attr_list_runs = None;
                out.records.push(r);
            }
            Err(e) if claimed => {
                out.bad += 1;
                out.bad_records.push(first + i as u64);
                // A torn record says nothing for sure; one whose fixups held is a file that did not parse.
                let whole = !matches!(e, MftError::BadFixup | MftError::BadSignature);
                if whole && slot.get(0x16).is_some_and(|f| f & RECORD_IN_USE != 0) {
                    out.bad_in_use += 1;
                }
            }
            _ => out.unused += 1,
        }
    }
    out
}

// ---- where the MFT lives ----

/// `$MFT` byte offsets → volume clusters, from its runs placed at their VCNs (gaps allowed while the
/// pieces are still being found).
struct MftMap {
    cluster: u64,
    /// `(first vcn, clusters, lcn)`, sorted by VCN, not overlapping; `lcn` `None` for a sparse run.
    runs: Vec<(u64, u64, Option<u64>)>,
}

impl MftMap {
    fn new(pieces: &[DataRuns], cluster: u64) -> Result<Self, MftError> {
        let mut runs = Vec::new();
        for p in pieces {
            let mut vcn = p.start_vcn;
            for e in &p.runs {
                runs.push((vcn, e.clusters, e.lcn));
                vcn = vcn.checked_add(e.clusters).ok_or(MftError::BadRunlist)?;
            }
        }
        runs.sort_unstable_by_key(|r| r.0);
        if runs.windows(2).any(|w| w[0].0 + w[0].1 > w[1].0) {
            return Err(MftError::BadRunlist);
        }
        Ok(MftMap { cluster, runs })
    }

    /// Bytes mapped without a gap from offset 0.
    fn contiguous_len(&self) -> u64 {
        let mut next = 0u64;
        for &(vcn, n, _) in &self.runs {
            if vcn != next {
                break;
            }
            next += n;
        }
        next.saturating_mul(self.cluster)
    }

    /// The run holding byte `pos` of the MFT, and the bytes of it from `pos` on.
    fn locate(&self, pos: u64) -> Option<((u64, u64, Option<u64>), u64)> {
        let vcn = pos / self.cluster;
        let i = self.runs.partition_point(|r| r.0 <= vcn).checked_sub(1)?;
        let run = self.runs[i];
        let end = run.0.checked_add(run.1)?.checked_mul(self.cluster)?;
        if pos < end {
            Some((run, end - pos))
        } else {
            None
        }
    }

    fn covers(&self, off: u64, len: u64) -> bool {
        let Some(end) = off.checked_add(len) else { return false };
        let mut pos = off;
        while pos < end {
            match self.locate(pos) {
                Some((_, left)) => pos += left,
                None => return false,
            }
        }
        true
    }

    fn read<R: Read + Seek>(&self, dev: &mut R, off: u64, buf: &mut [u8]) -> Result<(), MftError> {
        let mut done = 0usize;
        while done < buf.len() {
            let pos = off + done as u64;
            let ((vcn, _, lcn), left) = self.locate(pos).ok_or(MftError::Truncated)?;
            let take = left.min((buf.len() - done) as u64) as usize;
            let part = &mut buf[done..done + take];
            match lcn {
                Some(l) => {
                    let at = l
                        .checked_mul(self.cluster)
                        .and_then(|b| b.checked_add(pos - vcn * self.cluster))
                        .ok_or(MftError::BadRunlist)?;
                    read_at(dev, at, part)?;
                }
                None => part.fill(0),
            }
            done += take;
        }
        Ok(())
    }
}

/// Every piece of `$MFT`'s `$DATA`: record 0's own, then those of the extension records its attribute list
/// names, read in rounds as the pieces found so far reach them. Fails unless the pieces cover the MFT.
fn mft_map<R: Read + Seek>(dev: &mut R, geo: &NtfsGeometry, rec0: &RawRecord) -> Result<MftMap, MftError> {
    let (cs, rs) = (geo.cluster_size, geo.record_size as u64);
    // The boot sector must point at the base record of $MFT, which maps at least its own start.
    if !rec0.in_use || rec0.base.is_some() || !rec0.data_runs.iter().any(|p| p.start_vcn == 0) {
        return Err(MftError::BadBoot);
    }
    let mut pieces = rec0.data_runs.clone();
    let mut refs = rec0.attr_list_refs.clone();
    if let Some(list) = &rec0.attr_list_runs {
        if list.size > MAX_ATTR_LIST {
            return Err(MftError::Truncated);
        }
        let mut bytes = vec![0u8; list.size as usize];
        read_runs(dev, &list.runs, cs, &mut bytes)?;
        refs.extend(parse_attr_list(&bytes, 0)?);
    }
    refs.sort_unstable();
    refs.dedup();
    let mut buf = vec![0u8; rs as usize];
    while !refs.is_empty() {
        let map = MftMap::new(&pieces, cs)?;
        let (ready, later): (Vec<u64>, Vec<u64>) =
            refs.iter().partition(|&&r| r.checked_mul(rs).is_some_and(|off| map.covers(off, rs)));
        if ready.is_empty() {
            break;
        }
        for r in ready {
            map.read(dev, r * rs, &mut buf)?;
            // A record that does not parse, or is not part of $MFT, adds nothing; coverage decides below.
            if let Ok(x) = parse_record(&mut buf, r, geo.bytes_per_sector) {
                if x.in_use && x.base == Some(0) {
                    pieces.extend(x.data_runs);
                }
            }
        }
        refs = later;
    }
    let map = MftMap::new(&pieces, cs)?;
    if map.contiguous_len() < rec0.size {
        return Err(MftError::BadRunlist);
    }
    Ok(map)
}

/// Reads `out.len()` bytes laid out by `runs` (volume clusters; sparse runs read as zeros).
pub(crate) fn read_runs<R: Read + Seek>(dev: &mut R, runs: &[Extent], cluster: u64, out: &mut [u8]) -> Result<(), MftError> {
    let mut done = 0usize;
    for e in runs {
        if done == out.len() {
            break;
        }
        let len = e.clusters.checked_mul(cluster).ok_or(MftError::BadRunlist)?;
        let take = len.min((out.len() - done) as u64) as usize;
        let part = &mut out[done..done + take];
        match e.lcn {
            Some(l) => read_at(dev, l.checked_mul(cluster).ok_or(MftError::BadRunlist)?, part)?,
            None => part.fill(0),
        }
        done += take;
    }
    if done < out.len() {
        return Err(MftError::Truncated);
    }
    Ok(())
}

// ---- building the index ----

/// What extension records add to their base record.
#[derive(Default)]
struct Ext {
    names: Vec<FileName>,
    size: u64,
    alloc: u64,
}

/// The fields every entry of a record shares.
#[derive(Clone, Copy)]
struct Base {
    size: u64,
    alloc: u64,
    mtime: i64,
    flags: u8,
}

/// Adds base records to the index as they come; keeps extension records aside until the end.
struct Builder {
    idx: Index,
    /// Parent record of every entry by entry id, until `finish` resolves it to an entry.
    parent_rec: Vec<u32>,
    ext: HashMap<u64, Ext>,
    /// In-use base records with no name of their own: their names may all live in extension records.
    nameless: HashMap<u64, Base>,
    progress: ScanProgress,
}

pub(crate) fn entry_flags(r: &RawRecord) -> u8 {
    let mut f = 0;
    if r.is_dir {
        f |= Flags::DIR;
    }
    if r.attributes & FILE_ATTRIBUTE_HIDDEN != 0 {
        f |= Flags::HIDDEN;
    }
    if r.attributes & FILE_ATTRIBUTE_SYSTEM != 0 {
        f |= Flags::SYSTEM;
    }
    if r.attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        f |= Flags::REPARSE;
    }
    f
}

impl Builder {
    fn new(root_name: &str, records: u64, unit: u64) -> Self {
        let mut idx = Index::with_unit(root_name, unit);
        idx.set_record(ROOT, ROOT_RECORD);
        // About one entry per record; capped so a garbage MFT size cannot reserve much.
        let mut parent_rec = Vec::with_capacity(records.min(1 << 23) as usize);
        parent_rec.push(NO_RECORD);
        Builder { idx, parent_rec, ext: HashMap::new(), nameless: HashMap::new(), progress: ScanProgress::default() }
    }

    fn push(&mut self, mut r: RawRecord) {
        if !r.in_use {
            return;
        }
        if r.number == BADCLUS_RECORD || r.base == Some(BADCLUS_RECORD) {
            r.alloc = 0;
        }
        if let Some(base) = r.base {
            let e = self.ext.entry(base).or_default();
            e.size = e.size.saturating_add(r.size);
            e.alloc = e.alloc.saturating_add(r.alloc);
            e.names.extend(r.names);
            return;
        }
        if r.number == ROOT_RECORD {
            return;
        }
        let b = Base { size: r.size, alloc: r.alloc, mtime: r.mtime, flags: entry_flags(&r) };
        if r.names.is_empty() {
            self.nameless.insert(r.number, b);
        } else {
            self.add_names(r.number, &r.names, b, false);
        }
    }

    /// One entry per name (hard link). The first one leads unless the record already has entries; the
    /// others are `LINK_SECONDARY`, so the totals count the file once.
    fn add_names(&mut self, record: u64, names: &[FileName], b: Base, has_primary: bool) {
        for (i, n) in names.iter().enumerate() {
            let secondary = has_primary || i > 0;
            let flags = Flags(b.flags | if secondary { Flags::LINK_SECONDARY } else { 0 });
            let e = NewEntry { parent: ROOT, name: &n.name, size: b.size, alloc: b.alloc, mtime: b.mtime, flags };
            let id = self.idx.add(e);
            self.parent_rec.push(u32::try_from(n.parent_record).unwrap_or(NO_RECORD));
            self.idx.set_record(id, record);
            if !secondary && !flags.has(Flags::DIR) {
                let p = &mut self.progress;
                p.files += 1;
                p.bytes += b.alloc;
                p.by_cat[classify_ext(self.idx.ext(id)) as usize] += b.alloc;
            }
        }
    }

    /// The finalized index, and the records of the entries left under the root because their parent is one
    /// of the damaged records `bad` (sorted, once each).
    fn finish(mut self, bad: &[u64]) -> (Index, Vec<u64>) {
        let bad: HashSet<u64> = bad.iter().copied().collect();
        let mut bad_children = Vec::new();
        // Extension records, by base record so ids do not depend on hash order.
        let mut ext: Vec<(u64, Ext)> = std::mem::take(&mut self.ext).into_iter().collect();
        ext.sort_unstable_by_key(|e| e.0);
        for (base, e) in ext {
            if base == ROOT_RECORD {
                continue;
            }
            if let Some(first) = self.idx.first_entry_for_record(base) {
                for id in self.idx.entries_for_record(base) {
                    self.idx.add_size_bulk(id, e.size, e.alloc);
                }
                let (size, alloc, mtime) = (self.idx.size(first), self.idx.alloc(first), self.idx.mtime(first));
                let flags = self.idx.flags(first).0 & !Flags::LINK_SECONDARY;
                self.add_names(base, &e.names, Base { size, alloc, mtime, flags }, true);
            } else if let Some(mut b) = self.nameless.remove(&base) {
                b.size = b.size.saturating_add(e.size);
                b.alloc = b.alloc.saturating_add(e.alloc);
                self.add_names(base, &e.names, b, false);
            }
            // Otherwise the base is not in use (or unreadable): its extension records are stale.
        }
        // Parents: the entry of the parent record when it is a folder, else the root.
        for id in 1..self.idx.len() as EntryId {
            let pr = self.parent_rec[id as usize];
            if pr == NO_RECORD || pr as u64 == ROOT_RECORD {
                continue;
            }
            match self.idx.first_entry_for_record(pr as u64) {
                Some(p) if p != id && self.idx.is_dir(p) => self.idx.set_parent_bulk(id, p),
                _ if bad.contains(&(pr as u64)) => bad_children.extend(self.idx.record_of(id)),
                _ => {}
            }
        }
        self.parent_rec = Vec::new();
        break_cycles(&mut self.idx);
        self.idx.finalize();
        bad_children.sort_unstable();
        bad_children.dedup();
        (self.idx, bad_children)
    }
}

/// Re-attaches to the root any folder whose parent chain loops instead of reaching it.
fn break_cycles(idx: &mut Index) {
    const ON_PATH: u8 = 1;
    const ROOTED: u8 = 2;
    let mut state = vec![0u8; idx.len()];
    state[ROOT as usize] = ROOTED;
    let mut path: Vec<EntryId> = Vec::new();
    for start in 1..idx.len() as EntryId {
        let mut cur = start;
        while state[cur as usize] == 0 {
            state[cur as usize] = ON_PATH;
            path.push(cur);
            cur = idx.parent(cur);
        }
        if state[cur as usize] == ON_PATH {
            idx.set_parent_bulk(cur, ROOT);
        }
        for p in path.drain(..) {
            state[p as usize] = ROOTED;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::mft::testkit::*;
    use crate::index::mft::FileName;
    use crate::index::{Flags, ROOT};
    use crate::model::Category;
    use std::cell::RefCell;
    use std::io::Cursor;

    const T: i64 = 1_795_564_800;

    fn rec(number: u64, names: &[(u64, &str)], size: u64, alloc: u64) -> RawRecord {
        RawRecord {
            number,
            seq: 1,
            base: None,
            in_use: true,
            is_dir: false,
            names: names
                .iter()
                .map(|&(p, n)| FileName { parent_record: p, parent_seq: 1, name: n.to_string(), namespace: 1 })
                .collect(),
            size,
            alloc,
            mtime: T,
            attributes: 0x20,
            data_runs: vec![],
            attr_list_refs: vec![],
            attr_list_runs: None,
            lost_runs: false,
        }
    }
    fn dir(number: u64, parent: u64, name: &str) -> RawRecord {
        RawRecord { is_dir: true, attributes: 0x10, ..rec(number, &[(parent, name)], 0, 0) }
    }
    fn ext(number: u64, base: u64, names: &[(u64, &str)], size: u64, alloc: u64) -> RawRecord {
        RawRecord { base: Some(base), mtime: 0, attributes: 0, ..rec(number, names, size, alloc) }
    }
    fn gone(r: RawRecord) -> RawRecord {
        RawRecord { in_use: false, ..r }
    }
    fn at(idx: &Index, p: &str) -> EntryId {
        idx.find_path(p).unwrap_or_else(|| panic!("missing {p}"))
    }

    #[test]
    fn mft_index_from_records_builds_tree() {
        let records = vec![
            RawRecord { attributes: 0x06, ..rec(0, &[(5, "$MFT")], 40960, 40960) },
            dir(5, 5, "."),
            dir(30, 5, "docs"),
            rec(31, &[(30, "a.txt")], 100, 4096),
            // Parent record never seen, and a parent that is a file: both end under the root.
            rec(32, &[(99, "lost.txt")], 10, 4096),
            rec(33, &[(31, "under-file.txt")], 10, 4096),
            // Two hard links: the first name leads, the other is secondary and not counted twice.
            rec(34, &[(30, "h1.txt"), (5, "h2.txt")], 5000, 8192),
            gone(rec(35, &[(30, "deleted.txt")], 7, 4096)),
            // A folder whose parent is not in use, with a file inside.
            dir(36, 35, "adrift"),
            rec(37, &[(36, "inside.txt")], 1, 4096),
        ];
        let idx = mft_index_from_records(records, "X:");
        let mft = at(&idx, "X:\\$MFT");
        assert_eq!((idx.size(mft), idx.alloc(mft)), (40960, 40960));
        assert_eq!(idx.category(mft), Category::System);
        assert!(idx.flags(mft).has(Flags::HIDDEN) && idx.flags(mft).has(Flags::SYSTEM));
        let a = at(&idx, "X:\\docs\\a.txt");
        assert_eq!((idx.size(a), idx.alloc(a), idx.mtime(a)), (100, 4096, T));
        assert_eq!(idx.parent(at(&idx, "X:\\lost.txt")), ROOT, "an orphan ends under ROOT");
        assert_eq!(idx.parent(at(&idx, "X:\\under-file.txt")), ROOT);
        assert_eq!(idx.parent(at(&idx, "X:\\adrift")), ROOT);
        at(&idx, "X:\\adrift\\inside.txt");
        assert!(idx.find_path("X:\\docs\\deleted.txt").is_none() && idx.find_path("X:\\deleted.txt").is_none());
        let (h1, h2) = (at(&idx, "X:\\docs\\h1.txt"), at(&idx, "X:\\h2.txt"));
        assert!(!idx.flags(h1).has(Flags::LINK_SECONDARY));
        assert!(idx.flags(h2).has(Flags::LINK_SECONDARY), "the second hard link is marked");
        assert_eq!((idx.size(h2), idx.alloc(h2)), (5000, 8192));
        assert_eq!(idx.entries_for_record(34), vec![h1, h2]);
        assert_eq!((idx.record_of(h2), idx.record_of(a), idx.record_of(ROOT)), (Some(34), Some(31), Some(5)));
        // Files counted once: $MFT, a, lost, under-file, h1, inside.
        let t = idx.subtree(ROOT);
        assert_eq!((t.files, t.alloc), (6, 40960 + 4 * 4096 + 8192));
        let docs = at(&idx, "X:\\docs");
        assert!(idx.is_dir(docs));
        assert_eq!(idx.subtree(docs).files, 2);
        assert!(idx.children(ROOT).iter().all(|&c| idx.name(c) != "."), "record 5 is the root itself");
        assert_eq!(idx.len(), 1 + 9);
    }

    #[test]
    fn extension_records_merge_into_their_base() {
        let records = vec![
            dir(5, 5, "."),
            dir(30, 5, "links"),
            // A base with one name; two extension records carry three more names and the $DATA.
            rec(40, &[(5, "many.txt")], 0, 0),
            ext(41, 40, &[(30, "l1.txt"), (30, "l2.txt")], 0, 0),
            ext(42, 40, &[(30, "l3.txt")], 3000, 4096),
            // An extension seen before its base, whose only name lives in that extension.
            ext(50, 51, &[(5, "only-ext.txt")], 123, 4096),
            rec(51, &[], 0, 0),
            // Extensions of a record that is not in use (or never seen) are dropped.
            ext(60, 61, &[(5, "stale.txt")], 1, 4096),
            gone(rec(61, &[(5, "stale-base.txt")], 1, 4096)),
            ext(62, 63, &[(5, "no-base.txt")], 1, 4096),
            // Extensions of the root add nothing.
            ext(70, 5, &[(5, ".")], 0, 0),
        ];
        let idx = mft_index_from_records(records, "X:");
        let many = at(&idx, "X:\\many.txt");
        let links: Vec<EntryId> = ["l1", "l2", "l3"].iter().map(|n| at(&idx, &format!("X:\\links\\{n}.txt"))).collect();
        for &id in std::iter::once(&many).chain(&links) {
            assert_eq!((idx.size(id), idx.alloc(id)), (3000, 4096), "{}", idx.path(id));
        }
        assert!(!idx.flags(many).has(Flags::LINK_SECONDARY));
        assert!(links.iter().all(|&l| idx.flags(l).has(Flags::LINK_SECONDARY)));
        let mut all = vec![many];
        all.extend(&links);
        assert_eq!(idx.entries_for_record(40), all);
        assert_eq!(idx.subtree(at(&idx, "X:\\links")).files, 0);
        let only = at(&idx, "X:\\only-ext.txt");
        assert_eq!((idx.size(only), idx.alloc(only), idx.mtime(only)), (123, 4096, T));
        assert!(!idx.flags(only).has(Flags::LINK_SECONDARY));
        for n in ["stale.txt", "stale-base.txt", "no-base.txt"] {
            assert!(idx.find_child(ROOT, n).is_none(), "{n}");
        }
        assert!(idx.children(ROOT).iter().all(|&c| idx.name(c) != "."));
        let t = idx.subtree(ROOT);
        assert_eq!((t.files, t.size, t.alloc), (2, 3123, 8192));
    }

    #[test]
    fn badclus_bad_stream_takes_no_space() {
        // `$BadClus:$Bad` maps the whole volume (one sparse run). If NTFS does not flag it sparse its
        // allocated size is the volume size; either way it must not count.
        let records = vec![
            dir(5, 5, "."),
            RawRecord { attributes: 0x06, ..rec(8, &[(5, "$BadClus")], 0, 1 << 40) },
            ext(9000, 8, &[], 0, 1 << 40),
            rec(40, &[(5, "a.txt")], 100, 4096),
        ];
        let idx = mft_index_from_records(records, "X:");
        let bad = at(&idx, "X:\\$BadClus");
        assert_eq!((idx.size(bad), idx.alloc(bad)), (0, 0));
        let t = idx.subtree(ROOT);
        assert_eq!((t.files, t.alloc), (2, 4096));
    }

    #[test]
    fn cycles_and_self_parents_end_under_root() {
        let records = vec![
            dir(5, 5, "."),
            dir(80, 81, "loop-a"),
            dir(81, 80, "loop-b"),
            dir(82, 82, "self"),
            rec(83, &[(80, "in-loop.txt")], 1, 4096),
            rec(84, &[(82, "in-self.txt")], 1, 4096),
        ];
        let idx = mft_index_from_records(records, "X:");
        assert_eq!(idx.len(), 1 + 5);
        for id in 1..idx.len() as EntryId {
            assert!(idx.is_ancestor(ROOT, id), "{} is not reachable", idx.name(id));
        }
        assert_eq!(idx.parent(idx.find_child(ROOT, "self").unwrap()), ROOT);
        assert_eq!(idx.subtree(ROOT).files, 2);
    }

    // ---- whole volumes ----

    const RS: usize = 1024;

    /// A volume whose `$MFT` is split in three pieces: record 0 maps the first, extension record 14 (inside
    /// the first piece) the second and extension record 17 (inside the second) the third. `pieces` are
    /// `(lcn, clusters)` and must put record 14 in the first piece, 17 in the second and 20..40 in the third.
    fn split_mft(cluster: u64, pieces: [(u64, u64); 3], resident_list: bool) -> Volume {
        let total: u64 = pieces.iter().map(|p| p.1).sum();
        let size = total * cluster;
        assert_eq!(size, 40 * RS as u64);
        let runs = |p: (u64, u64)| encode_runs(&[(Some(p.0), p.1)]);
        let list = attr_list_value(&[
            (0x10, 0, 1 << 48),
            (0x30, 0, 1 << 48),
            (0x80, 0, 1 << 48),
            // Out of order on purpose: 17 can only be read once 14 is known.
            (0x80, pieces[0].1 + pieces[1].1, 1 << 48 | 17),
            (0x80, pieces[0].1, 1 << 48 | 14),
        ]);
        let mut mft = RecordBuilder::new().std_info(ft(T), 0x06);
        let mut blobs = vec![];
        if resident_list {
            mft = mft.attr(resident(0x20, "", &list));
        } else {
            mft = mft.attr(nonresident(0x20, "", &plain(cluster, list.len() as u64, &encode_runs(&[(Some(40), 1)]))));
            blobs.push((40, list));
        }
        let mft = mft.file_name(5, 5, "$MFT", 3).nonres_data("", plain(size, size, &runs(pieces[0])));
        let piece = |vcn: u64, p: (u64, u64)| {
            RecordBuilder::new().base(1 << 48).nonres_data("", NonRes { start_vcn: vcn, ..plain(0, 0, &runs(p)) })
        };
        let mut torn = RecordBuilder::new().std_info(ft(T), 0x20).file_name(5, 5, "torn.txt", 1).data("", 3).build();
        torn[510] ^= 0x5A;
        let file = |parent: u64, name: &str| RecordBuilder::new().std_info(ft(T), 0x20).file_name(parent, 1, name, 1);
        let records = vec![
            (0, mft.build()),
            (5, RecordBuilder::new().flags(0x03).std_info(ft(T), 0x16).file_name(5, 5, ".", 3).build()),
            (14, piece(pieces[0].1, pieces[1]).build()),
            (15, file(5, "straddle.txt").data("", 7).build()),
            (17, piece(pieces[0].1 + pieces[1].1, pieces[2]).build()),
            (20, file(5, "far.txt").data("", 10).build()),
            (21, torn),
            (22, file(5, "deleted.txt").flags(0).build()),
            (33, RecordBuilder::new().flags(0x03).std_info(ft(T), 0x10).file_name(5, 5, "sub", 1).build()),
            (34, file(33, "deep.bin").nonres_data("", plain(8192, 5000, &encode_runs(&[(Some(50), 8192 / cluster)]))).build()),
            (39, file(33, "last.mp4").data("", 3).build()),
        ];
        Volume { cluster, record: RS, clusters: 64 * 4096 / cluster, mft_pieces: pieces.to_vec(), records, blobs }
    }

    fn scan_image(img: Vec<u8>, chunk: u64) -> Result<(Index, MftMeta), MftError> {
        scan_chunked(&mut Cursor::new(img), "V:", &|_| {}, &AtomicBool::new(false), chunk)
    }

    fn check_split(idx: &Index, meta: &MftMeta) {
        assert_eq!(meta.records, 40);
        // In use: 0, 5, 14, 15, 17, 20, 33, 34, 39. Torn: 21. Everything else is free.
        assert_eq!((meta.unused, meta.bad), (30, 1));
        assert_eq!((meta.bad_records.as_slice(), meta.bad_children.as_slice()), (&[21u64][..], &[][..]));
        let mft = at(idx, "V:\\$MFT");
        assert_eq!((idx.size(mft), idx.alloc(mft)), (40960, 40960));
        for p in ["V:\\far.txt", "V:\\straddle.txt", "V:\\sub\\last.mp4"] {
            at(idx, p);
        }
        let deep = at(idx, "V:\\sub\\deep.bin");
        assert_eq!((idx.size(deep), idx.alloc(deep)), (5000, 8192));
        assert!(idx.find_child(ROOT, "deleted.txt").is_none() && idx.find_child(ROOT, "torn.txt").is_none());
        assert_eq!(idx.subtree(ROOT).files, 5);
    }

    fn paths(idx: &Index) -> Vec<String> {
        (0..idx.len() as EntryId).map(|i| idx.path(i)).collect()
    }

    #[test]
    fn scan_assembles_mft_extents_from_extension_records() {
        let pieces = [(4, 4), (20, 4), (12, 2)];
        let (idx, meta) = scan_image(split_mft(4096, pieces, true).image(), CHUNK_BYTES).unwrap();
        check_split(&idx, &meta);
        assert_eq!((meta.geometry.cluster_size, meta.geometry.record_size), (4096, 1024));
        // Chunks of 3 records cross the piece boundaries; ids come out the same.
        let (small, meta) = scan_image(split_mft(4096, pieces, true).image(), 3 * RS as u64).unwrap();
        check_split(&small, &meta);
        assert_eq!(paths(&small), paths(&idx));
    }

    #[test]
    fn scan_reads_a_nonresident_mft_attribute_list() {
        let (idx, meta) = scan_image(split_mft(4096, [(4, 4), (20, 4), (12, 2)], false).image(), CHUNK_BYTES).unwrap();
        check_split(&idx, &meta);
    }

    #[test]
    fn scan_handles_records_split_across_extents() {
        // 512-byte clusters: a record is two clusters and record 15 straddles the first two pieces.
        let vol = split_mft(512, [(8, 31), (100, 9), (60, 40)], false);
        for chunk in [CHUNK_BYTES, RS as u64, 5 * RS as u64] {
            let (idx, meta) = scan_image(vol.image(), chunk).unwrap();
            check_split(&idx, &meta);
        }
    }

    #[test]
    fn scan_rejects_an_incomplete_mft() {
        // Record 0's list points at record 17 only: nothing maps the second piece, where 17 lives.
        let mut vol = split_mft(4096, [(4, 4), (20, 4), (12, 2)], true);
        let list = attr_list_value(&[(0x80, 0, 1 << 48), (0x80, 8, 1 << 48 | 17)]);
        let size = 40 * RS as u64;
        let mft = RecordBuilder::new()
            .std_info(ft(T), 0x06)
            .attr(resident(0x20, "", &list))
            .file_name(5, 5, "$MFT", 3)
            .nonres_data("", plain(size, size, &encode_runs(&[(Some(4), 4)])));
        vol.records[0] = (0, mft.build());
        assert!(matches!(scan_image(vol.image(), CHUNK_BYTES), Err(MftError::BadRunlist)));
        // Not NTFS at all.
        assert!(matches!(scan_image(vec![0u8; 64 << 10], CHUNK_BYTES), Err(MftError::BadBoot)));
        // Cut short: the MFT runs past the end of the device.
        let img = split_mft(4096, [(4, 4), (20, 4), (12, 2)], true).image();
        assert!(matches!(scan_image(img[..21 * 4096].to_vec(), CHUNK_BYTES), Err(MftError::Io(_))));
    }

    #[test]
    fn scan_lists_damaged_records_and_the_files_under_them() {
        let file = |parent: u64, name: &str| RecordBuilder::new().std_info(ft(T), 0x20).file_name(parent, 1, name, 1).data("", 10);
        let torn = |mut r: Vec<u8>| {
            r[510] ^= 0x5A;
            r
        };
        let size = 32 * RS as u64;
        let mft = RecordBuilder::new()
            .std_info(ft(T), 0x06)
            .file_name(5, 5, "$MFT", 3)
            .nonres_data("", plain(size, size, &encode_runs(&[(Some(4), 8)])));
        let folder = RecordBuilder::new().flags(0x03).std_info(ft(T), 0x10).file_name(5, 5, "docs", 1);
        // Hard links of one record inside the torn folder: the record is listed once.
        let linked = RecordBuilder::new().std_info(ft(T), 0x20).file_name(20, 1, "l1.txt", 1).file_name(20, 1, "l2.txt", 1).data("", 5);
        let records = vec![
            (0, mft.build()),
            (5, RecordBuilder::new().flags(0x03).std_info(ft(T), 0x16).file_name(5, 5, ".", 3).build()),
            (20, torn(folder.build())),
            (21, file(20, "a.txt").build()),
            (22, linked.build()),
            (23, file(5, "c.txt").build()),
            (24, torn(file(5, "torn.txt").build())),
            (25, file(20, "b.txt").build()),
        ];
        let vol = Volume { cluster: 4096, record: RS, clusters: 32, mft_pieces: vec![(4, 8)], records, blobs: vec![] };
        let (idx, meta) = scan_image(vol.image(), 3 * RS as u64).unwrap();
        assert_eq!((meta.bad, meta.bad_records.clone()), (2, vec![20, 24]));
        assert_eq!(meta.bad_children, vec![21, 22, 25]);
        // Until they are read again, the files of the torn folder are under the root.
        for n in ["a.txt", "l1.txt", "l2.txt", "b.txt", "c.txt"] {
            assert_eq!(idx.parent(at(&idx, &format!("V:\\{n}"))), ROOT, "{n}");
        }
        assert!(idx.find_child(ROOT, "docs").is_none());
    }

    #[test]
    fn scan_counts_records_it_could_not_read() {
        let file = |name: &str| RecordBuilder::new().std_info(ft(T), 0x20).file_name(5, 1, name, 1);
        // Fixups fine, but an attribute of length 0: in use (counted) or free (not counted).
        let broken = |flags: u16| {
            let b = file("broken.txt").flags(flags).data("", 3);
            let mut l = b.logical();
            put32(&mut l, b.attr_offsets()[1] + 4, 0);
            protect(&mut l, 512);
            l
        };
        let mut torn = file("torn.txt").data("", 3).build();
        torn[1022] ^= 0x5A;
        let size = 32 * RS as u64;
        let mft = RecordBuilder::new()
            .std_info(ft(T), 0x06)
            .file_name(5, 5, "$MFT", 3)
            .nonres_data("", plain(size, size, &encode_runs(&[(Some(4), 8)])));
        let records = vec![
            (0, mft.build()),
            (5, RecordBuilder::new().flags(0x03).std_info(ft(T), 0x16).file_name(5, 5, ".", 3).build()),
            (20, broken(0x01)),
            (21, broken(0x00)),
            // Runs that do not decode: kept, with its size.
            (22, file("lost-runs.bin").nonres_data("", plain(8192, 5000, &[0x11, 0x00, 0x10, 0x00])).build()),
            (23, torn),
            (24, file("ok.txt").data("", 3).build()),
        ];
        let vol = Volume { cluster: 4096, record: RS, clusters: 32, mft_pieces: vec![(4, 8)], records, blobs: vec![] };
        let (idx, meta) = scan_image(vol.image(), CHUNK_BYTES).unwrap();
        assert_eq!((meta.bad, meta.bad_records.clone(), meta.bad_in_use, meta.lost_runs), (3, vec![20, 21, 23], 1, 1));
        let lost = at(&idx, "V:\\lost-runs.bin");
        assert_eq!((idx.size(lost), idx.alloc(lost)), (5000, 8192));
        at(&idx, "V:\\ok.txt");
    }

    #[test]
    fn scan_reports_progress_by_category_and_cancels() {
        let img = split_mft(4096, [(4, 4), (20, 4), (12, 2)], true).image();
        let seen = RefCell::new(Vec::<ScanProgress>::new());
        let (idx, _) = scan_chunked(
            &mut Cursor::new(img.clone()),
            "V:",
            &|p| seen.borrow_mut().push(p),
            &AtomicBool::new(false),
            3 * RS as u64,
        )
        .unwrap();
        let seen = seen.into_inner();
        assert_eq!(idx.unit(), 4096);
        assert!(seen.len() >= 10, "one report per chunk: {}", seen.len());
        // The first chunk already holds $MFT.
        assert_eq!((seen[0].files, seen[0].bytes), (1, 40960));
        let last = seen.last().unwrap();
        assert_eq!(last.files, idx.subtree(ROOT).files);
        assert_eq!(last.by_cat[Category::Other as usize], last.bytes, "$MFT and deep.bin have no known extension");
        assert_eq!(last.by_cat.iter().sum::<u64>(), last.bytes);
        assert!(seen.windows(2).all(|w| w[0].files <= w[1].files));
        // Cancelled before it starts.
        let r = scan_chunked(&mut Cursor::new(img), "V:", &|_| {}, &AtomicBool::new(true), CHUNK_BYTES);
        assert!(matches!(r, Err(MftError::Io(e)) if e.kind() == std::io::ErrorKind::Interrupted));
    }
}
