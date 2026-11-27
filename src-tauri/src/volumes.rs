//! Fixed volumes of the machine (letter, label, file system, capacity) and the default selection.
use crate::model::VolumeInfo;
use std::os::windows::ffi::OsStrExt;
use windows_sys::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDiskFreeSpaceW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW};

const DRIVE_FIXED: u32 = 3;

fn wide(s: &str) -> Vec<u16> {
    std::ffi::OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

fn from_wide(buf: &[u16]) -> String {
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..n])
}

/// Google Drive for desktop shows up as a fixed virtual drive labelled "Google Drive".
pub fn is_cloud(label: &str, _fs: &str) -> bool {
    label.trim().eq_ignore_ascii_case("google drive")
}

/// `(capacity, free)` in bytes of the volume holding `path`; zeros when it cannot be read.
pub fn capacity_free(path: &str) -> (u64, u64) {
    let w = wide(path);
    let (mut avail, mut total, mut free) = (0u64, 0u64, 0u64);
    // SAFETY: `w` is NUL terminated and the three out pointers are valid for the call.
    let ok = unsafe { GetDiskFreeSpaceExW(w.as_ptr(), &mut avail, &mut total, &mut free) };
    if ok == 0 {
        (0, 0)
    } else {
        (total, free)
    }
}

/// `(cloud, fs)` of `letter` among the mounted volumes `known` (`list_volumes`); `None` when it is not there.
pub fn volume_now(known: &[VolumeInfo], letter: &str) -> Option<(bool, String)> {
    known.iter().find(|k| k.letter.eq_ignore_ascii_case(letter)).map(|k| (k.cloud, k.fs.clone()))
}

/// Allocation unit used for cloud drives, whose sizes are not on-disk clusters.
pub const CLOUD_UNIT: u64 = 4096;

/// Bytes per allocation unit the index keeps for a volume: its cluster, and at least `CLOUD_UNIT` for cloud drives.
pub fn alloc_unit(cluster: u64, cloud: bool) -> u64 {
    if cloud {
        cluster.max(CLOUD_UNIT)
    } else {
        cluster
    }
}

/// Bytes per cluster of the volume holding `path` (letter based; 4096 when unknown).
pub fn cluster_size(path: &std::path::Path) -> u64 {
    let s = path.to_string_lossy();
    let b = s.as_bytes();
    if b.len() < 2 || b[1] != b':' || !b[0].is_ascii_alphabetic() {
        return 4096;
    }
    let root = wide(&format!("{}:\\", s.chars().next().unwrap()));
    let (mut spc, mut bps, mut fc, mut tc) = (0u32, 0u32, 0u32, 0u32);
    // SAFETY: `root` is NUL terminated and the out pointers are valid for the call.
    let ok = unsafe { GetDiskFreeSpaceW(root.as_ptr(), &mut spc, &mut bps, &mut fc, &mut tc) };
    if ok == 0 || spc == 0 || bps == 0 {
        4096
    } else {
        spc as u64 * bps as u64
    }
}

/// Fixed drives, `selected` false (the engine fills it in).
pub fn list_volumes() -> Vec<VolumeInfo> {
    // SAFETY: plain query without arguments.
    let mask = unsafe { GetLogicalDrives() };
    let mut out = Vec::new();
    for i in 0..26u32 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let letter = format!("{}:", (b'A' + i as u8) as char);
        let root = wide(&format!("{letter}\\"));
        // SAFETY: `root` is NUL terminated.
        if unsafe { GetDriveTypeW(root.as_ptr()) } != DRIVE_FIXED {
            continue;
        }
        let (mut label, mut fs) = ([0u16; 261], [0u16; 261]);
        let (mut serial, mut maxlen, mut flags) = (0u32, 0u32, 0u32);
        // SAFETY: buffers are 261 wide chars and their sizes are passed.
        let ok = unsafe { GetVolumeInformationW(root.as_ptr(), label.as_mut_ptr(), 261, &mut serial, &mut maxlen, &mut flags, fs.as_mut_ptr(), 261) };
        let (label, fs) = if ok != 0 { (from_wide(&label), from_wide(&fs)) } else { (String::new(), String::new()) };
        let (capacity, free) = capacity_free(&format!("{letter}\\"));
        let cloud = is_cloud(&label, &fs);
        out.push(VolumeInfo { letter, label, fs, capacity, free, cloud, selected: false });
    }
    out
}

/// Serial number of the volume whose root is `root` (`X:\`, from `GetVolumeInformationW`): it names the
/// volume's saved index. Any other folder (test roots), or a root whose serial cannot be read, gets a stable
/// hash of its lowercase path without the trailing separator.
pub fn volume_serial(root: &std::path::Path) -> u32 {
    let s = root.to_string_lossy();
    let b = s.as_bytes();
    if b.len() == 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/') {
        let w = wide(&format!("{}:\\", b[0] as char));
        let mut serial = 0u32;
        // SAFETY: `w` is NUL terminated; only the serial is asked for (null buffers with size 0).
        let ok = unsafe { GetVolumeInformationW(w.as_ptr(), std::ptr::null_mut(), 0, &mut serial, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), 0) };
        if ok != 0 {
            return serial;
        }
    }
    let path = s.trim_end_matches(['\\', '/']).to_lowercase();
    twox_hash::XxHash3_64::oneshot(path.as_bytes()) as u32
}

/// The folder a volume named `letter` is walked from (`C:` → `C:\`).
pub fn root_of(letter: &str) -> std::path::PathBuf {
    std::path::PathBuf::from(format!("{letter}\\"))
}

/// A volume name as the engine keeps it: `c:` → `C:`.
pub fn norm_letter(letter: &str) -> String {
    letter.trim().to_uppercase()
}

/// "C:" plus the cloud drives.
pub fn default_selection(vols: &[VolumeInfo]) -> Vec<String> {
    vols.iter().filter(|v| v.letter.eq_ignore_ascii_case("C:") || v.cloud).map(|v| v.letter.clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vol(letter: &str, label: &str, fs: &str) -> VolumeInfo {
        VolumeInfo { letter: letter.into(), label: label.into(), fs: fs.into(), capacity: 0, free: 0, cloud: is_cloud(label, fs), selected: false }
    }

    #[test]
    fn volume_now_reads_cloud_and_fs() {
        let known = [vol("G:", "Google Drive", "FAT32"), vol("D:", "Datos", "NTFS")];
        assert_eq!(volume_now(&known, "g:"), Some((true, "FAT32".to_string())));
        assert_eq!(volume_now(&known, "D:"), Some((false, "NTFS".to_string())));
        assert_eq!(volume_now(&known, "H:"), None);
    }

    #[test]
    fn is_cloud_detects_google_drive() {
        assert!(is_cloud("Google Drive", "FAT32"));
        assert!(is_cloud("google drive", "NTFS"));
        assert!(!is_cloud("Datos", "NTFS"));
    }

    #[test]
    fn alloc_unit_of_cloud_drives_is_4k() {
        assert_eq!(alloc_unit(512, true), CLOUD_UNIT);
        assert_eq!(alloc_unit(512, false), 512);
        assert_eq!(alloc_unit(4096, false), 4096);
        assert_eq!(alloc_unit(65536, true), 65536);
    }

    #[test]
    fn default_selection_picks_c_and_cloud() {
        let v = [vol("C:", "Windows", "NTFS"), vol("G:", "Google Drive", "FAT32"), vol("D:", "Datos", "NTFS")];
        assert_eq!(default_selection(&v), ["C:", "G:"]);
    }

    #[test]
    fn lists_the_system_drive() {
        assert!(list_volumes().iter().any(|v| v.capacity > 0));
        assert!(cluster_size(std::path::Path::new(r"C:\x")) >= 512);
    }

    #[test]
    fn volume_serial_of_roots_and_folders() {
        use std::path::Path;
        // A drive root: the volume's own serial (the same however it is written).
        let c = volume_serial(Path::new("C:\\"));
        assert_ne!(c, 0);
        assert_eq!(volume_serial(Path::new("c:\\")), c);
        // Any other folder (test roots): a stable hash of its path, any case or trailing separator.
        let a = volume_serial(Path::new(r"C:\Users\x\AppData\Local\Temp\.tmpA1"));
        assert_eq!(a, volume_serial(Path::new(r"c:\users\X\appdata\local\temp\.TMPa1\")));
        assert_ne!(a, volume_serial(Path::new(r"C:\Users\x\AppData\Local\Temp\.tmpA2")));
        assert_ne!(a, c);
    }
}
