//! Test helpers shared by unit tests of other modules.
use crate::index::{Flags, Index, NewEntry, ROOT};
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
        // Unix roots (`/`, `/home`) split on `/`, drives on `\\`.
        let sep = if root.is_empty() || root.starts_with('/') { '/' } else { '\\' };
        let rest = if sep == '/' { path.strip_prefix(root.trim_end_matches('/')).unwrap_or(path) } else { path };
        let parts: Vec<&str> = rest.split(sep).skip(usize::from(sep == '\\')).filter(|p| !p.is_empty()).collect();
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
