// SPDX-FileCopyrightText: 2026 Dirk Nehring <dnehring@gmx.net>
// SPDX-License-Identifier: AGPL-3.0-only

//! Load the browser's registered WL6 resource buffers.

use std::sync::Arc;
use welf_assets::{DataSet, audio::AudioArchive};

/// Decode the graphics, maps and original audio archive in browser load order.
pub fn parse_dataset(buffers: Vec<Vec<u8>>) -> Result<(Arc<DataSet>, AudioArchive), String> {
    let [maphead, maps, swap, graphics, head, dict, audio, audio_head] =
        buffers.try_into().map_err(|buffers: Vec<Vec<u8>>| {
            format!("expected 8 .WL6 buffers, got {}", buffers.len())
        })?;
    let dataset = DataSet::parse(&maphead, &maps, &swap, &graphics, &head, &dict)
        .map_err(|error| error.to_string())?;
    let archive = AudioArchive::parse(audio, &audio_head).map_err(|error| error.to_string())?;
    Ok((Arc::new(dataset), archive))
}
