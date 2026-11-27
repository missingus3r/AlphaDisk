//! «Proyectos»: code projects found in an index, and how much their dependencies and builds weigh.
//!
//! Pure over the `Index` (no disk access). One parallel pass over every entry picks out the marker files
//! and the candidate heavy folders by name; the rest only touches those few hits.
use crate::index::{EntryId, Index, ROOT};
use crate::query::Query;
use rayon::prelude::*;
use serde::Serialize;
use std::collections::{HashMap, HashSet};

/// Folders that are dependencies or build output, and can be regenerated.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum HeavyKind {
    NodeModules,
    Target,
    Venv,
    PyCache,
    Next,
    Nuxt,
    Gradle,
    Turbo,
    ParcelCache,
    PytestCache,
    Dist,
    Build,
}

/// A heavy folder of a project.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeavyDir {
    pub id: EntryId,
    pub kind: HeavyKind,
    pub alloc: u64,
}

/// A folder with a project marker. `alloc` is its whole subtree (nested projects included).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Project {
    pub id: EntryId,
    pub markers: Vec<String>,
    pub alloc: u64,
    /// Largest first.
    pub heavy: Vec<HeavyDir>,
    pub heavy_alloc: u64,
    /// Newest `mtime` of the files, not counting heavy folders or `.git`; 0 when there is none.
    pub last_activity: i64,
}

/// The command that brings a heavy folder back.
pub fn regenerate_hint(kind: HeavyKind) -> &'static str {
    match kind {
        HeavyKind::NodeModules => "npm install",
        HeavyKind::Target => "cargo build",
        HeavyKind::Venv => "pip install -r requirements.txt",
        HeavyKind::PyCache => "python",
        HeavyKind::Next | HeavyKind::Nuxt | HeavyKind::ParcelCache | HeavyKind::Dist | HeavyKind::Build => "npm run build",
        HeavyKind::Gradle => "gradle build",
        HeavyKind::Turbo => "turbo run build",
        HeavyKind::PytestCache => "pytest",
    }
}

/// What a name means to the scan.
enum Hit {
    /// A project marker file (display name).
    Marker(&'static str),
    /// A `.git` folder (a project only when it holds `HEAD`).
    GitDir,
    /// A file called `HEAD`, to tell valid `.git` folders.
    Head,
    /// `pyvenv.cfg`, what makes a `venv` a virtual environment.
    PyvenvCfg,
    /// A folder with a heavy name (some also need a neighbour, checked later).
    Heavy(HeavyKind),
}

/// `name` is lowercase.
fn classify(name: &str, is_dir: bool) -> Option<Hit> {
    // Every name we look for is between 2 and 16 bytes long (plus `*.sln` / `*.csproj` endings).
    if name.len() < 2 {
        return None;
    }
    if is_dir {
        return Some(Hit::Heavy(match name {
            ".git" => return Some(Hit::GitDir),
            "node_modules" => HeavyKind::NodeModules,
            "target" => HeavyKind::Target,
            ".venv" | "venv" => HeavyKind::Venv,
            "__pycache__" => HeavyKind::PyCache,
            ".next" => HeavyKind::Next,
            ".nuxt" => HeavyKind::Nuxt,
            ".gradle" => HeavyKind::Gradle,
            ".turbo" => HeavyKind::Turbo,
            ".parcel-cache" => HeavyKind::ParcelCache,
            ".pytest_cache" => HeavyKind::PytestCache,
            "dist" => HeavyKind::Dist,
            "build" => HeavyKind::Build,
            _ => return None,
        }));
    }
    Some(match name {
        "package.json" => Hit::Marker("package.json"),
        "cargo.toml" => Hit::Marker("Cargo.toml"),
        "pyproject.toml" => Hit::Marker("pyproject.toml"),
        "requirements.txt" => Hit::Marker("requirements.txt"),
        "go.mod" => Hit::Marker("go.mod"),
        "pom.xml" => Hit::Marker("pom.xml"),
        "build.gradle" => Hit::Marker("build.gradle"),
        "pyvenv.cfg" => Hit::PyvenvCfg,
        "head" => Hit::Head,
        _ if name.ends_with(".sln") => Hit::Marker("*.sln"),
        _ if name.ends_with(".csproj") => Hit::Marker("*.csproj"),
        _ => return None,
    })
}

/// Where no project is looked for: `AppData` anywhere, and `Windows` and `Program Files*` at the top of a
/// drive (installed tools ship `package.json` files there and would flood the list).
fn is_zone(idx: &Index, id: EntryId) -> bool {
    if idx.case_sensitive() {
        unix_zone(idx, id)
    } else {
        windows_zone(idx, id)
    }
}

fn windows_zone(idx: &Index, id: EntryId) -> bool {
    idx.lower_eq(id, "appdata") || (idx.parent(id) == ROOT && (idx.lower_eq(id, "windows") || idx.lower_starts_with(id, "program files")))
}

/// Unix volumes: the hidden app folders of a home (`.cache`, `.local`, `.config`, `.var`, `.npm`, `.cargo`, `.rustup`,
/// `snap`… anywhere: tools keep their own `package.json` and `Cargo.toml` there), and the system and program
/// folders at the top of the volume.
fn unix_zone(idx: &Index, id: EntryId) -> bool {
    let n = idx.name(id);
    let home_tools = [".cache", ".local", ".config", ".var", ".npm", ".nvm", ".cargo", ".rustup", ".m2", ".gradle", ".vscode", ".vscode-server", ".mozilla", ".pyenv", ".bun", ".deno"];
    if home_tools.contains(&n) || (n == "snap" && idx.parent(id) != ROOT) {
        return true;
    }
    idx.parent(id) == ROOT && matches!(n, "usr" | "bin" | "sbin" | "lib" | "lib32" | "lib64" | "boot" | "etc" | "var" | "proc" | "sys" | "dev" | "run" | "opt" | "snap" | "root" | "srv")
}

/// True when `start` or a folder above it is a heavy folder, a `.git` or a zone: nothing in there can be a
/// project.
fn is_shut(idx: &Index, heavy: &HashSet<EntryId>, start: EntryId) -> bool {
    let mut cur = start;
    for _ in 0..4096 {
        if cur == ROOT {
            return false;
        }
        if heavy.contains(&cur) || idx.lower_eq(cur, ".git") || is_zone(idx, cur) {
            return true;
        }
        cur = idx.parent(cur);
    }
    true
}

const UNKNOWN: u32 = u32::MAX;
const NO_OWNER: u32 = u32::MAX - 1;
const SHUT: u32 = u32::MAX - 2;

/// Which project a folder belongs to (its index in the project list), `NO_OWNER` outside any, `SHUT` inside a
/// heavy folder or a `.git`. Memoized: every folder is resolved once.
fn owner_of(idx: &Index, owner: &mut [u32], by_dir: &HashMap<EntryId, u32>, heavy: &HashSet<EntryId>, dir: EntryId) -> u32 {
    let mut stack: Vec<EntryId> = Vec::new();
    let mut cur = dir;
    let val = loop {
        let o = owner[cur as usize];
        if o != UNKNOWN {
            break o;
        }
        if cur != ROOT && (heavy.contains(&cur) || idx.lower_eq(cur, ".git")) {
            owner[cur as usize] = SHUT;
            break SHUT;
        }
        if let Some(&p) = by_dir.get(&cur) {
            owner[cur as usize] = p;
            break p;
        }
        if cur == ROOT {
            owner[cur as usize] = NO_OWNER;
            break NO_OWNER;
        }
        stack.push(cur);
        cur = idx.parent(cur);
    };
    for d in stack {
        owner[d as usize] = val;
    }
    val
}

/// Every project of the index, largest total first.
pub fn detect_projects(idx: &Index) -> Vec<Project> {
    let hits: Vec<(EntryId, Hit)> = (1..idx.len() as u32)
        .into_par_iter()
        .filter(|&id| idx.is_live(id))
        .map_init(String::new, |buf, id| classify(idx.lower_into(id, buf), idx.is_dir(id)).map(|h| (id, h)))
        .flatten()
        .collect();

    // Marker files by the folder that holds them, and the neighbours the conditional folders need.
    let mut markers: HashMap<EntryId, Vec<&'static str>> = HashMap::new();
    let mut heads: HashSet<EntryId> = HashSet::new();
    let mut cfgs: HashSet<EntryId> = HashSet::new();
    let mut git_dirs: Vec<EntryId> = Vec::new();
    let mut cands: Vec<(EntryId, HeavyKind)> = Vec::new();
    for (id, hit) in hits {
        match hit {
            Hit::Marker(m) => markers.entry(idx.parent(id)).or_default().push(m),
            Hit::Head => {
                heads.insert(idx.parent(id));
            }
            Hit::PyvenvCfg => {
                cfgs.insert(idx.parent(id));
            }
            Hit::GitDir => git_dirs.push(id),
            Hit::Heavy(k) => cands.push((id, k)),
        }
    }
    let beside = |id: EntryId, m: &str| markers.get(&idx.parent(id)).is_some_and(|v| v.contains(&m));
    let heavy: HashMap<EntryId, HeavyKind> = cands
        .into_iter()
        .filter(|&(id, k)| match k {
            HeavyKind::Target => beside(id, "Cargo.toml"),
            HeavyKind::Venv => cfgs.contains(&id),
            HeavyKind::Dist | HeavyKind::Build => beside(id, "package.json"),
            _ => true,
        })
        .collect();
    let heavy_ids: HashSet<EntryId> = heavy.keys().copied().collect();

    // A valid `.git` marks its parent.
    for g in git_dirs {
        if heads.contains(&g) {
            markers.entry(idx.parent(g)).or_default().push(".git");
        }
    }

    // Folders with a marker that are not inside a heavy folder, a `.git` or a zone.
    let mut dirs: Vec<EntryId> = markers.keys().copied().filter(|&d| d != ROOT && !is_shut(idx, &heavy_ids, d)).collect();
    dirs.sort_unstable();
    let by_dir: HashMap<EntryId, u32> = dirs.iter().enumerate().map(|(i, &d)| (d, i as u32)).collect();
    let mut projects: Vec<Project> = dirs
        .iter()
        .map(|&d| {
            let mut ms: Vec<String> = Vec::new();
            for m in &markers[&d] {
                if !ms.iter().any(|x| x == m) {
                    ms.push((*m).to_string());
                }
            }
            // `.git` first, then by name: the order of the scan means nothing.
            ms.sort_by(|a, b| (a != ".git", a).cmp(&(b != ".git", b)));
            Project { id: d, markers: ms, alloc: idx.subtree(d).alloc, heavy: Vec::new(), heavy_alloc: 0, last_activity: 0 }
        })
        .collect();
    if projects.is_empty() {
        return projects;
    }

    // Each outermost heavy folder goes to the nearest project above it.
    for (&h, &kind) in &heavy {
        let mut cur = idx.parent(h);
        for _ in 0..4096 {
            if cur == ROOT || heavy_ids.contains(&cur) || idx.lower_eq(cur, ".git") || is_zone(idx, cur) {
                break;
            }
            if let Some(&p) = by_dir.get(&cur) {
                projects[p as usize].heavy.push(HeavyDir { id: h, kind, alloc: idx.subtree(h).alloc });
                break;
            }
            cur = idx.parent(cur);
        }
    }

    // Newest file of each project: a file counts for the nearest project above it, and a project's own
    // newest also counts for the projects around it.
    let is_project = |o: u32| o < SHUT;
    let mut owner = vec![UNKNOWN; idx.len()];
    let mut own = vec![0i64; projects.len()];
    for id in 1..idx.len() as u32 {
        if !idx.is_live(id) || idx.is_dir(id) {
            continue;
        }
        let parent = idx.parent(id);
        let o = match owner[parent as usize] {
            UNKNOWN => owner_of(idx, &mut owner, &by_dir, &heavy_ids, parent),
            o => o,
        };
        if is_project(o) {
            let m = idx.mtime(id);
            if m > own[o as usize] {
                own[o as usize] = m;
            }
        }
    }
    let mut last = own.clone();
    for (p, proj) in projects.iter().enumerate() {
        let mut q = owner_of(idx, &mut owner, &by_dir, &heavy_ids, idx.parent(proj.id));
        while is_project(q) {
            last[q as usize] = last[q as usize].max(own[p]);
            q = owner_of(idx, &mut owner, &by_dir, &heavy_ids, idx.parent(projects[q as usize].id));
        }
    }

    for (p, proj) in projects.iter_mut().enumerate() {
        proj.heavy.sort_by(|a, b| b.alloc.cmp(&a.alloc).then(a.id.cmp(&b.id)));
        proj.heavy_alloc = proj.heavy.iter().map(|h| h.alloc).sum();
        proj.last_activity = last[p];
    }
    // Largest total first: the list shows the total on the right, so it must go down (ties: more dependencies first).
    projects.sort_by(|a, b| b.alloc.cmp(&a.alloc).then(b.heavy_alloc.cmp(&a.heavy_alloc)).then(a.id.cmp(&b.id)));
    projects
}

/// The projects whose folder matches `filter` (all of them for a query with nothing in it).
pub fn filter_projects<'a>(idx: &Index, projects: &'a [Project], filter: &Query) -> Vec<&'a Project> {
    if filter.is_empty() && !filter.has_excludes() {
        return projects.iter().collect();
    }
    let resolved = filter.resolve(idx);
    let mut buf = String::new();
    projects.iter().filter(|p| filter.matches_with(idx, p.id, &resolved, &mut buf)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::query::{parse, Clock};
    use crate::testutil::fake_index;

    fn find(idx: &Index, ps: &[Project], path: &str) -> Option<Project> {
        let id = idx.find_path(path)?;
        ps.iter().find(|p| p.id == id).cloned()
    }

    fn heavy_names(idx: &Index, p: &Project) -> Vec<String> {
        p.heavy.iter().map(|h| idx.name(h.id).to_string()).collect()
    }

    #[test]
    fn nested_projects_innermost_wins() {
        let idx = fake_index(&[
            ("C:\\Desktop\\.git\\config", 1, 1),
            ("C:\\Desktop\\AlphaTerm\\.git\\HEAD", 1, 1),
            ("C:\\Desktop\\AlphaTerm\\package.json", 10, 1),
            ("C:\\Desktop\\AlphaTerm\\node_modules\\x\\package.json", 500, 1),
            ("C:\\Desktop\\AlphaTerm\\src-tauri\\Cargo.toml", 10, 1),
            ("C:\\Desktop\\AlphaTerm\\src-tauri\\target\\a.bin", 700, 1),
        ]);
        let ps = detect_projects(&idx);
        let names: Vec<String> = ps.iter().map(|p| idx.path(p.id)).collect();
        assert_eq!(names, ["C:\\Desktop\\AlphaTerm", "C:\\Desktop\\AlphaTerm\\src-tauri"], "largest total first (the outer one holds the inner); nothing else");
        let term = find(&idx, &ps, "C:\\Desktop\\AlphaTerm").unwrap();
        assert_eq!(heavy_names(&idx, &term), ["node_modules"]);
        assert_eq!(term.heavy[0].kind, HeavyKind::NodeModules);
        assert_eq!((term.heavy_alloc, term.markers.clone()), (500, vec![".git".to_string(), "package.json".to_string()]));
        // The outer project's total includes the inner one.
        assert_eq!(term.alloc, 1 + 10 + 500 + 10 + 700);
        let tauri = find(&idx, &ps, "C:\\Desktop\\AlphaTerm\\src-tauri").unwrap();
        assert_eq!(heavy_names(&idx, &tauri), ["target"]);
        assert_eq!(tauri.heavy_alloc, 700);
        assert!(find(&idx, &ps, "C:\\Desktop").is_none(), ".git without HEAD is not a project");
    }

    #[test]
    fn projects_come_largest_total_first() {
        // The list shows each project's total on the right: it must go down, whatever its dependencies weigh.
        let idx = fake_index(&[
            ("C:\\p\\deps\\package.json", 10, 1),
            ("C:\\p\\deps\\node_modules\\a\\i.js", 500, 1),
            ("C:\\p\\big\\package.json", 10, 1),
            ("C:\\p\\big\\node_modules\\a\\i.js", 100, 1),
            ("C:\\p\\big\\media\\video.mp4", 2000, 1),
            ("C:\\p\\none\\Cargo.toml", 10, 1),
            ("C:\\p\\none\\assets\\big.bin", 900, 1),
        ]);
        let ps = detect_projects(&idx);
        let names: Vec<String> = ps.iter().map(|p| idx.path(p.id)).collect();
        assert_eq!(names, ["C:\\p\\big", "C:\\p\\none", "C:\\p\\deps"]);
        assert!(ps.windows(2).all(|w| w[0].alloc >= w[1].alloc));
    }

    #[test]
    fn markers_are_case_insensitive_and_by_extension() {
        let idx = fake_index(&[
            ("C:\\a\\CARGO.TOML", 1, 1),
            ("C:\\b\\App.SLN", 1, 1),
            ("C:\\c\\x\\Lib.csproj", 1, 1),
            ("C:\\d\\go.mod", 1, 1),
            ("C:\\e\\readme.md", 1, 1),
        ]);
        let ps = detect_projects(&idx);
        let mut got: Vec<(String, Vec<String>)> = ps.iter().map(|p| (idx.path(p.id), p.markers.clone())).collect();
        got.sort();
        let s = |a: &str, m: &str| (a.to_string(), vec![m.to_string()]);
        assert_eq!(got, [s("C:\\a", "Cargo.toml"), s("C:\\b", "*.sln"), s("C:\\c\\x", "*.csproj"), s("C:\\d", "go.mod")]);
    }

    #[test]
    fn last_activity_ignores_heavy_and_git() {
        let idx = fake_index(&[
            ("C:\\p\\package.json", 1, 100),
            ("C:\\p\\src\\main.ts", 1, 300),
            ("C:\\p\\node_modules\\x\\i.js", 1, 9_000),
            ("C:\\p\\.git\\HEAD", 1, 8_000),
            ("C:\\p\\.git\\index", 1, 8_500),
            ("C:\\q\\package.json", 1, 50),
            ("C:\\q\\inner\\Cargo.toml", 1, 777),
        ]);
        let ps = detect_projects(&idx);
        assert_eq!(find(&idx, &ps, "C:\\p").unwrap().last_activity, 300);
        // A nested project's files count for the project around it too.
        assert_eq!(find(&idx, &ps, "C:\\q").unwrap().last_activity, 777);
        assert_eq!(find(&idx, &ps, "C:\\q\\inner").unwrap().last_activity, 777);
    }

    #[test]
    fn target_requires_cargo_toml() {
        let idx = fake_index(&[
            ("C:\\rust\\Cargo.toml", 1, 1),
            ("C:\\rust\\target\\a.bin", 100, 1),
            ("C:\\js\\package.json", 1, 1),
            ("C:\\js\\target\\b.bin", 200, 1),
        ]);
        let ps = detect_projects(&idx);
        assert_eq!(find(&idx, &ps, "C:\\rust").unwrap().heavy_alloc, 100);
        assert_eq!(find(&idx, &ps, "C:\\js").unwrap().heavy_alloc, 0);
    }

    #[test]
    fn venv_requires_pyvenv_cfg() {
        let idx = fake_index(&[
            ("C:\\py\\pyproject.toml", 1, 1),
            ("C:\\py\\.venv\\pyvenv.cfg", 1, 1),
            ("C:\\py\\.venv\\lib\\x.py", 100, 1),
            ("C:\\py\\venv\\notes.txt", 300, 1),
        ]);
        let ps = detect_projects(&idx);
        let p = find(&idx, &ps, "C:\\py").unwrap();
        assert_eq!(heavy_names(&idx, &p), [".venv"]);
        assert_eq!(p.heavy[0].alloc, 101);
    }

    #[test]
    fn dist_requires_package_json() {
        let idx = fake_index(&[
            ("C:\\web\\package.json", 1, 1),
            ("C:\\web\\dist\\a.js", 100, 1),
            ("C:\\web\\build\\b.js", 50, 1),
            ("C:\\jvm\\pom.xml", 1, 1),
            ("C:\\jvm\\build\\c.class", 999, 1),
        ]);
        let ps = detect_projects(&idx);
        let web = find(&idx, &ps, "C:\\web").unwrap();
        assert_eq!(heavy_names(&idx, &web), ["dist", "build"]);
        assert_eq!(find(&idx, &ps, "C:\\jvm").unwrap().heavy_alloc, 0);
    }

    #[test]
    fn heavy_folder_goes_to_the_nearest_project_above() {
        let idx = fake_index(&[
            ("C:\\mono\\package.json", 1, 1),
            ("C:\\mono\\apps\\web\\node_modules\\a\\i.js", 40, 1),
            ("C:\\mono\\apps\\web\\node_modules\\a\\node_modules\\b\\i.js", 60, 1),
            ("C:\\mono\\apps\\web\\src\\x.ts", 1, 1),
        ]);
        let ps = detect_projects(&idx);
        let mono = find(&idx, &ps, "C:\\mono").unwrap();
        // Counted once: the inner node_modules is part of the outer one.
        assert_eq!(mono.heavy.len(), 1);
        assert_eq!(mono.heavy_alloc, 100);
    }

    #[test]
    fn no_projects_inside_zones_or_dependencies() {
        let idx = fake_index(&[
            ("C:\\Users\\b\\AppData\\Local\\Tool\\package.json", 1, 1),
            ("C:\\Program Files\\Tool\\package.json", 1, 1),
            ("C:\\Program Files (x86)\\Tool\\resources\\package.json", 1, 1),
            ("C:\\Windows\\System32\\Foo\\package.json", 1, 1),
            ("C:\\Users\\b\\AppData\\Local\\X\\node_modules\\y\\i.js", 5, 1),
            ("C:\\dev\\Windows\\package.json", 1, 1),
            ("C:\\dev\\app\\node_modules\\pkg\\Cargo.toml", 1, 1),
        ]);
        let ps = detect_projects(&idx);
        let names: Vec<String> = ps.iter().map(|p| idx.path(p.id)).collect();
        assert_eq!(names, ["C:\\dev\\Windows"], "only a folder called Windows below the top is fine");
    }

    #[test]
    fn heavy_inside_a_zone_belongs_to_no_project() {
        let idx = fake_index(&[("C:\\Users\\b\\package.json", 1, 1), ("C:\\Users\\b\\AppData\\Roaming\\z\\node_modules\\q\\i.js", 80, 1)]);
        let ps = detect_projects(&idx);
        assert_eq!(ps.len(), 1);
        assert_eq!(ps[0].heavy_alloc, 0);
    }

    #[test]
    fn deleted_entries_do_not_count() {
        let mut idx = fake_index(&[("C:\\p\\package.json", 1, 1), ("C:\\p\\node_modules\\a.js", 10, 1), ("C:\\p\\new.ts", 1, 500)]);
        let nm = idx.find_path("C:\\p\\node_modules").unwrap();
        idx.remove(nm);
        let f = idx.find_path("C:\\p\\new.ts").unwrap();
        idx.remove(f);
        let ps = detect_projects(&idx);
        let p = find(&idx, &ps, "C:\\p").unwrap();
        assert_eq!((p.heavy_alloc, p.last_activity), (0, 1));
    }

    #[test]
    fn hints_and_filter() {
        assert_eq!(regenerate_hint(HeavyKind::NodeModules), "npm install");
        assert_eq!(regenerate_hint(HeavyKind::Target), "cargo build");
        let idx = fake_index(&[("C:\\a\\alpha\\package.json", 1, 1), ("C:\\a\\beta\\Cargo.toml", 1, 1)]);
        let ps = detect_projects(&idx);
        let q = |s: &str| parse(s, &Clock { now: 1_795_629_600, utc_offset_secs: 0 });
        assert_eq!(filter_projects(&idx, &ps, &q("")).len(), 2);
        let f = filter_projects(&idx, &ps, &q("beta"));
        assert_eq!(f.len(), 1);
        assert_eq!(idx.name(f[0].id), "beta");
        assert_eq!(filter_projects(&idx, &ps, &q("-beta")).len(), 1);
    }

    /// Real index: `ALPHADISK_SNAPSHOT=<index\xxxx.bin> cargo test --release --lib detect_on_saved_index -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn detect_on_saved_index() {
        let path = std::env::var("ALPHADISK_SNAPSHOT").expect("ALPHADISK_SNAPSHOT");
        let (_, idx) = crate::index::snapshot::load(std::path::Path::new(&path)).unwrap();
        for round in 1..=4 {
            let t = std::time::Instant::now();
            let ps = detect_projects(&idx);
            println!("round {round}: {} projects over {} entries in {} ms", ps.len(), idx.len(), t.elapsed().as_millis());
        }
    }
}
