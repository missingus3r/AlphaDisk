//! «Limpieza» on Linux: the same groups as on Windows with this system's folders (temporary files, browser and
//! tool caches, thumbnails, crash reports, old downloads, dependencies of idle projects, and the trash's size).
//! Pure over the `Index` like the Windows rules: the folders come from a `CleanupEnv`.
use super::{dir_at, group, largest_first, named_dirs, old_children, Browser, CleanupGroup, GroupAction, DEPS_MIN_AGE, DOWNLOADS_MIN_AGE, TEMP_MIN_AGE};
use crate::index::{EntryId, Index};
use crate::tabs::projects::Project;
use std::collections::HashSet;

/// The folders and the clock the groups are computed from.
#[derive(Clone, Debug)]
pub struct CleanupEnv {
    /// Unix seconds.
    pub now: i64,
    /// `/home/usuario`
    pub home: String,
    /// The download folder (`XDG_DOWNLOAD_DIR`, it may be called «Descargas»).
    pub downloads: String,
    /// `/tmp` and `/var/tmp`.
    pub temp: Vec<String>,
    /// Entries of the shared folders (`/tmp`, `/var/tmp`, `/var/crash`) that belong to another user: they
    /// could not go to the trash, so they are never offered.
    pub others: HashSet<String>,
}

const SHARED: [&str; 3] = ["/tmp", "/var/tmp", "/var/crash"];

impl CleanupEnv {
    pub fn from_system(now: i64) -> Self {
        use std::os::unix::fs::MetadataExt;
        let home = std::env::var("HOME").ok().filter(|h| h.starts_with('/')).unwrap_or_else(|| "/root".into());
        let home = home.trim_end_matches('/').to_string();
        let dirs = std::fs::read_to_string(format!("{home}/.config/user-dirs.dirs")).unwrap_or_default();
        let downloads = dirs
            .lines()
            .find_map(|l| l.trim().strip_prefix("XDG_DOWNLOAD_DIR="))
            .map(|v| v.trim().trim_matches('"').replace("$HOME", &home))
            .filter(|d| d.starts_with('/'))
            .unwrap_or_else(|| format!("{home}/Downloads"));
        // SAFETY: plain query without arguments.
        let uid = unsafe { libc::getuid() };
        let mut others = HashSet::new();
        for d in SHARED {
            for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
                if e.metadata().is_ok_and(|m| m.uid() != uid) {
                    others.insert(e.path().to_string_lossy().into_owned());
                }
            }
        }
        CleanupEnv { now, home, downloads, temp: vec!["/tmp".into(), "/var/tmp".into()], others }
    }
}

/// Names of the programs running now (`/proc/<pid>/comm`, lowercase), one snapshot.
pub fn running_processes() -> HashSet<String> {
    let mut out = HashSet::new();
    for e in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        if !e.file_name().to_string_lossy().bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        if let Ok(c) = std::fs::read_to_string(e.path().join("comm")) {
            out.insert(c.trim().to_lowercase());
        }
    }
    out
}

const CHROME: Browser = Browser { name: "Chrome", exe: "chrome" };
const CHROMIUM: Browser = Browser { name: "Chromium", exe: "chromium" };
const EDGE: Browser = Browser { name: "Edge", exe: "msedge" };
const BRAVE: Browser = Browser { name: "Brave", exe: "brave" };
const OPERA: Browser = Browser { name: "Opera", exe: "opera" };
const FIREFOX: Browser = Browser { name: "Firefox", exe: "firefox" };

fn join(path: &str, rest: &str) -> String {
    format!("{}/{rest}", path.trim_end_matches('/'))
}

/// Every group with something in it, in the order the tab shows them.
pub fn cleanup_groups(idx: &Index, projects: &[Project], env: &CleanupEnv, running: &dyn Fn(&str) -> bool) -> Vec<CleanupGroup> {
    let now = env.now;
    let home = env.home.as_str();
    let mine = |ids: Vec<EntryId>| -> Vec<EntryId> { ids.into_iter().filter(|&i| !env.others.contains(&idx.path(i))).collect() };
    let mut out: Vec<CleanupGroup> = Vec::new();

    let temp: Vec<EntryId> = env.temp.iter().flat_map(|t| old_children(idx, t, now, Some((TEMP_MIN_AGE, true)))).collect();
    out.extend(group(idx, "temp-user", "Temporales", mine(temp)));

    // Browser caches: their own folder under `~/.cache` (the cache and nothing else), the caches kept with the
    // profile under `~/.config`, and the snap versions' copies.
    const CACHES: [&str; 3] = ["cache_data", "code cache", "gpucache"];
    let cache = join(home, ".cache");
    let config = join(home, ".config");
    let whole = |rels: &[&str]| -> Vec<EntryId> { rels.iter().filter_map(|r| dir_at(idx, &join(home, r))).collect() };
    let profile = |dir: &str| named_dirs(idx, &join(&config, dir), &CACHES, 3);
    let chromium_like = |cache_dir: &str, config_dir: &str| -> Vec<EntryId> {
        let mut v: Vec<EntryId> = dir_at(idx, &join(&cache, cache_dir)).into_iter().collect();
        v.extend(profile(config_dir));
        v
    };
    let mut firefox: Vec<EntryId> = named_dirs(idx, &join(&cache, "mozilla/firefox"), &["cache2"], 2);
    firefox.extend(named_dirs(idx, &join(home, "snap/firefox/common/.cache/mozilla/firefox"), &["cache2"], 2));
    let mut chromium = chromium_like("chromium", "chromium");
    chromium.extend(whole(&["snap/chromium/common/.cache/chromium"]));
    let found: Vec<(&Browser, Vec<EntryId>)> = vec![
        (&CHROME, chromium_like("google-chrome", "google-chrome")),
        (&CHROMIUM, chromium),
        (&EDGE, chromium_like("microsoft-edge", "microsoft-edge")),
        (&BRAVE, chromium_like("BraveSoftware", "BraveSoftware")),
        (&OPERA, chromium_like("opera", "opera")),
        (&FIREFOX, firefox),
    ];
    let all: Vec<EntryId> = found.iter().flat_map(|(_, ids)| ids.iter().copied()).collect();
    if let Some(mut g) = group(idx, "browser-cache", "Cachés de navegadores", all) {
        let names: Vec<&str> = found.iter().filter(|(b, ids)| ids.iter().any(|i| g.items.contains(i)) && running(b.exe)).map(|(b, _)| b.name).collect();
        if let Some((last, rest)) = names.split_last() {
            let list = if rest.is_empty() { (*last).to_string() } else { format!("{} y {last}", rest.join(", ")) };
            g.note = Some(format!("Cerrá {list} antes: hay archivos en uso"));
            g.note_arg = Some(list);
        }
        out.push(g);
    }

    let tools = whole(&[".cache/pip", ".npm/_cacache", ".cache/yarn", ".cache/go-build", ".cargo/registry/cache", ".gradle/caches", ".cache/pnpm", ".cache/huggingface/xet", ".cache/node-gyp", ".cache/typescript"]);
    out.extend(group(idx, "tool-cache", "Cachés de herramientas", tools));

    out.extend(group(idx, "thumbnails", "Miniaturas de imágenes", whole(&[".cache/thumbnails"])));

    let dumps = mine(old_children(idx, "/var/crash", now, None));
    out.extend(group(idx, "crash-dumps", "Informes de errores", dumps));

    out.extend(group(idx, "old-downloads", "Descargas viejas", old_children(idx, &env.downloads, now, Some((DOWNLOADS_MIN_AGE, false)))));

    let stale: Vec<EntryId> = projects
        .iter()
        .filter(|p| p.last_activity > 0 && now - p.last_activity >= DEPS_MIN_AGE)
        .flat_map(|p| p.heavy.iter().map(|h| h.id))
        .filter(|&h| idx.is_live(h))
        .collect();
    out.extend(group(idx, "stale-deps", "Dependencias sin uso", stale));

    // The trash: only its size, it is emptied from Files.
    let bin = dir_at(idx, &join(home, ".local/share/Trash")).map(|b| idx.subtree(b).alloc).unwrap_or(0);
    if bin > 0 {
        out.push(CleanupGroup {
            key: "recycle-bin",
            title: "Papelera",
            note: Some("Se vacía desde Archivos".into()),
            note_arg: None,
            items: Vec::new(),
            ages: Vec::new(),
            alloc: bin,
            action: GroupAction::OpenRecycleBin,
        });
    }
    largest_first(&mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tabs::projects::detect_projects;
    use crate::testutil::fake_index_at;

    const NOW: i64 = 1_800_000_000;
    const DAY: i64 = 86_400;

    fn env() -> CleanupEnv {
        CleanupEnv {
            now: NOW,
            home: "/home/u".into(),
            downloads: "/home/u/Descargas".into(),
            temp: vec!["/tmp".into(), "/var/tmp".into()],
            others: ["/tmp/de-otro".to_string()].into_iter().collect(),
        }
    }

    fn groups(files: &[(&str, u64, i64)], running: &[&str]) -> (Index, Vec<CleanupGroup>) {
        let idx = fake_index_at("/", files);
        let projects = detect_projects(&idx);
        let g = cleanup_groups(&idx, &projects, &env(), &|n| running.contains(&n));
        (idx, g)
    }

    fn names(idx: &Index, g: &CleanupGroup) -> Vec<String> {
        g.items.iter().map(|&i| idx.path(i)).collect()
    }

    #[test]
    fn linux_folders_make_the_groups() {
        let old = NOW - 200 * DAY;
        let (idx, g) = groups(
            &[
                ("/tmp/viejo.log", 4096, old),
                ("/tmp/nuevo.log", 4096, NOW - 60),
                ("/tmp/de-otro/x", 4096, old),
                ("/var/tmp/cosa/y.bin", 8192, old),
                ("/home/u/.cache/google-chrome/Default/Cache/data_1", 10_000, NOW),
                ("/home/u/.config/google-chrome/Default/Code Cache/js/a", 5_000, NOW),
                ("/home/u/.config/google-chrome/Default/Preferences", 100, NOW),
                ("/home/u/snap/firefox/common/.cache/mozilla/firefox/abc.default/cache2/entries/1", 7_000, NOW),
                ("/home/u/.cache/pip/http/a", 3_000, NOW),
                ("/home/u/.cache/thumbnails/large/a.png", 2_000, NOW),
                ("/home/u/Descargas/viejo.iso", 50_000, old),
                ("/home/u/Descargas/nuevo.pdf", 1_000, NOW),
                ("/home/u/.local/share/Trash/files/b.txt", 900, NOW),
            ],
            &["firefox"],
        );
        let by = |k: &str| g.iter().find(|x| x.key == k).unwrap_or_else(|| panic!("no group {k}"));
        assert_eq!(names(&idx, by("temp-user")), ["/var/tmp/cosa", "/tmp/viejo.log"], "old ones, never another user's");
        let browsers = by("browser-cache");
        assert_eq!(
            names(&idx, browsers),
            ["/home/u/.cache/google-chrome", "/home/u/snap/firefox/common/.cache/mozilla/firefox/abc.default/cache2", "/home/u/.config/google-chrome/Default/Code Cache"]
        );
        assert_eq!(browsers.note.as_deref(), Some("Cerrá Firefox antes: hay archivos en uso"));
        assert_eq!(names(&idx, by("tool-cache")), ["/home/u/.cache/pip"]);
        assert_eq!(names(&idx, by("thumbnails")), ["/home/u/.cache/thumbnails"]);
        assert_eq!(names(&idx, by("old-downloads")), ["/home/u/Descargas/viejo.iso"]);
        let bin = g.last().unwrap();
        assert_eq!((bin.key, bin.action, bin.alloc), ("recycle-bin", GroupAction::OpenRecycleBin, 900));
    }

    #[test]
    fn the_system_folders_of_this_machine_can_be_read() {
        let env = CleanupEnv::from_system(NOW);
        assert!(env.home.starts_with('/') && env.downloads.starts_with(&env.home));
        assert!(!running_processes().is_empty());
    }
}
