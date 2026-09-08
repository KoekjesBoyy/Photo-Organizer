//! Loading and saving `settings.json`.

use std::path::Path;

use anyhow::{Context, Result};

use crate::manifest::write_atomic;
use crate::types::Settings;

/// Load settings; a missing file gives the defaults, and an unreadable/corrupt file also
/// falls back to the defaults (with a warning) so the app always starts.
pub fn load(path: &Path) -> Settings {
    match std::fs::read(path) {
        Ok(bytes) => match serde_json::from_slice::<Settings>(&bytes) {
            Ok(s) => s,
            Err(e) => {
                log::warn!("settings file {} is unreadable ({e}); using defaults", path.display());
                Settings::default()
            }
        },
        Err(_) => Settings::default(),
    }
}

/// Save settings atomically (temp file + rename), creating the folder if needed.
pub fn save(path: &Path, settings: &Settings) -> Result<()> {
    let json = serde_json::to_vec_pretty(settings).context("serializing settings")?;
    write_atomic(path, &json)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_fallbacks() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("cfg/settings.json");
        assert_eq!(load(&p), Settings::default());
        let mut s = Settings::default();
        s.strictness = 75;
        s.last_source = Some("/photos".into());
        save(&p, &s).unwrap();
        assert_eq!(load(&p), s);
        std::fs::write(&p, b"{ broken").unwrap();
        assert_eq!(load(&p), Settings::default());
    }
}
