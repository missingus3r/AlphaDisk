pub mod categories;
#[cfg(feature = "tauri-app")]
pub mod commands;
pub mod elevation;
pub mod engine;
pub mod index;
pub mod measure;
pub mod model;
#[cfg(test)]
pub mod testutil;
pub mod paths;
// Modules that talk to the system have a Windows file and a Linux one with the same interface.
#[cfg_attr(not(windows), path = "protected_linux.rs")]
pub mod protected;
pub mod query;
pub mod search;
pub mod settings;
#[cfg_attr(not(windows), path = "shell_linux.rs")]
pub mod shell;
#[cfg_attr(not(windows), path = "single_instance_linux.rs")]
pub mod single_instance;
pub mod tabs;
// Without the Tauri app only its pure helpers are left (and nothing calls the ones that run node).
#[cfg_attr(not(feature = "tauri-app"), allow(dead_code))]
pub mod updates;
pub mod views;
#[cfg_attr(not(windows), path = "volumes_linux.rs")]
pub mod volumes;

// Everything below is the Tauri app (window, commands and the engine behind them).
#[cfg(feature = "tauri-app")]
use elevation::Relaunch;
#[cfg(feature = "tauri-app")]
use std::path::{Path, PathBuf};
#[cfg(feature = "tauri-app")]
use std::sync::Arc;
#[cfg(feature = "tauri-app")]
use tauri::{Manager, RunEvent, WebviewUrl, WebviewWindowBuilder};

#[cfg(feature = "tauri-app")]
/// `--bench <file>`, else `ALPHADISK_BENCH`: where the engine appends its timing lines.
fn bench_path(args: &[String], env: Option<String>) -> Option<PathBuf> {
    elevation::arg_value(args, elevation::BENCH_ARG).or(env).filter(|p| !p.is_empty()).map(PathBuf::from)
}

#[cfg(feature = "tauri-app")]
/// Development flags on an elevated release copy: a remote debugging port would let any program drive the
/// admin window (and recycle with admin rights), and the bench log would append to any file as admin. There
/// CDP is ignored and the bench log is kept only inside the data folder. Debug builds and copies without
/// admin take them as given.
fn dev_flags(cdp: Option<u16>, bench: Option<PathBuf>, elevated: bool, release: bool, data_dir: &Path) -> (Option<u16>, Option<PathBuf>) {
    if !elevated || !release {
        return (cdp, bench);
    }
    let inside = |p: &Path| {
        let (Ok(p), Ok(d)) = (protected::normalize(&p.to_string_lossy()), protected::normalize(&data_dir.to_string_lossy())) else {
            return false;
        };
        // Windows paths compare without case; Unix ones as they are.
        let (p, d) = if cfg!(windows) { (p.to_uppercase(), d.to_uppercase()) } else { (p, d) };
        let sep = if cfg!(windows) { b'\\' } else { b'/' };
        p.len() > d.len() && p.starts_with(&d) && (d.as_bytes().last() == Some(&sep) || p.as_bytes()[d.len()] == sep)
    };
    (None, bench.filter(|b| inside(b)))
}

#[cfg(feature = "tauri-app")]
pub fn run() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let elevated = elevation::is_elevated();
    // A second launch brings the first one to the front and leaves. With `--replace` (the elevated copy of
    // a relaunch) it waits for the instance it replaces to close instead.
    let wait = if args.iter().any(|a| a == elevation::REPLACE_ARG) { 5000 } else { 0 };
    let Some(guard) = single_instance::acquire(wait) else {
        single_instance::focus_existing();
        return;
    };
    // Without admin, ask Windows for it once (Windows only: Linux has no fast mode to elevate for) (after the instance check, so an open AlphaDisk never costs a
    // prompt). Accepted: the elevated copy takes over, waiting for this mutex (`--replace`). Cancelled or
    // failed: this one goes on in slow mode.
    if cfg!(windows) && !elevated && !elevation::skip_elevation(&args) {
        let relaunch = elevation::relaunch_args(&args, std::env::var(elevation::BENCH_ENV).ok());
        if elevation::relaunch_elevated(&relaunch) == Relaunch::Started {
            drop(guard);
            return;
        }
    }
    // The guard lives as long as the app (until `run` returns or the process exits).
    #[cfg_attr(windows, allow(unused_mut))]
    let mut _guard = guard;
    // Linux: a second launch asks this one, through the guard's socket, to come to the front.
    let app_slot: Arc<std::sync::Mutex<Option<tauri::AppHandle>>> = Arc::default();
    #[cfg(not(windows))]
    {
        let slot = app_slot.clone();
        _guard.listen(move || {
            let Some(app) = slot.lock().unwrap_or_else(|e| e.into_inner()).clone() else { return };
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.unminimize();
                let _ = w.show();
                let _ = w.set_focus();
            }
        });
    }
    let bench = bench_path(&args, std::env::var(elevation::BENCH_ENV).ok());
    // `--cdp-port N`: opens the WebView2 remote debugging port.
    let cdp_port = elevation::arg_value(&args, "--cdp-port").and_then(|v| v.parse::<u16>().ok());
    let (cdp_port, bench) = dev_flags(cdp_port, bench, elevated, !cfg!(debug_assertions), &paths::data_dir());
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            commands::volumes,
            commands::set_volumes,
            commands::status,
            commands::elevate,
            commands::search,
            commands::page,
            commands::large,
            commands::top_files,
            commands::folder,
            commands::treemap,
            commands::types,
            commands::projects,
            commands::cleanup,
            commands::apps,
            commands::open_path,
            commands::reveal_path,
            commands::check_protected,
            commands::recycle,
            commands::open_recycle_bin,
            commands::open_apps_settings,
            commands::set_marked,
            commands::measure_queries,
            commands::measure_typed,
            updates::update_status,
            updates::update_retry,
            updates::update_open_log
        ])
        // The engine compacts an index only while the window is unfocused (nobody is looking at its rows).
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::Focused(focused) = event {
                if let Some(engine) = window.app_handle().try_state::<Arc<engine::Engine>>() {
                    engine.set_focused(*focused);
                }
            }
        })
        .setup(move |app| {
            *app_slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(app.handle().clone());
            let engine = engine::Engine::new(paths::data_dir(), Arc::new(commands::AppSink(app.handle().clone())), elevated);
            engine.set_bench(bench);
            engine.start();
            app.manage(engine);
            app.manage(Arc::new(tabs::TabCache::default()));
            let mut win = WebviewWindowBuilder::new(app, "main", WebviewUrl::default())
                .title("AlphaDisk")
                .inner_size(1200.0, 780.0)
                .min_inner_size(720.0, 480.0)
                .decorations(false)
                .background_color(tauri::window::Color(0x0E, 0x0E, 0x10, 0xFF))
                // The elevated process gets its own profile, so the two never fight over one.
                .data_directory(paths::webview_dir(elevated));
            if let Some(port) = cdp_port {
                // Replaces Tauri's default browser args, so its default feature switches are repeated.
                win = win.additional_browser_args(&format!("--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --remote-debugging-port={port}"));
            }
            win.build()?;
            // app-versions: a few seconds later, is there a newer version to update to (never elevated)?
            updates::start(app.handle().clone());
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building AlphaDisk")
        .run(|app, event| {
            // The window is gone: stop the volumes and save their indexes before the process ends (blocking;
            // a second call, on `Exit`, finds nothing new to write).
            if let RunEvent::ExitRequested { .. } | RunEvent::Exit = event {
                if let Some(engine) = app.try_state::<Arc<engine::Engine>>() {
                    engine.shutdown();
                }
            }
        });
}

#[cfg(all(test, feature = "tauri-app"))]
mod tests {
    use super::*;

    #[test]
    fn bench_path_prefers_the_argument() {
        let a = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(bench_path(&a(&["--bench", "x.jsonl"]), Some("y.jsonl".into())), Some(PathBuf::from("x.jsonl")));
        assert_eq!(bench_path(&a(&["--cdp-port", "9333"]), Some("y.jsonl".into())), Some(PathBuf::from("y.jsonl")));
        assert_eq!(bench_path(&[], Some(String::new())), None);
        assert_eq!(bench_path(&[], None), None);
    }

    #[test]
    #[cfg(not(windows))]
    fn a_release_run_as_root_writes_bench_only_in_its_data_folder() {
        let data = Path::new("/root/.local/share/AlphaDisk");
        let b = |s: &str| Some(PathBuf::from(s));
        assert_eq!(dev_flags(Some(9333), b("/tmp/b.jsonl"), false, true, data), (Some(9333), b("/tmp/b.jsonl")));
        assert_eq!(dev_flags(Some(9333), b("/etc/passwd"), true, true, data), (None, None));
        let inside = b("/root/.local/share/AlphaDisk/bench.jsonl");
        assert_eq!(dev_flags(None, inside.clone(), true, true, data), (None, inside));
        for out in ["/root/.local/share/AlphaDisk/../evil", "/root/.local/share/AlphaDiskX/b", "/root/.local/share/AlphaDisk", "bench.jsonl"] {
            assert_eq!(dev_flags(None, b(out), true, true, data).1, None, "{out}");
        }
    }

    #[test]
    #[cfg(windows)]
    fn an_elevated_release_ignores_cdp_and_writes_bench_only_in_its_data_folder() {
        let data = Path::new(r"C:\Users\b\AppData\Local\AlphaDisk");
        let b = |s: &str| Some(PathBuf::from(s));
        // Without admin, or in a debug build, they are taken as given.
        assert_eq!(dev_flags(Some(9333), b(r"C:\x\bench.jsonl"), false, true, data), (Some(9333), b(r"C:\x\bench.jsonl")));
        assert_eq!(dev_flags(Some(9333), b(r"C:\x\bench.jsonl"), true, false, data), (Some(9333), b(r"C:\x\bench.jsonl")));
        // Elevated release: no CDP, and the bench log only inside the data folder.
        assert_eq!(dev_flags(Some(9333), None, true, true, data), (None, None));
        assert_eq!(dev_flags(None, b(r"C:\Windows\System32\drivers\etc\hosts"), true, true, data), (None, None));
        let inside = b(r"c:\users\b\appdata\local\alphadisk\bench.jsonl");
        assert_eq!(dev_flags(None, inside.clone(), true, true, data), (None, inside));
        for out in [r"C:\Users\b\AppData\Local\AlphaDisk\..\evil.txt", r"C:\Users\b\AppData\Local\AlphaDiskX\b.jsonl", r"C:\Users\b\AppData\Local\AlphaDisk", "bench.jsonl"] {
            assert_eq!(dev_flags(None, b(out), true, true, data).1, None, "{out}");
        }
    }
}
