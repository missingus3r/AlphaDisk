//! The engine behind the window: started like the Tauri app's `run` (same data folder, same `--bench`), its events
//! sent through a channel the window drains on its own thread.
use alphadisk_lib::elevation::{arg_value, BENCH_ARG, BENCH_ENV};
use alphadisk_lib::engine::{Engine, Sink};
use alphadisk_lib::model::VolumeStatus;
use alphadisk_lib::paths;
use std::path::PathBuf;
use std::sync::Arc;

/// What the window hears from the engine. A change or a reset of any disk refreshes Buscar (it searches them all).
pub enum Event {
    Progress(VolumeStatus),
    Changed,
    Reset,
}

/// The engine's `Sink`: every event goes to the window's channel (a closed window just drops them).
pub struct ChannelSink(pub async_channel::Sender<Event>);

impl Sink for ChannelSink {
    fn progress(&self, s: &VolumeStatus) {
        let _ = self.0.try_send(Event::Progress(s.clone()));
    }
    fn changed(&self, _letter: &str) {
        let _ = self.0.try_send(Event::Changed);
    }
    fn reset(&self, _letter: &str) {
        let _ = self.0.try_send(Event::Reset);
    }
}

/// `--bench <file>`, else `ALPHADISK_BENCH` (as the Tauri app).
fn bench_path(args: &[String]) -> Option<PathBuf> {
    arg_value(args, BENCH_ARG).or_else(|| std::env::var(BENCH_ENV).ok()).filter(|p| !p.is_empty()).map(PathBuf::from)
}

/// The first time (no `firstRunDone`): the disks the engine preselects, the ones the Tauri app's picker starts with.
pub fn first_run_volumes(infos: &[alphadisk_lib::model::VolumeInfo]) -> Vec<String> {
    infos.iter().filter(|v| v.selected).map(|v| v.letter.clone()).collect()
}

/// Starts the engine over the data folder (`ALPHADISK_DATA_DIR` replaces it). No single-instance lock: the two
/// apps are never run at once over the same folder.
pub fn start(args: &[String]) -> (Arc<Engine>, async_channel::Receiver<Event>) {
    let (tx, rx) = async_channel::unbounded();
    let engine = Engine::new(paths::data_dir(), Arc::new(ChannelSink(tx)), false);
    engine.set_bench(bench_path(args));
    engine.start();
    // There is no drive picker here: the first time, index what the picker would start with (and remember it,
    // as accepting the picker does).
    if engine.status().first_run {
        engine.set_volumes(first_run_volumes(&engine.volumes()));
    }
    (engine, rx)
}

#[cfg(test)]
mod tests {
    use super::*;
    use alphadisk_lib::model::VolumeInfo;

    fn info(letter: &str, selected: bool) -> VolumeInfo {
        VolumeInfo { letter: letter.into(), label: String::new(), fs: "ext4".into(), capacity: 1, free: 1, cloud: false, selected }
    }

    #[test]
    fn the_first_time_takes_the_preselected_disks() {
        assert_eq!(first_run_volumes(&[info("/", true), info("/boot", false), info("/home", true)]), ["/", "/home"]);
        assert!(first_run_volumes(&[]).is_empty());
    }
}
