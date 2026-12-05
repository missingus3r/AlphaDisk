//! `--measure-queries <file>`, only for scripts/measure-gpui.mjs: the queries both apps (Tauri and gpui-app/) type
//! into the search box, one every 2 s, once the script creates the file (when the rest phase ends).
use std::path::Path;

pub const ARG: &str = "--measure-queries";

/// The queries of the file: one per line, trimmed, blank lines skipped. `None` while the file does not exist.
pub fn read_queries(path: &Path) -> Option<Vec<String>> {
    let text = std::fs::read_to_string(path).ok()?;
    Some(text.lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect())
}

/// For the window: `None` without the argument (nothing to do, stop asking); `Some([])` while its file does not
/// exist yet; `Some(queries)` once it does.
pub fn queries_for(args: &[String]) -> Option<Vec<String>> {
    let path = crate::elevation::arg_value(args, ARG)?;
    Some(read_queries(Path::new(&path)).unwrap_or_default())
}

/// Notes that `q` was typed into the box: one line in `<file>.typed`, so the script can check every query of the
/// search phase really ran. Without the argument it does nothing.
pub fn note_typed(args: &[String], q: &str) {
    use std::io::Write;
    let Some(path) = crate::elevation::arg_value(args, ARG) else { return };
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(format!("{path}.typed")) {
        let _ = writeln!(f, "{q}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_query_per_line_without_blanks() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("q.txt");
        assert_eq!(read_queries(&f), None, "no file yet");
        std::fs::write(&f, "a\n\n  tipo:video  \r\nfecha:semana\n").unwrap();
        assert_eq!(read_queries(&f), Some(vec!["a".to_string(), "tipo:video".into(), "fecha:semana".into()]));
    }

    #[test]
    fn without_the_argument_there_is_nothing_to_wait_for() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("q.txt");
        let args = vec![ARG.to_string(), f.to_string_lossy().into_owned()];
        assert_eq!(queries_for(&[]), None);
        assert_eq!(queries_for(&args), Some(vec![]), "the file is not there yet: keep asking");
        std::fs::write(&f, "x\n").unwrap();
        assert_eq!(queries_for(&args), Some(vec!["x".to_string()]));
    }

    #[test]
    fn typed_queries_are_noted_next_to_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("q.txt");
        let args = vec![ARG.to_string(), f.to_string_lossy().into_owned()];
        note_typed(&args, "a");
        note_typed(&args, "tipo:video");
        note_typed(&[], "ignored");
        assert_eq!(std::fs::read_to_string(dir.path().join("q.txt.typed")).unwrap(), "a\ntipo:video\n");
    }
}
