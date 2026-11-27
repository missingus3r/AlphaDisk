//! File classification: by location first (system, models, dev, apps, app data), then by extension.
use crate::model::Category;

const VIDEO: &[&str] = &[
    "mp4", "mkv", "avi", "mov", "wmv", "flv", "webm", "m4v", "mpg", "mpeg", "m2ts", "3gp", "mp3", "wav",
    "flac", "aac", "ogg", "m4a", "wma", "opus", "aiff",
];
const IMAGES: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "bmp", "webp", "tif", "tiff", "heic", "heif", "svg", "ico", "raw", "cr2",
    "nef", "arw", "dng", "psd", "avif",
];
const DOCS: &[&str] = &[
    "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "ods", "odp", "txt", "md", "rtf", "csv",
    "epub", "mobi",
];
const ARCHIVES: &[&str] = &["zip", "rar", "7z", "tar", "gz", "bz2", "xz", "zst", "iso", "cab", "tgz"];
const APPS: &[&str] = &["exe", "dll", "msi", "msix"];
const DEV: &[&str] = &[
    "rs", "py", "js", "mjs", "cjs", "ts", "tsx", "jsx", "c", "h", "cpp", "hpp", "cc", "cs", "java", "kt", "go",
    "rb", "php", "swift", "lua", "sh", "bat", "ps1", "json", "toml", "yaml", "yml", "html", "css", "scss",
    "vue", "svelte", "sql", "xml",
];
pub const MODEL_EXTS: &[&str] = &["gguf", "safetensors", "ckpt", "pt", "pth", "onnx", "tflite", "mlmodel"];

/// Dir names that mark development artifacts (cheap name-based rule).
const DEV_DIRS: &[&str] = &[
    ".git", "node_modules", "target", ".venv", "venv", "__pycache__", ".next", ".nuxt", ".gradle", ".turbo",
    ".parcel-cache", ".pytest_cache",
];
const MODEL_SEQS: &[&[&str]] = &[
    &[".ollama", "models"],
    &["huggingface", "hub"],
    &["lm-studio", "models"],
    &[".lmstudio", "models"],
];

/// Category from a lowercase extension without the dot. Order: Models, Video, Images, Docs, Archives, Apps, Dev.
pub fn classify_ext(ext_lower: &str) -> Category {
    if MODEL_EXTS.contains(&ext_lower) {
        Category::Models
    } else if VIDEO.contains(&ext_lower) {
        Category::Video
    } else if IMAGES.contains(&ext_lower) {
        Category::Images
    } else if DOCS.contains(&ext_lower) {
        Category::Docs
    } else if ARCHIVES.contains(&ext_lower) {
        Category::Archives
    } else if APPS.contains(&ext_lower) {
        Category::Apps
    } else if DEV.contains(&ext_lower) {
        Category::Dev
    } else {
        Category::Other
    }
}

fn has_seq(segs: &[&str], seq: &[&str]) -> bool {
    segs.windows(seq.len()).any(|w| w == seq)
}

/// Unix: folders at the top of `/` that are the system's (`/var/lib/snapd` and `/var/lib/flatpak` are apps).
const UNIX_SYSTEM: &[&str] = &["usr", "bin", "sbin", "lib", "lib32", "lib64", "libx32", "boot", "etc", "var", "proc", "sys", "dev", "run", "lost+found", "root", "srv", "swap.img", "swapfile"];

/// `location_category` for a Unix volume (`/`, `/home`): the same priorities with Linux's folders.
pub fn unix_location_category(segs: &[&str]) -> Option<Category> {
    let first = *segs.first()?;
    let apps_store = segs.len() >= 3 && segs[0] == "var" && segs[1] == "lib" && (segs[2] == "snapd" || segs[2] == "flatpak");
    if UNIX_SYSTEM.contains(&first) && !apps_store {
        return Some(Category::System);
    }
    if MODEL_SEQS.iter().any(|s| has_seq(segs, s)) {
        return Some(Category::Models);
    }
    if segs.iter().any(|s| DEV_DIRS.contains(s)) {
        return Some(Category::Dev);
    }
    if apps_store || first == "opt" || first == "snap" || has_seq(segs, &[".local", "share", "flatpak"]) {
        return Some(Category::Apps);
    }
    if segs.iter().any(|s| matches!(*s, ".config" | ".local" | ".cache" | ".var" | ".mozilla" | "snap")) {
        return Some(Category::AppData);
    }
    None
}

/// Location rule over the lowercase path segments RELATIVE to the volume root (root name excluded), for a
/// Windows drive. Priority: System > Models > Dev > Apps > AppData. A directory's result applies to everything
/// below it.
pub fn location_category(segs: &[&str]) -> Option<Category> {
    let first = *segs.first()?;
    let root_file = segs.len() == 1 && matches!(first, "hiberfil.sys" | "pagefile.sys" | "swapfile.sys");
    if first == "windows" || first == "system volume information" || first == "$recycle.bin" || first.starts_with('$') || root_file {
        return Some(Category::System);
    }
    if MODEL_SEQS.iter().any(|s| has_seq(segs, s)) {
        return Some(Category::Models);
    }
    if segs.iter().any(|s| DEV_DIRS.contains(s)) {
        return Some(Category::Dev);
    }
    if first == "program files" || first == "program files (x86)" {
        return Some(Category::Apps);
    }
    if segs.iter().any(|s| *s == "programdata" || *s == "appdata") {
        return Some(Category::AppData);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_ext_maps_known_extensions() {
        for e in ["mp4", "mkv", "mp3"] {
            assert_eq!(classify_ext(e), Category::Video, "{e}");
        }
        assert_eq!(classify_ext("png"), Category::Images);
        assert_eq!(classify_ext("pdf"), Category::Docs);
        assert_eq!(classify_ext("7z"), Category::Archives);
        assert_eq!(classify_ext("gguf"), Category::Models);
        assert_eq!(classify_ext("safetensors"), Category::Models);
        assert_eq!(classify_ext("rs"), Category::Dev);
        assert_eq!(classify_ext("exe"), Category::Apps);
        assert_eq!(classify_ext("xyz"), Category::Other);
        assert_eq!(classify_ext(""), Category::Other);
    }

    #[test]
    fn unix_locations() {
        assert_eq!(unix_location_category(&["usr", "lib", "x.so"]), Some(Category::System));
        assert_eq!(unix_location_category(&["var", "lib", "snapd", "snaps", "a.snap"]), Some(Category::Apps));
        assert_eq!(unix_location_category(&["opt", "google"]), Some(Category::Apps));
        assert_eq!(unix_location_category(&["home", "u", ".local", "share", "flatpak", "app"]), Some(Category::Apps));
        assert_eq!(unix_location_category(&["home", "u", ".cache", "huggingface", "hub", "m"]), Some(Category::Models));
        assert_eq!(unix_location_category(&["home", "u", "dev", "node_modules", "x"]), Some(Category::Dev));
        assert_eq!(unix_location_category(&["home", "u", ".config", "x"]), Some(Category::AppData));
        assert_eq!(unix_location_category(&["home", "u", "Videos"]), None);
    }

    #[test]
    fn location_edge_cases() {
        assert_eq!(location_category(&[]), None);
        assert_eq!(location_category(&["$recycle.bin", "s-1"]), Some(Category::System));
        assert_eq!(location_category(&["users", "x", ".cache", "huggingface", "hub", "m"]), Some(Category::Models));
        assert_eq!(location_category(&["users", "x", "appdata", "local", "node_modules"]), Some(Category::Dev));
        assert_eq!(location_category(&["programdata", "x"]), Some(Category::AppData));
        assert_eq!(location_category(&["docs", "pagefile.sys"]), None);
    }
}
