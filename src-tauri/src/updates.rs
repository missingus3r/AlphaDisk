//! Updates between computers (app-versions, github.com/missingus3r/app-versions).
//!
//! On startup (once per process, a few seconds after the window shows) AlphaDisk runs
//! `node <app-versions>/bin/check.mjs alphadisk --current <version>` with no window. That script decides whether a
//! newer published version exists and whether this computer's code may be moved to it, and starts the update by
//! itself. The only thing AlphaDisk reads back is `status/alphadisk.json` in the per-computer folder (same rule as
//! app-versions' lib/home.mjs):
//!   Windows: %LOCALAPPDATA%\app-versions · Linux: $XDG_DATA_HOME/app-versions (if absolute) or
//!   ~/.local/share/app-versions · APP_VERSIONS_HOME overrides both.
//!
//! AlphaDisk usually runs as admin on Windows. The check (and the build it may start) must not: files built as
//! admin would belong to Administrators. So an elevated AlphaDisk asks the desktop to start it, hidden, the same
//! way it opens files (`shell::run_hidden_unelevated`).

use std::ffi::OsString;
use std::path::{Path, PathBuf};
#[cfg(feature = "tauri-app")]
use std::time::Duration;
#[cfg(feature = "tauri-app")]
use tauri::AppHandle;

const APP_ID: &str = "alphadisk";
/// The check waits a moment so it never competes with the window opening (and the first index load).
#[cfg(feature = "tauri-app")]
const START_DELAY: Duration = Duration::from_secs(5);

/// The per-computer folder of app-versions; `get` reads an environment variable.
pub fn home_dir_from(get: impl Fn(&str) -> Option<OsString>, windows: bool) -> Option<PathBuf> {
    if let Some(h) = get("APP_VERSIONS_HOME").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(h));
    }
    if windows {
        let base = get("LOCALAPPDATA")
            .map(PathBuf::from)
            .or_else(|| get("USERPROFILE").map(|p| PathBuf::from(p).join("AppData").join("Local")))?;
        return Some(base.join("app-versions"));
    }
    // Only an absolute XDG_DATA_HOME counts (the spec); checked as text so the rule is the same on any OS.
    let xdg = get("XDG_DATA_HOME").filter(|v| v.to_string_lossy().starts_with('/')).map(PathBuf::from);
    let base = xdg.or_else(|| get("HOME").map(|h| PathBuf::from(h).join(".local").join("share")))?;
    Some(base.join("app-versions"))
}

/// Dev builds (`tauri dev`, usually an older version than the published one) would otherwise move and rebuild
/// the real clone in the background; they only check when APP_VERSIONS_HOME points at a test folder.
pub fn should_check(debug_build: bool, has_override: bool) -> bool {
    !debug_build || has_override
}

fn home_dir() -> Option<PathBuf> {
    home_dir_from(|k| std::env::var_os(k), cfg!(windows))
}

/// The clone of app-versions registered on this computer (config.json), if any.
pub fn versions_repo(home: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(home.join("config.json")).ok()?;
    let cfg: serde_json::Value = serde_json::from_str(&text).ok()?;
    cfg["versionsRepo"].as_str().map(PathBuf::from)
}

/// status/alphadisk.json, or None when missing or unreadable (the scripts write it atomically anyway).
pub fn read_status(home: &Path) -> Option<serde_json::Value> {
    let text = std::fs::read_to_string(home.join("status").join(format!("{APP_ID}.json"))).ok()?;
    serde_json::from_str(&text).ok()
}

/// One argument of a Windows command line, quoted the way programs built with the C runtime (node) read it back:
/// quotes around anything with spaces, tabs or quotes (or nothing at all), inner quotes escaped, and the
/// backslashes right before a quote (also the closing one) doubled.
pub fn quote_arg(a: &str) -> String {
    if !a.is_empty() && !a.contains([' ', '\t', '"']) {
        return a.to_string();
    }
    let mut out = String::from("\"");
    let mut slashes = 0;
    for c in a.chars() {
        match c {
            '\\' => slashes += 1,
            '"' => {
                out.push_str(&"\\".repeat(slashes * 2 + 1));
                out.push('"');
                slashes = 0;
            }
            _ => {
                // Backslashes that are not before a quote are taken as they are.
                out.push_str(&"\\".repeat(slashes));
                slashes = 0;
                out.push(c);
            }
        }
    }
    out.push_str(&"\\".repeat(slashes * 2));
    out.push('"');
    out
}

/// The arguments as one Windows command line (what `ShellExecute` takes).
pub fn command_line(args: &[String]) -> String {
    args.iter().map(|a| quote_arg(a)).collect::<Vec<_>>().join(" ")
}

/// node's full path from PATH (the desktop that starts it for an elevated AlphaDisk may have another PATH).
fn node_exe() -> PathBuf {
    let name = if cfg!(windows) { "node.exe" } else { "node" };
    std::env::var_os("PATH")
        .and_then(|p| std::env::split_paths(&p).map(|d| d.join(name)).find(|f| f.is_file()))
        .unwrap_or_else(|| PathBuf::from(name))
}

/// Runs `node <app-versions>/bin/<script> <args>` with no window and never elevated. A thread waits for a child it
/// started itself (no zombie on Linux); one the desktop started is the desktop's.
fn run_script(repo: &Path, script: &str, args: Vec<String>) -> Result<(), String> {
    let path = repo.join("bin").join(script);
    if !path.is_file() {
        return Err(format!("No está el script: {}", path.display()));
    }
    let node = node_exe();
    #[cfg(windows)]
    if crate::elevation::is_elevated() {
        let mut all = vec![path.to_string_lossy().into_owned()];
        all.extend(args);
        return crate::shell::run_hidden_unelevated(&node.to_string_lossy(), &command_line(&all), &repo.to_string_lossy());
    }
    let mut cmd = std::process::Command::new(node);
    cmd.arg(&path).args(&args).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = cmd.spawn().map_err(|e| format!("node: {e}"))?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// Once per process, from `setup`: a few seconds later, asks app-versions whether to update.
/// Without app-versions on this computer (or without node), nothing happens and nothing is shown.
#[cfg(feature = "tauri-app")]
pub fn start(app: AppHandle) {
    if !should_check(cfg!(debug_assertions), std::env::var_os("APP_VERSIONS_HOME").is_some()) {
        return;
    }
    let version = app.package_info().version.to_string();
    std::thread::spawn(move || {
        std::thread::sleep(START_DELAY);
        let Some(repo) = home_dir().and_then(|h| versions_repo(&h)) else { return };
        if let Err(e) = run_script(&repo, "check.mjs", vec![APP_ID.into(), "--current".into(), version]) {
            eprintln!("app-versions: {e}");
        }
    });
}

#[cfg(feature = "tauri-app")]
#[tauri::command]
pub fn update_status() -> Option<serde_json::Value> {
    home_dir().and_then(|h| read_status(&h))
}

/// «Reintentar»: runs update.mjs again for the version in the status.
#[cfg(feature = "tauri-app")]
#[tauri::command]
pub async fn update_retry() -> Result<(), String> {
    let home = home_dir().ok_or("No hay carpeta de app-versions")?;
    let repo = versions_repo(&home).ok_or("app-versions no está configurado en esta PC")?;
    let version = read_status(&home).and_then(|s| s["version"].as_str().map(str::to_string)).ok_or("No hay una versión para reintentar")?;
    tauri::async_runtime::spawn_blocking(move || run_script(&repo, "update.mjs", vec![APP_ID.into(), "--version".into(), version])).await.map_err(|e| e.to_string())?
}

/// «Ver registro»: opens the log of the last update, never elevated.
#[cfg(feature = "tauri-app")]
#[tauri::command]
pub async fn update_open_log() -> Result<(), String> {
    let log = update_status().and_then(|s| s["log"].as_str().map(str::to_string)).ok_or("No hay registro")?;
    tauri::async_runtime::spawn_blocking(move || crate::shell::open_unelevated(&log)).await.map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<OsString> {
        let pairs: Vec<(String, String)> = pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        move |k: &str| pairs.iter().find(|(key, _)| key == k).map(|(_, v)| OsString::from(v))
    }

    #[test]
    fn home_override_wins() {
        assert_eq!(home_dir_from(env(&[("APP_VERSIONS_HOME", "/x")]), false), Some(PathBuf::from("/x")));
    }

    #[test]
    fn home_on_windows_uses_localappdata() {
        let local = r"C:\Users\usuario\AppData\Local";
        assert_eq!(home_dir_from(env(&[("LOCALAPPDATA", local)]), true), Some(PathBuf::from(local).join("app-versions")));
    }

    #[test]
    fn home_on_linux_ignores_a_relative_xdg_data_home() {
        let expected = PathBuf::from("/h").join(".local").join("share").join("app-versions");
        assert_eq!(home_dir_from(env(&[("HOME", "/h"), ("XDG_DATA_HOME", "rel")]), false), Some(expected));
        assert_eq!(home_dir_from(env(&[("HOME", "/h"), ("XDG_DATA_HOME", "/d")]), false), Some(PathBuf::from("/d").join("app-versions")));
    }

    #[test]
    fn status_reads_whole_files_only() {
        let home = tempfile::tempdir().unwrap();
        assert!(read_status(home.path()).is_none());
        std::fs::create_dir_all(home.path().join("status")).unwrap();
        std::fs::write(home.path().join("status").join("alphadisk.json"), "{\"id\":").unwrap();
        assert!(read_status(home.path()).is_none(), "half-written file");
        std::fs::write(home.path().join("status").join("alphadisk.json"), "{\"state\":\"building\",\"version\":\"0.2.1\"}").unwrap();
        assert_eq!(read_status(home.path()).unwrap()["version"], "0.2.1");
    }

    #[test]
    fn dev_builds_only_check_against_a_test_folder() {
        assert!(should_check(false, false), "release builds always check");
        assert!(!should_check(true, false), "tauri dev of an old version must not rebuild the real clone");
        assert!(should_check(true, true), "with APP_VERSIONS_HOME (a test folder) dev builds check too");
    }

    #[test]
    fn versions_repo_comes_from_the_config() {
        let home = tempfile::tempdir().unwrap();
        assert!(versions_repo(home.path()).is_none());
        std::fs::write(home.path().join("config.json"), "{\"versionsRepo\":\"/v\",\"apps\":{}}").unwrap();
        assert_eq!(versions_repo(home.path()), Some(PathBuf::from("/v")));
    }

    #[test]
    fn command_line_quotes_paths_with_spaces() {
        let args: Vec<String> = [r"C:\Users\Juan Pérez\app-versions\bin\check.mjs", "alphadisk", "--current", "0.2.1"].map(String::from).to_vec();
        assert_eq!(command_line(&args), r#""C:\Users\Juan Pérez\app-versions\bin\check.mjs" alphadisk --current 0.2.1"#);
    }

    #[test]
    fn quote_arg_follows_the_c_runtime_rules() {
        assert_eq!(quote_arg("plain"), "plain");
        assert_eq!(quote_arg(""), r#""""#);
        // A trailing backslash inside quotes would escape the closing quote: it is doubled.
        assert_eq!(quote_arg(r"C:\Mis Apps\"), r#""C:\Mis Apps\\""#);
        assert_eq!(quote_arg(r#"dice "hola""#), r#""dice \"hola\"""#);
        // Backslashes that are not before a quote stay as they are.
        assert_eq!(quote_arg(r"C:\a b\c"), r#""C:\a b\c""#);
    }
}
