//! «Apps» on Linux: what the user installed and sees in the app grid.
//!
//! - apt packages that have a menu entry (a `.desktop` file in `/usr/share/applications` that is not hidden), read
//!   from dpkg's own files (`/var/lib/dpkg/status` and `info/<package>.list`): name from the menu entry, size
//!   from `Installed-Size`. Their files are spread over the system, so they have no folder.
//! - snaps (`snap list`): the size of the `.snap` image; base, core and snapd snaps are the system's.
//! - flatpaks (`flatpak list`): the declared size (their folder's files are hard links into a shared store).
//!
//! Read-only: nothing here runs as root or changes anything.
use super::UninstallEntry;
use std::collections::HashMap;
use std::path::Path;
use std::process::Command;

/// Every app of the three sources, unfiltered (the snaps of the system come marked `system_component`).
pub fn read_uninstall_entries() -> Vec<UninstallEntry> {
    let mut out = apt_entries(Path::new("/var/lib/dpkg"), &langs());
    out.extend(snap_entries());
    out.extend(flatpak_entries());
    out
}

/// `es_UY.UTF-8` → `["es_UY", "es"]`: the `Name[…]` keys to look for first.
fn langs() -> Vec<String> {
    let lang = ["LC_ALL", "LC_MESSAGES", "LANG"].iter().find_map(|v| std::env::var(v).ok().filter(|s| !s.is_empty())).unwrap_or_default();
    let base = lang.split(['.', '@']).next().unwrap_or("").to_string();
    let mut out = Vec::new();
    if !base.is_empty() && base != "C" && base != "POSIX" {
        out.push(base.clone());
        if let Some((short, _)) = base.split_once('_') {
            out.push(short.to_string());
        }
    }
    out
}

/// `YYYY-MM-DD` of a file's modification time.
fn file_date(p: &Path) -> Option<String> {
    let secs = std::fs::metadata(p).ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as i64;
    let (y, m, d) = civil_from_days(secs.div_euclid(86_400));
    Some(format!("{y:04}-{m:02}-{d:02}"))
}

/// Days since 1970-01-01 → (year, month, day) (Howard Hinnant's algorithm).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// One installed package of dpkg's status file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Package {
    pub name: String,
    pub arch: String,
    pub installed_kb: u64,
    pub maintainer: Option<String>,
}

/// The installed packages of a `status` file (stanzas separated by blank lines).
pub(crate) fn parse_status(text: &str) -> Vec<Package> {
    let mut out = Vec::new();
    for stanza in text.split("\n\n") {
        let field = |k: &str| stanza.lines().find_map(|l| l.strip_prefix(k).and_then(|r| r.strip_prefix(':'))).map(|v| v.trim().to_string());
        let installed = field("Status").is_some_and(|s| s.ends_with(" installed"));
        let Some(name) = field("Package").filter(|_| installed) else { continue };
        out.push(Package {
            name,
            arch: field("Architecture").unwrap_or_default(),
            installed_kb: field("Installed-Size").and_then(|s| s.parse().ok()).unwrap_or(0),
            // «Ubuntu Developers <ubuntu-devel-discuss@…>» → «Ubuntu Developers».
            maintainer: field("Maintainer").map(|m| m.split('<').next().unwrap_or("").trim().to_string()).filter(|m| !m.is_empty()),
        });
    }
    out
}

/// What a menu entry says: its name (in the user's language when it has one) and whether it is shown.
pub(crate) fn desktop_name(text: &str, langs: &[String]) -> Option<String> {
    let mut in_entry = false;
    let mut names: HashMap<String, String> = HashMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else { continue };
        let (k, v) = (k.trim(), v.trim());
        if (k == "NoDisplay" || k == "Hidden") && v.eq_ignore_ascii_case("true") {
            return None;
        }
        if k == "Type" && v != "Application" {
            return None;
        }
        if k == "Name" || k.starts_with("Name[") {
            names.insert(k.to_string(), v.to_string());
        }
    }
    langs.iter().find_map(|l| names.get(&format!("Name[{l}]")).cloned()).or_else(|| names.get("Name").cloned()).filter(|n| !n.is_empty())
}

/// The apt packages with a visible menu entry, from a dpkg folder (`/var/lib/dpkg`).
pub(crate) fn apt_entries(dpkg: &Path, langs: &[String]) -> Vec<UninstallEntry> {
    let status = std::fs::read_to_string(dpkg.join("status")).unwrap_or_default();
    let mut out = Vec::new();
    for p in parse_status(&status) {
        let info = dpkg.join("info");
        let list = [info.join(format!("{}:{}.list", p.name, p.arch)), info.join(format!("{}.list", p.name))].into_iter().find(|f| f.exists());
        let Some(list) = list else { continue };
        let files = std::fs::read_to_string(&list).unwrap_or_default();
        let name = files
            .lines()
            .filter(|l| l.starts_with("/usr/share/applications/") && l.ends_with(".desktop"))
            .find_map(|l| desktop_name(&std::fs::read_to_string(l).ok()?, langs));
        let Some(name) = name else { continue };
        out.push(UninstallEntry {
            name,
            publisher: p.maintainer.clone(),
            location: None,
            estimated_kb: Some(p.installed_kb),
            install_date: file_date(&list),
            system_component: false,
            has_parent: false,
            sized_by_estimate: true,
        });
    }
    out
}

/// One line of `snap list`: `name version rev tracking publisher notes`.
pub(crate) fn parse_snap_list(text: &str) -> Vec<(String, String, String, Vec<String>)> {
    text.lines()
        .skip(1)
        .filter_map(|l| {
            let c: Vec<&str> = l.split_whitespace().collect();
            if c.len() < 6 {
                return None;
            }
            let publisher = c[4].trim_end_matches(['*', '✓', '✪']).to_string();
            let notes = c[5].split(',').filter(|n| *n != "-").map(str::to_string).collect();
            Some((c[0].to_string(), c[2].to_string(), publisher, notes))
        })
        .collect()
}

fn snap_entries() -> Vec<UninstallEntry> {
    let Ok(o) = Command::new("snap").args(["list", "--color=never", "--unicode=never"]).env("LC_ALL", "C").output() else { return Vec::new() };
    parse_snap_list(&String::from_utf8_lossy(&o.stdout))
        .into_iter()
        .map(|(name, rev, publisher, notes)| {
            let image = Path::new("/var/lib/snapd/snaps").join(format!("{name}_{rev}.snap"));
            let bytes = std::fs::metadata(&image).map(|m| m.len()).unwrap_or(0);
            let system = notes.iter().any(|n| matches!(n.as_str(), "base" | "core" | "snapd" | "gadget" | "kernel"));
            let location = format!("/snap/{name}");
            UninstallEntry {
                name,
                publisher: Some(publisher).filter(|p| !p.is_empty() && p != "-"),
                location: Some(location),
                estimated_kb: Some(bytes.div_ceil(1024)),
                install_date: file_date(&image),
                system_component: system,
                has_parent: false,
                sized_by_estimate: true,
            }
        })
        .collect()
}

/// `1.2 GB`, `850.3 MB`, `12 kB` (GLib's sizes: powers of 1000) → bytes.
pub(crate) fn parse_size(s: &str) -> Option<u64> {
    let (num, unit) = s.trim().split_once(char::is_whitespace)?;
    let n: f64 = num.replace(',', ".").parse().ok()?;
    let mult = match unit.trim() {
        "bytes" | "B" => 1.0,
        "kB" | "KB" => 1e3,
        "MB" => 1e6,
        "GB" => 1e9,
        "TB" => 1e12,
        _ => return None,
    };
    Some((n * mult) as u64)
}

fn flatpak_entries() -> Vec<UninstallEntry> {
    let Ok(o) = Command::new("flatpak").args(["list", "--app", "--columns=name,application,origin,installation,size"]).env("LC_ALL", "C").output() else { return Vec::new() };
    let home = std::env::var("HOME").unwrap_or_default();
    String::from_utf8_lossy(&o.stdout)
        .lines()
        .filter_map(|l| {
            let c: Vec<&str> = l.split('\t').collect();
            if c.len() < 5 {
                return None;
            }
            let location = if c[3] == "user" { format!("{home}/.local/share/flatpak/app/{}", c[1]) } else { format!("/var/lib/flatpak/app/{}", c[1]) };
            Some(UninstallEntry {
                name: c[0].to_string(),
                publisher: Some(c[2].to_string()).filter(|p| !p.is_empty()),
                location: Some(location),
                estimated_kb: parse_size(c[4]).map(|b| b.div_ceil(1024)),
                install_date: None,
                system_component: false,
                has_parent: false,
                sized_by_estimate: true,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpkg_status_gives_the_installed_packages() {
        let text = "Package: vlc\nStatus: install ok installed\nArchitecture: amd64\nInstalled-Size: 120\nMaintainer: Ubuntu Developers <x@y>\n\nPackage: viejo\nStatus: deinstall ok config-files\nInstalled-Size: 5\n";
        let p = parse_status(text);
        assert_eq!(p, vec![Package { name: "vlc".into(), arch: "amd64".into(), installed_kb: 120, maintainer: Some("Ubuntu Developers".into()) }]);
    }

    #[test]
    fn menu_entries_in_the_users_language_and_hidden_ones_left_out() {
        let langs = vec!["es_UY".to_string(), "es".to_string()];
        let e = "[Desktop Entry]\nType=Application\nName=Media Player\nName[es]=Reproductor\n[Desktop Action x]\nName[es_UY]=Otra cosa\n";
        assert_eq!(desktop_name(e, &langs).as_deref(), Some("Reproductor"));
        assert_eq!(desktop_name("[Desktop Entry]\nName=A\nNoDisplay=true\n", &langs), None);
        assert_eq!(desktop_name("[Desktop Entry]\nType=Link\nName=A\n", &langs), None);
        assert_eq!(desktop_name("[Desktop Entry]\nName=Solo\n", &[]).as_deref(), Some("Solo"));
    }

    #[test]
    fn apt_entries_need_a_visible_menu_entry() {
        let t = tempfile::tempdir().unwrap();
        let info = t.path().join("info");
        std::fs::create_dir(&info).unwrap();
        std::fs::write(t.path().join("status"), "Package: sinmenu\nStatus: install ok installed\nArchitecture: all\nInstalled-Size: 9\n\nPackage: vlc-bin\nStatus: install ok installed\nArchitecture: amd64\nInstalled-Size: 300\n").unwrap();
        std::fs::write(info.join("sinmenu.list"), "/usr/bin/x\n").unwrap();
        // The real VLC menu entry of this machine, when it is there; else nothing is found and that is right too.
        std::fs::write(info.join("vlc-bin:amd64.list"), "/usr/bin/vlc\n/usr/share/applications/vlc.desktop\n").unwrap();
        let got = apt_entries(t.path(), &[]);
        assert!(got.iter().all(|e| e.name != "sinmenu"));
        if Path::new("/usr/share/applications/vlc.desktop").exists() {
            assert_eq!(got.len(), 1);
            assert_eq!(got[0].estimated_kb, Some(300));
            assert!(got[0].sized_by_estimate && got[0].location.is_none());
        }
    }

    #[test]
    fn snap_list_lines() {
        let text = "Name Version Rev Tracking Publisher Notes\ncore24 20260410 1643 latest/stable canonical** base\nchromium 158.0 3604 latest/stable canonical** -\n";
        let s = parse_snap_list(text);
        assert_eq!(s[0], ("core24".into(), "1643".into(), "canonical".into(), vec!["base".to_string()]));
        assert_eq!(s[1].3, Vec::<String>::new());
    }

    #[test]
    fn glib_sizes() {
        assert_eq!(parse_size("1.2 GB"), Some(1_200_000_000));
        assert_eq!(parse_size("850 MB"), Some(850_000_000));
        assert_eq!(parse_size("12 kB"), Some(12_000));
        assert_eq!(parse_size("raro"), None);
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(20_000), (2024, 10, 4));
    }
}
