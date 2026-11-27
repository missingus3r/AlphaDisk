//! Disk-space tabs: the biggest files («Grandes») and bytes per type («Tipos»).
pub mod apps;
pub mod cleanup;
pub mod folders;
pub mod large;
pub mod projects;
pub mod treemap;
pub mod types;

use crate::index::{EntryId, Index};
use crate::model::EntryRow;
use serde::Serialize;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// What a cached result was computed from: the index's epoch (it changes when the volume's whole index is
/// replaced), its slot count and its change counter (live mutations).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    pub epoch: u64,
    pub len: usize,
    pub change: u64,
}

impl Stamp {
    pub fn of(epoch: u64, idx: &Index) -> Stamp {
        Stamp { epoch, len: idx.len(), change: idx.change_count() }
    }
}

type Slot<T> = Mutex<HashMap<String, (Stamp, Instant, Arc<T>)>>;

/// A result of the same index (epoch) is reused this long even when live changes came in since: C: changes
/// every second, and redoing a whole tab each time (sorting every file, finding every project) is the cost.
pub const MAX_AGE: Duration = Duration::from_secs(5);

/// Per-volume cache of what the tabs derive from an index: valid while the index does not change, and for
/// `MAX_AGE` while only live changes come in. Another epoch (a whole new index) is never served old results.
pub struct TabCache {
    large: Slot<Vec<EntryId>>,
    types: Slot<Vec<types::CatTotal>>,
    projects: Slot<Vec<projects::Project>>,
    cleanup: Slot<Vec<cleanup::CleanupGroup>>,
    max_age: Duration,
}

impl Default for TabCache {
    fn default() -> Self {
        TabCache::with_max_age(MAX_AGE)
    }
}

fn cached<T>(map: &Slot<T>, letter: &str, stamp: Stamp, max_age: Duration, build: impl FnOnce() -> T) -> Arc<T> {
    if let Some((s, at, v)) = map.lock().unwrap_or_else(|e| e.into_inner()).get(letter) {
        // Ids of the same epoch stay valid (they are never reused): a few seconds old is fine.
        if *s == stamp || (s.epoch == stamp.epoch && at.elapsed() < max_age) {
            return v.clone();
        }
    }
    let v = Arc::new(build());
    map.lock().unwrap_or_else(|e| e.into_inner()).insert(letter.to_string(), (stamp, Instant::now(), v.clone()));
    v
}

impl TabCache {
    /// A cache that reuses a result of the same index for `max_age` despite live changes.
    pub fn with_max_age(max_age: Duration) -> Self {
        TabCache { large: Default::default(), types: Default::default(), projects: Default::default(), cleanup: Default::default(), max_age }
    }

    /// Every counted file of the volume, largest first (see `large::sorted_files`).
    pub fn sorted_files(&self, letter: &str, stamp: Stamp, idx: &Index) -> Arc<Vec<EntryId>> {
        cached(&self.large, letter, stamp, self.max_age, || large::sorted_files(idx))
    }

    pub fn types(&self, letter: &str, stamp: Stamp, idx: &Index) -> Arc<Vec<types::CatTotal>> {
        cached(&self.types, letter, stamp, self.max_age, || types::types(idx))
    }

    /// Every project of the volume (see `projects::detect_projects`).
    pub fn projects(&self, letter: &str, stamp: Stamp, idx: &Index) -> Arc<Vec<projects::Project>> {
        cached(&self.projects, letter, stamp, self.max_age, || projects::detect_projects(idx))
    }

    /// The cleanup groups of the volume (see `cleanup::cleanup_groups`). The clock and the running programs
    /// are read when it is computed, so a result is as fresh as the last change of the index.
    pub fn cleanup(&self, letter: &str, stamp: Stamp, idx: &Index) -> Arc<Vec<cleanup::CleanupGroup>> {
        let projects = self.projects(letter, stamp, idx);
        cached(&self.cleanup, letter, stamp, self.max_age, || {
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
            let procs = cleanup::running_processes();
            cleanup::cleanup_groups(idx, &projects, &cleanup::CleanupEnv::from_system(now), &|n| procs.contains(n))
        })
    }
}

/// Reply of the `large` command.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LargePage {
    pub total: u64,
    pub rows: Vec<EntryRow>,
}

/// A step of the path shown above a folder.
#[derive(Clone, Debug, Serialize)]
pub struct Crumb {
    pub id: EntryId,
    pub name: String,
}

/// Totals of a folder's subtree, as the grid and legend take them.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderTotals {
    pub alloc: u64,
    pub size: u64,
    pub files: u64,
    pub by_cat: Vec<u64>,
}

/// Reply of the `folder` command: the rows are the largest `FOLDER_ROWS` children, `total` counts them all.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderPage {
    pub id: EntryId,
    /// The epoch of the index `id` belongs to: send it back with `id` (another epoch shows the root).
    pub epoch: u64,
    pub crumbs: Vec<Crumb>,
    pub totals: FolderTotals,
    pub total: u64,
    pub rows: Vec<EntryRow>,
}

/// A heavy folder of a project, as the window shows it.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HeavyRow {
    pub row: EntryRow,
    pub kind: projects::HeavyKind,
    /// The command that regenerates it («npm install»).
    pub hint: &'static str,
}

/// A project of the `projects` command: its folder (with the subtree's size), what marks it, and its heavy
/// folders from the largest.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectRow {
    pub row: EntryRow,
    pub markers: Vec<String>,
    pub heavy_alloc: u64,
    /// Unix seconds; 0 when the project has no files outside its heavy folders.
    pub last_activity: i64,
    pub heavy: Vec<HeavyRow>,
}

/// A group of the `cleanup` command: what it holds (largest first) and how it looks.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanupRow {
    pub key: &'static str,
    pub title: &'static str,
    pub note: Option<String>,
    pub note_arg: Option<String>,
    pub alloc: u64,
    pub action: cleanup::GroupAction,
    pub items: Vec<EntryRow>,
}

/// Children sent to the window at most (a folder can hold hundreds of thousands).
pub const FOLDER_ROWS: usize = 5000;

/// Blocks of the map at most, whatever the window asks for (it asks for about 4.000).
pub const MAX_MAP_NODES: usize = 20_000;

/// Reply of the `treemap` command: the folder shown (like Carpetas: its path, totals and epoch), its full path to
/// build the paths of its blocks, and the blocks (see `treemap::treemap`).
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MapPage {
    pub id: EntryId,
    /// The epoch of the index `id` belongs to: send it back with `id` (another epoch shows the root).
    pub epoch: u64,
    pub crumbs: Vec<Crumb>,
    pub totals: FolderTotals,
    pub path: String,
    pub nodes: Vec<treemap::MapNode>,
}

impl MapPage {
    pub fn of(view: treemap::MapView, epoch: u64, path: String) -> MapPage {
        let t = &view.totals;
        MapPage {
            id: view.id,
            epoch,
            crumbs: view.crumbs.into_iter().map(|(id, name)| Crumb { id, name }).collect(),
            totals: FolderTotals { alloc: t.alloc, size: t.size, files: t.files, by_cat: t.by_cat.to_vec() },
            path,
            nodes: view.nodes,
        }
    }
}

impl FolderPage {
    /// The page of `view`, from the index of `epoch`, without rows (the engine fills them in).
    pub fn of(view: &folders::FolderView, epoch: u64) -> FolderPage {
        FolderPage {
            id: view.id,
            epoch,
            crumbs: view.crumbs.iter().map(|(id, name)| Crumb { id: *id, name: name.clone() }).collect(),
            totals: FolderTotals { alloc: view.totals.alloc, size: view.totals.size, files: view.totals.files, by_cat: view.totals.by_cat.to_vec() },
            total: view.children.len() as u64,
            rows: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::fake_index;

    #[test]
    fn cache_reuses_until_the_stamp_changes() {
        let idx = fake_index(&[("C:\\a.bin", 5, 0)]);
        let cache = TabCache::default();
        let s = Stamp::of(1, &idx);
        let a = cache.sorted_files("C:", s, &idx);
        assert!(Arc::ptr_eq(&a, &cache.sorted_files("C:", s, &idx)));
        let b = cache.sorted_files("C:", Stamp { epoch: 2, ..s }, &idx);
        assert!(!Arc::ptr_eq(&a, &b));
    }

    #[test]
    fn live_changes_reuse_a_result_for_a_few_seconds_a_new_index_never() {
        let idx = fake_index(&[("C:\\a.bin", 5, 0)]);
        let s = Stamp::of(1, &idx);
        let busy = Stamp { change: s.change + 7, len: s.len + 3, ..s };
        // A disk that changes all the time does not redo the whole tab on every change.
        let cache = TabCache::with_max_age(std::time::Duration::from_secs(60));
        let a = cache.sorted_files("C:", s, &idx);
        assert!(Arc::ptr_eq(&a, &cache.sorted_files("C:", busy, &idx)));
        assert!(!Arc::ptr_eq(&a, &cache.sorted_files("C:", Stamp { epoch: 2, ..s }, &idx)), "another index: its ids are other files");
        // Once the result is old enough, a change counts again.
        let cache = TabCache::with_max_age(std::time::Duration::ZERO);
        let a = cache.sorted_files("C:", s, &idx);
        assert!(Arc::ptr_eq(&a, &cache.sorted_files("C:", s, &idx)), "nothing changed");
        assert!(!Arc::ptr_eq(&a, &cache.sorted_files("C:", busy, &idx)));
    }
}
