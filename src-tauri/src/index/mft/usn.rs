//! Live changes on an NTFS volume through its USN change journal, and FILE records re-read through NTFS.
//!
//! Everything here only reads: the journal is queried and read (`FSCTL_QUERY_USN_JOURNAL`,
//! `FSCTL_READ_USN_JOURNAL`; when it is not active it is never created), and records are re-read with
//! `FSCTL_GET_NTFS_FILE_RECORD`, which gives NTFS's current copy from its cache, not the one on the disk
//! (that lags a few seconds behind).
//!
//! The journal is polled: `BytesToWaitFor = 0` returns at once, and an empty read waits `POLL_MS` before
//! the next one. A waiting read (`BytesToWaitFor = 1`) would not do: whatever its `Timeout`, it stays
//! pending until a record arrives, so on a quiet volume it would never notice that it has to stop.
use super::live::{SectorReader, VolumeHandle};
use super::{has_raw_fixups, parse_attr_list, parse_record, parse_record_fixed, read_runs, MftError, NtfsGeometry, RawRecord};
use crate::index::reconcile::Fresh;
use std::collections::{HashMap, HashSet};
use std::io;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;
use windows_sys::Win32::Foundation::{ERROR_JOURNAL_DELETE_IN_PROGRESS, ERROR_JOURNAL_NOT_ACTIVE};
use windows_sys::Win32::System::Ioctl::{
    FSCTL_GET_NTFS_FILE_RECORD, FSCTL_QUERY_USN_JOURNAL, FSCTL_READ_USN_JOURNAL, READ_USN_JOURNAL_DATA_V0, USN_JOURNAL_DATA_V0,
    USN_REASON_CLOSE, USN_REASON_FILE_DELETE,
};
use windows_sys::Win32::System::IO::DeviceIoControl;

/// File references: record number in the low 48 bits, sequence number in the high 16.
const REF_RECORD: u64 = 0x0000_FFFF_FFFF_FFFF;
/// The journal is written in pages of this size and no record crosses one.
const USN_PAGE: i64 = 4096;
/// Output buffer of one journal read.
const READ_BUF: usize = 64 << 10;
/// Wait after a read that found nothing new.
const POLL_MS: u64 = 200;
/// NTFS caps an attribute list at 256 KiB.
const MAX_ATTR_LIST: u64 = 256 << 10;
/// Bytes before the file record in `NTFS_FILE_RECORD_OUTPUT_BUFFER` (reference number and length).
const FILE_RECORD_HEADER: usize = 12;

/// Where the journal stands: its instance and the USN its next record will get.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JournalState {
    pub journal_id: u64,
    pub next_usn: i64,
}

/// One journal record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UsnChange {
    pub record: u64,
    pub seq: u16,
    pub parent_record: u64,
    pub reason: u32,
    pub name: String,
}

/// Why `watch_usn` stopped.
#[derive(Debug)]
pub enum UsnEnd {
    Cancelled,
    /// The journal cannot be followed any more (deleted, re-created or wrapped past where it was read):
    /// changes may have been missed, so the volume needs a full pass.
    Lost(io::Error),
}

/// `DeviceIoControl` on the volume with raw in/out buffers; the bytes written to `out`.
///
/// # Safety
/// `input` must point at `in_len` readable bytes (or be null with 0); `out` at `out_len` writable ones.
unsafe fn ioctl(h: &VolumeHandle, code: u32, input: *const std::ffi::c_void, in_len: usize, out: *mut std::ffi::c_void, out_len: usize) -> io::Result<usize> {
    let mut ret = 0u32;
    let ok = DeviceIoControl(h.raw(), code, input, in_len as u32, out, out_len as u32, &mut ret, std::ptr::null_mut());
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(ret as usize)
    }
}

/// The journal's own numbers; `None` when it is not active.
fn query(h: &VolumeHandle) -> io::Result<Option<USN_JOURNAL_DATA_V0>> {
    let mut d = USN_JOURNAL_DATA_V0::default();
    // SAFETY: no input; `d` is a writable buffer of its size.
    let r = unsafe { ioctl(h, FSCTL_QUERY_USN_JOURNAL, std::ptr::null(), 0, &mut d as *mut _ as *mut _, std::mem::size_of::<USN_JOURNAL_DATA_V0>()) };
    match r {
        Ok(_) => Ok(Some(d)),
        Err(e) if matches!(e.raw_os_error(), Some(c) if c == ERROR_JOURNAL_NOT_ACTIVE as i32 || c == ERROR_JOURNAL_DELETE_IN_PROGRESS as i32) => Ok(None),
        Err(e) => Err(e),
    }
}

/// The journal's state; `None` when it is not active (it is never created).
pub fn query_journal(h: &VolumeHandle) -> io::Result<Option<JournalState>> {
    Ok(query(h)?.map(|d| JournalState { journal_id: d.UsnJournalID, next_usn: d.NextUsn }))
}

/// One read of the journal from `start`, returning at once: the USN to read from next and the records.
pub fn read_journal(h: &VolumeHandle, journal_id: u64, start: i64, buf: &mut [u8]) -> io::Result<(i64, Vec<UsnChange>)> {
    let req = READ_USN_JOURNAL_DATA_V0 {
        StartUsn: start,
        ReasonMask: u32::MAX,
        ReturnOnlyOnClose: 0,
        Timeout: 0,
        BytesToWaitFor: 0,
        UsnJournalID: journal_id,
    };
    // SAFETY: `req` and `buf` are valid for their sizes through the call.
    let n = unsafe {
        ioctl(h, FSCTL_READ_USN_JOURNAL, &req as *const _ as *const _, std::mem::size_of::<READ_USN_JOURNAL_DATA_V0>(), buf.as_mut_ptr() as *mut _, buf.len())
    }?;
    if n < 8 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "short USN journal read"));
    }
    Ok(parse_usn_buffer(&buf[..n]))
}

fn rd16(b: &[u8], off: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(off..off + 2)?.try_into().ok()?))
}
fn rd32(b: &[u8], off: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(off..off + 4)?.try_into().ok()?))
}
fn rd64(b: &[u8], off: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(off..off + 8)?.try_into().ok()?))
}

/// A buffer from `FSCTL_READ_USN_JOURNAL`: the USN to read from next, then `USN_RECORD_V2`/`V3` records.
/// Other versions (V4 range records, which carry no name) are skipped; a record whose length does not fit
/// the buffer ends it.
pub fn parse_usn_buffer(buf: &[u8]) -> (i64, Vec<UsnChange>) {
    let Some(next) = rd64(buf, 0) else { return (0, Vec::new()) };
    let mut out = Vec::new();
    let mut off = 8usize;
    while let (Some(len), Some(major)) = (rd32(buf, off), rd16(buf, off + 4)) {
        let len = len as usize;
        let Some(rec) = off.checked_add(len).filter(|_| len >= 8).and_then(|end| buf.get(off..end)) else { break };
        // V2: 64-bit references. V3: 128-bit ones, of which NTFS uses the low 64 bits.
        let layout = match major {
            2 => Some((8, 16, 40, 56)),
            3 => Some((8, 24, 56, 72)),
            _ => None,
        };
        if let Some((frn, parent, reason, name)) = layout {
            if let Some(c) = usn_change(rec, frn, parent, reason, name) {
                out.push(c);
            }
        }
        off += len;
    }
    (next as i64, out)
}

/// The fields of one record at the given offsets (`name`: offset of `FileNameLength`, then `FileNameOffset`).
fn usn_change(rec: &[u8], frn: usize, parent: usize, reason: usize, name: usize) -> Option<UsnChange> {
    let (r, p) = (rd64(rec, frn)?, rd64(rec, parent)?);
    let (len, at) = (rd16(rec, name)? as usize, rd16(rec, name + 2)? as usize);
    let raw = rec.get(at..at.checked_add(len)?)?;
    let units = raw.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]]));
    Some(UsnChange {
        record: r & REF_RECORD,
        seq: (r >> 48) as u16,
        parent_record: p & REF_RECORD,
        reason: rd32(rec, reason)?,
        name: char::decode_utf16(units).map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)).collect(),
    })
}

/// The files a run of journal records closed, once each in first-seen order, and whether their file was
/// deleted on the way (a delete, or the record seen with two sequence numbers: a new file took it).
/// Reasons add up until the last handle closes, so the close record says everything that happened.
pub fn closed_records(changes: &[UsnChange]) -> Vec<(u64, bool)> {
    let mut order: Vec<u64> = Vec::new();
    let mut seen: HashMap<u64, (bool, u16)> = HashMap::new();
    for c in changes.iter().filter(|c| c.reason & USN_REASON_CLOSE != 0) {
        let deleted = c.reason & USN_REASON_FILE_DELETE != 0;
        match seen.get_mut(&c.record) {
            Some((died, seq)) => *died |= deleted || *seq != c.seq,
            None => {
                order.push(c.record);
                seen.insert(c.record, (deleted, c.seq));
            }
        }
    }
    order.into_iter().map(|r| (r, seen[&r].0)).collect()
}

/// The bytes of FILE record `record` as NTFS hands them out; `None` when it is not in use (NTFS then
/// answers with the closest lower record that is).
pub fn file_record(h: &VolumeHandle, record: u64, record_size: u32) -> io::Result<Option<Vec<u8>>> {
    let input = record as i64;
    let mut out = vec![0u8; FILE_RECORD_HEADER + record_size as usize + 4];
    // SAFETY: `input` and `out` are valid for their sizes through the call.
    let n = unsafe { ioctl(h, FSCTL_GET_NTFS_FILE_RECORD, &input as *const i64 as *const _, 8, out.as_mut_ptr() as *mut _, out.len()) }?;
    if n < FILE_RECORD_HEADER {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "short FSCTL_GET_NTFS_FILE_RECORD answer"));
    }
    let (got, len) = (rd64(&out, 0).unwrap_or(u64::MAX), rd32(&out, 8).unwrap_or(0));
    if got & REF_RECORD != record {
        return Ok(None);
    }
    let end = (FILE_RECORD_HEADER + len as usize).min(n);
    Ok(Some(out[FILE_RECORD_HEADER..end].to_vec()))
}

/// FILE record `record` as NTFS has it now (`FSCTL_GET_NTFS_FILE_RECORD`); `None` when it is not in use.
/// NTFS hands records out with their fixups applied; one that still has them raw is fixed up here.
pub fn read_record(h: &VolumeHandle, record: u64, geo: &NtfsGeometry) -> io::Result<Option<RawRecord>> {
    let Some(mut bytes) = file_record(h, record, geo.record_size)? else { return Ok(None) };
    let parsed = if has_raw_fixups(&bytes, geo.bytes_per_sector) {
        parse_record(&mut bytes, record, geo.bytes_per_sector)
    } else {
        parse_record_fixed(&bytes, record)
    };
    let r = parsed.map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("record {record}: {e}")))?;
    Ok(r.in_use.then_some(r))
}

/// Adds what an extension record holds (names, sizes) to its base record. Returns false, changing nothing,
/// when `ext` is not an extension of `base`.
fn merge_extension(base: &mut RawRecord, ext: RawRecord) -> bool {
    if ext.base != Some(base.number) {
        return false;
    }
    base.size = base.size.saturating_add(ext.size);
    base.alloc = base.alloc.saturating_add(ext.alloc);
    base.names.extend(ext.names);
    true
}

fn mft_io(e: MftError) -> io::Error {
    match e {
        MftError::Io(e) => e,
        e => io::Error::new(io::ErrorKind::InvalidData, e.to_string()),
    }
}

/// A base record with its extension records merged in (an extension record itself comes back as it is).
fn read_whole(h: &VolumeHandle, record: u64, geo: &NtfsGeometry) -> io::Result<Option<RawRecord>> {
    let Some(mut base) = read_record(h, record, geo)? else { return Ok(None) };
    if base.base.is_some() {
        return Ok(Some(base));
    }
    let mut refs = std::mem::take(&mut base.attr_list_refs);
    if let Some(list) = base.attr_list_runs.take() {
        // A long list lives in clusters: read from the disk (it changes only when names or streams do).
        if list.size > MAX_ATTR_LIST {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "attribute list too long"));
        }
        let mut bytes = vec![0u8; list.size as usize];
        let mut dev = SectorReader::with_buffer(h, geo.bytes_per_sector, 64 << 10, h.len());
        read_runs(&mut dev, &list.runs, geo.cluster_size, &mut bytes).map_err(mft_io)?;
        refs.extend(parse_attr_list(&bytes, record).map_err(mft_io)?);
    }
    refs.sort_unstable();
    refs.dedup();
    for r in refs.into_iter().filter(|&r| r != record) {
        if let Some(ext) = read_record(h, r, geo)? {
            merge_extension(&mut base, ext);
        }
    }
    base.data_runs = Vec::new();
    Ok(Some(base))
}

/// Re-reads the records of `changed` (record, died) through NTFS, each base record with its extension
/// records merged in (an extension record stands for its base). Records that cannot be read are left out:
/// nothing changes for them.
pub fn gather(h: &VolumeHandle, geo: &NtfsGeometry, changed: &[(u64, bool)]) -> Vec<Fresh> {
    gather_counted(h, geo, changed).0
}

/// `gather`, plus how many of the records could not be read.
pub fn gather_counted(h: &VolumeHandle, geo: &NtfsGeometry, changed: &[(u64, bool)]) -> (Vec<Fresh>, usize) {
    let mut out: Vec<Fresh> = Vec::new();
    let mut done: HashSet<u64> = HashSet::new();
    let mut failed = 0;
    for &(record, died) in changed {
        let read = match read_whole(h, record, geo) {
            Ok(Some(r)) => match r.base {
                None => Some((record, Some(r))),
                Some(base) => match read_whole(h, base, geo) {
                    Ok(b) if b.as_ref().is_none_or(|b| b.base.is_none()) => Some((base, b)),
                    _ => None,
                },
            },
            Ok(None) => Some((record, None)),
            Err(_) => None,
        };
        let Some((at, rec)) = read else {
            failed += 1;
            continue;
        };
        if done.insert(at) {
            out.push(Fresh { record: at, died: died && at == record, rec });
        }
    }
    (out, failed)
}

/// Where to start reading the journal to see again its last `bytes` before `next`: a journal page (records
/// never cross one), not before `first`. `None` when there is nothing before `next`.
fn rewound(next: i64, first: i64, bytes: i64) -> Option<i64> {
    let start = (next.saturating_sub(bytes) / USN_PAGE * USN_PAGE).max(first).max(0);
    (start < next).then_some(start)
}

/// The files closed in the last `bytes` of the journal before `until`, re-read: the changes NTFS may not
/// have written to the disk yet when the MFT was read. Empty when that part of the journal cannot be read.
pub fn recent_changes(h: &VolumeHandle, geo: &NtfsGeometry, until: &JournalState, bytes: i64) -> Vec<Fresh> {
    let Ok(Some(d)) = query(h) else { return Vec::new() };
    if d.UsnJournalID != until.journal_id {
        return Vec::new();
    }
    let Some(mut next) = rewound(until.next_usn, d.FirstUsn, bytes) else { return Vec::new() };
    let mut buf = vec![0u8; READ_BUF];
    let mut changes = Vec::new();
    while next < until.next_usn {
        match read_journal(h, until.journal_id, next, &mut buf) {
            Ok((n, c)) if n > next => {
                changes.extend(c);
                next = n;
            }
            _ => break,
        }
    }
    gather(h, geo, &closed_records(&changes))
}

/// Follows the journal from `from` on a thread of its own. After every read it hands `apply` the files
/// closed since the previous one, re-read (an empty batch when there were none, at least every `POLL_MS`,
/// so `apply` can also send what it held back). Once `apply` returns, `applied` gets the USN the changes
/// are in up to (what a saved index can be caught up from; it never runs ahead of the index). Stops within
/// `POLL_MS` of `cancel`, or when the journal is lost.
pub fn watch_usn(
    h: Arc<VolumeHandle>,
    geo: NtfsGeometry,
    from: JournalState,
    cancel: Arc<AtomicBool>,
    applied: Arc<AtomicI64>,
    mut apply: impl FnMut(Vec<Fresh>) + Send + 'static,
) -> JoinHandle<UsnEnd> {
    std::thread::spawn(move || {
        let mut buf = vec![0u8; READ_BUF];
        let mut next = from.next_usn;
        loop {
            if cancel.load(Ordering::Relaxed) {
                return UsnEnd::Cancelled;
            }
            let (n, changes) = match read_journal(&h, from.journal_id, next, &mut buf) {
                Ok(r) => r,
                Err(e) => return UsnEnd::Lost(e),
            };
            let idle = n <= next;
            next = n.max(next);
            let closed = closed_records(&changes);
            apply(if closed.is_empty() { Vec::new() } else { gather(&h, &geo, &closed) });
            applied.store(next, Ordering::SeqCst);
            if idle {
                std::thread::sleep(Duration::from_millis(POLL_MS));
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::mft::testkit::{put16, put32, put64, utf16};
    use crate::index::mft::FileName;

    const CLOSE: u32 = 0x8000_0000;
    const CREATE: u32 = 0x0000_0100;
    const DELETE: u32 = 0x0000_0200;
    const EXTEND: u32 = 0x0000_0002;

    /// A `USN_RECORD_V2`, 8-byte aligned.
    fn v2(frn: u64, parent: u64, usn: i64, reason: u32, name: &str) -> Vec<u8> {
        let n = utf16(name);
        let len = (60 + 2 * n.len()).div_ceil(8) * 8;
        let mut r = vec![0u8; len];
        put32(&mut r, 0, len as u32);
        put16(&mut r, 4, 2);
        put64(&mut r, 8, frn);
        put64(&mut r, 16, parent);
        put64(&mut r, 24, usn as u64);
        put64(&mut r, 32, 0x01DB_0000_0000_0000);
        put32(&mut r, 40, reason);
        put32(&mut r, 52, 0x20);
        put16(&mut r, 56, 2 * n.len() as u16);
        put16(&mut r, 58, 60);
        for (i, u) in n.iter().enumerate() {
            put16(&mut r, 60 + 2 * i, *u);
        }
        r
    }

    /// A `USN_RECORD_V3`: 128-bit file ids.
    fn v3(frn: (u64, u64), parent: (u64, u64), usn: i64, reason: u32, name: &str) -> Vec<u8> {
        let n = utf16(name);
        let len = (76 + 2 * n.len()).div_ceil(8) * 8;
        let mut r = vec![0u8; len];
        put32(&mut r, 0, len as u32);
        put16(&mut r, 4, 3);
        put64(&mut r, 8, frn.0);
        put64(&mut r, 16, frn.1);
        put64(&mut r, 24, parent.0);
        put64(&mut r, 32, parent.1);
        put64(&mut r, 40, usn as u64);
        put32(&mut r, 56, reason);
        put16(&mut r, 72, 2 * n.len() as u16);
        put16(&mut r, 74, 76);
        for (i, u) in n.iter().enumerate() {
            put16(&mut r, 76 + 2 * i, *u);
        }
        r
    }

    fn buffer(next: i64, records: &[Vec<u8>]) -> Vec<u8> {
        let mut b = next.to_le_bytes().to_vec();
        for r in records {
            b.extend_from_slice(r);
        }
        b
    }

    fn change(record: u64, seq: u16, reason: u32) -> UsnChange {
        UsnChange { record, seq, parent_record: 5, reason, name: format!("f{record}") }
    }

    #[test]
    fn parse_usn_v2_record() {
        let buf = buffer(0x0123_4567_89AB, &[v2(3 << 48 | 1234, 7 << 48 | 5000, 0x0123_4567_8900, 0x8000_0100, "nuevo.txt")]);
        let (next, changes) = parse_usn_buffer(&buf);
        assert_eq!(next, 0x0123_4567_89AB);
        assert_eq!(changes, vec![UsnChange { record: 1234, seq: 3, parent_record: 5000, reason: 0x8000_0100, name: "nuevo.txt".into() }]);
        assert!(changes[0].reason & CLOSE != 0);
        // Several records, a name outside the BMP.
        let buf = buffer(99, &[v2(1 << 48 | 10, 5, 1, EXTEND, "año-😀.txt"), v2(2 << 48 | 11, 5, 2, CLOSE | DELETE, "b")]);
        let (next, changes) = parse_usn_buffer(&buf);
        assert_eq!(next, 99);
        assert_eq!(changes.iter().map(|c| (c.record, c.name.as_str())).collect::<Vec<_>>(), vec![(10, "año-😀.txt"), (11, "b")]);
        // Only the next USN: nothing changed.
        assert_eq!(parse_usn_buffer(&buffer(42, &[])), (42, vec![]));
    }

    #[test]
    fn parse_usn_v3_record() {
        let buf = buffer(500, &[v3((9 << 48 | 777, 0xDEAD_BEEF), (2 << 48 | 5, 0x1234), 400, CLOSE | CREATE, "tres.bin")]);
        let (next, changes) = parse_usn_buffer(&buf);
        assert_eq!(next, 500);
        assert_eq!(changes, vec![UsnChange { record: 777, seq: 9, parent_record: 5, reason: CLOSE | CREATE, name: "tres.bin".into() }]);
        // Mixed with V2 and with a V4 range record (no name: skipped).
        let mut v4 = vec![0u8; 80];
        put32(&mut v4, 0, 80);
        put16(&mut v4, 4, 4);
        let buf = buffer(9, &[v2(1 << 48 | 1, 5, 1, CLOSE, "a"), v4, v3((1 << 48 | 2, 0), (5, 0), 3, CLOSE, "b")]);
        assert_eq!(parse_usn_buffer(&buf).1.iter().map(|c| c.record).collect::<Vec<_>>(), vec![1, 2]);
    }

    #[test]
    fn usn_buffer_garbage_never_panics() {
        let full = buffer(77, &[v2(1 << 48 | 1, 5, 1, CLOSE, "uno.txt"), v3((1 << 48 | 2, 0), (5, 0), 2, CLOSE, "dos.txt")]);
        for len in 0..full.len() {
            let (next, changes) = parse_usn_buffer(&full[..len]);
            assert!(changes.len() <= 2);
            if len >= 8 {
                assert_eq!(next, 77);
            }
        }
        // Lengths and offsets that point outside the record.
        for (at, v) in [(8usize, 0u32), (8, 4), (8, 0xFFFF_FFF0), (64, 0xFFFF), (66, 0xFFFF), (66, 2)] {
            let mut b = full.clone();
            if at == 8 {
                put32(&mut b, at, v);
            } else {
                put16(&mut b, at, v as u16);
            }
            let _ = parse_usn_buffer(&b);
        }
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        for _ in 0..5000 {
            let mut b = full.clone();
            for _ in 0..4 {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                let i = 8 + (seed % (b.len() as u64 - 8)) as usize;
                b[i] = (seed >> 32) as u8;
            }
            let _ = parse_usn_buffer(&b);
        }
    }

    #[test]
    fn usn_batch_keeps_each_closed_file_once() {
        let changes = vec![
            change(10, 1, CREATE),
            change(10, 1, CREATE | CLOSE),
            change(11, 1, EXTEND | CLOSE),
            change(10, 1, EXTEND | CLOSE),
            change(12, 1, DELETE | CLOSE),
            // Not closed yet: left for a later batch.
            change(13, 1, EXTEND),
            // Seen with two sequence numbers: the first file died and a new one took the record.
            change(14, 4, CLOSE),
            change(14, 5, CREATE | CLOSE),
        ];
        assert_eq!(closed_records(&changes), vec![(10, false), (11, false), (12, true), (14, true)]);
        assert!(closed_records(&[]).is_empty());
    }

    fn raw(number: u64, base: Option<u64>, names: &[&str], size: u64, alloc: u64) -> RawRecord {
        RawRecord {
            number,
            seq: 1,
            base,
            in_use: true,
            is_dir: false,
            names: names.iter().map(|n| FileName { parent_record: 5, parent_seq: 5, name: n.to_string(), namespace: 1 }).collect(),
            size,
            alloc,
            mtime: 0,
            attributes: 0x20,
            data_runs: vec![],
            attr_list_refs: vec![],
            attr_list_runs: None,
            lost_runs: false,
        }
    }

    #[test]
    fn usn_extension_records_merge_into_the_base() {
        let mut base = raw(40, None, &["many.txt"], 0, 0);
        assert!(merge_extension(&mut base, raw(41, Some(40), &["l1.txt", "l2.txt"], 0, 0)));
        assert!(merge_extension(&mut base, raw(42, Some(40), &[], 3000, 4096)));
        // Not an extension of 40: ignored.
        assert!(!merge_extension(&mut base, raw(43, Some(99), &["other.txt"], 1, 1)));
        assert!(!merge_extension(&mut base, raw(44, None, &["base.txt"], 1, 1)));
        let names: Vec<&str> = base.names.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, ["many.txt", "l1.txt", "l2.txt"]);
        assert_eq!((base.size, base.alloc, base.number, base.base), (3000, 4096, 40, None));
    }

    #[test]
    fn usn_replay_starts_on_a_page_inside_the_journal() {
        assert_eq!(rewound(10 << 20, 0, 1 << 20), Some(9 << 20));
        assert_eq!(rewound((10 << 20) + 100, 0, 1 << 20), Some(9 << 20), "rounded down to a page");
        assert_eq!(rewound(10 << 20, (9 << 20) + 4096 * 3 + 8, 1 << 20), Some((9 << 20) + 4096 * 3 + 8), "never before the first record");
        assert_eq!(rewound(5000, 0, 1 << 20), Some(0));
        assert_eq!(rewound(4096, 4096, 1 << 20), None, "nothing before");
        assert_eq!(rewound(0, 0, 1 << 20), None);
    }
}
