//! `--measure-queries <file>` (only for scripts/measure-gpui.mjs): once the file exists and a disk is indexed, its
//! lines are typed into the box one every 2 s, as if typed by hand; then the box is emptied. The script creates the
//! file when the rest phase ends, so the app sits idle until then.
use std::path::Path;
use std::time::Duration;

pub const ARG: &str = "--measure-queries";
/// How long each query stays in the box.
pub const EVERY: Duration = Duration::from_secs(2);
/// How often the app looks for the file.
pub const POLL: Duration = Duration::from_millis(500);

/// The queries of the file: one per line, trimmed, blank lines skipped. `None` while the file does not exist.
pub fn read_queries(path: &Path) -> Option<Vec<String>> {
    let text = std::fs::read_to_string(path).ok()?;
    Some(text.lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_query_per_line_without_blanks() {
        let dir = std::env::temp_dir().join(format!("alphadisk-measure-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("q.txt");
        assert_eq!(read_queries(&f), None, "no file yet");
        std::fs::write(&f, "a\n\n  tipo:video  \r\nfecha:semana\n").unwrap();
        assert_eq!(read_queries(&f), Some(vec!["a".to_string(), "tipo:video".into(), "fecha:semana".into()]));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
