//! How the grid's cells are split between categories, "analyzing" and free space (src/grid/cells.ts).

/// A category id (0–9), the used space not indexed yet, or free space.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CellKind {
    Cat(u8),
    Analyzing,
    Free,
}

/// Columns of the 7-row grid for a width in px: 40 to 70.
pub fn columns_for(width: f32) -> usize {
    ((width / 14.0).floor().max(40.0) as usize).min(70)
}

/// Largest remainder method over the categories from largest to smallest, then `analyzing = max(0, used - indexed)`,
/// then `free = capacity - used` (only `with_free`). Every category with bytes gets at least one cell, taken from
/// whatever holds the most cells. Always returns exactly `cells` items.
pub fn allocate_cells(by_cat: &[u64], capacity: u64, used: u64, indexed: u64, cells: usize, with_free: bool) -> Vec<CellKind> {
    let n = cells;
    let mut items: Vec<(CellKind, f64)> = by_cat.iter().enumerate().filter(|(_, &b)| b > 0).map(|(id, &b)| (CellKind::Cat(id as u8), b as f64)).collect();
    // Largest first; ties by id (the sort is stable and ids come in order).
    items.sort_by(|a, b| b.1.total_cmp(&a.1));
    items.push((CellKind::Analyzing, used.saturating_sub(indexed) as f64));
    items.push((CellKind::Free, if with_free { capacity.saturating_sub(used) as f64 } else { 0.0 }));
    let free = items.len() - 1;

    let mut sum: f64 = items.iter().map(|c| c.1).sum();
    // The volume's capacity is the total; when the index runs ahead of the volume's numbers (estimates) the sum
    // wins, and when it falls short the rest is free space.
    if with_free && capacity as f64 > sum {
        items[free].1 += capacity as f64 - sum;
        sum = capacity as f64;
    }
    if sum <= 0.0 {
        return vec![CellKind::Free; n];
    }

    let quota: Vec<f64> = items.iter().map(|c| c.1 / sum * n as f64).collect();
    let mut count: Vec<usize> = quota.iter().map(|q| q.floor() as usize).collect();
    let mut left = n - count.iter().sum::<usize>();
    let mut by_remainder: Vec<usize> = (0..items.len()).collect();
    by_remainder.sort_by(|&a, &b| (quota[b] - count[b] as f64).total_cmp(&(quota[a] - count[a] as f64)).then(a.cmp(&b)));
    let mut r = 0;
    while left > 0 {
        count[by_remainder[r]] += 1;
        r = (r + 1) % by_remainder.len();
        left -= 1;
    }

    // Tiny categories still show up: one cell each, taken from the largest holder.
    for i in 0..items.len() {
        if !matches!(items[i].0, CellKind::Cat(_)) || count[i] > 0 {
            continue;
        }
        let mut max = 0;
        for j in 0..count.len() {
            if count[j] > count[max] {
                max = j;
            }
        }
        if count[max] > 1 {
            count[max] -= 1;
            count[i] = 1;
        }
    }

    items.iter().zip(count).flat_map(|(c, k)| std::iter::repeat_n(c.0, k)).collect()
}

#[cfg(test)]
mod tests {
    use super::CellKind::{Analyzing as A, Cat, Free as F};
    use super::*;

    fn cats(m: &[(usize, u64)]) -> Vec<u64> {
        let mut v = vec![0; 10];
        for &(i, b) in m {
            v[i] = b;
        }
        v
    }
    fn count(cells: &[CellKind], k: CellKind) -> usize {
        cells.iter().filter(|&&c| c == k).count()
    }

    #[test]
    fn allocates_proportionally() {
        assert_eq!(allocate_cells(&cats(&[(0, 500), (1, 250)]), 1000, 750, 750, 8, true), [Cat(0), Cat(0), Cat(0), Cat(0), Cat(1), Cat(1), F, F]);
    }

    #[test]
    fn analyzing_fills_unindexed_used() {
        assert_eq!(allocate_cells(&cats(&[(0, 250)]), 1000, 750, 250, 4, true), [Cat(0), A, A, F]);
    }

    #[test]
    fn tiny_nonzero_category_gets_one_cell() {
        let cells = allocate_cells(&cats(&[(0, 990), (2, 10)]), 1000, 1000, 1000, 10, true);
        assert_eq!(count(&cells, Cat(0)), 9);
        assert_eq!(count(&cells, Cat(2)), 1);
        assert_eq!(cells.last(), Some(&Cat(2)));
    }

    #[test]
    fn without_free_uses_sum() {
        assert_eq!(allocate_cells(&cats(&[(3, 300), (5, 100)]), 1_000_000, 400, 400, 4, false), [Cat(3), Cat(3), Cat(3), Cat(5)]);
        assert_eq!(allocate_cells(&cats(&[(3, 300)]), 1_000_000, 400, 300, 4, false), [Cat(3), Cat(3), Cat(3), A]);
    }

    #[test]
    fn categories_go_from_largest_to_smallest() {
        assert_eq!(allocate_cells(&cats(&[(1, 100), (4, 300)]), 400, 400, 400, 4, true), [Cat(4), Cat(4), Cat(4), Cat(1)]);
    }

    #[test]
    fn empty_volume_is_all_free_and_nothing_at_all_gives_free_cells() {
        assert_eq!(allocate_cells(&cats(&[]), 1000, 0, 0, 3, true), [F, F, F]);
        assert_eq!(allocate_cells(&cats(&[]), 0, 0, 0, 3, false), [F, F, F]);
        assert_eq!(allocate_cells(&[0; 10], 0, 0, 0, 280, true), vec![F; 280], "no capacity: no division by zero");
    }

    #[test]
    fn always_returns_exactly_cells() {
        let mut seed: u64 = 42;
        let mut rnd = move || {
            seed = (seed * 1103515245 + 12345) % 2147483648;
            seed as f64 / 2147483648.0
        };
        for _ in 0..200 {
            let by_cat: Vec<u64> = (0..10).map(|_| if rnd() < 0.4 { 0 } else { (rnd().powi(4) * 1e12) as u64 }).collect();
            let indexed: u64 = by_cat.iter().sum();
            let used = (indexed as f64 * (0.5 + rnd())) as u64;
            let capacity = used + (rnd() * 1e12) as u64;
            let cells = 1 + (rnd() * 490.0) as usize;
            let with_free = rnd() < 0.7;
            let out = allocate_cells(&by_cat, capacity, used, indexed, cells, with_free);
            assert_eq!(out.len(), cells);
            let nonzero = by_cat.iter().filter(|&&b| b > 0).count();
            if nonzero < cells {
                for (i, &b) in by_cat.iter().enumerate() {
                    if b > 0 {
                        assert!(count(&out, Cat(i as u8)) > 0);
                    }
                }
            }
        }
    }

    #[test]
    fn columns_between_40_and_70() {
        assert_eq!(columns_for(300.0), 40);
        assert_eq!(columns_for(840.0), 60);
        assert_eq!(columns_for(1144.0), 70);
    }
}
