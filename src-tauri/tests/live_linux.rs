//! Live test on this machine's real `/` (Linux; ignored by default). Only reads the disk, except for one fresh
//! folder under the home that it creates and deletes to see live changes.
//!
//! `cargo test --release --test live_linux -- --ignored --nocapture --test-threads=1`
#![cfg(target_os = "linux")]
use alphadisk_lib::engine::{Engine, Sink};
use alphadisk_lib::model::{Phase, SortKey, VolumeStatus};
use std::sync::Arc;
use std::time::{Duration, Instant};

struct Quiet;
impl Sink for Quiet {
    fn progress(&self, _: &VolumeStatus) {}
    fn changed(&self, _: &str) {}
    fn reset(&self, _: &str) {}
}

fn status(e: &Engine) -> VolumeStatus {
    e.status().volumes.into_iter().find(|v| v.letter == "/").expect("/ is indexed")
}

fn rss_mb() -> f64 {
    let text = std::fs::read_to_string("/proc/self/status").unwrap();
    let kb: f64 = text.lines().find_map(|l| l.strip_prefix("VmRSS:")).unwrap().trim().trim_end_matches("kB").trim().parse().unwrap();
    kb / 1024.0
}

#[test]
#[ignore]
fn root_is_indexed_searched_and_followed() {
    let data = tempfile::tempdir().unwrap();
    let e = Engine::new(data.path().to_path_buf(), Arc::new(Quiet), false);
    let start = Instant::now();
    e.add_root("/", "/".into(), false);
    while status(&e).phase != Phase::Ready {
        assert!(start.elapsed() < Duration::from_secs(120), "{:?}", status(&e));
        std::thread::sleep(Duration::from_millis(20));
    }
    let s = status(&e);
    println!("index /: {} files, {:.1} GB in {:.2} s (up to date: {}), RSS {:.0} MB", s.files, s.bytes as f64 / 1e9, start.elapsed().as_secs_f64(), s.up_to_date, rss_mb());
    assert!(s.up_to_date, "inotify follows the whole volume");
    // What `df` says is used, against what the index counts.
    let (cap, free) = (s.capacity as f64, s.free as f64);
    println!("capacity {:.1} GB, free {:.1} GB, indexed {:.1} GB", cap / 1e9, free / 1e9, s.bytes as f64 / 1e9);

    let mut times: Vec<f64> = Vec::new();
    for q in ["a", "e", "lib", "config", ".so", "ext:png", "readme", "año", ">100mb", "usr\\lib", "tipo:videos", "foo bar"] {
        for _ in 0..3 {
            let t = Instant::now();
            let p = e.search(q, SortKey::Match);
            times.push(t.elapsed().as_secs_f64() * 1000.0);
            assert!(p.rows.len() <= 200);
        }
    }
    times.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let p95 = times[(times.len() as f64 * 0.95) as usize - 1];
    println!("search: p50 {:.1} ms, p95 {:.1} ms, max {:.1} ms", times[times.len() / 2], p95, times.last().unwrap());

    // A live change under the home: created, then seen by search.
    let home = std::env::var("HOME").unwrap();
    let dir = tempfile::Builder::new().prefix("alphadisk-vivo-").tempdir_in(&home).unwrap();
    let name = format!("alphadisk-cambio-en-vivo-{}.txt", std::process::id());
    let t = Instant::now();
    std::fs::write(dir.path().join(&name), b"hola").unwrap();
    while e.search(&name, SortKey::Match).total == 0 {
        assert!(t.elapsed() < Duration::from_secs(5), "the change never showed up");
        std::thread::sleep(Duration::from_millis(20));
    }
    println!("live change visible in {:.0} ms", t.elapsed().as_secs_f64() * 1000.0);
    std::fs::remove_file(dir.path().join(&name)).unwrap();
    let t = Instant::now();
    while e.search(&name, SortKey::Match).rows.iter().any(|r| !r.deleted) {
        assert!(t.elapsed() < Duration::from_secs(5), "the removal never showed up");
        std::thread::sleep(Duration::from_millis(20));
    }
    println!("removal visible in {:.0} ms", t.elapsed().as_secs_f64() * 1000.0);

    // Saved and loaded again.
    let t = Instant::now();
    e.save_snapshots();
    println!("snapshot saved in {:.0} ms", t.elapsed().as_secs_f64() * 1000.0);
    e.set_volumes(Vec::new());
    let e2 = Engine::new(data.path().to_path_buf(), Arc::new(Quiet), false);
    let t = Instant::now();
    e2.add_root("/", "/".into(), false);
    while status(&e2).files == 0 {
        assert!(t.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(5));
    }
    println!("saved index on screen in {:.0} ms ({:?})", t.elapsed().as_secs_f64() * 1000.0, status(&e2).phase);
    e2.set_volumes(Vec::new());
}
