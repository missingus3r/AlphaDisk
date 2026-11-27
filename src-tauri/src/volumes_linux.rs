//! The machine's volumes on Linux: the mounted disk file systems (`/`, `/home`, a USB disk under `/media`…),
//! read from `/proc/self/mountinfo`. A volume's "letter" is its mount point (`/`, `/home`): the frontend and the
//! engine use it as the volume's name, and its saved index is named after the file system's UUID.
use crate::model::VolumeInfo;
use std::ffi::CString;
use std::path::{Path, PathBuf};

/// File systems that hold the user's files. Pseudo file systems (proc, sysfs, tmpfs, overlay, squashfs of
/// snaps…) are never listed.
const DISK_FS: &[&str] = &["ext4", "ext3", "ext2", "btrfs", "xfs", "f2fs", "vfat", "exfat", "ntfs", "ntfs3", "fuseblk", "zfs", "jfs", "reiserfs", "bcachefs"];

/// Mount points under these are system plumbing (snap and container mounts), never volumes.
const HIDDEN_UNDER: &[&str] = &["/snap", "/var/snap", "/var/lib/docker", "/var/lib/snapd", "/proc", "/sys", "/dev"];

/// One line of `mountinfo` that matters here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mount {
    /// `major:minor` of the device.
    pub dev: String,
    /// The folder of the file system that is mounted (`/` unless it is a bind mount of a sub folder).
    pub root: String,
    pub point: String,
    pub fs: String,
    pub source: String,
}

/// `\040` and the other octal escapes of `mountinfo` back to their bytes.
fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' && i + 3 < b.len() && b[i + 1..i + 4].iter().all(|c| (b'0'..=b'7').contains(c)) {
            out.push((b[i + 1] - b'0') * 64 + (b[i + 2] - b'0') * 8 + (b[i + 3] - b'0'));
            i += 4;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The lines of a `mountinfo` file: `id parent major:minor root point options [optional…] - fs source super`.
pub fn parse_mountinfo(text: &str) -> Vec<Mount> {
    text.lines()
        .filter_map(|line| {
            let (left, right) = line.split_once(" - ")?;
            let l: Vec<&str> = left.split(' ').collect();
            let r: Vec<&str> = right.split(' ').collect();
            if l.len() < 5 || r.len() < 2 {
                return None;
            }
            Some(Mount { dev: l[2].into(), root: unescape(l[3]), point: unescape(l[4]), fs: r[0].into(), source: unescape(r[1]) })
        })
        .collect()
}

fn under(path: &str, dir: &str) -> bool {
    path == dir || path.strip_prefix(dir).is_some_and(|r| r.starts_with('/'))
}

/// The mounts that are volumes: disk file systems mounted from their own root, outside the system plumbing,
/// each device once (the shortest mount point wins).
pub fn disk_mounts(all: &[Mount]) -> Vec<Mount> {
    let mut out: Vec<Mount> = Vec::new();
    for m in all {
        if !DISK_FS.contains(&m.fs.as_str()) || m.root != "/" || HIDDEN_UNDER.iter().any(|h| under(&m.point, h)) {
            continue;
        }
        match out.iter_mut().find(|o| o.dev == m.dev) {
            Some(o) if m.point.len() < o.point.len() => *o = m.clone(),
            Some(_) => {}
            None => out.push(m.clone()),
        }
    }
    out.sort_by(|a, b| a.point.cmp(&b.point));
    out
}

fn mounts() -> Vec<Mount> {
    disk_mounts(&parse_mountinfo(&std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default()))
}

/// Google Drive and the like have no disk of their own on Linux: never cloud.
pub fn is_cloud(_label: &str, _fs: &str) -> bool {
    false
}

fn statvfs(path: &str) -> Option<libc::statvfs> {
    let c = CString::new(path).ok()?;
    // SAFETY: `c` is NUL terminated and `st` is a valid out buffer.
    unsafe {
        let mut st: libc::statvfs = std::mem::zeroed();
        (libc::statvfs(c.as_ptr(), &mut st) == 0).then_some(st)
    }
}

/// `(capacity, free)` in bytes of the volume holding `path` (free: what the user can still write, like `df`);
/// zeros when it cannot be read.
pub fn capacity_free(path: &str) -> (u64, u64) {
    match statvfs(path) {
        Some(st) => (st.f_blocks as u64 * st.f_frsize as u64, st.f_bavail as u64 * st.f_frsize as u64),
        None => (0, 0),
    }
}

/// Block size of the volume holding `path` (4096 when unknown). The walk itself uses each file's own block
/// count, rounded up to this.
pub fn cluster_size(path: &Path) -> u64 {
    match statvfs(&path.to_string_lossy()) {
        Some(st) if st.f_frsize > 0 => st.f_frsize as u64,
        _ => 4096,
    }
}

/// `(cloud, fs)` of the mount point `letter` among the mounted volumes `known` (`list_volumes`); `None` when it
/// is not mounted. Mount points are compared exactly (Unix names keep their case).
pub fn volume_now(known: &[VolumeInfo], letter: &str) -> Option<(bool, String)> {
    let want = norm_letter(letter);
    known.iter().find(|k| norm_letter(&k.letter) == want).map(|k| (k.cloud, k.fs.clone()))
}

/// Bytes per allocation unit the index keeps for a volume: its block size (there are no cloud drives on Linux;
/// `cloud` is there for the same signature as on Windows).
pub fn alloc_unit(cluster: u64, _cloud: bool) -> u64 {
    cluster
}

/// The name a `/dev/disk/by-*` folder gives the device `source` (`by-label` → the label, `by-uuid` → the
/// UUID). Links are compared by where they point, so `/dev/mapper/vg-lv` finds `../../dm-0`.
fn disk_name(kind: &str, source: &str) -> Option<String> {
    let dev = std::fs::canonicalize(source).ok()?;
    let rd = std::fs::read_dir(Path::new("/dev/disk").join(kind)).ok()?;
    rd.flatten().find(|e| std::fs::canonicalize(e.path()).ok().as_deref() == Some(dev.as_path())).map(|e| unescape(&e.file_name().to_string_lossy().replace("\\x20", " ")))
}

/// Disk volumes, `selected` false (the engine fills it in). The label is the file system's own, else empty.
pub fn list_volumes() -> Vec<VolumeInfo> {
    mounts()
        .into_iter()
        .map(|m| {
            let (capacity, free) = capacity_free(&m.point);
            let label = disk_name("by-label", &m.source).unwrap_or_default();
            VolumeInfo { letter: m.point, label, fs: m.fs, capacity, free, cloud: false, selected: false }
        })
        .collect()
}

/// Names the saved index of the volume at `root`: a hash of its file system's UUID when `root` is a mount
/// point (the same however the disk is mounted later), else a stable hash of the path (test roots).
pub fn volume_serial(root: &Path) -> u32 {
    let path = root.to_string_lossy();
    let path = if path.len() > 1 { path.trim_end_matches('/') } else { &path };
    let uuid = mounts().into_iter().find(|m| m.point == path).and_then(|m| disk_name("by-uuid", &m.source));
    let key = match uuid {
        Some(u) => format!("uuid:{u}"),
        None => path.to_string(),
    };
    twox_hash::XxHash3_64::oneshot(key.as_bytes()) as u32
}

/// `/` plus a separate `/home`.
pub fn default_selection(vols: &[VolumeInfo]) -> Vec<String> {
    vols.iter().filter(|v| v.letter == "/" || v.letter == "/home").map(|v| v.letter.clone()).collect()
}

/// A volume name as the engine keeps it: the mount point without a trailing `/` (Unix names keep their case).
pub fn norm_letter(letter: &str) -> String {
    let l = letter.trim();
    let t = l.trim_end_matches('/');
    if t.is_empty() && l.starts_with('/') {
        "/".into()
    } else {
        t.into()
    }
}

/// The folder a volume named `letter` is walked from.
pub fn root_of(letter: &str) -> PathBuf {
    PathBuf::from(letter)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "\
26 1 252:0 / / rw,relatime shared:1 - ext4 /dev/mapper/ubuntu--vg-ubuntu--lv rw
22 26 0:21 / /proc rw,nosuid shared:13 - proc proc rw
31 26 259:2 / /boot rw,relatime shared:60 - ext4 /dev/nvme0n1p2 rw
33 31 259:1 / /boot/efi rw,relatime shared:62 - vfat /dev/nvme0n1p1 rw
40 26 7:3 / /snap/core22/2045 ro,nodev shared:70 - squashfs /dev/loop3 ro
41 26 252:0 /var/lib/x /srv/bind rw shared:1 - ext4 /dev/mapper/ubuntu--vg-ubuntu--lv rw
42 26 8:17 / /media/usuario/Mis\\040Fotos rw,nosuid shared:80 - exfat /dev/sdb1 rw
43 26 0:30 / /run/user/1000 rw shared:90 - tmpfs tmpfs rw
";

    #[test]
    fn disk_mounts_keep_the_disks_and_leave_the_plumbing_out() {
        let m = disk_mounts(&parse_mountinfo(SAMPLE));
        let points: Vec<&str> = m.iter().map(|m| m.point.as_str()).collect();
        assert_eq!(points, ["/", "/boot", "/boot/efi", "/media/usuario/Mis Fotos"]);
        assert_eq!(m[3].fs, "exfat");
    }

    #[test]
    fn the_same_disk_twice_is_one_volume() {
        let text = "1 0 8:1 / /mnt/b rw - ext4 /dev/sda1 rw\n2 0 8:1 / /m rw - ext4 /dev/sda1 rw\n";
        let m = disk_mounts(&parse_mountinfo(text));
        assert_eq!(m.len(), 1);
        assert_eq!(m[0].point, "/m");
    }

    #[test]
    fn default_selection_is_the_system_and_home() {
        let v = |l: &str| VolumeInfo { letter: l.into(), label: String::new(), fs: "ext4".into(), capacity: 0, free: 0, cloud: false, selected: false };
        assert_eq!(default_selection(&[v("/"), v("/boot"), v("/home"), v("/media/x")]), ["/", "/home"]);
    }

    #[test]
    fn this_machine_has_a_root_volume() {
        let vols = list_volumes();
        assert!(vols.iter().any(|v| v.letter == "/" && v.capacity > 0), "{vols:?}");
        assert!(cluster_size(Path::new("/")) >= 512);
    }

    #[test]
    fn volume_serial_of_mounts_and_folders() {
        let a = volume_serial(Path::new("/tmp/.tmpA1"));
        assert_eq!(a, volume_serial(Path::new("/tmp/.tmpA1/")));
        assert_ne!(a, volume_serial(Path::new("/tmp/.tmpA2")));
        assert_ne!(volume_serial(Path::new("/")), 0);
    }
}
