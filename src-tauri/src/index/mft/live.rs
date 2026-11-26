//! The real volume: `\\.\C:` opened read-only (needs admin), read as `Read + Seek` for `scan_mft`.
//!
//! A volume handle only takes reads whose offset and length are whole sectors, so `SectorReader` reads
//! sector-aligned blocks of 4 MiB into its own page-aligned buffer and serves any offset and length from
//! it. Nothing here ever writes: the handle is `GENERIC_READ` and shares reading and writing with the
//! rest of the system.
use super::{scan_mft, MftError, MftMeta, NtfsGeometry};
use crate::index::{Index, ScanProgress};
use std::io::{self, Read, Seek, SeekFrom};
use std::os::windows::ffi::OsStrExt;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_HANDLE_EOF, GENERIC_READ, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{CreateFileW, ReadFile, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING};
use windows_sys::Win32::System::Ioctl::{FSCTL_GET_NTFS_VOLUME_DATA, GET_LENGTH_INFORMATION, IOCTL_DISK_GET_LENGTH_INFO, NTFS_VOLUME_DATA_BUFFER};
use windows_sys::Win32::System::IO::{DeviceIoControl, OVERLAPPED};

/// Bytes read from the volume at a time.
pub const READ_BLOCK: usize = 4 << 20;
/// Alignment of the read buffer in memory (covers every sector size NTFS allows).
const MEM_ALIGN: usize = 4096;

/// What NTFS says about the volume (`FSCTL_GET_NTFS_VOLUME_DATA`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NtfsVolumeData {
    pub bytes_per_sector: u32,
    pub bytes_per_cluster: u32,
    pub bytes_per_record: u32,
    pub total_clusters: u64,
    /// Clusters free in the volume bitmap.
    pub free_clusters: u64,
    pub total_reserved: u64,
    pub mft_valid_data_length: u64,
    pub mft_start_lcn: u64,
}

impl NtfsVolumeData {
    /// Bytes in use according to the bitmap: (total − free) clusters.
    pub fn used_bytes(&self) -> u64 {
        self.total_clusters.saturating_sub(self.free_clusters).saturating_mul(self.bytes_per_cluster as u64)
    }

    /// The geometry NTFS reports, as the boot sector gives it to the scan (what re-reading records needs
    /// when there is no scan: a saved index caught up through the journal).
    pub fn geometry(&self) -> NtfsGeometry {
        NtfsGeometry {
            bytes_per_sector: self.bytes_per_sector,
            cluster_size: self.bytes_per_cluster as u64,
            mft_lcn: self.mft_start_lcn,
            record_size: self.bytes_per_record,
        }
    }
}

/// Positioned reads (offsets and lengths in whole sectors for a volume).
pub trait ReadAt {
    /// Reads up to `buf.len()` bytes at `off`; fewer (or 0) only at the end of the device.
    fn read_at(&self, off: u64, buf: &mut [u8]) -> io::Result<usize>;
}

impl<T: ReadAt + ?Sized> ReadAt for Arc<T> {
    fn read_at(&self, off: u64, buf: &mut [u8]) -> io::Result<usize> {
        (**self).read_at(off, buf)
    }
}

impl<T: ReadAt + ?Sized> ReadAt for &T {
    fn read_at(&self, off: u64, buf: &mut [u8]) -> io::Result<usize> {
        (**self).read_at(off, buf)
    }
}

/// `\\.\X:` opened for reading only (`GENERIC_READ`, sharing read and write), so NTFS keeps working
/// normally while it is read. Opening it needs admin.
pub struct VolumeHandle {
    h: HANDLE,
    len: Option<u64>,
}

// SAFETY: a file handle can be used from any thread; reads are positioned (no shared file pointer state
// is relied upon) and the handle is only closed on drop.
unsafe impl Send for VolumeHandle {}
unsafe impl Sync for VolumeHandle {}

impl Drop for VolumeHandle {
    fn drop(&mut self) {
        // SAFETY: the handle was opened by `open` and is closed once.
        unsafe { CloseHandle(self.h) };
    }
}

/// `"C:"`, `"c"` or `"C:\"` → `'C'`.
fn drive_letter(letter: &str) -> Option<char> {
    let mut it = letter.chars();
    let c = it.next().filter(|c| c.is_ascii_alphabetic())?;
    match it.as_str() {
        "" | ":" | ":\\" => Some(c.to_ascii_uppercase()),
        _ => None,
    }
}

impl VolumeHandle {
    pub fn open(letter: &str) -> io::Result<Self> {
        let c = drive_letter(letter).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, format!("not a drive letter: {letter:?}")))?;
        let path: Vec<u16> = std::ffi::OsStr::new(&format!("\\\\.\\{c}:")).encode_wide().chain(std::iter::once(0)).collect();
        // SAFETY: `path` is NUL terminated; no security attributes or template.
        let h = unsafe {
            CreateFileW(path.as_ptr(), GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, std::ptr::null(), OPEN_EXISTING, 0, std::ptr::null_mut())
        };
        if h == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let mut v = VolumeHandle { h, len: None };
        v.len = v.query_len().ok();
        Ok(v)
    }

    /// The raw handle, for other read-only queries (USN journal, file records).
    pub fn raw(&self) -> HANDLE {
        self.h
    }

    /// Size of the volume in bytes, when the disk driver tells it.
    pub fn len(&self) -> Option<u64> {
        self.len
    }

    /// Output-only `DeviceIoControl` into `out`.
    fn ioctl_out<T>(&self, code: u32, out: &mut T) -> io::Result<()> {
        let mut ret = 0u32;
        // SAFETY: `out` is a valid buffer of its size for the call; no input buffer, no overlapped.
        let ok = unsafe {
            DeviceIoControl(self.h, code, std::ptr::null(), 0, out as *mut T as *mut _, std::mem::size_of::<T>() as u32, &mut ret, std::ptr::null_mut())
        };
        if ok == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    fn query_len(&self) -> io::Result<u64> {
        let mut info = GET_LENGTH_INFORMATION::default();
        self.ioctl_out(IOCTL_DISK_GET_LENGTH_INFO, &mut info)?;
        Ok(info.Length.max(0) as u64)
    }

    /// Geometry and cluster counts; fails on volumes that are not NTFS.
    pub fn ntfs_data(&self) -> io::Result<NtfsVolumeData> {
        let mut d = NTFS_VOLUME_DATA_BUFFER::default();
        self.ioctl_out(FSCTL_GET_NTFS_VOLUME_DATA, &mut d)?;
        let u = |v: i64| v.max(0) as u64;
        Ok(NtfsVolumeData {
            bytes_per_sector: d.BytesPerSector,
            bytes_per_cluster: d.BytesPerCluster,
            bytes_per_record: d.BytesPerFileRecordSegment,
            total_clusters: u(d.TotalClusters),
            free_clusters: u(d.FreeClusters),
            total_reserved: u(d.TotalReserved),
            mft_valid_data_length: u(d.MftValidDataLength),
            mft_start_lcn: u(d.MftStartLcn),
        })
    }
}

impl ReadAt for VolumeHandle {
    fn read_at(&self, off: u64, buf: &mut [u8]) -> io::Result<usize> {
        let mut done = 0usize;
        while done < buf.len() {
            let at = off + done as u64;
            let want = (buf.len() - done).min(u32::MAX as usize & !(MEM_ALIGN - 1)) as u32;
            // SAFETY: a zeroed OVERLAPPED only carries the offset on this synchronous handle.
            let mut ov: OVERLAPPED = unsafe { std::mem::zeroed() };
            ov.Anonymous.Anonymous.Offset = at as u32;
            ov.Anonymous.Anonymous.OffsetHigh = (at >> 32) as u32;
            let mut got = 0u32;
            // SAFETY: the target range lies inside `buf`; `got` and `ov` live through the call.
            let ok = unsafe { ReadFile(self.h, buf[done..].as_mut_ptr(), want, &mut got, &mut ov) };
            if ok == 0 {
                // SAFETY: reads the calling thread's last error right after the failed call.
                if unsafe { GetLastError() } == ERROR_HANDLE_EOF {
                    break;
                }
                return Err(io::Error::last_os_error());
            }
            if got == 0 {
                break;
            }
            done += got as usize;
        }
        Ok(done)
    }
}

/// A fixed buffer whose usable part starts on a `MEM_ALIGN` boundary.
struct AlignedBuf {
    raw: Vec<u8>,
    off: usize,
    cap: usize,
}

impl AlignedBuf {
    fn new(cap: usize) -> Self {
        let raw = vec![0u8; cap + MEM_ALIGN];
        let off = raw.as_ptr().align_offset(MEM_ALIGN);
        AlignedBuf { raw, off, cap }
    }
    fn as_slice(&self) -> &[u8] {
        &self.raw[self.off..self.off + self.cap]
    }
    fn as_mut_slice(&mut self) -> &mut [u8] {
        &mut self.raw[self.off..self.off + self.cap]
    }
}

/// `Read + Seek` over a `ReadAt` device that only takes whole sectors: every device read starts on a
/// sector boundary, is a whole number of sectors and lands in a page-aligned buffer.
pub struct SectorReader<S: ReadAt> {
    src: S,
    sector: u64,
    buf: AlignedBuf,
    /// Device offset of `buf[0]` and how many bytes of `buf` are valid.
    buf_start: u64,
    buf_len: usize,
    pos: u64,
    /// Device length, when known: reads never ask past it.
    end: Option<u64>,
}

/// The volume as `Read + Seek`, for `scan_mft`.
pub type VolumeReader = SectorReader<Arc<VolumeHandle>>;

impl SectorReader<Arc<VolumeHandle>> {
    /// Reads `h` through a 4 MiB buffer in blocks aligned to `bytes_per_sector`.
    pub fn new(h: Arc<VolumeHandle>, bytes_per_sector: u32) -> Self {
        let end = h.len();
        SectorReader::with_buffer(h, bytes_per_sector, READ_BLOCK, end)
    }
}

impl<S: ReadAt> SectorReader<S> {
    /// `buffer` is rounded up to whole sectors. `end` is the device length, if known.
    pub fn with_buffer(src: S, bytes_per_sector: u32, buffer: usize, end: Option<u64>) -> Self {
        let sector = (bytes_per_sector as u64).max(1);
        let cap = (buffer.max(1) as u64).div_ceil(sector) * sector;
        SectorReader { src, sector, buf: AlignedBuf::new(cap as usize), buf_start: 0, buf_len: 0, pos: 0, end }
    }

    fn buffered(&self) -> bool {
        self.pos >= self.buf_start && self.pos < self.buf_start + self.buf_len as u64
    }

    /// Loads the block holding `pos`.
    fn fill(&mut self) -> io::Result<()> {
        let start = self.pos / self.sector * self.sector;
        let mut want = self.buf.cap as u64;
        if let Some(end) = self.end {
            want = want.min(end.saturating_sub(start).div_ceil(self.sector) * self.sector);
        }
        self.buf_len = 0;
        let got = self.src.read_at(start, &mut self.buf.as_mut_slice()[..want as usize])?;
        self.buf_start = start;
        self.buf_len = got;
        Ok(())
    }
}

impl<S: ReadAt> Read for SectorReader<S> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() || self.end.is_some_and(|e| self.pos >= e) {
            return Ok(0);
        }
        if !self.buffered() {
            self.fill()?;
            if !self.buffered() {
                return Ok(0); // end of the device
            }
        }
        let i = (self.pos - self.buf_start) as usize;
        let mut n = (self.buf_len - i).min(out.len());
        if let Some(end) = self.end {
            n = n.min((end - self.pos) as usize);
        }
        out[..n].copy_from_slice(&self.buf.as_slice()[i..i + n]);
        self.pos += n as u64;
        Ok(n)
    }
}

impl<S: ReadAt> Seek for SectorReader<S> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let new = match to {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::Current(d) => self.pos.checked_add_signed(d),
            SeekFrom::End(d) => match self.end {
                Some(e) => e.checked_add_signed(d),
                None => return Err(io::Error::new(io::ErrorKind::Unsupported, "volume length unknown")),
            },
        };
        let n = new.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "seek out of range"))?;
        self.pos = n;
        Ok(n)
    }
}

/// Opens the NTFS volume `letter` (admin) and reads its whole MFT into an index whose root is `root_name`.
pub fn scan_volume(letter: &str, root_name: &str, progress: &dyn Fn(ScanProgress), cancel: &AtomicBool) -> Result<(Index, MftMeta), MftError> {
    let h = Arc::new(VolumeHandle::open(letter)?);
    let data = h.ntfs_data()?;
    let mut reader = VolumeReader::new(h, data.bytes_per_sector);
    scan_mft(&mut reader, root_name, progress, cancel)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::mft::testkit::*;
    use crate::index::{EntryId, ROOT};
    use std::cell::RefCell;
    use std::io::Cursor;

    /// An in-memory device that rejects (and counts) every read that is not whole sectors.
    struct Disk {
        data: Vec<u8>,
        sector: u64,
        calls: RefCell<Vec<(u64, usize)>>,
    }

    impl ReadAt for Disk {
        fn read_at(&self, off: u64, buf: &mut [u8]) -> io::Result<usize> {
            self.calls.borrow_mut().push((off, buf.len()));
            assert_eq!(off % self.sector, 0, "unaligned offset {off}");
            assert_eq!(buf.len() as u64 % self.sector, 0, "partial sector read of {} bytes", buf.len());
            assert_eq!(buf.as_ptr() as usize % MEM_ALIGN, 0, "buffer not page aligned");
            let start = (off as usize).min(self.data.len());
            let n = buf.len().min(self.data.len() - start);
            buf[..n].copy_from_slice(&self.data[start..start + n]);
            Ok(n)
        }
    }

    fn disk(len: usize, sector: u64) -> Disk {
        Disk { data: (0..len).map(|i| (i * 31 % 251) as u8).collect(), sector, calls: RefCell::new(vec![]) }
    }

    #[test]
    fn drive_letters() {
        assert_eq!(drive_letter("C:"), Some('C'));
        assert_eq!(drive_letter("g"), Some('G'));
        assert_eq!(drive_letter("D:\\"), Some('D'));
        for bad in ["", "CC", "1:", "C:\\x", "\\\\.\\C:", "ñ:"] {
            assert_eq!(drive_letter(bad), None, "{bad:?}");
        }
        assert_eq!(VolumeHandle::open("C:\\Windows").err().map(|e| e.kind()), Some(io::ErrorKind::InvalidInput));
    }

    #[test]
    fn opening_a_volume_needs_admin() {
        if crate::elevation::is_elevated() {
            return;
        }
        let e = VolumeHandle::open("C:").err().expect("\\\\.\\C: must not open without admin");
        assert_eq!(e.kind(), io::ErrorKind::PermissionDenied, "{e}");
    }

    #[test]
    fn sector_reader_serves_any_range_with_aligned_reads() {
        for sector in [512u64, 4096] {
            let d = disk(100_000, sector);
            let data = d.data.clone();
            let mut r = SectorReader::with_buffer(d, sector as u32, 3 * sector as usize, Some(data.len() as u64));
            // Unaligned offsets and lengths, inside a block, across blocks, and backwards.
            for &(off, len) in &[(0usize, 512usize), (1, 3), (511, 2), (700, 5000), (4095, 4097), (90_000, 9_999), (3, 1), (50_000, 0)] {
                let mut out = vec![0u8; len];
                r.seek(SeekFrom::Start(off as u64)).unwrap();
                r.read_exact(&mut out).unwrap();
                assert_eq!(out, data[off..off + len], "sector {sector}, {off}+{len}");
            }
            // The last bytes, then the end: a short read and then 0.
            r.seek(SeekFrom::End(-10)).unwrap();
            let mut out = vec![0u8; 64];
            assert_eq!(r.read(&mut out).unwrap(), 10);
            assert_eq!(out[..10], data[data.len() - 10..]);
            assert_eq!(r.read(&mut out).unwrap(), 0);
            assert_eq!(r.seek(SeekFrom::Current(-20)).unwrap(), data.len() as u64 - 20);
            let mut out = vec![0u8; 30];
            assert!(r.read_exact(&mut out).is_err(), "reading past the end fails read_exact");
        }
    }

    #[test]
    fn sector_reader_reuses_its_block() {
        let d = disk(64 * 1024, 512);
        let mut r = SectorReader::with_buffer(d, 512, 8192, None);
        let mut b = [0u8; 100];
        for off in [10u64, 200, 4000, 8150] {
            r.seek(SeekFrom::Start(off)).unwrap();
            r.read_exact(&mut b).unwrap();
        }
        // 10..4100 come from the first block; 8150..8250 crosses into the second.
        assert_eq!(*r.src.calls.borrow(), vec![(0, 8192), (8192, 8192)]);
        assert!(r.seek(SeekFrom::End(0)).is_err(), "unknown length");
        assert!(r.seek(SeekFrom::Current(-1_000_000)).is_err());
    }

    #[test]
    fn device_without_known_length_ends_at_a_short_read() {
        let d = disk(5000, 512);
        let data = d.data.clone();
        let mut r = SectorReader::with_buffer(d, 512, 4096, None);
        let mut all = Vec::new();
        r.read_to_end(&mut all).unwrap();
        assert_eq!(all, data);
    }

    /// A small volume: root, a folder with a file, a big file and a resident one.
    fn volume() -> Volume {
        let file = |parent: u64, name: &str| RecordBuilder::new().std_info(ft(1_795_564_800), 0x20).file_name(parent, 1, name, 1);
        let size = 32 * 1024u64;
        let mft = RecordBuilder::new()
            .std_info(ft(1_795_564_800), 0x06)
            .file_name(5, 5, "$MFT", 3)
            .nonres_data("", plain(size, size, &encode_runs(&[(Some(4), 8)])));
        let records = vec![
            (0, mft.build()),
            (5, RecordBuilder::new().flags(0x03).std_info(ft(1_795_564_800), 0x16).file_name(5, 5, ".", 3).build()),
            (20, RecordBuilder::new().flags(0x03).std_info(ft(1_795_564_800), 0x10).file_name(5, 5, "docs", 1).build()),
            (21, file(20, "año-ñandú-😀.txt").data("", 100).build()),
            (22, file(5, "big.bin").nonres_data("", plain(12288, 9000, &encode_runs(&[(Some(20), 3)]))).build()),
        ];
        Volume { cluster: 4096, record: 1024, clusters: 32, mft_pieces: vec![(4, 8)], records, blobs: vec![] }
    }

    fn listing(idx: &Index) -> Vec<(String, u64, u64)> {
        (0..idx.len() as EntryId).map(|i| (idx.path(i), idx.size(i), idx.alloc(i))).collect()
    }

    #[test]
    fn scan_mft_through_sector_reader_matches_plain_reads() {
        let img = volume().image();
        let cancel = AtomicBool::new(false);
        let (want, _) = scan_mft(&mut Cursor::new(img.clone()), "V:", &|_| {}, &cancel).unwrap();
        for (sector, buffer) in [(512u32, 1024usize), (512, READ_BLOCK), (4096, 8192)] {
            let d = Disk { data: img.clone(), sector: sector as u64, calls: RefCell::new(vec![]) };
            let mut r = SectorReader::with_buffer(d, sector, buffer, Some(img.len() as u64));
            let (got, meta) = scan_mft(&mut r, "V:", &|_| {}, &cancel).unwrap();
            assert_eq!(listing(&got), listing(&want), "sector {sector}, buffer {buffer}");
            assert_eq!(meta.records, 32);
        }
        let f = want.find_path("V:\\DOCS\\AÑO-ÑANDÚ-😀.TXT").expect("unicode name, any case");
        assert_eq!((want.size(f), want.alloc(f)), (100, 0));
        assert_eq!(want.subtree(ROOT).files, 3);
    }
}
