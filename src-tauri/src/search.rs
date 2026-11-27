//! Parallel scan of the in-memory index.
//!
//! Entries are scanned in blocks of 64 k ids on the rayon pool (cheap column filters first, then a substring
//! scan of the stored name bytes with ASCII capitals folded on the fly, `index::fold`; one scratch string per
//! block). Each hit carries a precomputed numeric sort key so the final `par_sort_unstable_by` rarely touches
//! the index again; ties compare lowercase names in place (`cmp_lower`).
use crate::index::{EntryId, Index};
use crate::model::SortKey;
use crate::query::Query;
use rayon::prelude::*;

const BLOCK: usize = 64 * 1024;
/// A merge checks for cancellation every this many hits.
const MERGE_CHECK: usize = 4096;
const KEY_MAX: u64 = (1 << 62) - 1;

/// Larger value first when ascending: inverts a magnitude.
fn desc(v: u64) -> u64 {
    KEY_MAX - v.min(KEY_MAX)
}

/// Searches every live entry. `None` means the search was cancelled (checked once per block).
///
/// Orders: `Match` (exact name, prefix, contains of the first term; then allocated size descending),
/// `Name` and `Path` ascending, `Size` and `Date` descending. Ties break on lowercase name, then id.
pub fn search(idx: &Index, q: &Query, sort: SortKey, cancel: &(dyn Fn() -> bool + Sync)) -> Option<Vec<EntryId>> {
    if q.is_empty() {
        return Some(Vec::new());
    }
    let resolved = q.resolve(idx);
    let n = idx.len();
    let blocks = n.div_ceil(BLOCK);
    // Each hit carries its sort key and the first 8 bytes of its lowercase name: most ties break on those two
    // integers, and only names equal that far go to `cmp_lower`.
    let named = sort != SortKey::Path;
    let parts: Vec<Option<Vec<(u64, u64, EntryId)>>> = (0..blocks)
        .into_par_iter()
        .map(|b| {
            if cancel() {
                return None;
            }
            let (lo, hi) = (b * BLOCK, ((b + 1) * BLOCK).min(n));
            let mut out = Vec::new();
            let mut buf = String::new();
            for id in lo as u32..hi as u32 {
                if q.matches_with(idx, id, &resolved, &mut buf) {
                    out.push((sort_key(idx, q, sort, id), if named { idx.lower_key8(id) } else { 0 }, id));
                }
            }
            Some(out)
        })
        .collect();
    let mut hits: Vec<(u64, u64, EntryId)> = Vec::with_capacity(parts.iter().map(|p| p.as_ref().map_or(0, Vec::len)).sum());
    for p in parts {
        hits.extend(p?);
    }
    if cancel() {
        return None;
    }
    if sort == SortKey::Path {
        let mut keyed: Vec<(String, EntryId)> = hits.par_iter().map(|&(_, _, id)| (idx.path(id).to_lowercase(), id)).collect();
        keyed.par_sort_unstable_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
        return Some(keyed.into_iter().map(|(_, id)| id).collect());
    }
    hits.par_sort_unstable_by(|a, b| {
        a.0.cmp(&b.0).then(a.1.cmp(&b.1)).then_with(|| idx.cmp_lower(a.2, idx, b.2)).then(a.2.cmp(&b.2))
    });
    Some(hits.into_iter().map(|(_, _, id)| id).collect())
}

fn alloc_of(idx: &Index, id: EntryId) -> u64 {
    if idx.is_dir(id) {
        idx.subtree_alloc(id)
    } else {
        idx.alloc(id)
    }
}

/// Ascending key; 0 for sorts that compare names or paths instead.
pub(crate) fn sort_key(idx: &Index, q: &Query, sort: SortKey, id: EntryId) -> u64 {
    match sort {
        SortKey::Match => ((q.rank(idx, id) as u64) << 62) | desc(alloc_of(idx, id)),
        SortKey::Size => desc(alloc_of(idx, id)),
        // Newest first: flip the sign bit to order i64 as u64, then invert.
        SortKey::Date => !((idx.mtime(id) as u64) ^ (1 << 63)),
        SortKey::Name | SortKey::Path => 0,
    }
}

/// The head of one volume's list during a merge: where it is, and its key (`Path`: the lowercase path).
struct Head {
    at: usize,
    key: u64,
    path: String,
}

/// Merges the hits of several volumes into one list in `search` order: each volume's list is already in that
/// order, so the merge takes the smallest head each time. Across volumes the order is the sort key, then the
/// lowercase name (`Path`: the lowercase path), then the volume slot; `per` comes in ascending slot order.
/// Only the heads are keyed (a `Path` merge builds one path per hit, never all of them at once). `None` when
/// `cancelled` (checked every few thousand hits).
pub(crate) fn merge(per: &[(u32, &Index, Vec<EntryId>)], q: &Query, sort: SortKey, cancelled: &dyn Fn() -> bool) -> Option<Vec<(u32, EntryId)>> {
    if let [(pos, _, ids)] = per {
        return Some(ids.iter().map(|&id| (*pos, id)).collect());
    }
    let head = |v: usize, at: usize| -> Option<Head> {
        let (_, idx, ids) = &per[v];
        let &id = ids.get(at)?;
        Some(if sort == SortKey::Path { Head { at, key: 0, path: idx.path(id).to_lowercase() } } else { Head { at, key: sort_key(idx, q, sort, id), path: String::new() } })
    };
    // Whether volume `a`'s head goes before volume `b`'s (ties keep the lower slot, which comes first).
    let before = |a: usize, ha: &Head, b: usize, hb: &Head| -> bool {
        if sort == SortKey::Path {
            return ha.path < hb.path;
        }
        ha.key.cmp(&hb.key).then_with(|| per[a].1.cmp_lower(per[a].2[ha.at], per[b].1, per[b].2[hb.at])).is_lt()
    };
    let mut heads: Vec<Option<Head>> = (0..per.len()).map(|v| head(v, 0)).collect();
    let total: usize = per.iter().map(|p| p.2.len()).sum();
    let mut out = Vec::with_capacity(total);
    while out.len() < total {
        if out.len() % MERGE_CHECK == 0 && cancelled() {
            return None;
        }
        // A handful of volumes: picking the smallest head by hand is cheaper than a heap.
        let mut best: Option<usize> = None;
        for v in 0..heads.len() {
            let Some(h) = &heads[v] else { continue };
            if best.is_none_or(|b| before(v, h, b, heads[b].as_ref().expect("a head"))) {
                best = Some(v);
            }
        }
        let v = best.expect("hits left");
        let at = heads[v].as_ref().expect("a head").at;
        out.push((per[v].0, per[v].2[at]));
        heads[v] = head(v, at + 1);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::query::{parse, Clock};
    use crate::testutil::{fake_index, fake_index_at};

    fn clock() -> Clock {
        Clock { now: 1_795_629_600, utc_offset_secs: -10_800 }
    }

    fn find(idx: &Index, query: &str, sort: SortKey) -> Vec<String> {
        let q = parse(query, &clock());
        search(idx, &q, sort, &|| false).unwrap().into_iter().map(|id| idx.path(id)).collect()
    }

    #[test]
    fn search_and_terms() {
        let idx = fake_index(&[("C:\\a\\Foto playa.jpg", 10, 0), ("C:\\b\\foto.png", 10, 0), ("C:\\c\\otra.jpg", 10, 0)]);
        assert_eq!(find(&idx, "foto jpg", SortKey::Match), ["C:\\a\\Foto playa.jpg"]);
        assert_eq!(find(&idx, "", SortKey::Match), Vec::<String>::new());
        assert_eq!(find(&idx, "-foto", SortKey::Match), Vec::<String>::new());
    }

    #[test]
    fn search_filters_ext_size_under() {
        let gb = 1u64 << 30;
        let idx = fake_index(&[
            ("C:\\Users\\b\\Desktop\\v1.mp4", 2 * gb, 5),
            ("C:\\Users\\b\\Desktop\\v2.mp4", 10, 5),
            ("C:\\Users\\b\\Desktop\\d.png", 2 * gb, 5),
            ("C:\\Users\\b\\Docs\\v3.mp4", 2 * gb, 5),
            ("C:\\Desktop\\x.mp4", 2 * gb, 5),
        ]);
        assert_eq!(find(&idx, "ext:mp4 >1gb en:Desktop", SortKey::Path), ["C:\\Desktop\\x.mp4", "C:\\Users\\b\\Desktop\\v1.mp4"]);
        assert_eq!(find(&idx, "ext:mp4 >1gb en:c:\\users\\b\\desktop", SortKey::Name), ["C:\\Users\\b\\Desktop\\v1.mp4"]);
        assert_eq!(find(&idx, "ext:mp4 >1gb en:d:\\nope", SortKey::Name), Vec::<String>::new());
        // `en:` is a strict ancestor: the folder itself does not match.
        assert_eq!(find(&idx, "desktop en:desktop carpeta:", SortKey::Name), Vec::<String>::new());
        assert_eq!(find(&idx, "desktop carpeta:", SortKey::Path), ["C:\\Desktop", "C:\\Users\\b\\Desktop"]);
        assert_eq!(find(&idx, "tipo:imagenes", SortKey::Name), ["C:\\Users\\b\\Desktop\\d.png"]);
        assert_eq!(find(&idx, "\\docs\\ v3", SortKey::Name), ["C:\\Users\\b\\Docs\\v3.mp4"]);
        assert_eq!(find(&idx, "*.mp4 archivo: <1kb", SortKey::Name), ["C:\\Users\\b\\Desktop\\v2.mp4"]);
        assert_eq!(find(&idx, "fecha:hoy", SortKey::Name), Vec::<String>::new()); // mtime 5 is 1970
    }

    #[test]
    fn search_sort_match_then_size() {
        let idx = fake_index(&[
            ("C:\\a\\mi-foto.jpg", 999, 0),
            ("C:\\a\\foto.jpg.bak", 500, 0),
            ("C:\\a\\foto.jpg", 1, 0),
            ("C:\\a\\foto.jpg.old", 800, 0),
        ]);
        let names: Vec<String> = find(&idx, "foto.jpg", SortKey::Match).iter().map(|p| p.rsplit('\\').next().unwrap().to_string()).collect();
        assert_eq!(names, ["foto.jpg", "foto.jpg.old", "foto.jpg.bak", "mi-foto.jpg"]);
        let by_size: Vec<String> = find(&idx, "foto", SortKey::Size).iter().map(|p| p.rsplit('\\').next().unwrap().to_string()).collect();
        assert_eq!(by_size, ["mi-foto.jpg", "foto.jpg.old", "foto.jpg.bak", "foto.jpg"]);
    }

    #[test]
    fn search_sort_date_and_name() {
        let idx = fake_index(&[("C:\\a\\b.txt", 1, 10), ("C:\\a\\a.txt", 1, 30), ("C:\\a\\c.txt", 1, 20)]);
        assert_eq!(find(&idx, "txt", SortKey::Date), ["C:\\a\\a.txt", "C:\\a\\c.txt", "C:\\a\\b.txt"]);
        assert_eq!(find(&idx, "txt", SortKey::Name), ["C:\\a\\a.txt", "C:\\a\\b.txt", "C:\\a\\c.txt"]);
    }

    #[test]
    fn search_excludes_deleted() {
        let mut idx = fake_index(&[("C:\\a\\foto1.jpg", 1, 0), ("C:\\a\\foto2.jpg", 1, 0), ("C:\\a\\foto3.jpg", 1, 0)]);
        let id = idx.find_path("C:\\a\\foto2.jpg").unwrap();
        idx.remove(id);
        assert_eq!(find(&idx, "foto -3", SortKey::Name), ["C:\\a\\foto1.jpg"]);
        // The root never matches, even by its own name.
        assert_eq!(find(&idx, "c:", SortKey::Name), Vec::<String>::new());
    }

    /// The paths of `query`'s hits over several indexes (slot = position), merged.
    fn merged(indexes: &[&Index], query: &str, sort: SortKey) -> Vec<String> {
        let q = parse(query, &clock());
        let per: Vec<(u32, &Index, Vec<EntryId>)> = indexes.iter().enumerate().map(|(i, idx)| (i as u32, *idx, search(idx, &q, sort, &|| false).unwrap())).collect();
        merge(&per, &q, sort, &|| false).unwrap().into_iter().map(|(pos, id)| indexes[pos as usize].path(id)).collect()
    }

    #[test]
    fn merge_keeps_the_order_across_volumes() {
        let c = fake_index_at("C:", &[("C:\\b\\informe viejo.pdf", 900, 30), ("C:\\a\\mi informe.txt", 800, 10), ("C:\\informes.zip", 50, 20)]);
        let g = fake_index_at("G:", &[("G:\\docs\\informe", 1, 40), ("G:\\docs\\informes.zip", 50, 5)]);
        let both = [&c, &g];
        assert_eq!(
            merged(&both, "informe", SortKey::Match),
            ["G:\\docs\\informe", "C:\\b\\informe viejo.pdf", "C:\\informes.zip", "G:\\docs\\informes.zip", "C:\\a\\mi informe.txt"]
        );
        assert_eq!(
            merged(&both, "informe", SortKey::Name),
            ["G:\\docs\\informe", "C:\\b\\informe viejo.pdf", "C:\\informes.zip", "G:\\docs\\informes.zip", "C:\\a\\mi informe.txt"]
        );
        assert_eq!(
            merged(&both, "informe", SortKey::Path),
            ["C:\\a\\mi informe.txt", "C:\\b\\informe viejo.pdf", "C:\\informes.zip", "G:\\docs\\informe", "G:\\docs\\informes.zip"]
        );
        assert_eq!(merged(&both, "informe", SortKey::Date)[..2], ["G:\\docs\\informe".to_string(), "C:\\b\\informe viejo.pdf".to_string()]);
        assert_eq!(merged(&both, "informe", SortKey::Size)[..2], ["C:\\b\\informe viejo.pdf".to_string(), "C:\\a\\mi informe.txt".to_string()]);
    }

    #[test]
    fn a_cancelled_merge_gives_nothing() {
        let c = fake_index_at("C:", &[("C:\\foto.jpg", 1, 0)]);
        let g = fake_index_at("G:", &[("G:\\foto.png", 1, 0)]);
        let q = parse("foto", &clock());
        let per = vec![(0, &c, search(&c, &q, SortKey::Name, &|| false).unwrap()), (1, &g, search(&g, &q, SortKey::Name, &|| false).unwrap())];
        assert!(merge(&per, &q, SortKey::Name, &|| true).is_none());
        assert_eq!(merge(&per, &q, SortKey::Name, &|| false).unwrap().len(), 2);
    }

    #[test]
    fn search_cancel_returns_none() {
        let idx = fake_index(&[("C:\\a\\foto.jpg", 1, 0)]);
        let q = parse("foto", &clock());
        assert!(search(&idx, &q, SortKey::Match, &|| true).is_none());
        assert_eq!(search(&idx, &q, SortKey::Match, &|| false).unwrap().len(), 1);
    }

    #[test]
    fn search_allocates_per_block_not_per_entry() {
        // The counter sees what the pool's threads allocate.
        let (v, allocs) = crate::testutil::allocations_in(|| (0..5_000u32).into_par_iter().map(|i| vec![i; 4]).collect::<Vec<_>>());
        assert!(v.len() == 5_000 && allocs >= 5_000, "{allocs} allocations counted for 5000 vectors");
        let idx = crate::testutil::realistic_index(300_000);
        let q = parse("e", &clock());
        for sort in [SortKey::Match, SortKey::Name] {
            let (hits, allocs) = crate::testutil::allocations_in(|| search(&idx, &q, sort, &|| false).unwrap().len());
            println!("{sort:?}: {hits} hits, {allocs} allocations");
            assert!(hits > 100_000, "{sort:?}: {hits} hits");
            assert!(allocs < 2_000, "{sort:?}: {allocs} allocations for {hits} hits");
        }
    }

    /// Release only: `cargo test --release --lib search_1_5m_p95 -- --ignored --nocapture`. The 50 ms goal is
    /// reported, not asserted.
    #[test]
    #[ignore]
    fn search_1_5m_p95() {
        let idx = crate::testutil::realistic_index(1_500_000);
        for query in crate::testutil::SYNTH_QUERIES {
            let q = parse(query, &clock());
            let mut times: Vec<f64> = Vec::new();
            let mut hits = 0;
            for _ in 0..20 {
                let t = std::time::Instant::now();
                hits = search(&idx, &q, SortKey::Match, &|| false).unwrap().len();
                times.push(t.elapsed().as_secs_f64() * 1000.0);
            }
            times.sort_by(|a, b| a.partial_cmp(b).unwrap());
            let p95 = times[(times.len() as f64 * 0.95).ceil() as usize - 1];
            println!("{query:>24}: {hits} hits, min {:.1} ms, median {:.1} ms, p95 {p95:.1} ms (goal 50 ms)", times[0], times[times.len() / 2]);
            assert!(hits > 0, "{query:?}");
        }
    }
}
