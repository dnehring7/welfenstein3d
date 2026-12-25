// SPDX-FileCopyrightText: 2026 Dirk Nehring <dnehring@gmx.net>
// SPDX-License-Identifier: AGPL-3.0-only

//! Device-local desktop saves and scores.

use std::io::{self, Write};
use std::path::PathBuf;

use welf_core::storage::{Slot, Store};

/// Desktop save directory.
pub struct DesktopStore(PathBuf);

impl DesktopStore {
    /// Resolve the game data directory for the current desktop user.
    pub fn open() -> Self {
        let directory = std::env::var_os("APPDATA")
            .or_else(|| std::env::var_os("XDG_DATA_HOME"))
            .map(PathBuf::from)
            .or_else(|| std::env::home_dir().map(|dir| dir.join(".local/share")))
            .unwrap_or_else(|| PathBuf::from("."));
        Self(directory.join("Welfenstein3D"))
    }

    /// Locate the file for a save or score slot.
    fn path(&self, slot: Slot) -> PathBuf {
        self.0.join(format!("{}.json", slot.key()))
    }
}

impl Store for DesktopStore {
    fn read(&self, slot: Slot) -> io::Result<Option<String>> {
        match std::fs::read_to_string(self.path(slot)) {
            Ok(data) => Ok(Some(data)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn write(&self, slot: Slot, value: &str) -> io::Result<()> {
        std::fs::create_dir_all(&self.0)?;
        let mut pending = tempfile::NamedTempFile::new_in(&self.0)?;
        pending.write_all(value.as_bytes())?;
        pending.as_file().sync_all()?;
        pending.persist(self.path(slot))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_save_replaces_the_local_slot() {
        let directory = tempfile::tempdir().unwrap();
        let store = DesktopStore(directory.path().join("game-data"));
        assert_eq!(store.read(Slot::Save).unwrap(), None);
        store.write(Slot::Save, "first run").unwrap();
        store.write(Slot::Scores, "high scores").unwrap();
        store.write(Slot::Save, "second run").unwrap();
        assert_eq!(store.read(Slot::Save).unwrap().as_deref(), Some("second run"));
        assert_eq!(store.read(Slot::Scores).unwrap().as_deref(), Some("high scores"));
    }
}
