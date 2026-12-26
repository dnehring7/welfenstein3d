// SPDX-FileCopyrightText: 2026 Dirk Nehring <dnehring@gmx.net>
// SPDX-License-Identifier: AGPL-3.0-only

//! Load one registered resource set from disk or from fetched buffers.

use std::io;
use std::path::Path;

use crate::audio::AudioArchive;
use crate::{DataSet, ParseError};

/// Resource names in the order taken by [`parse_resources`].
const FILES: [&str; 8] = [
    "MAPHEAD.WL6",
    "GAMEMAPS.WL6",
    "VSWAP.WL6",
    "VGAGRAPH.WL6",
    "VGAHEAD.WL6",
    "VGADICT.WL6",
    "AUDIOT.WL6",
    "AUDIOHED.WL6",
];

/// Decode the maps, graphics and audio from MAPHEAD, GAMEMAPS, VSWAP, VGAGRAPH,
/// VGAHEAD, VGADICT, AUDIOT and AUDIOHED.
///
/// # Errors
///
/// Returns an error when a resource holds invalid data.
pub fn parse_resources(files: [Vec<u8>; 8]) -> Result<(DataSet, AudioArchive), ParseError> {
    let [maphead, maps, swap, graphics, head, dict, audio, audio_head] = files;
    let dataset = DataSet::parse(&maphead, &maps, &swap, &graphics, &head, &dict)?;
    Ok((dataset, AudioArchive::parse(audio, &audio_head)?))
}

/// Read and decode the maps, graphics and audio in a local WL6 resource directory.
///
/// # Errors
///
/// Returns an error when a resource cannot be read or its data is invalid.
pub fn read_resources(directory: &Path) -> io::Result<(DataSet, AudioArchive)> {
    let mut files = <[Vec<u8>; 8]>::default();
    for (data, name) in files.iter_mut().zip(FILES) {
        let path = directory.join(name);
        *data = std::fs::read(&path).map_err(|error| {
            io::Error::new(error.kind(), format!("{}: {error}", path.display()))
        })?;
    }
    parse_resources(files).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}
