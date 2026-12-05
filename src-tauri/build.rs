use std::path::Path;

/// Commit and build date, to show the version in the footer ("0.1.0 · 60d56fe+").
/// The "+" marks that there were uncommitted changes at build time.
fn build_info() {
    let manifest = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    let repo = Path::new(&manifest).parent().unwrap().to_path_buf();
    let git = |args: &[&str]| {
        std::process::Command::new("git").current_dir(&repo).args(args).output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
    };
    let commit = git(&["describe", "--always", "--dirty=+", "--exclude=*"]).unwrap_or_default();
    let built = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    println!("cargo:rustc-env=ALPHADISK_COMMIT={commit}");
    println!("cargo:rustc-env=ALPHADISK_BUILT={built}");
    for f in [".git/HEAD", ".git/index"] {
        println!("cargo:rerun-if-changed={}", repo.join(f).display());
    }
}

fn main() {
    build_info();
    #[cfg(feature = "tauri-app")]
    tauri_resources();
}

/// The Tauri app's resources and its Windows manifest (only with the `tauri-app` feature).
#[cfg(feature = "tauri-app")]
fn tauri_resources() {
    // The Windows manifest (common controls v6) is embedded by the linker and not by the tauri-build
    // resource: that way the test binaries have it too. Without it they don't start
    // (STATUS_ENTRYPOINT_NOT_FOUND: TaskDialogIndirect only exists in controls v6).
    let manifest = Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("windows-app-manifest.xml");
    println!("cargo:rerun-if-changed=windows-app-manifest.xml");
    let mut attrs = tauri_build::Attributes::new();
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        attrs = attrs.windows_attributes(tauri_build::WindowsAttributes::new_without_app_manifest());
        println!("cargo:rustc-link-arg=/MANIFEST:EMBED");
        println!("cargo:rustc-link-arg=/MANIFESTINPUT:{}", manifest.display());
    }
    tauri_build::try_build(attrs).expect("tauri-build");
}
