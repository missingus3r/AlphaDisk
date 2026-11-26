//! Live changes in fast (MFT) mode: a changed FILE record, as NTFS has it now, against the entries the
//! index holds for that record.
//!
//! `reconcile` is the only path for every kind of change: creations, deletions, renames and moves, size
//! and date changes, and hard links added or removed. Ids are never reused: a deleted name is a tombstone,
//! and a new file (or a record taken over by a new file) gets new ids. A renamed or moved name keeps its id.
use crate::index::mft::{entry_flags, RawRecord, BADCLUS_RECORD, ROOT_RECORD};
use crate::index::{EntryId, Flags, Index, NewEntry, ROOT};

/// The entry bits that come from the file's attributes.
const ATTR_BITS: u8 = Flags::HIDDEN | Flags::SYSTEM | Flags::REPARSE;

/// One changed FILE record.
#[derive(Clone, Debug)]
pub struct Fresh {
    pub record: u64,
    /// A delete of the record's file was seen: its old entries go even if the record is in use again (by a
    /// new file, which then gets new ids).
    pub died: bool,
    /// The record with what its extension records hold merged in; `None` when it is not in use.
    pub rec: Option<RawRecord>,
}

/// Brings the entries of `record` in line with `fresh` (`None`: the record is not in use). Returns whether
/// the index changed.
pub fn reconcile(idx: &mut Index, record: u64, fresh: Option<&RawRecord>) -> bool {
    reconcile_into(idx, record, fresh, &mut Vec::new())
}

/// Applies a batch of changed records. Returns whether the index changed, and the parent records the index
/// has no folder for: the names inside them went under the root until those folders are read.
///
/// Order: records whose old file died lose their entries first (the new file gets new ids); then the
/// records in use, each once the folders of its names are known, so folders created in the same batch come
/// before their files (whatever is left goes in anyway, under the root where a folder is missing); deletions
/// last, so a file moved out of a folder that was then deleted keeps its entry.
pub fn apply_batch(idx: &mut Index, batch: &[Fresh]) -> (bool, Vec<u64>) {
    let mut changed = false;
    let mut missing = Vec::new();
    for f in batch.iter().filter(|f| f.died && f.rec.is_some()) {
        changed |= reconcile(idx, f.record, None);
    }
    let mut pending: Vec<(u64, &RawRecord)> = batch.iter().filter_map(|f| f.rec.as_ref().map(|r| (f.record, r))).collect();
    loop {
        let before = pending.len();
        pending.retain(|&(record, r)| {
            if !parents_known(idx, r) {
                return true;
            }
            changed |= reconcile_into(idx, record, Some(r), &mut missing);
            false
        });
        if pending.is_empty() || pending.len() == before {
            break;
        }
    }
    for (record, r) in pending {
        changed |= reconcile_into(idx, record, Some(r), &mut missing);
    }
    for f in batch.iter().filter(|f| f.rec.is_none()) {
        changed |= reconcile(idx, f.record, None);
    }
    missing.sort_unstable();
    missing.dedup();
    (changed, missing)
}

/// The folder entry standing for a parent record (the root's record is the root); `None` when the index has
/// no live folder for it.
fn parent_entry(idx: &Index, record: u64) -> Option<EntryId> {
    if record == ROOT_RECORD {
        return Some(ROOT);
    }
    idx.entries_for_record(record).into_iter().find(|&e| idx.is_dir(e))
}

fn parents_known(idx: &Index, r: &RawRecord) -> bool {
    r.names.iter().all(|n| parent_entry(idx, n.parent_record).is_some())
}

/// `reconcile`, noting in `missing` the parent records that have no folder in the index.
fn reconcile_into(idx: &mut Index, record: u64, fresh: Option<&RawRecord>, missing: &mut Vec<u64>) -> bool {
    if record == ROOT_RECORD {
        return false;
    }
    let mut old = idx.entries_for_record(record);
    // Only a base record in use with a name is a file or folder to show.
    let Some(f) = fresh.filter(|r| r.in_use && r.base.is_none() && !r.names.is_empty()) else {
        for &id in &old {
            idx.remove(id);
        }
        return !old.is_empty();
    };
    let mut changed = false;
    // A file that is a folder now, or the other way round: another thing holds the record.
    if old.iter().any(|&id| idx.is_dir(id) != f.is_dir) {
        for &id in &old {
            idx.remove(id);
        }
        old.clear();
        changed = true;
    }
    let alloc = if record == BADCLUS_RECORD { 0 } else { f.alloc };
    let bits = entry_flags(f);
    // The names the record has now, each once: (folder, name).
    let mut want: Vec<(EntryId, &str)> = Vec::new();
    for n in &f.names {
        let parent = parent_entry(idx, n.parent_record).unwrap_or_else(|| {
            missing.push(n.parent_record);
            ROOT
        });
        if !want.contains(&(parent, n.name.as_str())) {
            want.push((parent, &n.name));
        }
    }
    let mut slot: Vec<Option<EntryId>> = vec![None; want.len()];
    let mut spare = old;
    // Names that stayed.
    for (i, &(p, n)) in want.iter().enumerate() {
        if let Some(k) = spare.iter().position(|&id| idx.parent(id) == p && idx.name(id) == n) {
            slot[i] = Some(spare.remove(k));
        }
    }
    // Renamed or moved: the old entries left take the new names, in order. (A folder moved into itself is
    // refused by the index and stays where it was.)
    for (i, &(p, n)) in want.iter().enumerate() {
        if slot[i].is_none() && !spare.is_empty() {
            let id = spare.remove(0);
            idx.rename(id, p, n);
            slot[i] = Some(id);
            changed = true;
        }
    }
    // Names that went away.
    for id in spare {
        idx.remove(id);
        changed = true;
    }
    // New names: further hard links do not count in the totals.
    let mut counted = slot.iter().flatten().any(|&id| !idx.flags(id).has(Flags::LINK_SECONDARY));
    for (i, &(p, n)) in want.iter().enumerate() {
        if slot[i].is_some() {
            continue;
        }
        let secondary = counted && !f.is_dir;
        let flags = Flags(bits | if secondary { Flags::LINK_SECONDARY } else { 0 });
        let id = idx.insert(NewEntry { parent: p, name: n, size: f.size, alloc, mtime: f.mtime, flags });
        idx.set_record(id, record);
        slot[i] = Some(id);
        counted = true;
        changed = true;
    }
    let ids: Vec<EntryId> = slot.into_iter().flatten().collect();
    // Size, allocation, date and attributes on every name.
    for &id in &ids {
        let stale = if idx.is_dir(id) {
            idx.mtime(id) != f.mtime
        } else {
            idx.size(id) != f.size || idx.alloc(id) != alloc || idx.mtime(id) != f.mtime
        };
        if stale {
            idx.update_size(id, f.size, alloc, f.mtime);
            changed = true;
        }
        if idx.flags(id).0 & ATTR_BITS != bits & ATTR_BITS {
            idx.set_attributes(id, bits);
            changed = true;
        }
    }
    // A file counts once: its first counted name stays so, or else its first name.
    if !f.is_dir {
        if let Some(lead) = ids.iter().copied().find(|&id| !idx.flags(id).has(Flags::LINK_SECONDARY)).or(ids.first().copied()) {
            for &id in &ids {
                if idx.flags(id).has(Flags::LINK_SECONDARY) != (id != lead) {
                    idx.set_link_secondary(id, id != lead);
                    changed = true;
                }
            }
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::mft::FileName;
    use crate::index::{EntryId, Flags, ROOT};
    use crate::model::Category;
    use crate::testutil::fake_index;

    const T: i64 = 1_795_564_800;

    fn rec(number: u64, names: &[(u64, &str)], size: u64, alloc: u64) -> RawRecord {
        RawRecord {
            number,
            seq: 1,
            base: None,
            in_use: true,
            is_dir: false,
            names: names
                .iter()
                .map(|&(p, n)| FileName { parent_record: p, parent_seq: 1, name: n.to_string(), namespace: 1 })
                .collect(),
            size,
            alloc,
            mtime: T,
            attributes: 0x20,
            data_runs: vec![],
            attr_list_refs: vec![],
            attr_list_runs: None,
            lost_runs: false,
        }
    }
    fn dir(number: u64, parent: u64, name: &str) -> RawRecord {
        RawRecord { is_dir: true, attributes: 0x10, ..rec(number, &[(parent, name)], 0, 0) }
    }
    fn at(idx: &Index, p: &str) -> EntryId {
        idx.find_path(p).unwrap_or_else(|| panic!("missing {p}"))
    }
    fn fresh(rec: RawRecord) -> Fresh {
        Fresh { record: rec.number, died: false, rec: Some(rec) }
    }
    fn gone(record: u64) -> Fresh {
        Fresh { record, died: false, rec: None }
    }

    /// `C:\docs\a.txt` (record 40, 1000 bytes), `C:\docs\b.mp4` (41, 5000), `C:\fotos\x.jpg` (42, 2000), the
    /// folders `docs` (30) and `fotos` (31), and the root (5). Allocation = size.
    fn volume() -> Index {
        let mut idx = fake_index(&[("C:\\docs\\a.txt", 1000, T), ("C:\\docs\\b.mp4", 5000, T), ("C:\\fotos\\x.jpg", 2000, T)]);
        idx.set_record(ROOT, 5);
        for (p, r) in [("C:\\docs", 30), ("C:\\fotos", 31), ("C:\\docs\\a.txt", 40), ("C:\\docs\\b.mp4", 41), ("C:\\fotos\\x.jpg", 42)] {
            let id = at(&idx, p);
            idx.set_record(id, r);
        }
        idx
    }

    #[test]
    fn reconcile_create() {
        let mut idx = volume();
        let docs = at(&idx, "C:\\docs");
        let n = idx.len();
        assert!(reconcile(&mut idx, 50, Some(&rec(50, &[(30, "nuevo.txt")], 1234, 4096))));
        let id = at(&idx, "C:\\docs\\nuevo.txt");
        assert_eq!(id as usize, n, "a new id");
        assert_eq!((idx.size(id), idx.alloc(id), idx.mtime(id)), (1234, 4096, T));
        assert_eq!((idx.record_of(id), idx.entries_for_record(50)), (Some(50), vec![id]));
        assert_eq!(idx.category(id), Category::Docs);
        assert!(!idx.flags(id).has(Flags::LINK_SECONDARY));
        assert_eq!((idx.subtree(docs).files, idx.subtree(docs).alloc), (3, 6000 + 4096));
        assert_eq!(idx.subtree(ROOT).files, 4);
        // The same record again changes nothing.
        let c = idx.change_count();
        assert!(!reconcile(&mut idx, 50, Some(&rec(50, &[(30, "nuevo.txt")], 1234, 4096))));
        assert_eq!((idx.change_count(), idx.len()), (c, n + 1));
        // A new folder at the root, and a file inside it.
        assert!(reconcile(&mut idx, 51, Some(&dir(51, 5, "nueva"))));
        assert!(reconcile(&mut idx, 52, Some(&RawRecord { attributes: 0x22, ..rec(52, &[(51, "clip.mp4")], 10, 4096) })));
        let (nueva, clip) = (at(&idx, "C:\\nueva"), at(&idx, "C:\\nueva\\clip.mp4"));
        assert!(idx.is_dir(nueva) && !idx.is_dir(clip));
        assert!(idx.flags(clip).has(Flags::HIDDEN));
        assert_eq!((idx.subtree(nueva).files, idx.subtree(nueva).by_cat[Category::Video as usize]), (1, 4096));
        assert_eq!(idx.subtree(ROOT).files, 5);
        // Records that are not in use, have no name or are extensions add nothing; neither does the root.
        let c = idx.change_count();
        assert!(!reconcile(&mut idx, 60, Some(&RawRecord { in_use: false, ..rec(60, &[(5, "x")], 1, 1) })));
        assert!(!reconcile(&mut idx, 61, Some(&rec(61, &[], 1, 1))));
        assert!(!reconcile(&mut idx, 62, Some(&RawRecord { base: Some(40), ..rec(62, &[(5, "y")], 1, 1) })));
        assert!(!reconcile(&mut idx, 5, Some(&dir(5, 5, "."))));
        assert_eq!(idx.change_count(), c);
    }

    #[test]
    fn reconcile_delete() {
        let mut idx = volume();
        let (docs, a) = (at(&idx, "C:\\docs"), at(&idx, "C:\\docs\\a.txt"));
        assert!(reconcile(&mut idx, 40, None));
        assert!(!idx.is_live(a) && idx.find_path("C:\\docs\\a.txt").is_none());
        assert_eq!(idx.name(a), "a.txt", "a tombstone keeps its name");
        assert_eq!((idx.subtree(docs).files, idx.subtree(docs).alloc), (1, 5000));
        assert!(idx.entries_for_record(40).is_empty());
        assert!(!reconcile(&mut idx, 40, None), "already gone");
        assert!(!reconcile(&mut idx, 999, None), "never known");
        // Not in use any more reads the same as gone.
        assert!(reconcile(&mut idx, 41, Some(&RawRecord { in_use: false, ..rec(41, &[(30, "b.mp4")], 5000, 5000) })));
        assert_eq!(idx.subtree(docs).files, 0);
        // A folder.
        let (fotos, x) = (at(&idx, "C:\\fotos"), at(&idx, "C:\\fotos\\x.jpg"));
        assert!(reconcile(&mut idx, 31, None));
        assert!(!idx.is_live(fotos) && !idx.is_live(x));
        assert_eq!((idx.subtree(ROOT).files, idx.subtree(ROOT).alloc), (0, 0));
    }

    #[test]
    fn reconcile_rename_moves_aggregates() {
        let mut idx = volume();
        let (docs, fotos, a, b) = (at(&idx, "C:\\docs"), at(&idx, "C:\\fotos"), at(&idx, "C:\\docs\\a.txt"), at(&idx, "C:\\docs\\b.mp4"));
        // A file renamed and moved: same id, new path, totals follow, category from the new name.
        assert!(reconcile(&mut idx, 40, Some(&rec(40, &[(31, "a.png")], 1000, 1000))));
        assert_eq!(at(&idx, "C:\\fotos\\a.png"), a);
        assert!(idx.find_path("C:\\docs\\a.txt").is_none());
        assert_eq!(idx.category(a), Category::Images);
        assert_eq!((idx.subtree(docs).alloc, idx.subtree(fotos).alloc), (5000, 3000));
        assert_eq!(idx.subtree(fotos).by_cat[Category::Images as usize], 3000);
        // Only the case changes.
        assert!(reconcile(&mut idx, 40, Some(&rec(40, &[(31, "A.png")], 1000, 1000))));
        assert_eq!(idx.name(a), "A.png");
        // A folder moved into another one takes its files along.
        assert!(reconcile(&mut idx, 30, Some(&dir(30, 31, "docs"))));
        assert_eq!(at(&idx, "C:\\fotos\\docs"), docs);
        assert_eq!(at(&idx, "C:\\fotos\\docs\\b.mp4"), b);
        assert_eq!((idx.subtree(fotos).files, idx.subtree(fotos).alloc), (3, 8000));
        assert_eq!((idx.subtree(ROOT).files, idx.subtree(ROOT).alloc), (3, 8000));
        assert_eq!(idx.children(ROOT), vec![fotos]);
    }

    #[test]
    fn reconcile_grow_updates_size() {
        let mut idx = volume();
        let (docs, b) = (at(&idx, "C:\\docs"), at(&idx, "C:\\docs\\b.mp4"));
        let grown = RawRecord { mtime: T + 60, ..rec(41, &[(30, "b.mp4")], 9000, 12288) };
        assert!(reconcile(&mut idx, 41, Some(&grown)));
        assert_eq!((idx.size(b), idx.alloc(b), idx.mtime(b)), (9000, 12288, T + 60));
        let t = idx.subtree(docs);
        assert_eq!((t.files, t.size, t.alloc, t.by_cat[Category::Video as usize]), (2, 10_000, 13_288, 12288));
        assert_eq!(idx.subtree(ROOT).alloc, 13_288 + 2000);
        assert!(!reconcile(&mut idx, 41, Some(&grown)), "nothing new");
        // $BadClus never takes space.
        let bad = idx.insert(crate::index::NewEntry { parent: ROOT, name: "$BadClus", size: 0, alloc: 0, mtime: T, flags: Flags(0) });
        idx.set_record(bad, 8);
        reconcile(&mut idx, 8, Some(&rec(8, &[(5, "$BadClus")], 0, 1 << 40)));
        assert_eq!(idx.alloc(bad), 0);
    }

    #[test]
    fn reconcile_hardlink_added() {
        let mut idx = volume();
        let (docs, fotos, a) = (at(&idx, "C:\\docs"), at(&idx, "C:\\fotos"), at(&idx, "C:\\docs\\a.txt"));
        // A second name: a secondary link, counted once.
        assert!(reconcile(&mut idx, 40, Some(&rec(40, &[(30, "a.txt"), (31, "link.txt")], 1000, 1000))));
        let link = at(&idx, "C:\\fotos\\link.txt");
        assert!(idx.flags(link).has(Flags::LINK_SECONDARY) && !idx.flags(a).has(Flags::LINK_SECONDARY));
        assert_eq!(idx.entries_for_record(40), vec![a, link]);
        assert_eq!((idx.size(link), idx.record_of(link)), (1000, Some(40)));
        assert_eq!((idx.subtree(ROOT).files, idx.subtree(ROOT).alloc), (3, 8000));
        assert_eq!((idx.subtree(docs).files, idx.subtree(fotos).files), (2, 1));
        // Growing shows on both names, still counted once.
        assert!(reconcile(&mut idx, 40, Some(&rec(40, &[(30, "a.txt"), (31, "link.txt")], 3000, 4096))));
        assert_eq!((idx.size(a), idx.size(link), idx.subtree(ROOT).alloc), (3000, 3000, 4096 + 7000));
        // The counted name goes: the other one counts now, in its own folder.
        assert!(reconcile(&mut idx, 40, Some(&rec(40, &[(31, "link.txt")], 3000, 4096))));
        assert!(!idx.is_live(a) && !idx.flags(link).has(Flags::LINK_SECONDARY));
        assert_eq!(idx.entries_for_record(40), vec![link]);
        assert_eq!((idx.subtree(docs).files, idx.subtree(docs).alloc), (1, 5000));
        assert_eq!((idx.subtree(fotos).files, idx.subtree(fotos).alloc), (2, 4096 + 2000));
        assert_eq!((idx.subtree(ROOT).files, idx.subtree(ROOT).alloc), (3, 4096 + 7000));
    }

    #[test]
    fn reconcile_kind_change_gives_new_ids() {
        let mut idx = volume();
        let a = at(&idx, "C:\\docs\\a.txt");
        // The record is a folder now, with the same name.
        assert!(reconcile(&mut idx, 40, Some(&dir(40, 30, "a.txt"))));
        let d = at(&idx, "C:\\docs\\a.txt");
        assert!(d != a && idx.is_dir(d) && !idx.is_live(a));
        assert_eq!(idx.subtree(at(&idx, "C:\\docs")).files, 1);
    }

    #[test]
    fn reconcile_batch_puts_new_folders_before_their_files() {
        let mut idx = volume();
        // Listed before their folders: a\b\f.txt, then b, then a.
        let batch = vec![fresh(rec(72, &[(71, "f.txt")], 7, 4096)), fresh(dir(71, 70, "b")), fresh(dir(70, 5, "a"))];
        let (changed, missing) = apply_batch(&mut idx, &batch);
        assert!(changed && missing.is_empty(), "{missing:?}");
        let f = at(&idx, "C:\\a\\b\\f.txt");
        assert_eq!(idx.subtree(at(&idx, "C:\\a")).files, 1);
        assert_eq!(idx.record_of(f), Some(72));
        assert!(idx.find_child(ROOT, "f.txt").is_none());
    }

    #[test]
    fn reconcile_batch_moves_files_out_before_their_folder_goes() {
        let mut idx = volume();
        let b = at(&idx, "C:\\docs\\b.mp4");
        // docs is deleted after b.mp4 moved to the root and a.txt was deleted; the folder comes first in the batch.
        let batch = vec![gone(30), gone(40), fresh(rec(41, &[(5, "b.mp4")], 5000, 5000))];
        let (changed, missing) = apply_batch(&mut idx, &batch);
        assert!(changed && missing.is_empty());
        assert_eq!(at(&idx, "C:\\b.mp4"), b, "the moved file keeps its id");
        assert!(idx.find_child(ROOT, "docs").is_none());
        assert_eq!((idx.subtree(ROOT).files, idx.subtree(ROOT).alloc), (2, 7000));
    }

    #[test]
    fn reconcile_batch_recreated_file_gets_a_new_id() {
        let mut idx = volume();
        let a = at(&idx, "C:\\docs\\a.txt");
        // Deleted, and its record taken by a new file with the same name.
        let batch = vec![Fresh { record: 40, died: true, rec: Some(RawRecord { seq: 2, ..rec(40, &[(30, "a.txt")], 10, 4096) }) }];
        assert!(apply_batch(&mut idx, &batch).0);
        let new = at(&idx, "C:\\docs\\a.txt");
        assert!(new != a && !idx.is_live(a));
        assert_eq!((idx.size(new), idx.entries_for_record(40)), (10, vec![new]));
        assert_eq!(idx.subtree(at(&idx, "C:\\docs")).alloc, 5000 + 4096);
        // A plain change of the same record keeps the new id.
        let batch = vec![fresh(RawRecord { seq: 2, ..rec(40, &[(30, "a.txt")], 20, 4096) })];
        assert!(apply_batch(&mut idx, &batch).0);
        assert_eq!(at(&idx, "C:\\docs\\a.txt"), new);
    }

    #[test]
    fn reconcile_batch_reports_missing_parents() {
        let mut idx = volume();
        // The folder of record 77 is not in the index: the file waits under the root.
        let child = fresh(rec(78, &[(77, "huerfano.txt")], 1, 4096));
        let (changed, missing) = apply_batch(&mut idx, std::slice::from_ref(&child));
        assert!(changed);
        assert_eq!(missing, vec![77]);
        let f = at(&idx, "C:\\huerfano.txt");
        // Once the folder is read, the file goes into it, keeping its id.
        let (_, missing) = apply_batch(&mut idx, &[fresh(dir(77, 31, "perdida")), child]);
        assert!(missing.is_empty());
        assert_eq!(at(&idx, "C:\\fotos\\perdida\\huerfano.txt"), f);
        assert_eq!(idx.subtree(at(&idx, "C:\\fotos")).files, 2);
    }
}
