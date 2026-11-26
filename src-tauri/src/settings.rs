//! `settings.json` in the data folder: which volumes are indexed and whether the first run happened.
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub volumes: Vec<String>,
    pub first_run_done: bool,
}

impl Settings {
    const FILE: &'static str = "settings.json";

    /// Missing or unreadable files give the defaults (first run).
    pub fn load(dir: &Path) -> Settings {
        std::fs::read_to_string(dir.join(Self::FILE)).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }

    pub fn save(&self, dir: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let tmp = dir.join("settings.json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?)?;
        std::fs::rename(&tmp, dir.join(Self::FILE))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_roundtrip_and_defaults() {
        let t = tempfile::tempdir().unwrap();
        assert_eq!(Settings::load(t.path()), Settings::default());
        let s = Settings { volumes: vec!["C:".into(), "G:".into()], first_run_done: true };
        s.save(t.path()).unwrap();
        assert_eq!(Settings::load(t.path()), s);
        let raw = std::fs::read_to_string(t.path().join("settings.json")).unwrap();
        assert!(raw.contains("firstRunDone"));
    }
}
