//! MFT FILE records: update sequence fixups, then the attributes the index needs.
use super::runlist::{decode_runlist, Extent};
use super::MftError;

/// NTFS protects multi-sector records every 512 bytes (`SEQUENCE_NUMBER_STRIDE`), whatever the sector size:
/// a 4 KiB record on a 4Kn disk has 9 update sequence entries.
const STRIDE: usize = 512;
/// Seconds between 1601-01-01 and 1970-01-01.
const FILETIME_UNIX_DELTA: i64 = 11_644_473_600;
/// File references: record number in the low 48 bits, sequence number in the high 16.
const REF_RECORD: u64 = 0x0000_FFFF_FFFF_FFFF;

const RECORD_IN_USE: u16 = 0x0001;
const RECORD_IS_DIRECTORY: u16 = 0x0002;

const AT_STANDARD_INFORMATION: u32 = 0x10;
const AT_ATTRIBUTE_LIST: u32 = 0x20;
const AT_FILE_NAME: u32 = 0x30;
const AT_DATA: u32 = 0x80;
const AT_END: u32 = 0xFFFF_FFFF;

const ATTR_COMPRESSION_MASK: u16 = 0x00FF;
const ATTR_SPARSE: u16 = 0x8000;

/// Smallest attribute header (resident); non-resident ones are 0x40, or 0x48 with the compressed size.
const RESIDENT_HEADER: usize = 0x18;
const NONRESIDENT_HEADER: usize = 0x40;
const NONRESIDENT_COMPRESSED_HEADER: usize = 0x48;
/// Smallest `$ATTRIBUTE_LIST` entry (no name).
const LIST_ENTRY_MIN: usize = 0x1A;

const NAMESPACE_DOS: u8 = 2;

/// A `$FILE_NAME` (one hard link).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileName {
    pub parent_record: u64,
    pub parent_seq: u16,
    pub name: String,
    /// 0 POSIX, 1 Win32, 3 Win32 & DOS (DOS-only names are dropped).
    pub namespace: u8,
}

/// One piece of the unnamed non-resident `$DATA`. A long or fragmented stream can be split over several
/// attribute records (usually in extension records); each maps the stream's clusters from `start_vcn` on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DataRuns {
    pub start_vcn: u64,
    pub runs: Vec<Extent>,
}

/// A non-resident `$ATTRIBUTE_LIST`: its length in bytes and the volume clusters that hold it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListRuns {
    pub size: u64,
    pub runs: Vec<Extent>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawRecord {
    pub number: u64,
    pub seq: u16,
    /// Base record of an extension record; `None` for a base record.
    pub base: Option<u64>,
    pub in_use: bool,
    pub is_dir: bool,
    /// Every name except DOS-only (8.3) ones, in record order.
    pub names: Vec<FileName>,
    /// Logical size of the unnamed `$DATA` (value length if resident, data size if not).
    pub size: u64,
    /// Bytes on disk: allocated (or compressed, when compressed/sparse) size of the unnamed `$DATA` plus
    /// every named stream; resident streams add nothing.
    pub alloc: u64,
    /// Last modification (`$STANDARD_INFORMATION`), unix seconds; 0 when the record has none.
    pub mtime: i64,
    /// File attributes from `$STANDARD_INFORMATION`.
    pub attributes: u32,
    /// Every piece of the unnamed non-resident `$DATA` held by this record, in record order. A base record's
    /// first piece starts at VCN 0; pieces of extension records start further on.
    pub data_runs: Vec<DataRuns>,
    /// Other records named by a resident `$ATTRIBUTE_LIST` (deduplicated, in list order).
    pub attr_list_refs: Vec<u64>,
    /// Where a non-resident `$ATTRIBUTE_LIST` lives (read it, then `parse_attr_list`). Its `runs` are empty
    /// when they did not decode (see `lost_runs`): reading it then fails.
    pub attr_list_runs: Option<ListRuns>,
    /// Mapping pairs (of the unnamed `$DATA` or of a non-resident `$ATTRIBUTE_LIST`) that could not be
    /// located or decoded. The record is still good for names and sizes, which do not come from them; only
    /// those runs are missing.
    pub lost_runs: bool,
}

/// Parses one FILE record. `buf` is exactly one record as stored on disk: the update sequence fixups are
/// checked and applied in place first. `number` is the record's position in the MFT (the header copy is
/// absent on old volumes).
pub fn parse_record(buf: &mut [u8], number: u64, bytes_per_sector: u32) -> Result<RawRecord, MftError> {
    match buf.get(..4) {
        None => return Err(MftError::Truncated),
        Some(magic) if magic != b"FILE" => return Err(MftError::BadSignature),
        Some(_) => {}
    }
    apply_fixups(buf, bytes_per_sector)?;
    parse_fixed(buf, number)
}

/// Parses one FILE record whose update sequence fixups are already applied, as NTFS hands records out
/// through `FSCTL_GET_NTFS_FILE_RECORD`: the bytes are read as they are, no stride is checked.
pub fn parse_record_fixed(rec: &[u8], number: u64) -> Result<RawRecord, MftError> {
    match rec.get(..4) {
        None => Err(MftError::Truncated),
        Some(magic) if magic != b"FILE" => Err(MftError::BadSignature),
        Some(_) => parse_fixed(rec, number),
    }
}

/// True when every stride of `rec` still ends with the update sequence number, i.e. the record is as
/// stored on disk and its fixups are still to be applied (`parse_record` then gets past them). A record
/// already fixed up holds its real bytes there; should those equal the number, applying the fixups copies
/// the same bytes back, so `parse_record` is right for it too.
pub fn has_raw_fixups(rec: &[u8], bytes_per_sector: u32) -> bool {
    let (Ok(usa_off), Ok(count)) = (rd16(rec, 4), rd16(rec, 6)) else { return false };
    let (usa_off, strides) = (usa_off as usize, (count as usize).saturating_sub(1));
    let Some(stride) = stride_of(rec.len(), strides, bytes_per_sector) else { return false };
    if usa_off % 2 != 0 || usa_off < 8 || usa_off + 2 * (strides + 1) > stride - 2 {
        return false;
    }
    let usn = &rec[usa_off..usa_off + 2];
    (1..=strides).all(|i| &rec[i * stride - 2..i * stride] == usn)
}

/// The protected stride of a `len`-byte record with `strides` update sequence entries: 512 bytes, or the
/// sector size on records written one entry per sector.
fn stride_of(len: usize, strides: usize, bytes_per_sector: u32) -> Option<usize> {
    let (len, n) = (len as u64, strides as u64);
    if n == 0 {
        None
    } else if n * STRIDE as u64 == len {
        Some(STRIDE)
    } else if bytes_per_sector as usize > STRIDE && n * bytes_per_sector as u64 == len {
        Some(bytes_per_sector as usize)
    } else {
        None
    }
}

/// Checks that every stride ends with the update sequence number and puts the saved bytes back.
/// Records whose array has one entry per `bytes_per_sector` instead of per 512 bytes are understood too.
fn apply_fixups(buf: &mut [u8], bytes_per_sector: u32) -> Result<(), MftError> {
    let usa_off = rd16(buf, 4)? as usize;
    let usa_count = rd16(buf, 6)? as usize;
    // The count includes the update sequence number itself.
    let strides = usa_count.checked_sub(1).filter(|&n| n > 0).ok_or(MftError::BadFixup)?;
    let (len, n) = (buf.len() as u64, strides as u64);
    let stride = if n * STRIDE as u64 == len {
        STRIDE
    } else if bytes_per_sector as usize > STRIDE && n * bytes_per_sector as u64 == len {
        bytes_per_sector as usize
    } else if n * STRIDE as u64 > len {
        return Err(MftError::Truncated);
    } else {
        return Err(MftError::BadFixup);
    };
    // The array lives in the first stride, clear of that stride's protected last two bytes.
    let usa_end = usa_off + 2 * usa_count;
    if usa_off % 2 != 0 || usa_off < 8 || usa_end > stride - 2 {
        return Err(MftError::BadFixup);
    }
    // In range from here on: buf.len() == strides * stride and the array ends before stride - 2.
    let usn = [buf[usa_off], buf[usa_off + 1]];
    if (1..=strides).any(|i| buf[i * stride - 2..i * stride] != usn) {
        return Err(MftError::BadFixup);
    }
    for i in 1..=strides {
        let saved = usa_off + 2 * i;
        buf.copy_within(saved..saved + 2, i * stride - 2);
    }
    Ok(())
}

/// Header and attributes of a record whose fixups are already applied.
fn parse_fixed(rec: &[u8], number: u64) -> Result<RawRecord, MftError> {
    let seq = rd16(rec, 0x10)?;
    let first_attr = rd16(rec, 0x14)? as usize;
    let flags = rd16(rec, 0x16)?;
    let used = rd32(rec, 0x18)? as usize;
    let base_ref = rd64(rec, 0x20)?;
    let mut out = RawRecord {
        number,
        seq,
        // Only an all-zero reference marks a base record: extensions of $MFT point at record 0.
        base: (base_ref != 0).then_some(base_ref & REF_RECORD),
        in_use: flags & RECORD_IN_USE != 0,
        is_dir: flags & RECORD_IS_DIRECTORY != 0,
        names: Vec::new(),
        size: 0,
        alloc: 0,
        mtime: 0,
        attributes: 0,
        data_runs: Vec::new(),
        attr_list_refs: Vec::new(),
        attr_list_runs: None,
        lost_runs: false,
    };
    // Attributes run up to the end marker and never past the bytes in use.
    let body = &rec[..used.min(rec.len())];
    let mut main_seen = false;
    let mut off = first_attr;
    loop {
        let ty = rd32(body, off)?;
        if ty == AT_END {
            return Ok(out);
        }
        let len = rd32(body, off + 4)? as usize;
        // A length under the smallest header (0 included) would never move forward.
        let attr = off
            .checked_add(len)
            .and_then(|end| body.get(off..end))
            .filter(|_| len >= RESIDENT_HEADER)
            .ok_or(MftError::Truncated)?;
        match ty {
            AT_STANDARD_INFORMATION => {
                if let Some(v) = resident_value(attr)? {
                    out.mtime = (rd64(v, 0x08)? / 10_000_000) as i64 - FILETIME_UNIX_DELTA;
                    out.attributes = rd32(v, 0x20)?;
                }
            }
            // A non-resident list lives in clusters, out of reach of a pure parser: give where it is.
            AT_ATTRIBUTE_LIST => match resident_value(attr)? {
                Some(v) => list_refs(v, number, &mut out.attr_list_refs)?,
                None => {
                    let (list, found) = list_runs(attr)?;
                    out.attr_list_runs = Some(list);
                    out.lost_runs |= !found;
                }
            },
            AT_FILE_NAME => {
                if let Some(v) = resident_value(attr)? {
                    if let Some(name) = file_name(v)? {
                        out.names.push(name);
                    }
                }
            }
            AT_DATA => data(attr, &mut out, &mut main_seen)?,
            _ => {}
        }
        off += len;
    }
}

/// Value of a resident attribute; `None` when it is non-resident.
fn resident_value(attr: &[u8]) -> Result<Option<&[u8]>, MftError> {
    if rd8(attr, 8)? != 0 {
        return Ok(None);
    }
    let len = rd32(attr, 0x10)? as usize;
    let off = rd16(attr, 0x14)? as usize;
    off.checked_add(len).and_then(|end| attr.get(off..end)).map(Some).ok_or(MftError::Truncated)
}

/// A `$FILE_NAME` value; `None` for a DOS-only (8.3) name.
fn file_name(v: &[u8]) -> Result<Option<FileName>, MftError> {
    let parent = rd64(v, 0)?;
    let units = rd8(v, 0x40)? as usize;
    let namespace = rd8(v, 0x41)?;
    let raw = v.get(0x42..0x42 + 2 * units).ok_or(MftError::Truncated)?;
    if namespace == NAMESPACE_DOS {
        return Ok(None);
    }
    Ok(Some(FileName {
        parent_record: parent & REF_RECORD,
        parent_seq: (parent >> 48) as u16,
        name: utf16_lossy(raw),
        namespace,
    }))
}

/// `$DATA`: the unnamed stream gives `size`, `alloc` and the runs; named streams (ADS) add to `alloc` only.
fn data(attr: &[u8], out: &mut RawRecord, main_seen: &mut bool) -> Result<(), MftError> {
    let named = rd8(attr, 9)? != 0;
    if let Some(v) = resident_value(attr)? {
        // Resident streams live inside the record: no clusters of their own.
        if !named && !*main_seen {
            *main_seen = true;
            out.size = v.len() as u64;
        }
        return Ok(());
    }
    if attr.len() < NONRESIDENT_HEADER {
        return Err(MftError::Truncated);
    }
    // Only the piece at VCN 0 holds the sizes: later pieces (in extension records, or further down this
    // one) repeat the header with other values, and lack the compressed size of sparse/compressed streams.
    let start_vcn = rd64(attr, 0x10)?;
    let alloc = if start_vcn == 0 { on_disk(attr)? } else { 0 };
    if named {
        out.alloc = out.alloc.saturating_add(alloc);
        return Ok(());
    }
    // A second VCN 0 piece of the unnamed stream (never written by NTFS) is ignored.
    if start_vcn == 0 && *main_seen {
        return Ok(());
    }
    // Runs that do not decode only matter for `$MFT` itself (whose reader then finds the MFT incomplete):
    // the record keeps its names and sizes.
    match nonresident_runs(attr) {
        Some(runs) => out.data_runs.push(DataRuns { start_vcn, runs }),
        None => out.lost_runs = true,
    }
    if start_vcn == 0 {
        *main_seen = true;
        out.size = rd64(attr, 0x30)?;
        out.alloc = out.alloc.saturating_add(alloc);
    }
    Ok(())
}

/// Bytes the VCN 0 piece of a non-resident stream says it takes on disk. Compressed and sparse streams
/// count their compressed size (at 0x40, in the long 0x48 header); without that field, the allocated size.
fn on_disk(attr: &[u8]) -> Result<u64, MftError> {
    let packed = rd16(attr, 0x0C)? & (ATTR_COMPRESSION_MASK | ATTR_SPARSE) != 0;
    if packed && header_len(attr)? >= NONRESIDENT_COMPRESSED_HEADER {
        rd64(attr, 0x40)
    } else {
        rd64(attr, 0x28)
    }
}

/// Where a non-resident attribute header ends: at its name when it has one, else at its mapping pairs.
fn header_len(attr: &[u8]) -> Result<usize, MftError> {
    let run_off = rd16(attr, 0x20)? as usize;
    Ok(if rd8(attr, 9)? > 0 { (rd16(attr, 0x0A)? as usize).min(run_off) } else { run_off })
}

/// Mapping pairs of a non-resident attribute; `None` when they do not start past the shortest header and
/// inside the attribute, or do not decode.
fn nonresident_runs(attr: &[u8]) -> Option<Vec<Extent>> {
    let run_off = rd16(attr, 0x20).ok()? as usize;
    if run_off < NONRESIDENT_HEADER {
        return None;
    }
    decode_runlist(attr.get(run_off..)?).ok()
}

/// Length and clusters of a non-resident `$ATTRIBUTE_LIST`, and whether its runs were found. It is always
/// one piece starting at VCN 0; otherwise, or when its runs do not decode, `runs` is empty.
fn list_runs(attr: &[u8]) -> Result<(ListRuns, bool), MftError> {
    if attr.len() < NONRESIDENT_HEADER {
        return Err(MftError::Truncated);
    }
    let size = rd64(attr, 0x30)?;
    let runs = if rd64(attr, 0x10)? == 0 { nonresident_runs(attr) } else { None };
    let found = runs.is_some();
    Ok((ListRuns { size, runs: runs.unwrap_or_default() }, found))
}

/// Records other than `number` named by the bytes of an `$ATTRIBUTE_LIST` value, without repeats.
pub fn parse_attr_list(list: &[u8], number: u64) -> Result<Vec<u64>, MftError> {
    let mut refs = Vec::new();
    list_refs(list, number, &mut refs)?;
    Ok(refs)
}

/// Records other than `number` named by a resident `$ATTRIBUTE_LIST`, without repeats.
fn list_refs(list: &[u8], number: u64, refs: &mut Vec<u64>) -> Result<(), MftError> {
    let mut off = 0;
    while off < list.len() {
        let len = rd16(list, off + 4)? as usize;
        if len < LIST_ENTRY_MIN || off + len > list.len() {
            return Err(MftError::Truncated);
        }
        let r = rd64(list, off + 0x10)? & REF_RECORD;
        if r != number && !refs.contains(&r) {
            refs.push(r);
        }
        off += len;
    }
    Ok(())
}

/// UTF-16LE to a `String`; lone surrogates become U+FFFD (like `String::from_utf16_lossy`).
fn utf16_lossy(raw: &[u8]) -> String {
    let units = raw.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]]));
    let mut s = String::with_capacity(raw.len() / 2);
    s.extend(char::decode_utf16(units).map(|r| r.unwrap_or(char::REPLACEMENT_CHARACTER)));
    s
}

fn rd8(b: &[u8], off: usize) -> Result<u8, MftError> {
    b.get(off).copied().ok_or(MftError::Truncated)
}

fn rd16(b: &[u8], off: usize) -> Result<u16, MftError> {
    let s = off.checked_add(2).and_then(|end| b.get(off..end)).ok_or(MftError::Truncated)?;
    Ok(u16::from_le_bytes([s[0], s[1]]))
}

fn rd32(b: &[u8], off: usize) -> Result<u32, MftError> {
    let s = off.checked_add(4).and_then(|end| b.get(off..end)).ok_or(MftError::Truncated)?;
    Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn rd64(b: &[u8], off: usize) -> Result<u64, MftError> {
    let s = off.checked_add(8).and_then(|end| b.get(off..end)).ok_or(MftError::Truncated)?;
    let mut a = [0u8; 8];
    a.copy_from_slice(s);
    Ok(u64::from_le_bytes(a))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::mft::testkit::*;

    const REC: usize = 1024;
    /// 2026-11-25T00:00:00Z.
    const T: i64 = 1_795_564_800;

    fn parse(mut buf: Vec<u8>) -> RawRecord {
        parse_record(&mut buf, 42, 512).unwrap()
    }
    fn name(parent_record: u64, parent_seq: u16, name: &str, namespace: u8) -> FileName {
        FileName { parent_record, parent_seq, name: name.to_string(), namespace }
    }
    fn ext(lcn: Option<u64>, clusters: u64) -> Extent {
        Extent { lcn, clusters }
    }
    fn piece_of(start_vcn: u64, encoded: &[u8]) -> DataRuns {
        DataRuns { start_vcn, runs: decode_runlist(encoded).unwrap() }
    }
    fn piece(start_vcn: u64, runs: &[Extent]) -> DataRuns {
        DataRuns { start_vcn, runs: runs.to_vec() }
    }
    /// The record with its update sequence array blanked (it keeps the USN and saved bytes after the fixups).
    fn without_usa(r: &[u8]) -> Vec<u8> {
        let mut v = r.to_vec();
        let count = u16::from_le_bytes([v[6], v[7]]) as usize;
        v[USA_OFF..USA_OFF + 2 * count].fill(0);
        v
    }

    #[test]
    fn record_with_resident_data() {
        let b = RecordBuilder::new().std_info(ft(T), 0x20).file_name(5, 5, "tiny.txt", 3).data("", 100);
        let r = parse(b.build());
        assert_eq!((r.size, r.alloc), (100, 0));
        assert_eq!((r.number, r.seq, r.base, r.in_use, r.is_dir), (42, 3, None, true, false));
        assert_eq!(r.names, vec![name(5, 5, "tiny.txt", 3)]);
        assert_eq!((r.mtime, r.attributes), (T, 0x20));
        assert!(r.data_runs.is_empty());
        assert!(r.attr_list_refs.is_empty());
        assert_eq!(r.attr_list_runs, None);
    }

    #[test]
    fn record_with_nonresident_data() {
        // 1221 clusters of 4 KiB at LCN 4096.
        let runs = [0x22, 0xC5, 0x04, 0x00, 0x10, 0x00];
        let b = RecordBuilder::new()
            .std_info(ft(T), 0x20)
            .file_name(5, 5, "big.bin", 1)
            .nonres_data("", plain(5_001_216, 5_000_000, &runs));
        let r = parse(b.build());
        assert_eq!((r.size, r.alloc), (5_000_000, 5_001_216));
        assert_eq!(r.data_runs, vec![piece(0, &[ext(Some(4096), 1221)])]);
    }

    #[test]
    fn record_drops_dos_names_keeps_win32() {
        let b = RecordBuilder::new()
            .std_info(ft(T), 0x20)
            .file_name(5, 5, "Documento largo.docx", 1)
            .file_name(5, 5, "DOCUME~1.DOC", 2)
            .data("", 10);
        assert_eq!(parse(b.build()).names, vec![name(5, 5, "Documento largo.docx", 1)]);
        // POSIX and Win32 & DOS names are real names too.
        let b = RecordBuilder::new().file_name(9, 1, "posix", 0).file_name(9, 1, "SHORT.TXT", 3).data("", 1);
        assert_eq!(parse(b.build()).names, vec![name(9, 1, "posix", 0), name(9, 1, "SHORT.TXT", 3)]);
    }

    #[test]
    fn record_hardlinks_two_win32_names() {
        let b = RecordBuilder::new()
            .std_info(ft(T), 0x20)
            .file_name(100, 2, "a.txt", 1)
            .file_name(200, 7, "b.txt", 1)
            .data("", 10);
        let r = parse(b.build());
        assert_eq!(r.names, vec![name(100, 2, "a.txt", 1), name(200, 7, "b.txt", 1)]);
        assert_eq!(r.size, 10);
    }

    #[test]
    fn record_not_in_use_flag() {
        let r = parse(RecordBuilder::new().flags(0).std_info(ft(T), 0).file_name(5, 5, "gone.txt", 3).build());
        assert!(!r.in_use && !r.is_dir);
        let r = parse(RecordBuilder::new().flags(0x0003).std_info(ft(T), 0x10).file_name(5, 5, "dir", 3).build());
        assert!(r.in_use && r.is_dir);
        let r = parse(RecordBuilder::new().flags(0x0002).std_info(ft(T), 0x10).file_name(5, 5, "old", 3).build());
        assert!(!r.in_use && r.is_dir);
    }

    #[test]
    fn extension_record_has_base() {
        // A later extent of a fragmented file: no sizes, no runs, no $STANDARD_INFORMATION.
        let runs = [0x11, 0x08, 0x20, 0x00];
        let b = RecordBuilder::new()
            .base(3 << 48 | 1234)
            .file_name(77, 1, "link-2.txt", 1)
            .nonres_data("", NonRes { start_vcn: 100, ..plain(0, 0, &runs) });
        let r = parse(b.build());
        assert_eq!(r.base, Some(1234));
        assert_eq!((r.size, r.alloc, r.mtime, r.attributes), (0, 0, 0, 0));
        assert_eq!(r.data_runs, vec![piece(100, &[ext(Some(0x20), 8)])], "a later piece keeps its runs and VCN");
        assert_eq!(r.names, vec![name(77, 1, "link-2.txt", 1)]);
        // An extension of $MFT points at record 0 (sequence 1): still an extension.
        assert_eq!(parse(RecordBuilder::new().base(1 << 48).build()).base, Some(0));
        assert_eq!(parse(RecordBuilder::new().base(0).build()).base, None);
    }

    #[test]
    fn nonresident_sizes_come_from_the_vcn0_extent() {
        // Real extent first in the record, then a later one with other sizes: only VCN 0 counts.
        let first = [0x11, 0x10, 0x40, 0x00];
        let later = [0x11, 0x08, 0x60, 0x00];
        let b = RecordBuilder::new()
            .nonres_data("", NonRes { start_vcn: 16, ..plain(1, 1, &later) })
            .nonres_data("", plain(98_304, 90_000, &first));
        let r = parse(b.build());
        assert_eq!((r.size, r.alloc), (90_000, 98_304));
        assert_eq!(r.data_runs, vec![piece(16, &[ext(Some(0x60), 8)]), piece(0, &[ext(Some(0x40), 16)])]);
    }

    #[test]
    fn sparse_data_uses_compressed_size_for_alloc() {
        // 10 MiB: 16 real clusters, then 2544 sparse ones.
        let runs = [0x11, 0x10, 0x20, 0x03, 0xF0, 0x09, 0x00, 0x00];
        let sparse = packed(0x8000, 10 << 20, 10 << 20, 65_536, &runs);
        let r = parse(RecordBuilder::new().std_info(ft(T), 0x200).nonres_data("", sparse).build());
        assert_eq!((r.size, r.alloc), (10 << 20, 65_536));
        assert_eq!(r.data_runs, vec![piece(0, &[ext(Some(0x20), 16), ext(None, 2544)])]);
        // Compressed (LZNT1) likewise.
        let r = parse(RecordBuilder::new().nonres_data("", packed(0x0001, 1 << 20, 1_000_000, 300 << 10, &runs)).build());
        assert_eq!((r.size, r.alloc), (1_000_000, 300 << 10));
        // Encrypted only: plain allocated size.
        let r = parse(RecordBuilder::new().nonres_data("", NonRes { flags: 0x4000, ..plain(8192, 5000, &runs) }).build());
        assert_eq!((r.size, r.alloc), (5000, 8192));
    }

    #[test]
    fn ads_adds_to_alloc_only() {
        let runs = [0x11, 0x01, 0x30, 0x00];
        let ads = || plain(4096, 2000, &runs);
        let b = RecordBuilder::new()
            .std_info(ft(T), 0x20)
            .file_name(5, 5, "withstream.txt", 3)
            .data("", 100)
            .nonres_data("extra", ads())
            .data("small", 50);
        let r = parse(b.build());
        assert_eq!((r.size, r.alloc), (100, 4096));
        assert!(r.data_runs.is_empty(), "runs only come from the unnamed stream");
        // Non-resident main stream plus a sparse ADS (its compressed size) plus a later ADS extent.
        let main = [0x11, 0x02, 0x10, 0x00];
        let b = RecordBuilder::new()
            .nonres_data("", plain(8192, 5000, &main))
            .nonres_data("extra", ads())
            .nonres_data("$J", packed(0x8000, 1 << 20, 1 << 20, 8192, &runs))
            .nonres_data("other", NonRes { start_vcn: 5, ..plain(1 << 30, 1 << 30, &runs) });
        let r = parse(b.build());
        assert_eq!((r.size, r.alloc), (5000, 8192 + 4096 + 8192));
        assert_eq!(r.data_runs, vec![piece(0, &[ext(Some(0x10), 2)])]);
    }

    #[test]
    fn attribute_list_collects_other_records() {
        let b = RecordBuilder::new()
            .std_info(ft(T), 0x20)
            .attr_list(&[
                (0x10, 3 << 48 | 42),
                (0x30, 3 << 48 | 42),
                (0x30, 1 << 48 | 900),
                (0x30, 2 << 48 | 901),
                (0x80, 1 << 48 | 900),
            ])
            .file_name(5, 5, "many-links.txt", 1);
        let r = parse(b.build());
        assert_eq!(r.attr_list_refs, vec![900, 901]);
    }

    #[test]
    fn data_pieces_of_mft_extension_records() {
        // An extension of $MFT (base 0) holding two later pieces of its $DATA, plus an ADS piece that is ignored.
        let b = RecordBuilder::new()
            .base(1 << 48)
            .nonres_data("", NonRes { start_vcn: 4096, ..plain(0, 0, &encode_runs(&[(Some(900), 64)])) })
            .nonres_data("x", NonRes { start_vcn: 7, ..plain(0, 0, &encode_runs(&[(Some(5), 1)])) })
            .nonres_data("", NonRes { start_vcn: 4160, ..plain(0, 0, &encode_runs(&[(Some(300), 32), (Some(2000), 8)])) });
        let r = parse(b.build());
        assert_eq!(r.base, Some(0));
        assert_eq!(
            r.data_runs,
            vec![piece(4096, &[ext(Some(900), 64)]), piece(4160, &[ext(Some(300), 32), ext(Some(2000), 8)])]
        );
        assert_eq!((r.size, r.alloc), (0, 0), "only the VCN 0 piece carries sizes");
        // A second VCN 0 piece of the unnamed stream is ignored, as before.
        let b = RecordBuilder::new()
            .nonres_data("", plain(4096, 100, &encode_runs(&[(Some(10), 1)])))
            .nonres_data("", plain(8192, 200, &encode_runs(&[(Some(20), 2)])));
        let r = parse(b.build());
        assert_eq!((r.size, r.alloc), (100, 4096));
        assert_eq!(r.data_runs, vec![piece(0, &[ext(Some(10), 1)])]);
    }

    #[test]
    fn nonresident_attribute_list_gives_its_runs() {
        let runs = encode_runs(&[(Some(0x77), 1)]);
        let b = RecordBuilder::new()
            .std_info(ft(T), 0x20)
            .attr(nonresident(0x20, "", &plain(4096, 2016, &runs)))
            .file_name(5, 5, "many-links.txt", 1);
        let r = parse(b.build());
        assert_eq!(r.attr_list_runs, Some(ListRuns { size: 2016, runs: vec![ext(Some(0x77), 1)] }));
        assert!(r.attr_list_refs.is_empty(), "the entries are in clusters, out of reach of the parser");
        // Runs that do not decode, or a list that does not start at VCN 0: the record stays, the list cannot
        // be read (no runs) and says so.
        for bad in [plain(4096, 2016, &[0x11, 0x00, 0x00]), NonRes { start_vcn: 3, ..plain(4096, 2016, &runs) }] {
            let b = RecordBuilder::new().attr(nonresident(0x20, "", &bad)).file_name(5, 5, "many-links.txt", 1);
            let r = parse(b.build());
            assert_eq!(r.attr_list_runs, Some(ListRuns { size: 2016, runs: vec![] }));
            assert!(r.lost_runs && r.names.len() == 1);
        }
        assert!(!parse(RecordBuilder::new().attr(nonresident(0x20, "", &plain(4096, 2016, &runs))).build()).lost_runs);
    }

    #[test]
    fn later_pieces_of_sparse_or_compressed_data_have_no_total_size() {
        // The total (compressed) size at 0x40 is only in the VCN 0 piece: later pieces of a sparse or
        // compressed stream have the short 0x40 header and their runs right after it.
        let first = encode_runs(&[(Some(0x40), 16), (None, 16)]);
        let later = encode_runs(&[(Some(0x80), 4), (None, 12)]);
        for flags in [0x8000u16, 0x0001] {
            let piece = NonRes { flags, start_vcn: 32, compressed: None, ..plain(0, 0, &later) };
            assert_eq!(nonresident(0x80, "", &piece)[0x20], 0x40, "short header");
            let b = RecordBuilder::new()
                .std_info(ft(T), 0x20)
                .file_name(5, 5, "sparse.bin", 1)
                .nonres_data("", packed(flags, 48 << 12, 40_000, 20 << 12, &first))
                .nonres_data("", piece);
            let r = parse(b.build());
            assert_eq!((r.size, r.alloc, r.lost_runs), (40_000, 20 << 12, false), "flags {flags:#x}");
            assert_eq!(r.data_runs, vec![piece_of(0, &first), piece_of(32, &later)]);
            // The same later piece alone in an extension record.
            let r = parse(RecordBuilder::new().base(1 << 48 | 900).nonres_data("", piece).build());
            assert_eq!((r.base, r.size, r.alloc, r.data_runs.clone()), (Some(900), 0, 0, vec![piece_of(32, &later)]));
            // A named later piece with the short header: its name sits where the total size would be.
            let short = [0x01, 0x05, 0x00];
            let named = NonRes { flags, start_vcn: 5, compressed: None, ..plain(0, 0, &short) };
            assert_eq!(nonresident(0x80, "x", &named)[0x0A], 0x40);
            let r = parse(RecordBuilder::new().base(1 << 48 | 900).nonres_data("x", named).build());
            assert_eq!((r.alloc, r.lost_runs), (0, false));
        }
        // A VCN 0 sparse piece written without the total size: its allocated size counts.
        let b = RecordBuilder::new().nonres_data("", NonRes { flags: 0x8000, compressed: None, ..plain(8192, 5000, &first) });
        let r = parse(b.build());
        assert_eq!((r.size, r.alloc, r.lost_runs), (5000, 8192, false));
        assert_eq!(r.data_runs, vec![piece_of(0, &first)]);
    }

    #[test]
    fn undecodable_runs_keep_names_and_sizes() {
        // A zero-length run, a runlist offset inside the header, one past the attribute.
        let bad_runs = [0x11u8, 0x00, 0x10, 0x00];
        let cases: Vec<Vec<u8>> = vec![
            nonresident(0x80, "", &plain(8192, 5000, &bad_runs)),
            {
                let mut a = nonresident(0x80, "", &plain(8192, 5000, &encode_runs(&[(Some(9), 2)])));
                put16(&mut a, 0x20, 0x18);
                a
            },
            {
                let mut a = nonresident(0x80, "", &plain(8192, 5000, &encode_runs(&[(Some(9), 2)])));
                let len = a.len() as u16;
                put16(&mut a, 0x20, len + 8);
                a
            },
        ];
        for (i, a) in cases.into_iter().enumerate() {
            let b = RecordBuilder::new().std_info(ft(T), 0x20).file_name(5, 5, "f.bin", 1).attr(a).data("ads", 4);
            let r = parse(b.build());
            assert_eq!((r.size, r.alloc, r.names.len(), r.lost_runs), (5000, 8192, 1, true), "case {i}");
            assert!(r.data_runs.is_empty(), "case {i}");
        }
    }

    #[test]
    fn parse_attr_list_reads_entries() {
        let v = attr_list_value(&[
            (0x10, 0, 1 << 48 | 42),
            (0x30, 0, 1 << 48 | 900),
            (0x80, 0, 1 << 48 | 42),
            (0x80, 64, 2 << 48 | 901),
            (0x80, 128, 2 << 48 | 900),
        ]);
        assert_eq!(parse_attr_list(&v, 42).unwrap(), vec![900, 901]);
        assert!(parse_attr_list(&[], 42).unwrap().is_empty());
        // An entry claiming more bytes than the list has.
        let mut bad = v.clone();
        put16(&mut bad, 0x20 * 4 + 4, 0x40);
        assert!(matches!(parse_attr_list(&bad, 42), Err(MftError::Truncated)));
        assert!(matches!(parse_attr_list(&v[..0x30], 42), Err(MftError::Truncated)));
    }

    #[test]
    fn names_decode_unicode_and_lone_surrogates() {
        let b = RecordBuilder::new()
            .file_name(5, 5, "año-ñandú-😀.txt", 1)
            .file_name_units(5, 5, &[0x61, 0xD800, 0x62], 1);
        let r = parse(b.build());
        assert_eq!(r.names, vec![name(5, 5, "año-ñandú-😀.txt", 1), name(5, 5, "a\u{FFFD}b", 1)]);
    }

    #[test]
    fn record_fixups_restore_sector_ends() {
        // A long name that crosses the end of the first 512-byte stride.
        let long: String = (0..160).map(|i| char::from(b'a' + (i % 26) as u8)).collect();
        let b = RecordBuilder::new().std_info(ft(T), 0x20).file_name(5, 5, &long, 1).data("", 3);
        let offs = b.attr_offsets();
        assert!(offs[1] < 510 && offs[1] + 0x18 + 0x42 + 320 > 512);
        let mut buf = b.build();
        assert_ne!(buf, b.logical());
        let r = parse_record(&mut buf, 42, 512).unwrap();
        assert_eq!(r.names[0].name, long);
        assert_eq!(without_usa(&buf), without_usa(&b.logical()), "fixups are applied in place");
    }

    #[test]
    fn record_4k_uses_512_byte_stride() {
        // 4Kn volumes: 4 KiB records, still one update sequence entry per 512 bytes (9 in all).
        let long: String = "x".repeat(250);
        let b =
            RecordBuilder::new().size(4096).std_info(ft(T), 0x20).file_name(5, 5, &long, 1).file_name(6, 1, &long, 1);
        let mut buf = b.build();
        let r = parse_record(&mut buf, 42, 4096).unwrap();
        assert_eq!(r.names.len(), 2);
        assert_eq!(without_usa(&buf), without_usa(&b.logical()));
        // A record whose update sequence uses the sector size as its stride is understood as well.
        let mut l = b.logical();
        put16(&mut l, 6, 2);
        protect(&mut l, 4096);
        let r = parse_record(&mut l, 42, 4096).unwrap();
        assert_eq!(r.names.len(), 2);
    }

    #[test]
    fn fixed_records_parse_as_they_are() {
        // A long name across the end of the first stride: read raw as if fixed, it would hold the USN there.
        let long: String = (0..160).map(|i| char::from(b'a' + (i % 26) as u8)).collect();
        let b = RecordBuilder::new().std_info(ft(T), 0x20).file_name(5, 5, &long, 1).data("", 3);
        let raw = b.build();
        assert!(has_raw_fixups(&raw, 512), "as stored on disk");
        let mut fixed = raw.clone();
        let want = parse_record(&mut fixed, 42, 512).unwrap();
        assert!(!has_raw_fixups(&fixed, 512), "fixups applied in place");
        assert_eq!(parse_record_fixed(&fixed, 42).unwrap(), want);
        assert_eq!(parse_record_fixed(&b.logical(), 42).unwrap(), want, "the update sequence array is not read");
        assert_ne!(parse_record_fixed(&raw, 42).ok().map(|r| r.names), Some(want.names.clone()));
        // 4 KiB records: 8 strides.
        let big = RecordBuilder::new().size(4096).std_info(ft(T), 0x20).file_name(5, 5, "x.bin", 1).data("", 9);
        let mut b4 = big.build();
        assert!(has_raw_fixups(&b4, 4096));
        parse_record(&mut b4, 7, 4096).unwrap();
        assert!(!has_raw_fixups(&b4, 4096));
        assert_eq!(parse_record_fixed(&b4, 7).unwrap().names[0].name, "x.bin");
        // One entry per 4 KiB sector, as `parse_record` also understands.
        let mut l = big.logical();
        put16(&mut l, 6, 2);
        protect(&mut l, 4096);
        assert!(has_raw_fixups(&l, 4096) && !has_raw_fixups(&l, 512));
        // Not a record, or a header that does not describe the record: never raw, never a panic.
        let mut bad = raw.clone();
        bad[0..4].copy_from_slice(b"BAAD");
        assert!(matches!(parse_record_fixed(&bad, 42), Err(MftError::BadSignature)));
        assert!(matches!(parse_record_fixed(&[], 42), Err(MftError::Truncated)));
        for count in [0u16, 1, 2, 4, 0xFFFF] {
            let mut r = raw.clone();
            put16(&mut r, 6, count);
            assert!(!has_raw_fixups(&r, 512), "count {count}");
        }
        for len in [0, 3, 8, 511, 1000] {
            assert!(!has_raw_fixups(&raw[..len], 512), "len {len}");
        }
        let mut r = raw.clone();
        put16(&mut r, 4, 1020);
        assert!(!has_raw_fixups(&r, 512), "array past the first stride");
    }

    #[test]
    fn record_bad_fixup_is_error() {
        let b = RecordBuilder::new().std_info(ft(T), 0x20).file_name(5, 5, "a.txt", 1).data("", 10);
        for t in [510, 1022] {
            let mut buf = b.build();
            buf[t] ^= 0x5A;
            assert!(matches!(parse_record(&mut buf, 42, 512), Err(MftError::BadFixup)), "tail at {t}");
        }
        // Update sequence array sizes that do not cover the record.
        for count in [0u16, 1, 2, 4] {
            let mut buf = b.build();
            put16(&mut buf, 6, count);
            assert!(parse_record(&mut buf, 42, 512).is_err(), "count {count}");
        }
        // Not a FILE record at all.
        let mut buf = b.build();
        buf[0..4].copy_from_slice(b"BAAD");
        assert!(matches!(parse_record(&mut buf, 42, 512), Err(MftError::BadSignature)));
        assert!(matches!(parse_record(&mut [0u8; REC], 42, 512), Err(MftError::BadSignature)));
    }

    #[test]
    fn attribute_length_zero_is_an_error_not_a_loop() {
        let b = RecordBuilder::new().std_info(ft(T), 0x20).file_name(5, 5, "a.txt", 1);
        let off = b.attr_offsets()[1];
        let mut l = b.logical();
        put32(&mut l, off + 4, 0);
        protect(&mut l, 512);
        assert!(matches!(parse_record(&mut l, 42, 512), Err(MftError::Truncated)));
    }

    /// A record with every attribute kind the parser reads.
    fn rich() -> RecordBuilder {
        let runs = [0x21, 0x18, 0x34, 0x56, 0x11, 0x30, 0x60, 0x01, 0x10, 0x00];
        RecordBuilder::new()
            .std_info(ft(T), 0x20)
            .attr_list(&[(0x30, 1 << 48 | 900), (0x80, 1 << 48 | 901)])
            .file_name(5, 5, "Documento largo.docx", 1)
            .file_name(5, 5, "DOCUME~1.DOC", 2)
            .nonres_data("", plain(88 << 12, 300_000, &runs))
            .data("small", 40)
            .nonres_data("big", packed(0x8000, 1 << 20, 1 << 20, 4096, &runs))
    }

    /// Small deterministic generator for the fuzz loop.
    struct XorShift(u64);
    impl XorShift {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
    }

    #[test]
    fn truncated_records_never_panic() {
        let b = rich();
        let logical = b.logical();
        let full = b.build();
        assert!(parse_record(&mut full.clone(), 42, 512).is_ok(), "the base record is valid");
        // Cut at every length.
        for len in 0..REC {
            let mut v = full[..len].to_vec();
            let _ = parse_record(&mut v, 42, 512);
        }
        let mut seen = [0usize; 4];
        let tally = |seen: &mut [usize; 4], r: Result<RawRecord, MftError>| {
            seen[match r {
                Ok(r) if r.lost_runs => 2,
                Ok(_) => 0,
                Err(MftError::Truncated) => 1,
                Err(_) => 3,
            }] += 1;
        };
        // Header and attribute fields set to awkward values (fixups kept valid so parsing goes on).
        let values: [u32; 17] =
            [0, 1, 2, 7, 8, 0x17, 0x18, 0x40, 0x48, 0xFF, 0x1FE, 0x3FF, 0x400, 0x401, 0xFFFF, 0x7FFF_FFFF, 0xFFFF_FFFF];
        let mut spots: Vec<usize> = vec![0x04, 0x06, 0x14, 0x16, 0x18, 0x20, 0x26];
        for a in b.attr_offsets() {
            spots.extend([4, 8, 9, 0x0A, 0x0C, 0x10, 0x14, 0x18, 0x20, 0x28, 0x30, 0x40].map(|f| a + f));
            // Inside the value: $FILE_NAME name length and namespace, attribute list entry length...
            spots.extend([0x18 + 4, 0x18 + 0x40, 0x18 + 0x41, 0x18 + 0x24].map(|f| a + f));
        }
        for &s in spots.iter().filter(|&&s| s < REC) {
            for &v in &values {
                for width in [1usize, 2, 4, 8] {
                    let bytes = (v as u64).to_le_bytes();
                    let end = (s + width).min(REC);
                    let mut l = logical.clone();
                    // The update sequence fields are corrupted after protecting, everything else before.
                    if s < 8 {
                        protect(&mut l, 512);
                    }
                    l[s..end].copy_from_slice(&bytes[..end - s]);
                    if s >= 8 {
                        protect(&mut l, 512);
                    }
                    tally(&mut seen, parse_record(&mut l, 42, 512));
                }
            }
        }
        // Random byte noise, with and without valid fixups.
        let mut rng = XorShift(0x9E37_79B9_7F4A_7C15);
        for i in 0..20_000 {
            let mut l = logical.clone();
            for _ in 0..1 + rng.next() % 8 {
                let at = (rng.next() % REC as u64) as usize;
                l[at] = rng.next() as u8;
            }
            if i % 4 != 0 {
                protect(&mut l, 512);
            }
            tally(&mut seen, parse_record(&mut l, 42, 512));
        }
        // The corruption got past the fixups into the attribute walk: [ok, truncated, ok without its runs, other].
        assert!(seen.iter().all(|&n| n > 0), "{seen:?}");
    }
}
