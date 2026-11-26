use std::path::PathBuf;

/// Data folder: `ALPHADISK_DATA_DIR` (tests) or `%LOCALAPPDATA%\AlphaDisk`.
pub fn data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("ALPHADISK_DATA_DIR").filter(|v| !v.is_empty()) {
        return PathBuf::from(dir);
    }
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("AlphaDisk")
}

/// WebView2 profile folder: the elevated process gets its own, so the two never fight over one profile.
pub fn webview_dir(elevated: bool) -> PathBuf {
    data_dir().join(if elevated { "webview-admin" } else { "webview" })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_dir_respects_env() {
        std::env::set_var("ALPHADISK_DATA_DIR", "C:\\x");
        assert_eq!(data_dir(), PathBuf::from("C:\\x"));
        assert!(webview_dir(true).ends_with("webview-admin"));
        assert!(webview_dir(false).ends_with("webview"));
        std::env::remove_var("ALPHADISK_DATA_DIR");
    }
}
