//! Buscar with an empty box: the largest files of every local disk together (src/tabs/top.ts).
use alphadisk_lib::model::EntryRow;

/// The `n` largest of several lists (each one a disk's largest files), from the heaviest.
pub fn merge_top(pages: Vec<Vec<EntryRow>>, n: usize) -> Vec<EntryRow> {
    let mut all: Vec<EntryRow> = pages.into_iter().flatten().collect();
    all.sort_by(|a, b| b.alloc.cmp(&a.alloc));
    all.truncate(n);
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(volume: &str, name: &str, alloc: u64) -> EntryRow {
        EntryRow { key: alloc, id: alloc as u32, name: name.into(), dir: volume.into(), is_dir: false, size: alloc, alloc, mtime: 0, cat: 9, volume: volume.into(), cloud: false, deleted: false }
    }
    fn names(v: &[EntryRow]) -> Vec<&str> {
        v.iter().map(|r| r.name.as_str()).collect()
    }

    #[test]
    fn the_largest_files_of_several_disks() {
        let c = vec![row("/", "a", 90), row("/", "b", 40), row("/", "c", 10)];
        let d = vec![row("/home", "x", 70), row("/home", "y", 50)];
        assert_eq!(names(&merge_top(vec![c, d], 100)), ["a", "x", "y", "b", "c"]);
    }

    #[test]
    fn cut_at_n() {
        let c = vec![row("/", "a", 90), row("/", "b", 40)];
        let d = vec![row("/home", "x", 70), row("/home", "y", 50)];
        assert_eq!(names(&merge_top(vec![c, d], 3)), ["a", "x", "y"]);
    }

    #[test]
    fn nothing_indexed_yet() {
        assert!(merge_top(vec![], 100).is_empty());
        assert!(merge_top(vec![vec![], vec![]], 100).is_empty());
    }
}
