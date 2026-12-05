//! `--measure-queries <file>` (only for scripts/measure-gpui.mjs): once the file exists and a disk is indexed, its
//! lines are typed into the box one every 2 s, as if typed by hand; then the box is emptied. The script creates the
//! file when the rest phase ends, so the app sits idle until then.
use std::time::Duration;

pub use alphadisk_lib::measure::{read_queries, ARG};

/// How long each query stays in the box.
pub const EVERY: Duration = Duration::from_secs(2);
/// How often the app looks for the file.
pub const POLL: Duration = Duration::from_millis(500);
