//! «Apps»: the programs Windows lists as installed (the Uninstall registry keys), each with how much room it
//! takes. The folder of the program is looked up in the index; the size the installer declared is the fallback.
use crate::index::Index;
use serde::Serialize;
use std::collections::HashMap;

/// One key under `...\CurrentVersion\Uninstall`, as read (nothing is filtered yet).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UninstallEntry {
    pub name: String,
    pub publisher: Option<String>,
    pub location: Option<String>,
    /// `EstimatedSize`, in KB.
    pub estimated_kb: Option<u64>,
    /// `YYYY-MM-DD` when the installer wrote a `YYYYMMDD` date.
    pub install_date: Option<String>,
    /// `SystemComponent` = 1: Windows hides these in Settings.
    pub system_component: bool,
    /// Has a `ParentKeyName`: it is an update of another entry.
    pub has_parent: bool,
    /// Linux: the declared size is the true one and the folder's is not (a flatpak's files are hard links into
    /// a shared store, a snap's folder is a mounted image).
    pub sized_by_estimate: bool,
}

/// A program of the list.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppRow {
    pub name: String,
    pub publisher: Option<String>,
    pub location: Option<String>,
    pub bytes: u64,
    /// True when `bytes` is the size of the folder in the index, false when it is the installer's estimate.
    pub from_index: bool,
    pub install_date: Option<String>,
}

/// `C:\Foo\` and `c:\foo` are the same place.
#[cfg(windows)]
fn norm(path: &str) -> String {
    path.trim().trim_matches('"').replace('/', "\\").trim_end_matches('\\').to_lowercase()
}

/// Unix paths keep their case; only the trailing `/` goes.
#[cfg(not(windows))]
fn norm(path: &str) -> String {
    let p = path.trim().trim_matches('"');
    let t = p.trim_end_matches('/');
    if t.is_empty() { "/".into() } else { t.into() }
}

/// Folders that many programs share: their size says nothing about one of them.
#[cfg(not(windows))]
fn is_shared(path: &str) -> bool {
    matches!(norm(path).as_str(), "/" | "/usr" | "/usr/bin" | "/usr/lib" | "/usr/share" | "/opt" | "/snap" | "/usr/local" | "/usr/local/bin")
}

/// Folders that many programs share: their size says nothing about one of them.
#[cfg(windows)]
fn is_shared(path: &str) -> bool {
    let p = norm(path);
    let b = p.as_bytes();
    if b.len() == 2 && b[1] == b':' {
        return true; // drive root («C:\» without its backslash)
    }
    if b.get(1) != Some(&b':') {
        return false;
    }
    let rest = &p[2..];
    rest == "\\program files" || rest == "\\program files (x86)"
}

/// The programs to show, largest first. `size_of` gives the size of a folder in the indexes (None when it is
/// not there). Skips system components, updates and entries without a name; the same name and folder is one program.
pub fn app_rows_with(entries: Vec<UninstallEntry>, size_of: &dyn Fn(&str) -> Option<u64>) -> Vec<AppRow> {
    let mut seen: HashMap<(String, String), usize> = HashMap::new();
    let mut out: Vec<AppRow> = Vec::new();
    for e in entries {
        let name = e.name.trim().to_string();
        if e.system_component || e.has_parent || name.is_empty() {
            continue;
        }
        let location = e.location.as_deref().map(|l| l.trim().trim_matches('"').to_string()).filter(|l| !l.is_empty());
        let indexed = location.as_deref().filter(|l| !e.sized_by_estimate && !is_shared(l)).and_then(size_of).filter(|&b| b > 0);
        let (bytes, from_index) = match indexed {
            Some(b) => (b, true),
            None => (e.estimated_kb.unwrap_or(0).saturating_mul(1024), false),
        };
        let row = AppRow { name: name.clone(), publisher: e.publisher.filter(|p| !p.trim().is_empty()), location: location.clone(), bytes, from_index, install_date: e.install_date };
        let key = (name.to_lowercase(), location.as_deref().map(norm).unwrap_or_default());
        match seen.get(&key) {
            Some(&i) => {
                // The same program under two keys (64 and 32 bit view): keep the fuller one.
                let old = &mut out[i];
                if row.bytes > old.bytes {
                    old.bytes = row.bytes;
                    old.from_index = row.from_index;
                }
                if old.publisher.is_none() {
                    old.publisher = row.publisher;
                }
                if old.install_date.is_none() {
                    old.install_date = row.install_date;
                }
            }
            None => {
                seen.insert(key, out.len());
                out.push(row);
            }
        }
    }
    out.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    out
}

/// `app_rows_with` over the index of one volume (`None`: every size is the installer's estimate).
pub fn app_rows(entries: Vec<UninstallEntry>, idx: Option<&Index>) -> Vec<AppRow> {
    app_rows_with(entries, &|loc| idx.and_then(|i| folder_size(i, loc)))
}

/// Size on disk of the folder `path` in `idx` (None when it is not in it, or is not a folder).
pub fn folder_size(idx: &Index, path: &str) -> Option<u64> {
    let id = idx.find_path(&norm(path))?;
    idx.flags(id).has(crate::index::Flags::DIR).then(|| idx.subtree(id).alloc)
}

/// Every key under the three Uninstall roots (HKLM 64-bit view, HKLM WOW6432Node, HKCU), unfiltered.
/// Read-only: the keys are opened with `KEY_READ` and nothing is ever written.
#[cfg(windows)]
pub fn read_uninstall_entries() -> Vec<UninstallEntry> {
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY};
    use winreg::RegKey;
    const PATH: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";
    let roots = [
        (RegKey::predef(HKEY_LOCAL_MACHINE), KEY_READ | KEY_WOW64_64KEY),
        (RegKey::predef(HKEY_LOCAL_MACHINE), KEY_READ | KEY_WOW64_32KEY),
        (RegKey::predef(HKEY_CURRENT_USER), KEY_READ | KEY_WOW64_64KEY),
    ];
    let mut out = Vec::new();
    for (root, flags) in roots {
        let Ok(uninstall) = root.open_subkey_with_flags(PATH, flags) else { continue };
        for name in uninstall.enum_keys().flatten() {
            let Ok(k) = uninstall.open_subkey_with_flags(&name, flags) else { continue };
            let text = |v: &str| k.get_value::<String, _>(v).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
            let dword = |v: &str| k.get_value::<u32, _>(v).ok();
            out.push(UninstallEntry {
                name: text("DisplayName").unwrap_or_default(),
                publisher: text("Publisher"),
                location: text("InstallLocation"),
                estimated_kb: dword("EstimatedSize").map(u64::from),
                install_date: text("InstallDate").and_then(|d| iso_date(&d)),
                system_component: dword("SystemComponent") == Some(1),
                has_parent: k.get_value::<String, _>("ParentKeyName").is_ok(),
                sized_by_estimate: false,
            });
        }
    }
    out
}

// Linux: apt packages with a menu entry, snaps and flatpaks (`apps_linux.rs`).
#[cfg(not(windows))]
#[path = "apps_linux.rs"]
mod linux;
#[cfg(not(windows))]
pub use linux::read_uninstall_entries;

/// The indexed volume a program's folder is on: the drive of `C:\...` on Windows, the longest mount point that
/// holds it on Linux.
pub fn volume_for(location: &str, letters: &[String]) -> Option<String> {
    let loc = location.trim_start_matches('"');
    if cfg!(windows) {
        let l = loc.get(..2).filter(|l| l.as_bytes()[1] == b':')?;
        return letters.iter().find(|x| x.eq_ignore_ascii_case(l)).cloned().or_else(|| Some(l.to_string()));
    }
    letters
        .iter()
        .filter(|m| m.as_str() == "/" || loc == m.as_str() || loc.strip_prefix(m.as_str()).is_some_and(|r| r.starts_with('/')))
        .max_by_key(|m| m.len())
        .cloned()
}

/// `20250131` -> `2025-01-31`; anything else is dropped.
#[cfg(windows)]
fn iso_date(d: &str) -> Option<String> {
    (d.len() == 8 && d.bytes().all(|b| b.is_ascii_digit())).then(|| format!("{}-{}-{}", &d[..4], &d[4..6], &d[6..]))
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::testutil::fake_index;

    fn entry(name: &str, location: Option<&str>, kb: Option<u64>) -> UninstallEntry {
        UninstallEntry { name: name.into(), location: location.map(Into::into), estimated_kb: kb, ..Default::default() }
    }

    fn idx() -> Index {
        fake_index(&[
            (r"C:\Apps\Foo\a.dll", 3000, 0),
            (r"C:\Apps\Foo\bin\b.exe", 2000, 0),
            (r"C:\Program Files\Foo\a.dll", 100, 0),
            (r"C:\Program Files\Other\a.dll", 900, 0),
        ])
    }

    #[test]
    fn location_found_uses_subtree() {
        let i = idx();
        // Case and a trailing backslash do not matter.
        let rows = app_rows(vec![entry("Foo", Some(r"c:\apps\FOO\"), Some(7))], Some(&i));
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].bytes, 5000);
        assert!(rows[0].from_index);
    }

    #[test]
    fn location_missing_uses_estimate() {
        let i = idx();
        let rows = app_rows(
            vec![entry("Gone", Some(r"C:\Apps\Gone"), Some(10)), entry("NoLocation", None, Some(20)), entry("D drive", Some(r"D:\x"), Some(30))],
            Some(&i),
        );
        let got: Vec<(&str, u64, bool)> = rows.iter().map(|r| (r.name.as_str(), r.bytes, r.from_index)).collect();
        assert_eq!(got, [("D drive", 30 * 1024, false), ("NoLocation", 20 * 1024, false), ("Gone", 10 * 1024, false)]);
        // No index at all: same.
        assert_eq!(app_rows(vec![entry("A", Some(r"C:\Apps\Foo"), Some(1))], None)[0].bytes, 1024);
    }

    #[test]
    fn shared_location_uses_estimate() {
        let i = idx();
        for loc in [r"C:\", "C:", r"c:\program files", r"C:\Program Files\", r"C:\PROGRAM FILES (X86)"] {
            let rows = app_rows(vec![entry("Shared", Some(loc), Some(4))], Some(&i));
            assert_eq!(rows[0].bytes, 4 * 1024, "{loc}");
            assert!(!rows[0].from_index, "{loc}");
        }
        // A folder inside Program Files is the program's own.
        let rows = app_rows(vec![entry("Other", Some(r"C:\Program Files\Other"), Some(4))], Some(&i));
        assert_eq!(rows[0].bytes, 900);
    }

    #[test]
    fn system_components_skipped() {
        let mut sys = entry("Sys", None, Some(1));
        sys.system_component = true;
        let mut upd = entry("Update", None, Some(1));
        upd.has_parent = true;
        let rows = app_rows(vec![sys, upd, entry("", None, Some(1)), entry("   ", None, Some(1)), entry("Real", None, Some(1))], None);
        assert_eq!(rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["Real"]);
    }

    #[test]
    fn duplicates_merged() {
        let i = idx();
        let mut a = entry("Foo", Some(r"C:\Apps\Foo"), Some(1));
        a.publisher = None;
        let mut b = entry("foo", Some(r"c:\apps\foo\"), Some(2));
        b.publisher = Some("Acme".into());
        // Same name, other folder: a different program.
        let c = entry("Foo", Some(r"C:\Program Files\Foo"), None);
        let rows = app_rows(vec![a, b, c], Some(&i));
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].bytes, 5000);
        assert_eq!(rows[0].publisher.as_deref(), Some("Acme"));
        assert_eq!(rows[1].bytes, 100);
    }

    #[test]
    fn iso_date_only_for_eight_digits() {
        assert_eq!(iso_date("20250131").as_deref(), Some("2025-01-31"));
        assert_eq!(iso_date("2025/01/31"), None);
        assert_eq!(iso_date("2025"), None);
    }

    #[test]
    fn registry_has_entries() {
        // Every Windows install has some; reading them must not panic (and never writes).
        assert!(!read_uninstall_entries().is_empty());
    }

    #[test]
    fn largest_first() {
        let rows = app_rows(vec![entry("b", None, Some(1)), entry("a", None, Some(3)), entry("c", None, Some(2))], None);
        assert_eq!(rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["a", "c", "b"]);
    }
}
