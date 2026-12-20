//! Tauri commands over the engine, and the `Sink` that turns engine events into window events.
use crate::elevation::{self, Relaunch};
use crate::engine::{system_clock, Engine, Sink};
use crate::query::parse;
use crate::index::EntryId;
use crate::tabs::{apps, folders, large, treemap, CleanupRow, large::page_of, projects, types::CatTotal, FolderPage, HeavyRow, LargePage, MapPage, ProjectRow, Stamp, TabCache, FOLDER_ROWS, MAX_MAP_NODES};
use crate::model::{AppStatus, EntryRow, SearchPage, SortKey, VolumeInfo, VolumeStatus};
use crate::protected::{blocked_reason, ProtectedEnv};
use crate::shell::{self, RecycleReport};
use std::sync::Arc;
#[cfg(windows)]
use tauri::Manager;
use tauri::{AppHandle, Emitter, State};

/// Emits `index-progress` (a `VolumeStatus`) and `index-changed` (`{ letter }`, or `{ letter, reset: true }`).
pub struct AppSink(pub AppHandle);

/// Payload of `index-changed`: `reset` when the volume's whole index was replaced (its old ids are gone).
pub fn changed_payload(letter: &str, reset: bool) -> serde_json::Value {
    if reset {
        serde_json::json!({ "letter": letter, "reset": true })
    } else {
        serde_json::json!({ "letter": letter })
    }
}

impl Sink for AppSink {
    fn progress(&self, s: &VolumeStatus) {
        let _ = self.0.emit("index-progress", s);
    }
    fn changed(&self, letter: &str) {
        let _ = self.0.emit("index-changed", changed_payload(letter, false));
    }
    fn reset(&self, letter: &str) {
        let _ = self.0.emit("index-changed", changed_payload(letter, true));
    }
}

/// Runs engine work off the main thread (searches and volume queries can take a while).
async fn blocking<T: Send + 'static>(engine: &State<'_, Arc<Engine>>, f: impl FnOnce(Arc<Engine>) -> T + Send + 'static) -> Result<T, String> {
    let e = engine.inner().clone();
    tauri::async_runtime::spawn_blocking(move || f(e)).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn volumes(engine: State<'_, Arc<Engine>>) -> Result<Vec<VolumeInfo>, String> {
    blocking(&engine, |e| e.volumes()).await
}

#[tauri::command]
pub async fn set_volumes(engine: State<'_, Arc<Engine>>, letters: Vec<String>) -> Result<(), String> {
    blocking(&engine, move |e| e.set_volumes(letters)).await
}

#[tauri::command]
pub async fn status(engine: State<'_, Arc<Engine>>) -> Result<AppStatus, String> {
    blocking(&engine, |e| e.status()).await
}

/// The window has something marked in any tab (`any`) or nothing: an index is never compacted while it does.
#[tauri::command]
pub fn set_marked(engine: State<'_, Arc<Engine>>, any: bool) {
    engine.set_marked(any);
}

/// «Abrir como admin»: starts an elevated copy (Windows asks first) that replaces this instance, which then
/// closes. `false` when the user said no: nothing changes.
#[tauri::command]
pub async fn elevate(app: AppHandle) -> Result<bool, String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let relaunch = elevation::relaunch_args(&args, std::env::var(elevation::BENCH_ENV).ok());
    // Blocks while the prompt is up, so not on the window's thread.
    let r = tauri::async_runtime::spawn_blocking(move || elevation::relaunch_elevated(&relaunch)).await.map_err(|e| e.to_string())?;
    match r {
        Relaunch::Started => {
            app.exit(0);
            Ok(true)
        }
        Relaunch::Cancelled => Ok(false),
        Relaunch::Failed(e) => Err(e),
    }
}

#[tauri::command]
pub async fn search(engine: State<'_, Arc<Engine>>, q: String, sort: SortKey) -> Result<SearchPage, String> {
    blocking(&engine, move |e| e.search(&q, sort)).await
}

#[tauri::command]
pub async fn page(engine: State<'_, Arc<Engine>>, gen: u64, offset: usize, limit: usize) -> Result<Vec<EntryRow>, String> {
    blocking(&engine, move |e| e.page(gen, offset, limit)).await
}

/// «Grandes»: the files of `letter` matching `filter`, largest first. Empty when the volume is not indexed.
#[tauri::command]
pub async fn large(
    engine: State<'_, Arc<Engine>>,
    cache: State<'_, Arc<TabCache>>,
    letter: String,
    filter: String,
    offset: usize,
    limit: usize,
) -> Result<LargePage, String> {
    let cache = cache.inner().clone();
    blocking(&engine, move |e| large_page(&e, &cache, &letter, &filter, offset, limit)).await
}

/// The `large` reply: ids and rows come from the same read of the index.
pub(crate) fn large_page(e: &Engine, cache: &TabCache, letter: &str, filter: &str, offset: usize, limit: usize) -> LargePage {
    let query = parse(filter, &system_clock());
    e.with_index_rows(letter, |idx, epoch, rows| {
        let sorted = cache.sorted_files(letter, Stamp::of(epoch, idx), idx);
        let (total, ids) = page_of(idx, &sorted, &query, offset, limit);
        LargePage { total, rows: rows(&ids) }
    })
    .unwrap_or(LargePage { total: 0, rows: Vec::new() })
}

/// Buscar with the box empty: the `limit` largest files of `letter` (at most 1.000), without sorting every file (see
/// `large::top_files`). Empty when the volume is not indexed.
#[tauri::command]
pub async fn top_files(engine: State<'_, Arc<Engine>>, letter: String, limit: usize) -> Result<Vec<EntryRow>, String> {
    blocking(&engine, move |e| top_rows(&e, &letter, limit)).await
}

pub(crate) fn top_rows(e: &Engine, letter: &str, limit: usize) -> Vec<EntryRow> {
    e.with_index_rows(letter, |idx, _, rows| rows(&large::top_files(idx, limit.min(1000)))).unwrap_or_default()
}

/// «Carpetas»: folder `id` of `letter` with its children that match `filter`, largest first. `id` counts only
/// with the `epoch` of the index it came from (`FolderPage::epoch`); otherwise, or when it is no longer a
/// folder, the root is shown. `None` when the volume is not indexed.
#[tauri::command]
pub async fn folder(engine: State<'_, Arc<Engine>>, letter: String, id: Option<EntryId>, epoch: Option<u64>, filter: String) -> Result<Option<FolderPage>, String> {
    blocking(&engine, move |e| folder_page(&e, &letter, id, epoch, &filter)).await
}

pub(crate) fn folder_page(e: &Engine, letter: &str, id: Option<EntryId>, epoch: Option<u64>, filter: &str) -> Option<FolderPage> {
    let query = parse(filter, &system_clock());
    e.with_index_rows(letter, |idx, now, rows| {
        // An id of a replaced index is another entry of this one.
        let id = id.filter(|_| epoch == Some(now));
        let view = folders::folder(idx, id, &query);
        let mut page = FolderPage::of(&view, now);
        page.rows = rows(&view.children[..view.children.len().min(FOLDER_ROWS)]);
        page
    })
}

/// «Mapa»: the blocks under folder `id` of `letter` (at most `max_nodes`, see `treemap::treemap`). Like Carpetas,
/// `id` counts only with the `epoch` it came with; otherwise the root is shown. `None` when the volume is not indexed.
#[tauri::command]
pub async fn treemap(engine: State<'_, Arc<Engine>>, letter: String, id: Option<EntryId>, epoch: Option<u64>, max_nodes: usize) -> Result<Option<MapPage>, String> {
    blocking(&engine, move |e| map_page(&e, &letter, id, epoch, max_nodes)).await
}

pub(crate) fn map_page(e: &Engine, letter: &str, id: Option<EntryId>, epoch: Option<u64>, max_nodes: usize) -> Option<MapPage> {
    e.with_index_rows(letter, |idx, now, _| {
        // An id of a replaced index is another entry of this one.
        let id = id.filter(|_| epoch == Some(now));
        let view = treemap::treemap(idx, id, max_nodes.clamp(1, MAX_MAP_NODES));
        let path = idx.path(view.id);
        MapPage::of(view, now, path)
    })
}

/// «Tipos»: bytes per category and extension of `letter`.
#[tauri::command]
pub async fn types(engine: State<'_, Arc<Engine>>, cache: State<'_, Arc<TabCache>>, letter: String) -> Result<Vec<CatTotal>, String> {
    let cache = cache.inner().clone();
    blocking(&engine, move |e| {
        e.with_index_epoch(&letter, |idx, epoch| cache.types(&letter, Stamp::of(epoch, idx), idx).as_ref().clone()).unwrap_or_default()
    })
    .await
}

/// «Proyectos»: the code projects of `letter` whose folder matches `filter`, the largest first.
/// Empty when the volume is not indexed.
#[tauri::command]
pub async fn projects(engine: State<'_, Arc<Engine>>, cache: State<'_, Arc<TabCache>>, letter: String, filter: String) -> Result<Vec<ProjectRow>, String> {
    let cache = cache.inner().clone();
    blocking(&engine, move |e| project_rows(&e, &cache, &letter, &filter)).await
}

pub(crate) fn project_rows(e: &Engine, cache: &TabCache, letter: &str, filter: &str) -> Vec<ProjectRow> {
    let query = parse(filter, &system_clock());
    let started = std::time::Instant::now();
    let found = e.with_index_rows(letter, |idx, epoch, rows| {
        let all = cache.projects(letter, Stamp::of(epoch, idx), idx);
        let shown = projects::filter_projects(idx, &all, &query);
        let ids: Vec<EntryId> = shown.iter().flat_map(|p| std::iter::once(p.id).chain(p.heavy.iter().map(|h| h.id))).collect();
        let by_id: std::collections::HashMap<EntryId, EntryRow> = rows(&ids).into_iter().map(|r| (r.id, r)).collect();
        let out: Vec<ProjectRow> = shown
            .iter()
            .filter_map(|p| {
                let row = by_id.get(&p.id)?.clone();
                let heavy = p
                    .heavy
                    .iter()
                    .filter_map(|h| Some(HeavyRow { row: by_id.get(&h.id)?.clone(), kind: h.kind, hint: projects::regenerate_hint(h.kind) }))
                    .collect();
                Some(ProjectRow { row, markers: p.markers.clone(), heavy_alloc: p.heavy_alloc, last_activity: p.last_activity, heavy })
            })
            .collect();
        (out, idx.len() as u64)
    });
    let Some((out, len)) = found else { return Vec::new() };
    e.bench_event(&format!("projects {letter} - {} projects", out.len()), started.elapsed().as_millis() as u64, len);
    out
}

/// «Limpieza»: the groups of things that can go to the Recycle Bin, from the index of `letter` (none when it
/// is not indexed), narrowed by `filter` (the top box). Nothing is chosen for the user.
#[tauri::command]
pub async fn cleanup(engine: State<'_, Arc<Engine>>, cache: State<'_, Arc<TabCache>>, letter: String, filter: String) -> Result<Vec<CleanupRow>, String> {
    let cache = cache.inner().clone();
    blocking(&engine, move |e| cleanup_rows(&e, &cache, &letter, &filter)).await
}

pub(crate) fn cleanup_rows(e: &Engine, cache: &TabCache, letter: &str, filter: &str) -> Vec<CleanupRow> {
    let query = parse(filter, &system_clock());
    let started = std::time::Instant::now();
    let found = e.with_index_rows(letter, |idx, epoch, rows| {
        let all = cache.cleanup(letter, Stamp::of(epoch, idx), idx);
        let groups = crate::tabs::cleanup::filter_groups(idx, &all, &query);
        let out: Vec<CleanupRow> = groups
            .iter()
            .map(|g| {
                // A folder's age is its newest file's (the same one the groups filter by), not the folder's own
                // date; worked out with the groups, not on every call.
                let items = g
                    .items
                    .iter()
                    .zip(&g.ages)
                    .filter_map(|(&id, &age)| {
                        let mut r = rows(&[id]).pop()?;
                        if r.is_dir && !r.deleted {
                            r.mtime = age;
                        }
                        Some(r)
                    })
                    .collect();
                CleanupRow { key: g.key, title: g.title, note: g.note.clone(), note_arg: g.note_arg.clone(), alloc: g.alloc, action: g.action, items }
            })
            .collect();
        (out, idx.len() as u64)
    });
    let Some((out, len)) = found else { return Vec::new() };
    e.bench_event(&format!("cleanup {letter} - {} groups", out.len()), started.elapsed().as_millis() as u64, len);
    out
}

/// «Apps»: the installed programs with their sizes, looked up in the index of the volume each lives on.
#[tauri::command]
pub async fn apps(engine: State<'_, Arc<Engine>>) -> Result<Vec<apps::AppRow>, String> {
    blocking(&engine, |e| {
        let entries = apps::read_uninstall_entries();
        let letters: Vec<String> = e.status().volumes.into_iter().map(|v| v.letter).collect();
        // One short read lock per folder, never nested.
        apps::app_rows_with(entries, &|loc| {
            let letter = apps::volume_for(loc, &letters)?;
            e.with_index(&letter, |idx| apps::folder_size(idx, loc)).flatten()
        })
    })
    .await
}

/// Runs shell work off the window's thread: Windows may show its own windows (progress, «delete for
/// good?») while it lasts.
async fn off_window<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| e.to_string())
}

/// Opens a file with its program (a folder in Explorer), never elevated.
#[tauri::command]
pub async fn open_path(path: String) -> Result<(), String> {
    off_window(move || shell::open_unelevated(&path)).await?
}

/// Shows a file selected in Explorer, never elevated.
#[tauri::command]
pub async fn reveal_path(path: String) -> Result<(), String> {
    off_window(move || shell::reveal_unelevated(&path)).await?
}

/// The paths of `paths` that can never go to the Recycle Bin, each with why (Spanish, for `t()`).
#[tauri::command]
pub async fn check_protected(paths: Vec<String>) -> Result<Vec<(String, String)>, String> {
    off_window(move || {
        let env = ProtectedEnv::from_system();
        paths.into_iter().filter_map(|p| blocked_reason(&p, &env).map(|r| (p, r.to_string()))).collect()
    })
    .await
}

/// Sends `paths` to the Recycle Bin (protected ones are left out again here), with Windows' windows in
/// front of the app's.
#[tauri::command]
pub async fn recycle(app: AppHandle, paths: Vec<String>) -> Result<RecycleReport, String> {
    #[cfg(windows)]
    let owner = app.get_webview_window("main").and_then(|w| w.hwnd().ok()).map(|h| h.0 as isize);
    #[cfg(not(windows))]
    let owner = {
        let _ = &app;
        None
    };
    off_window(move || shell::recycle_owned(&paths, &ProtectedEnv::from_system(), owner)).await
}

#[tauri::command]
pub async fn open_recycle_bin() -> Result<(), String> {
    off_window(shell::open_recycle_bin).await?
}

#[tauri::command]
pub async fn open_apps_settings() -> Result<(), String> {
    off_window(shell::open_apps_settings).await?
}

#[derive(serde::Serialize)]
pub struct AppInfo {
    pub version: &'static str,
    /// Short commit; with "+" if there were uncommitted changes at build time.
    pub commit: &'static str,
    /// When it was built (unix, seconds).
    pub built: u64,
    /// Where the running executable is.
    pub exe: String,
}

#[tauri::command]
pub fn app_info() -> AppInfo {
    AppInfo {
        version: env!("CARGO_PKG_VERSION"),
        commit: env!("ALPHADISK_COMMIT"),
        built: env!("ALPHADISK_BUILT").parse().unwrap_or(0),
        exe: std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Phase;
    use std::fs;
    use std::time::Duration;

    #[test]
    fn index_changed_payload_carries_reset() {
        assert_eq!(changed_payload("C:", false), serde_json::json!({ "letter": "C:" }));
        assert_eq!(changed_payload("C:", true), serde_json::json!({ "letter": "C:", "reset": true }));
    }

    struct Quiet;
    impl Sink for Quiet {
        fn progress(&self, _: &VolumeStatus) {}
        fn changed(&self, _: &str) {}
        fn reset(&self, _: &str) {}
    }

    /// An engine with `root` indexed as T:, ready.
    fn ready_engine(root: &std::path::Path) -> (Arc<Engine>, tempfile::TempDir) {
        let data = tempfile::tempdir().unwrap();
        let e = Engine::new(data.path().to_path_buf(), Arc::new(Quiet), false);
        e.add_root("T:", root.to_path_buf(), false);
        for _ in 0..200 {
            if e.status().volumes.iter().any(|v| v.letter == "T:" && v.phase == Phase::Ready) {
                return (e, data);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("T: never got ready");
    }

    #[test]
    fn a_volume_added_again_does_not_reuse_the_tab_results_of_the_old_one() {
        let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        // Same shape (so the same length and change count), the sizes the other way round.
        fs::write(a.path().join("a.bin"), vec![0u8; 90000]).unwrap();
        fs::write(a.path().join("b.bin"), vec![0u8; 100]).unwrap();
        fs::write(b.path().join("a.bin"), vec![0u8; 100]).unwrap();
        fs::write(b.path().join("b.bin"), vec![0u8; 90000]).unwrap();
        let (e, _d) = ready_engine(a.path());
        let cache = TabCache::default();
        let before = large_page(&e, &cache, "T:", "", 0, 10);
        assert_eq!(before.rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["a.bin", "b.bin"]);
        // Deselected and selected again, with other content: well inside the cache's reuse window.
        e.set_volumes(Vec::new());
        e.add_root("T:", b.path().to_path_buf(), false);
        for _ in 0..200 {
            if e.status().volumes.iter().any(|v| v.letter == "T:" && v.phase == Phase::Ready) {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let after = large_page(&e, &cache, "T:", "", 0, 10);
        assert_eq!(after.rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["b.bin", "a.bin"], "the new index, not the old result");
        e.shutdown();
    }

    #[test]
    fn folder_from_another_epoch_shows_the_root() {
        let t = tempfile::tempdir().unwrap();
        fs::create_dir_all(t.path().join("pics").join("viaje")).unwrap();
        fs::write(t.path().join("pics").join("viaje").join("a.jpg"), b"1").unwrap();
        let (e, _d) = ready_engine(t.path());
        let root = folder_page(&e, "T:", None, None, "").unwrap();
        let pics = root.rows.iter().find(|r| r.name == "pics").unwrap().id;
        let shown = folder_page(&e, "T:", Some(pics), Some(root.epoch), "").unwrap();
        assert_eq!((shown.id, shown.epoch), (pics, root.epoch));
        assert_eq!(shown.rows[0].name, "viaje");
        // Without the epoch it was found in, an id means nothing.
        assert_eq!(folder_page(&e, "T:", Some(pics), None, "").unwrap().id, crate::index::ROOT);
        // The index is replaced: the id would be another entry of the new one.
        e.rescan_for_test("T:");
        let after = folder_page(&e, "T:", Some(pics), Some(root.epoch), "").unwrap();
        assert_eq!(after.id, crate::index::ROOT);
        assert!(after.epoch > root.epoch);
        assert_eq!(after.rows[0].name, "pics");
        e.shutdown();
    }

    #[test]
    fn treemap_from_another_epoch_shows_the_root() {
        let t = tempfile::tempdir().unwrap();
        fs::create_dir_all(t.path().join("pics").join("viaje")).unwrap();
        fs::write(t.path().join("pics").join("viaje").join("a.jpg"), vec![0u8; 5000]).unwrap();
        let (e, _d) = ready_engine(t.path());
        let root = map_page(&e, "T:", None, None, 4000).unwrap();
        assert_eq!(root.nodes[0].id, Some(crate::index::ROOT));
        let pics = root.nodes.iter().find(|n| n.name == "pics").unwrap().id.unwrap();
        let shown = map_page(&e, "T:", Some(pics), Some(root.epoch), 4000).unwrap();
        assert_eq!((shown.id, shown.epoch), (pics, root.epoch));
        assert_eq!(shown.nodes[1].name, "viaje");
        assert!(shown.path.ends_with("pics"), "{}", shown.path);
        // The index is replaced: the id would be another entry of the new one.
        e.rescan_for_test("T:");
        let after = map_page(&e, "T:", Some(pics), Some(root.epoch), 4000).unwrap();
        assert_eq!(after.id, crate::index::ROOT);
        assert!(after.epoch > root.epoch);
        // A cap of 0 still answers with the folder itself.
        assert_eq!(map_page(&e, "T:", None, None, 0).unwrap().nodes.len(), 1);
        assert!(map_page(&e, "Z:", None, None, 4000).is_none(), "a volume that is not indexed");
        e.shutdown();
    }

    #[test]
    fn tab_rows_are_built_from_the_index_the_ids_came_from() {
        let t = tempfile::tempdir().unwrap();
        fs::write(t.path().join("grande.bin"), vec![0u8; 9000]).unwrap();
        fs::write(t.path().join("chico.txt"), b"1").unwrap();
        let (e, _d) = ready_engine(t.path());
        let cache = TabCache::default();
        let page = large_page(&e, &cache, "T:", "", 0, 10);
        assert_eq!(page.total, 2);
        assert_eq!(page.rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["grande.bin", "chico.txt"]);
        assert!(page.rows.iter().all(|r| !r.deleted));
        assert_eq!(large_page(&e, &cache, "Z:", "", 0, 10).total, 0, "a volume that is not indexed");
        // Buscar's top: the same rows as the first page of Grandes.
        let top = top_rows(&e, "T:", 10);
        assert_eq!(top.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["grande.bin", "chico.txt"]);
        assert!(top_rows(&e, "Z:", 10).is_empty());
        e.shutdown();
    }
}
