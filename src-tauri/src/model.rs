//! Types shared with the frontend (`src/model.ts`), serialized as camelCase.
use serde::{Deserialize, Serialize};

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Category {
    Video = 0,
    Images = 1,
    Docs = 2,
    Dev = 3,
    Models = 4,
    Apps = 5,
    AppData = 6,
    Archives = 7,
    System = 8,
    Other = 9,
}

pub const CATEGORY_COUNT: usize = 10;

impl Category {
    pub fn from_u8(v: u8) -> Category {
        match v {
            0 => Category::Video,
            1 => Category::Images,
            2 => Category::Docs,
            3 => Category::Dev,
            4 => Category::Models,
            5 => Category::Apps,
            6 => Category::AppData,
            7 => Category::Archives,
            8 => Category::System,
            _ => Category::Other,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Mft,
    Walk,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    Loading,
    Scanning,
    Building,
    CatchingUp,
    Ready,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SortKey {
    Match,
    Name,
    Size,
    Date,
    Path,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EntryRow {
    /// `(vol_idx << 32) | id`
    pub key: u64,
    pub id: u32,
    pub name: String,
    pub dir: String,
    pub is_dir: bool,
    pub size: u64,
    /// Folders: of the whole subtree.
    pub alloc: u64,
    /// Unix seconds.
    pub mtime: i64,
    /// Folders: dominant category.
    pub cat: u8,
    /// `"C:"`
    pub volume: String,
    pub cloud: bool,
    pub deleted: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VolumeInfo {
    pub letter: String,
    pub label: String,
    pub fs: String,
    pub capacity: u64,
    pub free: u64,
    pub cloud: bool,
    pub selected: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VolumeStatus {
    pub letter: String,
    pub mode: Mode,
    pub phase: Phase,
    pub files: u64,
    pub bytes: u64,
    pub by_cat: [u64; CATEGORY_COUNT],
    pub capacity: u64,
    pub free: u64,
    pub up_to_date: bool,
    /// The index on screen can be behind the disk: a saved one until a new pass (or the journal) brings it up to
    /// date, or one whose live changes were lost until it is walked again. Never during a first pass.
    pub stale: bool,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppStatus {
    pub elevated: bool,
    pub first_run: bool,
    pub volumes: Vec<VolumeStatus>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchPage {
    pub gen: u64,
    pub total: u64,
    pub rows: Vec<EntryRow>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serializes_camel_case() {
        assert_eq!(serde_json::to_string(&Phase::CatchingUp).unwrap(), "\"catchingUp\"");
        assert_eq!(serde_json::to_string(&Mode::Mft).unwrap(), "\"mft\"");
        assert_eq!(Category::from_u8(8), Category::System);
    }
}
