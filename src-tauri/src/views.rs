//! What a window shows of the engine, without Tauri: the Tauri commands and the GPUI app (gpui-app/) both call these.
use crate::engine::Engine;
use crate::model::EntryRow;
use crate::tabs::large;

/// Buscar with the box empty: the `limit` largest files of `letter` (at most 1.000), without sorting every file (see
/// `large::top_files`). Empty when the volume is not indexed.
pub fn top_rows(e: &Engine, letter: &str, limit: usize) -> Vec<EntryRow> {
    e.with_index_rows(letter, |idx, _, rows| rows(&large::top_files(idx, limit.min(1000)))).unwrap_or_default()
}
