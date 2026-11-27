use super::*;
use crate::model::Category;
use crate::query::{parse, Clock};
use crate::testutil::{fake_index, realistic_index};
use std::borrow::Cow;

fn name_state(idx: &Index, id: EntryId) -> u8 {
    idx.cat[id as usize] & NAME_BITS
}

#[test]
fn lowercase_states_by_name() {
    let cases = [
        ("readme.txt", NAME_SAME),
        ("README.TXT", NAME_FOLD),
        ("Año.txt", NAME_FOLD),
        ("ÑANDÚ.txt", NAME_COPY),
        ("ÁRBOL.txt", NAME_COPY),
        ("İstanbul.txt", NAME_COPY_LEN),
        ("ẞ.txt", NAME_COPY_LEN),
    ];
    let mut idx = Index::new("C:");
    let mut ids = Vec::new();
    for (name, state) in cases {
        let lower = name.to_lowercase();
        let before = idx.arena.len();
        let id = idx.add(NewEntry { parent: ROOT, name, size: 1, alloc: 1, mtime: 0, flags: Flags(0) });
        let grew = idx.arena.len() - before;
        let want = if matches!(state, NAME_SAME | NAME_FOLD) { name.len() } else { name.len() + lower.len() };
        assert_eq!(grew, want, "{name}: arena growth");
        ids.push(id);
    }
    assert_eq!("İstanbul.txt".to_lowercase().len(), "İstanbul.txt".len() + 1);
    assert_eq!("ẞ.txt".to_lowercase().len(), "ẞ.txt".len() - 1);
    idx.finalize();
    let mut buf = String::new();
    for ((name, state), id) in cases.into_iter().zip(ids) {
        let lower = name.to_lowercase();
        assert_eq!(name_state(&idx, id), state, "{name}: state");
        assert_eq!(idx.name(id), name);
        assert_eq!(idx.name_lower(id), lower, "{name}: name_lower");
        assert_eq!(matches!(idx.name_lower(id), Cow::Borrowed(_)), state != NAME_FOLD, "{name}: borrowed unless folded");
        assert_eq!(idx.lower_into(id, &mut buf), lower, "{name}: lower_into");
        assert!(idx.lower_eq(id, &lower), "{name}: lower_eq");
        assert!(!idx.lower_eq(id, &lower[..lower.len() - 1]), "{name}: lower_eq of a shorter name");
        let head: String = lower.chars().take(2).collect();
        assert!(idx.lower_starts_with(id, &head), "{name}: lower_starts_with {head:?}");
        assert!(idx.lower_ends_with(id, ".txt"), "{name}: lower_ends_with");
        assert!(!idx.lower_ends_with(id, ".pdf"), "{name}: not .pdf");
        assert_eq!(idx.ext(id), "txt", "{name}: ext");
        assert_eq!(idx.category(id), Category::Docs, "{name}: category");
        assert_eq!(idx.low_len.contains_key(&id), state == NAME_COPY_LEN, "{name}: low_len");
    }
}

#[test]
fn names_change_state_on_rename() {
    let clock = Clock { now: 1_795_629_600, utc_offset_secs: 0 };
    let mut idx = fake_index(&[("C:\\d\\foto.jpg", 10, 0), ("C:\\d\\b.txt", 5, 0)]);
    let d = idx.find_path("C:\\d").unwrap();
    let id = idx.find_path("C:\\d\\foto.jpg").unwrap();
    let b = idx.find_path("C:\\d\\b.txt").unwrap();
    let check = |idx: &Index, id: EntryId, name: &str, state: u8| {
        let lower = name.to_lowercase();
        assert_eq!(idx.name(id), name);
        assert_eq!(name_state(idx, id), state, "{name}: state");
        assert_eq!(idx.name_lower(id), lower, "{name}: name_lower");
        assert!(parse(name, &clock).matches(idx, id), "{name}: found by its own name");
        assert_eq!(idx.cmp_lower(id, idx, b), lower.as_str().cmp("b.txt"), "{name} vs b.txt");
        assert_eq!(idx.cmp_lower(b, idx, id), "b.txt".cmp(lower.as_str()), "b.txt vs {name}");
        assert_eq!(idx.low_len.contains_key(&id), state == NAME_COPY_LEN, "{name}: low_len");
        assert_eq!(idx.category(id), Category::Images, "{name}: category");
    };
    check(&idx, id, "foto.jpg", NAME_SAME);
    for (name, state) in [("FOTO.JPG", NAME_FOLD), ("Ñandú.jpg", NAME_COPY), ("İstanbul.jpg", NAME_COPY_LEN), ("foto.jpg", NAME_SAME)] {
        idx.rename(id, d, name);
        check(&idx, id, name, state);
        assert_eq!(idx.subtree(d).by_cat[Category::Images as usize], 10, "{name}: totals");
    }
    idx.rename(id, d, "İstanbul.jpg");
    let new = idx.insert(NewEntry { parent: d, name: "Ñandú2.JPG", size: 7, alloc: 7, mtime: 0, flags: Flags(0) });
    check(&idx, new, "Ñandú2.JPG", NAME_COPY);
    check(&idx, id, "İstanbul.jpg", NAME_COPY_LEN);

    let mut bytes = Vec::new();
    idx.write_to(&mut bytes).unwrap();
    let back = Index::read_from(&mut bytes.as_slice()).unwrap();
    let live: Vec<EntryId> = (0..idx.len() as EntryId).filter(|&i| idx.is_live(i)).collect();
    assert_eq!(back.len(), live.len());
    for (new_id, &old) in live.iter().enumerate() {
        let new_id = new_id as EntryId;
        assert_eq!(back.name(new_id), idx.name(old));
        assert_eq!(back.name_lower(new_id), idx.name_lower(old), "{}", idx.path(old));
        assert_eq!(name_state(&back, new_id), name_state(&idx, old), "{}", idx.path(old));
        assert_eq!(back.category(new_id), idx.category(old), "{}", idx.path(old));
        assert_eq!(back.low_len.contains_key(&new_id), idx.low_len.contains_key(&old), "{}", idx.path(old));
    }
    let ist = back.find_path("C:\\d\\İSTANBUL.JPG").unwrap();
    assert_eq!(back.name(ist), "İstanbul.jpg");
}

#[test]
fn cmp_lower_matches_lowercase_strings() {
    let idx = realistic_index(3_000);
    let n = idx.len();
    for i in 0..n {
        let (a, b) = (i as EntryId, (i * 7 % n) as EntryId);
        assert_eq!(idx.cmp_lower(a, &idx, b), idx.name_lower(a).cmp(&idx.name_lower(b)), "{:?} vs {:?}", idx.name(a), idx.name(b));
    }
}

fn two_files() -> Index {
    fake_index(&[("C:\\a\\x.mp4", 4096, 1), ("C:\\a\\b\\y.png", 8192, 2)])
}

#[test]
fn location_rules_override_extension() {
    let cases = [
        ("C:\\Windows\\System32\\a.dll", Category::System),
        ("C:\\hiberfil.sys", Category::System),
        ("C:\\Program Files\\X\\intro.mp4", Category::Apps),
        ("C:\\Users\\usuario\\AppData\\Roaming\\X\\clip.mp4", Category::AppData),
        ("C:\\Users\\usuario\\AppData\\Local\\X\\m.gguf", Category::Models),
        ("C:\\Users\\usuario\\.ollama\\models\\blobs\\sha256-1", Category::Models),
        ("C:\\Users\\usuario\\Desktop\\p\\node_modules\\a.png", Category::Dev),
        ("C:\\Users\\usuario\\Desktop\\video.mp4", Category::Video),
        ("C:\\Users\\usuario\\Desktop\\x.exe", Category::Apps),
    ];
    let files: Vec<(&str, u64, i64)> = cases.iter().map(|(p, _)| (*p, 10, 0)).collect();
    let idx = fake_index(&files);
    for (p, c) in cases {
        let id = idx.find_path(p).unwrap_or_else(|| panic!("missing {p}"));
        assert_eq!(idx.category(id), c, "{p}");
    }
}

#[test]
fn aggregates_sum_subtree_and_categories() {
    let idx = two_files();
    let a = idx.find_path("C:\\a").unwrap();
    for d in [a, ROOT] {
        let t = idx.subtree(d);
        assert_eq!((t.alloc, t.files, t.by_cat[0], t.by_cat[1]), (12288, 2, 4096, 8192));
    }
    let b = idx.find_path("C:\\a\\b").unwrap();
    assert_eq!(idx.subtree(b).alloc, 8192);
}

#[test]
fn live_updates_keep_aggregates() {
    let mut idx = two_files();
    let a = idx.find_path("C:\\a").unwrap();
    let x = idx.find_path("C:\\a\\x.mp4").unwrap();
    let y = idx.find_path("C:\\a\\b\\y.png").unwrap();
    let before = idx.change_count();
    let z = idx.insert(NewEntry { parent: a, name: "z.pdf", size: 4096, alloc: 4096, mtime: 3, flags: Flags(0) });
    assert_eq!(idx.subtree(a).alloc, 16384);
    assert_eq!(idx.category(z), Category::Docs);
    idx.update_size(z, 100, 8192, 4);
    assert_eq!(idx.subtree(a).alloc, 20480);
    assert_eq!(idx.subtree(a).size, 4096 + 8192 + 100);
    idx.remove(y);
    assert_eq!(idx.subtree(a).alloc, 12288);
    idx.rename(x, ROOT, "x.mp4");
    assert_eq!(idx.subtree(a).alloc, 8192);
    assert_eq!(idx.subtree(ROOT).alloc, 12288);
    assert_eq!(idx.path(x), "C:\\x.mp4");
    assert!(idx.children(ROOT).contains(&x) && !idx.children(a).contains(&x));
    assert_eq!(idx.change_count(), before + 4);
}

#[test]
fn rename_dir_recomputes_location_categories() {
    let mut idx = fake_index(&[("C:\\d\\p.mp4", 100, 0), ("C:\\Program Files\\k.txt", 5, 0)]);
    let d = idx.find_path("C:\\d").unwrap();
    let pf = idx.find_path("C:\\Program Files").unwrap();
    idx.rename(d, pf, "d");
    let p = idx.find_path("C:\\program files\\d\\p.mp4").unwrap();
    assert_eq!(idx.category(p), Category::Apps);
    assert_eq!(idx.subtree(pf).by_cat[Category::Apps as usize], 105); // k.txt is Apps by location too
    assert_eq!(idx.subtree(ROOT).alloc, 105);
}

#[test]
fn remove_dir_removes_subtree() {
    let mut idx = two_files();
    let a = idx.find_path("C:\\a").unwrap();
    let ids: Vec<_> = ["C:\\a\\x.mp4", "C:\\a\\b", "C:\\a\\b\\y.png"].iter().map(|p| idx.find_path(p).unwrap()).collect();
    idx.remove(a);
    assert!(!idx.is_live(a));
    for id in ids {
        assert!(!idx.is_live(id));
    }
    assert_eq!(idx.subtree(ROOT).alloc, 0);
    assert_eq!(idx.find_path("C:\\a\\x.mp4"), None);
}

#[test]
fn hardlink_secondary_counts_once() {
    let mut idx = Index::new("C:");
    idx.add(NewEntry { parent: ROOT, name: "one.bin", size: 4096, alloc: 4096, mtime: 0, flags: Flags(0) });
    let two = idx.add(NewEntry { parent: ROOT, name: "two.bin", size: 4096, alloc: 4096, mtime: 0, flags: Flags(Flags::LINK_SECONDARY) });
    idx.finalize();
    assert_eq!(idx.subtree(ROOT).alloc, 4096);
    assert_eq!(idx.subtree(ROOT).files, 1);
    assert_eq!(idx.len(), 3); // root + both links
    idx.remove(two);
    assert_eq!(idx.subtree(ROOT).alloc, 4096);
}

#[test]
fn leading_link_can_move_to_another_name() {
    let mut idx = Index::new("C:");
    let d = idx.add(NewEntry { parent: ROOT, name: "d", size: 0, alloc: 0, mtime: 0, flags: Flags(Flags::DIR) });
    let one = idx.add(NewEntry { parent: ROOT, name: "one.mp4", size: 100, alloc: 4096, mtime: 0, flags: Flags(0) });
    let two = idx.add(NewEntry { parent: d, name: "two.mp4", size: 100, alloc: 4096, mtime: 0, flags: Flags(Flags::LINK_SECONDARY) });
    idx.finalize();
    let before = idx.change_count();
    idx.set_link_secondary(one, true);
    idx.set_link_secondary(two, false);
    assert!(idx.flags(one).has(Flags::LINK_SECONDARY) && !idx.flags(two).has(Flags::LINK_SECONDARY));
    let t = idx.subtree(d);
    assert_eq!((t.files, t.alloc, t.size, t.by_cat[Category::Video as usize]), (1, 4096, 100, 4096));
    assert_eq!((idx.subtree(ROOT).files, idx.subtree(ROOT).alloc), (1, 4096));
    assert_eq!(idx.change_count(), before + 2);
    // Already so, a folder, a deleted entry or an unknown id: nothing happens.
    idx.set_link_secondary(two, false);
    idx.set_link_secondary(d, true);
    idx.set_link_secondary(99, false);
    idx.remove(one);
    idx.set_link_secondary(one, false);
    assert_eq!((idx.subtree(ROOT).files, idx.subtree(ROOT).alloc, idx.change_count()), (1, 4096, before + 3));
    assert!(!idx.flags(d).has(Flags::LINK_SECONDARY));
    // Attributes: only hidden, system and reparse change.
    idx.set_attributes(two, Flags::HIDDEN | Flags::SYSTEM | Flags::DIR | Flags::DELETED);
    assert_eq!(idx.flags(two).0, Flags::HIDDEN | Flags::SYSTEM);
    idx.set_attributes(two, Flags::REPARSE);
    assert_eq!(idx.flags(two).0, Flags::REPARSE);
    assert!(idx.is_live(two) && !idx.is_dir(two));
}

#[test]
fn path_and_find_path() {
    let idx = two_files();
    let y = idx.find_path("C:\\a\\b\\y.png").unwrap();
    assert_eq!(idx.path(y), "C:\\a\\b\\y.png");
    assert_eq!(idx.find_path("c:\\A\\B\\Y.PNG"), Some(y));
    assert_eq!(idx.find_path("C:\\a\\b\\"), idx.find_path("C:\\a\\b"));
    assert_eq!(idx.find_path("C:"), Some(ROOT));
    assert_eq!(idx.find_path("C:\\nope"), None);
    assert_eq!(idx.ext(y), "png");
}

#[test]
fn root_may_be_a_real_path() {
    let mut idx = Index::new("C:\\Users\\x\\Temp\\abc");
    let d = idx.add(NewEntry { parent: ROOT, name: "AppData", size: 0, alloc: 0, mtime: 0, flags: Flags(Flags::DIR) });
    let f = idx.add(NewEntry { parent: d, name: "F.TXT", size: 1, alloc: 1, mtime: 0, flags: Flags(0) });
    idx.finalize();
    assert_eq!(idx.path(f), "C:\\Users\\x\\Temp\\abc\\AppData\\F.TXT");
    assert_eq!(idx.find_path("c:\\users\\x\\temp\\abc\\appdata\\f.txt"), Some(f));
    // Location rules are relative to the root, so the root's own segments do not count.
    assert_eq!(idx.category(f), Category::AppData);
    let mut plain = Index::new("C:\\Users\\x\\AppData\\Local\\Temp\\abc");
    let g = plain.add(NewEntry { parent: ROOT, name: "v.mp4", size: 1, alloc: 1, mtime: 0, flags: Flags(0) });
    plain.finalize();
    assert_eq!(plain.category(g), Category::Video);
}

#[test]
fn record_map_tracks_entries_and_links() {
    let file = |name, flags| NewEntry { parent: ROOT, name, size: 10, alloc: 4096, mtime: 0, flags: Flags(flags) };
    let mut idx = Index::new("C:");
    let a = idx.add(file("a.txt", 0));
    let b = idx.add(file("b.txt", Flags::LINK_SECONDARY));
    let d = idx.add(NewEntry { parent: ROOT, name: "d", size: 0, alloc: 0, mtime: 0, flags: Flags(Flags::DIR) });
    idx.set_record(a, 40);
    idx.set_record(b, 40);
    idx.set_record(d, 7);
    idx.set_record(ROOT, 5);
    idx.finalize();
    assert_eq!(idx.entries_for_record(40), vec![a, b], "primary first, then the other links");
    assert_eq!(idx.entries_for_record(7), vec![d]);
    assert_eq!(idx.entries_for_record(5), vec![ROOT]);
    assert!(idx.entries_for_record(8).is_empty());
    assert!(idx.entries_for_record(1 << 40).is_empty());
    assert_eq!((idx.record_of(a), idx.record_of(b), idx.record_of(d), idx.record_of(ROOT)), (Some(40), Some(40), Some(7), Some(5)));
    assert_eq!(idx.record_of(999), None);
    // The same pair twice changes nothing.
    idx.set_record(b, 40);
    assert_eq!(idx.entries_for_record(40), vec![a, b]);
    // Removed entries drop out and the next live link leads.
    idx.remove(a);
    assert_eq!(idx.entries_for_record(40), vec![b]);
    let c = idx.insert(file("c.txt", Flags::LINK_SECONDARY));
    assert_eq!(idx.record_of(c), None);
    idx.set_record(c, 40);
    assert_eq!(idx.entries_for_record(40), vec![b, c]);
    // An entry moved to another record leaves its old one.
    idx.set_record(b, 41);
    assert_eq!((idx.entries_for_record(40), idx.entries_for_record(41)), (vec![c], vec![b]));
    assert_eq!(idx.record_of(b), Some(41));
    // Record numbers past u32 cannot be stored: ignored. Unknown entry ids too.
    idx.set_record(c, u64::MAX);
    idx.set_record(12345, 3);
    assert_eq!((idx.record_of(c), idx.record_of(12345)), (Some(40), None));
    assert!(idx.entries_for_record(3).is_empty());
    // The map is dense by record number and counted in the heap.
    let before = idx.heap_bytes();
    idx.set_record(c, 1_000_000);
    assert!(idx.heap_bytes() >= before + 3_900_000, "{before} -> {}", idx.heap_bytes());
    assert_eq!(idx.entries_for_record(1_000_000), vec![c]);
    // A walk-mode index has no records.
    let w = two_files();
    assert_eq!(w.record_of(1), None);
    assert!(w.entries_for_record(0).is_empty());
}

#[test]
fn alloc_is_kept_in_units_of_the_volume() {
    let mut idx = Index::with_unit("C:", 4096);
    let mk = |idx: &mut Index, n: &str, size: u64, alloc: u64| idx.add(NewEntry { parent: ROOT, name: n, size, alloc, mtime: 0, flags: Flags(0) });
    let a = mk(&mut idx, "a", 1, 100);
    let b = mk(&mut idx, "b", 1, 8192);
    // In a category of its own (the folder total of a category saturates at u32::MAX units, like the file).
    let huge = mk(&mut idx, "c.mp4", 1, (u32::MAX as u64 + 5) * 4096);
    idx.finalize();
    assert_eq!((idx.alloc(a), idx.alloc(b)), (4096, 8192));
    assert_eq!(idx.alloc(huge), u32::MAX as u64 * 4096);
    assert_eq!(idx.subtree(ROOT).alloc, 4096 + 8192 + u32::MAX as u64 * 4096);
    idx.update_size(a, 5, 1, 7);
    assert_eq!(idx.alloc(a), 4096);
    assert_eq!(idx.subtree(ROOT).alloc, 4096 + 8192 + u32::MAX as u64 * 4096);
    idx.update_size(a, 5, 9000, 7);
    assert_eq!(idx.alloc(a), 12_288);
    assert_eq!(idx.subtree(ROOT).alloc, 12_288 + 8192 + u32::MAX as u64 * 4096);
    let live = idx.insert(NewEntry { parent: ROOT, name: "d", size: 1, alloc: 10, mtime: 0, flags: Flags(0) });
    assert_eq!(idx.alloc(live), 4096);
    assert_eq!(idx.subtree(ROOT).alloc, 12_288 + 8192 + 4096 + u32::MAX as u64 * 4096);
    assert_eq!(idx.unit(), 4096);
    assert_eq!(Index::new("C:").unit(), 1);
}

#[test]
fn mtime_out_of_range_saturates() {
    let mut idx = Index::new("C:");
    let cases = [(-1, 0), (-11_644_473_600, 0), (4_294_967_296, 4_294_967_295), (1_790_000_000, 1_790_000_000)];
    for (i, (t, want)) in cases.into_iter().enumerate() {
        let name = format!("f{i}");
        let id = idx.add(NewEntry { parent: ROOT, name: &name, size: 1, alloc: 1, mtime: t, flags: Flags(0) });
        assert_eq!(idx.mtime(id), want, "add {t}");
        idx.update_size(id, 1, 1, 5);
        assert_eq!(idx.mtime(id), 5);
        idx.update_size(id, 1, 1, t);
        assert_eq!(idx.mtime(id), want, "update_size {t}");
    }
}

/// Layout tasks lower this; the final value is 70.0.
const MAX_B_PER_ENTRY: f64 = 70.0;

#[test]
fn heap_bytes_per_entry_realistic() {
    let idx = realistic_index(300_000);
    let heap = idx.heap_bytes();
    let per_entry = heap as f64 / idx.len() as f64;
    println!("heap {per_entry:.1} B por entrada ({} entradas, {:.1} MB)", idx.len(), heap as f64 / (1024.0 * 1024.0));
    assert_eq!(idx.len(), 300_000);
    let dirs = (0..idx.len() as EntryId).filter(|&id| idx.is_dir(id)).count();
    assert!((49_000..=51_000).contains(&dirs), "{dirs} folders");
    assert!(per_entry <= MAX_B_PER_ENTRY, "{per_entry:.1} B per entry");
}

#[test]
fn a_live_change_does_not_double_the_index() {
    // After a pass the columns are exactly as long as the index; the first file created afterwards must not
    // make every column (hundreds of MB on a real disk) twice as long.
    let mut idx = Index::new("C:");
    let mut dir = ROOT;
    for i in 0..60_000u32 {
        if i % 6 == 0 {
            dir = idx.add(NewEntry { parent: ROOT, name: &format!("Carpeta {i}"), size: 0, alloc: 0, mtime: 0, flags: Flags(Flags::DIR) });
        }
        idx.add(NewEntry { parent: dir, name: &format!("Archivo {i}.TXT"), size: 10, alloc: 4096, mtime: 0, flags: Flags(0) });
    }
    idx.finalize();
    let before = idx.heap_bytes();
    let live = idx.insert(NewEntry { parent: dir, name: "Nuevo.TXT", size: 1, alloc: 4096, mtime: 0, flags: Flags(0) });
    idx.insert(NewEntry { parent: ROOT, name: "Nueva carpeta", size: 0, alloc: 0, mtime: 0, flags: Flags(Flags::DIR) });
    let after = idx.heap_bytes();
    assert!(after < before + before / 10, "{before} -> {after} bytes");
    assert_eq!(idx.name(live), "Nuevo.TXT");
    assert_eq!(idx.name_lower(live), "nuevo.txt");
    // Many more still work (the columns keep growing, a little at a time).
    for i in 0..5_000 {
        idx.insert(NewEntry { parent: dir, name: &format!("Otro {i}.bin"), size: 1, alloc: 4096, mtime: 0, flags: Flags(0) });
    }
    assert_eq!(idx.children(dir).len(), 6 + 5_001);
    assert!(idx.heap_bytes() < before + before / 5, "{before} -> {} bytes", idx.heap_bytes());
}

fn brute_children(idx: &Index, d: EntryId) -> Vec<EntryId> {
    (1..idx.len() as EntryId).filter(|&c| idx.is_live(c) && idx.parent(c) == d).collect()
}

fn assert_children_match(idx: &Index, dirs: &[EntryId], what: &str) {
    for &d in dirs {
        let mut got = idx.children(d);
        got.sort_unstable();
        assert_eq!(got, brute_children(idx, d), "{what}: children of {d}");
    }
}

#[test]
fn csr_has_one_start_per_folder() {
    let mut idx = realistic_index(6_000);
    let dirs: Vec<EntryId> = (0..idx.len() as EntryId).filter(|&id| idx.is_dir(id)).collect();
    assert_eq!(idx.csr_start.len(), dirs.len() + 1);
    assert_children_match(&idx, &dirs, "built");

    let old_dir = dirs[dirs.len() / 2];
    let old_file = (1..idx.len() as EntryId).find(|&id| !idx.is_dir(id) && idx.parent(id) != old_dir).unwrap();
    let from_dir = idx.parent(old_file);
    let nueva = idx.insert(NewEntry { parent: ROOT, name: "Nueva", size: 0, alloc: 0, mtime: 0, flags: Flags(Flags::DIR) });
    idx.insert(NewEntry { parent: nueva, name: "a.txt", size: 1, alloc: 4096, mtime: 0, flags: Flags(0) });
    idx.insert(NewEntry { parent: old_dir, name: "b.txt", size: 1, alloc: 4096, mtime: 0, flags: Flags(0) });
    idx.rename(old_file, nueva, "c.txt");
    let mut all = dirs.clone();
    all.push(nueva);
    assert_children_match(&idx, &[nueva, old_dir, from_dir, ROOT], "after live changes");
    assert_children_match(&idx, &all, "all folders after live changes");
    assert_eq!(idx.children(nueva).len(), 2);
}

#[test]
fn folder_totals_take_52_bytes() {
    assert_eq!(std::mem::size_of::<Totals>(), 52);
}

#[test]
fn totals_in_units_read_back_in_bytes() {
    let mut idx = Index::with_unit("C:", 4096);
    let mk = |idx: &mut Index, parent: EntryId, n: &str, flags: Flags, alloc: u64| {
        idx.add(NewEntry { parent, name: n, size: alloc, alloc, mtime: 0, flags })
    };
    let a = mk(&mut idx, ROOT, "a", Flags(Flags::DIR), 0);
    let x = mk(&mut idx, a, "x.mp4", Flags(0), 100);
    let y = mk(&mut idx, a, "y.png", Flags(0), 5000);
    idx.finalize();
    let t = idx.subtree(a);
    assert_eq!(t.by_cat[Category::Video as usize], 4096);
    assert_eq!(t.by_cat[Category::Images as usize], 8192);
    assert_eq!((t.files, t.alloc), (2, 12288));
    idx.update_size(x, 9000, 9000, 0);
    idx.remove(y);
    let t = idx.subtree(a);
    assert_eq!(t.by_cat[Category::Video as usize], 12288);
    assert_eq!(t.by_cat[Category::Images as usize], 0);
    assert_eq!(t.files, 1);
}

#[test]
fn totals_saturate_instead_of_wrapping() {
    let mut idx = Index::new("C:");
    for n in ["a.mp4", "b.mp4", "c.mp4"] {
        idx.add(NewEntry { parent: ROOT, name: n, size: 2 << 30, alloc: 2 << 30, mtime: 0, flags: Flags(0) });
    }
    idx.finalize();
    let t = idx.subtree(ROOT);
    assert_eq!(t.by_cat[Category::Video as usize], u32::MAX as u64);
    // The allocated total is the sum of the categories, so it saturates with them (never on a real volume,
    // which has at most 2^32 clusters); the logical size keeps counting.
    assert_eq!(t.alloc, u32::MAX as u64);
    assert_eq!(t.size, 6 << 30);
}

#[test]
fn dir_rank_counts_folders_before() {
    let mut bits: Vec<bool> = (0..1000u64).map(|i| (i * 2_654_435_761) % 7 < 2).collect();
    for b in bits.iter_mut().skip(300).take(130) {
        *b = true;
    }
    let mut r = DirRank::default();
    for &b in &bits {
        r.push(b, false);
    }
    let flags: Vec<u8> = bits.iter().map(|&b| if b { Flags::DIR } else { 0 }).collect();
    let f = DirRank::from_flags(&flags);
    let mut before = 0u32;
    for (i, &b) in bits.iter().enumerate() {
        if b {
            assert_eq!(r.rank(i as u32), before, "rank {i}");
            assert_eq!(f.rank(i as u32), before, "from_flags rank {i}");
            before += 1;
        }
    }
    assert!(r.heap_bytes() <= 1000 / 8 + 1000 / 16 + 64, "{} B", r.heap_bytes());
    assert!(f.heap_bytes() <= 1000 / 8 + 1000 / 16 + 64, "{} B", f.heap_bytes());
}

#[test]
fn folder_ordinals_follow_ids_after_live_inserts() {
    let mut idx = Index::new("C:");
    idx.add(NewEntry { parent: ROOT, name: "old", size: 0, alloc: 0, mtime: 0, flags: Flags(Flags::DIR) });
    idx.finalize();
    let mut dirs = vec![];
    for name in ["a", "b", "c"] {
        let d = idx.insert(NewEntry { parent: ROOT, name, size: 0, alloc: 0, mtime: 0, flags: Flags(Flags::DIR) });
        idx.insert(NewEntry { parent: d, name: "f.bin", size: 4096, alloc: 4096, mtime: 1, flags: Flags(0) });
        dirs.push(d);
    }
    for &d in &dirs {
        assert_eq!(idx.subtree(d).size, 4096);
    }
    assert_eq!(idx.subtree(ROOT).size, 3 * 4096);
    idx.remove(dirs[1]);
    assert_eq!(idx.subtree(ROOT).size, 2 * 4096);
    assert_eq!(idx.subtree(dirs[0]).size, 4096);
    assert_eq!(idx.subtree(dirs[2]).size, 4096);
}

#[test]
fn big_files_keep_their_size() {
    let sizes = [0u64, u32::MAX as u64 - 1, u32::MAX as u64, 5 << 30, 1 << 40];
    let mut idx = Index::new("C:");
    let ids: Vec<EntryId> = sizes
        .iter()
        .enumerate()
        .map(|(i, &s)| idx.add(NewEntry { parent: ROOT, name: &format!("f{i}"), size: s, alloc: 0, mtime: 0, flags: Flags(0) }))
        .collect();
    // A file that grows past 4 GiB while the volume is read (extension records).
    let grown = idx.add(NewEntry { parent: ROOT, name: "grown", size: 3 << 30, alloc: 0, mtime: 0, flags: Flags(0) });
    idx.add_size_bulk(grown, 3 << 30, 0);
    assert_eq!(idx.size(grown), 6 << 30);
    idx.finalize();
    let total: u64 = sizes.iter().sum::<u64>() + (6 << 30);
    for (&id, &s) in ids.iter().zip(&sizes) {
        assert_eq!(idx.size(id), s);
    }
    assert_eq!(idx.subtree(ROOT).size, total);
    // Only the sizes that do not fit below the marker are in the map.
    assert_eq!(idx.big.len(), 4);

    // Saved and loaded: exact.
    let mut bytes = Vec::new();
    idx.write_to(&mut bytes).unwrap();
    let back = Index::read_from(&mut bytes.as_slice()).unwrap();
    for (&id, &s) in ids.iter().zip(&sizes) {
        assert_eq!(back.size(id), s);
    }
    assert_eq!(back.size(grown), 6 << 30);
    assert_eq!(back.subtree(ROOT).size, total);
    assert_eq!(back.big.len(), 4);

    // Shrinking the 5 GiB file drops it from the map; growing it again puts it back.
    idx.update_size(ids[3], 10, 0, 0);
    assert_eq!(idx.size(ids[3]), 10);
    assert_eq!(idx.big.len(), 3);
    assert_eq!(idx.subtree(ROOT).size, total - (5 << 30) + 10);
    idx.update_size(ids[3], 6 << 30, 0, 0);
    assert_eq!(idx.size(ids[3]), 6 << 30);
    assert_eq!(idx.big.len(), 4);
    assert_eq!(idx.subtree(ROOT).size, total + (1 << 30));

    // Removing a big file leaves the totals right and the map clean.
    idx.remove(ids[4]);
    assert_eq!(idx.subtree(ROOT).size, total + (1 << 30) - (1 << 40));
    // (the dead entry may keep its line in the map; the saved form drops it)
    let mut bytes = Vec::new();
    idx.write_to(&mut bytes).unwrap();
    assert_eq!(Index::read_from(&mut bytes.as_slice()).unwrap().big.len(), 3);
}

#[test]
fn compaction_thresholds() {
    fn file(name: &str) -> NewEntry<'_> {
        NewEntry { parent: ROOT, name, size: 1, alloc: 1, mtime: 0, flags: Flags::default() }
    }
    // The root plus 99 files: 100 slots, so a quarter is 25 tombstones.
    let mut idx = Index::new("C:");
    let files: Vec<EntryId> = (0..99).map(|i| idx.add(file(&format!("f{i}.txt")))).collect();
    idx.finalize();
    assert_eq!(idx.len(), 100);
    for &id in &files[..24] {
        idx.remove(id);
    }
    assert!(!idx.needs_compaction(), "24 of 100");
    idx.remove(files[24]);
    assert!(idx.needs_compaction(), "25 of 100");
    assert_eq!(idx.tombstones(), 25);

    // No tombstones: names left behind by renames count too.
    let mut idx = Index::new("C:");
    let f = idx.add(file("a.txt"));
    for i in 0..20 {
        idx.add(file(&format!("archivo-{i}.txt")));
    }
    idx.finalize();
    assert!(!idx.needs_compaction());
    let mut n = 0;
    while !idx.needs_compaction() {
        n += 1;
        assert!(n < 1000, "renames never reached a quarter of the arena");
        idx.rename(f, ROOT, &format!("un-nombre-bastante-largo-{n}.txt"));
    }
    assert_eq!(idx.tombstones(), 0);
    assert!(idx.dead_bytes() > 0);
    assert!(idx.compacted().unwrap().dead_bytes() == 0 && !idx.compacted().unwrap().needs_compaction());
}

#[test]
fn lower_key8_orders_like_cmp_lower() {
    // Where the 8-byte keys differ they must give `cmp_lower`'s order; where they are equal `cmp_lower` decides.
    let idx = realistic_index(3_000);
    let n = idx.len() as EntryId;
    let mut decided = 0;
    for a in 1..n {
        let b = (a * 7 + 13) % n;
        let (ka, kb) = (idx.lower_key8(a), idx.lower_key8(b));
        if ka != kb {
            decided += 1;
            assert_eq!(ka.cmp(&kb), idx.cmp_lower(a, &idx, b), "{:?} vs {:?}", idx.name_lower(a), idx.name_lower(b));
        }
    }
    assert!(decided > 1_000, "the keys decide most pairs ({decided})");
}
