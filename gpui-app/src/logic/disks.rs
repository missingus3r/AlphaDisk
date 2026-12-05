//! The disk figures under the grid: total, used and free of each local disk and of all of them together
//! (src/disks.ts).
use alphadisk_lib::model::{VolumeInfo, VolumeStatus};
use std::collections::HashMap;

/// How much room is left, as a color: green from 25 % free, amber from 10 %, red below.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FreeLevel {
    Ok,
    Warn,
    Low,
}

pub fn free_level(free: u64, capacity: u64) -> FreeLevel {
    if capacity == 0 {
        return FreeLevel::Low;
    }
    let share = free as f64 / capacity as f64;
    if share >= 0.25 {
        FreeLevel::Ok
    } else if share >= 0.1 {
        FreeLevel::Warn
    } else {
        FreeLevel::Low
    }
}

/// Whole percent free, rounded down: 24,9 % shows «24 %», amber like its color.
pub fn free_percent(free: u64, capacity: u64) -> u64 {
    if capacity == 0 {
        return 0;
    }
    (free as f64 / capacity as f64 * 100.0 + 1e-9).floor() as u64
}

/// A disk, or all of them (`letter` None). `indexed`: it can be picked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiskCard {
    pub letter: Option<String>,
    pub label: String,
    pub capacity: u64,
    pub used: u64,
    pub free: u64,
    pub indexed: bool,
}

/// «Todos» and then every local disk (Drive adds no room of its own), in the order of the volume list. An indexed
/// disk takes its numbers from its status; a disk with no capacity is left out, and a single disk gets no «Todos».
pub fn disk_cards(infos: &[VolumeInfo], statuses: &HashMap<String, VolumeStatus>) -> Vec<DiskCard> {
    let mut disks = Vec::new();
    for v in infos.iter().filter(|v| !v.cloud) {
        let s = statuses.get(&v.letter);
        let capacity = s.map(|s| s.capacity).filter(|&c| c > 0).unwrap_or(v.capacity);
        let free = capacity.min(s.map_or(v.free, |s| s.free));
        if capacity == 0 {
            continue;
        }
        disks.push(DiskCard { letter: Some(v.letter.clone()), label: v.label.clone(), capacity, used: capacity - free, free, indexed: s.is_some() });
    }
    if disks.len() < 2 {
        return disks;
    }
    let sum = |f: fn(&DiskCard) -> u64| disks.iter().map(f).sum();
    let all = DiskCard { letter: None, label: String::new(), capacity: sum(|d| d.capacity), used: sum(|d| d.used), free: sum(|d| d.free), indexed: false };
    std::iter::once(all).chain(disks).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use alphadisk_lib::model::{Mode, Phase, CATEGORY_COUNT};

    const GB: u64 = 1024 * 1024 * 1024;

    fn info(letter: &str, capacity: u64, free: u64) -> VolumeInfo {
        VolumeInfo { letter: letter.into(), label: String::new(), fs: "ext4".into(), capacity, free, cloud: false, selected: true }
    }
    fn status(letter: &str, capacity: u64, free: u64) -> VolumeStatus {
        VolumeStatus {
            letter: letter.into(),
            mode: Mode::Walk,
            phase: Phase::Ready,
            files: 0,
            bytes: 0,
            by_cat: [0; CATEGORY_COUNT],
            capacity,
            free,
            up_to_date: true,
            stale: false,
            error: None,
        }
    }
    fn map(v: Vec<VolumeStatus>) -> HashMap<String, VolumeStatus> {
        v.into_iter().map(|s| (s.letter.clone(), s)).collect()
    }

    #[test]
    fn level_green_from_25_percent() {
        assert_eq!(free_level(25, 100), FreeLevel::Ok);
        assert_eq!(free_level(249, 1000), FreeLevel::Warn);
    }

    #[test]
    fn level_amber_from_10_red_under() {
        assert_eq!(free_level(10, 100), FreeLevel::Warn);
        assert_eq!(free_level(99, 1000), FreeLevel::Low);
        assert_eq!(free_level(0, 100), FreeLevel::Low);
        assert_eq!(free_level(0, 0), FreeLevel::Low, "no capacity: red, not a division by zero");
    }

    #[test]
    fn percent_rounds_down() {
        assert_eq!(free_percent(249, 1000), 24);
        assert_eq!(free_percent(99, 1000), 9);
        assert_eq!(free_percent(1000, 1000), 100);
        assert_eq!(free_percent(5, 0), 0);
        assert_eq!(free_percent(0, 0), 0);
    }

    #[test]
    fn todos_first_the_sum_of_local_disks_without_drive() {
        let mut d = info("/media/d", 1000 * GB, 100 * GB);
        d.selected = false;
        let mut g = info("G:", 15 * GB, 4 * GB);
        g.cloud = true;
        let cards = disk_cards(&[info("/", 900 * GB, 300 * GB), d, g], &map(vec![status("/", 900 * GB, 300 * GB), status("G:", 15 * GB, 4 * GB)]));
        assert_eq!(cards.iter().map(|c| c.letter.clone()).collect::<Vec<_>>(), [None, Some("/".into()), Some("/media/d".into())]);
        assert_eq!((cards[0].capacity, cards[0].free, cards[0].used), (1900 * GB, 400 * GB, 1500 * GB));
        assert_eq!((cards[1].capacity, cards[1].free, cards[1].used, cards[1].indexed), (900 * GB, 300 * GB, 600 * GB, true));
        assert!(!cards[2].indexed);
    }

    #[test]
    fn a_single_local_disk_has_no_todos() {
        let mut g = info("G:", 15 * GB, 4 * GB);
        g.cloud = true;
        let cards = disk_cards(&[info("/", 900 * GB, 300 * GB), g], &HashMap::new());
        assert_eq!(cards.iter().map(|c| c.letter.clone()).collect::<Vec<_>>(), [Some("/".into())]);
    }

    #[test]
    fn a_disk_with_no_capacity_is_left_out() {
        let cards = disk_cards(&[info("/", 900 * GB, 300 * GB), info("/media/sd", 0, 0)], &HashMap::new());
        assert_eq!(cards.len(), 1);
    }

    #[test]
    fn the_indexed_status_wins_over_the_volume_list() {
        let cards = disk_cards(&[info("/", 900 * GB, 300 * GB), info("/home", 1000 * GB, 100 * GB)], &map(vec![status("/", 900 * GB, 250 * GB)]));
        assert_eq!((cards[1].free, cards[1].used), (250 * GB, 650 * GB));
        assert_eq!(cards[0].free, 350 * GB);
    }
}
