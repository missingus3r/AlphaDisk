//! `--measure-queries <file>` (only for scripts/measure-gpui.mjs): once the file exists and a disk is indexed, its
//! lines are typed into the box one every 2 s, as if typed by hand; then the box is emptied. The script creates the
//! file when the rest phase ends, so the app sits idle until then.
use std::time::Duration;

pub use alphadisk_lib::measure::{note_typed, read_queries, ARG};


/// How long each query stays in the box.
pub const EVERY: Duration = Duration::from_secs(2);
/// How often the app looks for the file.
pub const POLL: Duration = Duration::from_millis(500);

/// The queries to type, once the file exists and has some (an empty file is one the script is still writing).
pub fn queries_to_type(path: &std::path::Path) -> Option<Vec<String>> {
    read_queries(path).filter(|q| !q.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_file_is_not_ready_yet() {
        let dir = std::env::temp_dir().join(format!("alphadisk-gpui-measure-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("q.txt");
        assert_eq!(queries_to_type(&f), None);
        std::fs::write(&f, "").unwrap();
        assert_eq!(queries_to_type(&f), None, "created but not written yet");
        std::fs::write(&f, "a\n").unwrap();
        assert_eq!(queries_to_type(&f), Some(vec!["a".to_string()]));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
