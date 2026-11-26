//! «Tipos»: bytes and files per category and, inside each, per extension.
use crate::index::{Flags, Index, ROOT};
use crate::model::CATEGORY_COUNT;
use serde::Serialize;
use std::borrow::Cow;
use std::collections::HashMap;

/// Extensions kept per category; the rest are summed into `OTHERS`.
pub const TOP_EXTS: usize = 50;
/// Label of the files without an extension.
pub const NO_EXT: &str = "(sin extensión)";
/// Label of the extensions beyond the top 50 of a category.
pub const OTHERS: &str = "(otras)";

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtTotal {
    pub ext: String,
    pub bytes: u64,
    pub files: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CatTotal {
    pub cat: u8,
    pub bytes: u64,
    pub files: u64,
    pub exts: Vec<ExtTotal>,
}

/// Allocated bytes of every counted file (live, no secondary hard links) by category, largest category
/// first; inside each, the top 50 extensions largest first, then `(otras)` when there are more.
pub fn types(idx: &Index) -> Vec<CatTotal> {
    // `IMG.JPG` and `foto.jpg` share the key `jpg` (owned only when the extension had capitals).
    let mut per: HashMap<(u8, Cow<str>), (u64, u64)> = HashMap::new();
    for id in 1..idx.len() as u32 {
        if id == ROOT || !idx.is_live(id) || idx.is_dir(id) || idx.flags(id).has(Flags::LINK_SECONDARY) {
            continue;
        }
        let e = per.entry((idx.category(id) as u8, idx.ext(id))).or_default();
        e.0 += idx.alloc(id);
        e.1 += 1;
    }
    let mut cats: Vec<Vec<ExtTotal>> = (0..CATEGORY_COUNT).map(|_| Vec::new()).collect();
    for ((cat, ext), (bytes, files)) in per {
        let ext = if ext.is_empty() { NO_EXT.to_string() } else { ext.into_owned() };
        cats[cat as usize].push(ExtTotal { ext, bytes, files });
    }
    let mut out: Vec<CatTotal> = cats
        .into_iter()
        .enumerate()
        .filter(|(_, e)| !e.is_empty())
        .map(|(cat, mut exts)| {
            let (bytes, files) = exts.iter().fold((0u64, 0u64), |a, e| (a.0 + e.bytes, a.1 + e.files));
            exts.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.ext.cmp(&b.ext)));
            if exts.len() > TOP_EXTS {
                let rest = exts.split_off(TOP_EXTS);
                exts.push(ExtTotal { ext: OTHERS.to_string(), bytes: rest.iter().map(|e| e.bytes).sum(), files: rest.iter().map(|e| e.files).sum() });
            }
            CatTotal { cat: cat as u8, bytes, files, exts }
        })
        .collect();
    out.sort_by(|a, b| b.bytes.cmp(&a.bytes).then(a.cat.cmp(&b.cat)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Category;
    use crate::query::{parse, Clock};
    use crate::testutil::fake_index;

    #[test]
    fn types_sum_matches_root_by_cat() {
        let idx = fake_index(&[
            ("C:\\a\\x.mp4", 300, 0),
            ("C:\\a\\y.mkv", 200, 0),
            ("C:\\b\\p.png", 90, 0),
            ("C:\\b\\q.png", 10, 0),
            ("C:\\b\\notes.txt", 7, 0),
            ("C:\\c\\main.rs", 40, 0),
        ]);
        let t = types(&idx);
        let by_cat = idx.subtree(ROOT).by_cat;
        for c in &t {
            assert_eq!(c.bytes, by_cat[c.cat as usize], "category {}", c.cat);
            assert_eq!(c.bytes, c.exts.iter().map(|e| e.bytes).sum::<u64>());
            assert_eq!(c.files, c.exts.iter().map(|e| e.files).sum::<u64>());
        }
        assert_eq!(t.iter().map(|c| c.bytes).sum::<u64>(), idx.subtree(ROOT).alloc);
        // Largest category first, and inside it largest extension first.
        assert!(t.windows(2).all(|w| w[0].bytes >= w[1].bytes));
        assert_eq!(t[0].exts[0], ExtTotal { ext: "mp4".into(), bytes: 300, files: 1 });
    }

    #[test]
    fn types_merge_extension_case() {
        let idx = fake_index(&[("C:\\a\\IMG.JPG", 100, 0), ("C:\\a\\foto.jpg", 50, 0)]);
        let t = types(&idx);
        let images: Vec<&CatTotal> = t.iter().filter(|c| c.cat == Category::Images as u8).collect();
        assert_eq!(images.len(), 1);
        assert_eq!(images[0].exts, [ExtTotal { ext: "jpg".into(), bytes: 150, files: 2 }]);
        let q = parse("ext:jpg", &Clock { now: 1_795_629_600, utc_offset_secs: 0 });
        for p in ["C:\\a\\IMG.JPG", "C:\\a\\foto.jpg"] {
            assert!(q.matches(&idx, idx.find_path(p).unwrap()), "{p}");
        }
    }

    #[test]
    fn types_no_ext_label() {
        let idx = fake_index(&[("C:\\a\\Makefile", 30, 0), ("C:\\a\\LICENSE", 20, 0), ("C:\\a\\x.txt", 5, 0)]);
        let t = types(&idx);
        let none: Vec<&ExtTotal> = t.iter().flat_map(|c| &c.exts).filter(|e| e.ext == NO_EXT).collect();
        assert_eq!(none.len(), 1);
        assert_eq!((none[0].bytes, none[0].files), (50, 2));
        assert!(t.iter().flat_map(|c| &c.exts).all(|e| !e.ext.is_empty()));
    }

    #[test]
    fn types_keeps_top_50_and_sums_the_rest() {
        let files: Vec<(String, u64, i64)> = (0..60).map(|i| (format!("C:\\d\\f.e{i:02}"), 100 + i as u64, 0)).collect();
        let refs: Vec<(&str, u64, i64)> = files.iter().map(|(p, s, m)| (p.as_str(), *s, *m)).collect();
        let idx = fake_index(&refs);
        let t = types(&idx);
        assert_eq!(t.len(), 1);
        let exts = &t[0].exts;
        assert_eq!(exts.len(), TOP_EXTS + 1);
        assert_eq!(exts[0].ext, "e59");
        let last = exts.last().unwrap();
        assert_eq!((last.ext.as_str(), last.files), (OTHERS, 10));
        assert_eq!(t[0].bytes, exts.iter().map(|e| e.bytes).sum::<u64>());
    }
}
