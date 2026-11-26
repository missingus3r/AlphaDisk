//! Protected zones (spec 5.8): what never goes to the Recycle Bin, not even when the app runs as admin. They
//! are seen and searched like anything else, but Supr says why they cannot go.
//!
//! Every path is normalized before it is compared (`\\?\` prefix, forward slashes, case, `.` and `..`
//! resolved lexically, trailing separators), so `\\?\c:\WINDOWS\x`, `c:/windows/x` and `C:\Users\..\Windows\x`
//! are all `C:\Windows\x`. `blocked_reason` also asks the disk for the other names of the same path (8.3 short
//! names, links in its folders). A name that ends in a dot or a space is refused (`BAD_NAME`), never rewritten:
//! Windows would read `a.` as `a`, which can be another, existing file (such names exist, made through WSL or
//! `\\?\` paths).
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;

/// The system folders the zones hang from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProtectedEnv {
    /// `C:\Windows`
    pub windows: String,
    /// `C:\Program Files` and `C:\Program Files (x86)`.
    pub program_files: Vec<String>,
    /// `C:\ProgramData`
    pub program_data: String,
    /// `C:`
    pub system_drive: String,
}

// Why something cannot go to the Recycle Bin (Spanish: the interface shows them through `t()`).
pub const WINDOWS: &str = "Es parte de Windows.";
pub const PROGRAMS: &str = "Es de un programa instalado: se quita con «Desinstalar», en Apps.";
pub const WINDOWS_DATA: &str = "Son datos de Windows.";
pub const HOLDS_SYSTEM: &str = "Adentro hay carpetas de Windows.";
pub const DRIVE_ROOT: &str = "Es la raíz del disco.";
pub const RECYCLE_BIN: &str = "Es la papelera de Windows: se vacía desde Windows.";
pub const DISK_SYSTEM: &str = "Es parte del sistema del disco.";
pub const SYSTEM_FILE: &str = "Es un archivo de sistema de Windows.";
pub const NOT_LOCAL: &str = "Solo se manda a la papelera lo que está en un disco de esta PC.";
pub const NOT_FULL_PATH: &str = "No es una ruta completa.";
pub const PROFILE: &str = "Es una carpeta de usuario que Windows necesita.";
pub const BAD_NAME: &str = "No es un nombre válido en Windows.";

/// Files Windows keeps in the root of any drive.
const ROOT_FILES: [&str; 3] = ["HIBERFIL.SYS", "PAGEFILE.SYS", "SWAPFILE.SYS"];
/// What starts Windows, in the root of the system drive.
const BOOT_FILES: [&str; 2] = ["BOOTMGR", "BOOTNXT"];
const BOOT_DIRS: [&str; 2] = ["BOOT", "RECOVERY"];

impl ProtectedEnv {
    /// This PC's folders (known folders, else the environment, else the usual `C:` ones). Program Files
    /// also keeps the usual names on the system drive, so a moved folder protects both places.
    pub fn from_system() -> Self {
        use windows_sys::Win32::UI::Shell::{FOLDERID_ProgramData, FOLDERID_ProgramFiles, FOLDERID_ProgramFilesX86, FOLDERID_Windows};
        let var = |name: &str| std::env::var(name).ok().filter(|v| !v.trim().is_empty());
        let windows = known_folder(&FOLDERID_Windows).or_else(|| var("SystemRoot")).unwrap_or_else(|| r"C:\Windows".into());
        let system_drive = var("SystemDrive").or_else(|| windows.get(..2).map(str::to_string)).unwrap_or_else(|| "C:".into());
        let mut program_files: Vec<String> = Vec::new();
        let found = [
            known_folder(&FOLDERID_ProgramFiles),
            known_folder(&FOLDERID_ProgramFilesX86),
            var("ProgramFiles"),
            var("ProgramFiles(x86)"),
            var("ProgramW6432"),
            Some(format!(r"{system_drive}\Program Files")),
            Some(format!(r"{system_drive}\Program Files (x86)")),
        ];
        for p in found.into_iter().flatten() {
            if !program_files.iter().any(|q| q.eq_ignore_ascii_case(&p)) {
                program_files.push(p);
            }
        }
        let program_data = known_folder(&FOLDERID_ProgramData).or_else(|| var("ProgramData")).unwrap_or_else(|| format!(r"{system_drive}\ProgramData"));
        ProtectedEnv { windows, program_files, program_data, system_drive }
    }
}

/// A known folder's path (`SHGetKnownFolderPath`).
pub(crate) fn known_folder(id: &windows_sys::core::GUID) -> Option<String> {
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::{SHGetKnownFolderPath, KF_FLAG_DEFAULT};
    let mut out: windows_sys::core::PWSTR = std::ptr::null_mut();
    // SAFETY: `out` receives a NUL-terminated string the shell allocates; it is freed below in every case.
    unsafe {
        let hr = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT as u32, std::ptr::null_mut(), &mut out);
        let path = if hr >= 0 && !out.is_null() {
            let n = (0..).take_while(|&i| *out.add(i) != 0).count();
            Some(String::from_utf16_lossy(std::slice::from_raw_parts(out, n)))
        } else {
            None
        };
        CoTaskMemFree(out as *const _);
        path.filter(|p| !p.is_empty())
    }
}

/// A full local path taken apart: the drive letter and the names under it, with `.` and `..` resolved.
/// Every name is kept exactly as given; one that ends in a dot or a space is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
struct NormPath {
    drive: char,
    parts: Vec<String>,
}

impl NormPath {
    fn parse(path: &str) -> Result<NormPath, &'static str> {
        // Only leading blanks go: a trailing space can be part of the last name (refused below).
        let s = path.trim_start().replace('/', "\\");
        let rest = if let Some(r) = s.strip_prefix(r"\\?\") {
            if r.get(..4).is_some_and(|u| u.eq_ignore_ascii_case(r"UNC\")) {
                return Err(NOT_LOCAL);
            }
            r
        } else if s.starts_with(r"\\") || s.starts_with(r"\??\") {
            // Network shares and device paths: no Recycle Bin there (or not a file at all).
            return Err(NOT_LOCAL);
        } else {
            s.as_str()
        };
        let b = rest.as_bytes();
        if b.len() < 2 || !b[0].is_ascii_alphabetic() || b[1] != b':' || (b.len() > 2 && b[2] != b'\\') {
            return Err(NOT_FULL_PATH);
        }
        let mut parts: Vec<String> = Vec::new();
        for comp in rest[2..].split('\\') {
            match comp {
                "" | "." => {}
                ".." => {
                    parts.pop();
                }
                _ => {
                    // Windows would drop them and reach another name.
                    if comp.ends_with(['.', ' ']) {
                        return Err(BAD_NAME);
                    }
                    let name = comp;
                    if name.chars().any(|c| (c as u32) < 0x20 || matches!(c, ':' | '*' | '?' | '"' | '<' | '>' | '|')) {
                        return Err(BAD_NAME);
                    }
                    parts.push(name.to_string());
                }
            }
        }
        Ok(NormPath { drive: (b[0] as char).to_ascii_uppercase(), parts })
    }

    /// `C:\a\b`, or `C:\` for the root.
    fn to_path(&self) -> String {
        format!("{}:\\{}", self.drive, self.parts.join("\\"))
    }

    fn upper(&self) -> Vec<String> {
        self.parts.iter().map(|p| p.to_uppercase()).collect()
    }
}

/// `path` as the shell gets it (`C:\a\b`, original case): the same text that was checked.
pub fn normalize(path: &str) -> Result<String, &'static str> {
    NormPath::parse(path).map(|p| p.to_path())
}

#[derive(Clone, Copy)]
enum Zone {
    Windows,
    Programs,
    WindowsData,
}

/// The protected folders of `env`: drive, names in uppercase and which zone.
fn zones(env: &ProtectedEnv) -> Vec<(char, Vec<String>, Zone)> {
    let mut out = Vec::new();
    let mut add = |p: &str, z: Zone| {
        if let Ok(n) = NormPath::parse(p) {
            if !n.parts.is_empty() {
                out.push((n.drive, n.upper(), z));
            }
        }
    };
    add(&env.windows, Zone::Windows);
    for p in &env.program_files {
        add(p, Zone::Programs);
    }
    add(&format!(r"{}\Microsoft", env.program_data), Zone::WindowsData);
    out
}

/// `path` is `zone` or something inside it.
fn within(path: &[String], zone: &[String]) -> bool {
    path.len() >= zone.len() && path[..zone.len()] == *zone
}

/// Inside `zone`, not `zone` itself.
fn strictly_within(path: &[String], zone: &[String]) -> bool {
    path.len() > zone.len() && within(path, zone)
}

/// Why `path` can never go to the Recycle Bin, from its text alone; `None` when it may.
pub fn protected_reason(path: &str, env: &ProtectedEnv) -> Option<&'static str> {
    let p = match NormPath::parse(path) {
        Ok(p) => p,
        Err(reason) => return Some(reason),
    };
    let up = p.upper();
    let Some(first) = up.first().map(String::as_str) else {
        return Some(DRIVE_ROOT);
    };
    // The root of any drive.
    if first == "$RECYCLE.BIN" {
        return Some(RECYCLE_BIN);
    }
    if first.starts_with('$') || first == "SYSTEM VOLUME INFORMATION" {
        return Some(DISK_SYSTEM);
    }
    if up.len() == 1 && ROOT_FILES.contains(&first) {
        return Some(SYSTEM_FILE);
    }
    if first == "WINDOWSAPPS" {
        return Some(PROGRAMS);
    }
    // The root of the system drive.
    if env.system_drive.chars().next().map(|c| c.to_ascii_uppercase()) == Some(p.drive) {
        if up.len() == 1 && BOOT_FILES.contains(&first) {
            return Some(SYSTEM_FILE);
        }
        if BOOT_DIRS.contains(&first) {
            return Some(DISK_SYSTEM);
        }
    }
    let zones = zones(env);
    for (drive, zone, kind) in &zones {
        if *drive != p.drive || !within(&up, zone) {
            continue;
        }
        // The exceptions: what is inside C:\Windows\Temp and C:\ProgramData\Microsoft\Windows\WER.
        let inside = |sub: &[&str]| {
            let mut e = zone.clone();
            e.extend(sub.iter().map(|s| s.to_string()));
            strictly_within(&up, &e)
        };
        return match kind {
            Zone::Windows if inside(&["TEMP"]) => None,
            Zone::Windows => Some(WINDOWS),
            Zone::Programs => Some(PROGRAMS),
            Zone::WindowsData if inside(&["WINDOWS", "WER"]) => None,
            Zone::WindowsData => Some(WINDOWS_DATA),
        };
    }
    // A folder that holds a zone (C:\ProgramData holds C:\ProgramData\Microsoft).
    if zones.iter().any(|(drive, zone, _)| *drive == p.drive && strictly_within(zone, &up)) {
        return Some(HOLDS_SYSTEM);
    }
    None
}

/// `protected_reason` of `path` and of the other names the disk knows it by: its long name (when it was
/// given with 8.3 short names) and its real folder (when a folder above it is a link, like
/// `C:\Users\All Users` → `C:\ProgramData`). The item itself is not followed: recycling a link moves only
/// the link.
///
/// It also keeps the users' own folders, which the spec's list leaves out: `C:\Users`, each profile in it
/// and the profile's `AppData`, `AppData\Local`, `LocalLow` and `Roaming` themselves (what is inside them
/// may go).
pub fn blocked_reason(path: &str, env: &ProtectedEnv) -> Option<&'static str> {
    let any = |p: &str| protected_reason(p, env).or_else(|| profile_reason(p, env));
    if let Some(r) = any(path) {
        return Some(r);
    }
    let norm = normalize(path).ok()?;
    disk_aliases(&norm).iter().find_map(|a| any(a))
}

/// `PROFILE` for `C:\Users`, a profile folder, its AppData and the three folders right under it.
fn profile_reason(path: &str, env: &ProtectedEnv) -> Option<&'static str> {
    let p = NormPath::parse(path).ok()?;
    let users = NormPath::parse(&format!(r"{}\Users", env.system_drive)).ok()?;
    let (up, u) = (p.upper(), users.upper());
    if users.drive != p.drive || !within(&up, &u) {
        return None;
    }
    let rest = &up[u.len()..];
    let own = match rest.len() {
        0 | 1 => true,
        2 => rest[1] == "APPDATA",
        3 => rest[1] == "APPDATA" && matches!(rest[2].as_str(), "LOCAL" | "LOCALLOW" | "ROAMING"),
        _ => false,
    };
    own.then_some(PROFILE)
}

fn wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

/// `\\?\C:\…`, so the calls below take paths of any length.
fn verbatim(norm: &str) -> String {
    format!(r"\\?\{norm}")
}

/// Calls `f(buffer, len)` with a bigger buffer until the answer fits; `None` when it fails. A `\\?\` in
/// front of the answer is dropped.
fn grow(mut f: impl FnMut(*mut u16, u32) -> u32) -> Option<String> {
    let mut buf = vec![0u16; 512];
    loop {
        let n = f(buf.as_mut_ptr(), buf.len() as u32) as usize;
        if n == 0 {
            return None;
        }
        if n < buf.len() {
            let s = String::from_utf16_lossy(&buf[..n]);
            return Some(s.strip_prefix(r"\\?\").map(str::to_string).unwrap_or(s));
        }
        buf.resize(n + 1, 0);
    }
}

/// The long (not 8.3) spelling of an existing path, as the disk has it; `None` when it does not exist.
pub(crate) fn long_path(path: &str) -> Option<String> {
    use windows_sys::Win32::Storage::FileSystem::GetLongPathNameW;
    let v = wide(path);
    // SAFETY: `v` is NUL-terminated and `grow` passes a buffer of the length it says.
    grow(|buf, len| unsafe { GetLongPathNameW(v.as_ptr(), buf, len) })
}

/// Other names of the normalized path `norm` on the disk (none when it does not exist).
fn disk_aliases(norm: &str) -> Vec<String> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, GetFinalPathNameByHandleW, GetLongPathNameW, FILE_FLAG_BACKUP_SEMANTICS, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
        OPEN_EXISTING, VOLUME_NAME_DOS,
    };
    let mut out = Vec::new();
    let v = wide(&verbatim(norm));
    // SAFETY: `v` is NUL-terminated and `grow` passes a buffer of the length it says.
    let long = grow(|buf, len| unsafe { GetLongPathNameW(v.as_ptr(), buf, len) });
    let full = long.clone().unwrap_or_else(|| norm.to_string());
    out.extend(long);
    // The folder the item is in, with every link above it resolved.
    if let Some(cut) = full.rfind('\\').filter(|&i| i > 2) {
        let (parent, name) = (&full[..cut], &full[cut + 1..]);
        let pw = wide(&verbatim(parent));
        // SAFETY: the folder is opened for no access (only its name is read) and closed right after.
        unsafe {
            let h = CreateFileW(pw.as_ptr(), 0, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, std::ptr::null(), OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, std::ptr::null_mut());
            if h != INVALID_HANDLE_VALUE {
                let real = grow(|buf, len| GetFinalPathNameByHandleW(h, buf, len, VOLUME_NAME_DOS));
                CloseHandle(h);
                if let Some(r) = real {
                    out.push(format!("{}\\{name}", r.trim_end_matches('\\')));
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env() -> ProtectedEnv {
        ProtectedEnv {
            windows: r"C:\Windows".into(),
            program_files: vec![r"C:\Program Files".into(), r"C:\Program Files (x86)".into()],
            program_data: r"C:\ProgramData".into(),
            system_drive: "C:".into(),
        }
    }
    fn blocked(p: &str) -> bool {
        protected_reason(p, &env()).is_some()
    }

    #[test]
    fn protects_windows_but_not_windows_temp() {
        assert_eq!(protected_reason(r"C:\Windows\System32\kernel32.dll", &env()), Some(WINDOWS));
        assert!(blocked(r"C:\Windows"));
        assert!(blocked(r"C:\Windows\win.ini"));
        // What is inside Temp may go; Temp itself stays.
        assert_eq!(protected_reason(r"C:\Windows\Temp\x.tmp", &env()), None);
        assert_eq!(protected_reason(r"C:\Windows\Temp\sub\y.log", &env()), None);
        assert!(blocked(r"C:\Windows\Temp"));
        // Whole names only: these are other folders.
        assert!(!blocked(r"C:\Windows.old\x"));
        assert!(!blocked(r"C:\WindowsBackup\x"));
        assert!(!blocked(r"C:\Users\usuario\Windows\x"));
    }

    #[test]
    fn protects_program_files_and_windowsapps() {
        assert_eq!(protected_reason(r"C:\Program Files\App\app.exe", &env()), Some(PROGRAMS));
        assert_eq!(protected_reason(r"C:\Program Files (x86)\Steam", &env()), Some(PROGRAMS));
        assert_eq!(protected_reason(r"C:\Program Files\WindowsApps\Pkg_1.0_x64\a.dll", &env()), Some(PROGRAMS));
        assert!(blocked(r"C:\Program Files"));
        assert!(blocked(r"C:\Program Files (x86)"));
        // Store apps installed on another drive live in its root `WindowsApps`.
        assert_eq!(protected_reason(r"D:\WindowsApps\Pkg_1.0_x64", &env()), Some(PROGRAMS));
        assert!(!blocked(r"C:\Program FilesX\a"));
        assert!(!blocked(r"D:\Program Files\juego"));
        assert!(!blocked(r"C:\Users\usuario\WindowsApps"));
    }

    #[test]
    fn programdata_microsoft_except_wer() {
        assert_eq!(protected_reason(r"C:\ProgramData\Microsoft\Windows\Start Menu\x.lnk", &env()), Some(WINDOWS_DATA));
        assert!(blocked(r"C:\ProgramData\Microsoft"));
        assert!(blocked(r"C:\ProgramData\Microsoft\Windows\WER"));
        assert_eq!(protected_reason(r"C:\ProgramData\Microsoft\Windows\WER\ReportArchive\AppCrash_x", &env()), None);
        assert_eq!(protected_reason(r"C:\ProgramData\Microsoft\Windows\WER\ReportQueue", &env()), None);
        assert_eq!(protected_reason(r"C:\ProgramData\Otro\cache.bin", &env()), None);
        // ProgramData itself holds ProgramData\Microsoft.
        assert_eq!(protected_reason(r"C:\ProgramData", &env()), Some(HOLDS_SYSTEM));
    }

    #[test]
    fn protects_root_system_files_only_at_root() {
        assert_eq!(protected_reason(r"C:\$MFT", &env()), Some(DISK_SYSTEM));
        assert_eq!(protected_reason(r"C:\$x.txt", &env()), Some(DISK_SYSTEM));
        assert_eq!(protected_reason(r"C:\$WinREAgent\Scratch\a", &env()), Some(DISK_SYSTEM));
        assert_eq!(protected_reason(r"C:\$Recycle.Bin\S-1-5-21-1\$RAB12.txt", &env()), Some(RECYCLE_BIN));
        assert_eq!(protected_reason(r"C:\System Volume Information\tracking.log", &env()), Some(DISK_SYSTEM));
        assert_eq!(protected_reason(r"C:\hiberfil.sys", &env()), Some(SYSTEM_FILE));
        assert_eq!(protected_reason(r"C:\pagefile.sys", &env()), Some(SYSTEM_FILE));
        assert_eq!(protected_reason(r"C:\swapfile.sys", &env()), Some(SYSTEM_FILE));
        assert_eq!(protected_reason(r"D:\pagefile.sys", &env()), Some(SYSTEM_FILE));
        assert_eq!(protected_reason(r"D:\$RECYCLE.BIN", &env()), Some(RECYCLE_BIN));
        assert_eq!(protected_reason(r"C:\", &env()), Some(DRIVE_ROOT));
        assert_eq!(protected_reason("D:", &env()), Some(DRIVE_ROOT));
        // What starts Windows, in the root of the system drive.
        assert_eq!(protected_reason(r"C:\bootmgr", &env()), Some(SYSTEM_FILE));
        assert_eq!(protected_reason(r"C:\Recovery\WindowsRE\Winre.wim", &env()), Some(DISK_SYSTEM));
        assert_eq!(protected_reason(r"D:\Boot\notas.txt", &env()), None);
        // The same names anywhere else are the user's.
        assert_eq!(protected_reason(r"C:\Users\usuario\$x.txt", &env()), None);
        assert_eq!(protected_reason(r"C:\Users\usuario\pagefile.sys", &env()), None);
        assert_eq!(protected_reason(r"C:\Users\usuario\System Volume Information", &env()), None);
        assert_eq!(protected_reason(r"C:\juegos\hiberfil.sys", &env()), None);
    }

    #[test]
    fn blocks_user_profile_folders_but_not_their_contents() {
        let b = |p: &str| blocked_reason(p, &env());
        for p in [r"C:\Users", r"C:\Users\NoExiste", r"C:\Users\All Users", r"C:\Users\usuario\AppData", r"C:\Users\usuario\AppData\Local", r"C:\Users\usuario\AppData\Roaming\", r"c:\users\usuario\appdata\locallow"] {
            assert_eq!(b(p), Some(PROFILE), "{p}");
        }
        // What is inside them is the user's to clean.
        for p in [r"C:\Users\usuario\AppData\Local\Temp\x.tmp", r"C:\Users\usuario\AppData\Local\npm-cache", r"C:\Users\usuario\Downloads", r"C:\Users\usuario\Desktop\proyecto\node_modules", r"D:\Users\usuario"] {
            assert_eq!(b(p), None, "{p}");
        }
    }

    #[test]
    fn normalizes_prefix_case_and_dotdot() {
        assert_eq!(protected_reason(r"\\?\c:\WINDOWS\x", &env()), Some(WINDOWS));
        assert_eq!(protected_reason(r"C:\Windows\..\Users\x", &env()), None);
        assert!(blocked("c:/windows/system32/drivers"));
        assert!(blocked(r"C:\Windows\"));
        assert!(blocked(r"C:\Windows\\System32\\"));
        assert!(blocked(r"C:\Users\..\Windows\x"));
        assert!(blocked(r"C:\Users\.\usuario\..\..\Windows"));
        // `..` above the root stays at the root.
        assert!(blocked(r"C:\..\..\Windows\x"));
        // Leaving Temp with `..` is leaving the exception.
        assert!(blocked(r"C:\Windows\Temp\..\System32\x"));
        assert!(!blocked(r"\\?\C:\Windows\Temp\a\..\b.tmp"));
        // Windows would drop trailing dots and spaces: such names never pass.
        assert!(blocked(r"C:\Windows.\x"));
        assert!(blocked(r"C:\Windows \x"));
        assert!(blocked(r"C:\Program Files.\x"));
        assert_eq!(normalize(r"\\?\c:\Users\.\usuario\..\usuario\Año ñandú😀.txt\").as_deref(), Ok(r"C:\Users\usuario\Año ñandú😀.txt"));
        assert_eq!(normalize("c:/").as_deref(), Ok(r"C:\"));
    }

    #[test]
    fn names_ending_in_a_dot_or_a_space_are_refused_not_rewritten() {
        // Windows reads `C:\t\a.` as `C:\t\a`: another file, which may exist.
        for p in [r"C:\t\a.", r"C:\t\a ", r"C:\t\carpeta.\x", r"C:\t\carpeta \x", r"C:\t\...", r"C:\t\a. "] {
            assert_eq!(normalize(p), Err(BAD_NAME), "{p:?}");
            assert_eq!(protected_reason(p, &env()), Some(BAD_NAME), "{p:?}");
        }
        assert_eq!(normalize(r"C:\t\a.txt").as_deref(), Ok(r"C:\t\a.txt"));
        assert_eq!(normalize(r"  C:\t\.\a b\").as_deref(), Ok(r"C:\t\a b"));
    }

    #[test]
    fn refuses_what_is_not_a_full_local_path() {
        for p in ["", "  ", r"relative\x", r"\Windows\x", "C:Windows", r"\\server\share\x", r"\\?\UNC\server\share\x", r"\\.\C:\x", r"\??\C:\x", r"C:\Users\a:b", r"C:\Users\*"] {
            assert!(protected_reason(p, &env()).is_some(), "{p:?} should be refused");
        }
        assert_eq!(protected_reason(r"\\server\share\x", &env()), Some(NOT_LOCAL));
        assert_eq!(protected_reason(r"relative\x", &env()), Some(NOT_FULL_PATH));
    }

    #[test]
    fn from_system_finds_this_windows() {
        let e = ProtectedEnv::from_system();
        let up = |s: &str| s.to_uppercase();
        assert_eq!(up(&e.windows), up(&std::env::var("SystemRoot").unwrap()));
        assert_eq!(up(&e.program_data), up(&std::env::var("ProgramData").unwrap()));
        assert_eq!(up(&e.system_drive), up(&std::env::var("SystemDrive").unwrap()));
        let pf: Vec<String> = e.program_files.iter().map(|s| up(s)).collect();
        assert!(pf.contains(&up(&std::env::var("ProgramFiles").unwrap())), "{pf:?}");
        assert!(pf.contains(&up(&std::env::var("ProgramFiles(x86)").unwrap())), "{pf:?}");
        assert!(blocked_reason(r"C:\Windows\win.ini", &e).is_some());
    }

    #[test]
    fn blocks_aliases_on_disk() {
        // Read-only checks against this PC: nothing is touched.
        let e = ProtectedEnv::from_system();
        // `C:\Users\All Users` is a link to C:\ProgramData.
        let all_users = r"C:\Users\All Users\Microsoft\Windows\Start Menu";
        assert_eq!(protected_reason(all_users, &e), None, "lexically it is a user folder");
        assert_eq!(blocked_reason(all_users, &e), Some(WINDOWS_DATA));
        // Short (8.3) names, when the volume has them.
        let short = short_name(r"C:\Program Files");
        if short.to_uppercase() != r"C:\PROGRAM FILES" {
            let p = format!(r"{short}\Common Files");
            assert_eq!(blocked_reason(&p, &e), Some(PROGRAMS), "{p}");
        }
        // A user's own file stays free.
        let tmp = tempfile::NamedTempFile::new().unwrap();
        assert_eq!(blocked_reason(tmp.path().to_str().unwrap(), &e), None);
    }

    fn short_name(p: &str) -> String {
        use std::os::windows::ffi::OsStrExt;
        let w: Vec<u16> = std::ffi::OsStr::new(p).encode_wide().chain([0]).collect();
        let mut buf = vec![0u16; 1024];
        // SAFETY: `w` is NUL-terminated and `buf` has the length given.
        let n = unsafe { windows_sys::Win32::Storage::FileSystem::GetShortPathNameW(w.as_ptr(), buf.as_mut_ptr(), buf.len() as u32) } as usize;
        if n == 0 || n >= buf.len() {
            return p.to_string();
        }
        String::from_utf16_lossy(&buf[..n])
    }
}
