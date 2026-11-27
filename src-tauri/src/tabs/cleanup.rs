//! «Limpieza»: groups of things that are usually safe to send to the Recycle Bin (temporary files, caches,
//! crash dumps, old downloads, dependencies of idle projects), worked out from the index alone.
//!
//! Pure over the `Index`: the folders come from a `CleanupEnv` and the clock from its `now`, so tests use made
//! up paths. Nothing is ever chosen here; the window starts with everything unmarked.
use crate::index::{EntryId, Flags, Index};
use crate::query::Query;
#[cfg(windows)]
use crate::tabs::projects::Project;
use serde::Serialize;
use std::collections::HashSet;

const DAY: i64 = 86_400;
/// Temporary files younger than this may still be in use.
const TEMP_MIN_AGE: i64 = DAY;
const DOWNLOADS_MIN_AGE: i64 = 90 * DAY;
const DEPS_MIN_AGE: i64 = 60 * DAY;
/// How deep the browser folders are looked for under a profile root (`Default\Cache\Cache_Data` is 3).
#[cfg(windows)]
const BROWSER_DEPTH: usize = 5;

#[cfg(windows)]
/// The folders and the clock the groups are computed from.
#[derive(Clone, Debug)]
pub struct CleanupEnv {
    /// Unix seconds.
    pub now: i64,
    pub temp: String,
    pub windows_temp: String,
    pub local_appdata: String,
    pub appdata: String,
    pub user_profile: String,
    pub program_data: String,
    pub downloads: String,
}

#[cfg(windows)]
impl CleanupEnv {
    /// This PC's folders: `%TEMP%` in its long spelling (the variable often holds the 8.3 one), the known
    /// folders for Downloads (it may have been moved), the environment for the rest.
    pub fn from_system(now: i64) -> Self {
        use windows_sys::Win32::UI::Shell::{FOLDERID_Downloads, FOLDERID_LocalAppData, FOLDERID_ProgramData, FOLDERID_RoamingAppData, FOLDERID_Windows};
        let var = |name: &str| std::env::var(name).ok().filter(|v| !v.trim().is_empty());
        let long = |p: String| crate::protected::long_path(&p).unwrap_or(p);
        let known = |id: &windows_sys::core::GUID| crate::protected::known_folder(id);
        let user_profile = var("USERPROFILE").unwrap_or_default();
        let windows = known(&FOLDERID_Windows).or_else(|| var("SystemRoot")).unwrap_or_else(|| r"C:\Windows".into());
        CleanupEnv {
            now,
            temp: var("TEMP").or_else(|| var("TMP")).map(long).unwrap_or_default(),
            windows_temp: format!(r"{}\Temp", windows.trim_end_matches('\\')),
            local_appdata: known(&FOLDERID_LocalAppData).or_else(|| var("LOCALAPPDATA")).unwrap_or_default(),
            appdata: known(&FOLDERID_RoamingAppData).or_else(|| var("APPDATA")).unwrap_or_default(),
            downloads: known(&FOLDERID_Downloads).unwrap_or_else(|| format!(r"{user_profile}\Downloads")),
            program_data: known(&FOLDERID_ProgramData).or_else(|| var("ProgramData")).unwrap_or_default(),
            user_profile,
        }
    }
}

// Linux has its own folders and rules (`cleanup_linux.rs`); the helpers above and below are shared.
#[cfg(not(windows))]
#[path = "cleanup_linux.rs"]
mod linux;
#[cfg(not(windows))]
pub use linux::{cleanup_groups, running_processes, CleanupEnv};

/// What the group's button does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum GroupAction {
    Recycle,
    OpenRecycleBin,
}

/// One group of the tab. `items` are what can be marked; `alloc` is their size (the bin's own size for the
/// Recycle Bin group, which has no items).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CleanupGroup {
    pub key: &'static str,
    pub title: &'static str,
    /// Spanish text for `t()` (with the browser names already in it).
    pub note: Option<String>,
    /// The name list a translated note needs: «Chrome y Edge».
    pub note_arg: Option<String>,
    pub items: Vec<EntryId>,
    /// Unix seconds of each item: a folder's newest file, a file's own date (the age it was picked by).
    pub ages: Vec<i64>,
    pub alloc: u64,
    pub action: GroupAction,
}

#[cfg(windows)]
/// Names (lowercase) of the programs running now, one snapshot.
pub fn running_processes() -> HashSet<String> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS};
    let mut out = HashSet::new();
    // SAFETY: the snapshot handle is closed below; `entry.dwSize` is set as the API requires and its name is
    // NUL-terminated.
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return out;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut ok = Process32FirstW(snap, &mut entry);
        while ok != 0 {
            let n = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(entry.szExeFile.len());
            out.insert(String::from_utf16_lossy(&entry.szExeFile[..n]).to_lowercase());
            ok = Process32NextW(snap, &mut entry);
        }
        CloseHandle(snap);
    }
    out
}

/// Size an item counts for: the whole subtree for folders, its own allocation for files.
fn weight(idx: &Index, id: EntryId) -> u64 {
    if idx.is_dir(id) {
        idx.subtree_alloc(id)
    } else {
        idx.alloc(id)
    }
}

/// Newest `mtime` of `id` and everything under it.
pub fn newest(idx: &Index, id: EntryId) -> i64 {
    let mut best = idx.mtime(id);
    let mut stack = vec![id];
    while let Some(d) = stack.pop() {
        if !idx.is_dir(d) {
            continue;
        }
        for c in idx.children(d) {
            best = best.max(idx.mtime(c));
            stack.push(c);
        }
    }
    best
}

/// Live folder at `path` (`None` for an empty path or one this index does not hold).
fn dir_at(idx: &Index, path: &str) -> Option<EntryId> {
    if path.trim().is_empty() {
        return None;
    }
    idx.find_path(path).filter(|&d| idx.is_dir(d))
}

/// How old a child must be, by its newest file: `(seconds, strict)`; strict means «more than», else «at least».
type MinAge = (i64, bool);

/// Non-empty children of `path`, only the ones old enough when `min_age` is given. Hidden and system entries
/// (`desktop.ini`, `Thumbs.db`: Windows' own) are never offered.
fn old_children(idx: &Index, path: &str, now: i64, min_age: Option<MinAge>) -> Vec<EntryId> {
    let Some(dir) = dir_at(idx, path) else { return Vec::new() };
    idx.children(dir)
        .into_iter()
        .filter(|&c| weight(idx, c) > 0)
        .filter(|&c| !idx.flags(c).has(Flags::HIDDEN) && !idx.flags(c).has(Flags::SYSTEM))
        .filter(|&c| match min_age {
            None => true,
            Some((age, strict)) => {
                let d = now - newest(idx, c);
                if strict {
                    d > age
                } else {
                    d >= age
                }
            }
        })
        .collect()
}

/// Folders called one of `names` (lowercase) under `root`, not looking inside the ones found nor deeper than `depth`.
fn named_dirs(idx: &Index, root: &str, names: &[&str], depth: usize) -> Vec<EntryId> {
    let Some(start) = dir_at(idx, root) else { return Vec::new() };
    let mut found = Vec::new();
    let mut level = vec![start];
    for _ in 0..depth {
        let mut next = Vec::new();
        for d in level {
            for c in idx.children(d) {
                if !idx.is_dir(c) {
                    continue;
                }
                if names.iter().any(|n| idx.lower_eq(c, n)) {
                    found.push(c);
                } else {
                    next.push(c);
                }
            }
        }
        level = next;
    }
    found
}

/// A browser as the note names it, and its program.
struct Browser {
    name: &'static str,
    exe: &'static str,
}

#[cfg(windows)]
const CHROME: Browser = Browser { name: "Chrome", exe: "chrome.exe" };
#[cfg(windows)]
const EDGE: Browser = Browser { name: "Edge", exe: "msedge.exe" };
#[cfg(windows)]
const OPERA: Browser = Browser { name: "Opera", exe: "opera.exe" };
#[cfg(windows)]
const FIREFOX: Browser = Browser { name: "Firefox", exe: "firefox.exe" };

/// A group of `ids` (largest first, no repeats, nothing empty); `None` when nothing is left.
fn group(idx: &Index, key: &'static str, title: &'static str, ids: Vec<EntryId>) -> Option<CleanupGroup> {
    let mut seen = HashSet::new();
    let mut items: Vec<EntryId> = ids.into_iter().filter(|&i| weight(idx, i) > 0 && seen.insert(i)).collect();
    items.sort_by(|&a, &b| weight(idx, b).cmp(&weight(idx, a)).then(a.cmp(&b)));
    let alloc = items.iter().map(|&i| weight(idx, i)).sum();
    let ages = items.iter().map(|&i| if idx.is_dir(i) { newest(idx, i) } else { idx.mtime(i) }).collect();
    (alloc > 0).then_some(CleanupGroup { key, title, note: None, note_arg: None, items, ages, alloc, action: GroupAction::Recycle })
}

/// The groups narrowed by the top box (same syntax as the other tabs): each keeps its items that match, with
/// its total of those; a group left with none is not shown (nor the Recycle Bin's, which has no items).
pub fn filter_groups(idx: &Index, groups: &[CleanupGroup], filter: &Query) -> Vec<CleanupGroup> {
    if filter.is_empty() && !filter.has_excludes() {
        return groups.to_vec();
    }
    let mut out = groups
        .iter()
        .filter_map(|g| {
            let mut items = g.items.clone();
            crate::tabs::folders::keep_matching(idx, &mut items, filter);
            if items.is_empty() {
                return None;
            }
            let kept: HashSet<EntryId> = items.iter().copied().collect();
            let ages = g.items.iter().zip(&g.ages).filter(|(i, _)| kept.contains(i)).map(|(_, &a)| a).collect();
            let alloc = items.iter().map(|&i| weight(idx, i)).sum();
            Some(CleanupGroup { items, ages, alloc, ..g.clone() })
        })
        .collect::<Vec<_>>();
    largest_first(&mut out);
    out
}

/// Largest group first, the Recycle Bin always last (it is only opened from here); ties keep the order they came in.
fn largest_first(groups: &mut [CleanupGroup]) {
    groups.sort_by_key(|g| (g.action == GroupAction::OpenRecycleBin, std::cmp::Reverse(g.alloc)));
}

#[cfg(windows)]
fn join(path: &str, rest: &str) -> String {
    format!("{}\\{rest}", path.trim_end_matches('\\'))
}

#[cfg(windows)]
/// Every group with something in it, in the order the tab shows them.
pub fn cleanup_groups(idx: &Index, projects: &[Project], env: &CleanupEnv, running: &dyn Fn(&str) -> bool) -> Vec<CleanupGroup> {
    let now = env.now;
    let mut out: Vec<CleanupGroup> = Vec::new();

    out.extend(group(idx, "temp-user", "Temporales del usuario", old_children(idx, &env.temp, now, Some((TEMP_MIN_AGE, true)))));
    // Run as SYSTEM, both are the same folder.
    if !env.windows_temp.eq_ignore_ascii_case(&env.temp) {
        out.extend(group(idx, "temp-windows", "Temporales de Windows", old_children(idx, &env.windows_temp, now, Some((TEMP_MIN_AGE, true)))));
    }

    // Browser caches, remembering whose they are for the note.
    const CACHES: [&str; 3] = ["cache_data", "code cache", "gpucache"];
    let opera_roots = [join(&env.local_appdata, "Opera Software"), join(&env.appdata, "Opera Software")];
    let found: Vec<(&Browser, Vec<EntryId>)> = vec![
        (&CHROME, named_dirs(idx, &join(&env.local_appdata, r"Google\Chrome\User Data"), &CACHES, BROWSER_DEPTH)),
        (&EDGE, named_dirs(idx, &join(&env.local_appdata, r"Microsoft\Edge\User Data"), &CACHES, BROWSER_DEPTH)),
        (&OPERA, opera_roots.iter().flat_map(|r| named_dirs(idx, r, &CACHES, BROWSER_DEPTH)).collect()),
        (&FIREFOX, named_dirs(idx, &join(&env.local_appdata, r"Mozilla\Firefox\Profiles"), &["cache2"], 2)),
    ];
    let all: Vec<EntryId> = found.iter().flat_map(|(_, ids)| ids.iter().copied()).collect();
    if let Some(mut g) = group(idx, "browser-cache", "Cachés de navegadores", all) {
        // Only browsers that have something in the list are named.
        let names: Vec<&str> = found.iter().filter(|(b, ids)| ids.iter().any(|i| g.items.contains(i)) && running(b.exe)).map(|(b, _)| b.name).collect();
        if let Some((last, rest)) = names.split_last() {
            let list = if rest.is_empty() { (*last).to_string() } else { format!("{} y {last}", rest.join(", ")) };
            g.note = Some(format!("Cerrá {list} antes: hay archivos en uso"));
            g.note_arg = Some(list);
        }
        out.push(g);
    }

    let tools = [
        join(&env.local_appdata, "npm-cache"),
        join(&env.local_appdata, r"pip\Cache"),
        join(&env.local_appdata, r"Yarn\Cache"),
        join(&env.local_appdata, r"NuGet\v3-cache"),
        join(&env.user_profile, r".cargo\registry\cache"),
    ];
    out.extend(group(idx, "tool-cache", "Cachés de herramientas", tools.iter().filter_map(|p| dir_at(idx, p)).collect()));

    let dumps = [
        join(&env.local_appdata, "CrashDumps"),
        join(&env.program_data, r"Microsoft\Windows\WER\ReportArchive"),
        join(&env.program_data, r"Microsoft\Windows\WER\ReportQueue"),
    ];
    out.extend(group(idx, "crash-dumps", "Volcados de errores", dumps.iter().flat_map(|p| old_children(idx, p, now, None)).collect()));

    out.extend(group(idx, "old-downloads", "Descargas viejas", old_children(idx, &env.downloads, now, Some((DOWNLOADS_MIN_AGE, false)))));

    let stale: Vec<EntryId> = projects
        .iter()
        .filter(|p| p.last_activity > 0 && now - p.last_activity >= DEPS_MIN_AGE)
        .flat_map(|p| p.heavy.iter().map(|h| h.id))
        .filter(|&h| idx.is_live(h))
        .collect();
    out.extend(group(idx, "stale-deps", "Dependencias sin uso", stale));

    // The bin: only its size, it is emptied from Windows.
    let bin = idx.find_path(&format!("{}\\$Recycle.Bin", idx.root_name())).map(|b| idx.subtree(b).alloc).unwrap_or(0);
    if bin > 0 {
        out.push(CleanupGroup {
            key: "recycle-bin",
            title: "Papelera",
            note: Some("Se vacía desde Windows".into()),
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

#[cfg(windows)]
#[cfg(test)]
mod tests {
    use super::*;

    use crate::tabs::projects::detect_projects;
    use crate::testutil::fake_index;

    const NOW: i64 = 1_800_000_000;

    fn env() -> CleanupEnv {
        CleanupEnv {
            now: NOW,
            temp: r"C:\Users\u\AppData\Local\Temp".into(),
            windows_temp: r"C:\Windows\Temp".into(),
            local_appdata: r"C:\Users\u\AppData\Local".into(),
            appdata: r"C:\Users\u\AppData\Roaming".into(),
            user_profile: r"C:\Users\u".into(),
            program_data: r"C:\ProgramData".into(),
            downloads: r"C:\Users\u\Downloads".into(),
        }
    }

    fn groups(files: &[(&str, u64, i64)], running: &[&str]) -> (Index, Vec<CleanupGroup>) {
        let idx = fake_index(files);
        let projects = detect_projects(&idx);
        let running: Vec<String> = running.iter().map(|s| s.to_string()).collect();
        let g = cleanup_groups(&idx, &projects, &env(), &|n| running.iter().any(|r| r == n));
        (idx, g)
    }

    fn group<'a>(g: &'a [CleanupGroup], key: &str) -> Option<&'a CleanupGroup> {
        g.iter().find(|x| x.key == key)
    }

    fn names(idx: &Index, g: &CleanupGroup) -> Vec<String> {
        g.items.iter().map(|&i| idx.path(i)).collect()
    }

    const OLD: i64 = NOW - 10 * DAY;

    #[test]
    fn the_top_box_filters_the_items_and_hides_empty_groups() {
        let old = NOW - 120 * DAY;
        let (idx, g) = groups(
            &[
                (r"C:\Users\u\AppData\Local\Temp\old.tmp", 100, OLD),
                (r"C:\Users\u\AppData\Local\Temp\dir\a.bin", 300, OLD),
                (r"C:\Users\u\Downloads\viejo.iso", 800, old),
                (r"C:\Users\u\Downloads\fotos\playa.jpg", 50, old),
                (r"C:\$Recycle.Bin\S-1-5\$Rabc.txt", 500, OLD),
            ],
            &[],
        );
        let q = |s: &str| crate::query::parse(s, &crate::query::Clock { now: NOW, utc_offset_secs: 0 });
        let keys = |g: &[CleanupGroup]| g.iter().map(|x| x.key).collect::<Vec<_>>();
        assert_eq!(keys(&g), ["old-downloads", "temp-user", "recycle-bin"], "largest first, the Recycle Bin last");
        // Nothing in the box: everything.
        assert_eq!(keys(&filter_groups(&idx, &g, &q(""))), keys(&g));
        let f = filter_groups(&idx, &g, &q("iso"));
        assert_eq!(keys(&f), ["old-downloads"]);
        assert_eq!(names(&idx, &f[0]), [r"C:\Users\u\Downloads\viejo.iso"]);
        assert_eq!(f[0].alloc, 800, "the heading counts what is shown");
        // Same syntax as the other tabs: a type keeps the folders that hold it; an exclusion alone filters too.
        let f = filter_groups(&idx, &g, &q("tipo:imagenes"));
        assert_eq!(names(&idx, &f[0]), [r"C:\Users\u\Downloads\fotos"]);
        assert_eq!(keys(&filter_groups(&idx, &g, &q("-iso -fotos"))), ["temp-user"]);
        // Narrowed, the totals change and the order follows them (Downloads keeps only the 50 of the photos).
        assert_eq!(keys(&filter_groups(&idx, &g, &q("-iso"))), ["temp-user", "old-downloads"]);
    }

    #[test]
    fn temp_user_lists_old_children() {
        let (idx, g) = groups(
            &[
                (r"C:\Users\u\AppData\Local\Temp\old.tmp", 100, OLD),
                (r"C:\Users\u\AppData\Local\Temp\dir\a.bin", 300, OLD),
                (r"C:\Users\u\AppData\Local\Temp\dir\b.bin", 50, OLD),
                (r"C:\Users\u\AppData\Local\Temp\fresh.tmp", 999, NOW - 3600),
                // A folder with one fresh file inside is in use as a whole.
                (r"C:\Users\u\AppData\Local\Temp\busy\x.bin", 10, OLD),
                (r"C:\Users\u\AppData\Local\Temp\busy\y.bin", 20, NOW - 60),
            ],
            &[],
        );
        let t = group(&g, "temp-user").unwrap();
        assert_eq!(t.title, "Temporales del usuario");
        assert_eq!(t.action, GroupAction::Recycle);
        // Largest first; each child is its own item, a folder weighs its whole subtree.
        assert_eq!(names(&idx, t), [r"C:\Users\u\AppData\Local\Temp\dir", r"C:\Users\u\AppData\Local\Temp\old.tmp"]);
        assert_eq!(t.alloc, 450);
    }

    #[test]
    fn each_item_keeps_the_age_it_was_chosen_by() {
        let (idx, g) = groups(
            &[
                (r"C:\Users\u\AppData\Local\Temp\dir\a.bin", 300, NOW - 9 * DAY),
                (r"C:\Users\u\AppData\Local\Temp\dir\b.bin", 50, NOW - 5 * DAY),
                (r"C:\Users\u\AppData\Local\Temp\old.tmp", 100, NOW - 20 * DAY),
            ],
            &[],
        );
        let t = group(&g, "temp-user").unwrap();
        // A folder's age is its newest file's; a file's is its own. Computed once, with the group.
        assert_eq!(t.ages, [NOW - 5 * DAY, NOW - 20 * DAY]);
        let q = crate::query::parse("old", &crate::query::Clock { now: NOW, utc_offset_secs: 0 });
        let f = filter_groups(&idx, &g, &q);
        assert_eq!((f[0].items.len(), f[0].ages.as_slice()), (1, [NOW - 20 * DAY].as_slice()));
    }

    #[test]
    fn temp_windows_lists_old_children() {
        let (idx, g) = groups(&[(r"C:\Windows\Temp\a.log", 40, OLD), (r"C:\Windows\Temp\new.log", 40, NOW), (r"C:\Windows\other.dll", 5, OLD)], &[]);
        let t = group(&g, "temp-windows").unwrap();
        assert_eq!(names(&idx, t), [r"C:\Windows\Temp\a.log"]);
        assert!(group(&g, "temp-user").is_none());
    }

    #[test]
    fn browser_cache_finds_the_cache_folders() {
        let (idx, g) = groups(
            &[
                (r"C:\Users\u\AppData\Local\Google\Chrome\User Data\Default\Cache\Cache_Data\f_1", 500, OLD),
                (r"C:\Users\u\AppData\Local\Google\Chrome\User Data\Default\Code Cache\js\a", 200, OLD),
                (r"C:\Users\u\AppData\Local\Google\Chrome\User Data\Default\GPUCache\data_0", 100, OLD),
                (r"C:\Users\u\AppData\Local\Google\Chrome\User Data\Default\Cookies", 900, OLD),
                (r"C:\Users\u\AppData\Local\Google\Chrome\User Data\Profile 1\Cache\Cache_Data\f_2", 50, OLD),
                (r"C:\Users\u\AppData\Local\Microsoft\Edge\User Data\Default\Cache\Cache_Data\f", 70, OLD),
                (r"C:\Users\u\AppData\Local\Opera Software\Opera Stable\Cache\Cache_Data\f", 60, OLD),
                (r"C:\Users\u\AppData\Roaming\Opera Software\Opera Stable\GPUCache\f", 30, OLD),
                (r"C:\Users\u\AppData\Local\Mozilla\Firefox\Profiles\abc.default\cache2\entries\e", 80, OLD),
                (r"C:\Users\u\AppData\Local\Mozilla\Firefox\Profiles\abc.default\prefs.js", 99, OLD),
            ],
            &[],
        );
        let b = group(&g, "browser-cache").unwrap();
        let n = names(&idx, b);
        assert_eq!(n.len(), 8, "{n:?}");
        assert!(n.iter().all(|p| !p.ends_with("Cookies") && !p.ends_with("prefs.js")));
        assert!(n.iter().any(|p| p.ends_with(r"abc.default\cache2")));
        assert_eq!(b.alloc, 500 + 200 + 100 + 50 + 70 + 60 + 30 + 80);
        assert_eq!(b.note, None);
    }

    #[test]
    fn browser_note_when_running() {
        let files = [
            (r"C:\Users\u\AppData\Local\Google\Chrome\User Data\Default\Cache\Cache_Data\f", 5, OLD),
            (r"C:\Users\u\AppData\Local\Microsoft\Edge\User Data\Default\GPUCache\f", 5, OLD),
        ];
        let (_, g) = groups(&files, &["chrome.exe"]);
        let b = group(&g, "browser-cache").unwrap();
        assert_eq!(b.note.as_deref(), Some("Cerrá Chrome antes: hay archivos en uso"));
        assert_eq!(b.note_arg.as_deref(), Some("Chrome"));
        // Firefox is running but has nothing in the list: it is not named.
        let (_, g) = groups(&files, &["chrome.exe", "msedge.exe", "firefox.exe"]);
        assert_eq!(group(&g, "browser-cache").unwrap().note.as_deref(), Some("Cerrá Chrome y Edge antes: hay archivos en uso"));
    }

    #[test]
    fn tool_cache_lists_the_folders_themselves() {
        let (idx, g) = groups(
            &[
                (r"C:\Users\u\AppData\Local\npm-cache\_cacache\x", 400, OLD),
                (r"C:\Users\u\AppData\Local\pip\Cache\http\y", 300, OLD),
                (r"C:\Users\u\AppData\Local\Yarn\Cache\z", 200, OLD),
                (r"C:\Users\u\AppData\Local\NuGet\v3-cache\w", 100, OLD),
                (r"C:\Users\u\.cargo\registry\cache\index\c", 600, OLD),
                (r"C:\Users\u\.cargo\registry\src\keep", 900, OLD),
            ],
            &[],
        );
        let t = group(&g, "tool-cache").unwrap();
        assert_eq!(t.alloc, 1600);
        assert_eq!(names(&idx, t)[0], r"C:\Users\u\.cargo\registry\cache");
        assert_eq!(t.items.len(), 5);
    }

    #[test]
    fn crash_dumps_lists_children_of_the_three_folders() {
        let (idx, g) = groups(
            &[
                (r"C:\Users\u\AppData\Local\CrashDumps\app.dmp", 100, OLD),
                (r"C:\ProgramData\Microsoft\Windows\WER\ReportArchive\Crash_1\r.wer", 50, OLD),
                (r"C:\ProgramData\Microsoft\Windows\WER\ReportQueue\Crash_2\r.wer", 40, NOW),
                (r"C:\ProgramData\Microsoft\Windows\WER\Temp\keep", 70, OLD),
            ],
            &[],
        );
        let c = group(&g, "crash-dumps").unwrap();
        // No age limit here.
        assert_eq!(c.items.len(), 3);
        assert_eq!(c.alloc, 190);
        assert!(names(&idx, c).iter().all(|p| !p.ends_with("keep")));
    }

    #[test]
    fn old_downloads_lists_children_untouched_for_90_days() {
        let (idx, g) = groups(
            &[
                (r"C:\Users\u\Downloads\old.iso", 800, NOW - 120 * DAY),
                (r"C:\Users\u\Downloads\folder\a", 10, NOW - 100 * DAY),
                (r"C:\Users\u\Downloads\recent.zip", 900, NOW - 5 * DAY),
            ],
            &[],
        );
        let d = group(&g, "old-downloads").unwrap();
        assert_eq!(names(&idx, d), [r"C:\Users\u\Downloads\old.iso", r"C:\Users\u\Downloads\folder"]);
    }

    #[test]
    fn hidden_and_system_files_are_not_offered() {
        let old = NOW - 120 * DAY;
        let mut idx = fake_index(&[
            (r"C:\Users\u\Downloads\desktop.ini", 282, old),
            (r"C:\Users\u\Downloads\Thumbs.db", 9000, old),
            (r"C:\Users\u\Downloads\old.iso", 800, old),
            (r"C:\Users\u\AppData\Local\Temp\desktop.ini", 100, OLD),
            (r"C:\Users\u\AppData\Local\Temp\a.tmp", 100, OLD),
        ]);
        for (p, bits) in [
            (r"C:\Users\u\Downloads\desktop.ini", Flags::HIDDEN | Flags::SYSTEM),
            (r"C:\Users\u\Downloads\Thumbs.db", Flags::HIDDEN),
            (r"C:\Users\u\AppData\Local\Temp\desktop.ini", Flags::SYSTEM),
        ] {
            let id = idx.find_path(p).unwrap();
            idx.add_flags(id, bits);
        }
        let g = cleanup_groups(&idx, &detect_projects(&idx), &env(), &|_| false);
        assert_eq!(names(&idx, group(&g, "old-downloads").unwrap()), [r"C:\Users\u\Downloads\old.iso"]);
        assert_eq!(names(&idx, group(&g, "temp-user").unwrap()), [r"C:\Users\u\AppData\Local\Temp\a.tmp"]);
    }

    #[test]
    fn stale_deps_lists_heavy_folders_of_idle_projects() {
        let old = NOW - 100 * DAY;
        let (idx, g) = groups(
            &[
                (r"C:\dev\idle\package.json", 1, old),
                (r"C:\dev\idle\node_modules\a\i.js", 700, old),
                (r"C:\dev\busy\package.json", 1, NOW - 2 * DAY),
                (r"C:\dev\busy\node_modules\a\i.js", 900, old),
            ],
            &[],
        );
        let s = group(&g, "stale-deps").unwrap();
        assert_eq!(names(&idx, s), [r"C:\dev\idle\node_modules"]);
        assert_eq!(s.alloc, 700);
    }

    #[test]
    fn thresholds_boundaries() {
        let h = 3600;
        let (idx, g) = groups(
            &[
                (r"C:\Users\u\Downloads\d89", 1, NOW - 89 * DAY),
                (r"C:\Users\u\Downloads\d91", 1, NOW - 91 * DAY),
                (r"C:\Users\u\AppData\Local\Temp\t23", 1, NOW - 23 * h),
                (r"C:\Users\u\AppData\Local\Temp\t25", 1, NOW - 25 * h),
            ],
            &[],
        );
        assert_eq!(names(&idx, group(&g, "old-downloads").unwrap()), [r"C:\Users\u\Downloads\d91"]);
        assert_eq!(names(&idx, group(&g, "temp-user").unwrap()), [r"C:\Users\u\AppData\Local\Temp\t25"]);
    }

    #[test]
    fn recycle_bin_group_has_no_items() {
        let (_, g) = groups(&[(r"C:\$Recycle.Bin\S-1-5\$R1.bin", 1000, OLD), (r"C:\$Recycle.Bin\S-1-5\$I1.bin", 24, OLD)], &[]);
        let r = group(&g, "recycle-bin").unwrap();
        assert!(r.items.is_empty());
        assert_eq!(r.alloc, 1024);
        assert_eq!(r.action, GroupAction::OpenRecycleBin);
        assert_eq!(r.note.as_deref(), Some("Se vacía desde Windows"));
    }

    #[test]
    fn empty_groups_are_hidden_and_ties_keep_the_fixed_order() {
        let (_, g) = groups(&[(r"C:\other\file.txt", 5, OLD)], &[]);
        assert!(g.is_empty());
        let (_, g) = groups(
            &[
                (r"C:\$Recycle.Bin\S\x", 5, OLD),
                (r"C:\Users\u\Downloads\a", 5, NOW - 200 * DAY),
                (r"C:\Windows\Temp\w", 5, OLD),
                (r"C:\Users\u\AppData\Local\Temp\t", 5, OLD),
            ],
            &[],
        );
        let keys: Vec<&str> = g.iter().map(|x| x.key).collect();
        assert_eq!(keys, ["temp-user", "temp-windows", "old-downloads", "recycle-bin"]);
        // A big Recycle Bin still goes last: it is only opened from here, never emptied.
        let (_, g) = groups(&[(r"C:\$Recycle.Bin\S\x", 900, OLD), (r"C:\Users\u\AppData\Local\Temp\t", 5, OLD)], &[]);
        assert_eq!(g.iter().map(|x| x.key).collect::<Vec<_>>(), ["temp-user", "recycle-bin"]);
    }

    #[test]
    fn items_are_never_protected_paths() {
        use crate::protected::{blocked_reason, ProtectedEnv};
        let penv = ProtectedEnv {
            windows: r"C:\Windows".into(),
            program_files: vec![r"C:\Program Files".into()],
            program_data: r"C:\ProgramData".into(),
            system_drive: "C:".into(),
        };
        let (idx, g) = groups(
            &[
                (r"C:\Windows\Temp\a.log", 5, OLD),
                (r"C:\ProgramData\Microsoft\Windows\WER\ReportArchive\Crash_1\r.wer", 5, OLD),
                (r"C:\Users\u\AppData\Local\CrashDumps\app.dmp", 5, OLD),
                (r"C:\Users\u\AppData\Local\Temp\t", 5, OLD),
                (r"C:\Users\u\.cargo\registry\cache\c", 5, OLD),
                (r"C:\Users\u\AppData\Roaming\Opera Software\Opera Stable\GPUCache\f", 5, OLD),
            ],
            &[],
        );
        let mut n = 0;
        for grp in &g {
            for &i in &grp.items {
                n += 1;
                assert_eq!(blocked_reason(&idx.path(i), &penv), None, "{}", idx.path(i));
            }
        }
        assert!(n >= 6);
    }

    #[test]
    fn running_processes_sees_this_test() {
        assert!(running_processes().iter().any(|p| p.ends_with(".exe")));
    }
}
