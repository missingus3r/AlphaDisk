//! Protected zones on Linux: what never goes to the trash. They are seen and searched like anything else, but
//! Supr says why they cannot go.
//!
//! Every path is normalized before it is compared (`.` and `..` resolved lexically, repeated and trailing `/`
//! dropped); Unix names keep their case. `blocked_reason` also looks at the real folder above the item when one
//! of its folders is a link (`/lib` → `/usr/lib`); the item itself is not followed: trashing a link moves only
//! the link.

/// The folders the zones hang from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProtectedEnv {
    /// `/home/usuario`
    pub home: String,
    /// The user's own folders (`~/Escritorio`, `~/Descargas`…, from `user-dirs.dirs`).
    pub user_dirs: Vec<String>,
    /// Where each disk is mounted (`/`, `/boot`, `/media/usuario/USB`…).
    pub mounts: Vec<String>,
}

// Why something cannot go to the trash (Spanish: the interface shows them through `t()`).
pub const SYSTEM: &str = "Es parte del sistema.";
pub const PROGRAMS: &str = "Es de un programa instalado: se quita con «Desinstalar», en Apps.";
pub const SYSTEM_FILE: &str = "Es un archivo del sistema.";
pub const DRIVE_ROOT: &str = "Es la raíz de un disco.";
pub const RECYCLE_BIN: &str = "Es la papelera: se vacía desde Archivos.";
pub const NOT_FULL_PATH: &str = "No es una ruta completa.";
pub const PROFILE: &str = "Es una carpeta de usuario que el sistema necesita.";

/// Folders at the top of `/` that belong to the system (with everything in them).
const SYSTEM_DIRS: &[&str] = &["bin", "boot", "dev", "etc", "lib", "lib32", "lib64", "libx32", "lost+found", "proc", "root", "run", "sbin", "srv", "sys", "usr", "var", "cdrom"];
/// What installed programs live in, at the top of `/`.
const PROGRAM_DIRS: &[&str] = &["opt", "snap"];
/// Files at the top of `/` that the system needs (swap, kernel links).
const ROOT_FILES: &[&str] = &["swap.img", "swapfile", "vmlinuz", "vmlinuz.old", "initrd.img", "initrd.img.old"];
/// Folders of the home whose contents may go, but not the folder itself.
const HOME_KEEP: &[&str] = &[".local", ".local/share", ".config", ".cache", "snap"];

impl ProtectedEnv {
    /// This session's folders: `$HOME`, the XDG user folders and the mounted disks.
    pub fn from_system() -> Self {
        let home = std::env::var("HOME").ok().filter(|h| h.starts_with('/')).unwrap_or_else(|| "/root".into());
        let home = normalize(&home).unwrap_or(home);
        let user_dirs = user_dirs(&home, &std::fs::read_to_string(format!("{home}/.config/user-dirs.dirs")).unwrap_or_default());
        let mounts = crate::volumes::list_volumes().into_iter().map(|v| v.letter).collect();
        ProtectedEnv { home, user_dirs, mounts }
    }
}

/// The folders of a `user-dirs.dirs` file (`XDG_DOWNLOAD_DIR="$HOME/Descargas"`), plus the English names when
/// the file is missing. The home itself is left out (an unset folder points there).
pub fn user_dirs(home: &str, text: &str) -> Vec<String> {
    let mut out: Vec<String> = text
        .lines()
        .filter_map(|l| {
            let (k, v) = l.trim().split_once('=')?;
            if !k.starts_with("XDG_") || !k.ends_with("_DIR") {
                return None;
            }
            let v = v.trim().trim_matches('"').replace("$HOME", home);
            normalize(&v).ok().filter(|p| p != home)
        })
        .collect();
    if out.is_empty() {
        out = ["Desktop", "Documents", "Downloads", "Music", "Pictures", "Public", "Templates", "Videos"].iter().map(|d| format!("{home}/{d}")).collect();
    }
    out
}

/// `path` with `.` and `..` resolved and no repeated or trailing `/` (`/` stays `/`). Only absolute paths.
pub fn normalize(path: &str) -> Result<String, &'static str> {
    if !path.starts_with('/') {
        return Err(NOT_FULL_PATH);
    }
    let mut parts: Vec<&str> = Vec::new();
    for p in path.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    Ok(format!("/{}", parts.join("/")))
}

fn parts(norm: &str) -> Vec<&str> {
    norm.split('/').filter(|p| !p.is_empty()).collect()
}

/// `path` is `dir` or something inside it (both normalized).
fn within(path: &str, dir: &str) -> bool {
    dir == "/" || path == dir || path.strip_prefix(dir).is_some_and(|r| r.starts_with('/'))
}

/// Why `path` can never go to the trash, from its text alone; `None` when it may.
pub fn protected_reason(path: &str, env: &ProtectedEnv) -> Option<&'static str> {
    let norm = match normalize(path) {
        Ok(n) => n,
        Err(r) => return Some(r),
    };
    let p = parts(&norm);
    let Some(&first) = p.first() else { return Some(DRIVE_ROOT) };
    if env.mounts.iter().any(|m| *m == norm) {
        return Some(DRIVE_ROOT);
    }
    // The trash of the home and of every disk (`.Trash-1000` at a mount's top).
    if within(&norm, &format!("{}/.local/share/Trash", env.home)) {
        return Some(RECYCLE_BIN);
    }
    if env.mounts.iter().any(|m| {
        let rest = if m == "/" { Some(norm.as_str()) } else { norm.strip_prefix(m.as_str()) };
        rest.and_then(|r| r.strip_prefix('/')).is_some_and(|r| {
            let top = r.split('/').next().unwrap_or("");
            top == ".Trash" || top.starts_with(".Trash-")
        })
    }) {
        return Some(RECYCLE_BIN);
    }
    // Temporary files may go (`/tmp`, `/var/tmp` and what is in them, never the folders).
    if (first == "tmp" || norm.starts_with("/var/tmp/")) && p.len() > if first == "tmp" { 1 } else { 2 } {
        return None;
    }
    if first == "tmp" || norm == "/var/tmp" {
        return Some(SYSTEM);
    }
    if p.len() == 1 && ROOT_FILES.contains(&first) {
        return Some(SYSTEM_FILE);
    }
    if SYSTEM_DIRS.contains(&first) {
        return Some(SYSTEM);
    }
    if PROGRAM_DIRS.contains(&first) || within(&norm, &format!("{}/.local/share/flatpak", env.home)) {
        return Some(PROGRAMS);
    }
    None
}

/// `PROFILE` for `/home`, each home in it, the user's own folders and the home's `.config`, `.cache`,
/// `.local` and `.local/share` themselves (what is inside them may go).
fn profile_reason(norm: &str, env: &ProtectedEnv) -> Option<&'static str> {
    let p = parts(norm);
    if p.first() == Some(&"home") && p.len() <= 2 {
        return Some(PROFILE);
    }
    if norm == env.home || env.user_dirs.iter().any(|d| d == norm) {
        return Some(PROFILE);
    }
    HOME_KEEP.iter().any(|k| norm == format!("{}/{k}", env.home)).then_some(PROFILE)
}

/// `protected_reason` and the user folders of `path`, and of the same item seen through the real folder above
/// it (when a folder above is a link).
pub fn blocked_reason(path: &str, env: &ProtectedEnv) -> Option<&'static str> {
    let any = |p: &str| protected_reason(p, env).or_else(|| normalize(p).ok().and_then(|n| profile_reason(&n, env)));
    if let Some(r) = any(path) {
        return Some(r);
    }
    let norm = normalize(path).ok()?;
    let (dir, name) = norm.rsplit_once('/')?;
    let real = std::fs::canonicalize(if dir.is_empty() { "/" } else { dir }).ok()?;
    let real = format!("{}/{name}", real.to_string_lossy().trim_end_matches('/'));
    (real != norm).then(|| any(&real)).flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env() -> ProtectedEnv {
        ProtectedEnv {
            home: "/home/usuario".into(),
            user_dirs: vec!["/home/usuario/Escritorio".into(), "/home/usuario/Descargas".into()],
            mounts: vec!["/".into(), "/boot".into(), "/media/usuario/USB".into()],
        }
    }

    #[test]
    fn normalize_resolves_dots_and_separators() {
        assert_eq!(normalize("/home//usuario/./a/../b/").unwrap(), "/home/usuario/b");
        assert_eq!(normalize("/").unwrap(), "/");
        assert_eq!(normalize("/..").unwrap(), "/");
        assert_eq!(normalize("relativo/a"), Err(NOT_FULL_PATH));
    }

    #[test]
    fn the_system_and_programs_never_go() {
        let e = env();
        assert_eq!(protected_reason("/", &e), Some(DRIVE_ROOT));
        assert_eq!(protected_reason("/usr/bin/ls", &e), Some(SYSTEM));
        assert_eq!(protected_reason("/etc", &e), Some(SYSTEM));
        assert_eq!(protected_reason("/home/usuario/../../etc/passwd", &e), Some(SYSTEM));
        assert_eq!(protected_reason("/var/log/syslog", &e), Some(SYSTEM));
        assert_eq!(protected_reason("/swap.img", &e), Some(SYSTEM_FILE));
        assert_eq!(protected_reason("/opt/google/chrome", &e), Some(PROGRAMS));
        assert_eq!(protected_reason("/snap/firefox/1234", &e), Some(PROGRAMS));
        assert_eq!(protected_reason("/home/usuario/.local/share/flatpak/app/x", &e), Some(PROGRAMS));
        assert_eq!(protected_reason("/boot", &e), Some(DRIVE_ROOT));
        assert_eq!(protected_reason("/media/usuario/USB", &e), Some(DRIVE_ROOT));
        assert_eq!(protected_reason("/media/usuario/USB/fotos", &e), None);
    }

    #[test]
    fn temporary_files_and_the_users_own_files_may_go() {
        let e = env();
        assert_eq!(protected_reason("/tmp/x.log", &e), None);
        assert_eq!(protected_reason("/var/tmp/y/z", &e), None);
        assert_eq!(protected_reason("/tmp", &e), Some(SYSTEM));
        assert_eq!(protected_reason("/var/tmp", &e), Some(SYSTEM));
        assert_eq!(protected_reason("/home/usuario/Descargas/viejo.iso", &e), None);
        assert_eq!(protected_reason("/home/usuario/.cache/pip", &e), None);
        assert_eq!(protected_reason("/homeless/x", &e), None, "a name that only starts like a zone");
    }

    #[test]
    fn the_trash_is_emptied_from_files() {
        let e = env();
        assert_eq!(protected_reason("/home/usuario/.local/share/Trash/files/a", &e), Some(RECYCLE_BIN));
        assert_eq!(protected_reason("/media/usuario/USB/.Trash-1000/files/a", &e), Some(RECYCLE_BIN));
        assert_eq!(protected_reason("/.Trash-1000", &e), Some(RECYCLE_BIN));
        assert_eq!(protected_reason("/media/usuario/USB/.Trashy", &e), None);
    }

    #[test]
    fn the_users_folders_themselves_stay() {
        let e = env();
        for p in ["/home", "/home/usuario", "/home/otro", "/home/usuario/Descargas", "/home/usuario/.config", "/home/usuario/.local/share", "/home/usuario/.cache/"] {
            assert_eq!(blocked_reason(p, &e), Some(PROFILE), "{p}");
        }
        assert_eq!(blocked_reason("/home/usuario/.config/app", &e), None);
        assert_eq!(blocked_reason("/home/usuario/Descargas/a.zip", &e), None);
    }

    #[test]
    fn user_dirs_come_from_the_xdg_file() {
        let text = "# comentario\nXDG_DESKTOP_DIR=\"$HOME/Escritorio\"\nXDG_DOWNLOAD_DIR=\"$HOME/Descargas\"\nXDG_PUBLICSHARE_DIR=\"$HOME/\"\n";
        assert_eq!(user_dirs("/home/u", text), ["/home/u/Escritorio", "/home/u/Descargas"]);
        assert!(user_dirs("/home/u", "").contains(&"/home/u/Downloads".to_string()));
    }

    #[test]
    fn a_link_above_the_item_is_seen_through() {
        // `/lib` is a link to `usr/lib` on merged-/usr systems; either way it is the system.
        let e = env();
        assert_eq!(blocked_reason("/lib/x", &e), Some(SYSTEM));
        let t = tempfile::tempdir().unwrap();
        let link = t.path().join("enlace");
        std::os::unix::fs::symlink("/etc", &link).unwrap();
        assert_eq!(blocked_reason(&format!("{}/hosts", link.display()), &e), Some(SYSTEM));
        assert_eq!(blocked_reason(&link.display().to_string(), &e), None, "the link itself may go");
    }
}
