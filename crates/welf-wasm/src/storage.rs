// SPDX-FileCopyrightText: 2026 Dirk Nehring <dnehring@gmx.net>
// SPDX-License-Identifier: AGPL-3.0-only

//! Browser-local save and score storage.

use std::io;

use web_sys::{Storage, Window};
use welf_core::storage::{Slot, Store};

/// Access to the current origin's storage when the browser permits it.
pub struct BrowserStore(Option<Storage>);

impl BrowserStore {
    /// Connect to storage without preventing startup if access is blocked.
    pub fn open(window: &Window) -> Self {
        Self(window.local_storage().ok().flatten())
    }

    /// Get browser storage or explain why this operation cannot proceed.
    fn storage(&self) -> io::Result<&Storage> {
        self.0.as_ref().ok_or_else(|| io::Error::other("Browser storage is unavailable"))
    }
}

impl Store for BrowserStore {
    fn read(&self, slot: Slot) -> io::Result<Option<String>> {
        self.storage()?
            .get_item(slot.key())
            .map_err(|_| io::Error::other("Could not read browser storage"))
    }

    fn write(&self, slot: Slot, value: &str) -> io::Result<()> {
        self.storage()?
            .set_item(slot.key(), value)
            .map_err(|_| io::Error::other("Could not write browser storage"))
    }
}
