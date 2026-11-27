//! «Grandes»: every file of a volume by allocated size, largest first.
use crate::index::{EntryId, Flags, Index, ROOT};
use crate::query::Query;
use rayon::prelude::*;

/// Ids of the live files that count in the totals (no folders, no secondary hard links), largest
/// allocation first; equal sizes keep id order.
pub fn sorted_files(idx: &Index) -> Vec<EntryId> {
    let mut keyed: Vec<(u64, EntryId)> = (1..idx.len() as u32)
        .into_par_iter()
        .filter(|&id| id != ROOT && idx.is_live(id) && !idx.is_dir(id) && !idx.flags(id).has(Flags::LINK_SECONDARY))
        .map(|id| (idx.alloc(id), id))
        .collect();
    keyed.par_sort_unstable_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    keyed.into_iter().map(|(_, id)| id).collect()
}

/// The `n` first ids of `sorted_files` (same files, same order) without sorting every file: each thread keeps only
/// its `n` largest. Buscar asks for its top 100 every time the disk changes; sorting 4 M files each time would not do.
pub fn top_files(idx: &Index, n: usize) -> Vec<EntryId> {
    use std::cmp::Reverse;
    use std::collections::BinaryHeap;
    if n == 0 {
        return Vec::new();
    }
    // Largest first, then the smaller id: `Reverse` puts the worst kept entry on top of each min-heap.
    type Key = (u64, Reverse<EntryId>);
    let keep = |mut heap: BinaryHeap<Reverse<Key>>, k: Key| {
        if heap.len() < n {
            heap.push(Reverse(k));
        } else if heap.peek().is_some_and(|w| k > w.0) {
            heap.pop();
            heap.push(Reverse(k));
        }
        heap
    };
    let heap = (1..idx.len() as u32)
        .into_par_iter()
        .filter(|&id| id != ROOT && idx.is_live(id) && !idx.is_dir(id) && !idx.flags(id).has(Flags::LINK_SECONDARY))
        .fold(BinaryHeap::new, |h, id| keep(h, (idx.alloc(id), Reverse(id))))
        .reduce(BinaryHeap::new, |a, b| b.into_iter().fold(a, |h, Reverse(k)| keep(h, k)));
    let mut keys: Vec<Key> = heap.into_iter().map(|Reverse(k)| k).collect();
    keys.sort_unstable_by(|a, b| b.cmp(a));
    keys.into_iter().map(|(_, Reverse(id))| id).collect()
}

/// One page of `sorted` that matches `filter`: the number of matches and the ids `offset..offset+limit`.
/// A query with nothing in it matches every file.
pub fn page_of(idx: &Index, sorted: &[EntryId], filter: &Query, offset: usize, limit: usize) -> (u64, Vec<EntryId>) {
    let slice = |ids: &[EntryId]| ids[offset.min(ids.len())..offset.saturating_add(limit).min(ids.len())].to_vec();
    if filter.is_empty() && !filter.has_excludes() {
        return (sorted.len() as u64, slice(sorted));
    }
    let resolved = filter.resolve(idx);
    let hits: Vec<EntryId> = sorted.par_iter().copied().map_init(String::new, |buf, id| filter.matches_with(idx, id, &resolved, buf).then_some(id)).flatten().collect();
    (hits.len() as u64, slice(&hits))
}

/// The files matching `filter`, largest first: `(total, ids offset..offset+limit)`. The engine keeps the
/// sorted ids in a `TabCache` instead of sorting on every call.
pub fn large(idx: &Index, filter: &Query, offset: usize, limit: usize) -> (u64, Vec<EntryId>) {
    page_of(idx, &sorted_files(idx), filter, offset, limit)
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

    #[test]
    fn large_sorted_desc_files_only() {
        let mut idx = fake_index(&[("C:\\d\\small.txt", 10, 0), ("C:\\d\\big.bin", 900, 0), ("C:\\mid.mp4", 500, 0), ("C:\\gone.bin", 9999, 0), ("C:\\link.bin", 7000, 0)]);
        let gone = idx.find_path("C:\\gone.bin").unwrap();
        idx.remove(gone);
        let link = idx.find_path("C:\\link.bin").unwrap();
        idx.set_link_secondary(link, true);
        let (total, ids) = large(&idx, &q(""), 0, 100);
        assert_eq!(total, 3);
        assert_eq!(names(&idx, &ids), ["big.bin", "mid.mp4", "small.txt"]);
        // Paging.
        let (total, ids) = large(&idx, &q(""), 1, 1);
        assert_eq!((total, names(&idx, &ids)), (3, vec!["mid.mp4".to_string()]));
        assert!(large(&idx, &q(""), 10, 5).1.is_empty());
    }

    #[test]
    fn top_files_are_the_head_of_the_sorted_list() {
        let mut files: Vec<(String, u64, i64)> = (0..500).map(|i| (format!("C:\\d{}\\f{i}.bin", i % 7), (i * 37 % 211) as u64, 0)).collect();
        files.push(("C:\\gone.bin".into(), 9999, 0));
        files.push(("C:\\link.bin".into(), 7000, 0));
        let refs: Vec<(&str, u64, i64)> = files.iter().map(|(p, s, m)| (p.as_str(), *s, *m)).collect();
        let mut idx = fake_index(&refs);
        idx.remove(idx.find_path("C:\\gone.bin").unwrap());
        let link = idx.find_path("C:\\link.bin").unwrap();
        idx.set_link_secondary(link, true);
        let sorted = sorted_files(&idx);
        // Same files and the same order (ties by id), without sorting everything.
        assert_eq!(top_files(&idx, 100), sorted[..100].to_vec());
        assert_eq!(top_files(&idx, 10_000), sorted);
        assert!(top_files(&idx, 0).is_empty());
    }

    #[test]
    fn large_applies_filter() {
        let idx = fake_index(&[("C:\\a\\x.mp4", 300, 0), ("C:\\a\\y.png", 800, 0), ("C:\\b\\z.mp4", 100, 0), ("C:\\b\\w.mp4", 50, 0)]);
        let (total, ids) = large(&idx, &q("ext:mp4"), 0, 10);
        assert_eq!((total, names(&idx, &ids)), (3, vec!["x.mp4".to_string(), "z.mp4".into(), "w.mp4".into()]));
        let (total, ids) = large(&idx, &q("tipo:imagenes"), 0, 10);
        assert_eq!((total, names(&idx, &ids)), (1, vec!["y.png".to_string()]));
        // Only an exclusion still filters.
        let (total, _) = large(&idx, &q("-mp4"), 0, 10);
        assert_eq!(total, 1);
    }
}
