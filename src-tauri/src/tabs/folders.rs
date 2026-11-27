//! «Carpetas»: one folder at a time, its children by subtree size, like WizTree's tree.
use crate::index::{DirTotals, EntryId, Index, ROOT};
use crate::query::Query;

/// A folder ready to show.
pub struct FolderView {
    pub id: EntryId,
    /// From the volume root down to `id`, each with its name (the root's is the volume's, `C:`).
    pub crumbs: Vec<(EntryId, String)>,
    /// Totals of the whole folder (not narrowed by the filter).
    pub totals: DirTotals,
    /// Children that pass the filter, largest first (a folder counts as its whole subtree).
    pub children: Vec<EntryId>,
}

/// Size a child counts for: the subtree for folders, its own allocation for files.
pub(crate) fn weight(idx: &Index, id: EntryId) -> u64 {
    if idx.is_dir(id) {
        idx.subtree_alloc(id)
    } else {
        idx.alloc(id)
    }
}

/// Keeps the entries of `ids` that pass `filter` as a list of files and folders does (Carpetas, Limpieza): a
/// file by the whole query; a folder by everything but `tipo:` (it has no type of its own) and, for `tipo:`,
/// by holding something of that type. A query with nothing in it keeps everything.
pub fn keep_matching(idx: &Index, ids: &mut Vec<EntryId>, filter: &Query) {
    if filter.is_empty() && !filter.has_excludes() {
        return;
    }
    let resolved = filter.resolve(idx);
    let mut no_cats = filter.clone();
    let cats = std::mem::take(&mut no_cats.cats);
    let mut buf = String::new();
    ids.retain(|&c| {
        if !idx.is_dir(c) {
            return filter.matches_with(idx, c, &resolved, &mut buf);
        }
        no_cats.matches_with(idx, c, &resolved, &mut buf) && (cats.is_empty() || cats.iter().any(|&k| idx.subtree(c).by_cat[k as usize] > 0))
    });
}

/// `id` when it is a live folder of `idx`; the root otherwise (never existed, deleted, a file).
pub(crate) fn live_folder(idx: &Index, id: Option<EntryId>) -> EntryId {
    id.filter(|&i| (i as usize) < idx.len() && idx.is_live(i) && idx.is_dir(i)).unwrap_or(ROOT)
}

/// From the volume root down to `id`, each with its name. The root is named as its path (`C:`, `/home`, and `/` for
/// the Unix root, whose own name is empty).
pub(crate) fn crumbs(idx: &Index, id: EntryId) -> Vec<(EntryId, String)> {
    let mut crumbs = Vec::new();
    let mut cur = id;
    for _ in 0..4096 {
        crumbs.push((cur, if cur == ROOT { idx.path(ROOT) } else { idx.name(cur).to_string() }));
        if cur == ROOT {
            break;
        }
        cur = idx.parent(cur);
    }
    crumbs.reverse();
    crumbs
}

/// Folder `id` of `idx` with the children that pass `filter`. An id that is not a live folder (never
/// existed, deleted, a file) shows the root. A query with nothing in it keeps every child.
pub fn folder(idx: &Index, id: Option<EntryId>, filter: &Query) -> FolderView {
    let id = live_folder(idx, id);
    let crumbs = crumbs(idx, id);

    let mut children = idx.children(id);
    keep_matching(idx, &mut children, filter);
    children.sort_by(|&a, &b| weight(idx, b).cmp(&weight(idx, a)).then(a.cmp(&b)));

    FolderView { id, crumbs, totals: idx.subtree(id), children }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::query::{parse, Clock};
    use crate::testutil::fake_index;

    fn q(s: &str) -> Query {
        parse(s, &Clock { now: 1_795_629_600, utc_offset_secs: 0 })
    }

    fn names(idx: &Index, ids: &[EntryId]) -> Vec<String> {
        ids.iter().map(|&id| idx.name(id).to_string()).collect()
    }

    fn sample() -> Index {
        fake_index(&[
            ("C:\\a\\x1.bin", 300, 0),
            ("C:\\a\\x2.bin", 300, 0),
            ("C:\\b\\y.mp4", 500, 0),
            ("C:\\b\\deep\\z.txt", 40, 0),
            ("C:\\solo.zip", 545, 0),
            ("C:\\tiny.txt", 1, 0),
        ])
    }

    #[test]
    fn children_sorted_by_subtree() {
        let idx = sample();
        let v = folder(&idx, None, &q(""));
        assert_eq!(v.id, ROOT);
        // a = 600, solo.zip = 545, b = 540 (500 plus the 40 inside deep), tiny.txt = 1.
        assert_eq!(names(&idx, &v.children), ["a", "solo.zip", "b", "tiny.txt"]);
        assert_eq!(v.totals.alloc, 1686);
        let b = idx.find_path("C:\\b").unwrap();
        let v = folder(&idx, Some(b), &q(""));
        assert_eq!(names(&idx, &v.children), ["y.mp4", "deep"]);
        assert_eq!(v.totals.alloc, 540);
    }

    #[test]
    fn the_unix_root_crumb_is_named_slash() {
        // The root of `/` has an empty name: its crumb must still say where it is (and be clickable).
        let idx = crate::testutil::fake_index_at("/", &[("/home/a.txt", 5, 0)]);
        let home = idx.find_path("/home").unwrap();
        let names: Vec<String> = crumbs(&idx, home).into_iter().map(|(_, n)| n).collect();
        assert_eq!(names, ["/", "home"]);
    }

    #[test]
    fn crumbs_from_root() {
        let idx = sample();
        let deep = idx.find_path("C:\\b\\deep").unwrap();
        let v = folder(&idx, Some(deep), &q(""));
        let c: Vec<&str> = v.crumbs.iter().map(|(_, n)| n.as_str()).collect();
        assert_eq!(c, ["C:", "b", "deep"]);
        assert_eq!(v.crumbs[0].0, ROOT);
        assert_eq!(v.crumbs[2].0, deep);
    }

    #[test]
    fn filter_narrows_children() {
        let idx = sample();
        let v = folder(&idx, None, &q("tiny"));
        assert_eq!(names(&idx, &v.children), ["tiny.txt"]);
        // Totals still describe the whole folder.
        assert_eq!(v.totals.alloc, 1686);
        // A type keeps the folders that hold something of it.
        let v = folder(&idx, None, &q("tipo:video"));
        assert_eq!(names(&idx, &v.children), ["b"]);
        // Only an exclusion still filters.
        let v = folder(&idx, None, &q("-solo"));
        assert_eq!(names(&idx, &v.children), ["a", "b", "tiny.txt"]);
    }

    #[test]
    fn deleted_id_falls_back_to_root() {
        let mut idx = sample();
        let a = idx.find_path("C:\\a").unwrap();
        idx.remove(a);
        assert_eq!(folder(&idx, Some(a), &q("")).id, ROOT);
        assert_eq!(folder(&idx, Some(9_999), &q("")).id, ROOT);
        // A file is not a folder either.
        let f = idx.find_path("C:\\tiny.txt").unwrap();
        assert_eq!(folder(&idx, Some(f), &q("")).id, ROOT);
    }
}
