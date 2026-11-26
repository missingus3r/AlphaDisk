//! The only actions that touch the user's files on Linux: opening them, showing them in Files (the file
//! manager) and sending them to the trash. Everything goes through GIO, the library the desktop itself uses
//! (the WebKitGTK webview already links it):
//!
//! - Opening: `g_app_info_launch_default_for_uri`, the program the desktop has for that type (a folder opens in
//!   Files). Nothing runs as another user: the app never has more rights than its user.
//! - Showing: `org.freedesktop.FileManager1.ShowItems` on the session bus (Files opens the folder with the item
//!   selected); without a file manager that answers, the folder is opened instead.
//! - The trash: `g_file_trash`, the freedesktop trash (`~/.local/share/Trash`, or the disk's own `.Trash-<uid>`).
//!   Nothing is ever deleted for good: what cannot go to the trash stays where it is, with the reason. Protected
//!   zones are filtered before, so they never reach GIO.
use crate::protected::{blocked_reason, normalize, ProtectedEnv};
use gio::prelude::*;
use serde::Serialize;

/// What a recycle did with each path it got (as the caller passed it).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecycleReport {
    /// In the trash.
    pub recycled: Vec<String>,
    /// Still where they were, and why (GIO's own words, or one of the reasons below).
    pub failed: Vec<(String, String)>,
    /// Protected zones (`protected_linux.rs`): never handed to GIO.
    pub blocked: Vec<(String, String)>,
    /// Gone for good: never on Linux (the trash never deletes), kept for the same report as on Windows.
    pub deleted: Vec<String>,
    /// Gone from their place without GIO saying so: never on Linux either.
    pub unconfirmed: Vec<String>,
}

// Reasons and errors in Spanish (the interface shows them through `t()`).
pub const GONE: &str = "Ya no existe: se borró o se movió.";
pub const NO_TRASH: &str = "Este disco no tiene papelera, así que no se borró (la app nunca borra para siempre).";
pub const NO_ACCESS: &str = "No tenés permiso para moverlo a la papelera.";

fn existing(path: &str) -> Result<String, String> {
    let norm = normalize(path).map_err(str::to_string)?;
    if std::fs::symlink_metadata(&norm).is_err() {
        return Err(GONE.into());
    }
    Ok(norm)
}

fn uri_of(path: &str) -> String {
    gio::File::for_path(path).uri().to_string()
}

fn launch_uri(uri: &str) -> Result<(), String> {
    gio::AppInfo::launch_default_for_uri(uri, None::<&gio::AppLaunchContext>).map_err(|e| e.message().to_string())
}

/// Opens a file with its program (a folder in Files).
pub fn open_unelevated(path: &str) -> Result<(), String> {
    let norm = existing(path)?;
    launch_uri(&uri_of(&norm))
}

/// Shows a file selected in its folder: Files through `FileManager1.ShowItems`, else the folder itself.
pub fn reveal_unelevated(path: &str) -> Result<(), String> {
    let norm = existing(path)?;
    let shown = gio::bus_get_sync(gio::BusType::Session, None::<&gio::Cancellable>).and_then(|bus| {
        let args = (vec![uri_of(&norm)], String::new()).to_variant();
        bus.call_sync(
            Some("org.freedesktop.FileManager1"),
            "/org/freedesktop/FileManager1",
            "org.freedesktop.FileManager1",
            "ShowItems",
            Some(&args),
            None,
            gio::DBusCallFlags::NONE,
            5000,
            None::<&gio::Cancellable>,
        )
    });
    match shown {
        Ok(_) => Ok(()),
        Err(_) => {
            let dir = std::path::Path::new(&norm).parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or_else(|| "/".into());
            launch_uri(&uri_of(&dir))
        }
    }
}

/// The trash in Files (it is emptied from there, never from the app).
pub fn open_recycle_bin() -> Result<(), String> {
    launch_uri("trash:///")
}

/// The desktop's app store, where programs are uninstalled: App Center (Ubuntu) or GNOME Software.
pub fn open_apps_settings() -> Result<(), String> {
    for prog in ["snap-store", "/snap/bin/snap-store", "gnome-software", "plasma-discover"] {
        if std::process::Command::new(prog).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().is_ok() {
            return Ok(());
        }
    }
    Err("No se encontró la tienda de aplicaciones (App Center o GNOME Software).".into())
}

/// Why GIO could not trash something, in words for the user.
fn reason(e: &gio::glib::Error) -> String {
    if e.matches(gio::IOErrorEnum::NotSupported) {
        NO_TRASH.into()
    } else if e.matches(gio::IOErrorEnum::PermissionDenied) {
        NO_ACCESS.into()
    } else if e.matches(gio::IOErrorEnum::NotFound) {
        GONE.into()
    } else {
        e.message().to_string()
    }
}

/// Moves `paths` to the trash. Protected ones (and repeated ones) never reach GIO.
pub fn recycle(paths: &[String], env: &ProtectedEnv) -> RecycleReport {
    let mut report = RecycleReport::default();
    let mut todo: Vec<(String, String)> = Vec::new();
    for p in paths {
        if let Some(reason) = blocked_reason(p, env) {
            report.blocked.push((p.clone(), reason.to_string()));
            continue;
        }
        match normalize(p) {
            Ok(norm) if !todo.iter().any(|(_, n)| *n == norm) => todo.push((p.clone(), norm)),
            Ok(_) => {}
            Err(reason) => report.failed.push((p.clone(), reason.to_string())),
        }
    }
    // Parents before children: a folder that went takes what is inside with it.
    todo.sort_by(|a, b| a.1.len().cmp(&b.1.len()));
    let mut gone: Vec<String> = Vec::new();
    for (given, norm) in todo {
        if gone.iter().any(|g| norm.strip_prefix(g.as_str()).is_some_and(|r| r.starts_with('/'))) {
            report.recycled.push(given);
            continue;
        }
        if std::fs::symlink_metadata(&norm).is_err() {
            report.failed.push((given, GONE.into()));
            continue;
        }
        match gio::File::for_path(&norm).trash(None::<&gio::Cancellable>) {
            Ok(()) => {
                gone.push(norm);
                report.recycled.push(given);
            }
            Err(e) => report.failed.push((given, reason(&e))),
        }
    }
    report
}

/// `recycle`; the owner window only matters on Windows (GIO shows no windows of its own).
pub fn recycle_owned(paths: &[String], env: &ProtectedEnv, _owner: Option<isize>) -> RecycleReport {
    recycle(paths, env)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env() -> ProtectedEnv {
        ProtectedEnv::from_system()
    }

    /// A folder under the home (on the same disk as its trash), removed when dropped.
    fn scratch() -> tempfile::TempDir {
        let home = std::env::var("HOME").unwrap();
        tempfile::Builder::new().prefix("alphadisk-prueba-").tempdir_in(home).unwrap()
    }

    #[test]
    fn recycle_sends_files_to_the_trash_and_says_what_was_left() {
        let t = scratch();
        let a = t.path().join("alphadisk-prueba-a.txt");
        std::fs::write(&a, b"x").unwrap();
        let dir = t.path().join("alphadisk-prueba-carpeta");
        std::fs::create_dir(&dir).unwrap();
        let inner = dir.join("adentro.txt");
        std::fs::write(&inner, b"y").unwrap();
        let missing = t.path().join("no-existe.txt");
        let paths: Vec<String> = [&a, &inner, &dir, &missing].iter().map(|p| p.display().to_string()).collect();
        let mut paths = paths;
        paths.push("/etc/hostname".into());
        paths.push(a.display().to_string());
        let r = recycle(&paths, &env());
        assert!(!a.exists() && !dir.exists(), "{r:?}");
        assert_eq!(r.recycled.len(), 3, "{r:?}");
        assert_eq!(r.failed, vec![(missing.display().to_string(), GONE.to_string())]);
        assert_eq!(r.blocked, vec![("/etc/hostname".to_string(), crate::protected::SYSTEM.to_string())]);
        assert!(r.deleted.is_empty() && r.unconfirmed.is_empty());
    }

    #[test]
    fn opening_something_that_is_gone_says_so() {
        assert_eq!(open_unelevated("/no/existe/esto.txt"), Err(GONE.to_string()));
        assert_eq!(reveal_unelevated("/no/existe/esto.txt"), Err(GONE.to_string()));
        assert!(open_unelevated("relativo.txt").is_err());
    }
}
