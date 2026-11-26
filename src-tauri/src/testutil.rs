//! Test helpers shared by unit tests of other modules.
use crate::index::{EntryId, Flags, Index, NewEntry, ROOT};
use std::collections::HashMap;

/// Builds a finalized index with root `"C:"` from `(path, size, mtime)` files (alloc = size).
/// Paths look like `C:\a\b\f.txt`; intermediate folders are created.
pub fn fake_index(files: &[(&str, u64, i64)]) -> Index {
    fake_index_at("C:", files)
}

/// `fake_index` with another root (`"G:"`); the first part of each path is the root.
pub fn fake_index_at(root: &str, files: &[(&str, u64, i64)]) -> Index {
    let mut idx = Index::new(root);
    let mut dirs: HashMap<(u32, String), u32> = HashMap::new();
    for (path, size, mtime) in files {
        let parts: Vec<&str> = path.split('\\').skip(1).filter(|p| !p.is_empty()).collect();
        let Some((file, folders)) = parts.split_last() else { continue };
        let mut parent = ROOT;
        for d in folders {
            let key = (parent, d.to_lowercase());
            parent = match dirs.get(&key) {
                Some(&id) => id,
                None => {
                    let id = idx.add(NewEntry { parent, name: d, size: 0, alloc: 0, mtime: *mtime, flags: Flags(Flags::DIR) });
                    dirs.insert(key, id);
                    id
                }
            };
        }
        idx.add(NewEntry { parent, name: file, size: *size, alloc: *size, mtime: *mtime, flags: Flags(0) });
    }
    idx.finalize();
    idx
}

/// Queries the memory and speed tests run on `realistic_index`.
pub const SYNTH_QUERIES: [&str; 5] = ["e", "foto", "ext:mp4 tamaño:>100mb", "Reporte", "a\\img_"];

/// C:-like index for memory and speed tests, deterministic: `n / 6` folders in a tree about 7 levels deep,
/// names with capitals and accents, uppercase extensions, 1 % second hard links, and an MFT record per entry
/// with the gaps of free records a real volume has.
pub fn realistic_index(n: usize) -> Index {
    const NOW: i64 = 1_790_000_000;
    const ROOTS: [&str; 16] = [
        "Microsoft.Windows.", "IMG_", "datos_", "Thumbs", "libcrypto-", "System.Core.", "node-", "Reporte año ", "Program", "setup_",
        "WindowsApps.", "index-", "Música ", "chrome_", "Ñandú ", "README.",
    ];
    const EXTS: [&str; 10] = ["dll", "jpg", "json", "db", "so", "xml", "js", "pdf", "mp4", "png"];
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    let mut rng = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let record = |id: EntryId| 16 + id as u64 + id as u64 / 28;
    let mut idx = Index::with_unit("C:", 4096);
    idx.set_record(ROOT, 5);
    let folders = n / 6;
    let mut dirs: Vec<EntryId> = Vec::with_capacity(folders);
    dirs.push(ROOT);
    for k in 1..folders {
        let name = format!("{}{k:x}", ROOTS[k % ROOTS.len()]);
        let id = idx.add(NewEntry { parent: dirs[k / 8], name: &name, size: 0, alloc: 0, mtime: NOW - (rng() % (3 * 365 * 86_400)) as i64, flags: Flags(Flags::DIR) });
        idx.set_record(id, record(id));
        dirs.push(id);
    }
    for i in 0..n - folders {
        let mut name = String::from(ROOTS[i % ROOTS.len()]);
        for _ in 0..2 + rng() % 5 {
            name.push((b'a' + (rng() % 26) as u8) as char);
        }
        if i % 100 == 50 {
            name.push_str("Foto");
        }
        name.push_str(&format!("{i:x}."));
        let ext = EXTS[i % EXTS.len()];
        name.push_str(&if i % 5 == 0 { ext.to_uppercase() } else { ext.to_string() });
        let size = if i % 10_000 == 9_999 { (5u64 << 30) + rng() % (1 << 30) } else { rng() % (400 << 20) };
        let link = i % 100 == 99;
        let flags = Flags(if link { Flags::LINK_SECONDARY } else { 0 });
        let mtime = NOW - (rng() % (3 * 365 * 86_400)) as i64;
        let parent = dirs[(rng() % dirs.len() as u64) as usize];
        let id = idx.add(NewEntry { parent, name: &name, size, alloc: size.div_ceil(4096) * 4096, mtime, flags });
        idx.set_record(id, record(if link { id - 1 } else { id }));
    }
    idx.finalize();
    idx
}
