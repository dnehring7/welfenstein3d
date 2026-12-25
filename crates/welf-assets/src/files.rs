// SPDX-FileCopyrightText: 2026 Dirk Nehring <dnehring@gmx.net>
// SPDX-License-Identifier: AGPL-3.0-only

//! Read local resource files with their paths in I/O errors.

use std::io;
use std::path::Path;

/// Read a named resource from the supplied directory.
pub fn read_resource(directory: &Path, name: &str) -> io::Result<Vec<u8>> {
    let path = directory.join(name);
    std::fs::read(&path)
        .map_err(|error| io::Error::new(error.kind(), format!("{}: {error}", path.display())))
}
