//! «Mapa»: the tree of a folder cut to a few thousand blocks, the heaviest first, for the treemap the window
//! lays out and draws. What is too small to see goes into one «resto» block per folder.
use crate::index::{DirTotals, EntryId, Index, ROOT};
use crate::tabs::folders::{crumbs, live_folder, weight};
use serde::Serialize;
use std::collections::BinaryHeap;

/// A block smaller than this part of the folder shown (1/200.000: a couple of pixels in a full window) goes into
/// its folder's «resto».
const MIN_SHARE: u64 = 200_000;

/// A block of the map. Node 0 is the folder shown (`parent` -1); a parent always comes before its children.
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MapNode {
    /// `None` for a «resto» block.
    pub id: Option<EntryId>,
    /// Position of the parent in the node list.
    pub parent: i32,
    pub name: String,
    /// Folders: the whole subtree.
    pub alloc: u64,
    /// Category id (folders: the dominant one of their subtree).
    pub cat: u8,
    pub is_dir: bool,
    /// «Resto»: how many entries it stands for.
    pub rest: u32,
}

/// The folder shown, its path from the root, its totals and its blocks.
pub struct MapView {
    pub id: EntryId,
    pub crumbs: Vec<(EntryId, String)>,
    pub totals: DirTotals,
    pub nodes: Vec<MapNode>,
}

/// The tree under folder `id` (the root when it is not a live folder), in at most `max_nodes` blocks.
///
/// The heaviest folder is opened first. Its children go from the largest; the ones of at least 1/200.000 of the
/// folder shown get a block while there is room, and the rest of them become one «resto» block. It stops when
/// fewer than two blocks are left.
pub fn treemap(idx: &Index, id: Option<EntryId>, max_nodes: usize) -> MapView {
    let id = live_folder(idx, id);
    let totals = idx.subtree(id);
    let min = (totals.alloc / MIN_SHARE).max(1);
    // The root is named as its path (`C:`, `/`), like its row.
    let name = if id == ROOT { idx.path(ROOT) } else { idx.name(id).to_string() };
    let mut nodes = vec![MapNode { id: Some(id), parent: -1, name, alloc: totals.alloc, cat: dominant(&totals).unwrap_or(9), is_dir: true, rest: 0 }];

    // Folders still to open, the heaviest on top: (size, position in `nodes`, id).
    let mut open: BinaryHeap<(u64, usize, EntryId)> = BinaryHeap::new();
    open.push((totals.alloc, 0, id));
    while let Some((_, at, dir)) = open.pop() {
        let room = max_nodes.saturating_sub(nodes.len());
        if room < 2 {
            break;
        }
        let mut kids: Vec<(u64, EntryId)> = idx.children(dir).into_iter().map(|c| (weight(idx, c), c)).collect();
        kids.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        let big = kids.iter().take_while(|k| k.0 >= min).count();
        // Everything fits: no «resto». Otherwise one place is kept for it.
        let take = if big == kids.len() && big <= room { big } else { big.min(room - 1) };
        for &(w, c) in &kids[..take] {
            let is_dir = idx.is_dir(c);
            let cat = if is_dir { dominant(&idx.subtree(c)).unwrap_or(idx.category(c) as u8) } else { idx.category(c) as u8 };
            nodes.push(MapNode { id: Some(c), parent: at as i32, name: idx.name(c).to_string(), alloc: w, cat, is_dir, rest: 0 });
            if is_dir && w > 0 {
                open.push((w, nodes.len() - 1, c));
            }
        }
        let rest = &kids[take..];
        if !rest.is_empty() {
            let alloc = rest.iter().map(|k| k.0).sum();
            nodes.push(MapNode { id: None, parent: at as i32, name: String::new(), alloc, cat: 9, is_dir: false, rest: rest.len() as u32 });
        }
    }
    MapView { id, crumbs: crumbs(idx, id), totals, nodes }
}

/// The category a folder holds most bytes of, when it holds any.
fn dominant(t: &DirTotals) -> Option<u8> {
    t.by_cat.iter().enumerate().filter(|(_, &b)| b > 0).max_by_key(|(_, &b)| b).map(|(i, _)| i as u8)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::{Flags, NewEntry};
    use crate::testutil::fake_index;

    fn sample() -> Index {
        let mut files: Vec<(String, u64, i64)> = vec![
            ("C:\\a\\x1.bin".into(), 300, 0),
            ("C:\\a\\x2.bin".into(), 300, 0),
            ("C:\\b\\y.mp4".into(), 500, 0),
            ("C:\\b\\deep\\z.txt".into(), 40, 0),
            ("C:\\solo.zip".into(), 545, 0),
        ];
        // Many small files in one folder, so the cap has something to cut.
        for i in 0..300 {
            files.push((format!("C:\\muchos\\f{i}.txt"), 10 + i as u64, 0));
        }
        let refs: Vec<(&str, u64, i64)> = files.iter().map(|(p, s, m)| (p.as_str(), *s, *m)).collect();
        fake_index(&refs)
    }

    /// Every opened folder: its children plus its «resto» add up to its size.
    fn assert_sums(v: &MapView) {
        for (i, n) in v.nodes.iter().enumerate() {
            let kids: Vec<&MapNode> = v.nodes.iter().filter(|k| k.parent == i as i32).collect();
            if !kids.is_empty() {
                assert_eq!(kids.iter().map(|k| k.alloc).sum::<u64>(), n.alloc, "children of {}", n.name);
            }
        }
    }

    #[test]
    fn the_whole_tree_when_it_fits() {
        let idx = sample();
        let v = treemap(&idx, None, 4000);
        assert_eq!(v.id, ROOT);
        assert_eq!(v.nodes[0].parent, -1);
        assert_eq!(v.nodes[0].alloc, idx.subtree(ROOT).alloc);
        // Root, a, b, deep, muchos and the 300 files, solo.zip, x1, x2, y.mp4, z.txt: no «resto».
        assert_eq!(v.nodes.len(), 1 + 4 + 300 + 5);
        assert!(v.nodes.iter().all(|n| n.id.is_some()));
        // The children of the root, from the largest.
        let top: Vec<&str> = v.nodes.iter().filter(|n| n.parent == 0).map(|n| n.name.as_str()).collect();
        assert_eq!(top, ["muchos", "a", "solo.zip", "b"]);
        assert_sums(&v);
        // Parents come first.
        assert!(v.nodes.iter().enumerate().skip(1).all(|(i, n)| (n.parent as usize) < i));
    }

    #[test]
    fn respects_max_nodes_and_keeps_the_sums() {
        let idx = sample();
        for max in [2, 3, 10, 50, 120] {
            let v = treemap(&idx, None, max);
            assert!(v.nodes.len() <= max, "{} nodes for a cap of {max}", v.nodes.len());
            assert_sums(&v);
        }
        let v = treemap(&idx, None, 50);
        let rest: Vec<&MapNode> = v.nodes.iter().filter(|n| n.id.is_none()).collect();
        assert!(!rest.is_empty());
        assert!(rest.iter().all(|r| r.rest > 0 && !r.is_dir));
    }

    #[test]
    fn a_folder_and_its_crumbs() {
        let idx = sample();
        let b = idx.find_path("C:\\b").unwrap();
        let v = treemap(&idx, Some(b), 4000);
        assert_eq!(v.id, b);
        assert_eq!(v.crumbs.iter().map(|(_, n)| n.as_str()).collect::<Vec<_>>(), ["C:", "b"]);
        assert_eq!(v.nodes[0].name, "b");
        assert_eq!(v.nodes.iter().skip(1).map(|n| n.name.as_str()).collect::<Vec<_>>(), ["y.mp4", "deep", "z.txt"]);
        // A folder takes the category it holds most of (video here); a file its own.
        assert_eq!(v.nodes[0].cat, idx.category(idx.find_path("C:\\b\\y.mp4").unwrap()) as u8);
        assert!(v.nodes[2].is_dir && !v.nodes[1].is_dir);
    }

    #[test]
    fn an_empty_folder_is_just_itself() {
        let idx = fake_index(&[]);
        let v = treemap(&idx, None, 4000);
        assert_eq!(v.nodes.len(), 1);
        assert_eq!(v.nodes[0].alloc, 0);
        let mut idx = crate::index::Index::new("C:");
        let empty = idx.add(NewEntry { parent: ROOT, name: "vacia", size: 0, alloc: 0, mtime: 0, flags: Flags(Flags::DIR) });
        idx.finalize();
        let v = treemap(&idx, Some(empty), 4000);
        assert_eq!((v.id, v.nodes.len()), (empty, 1));
    }

    #[test]
    fn a_file_or_a_gone_id_shows_the_root() {
        let idx = sample();
        let f = idx.find_path("C:\\solo.zip").unwrap();
        assert_eq!(treemap(&idx, Some(f), 4000).id, ROOT);
        assert_eq!(treemap(&idx, Some(99_999), 4000).id, ROOT);
    }
}
