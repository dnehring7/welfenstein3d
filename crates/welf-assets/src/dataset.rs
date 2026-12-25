// SPDX-FileCopyrightText: 2026 Dirk Nehring <dnehring@gmx.net>
// SPDX-License-Identifier: AGPL-3.0-only

//! `DataSet`: the whole registered game data parsed once from the original
//! `.WL6` files at startup. No generated assets, no `include_bytes!` of
//! game data — just the byte buffers and the decoders in [`crate::format`].

use std::{io, path::Path};

use crate::files::read_resource;
use crate::format::{
    ParseError, Result, carmack_expand, huff_expand, i32_at, rlew_expand, u16_at, u32_at,
};
use crate::image::{Image, from_indices};

/// One decoded 64x64 level: tile plane (walls/floors/doors) and object plane.
#[derive(Debug, Clone)]
pub struct RawLevel {
    /// Zero-based map index across all episodes.
    pub index: usize,
    /// Zero-based episode containing this map.
    pub episode: usize,
    /// Map name stored in the level header.
    pub name: String,
    /// Row-major tile plane for walls, floors and doors.
    pub tiles: Vec<u16>,
    /// Row-major object plane for spawns, pickups and patrol markers.
    pub objects: Vec<u16>,
}

/// Decoded wall texture page (64x64 row-major palette indices).
#[derive(Debug)]
pub struct Texture {
    /// Texture width in pixels.
    pub width: usize,
    /// Texture height in pixels.
    pub height: usize,
    /// Row-major indices into the VGA palette.
    pub pixels: Vec<u8>,
}

/// Decoded sprite with row-major palette indices and per-pixel coverage.
#[derive(Debug)]
pub struct Sprite {
    /// Width of the decoded sprite canvas in pixels.
    pub width: usize,
    /// Height of the decoded sprite canvas in pixels.
    pub height: usize,
    /// Row-major VGA palette indices.
    pub pixels: Vec<u8>,
    /// Per-pixel coverage in the same order as the palette indices.
    pub opaque: Vec<bool>,
}

/// Decoded VGAGRAPH pic (menu art).
#[derive(Debug)]
pub struct Pic {
    /// Picture width in pixels.
    pub width: usize,
    /// Picture height in pixels.
    pub height: usize,
    /// Row-major VGA palette indices.
    pub pixels: Vec<u8>,
}

/// Maps and graphic data decoded from one registered resource set.
#[derive(Debug)]
pub struct DataSet {
    /// Decoded maps in archive order.
    pub levels: Vec<RawLevel>,
    /// Original VSWAP archive data.
    vswap: Vec<u8>,
    /// Byte offset and length of each VSWAP chunk.
    vswap_chunks: Vec<(u32, u16)>,
    /// VSWAP chunk index of the first sprite.
    spr_start: u16,
    /// VSWAP chunk index of the first digitized sound page.
    snd_start: u16,
    /// Audio page table: (`start_page`, `length_bytes`) per digi sound.
    digi_table: Vec<(u16, u16)>,
    /// Original VGAGRAPH archive data.
    vgagraph: Vec<u8>,
    /// Chunk boundaries from VGAHEAD.
    vgahead_offsets: Vec<u32>,
    /// Huffman dictionary used by VGAGRAPH.
    vgadic: Vec<u8>,
    /// Width and height of each picture in the graphics archive.
    pictable: Vec<(i16, i16)>,
}

/// Width of a map plane in tiles.
const MAP_W: usize = 64;
/// Height of a map plane in tiles.
const MAP_H: usize = 64;
/// Byte count of a wall page with one index per pixel.
const WALL_SIZE: usize = 64 * 64;

/// Convert a missing field into a format error with context.
fn need<T>(v: Option<T>, msg: &'static str) -> Result<T> {
    v.ok_or(ParseError(msg))
}

impl DataSet {
    /// Read and decode the maps and graphics in a local WL6 resource directory.
    ///
    /// # Errors
    ///
    /// Returns an error when a resource cannot be read or its data is invalid.
    pub fn read_from(directory: &Path) -> io::Result<Self> {
        Self::parse(
            &read_resource(directory, "MAPHEAD.WL6")?,
            &read_resource(directory, "GAMEMAPS.WL6")?,
            &read_resource(directory, "VSWAP.WL6")?,
            &read_resource(directory, "VGAGRAPH.WL6")?,
            &read_resource(directory, "VGAHEAD.WL6")?,
            &read_resource(directory, "VGADICT.WL6")?,
        )
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
    }

    /// Validate the index files and load the available levels.
    ///
    /// # Errors
    ///
    /// Returns an error for missing levels or corrupt map and asset indices.
    pub fn parse(
        maphead: &[u8],
        gamemaps: &[u8],
        vswap: &[u8],
        vgagraph: &[u8],
        vgahead: &[u8],
        vgadic: &[u8],
    ) -> Result<Self> {
        let levels = parse_levels(maphead, gamemaps)?;
        if levels.is_empty() {
            return Err(ParseError("gamemaps: no playable levels"));
        }

        let num_chunks = need(u16_at(vswap, 0), "vswap: truncated header")? as usize;
        let spr_start = need(u16_at(vswap, 2), "vswap: truncated header")?;
        let snd_start = need(u16_at(vswap, 4), "vswap: truncated header")?;
        let off_base = 6;
        let len_base = off_base + num_chunks * 4;
        let mut chunks = Vec::with_capacity(num_chunks);
        for i in 0..num_chunks {
            let off = need(u32_at(vswap, off_base + i * 4), "vswap: truncated offsets")?;
            let len = need(u16_at(vswap, len_base + i * 2), "vswap: truncated lengths")?;
            chunks.push((off, len));
        }
        let digi_table = parse_digi_table(vswap, &chunks)?;

        // VGAHEAD: 3-byte little-endian chunk offsets.
        let mut vgahead_offsets = Vec::new();
        let mut i = 0;
        while i + 2 < vgahead.len() {
            let off = u32::from(vgahead[i])
                | (u32::from(vgahead[i + 1]) << 8)
                | (u32::from(vgahead[i + 2]) << 16);
            vgahead_offsets.push(off);
            i += 3;
        }
        if vgahead_offsets.len() < 2 {
            return Err(ParseError("VGAHEAD too short"));
        }
        let mut pictable = Vec::new();
        if let Some(pic0) = Self::vgagraph_chunk(vgagraph, &vgahead_offsets, 0) {
            // chunk 0 is STRUCTPIC: expanded size word, then pictable entries.
            if let Some(expanded) = i32_at(pic0, 0) {
                if let Ok(data) = huff_expand(&pic0[4..], expanded as usize, vgadic) {
                    let n = data.len() / 4;
                    for j in 0..n {
                        if let (Some(w), Some(h)) = (i16_at(&data, j * 4), i16_at(&data, j * 4 + 2))
                        {
                            pictable.push((w, h));
                        }
                    }
                }
            }
        }

        Ok(Self {
            levels,
            vswap: vswap.to_vec(),
            vswap_chunks: chunks,
            spr_start,
            snd_start,
            digi_table,
            vgagraph: vgagraph.to_vec(),
            vgahead_offsets,
            vgadic: vgadic.to_vec(),
            pictable,
        })
    }

    /// Read a VSWAP chunk using its stored byte offset and length.
    fn vswap_chunk(&self, index: usize) -> Option<&[u8]> {
        let (off, len) = *self.vswap_chunks.get(index)?;
        self.vswap.get(off as usize..off as usize + len as usize)
    }

    /// Read a graphics chunk using the next offset or the end of the archive.
    fn vgagraph_chunk<'a>(data: &'a [u8], offsets: &[u32], index: usize) -> Option<&'a [u8]> {
        let start = *offsets.get(index)? as usize;
        let end = if index + 1 < offsets.len() { offsets[index + 1] as usize } else { data.len() };
        data.get(start..end)
    }

    /// Wall texture by 1-based VSWAP page number.
    #[must_use]
    pub fn wall(&self, wall_id: u16) -> Option<Texture> {
        if wall_id == 0 || wall_id > self.spr_start {
            return None;
        }
        let chunk = self.vswap_chunk(wall_id as usize - 1)?;
        if chunk.len() < WALL_SIZE {
            return None;
        }
        // VSWAP stores one contiguous 64-byte strip per texture column.
        let mut pixels = vec![0; WALL_SIZE];
        for (x, column) in chunk[..WALL_SIZE].as_chunks::<64>().0.iter().enumerate() {
            for (y, &index) in column.iter().enumerate() {
                pixels[y * 64 + x] = index;
            }
        }
        Some(Texture { width: 64, height: 64, pixels })
    }

    /// Decode a composite sprite (VSWAP chunk by absolute chunk number).
    #[must_use]
    pub fn sprite(&self, chunk: usize) -> Option<Sprite> {
        if !(usize::from(self.spr_start)..usize::from(self.snd_start)).contains(&chunk) {
            return None;
        }
        let data = self.vswap_chunk(chunk)?;
        decode_sprite(data)
    }

    /// Digisound samples (unsigned 8-bit, 7042 Hz), by sound index.
    #[must_use]
    pub fn digi_sound(&self, index: usize) -> Option<Vec<u8>> {
        let (startpage, length) = *self.digi_table.get(index)?;
        let mut out = Vec::with_capacity(length as usize);
        let mut page = startpage;
        let mut remaining = length as usize;
        while remaining > 0 {
            let chunk = self.vswap_chunk(self.snd_start as usize + page as usize)?;
            let take = remaining.min(chunk.len());
            out.extend_from_slice(&chunk[..take]);
            remaining -= take;
            page += 1;
        }
        if out.len() == length as usize { Some(out) } else { None }
    }

    /// Decode a VGAGRAPH pic by chunk number (dimensions from pictable).
    #[must_use]
    pub fn pic(&self, chunk: usize) -> Option<Pic> {
        let raw = Self::vgagraph_chunk(&self.vgagraph, &self.vgahead_offsets, chunk)?;
        let (w, h) = *self.pictable.get(chunk.wrapping_sub(3))?;
        if w <= 0 || h <= 0 || w % 4 != 0 {
            return None;
        }
        let expanded = i32_at(raw, 0)?;
        let data = huff_expand(&raw[4..], expanded as usize, &self.vgadic).ok()?;
        let need_px = (w as usize) * (h as usize);
        if data.len() < need_px {
            return None;
        }
        // Each VGA plane contains every fourth pixel across all rows.
        let mut pixels = vec![0; need_px];
        for (plane, indices) in data[..need_px].chunks_exact(need_px / 4).enumerate() {
            for (pixel, &index) in pixels.iter_mut().skip(plane).step_by(4).zip(indices) {
                *pixel = index;
            }
        }
        Some(Pic { width: w as usize, height: h as usize, pixels })
    }

    /// Number of decoded maps available to play.
    #[must_use]
    pub const fn num_levels(&self) -> usize {
        self.levels.len()
    }

    /// Look up a map by its zero-based index.
    #[must_use]
    pub fn level(&self, index: usize) -> Option<&RawLevel> {
        self.levels.get(index)
    }

    /// VSWAP chunk index where sprite data begins.
    #[must_use]
    pub const fn spr_start(&self) -> u16 {
        self.spr_start
    }

    /// Wall texture as an RGBA image (opaque).
    #[must_use]
    pub fn wall_image(&self, wall_id: u16, palette: &[(u8, u8, u8)]) -> Option<Image> {
        let tex = self.wall(wall_id)?;
        Some(from_indices(tex.width, tex.height, &tex.pixels, palette, false))
    }

    /// Sprite as an RGBA image with transparency from its column spans.
    #[must_use]
    pub fn sprite_image(&self, chunk: usize, palette: &[(u8, u8, u8)]) -> Option<Image> {
        let spr = self.sprite(chunk)?;
        let mut image = from_indices(spr.width, spr.height, &spr.pixels, palette, false);
        for (pixel, visible) in image.pixels.as_chunks_mut::<4>().0.iter_mut().zip(spr.opaque) {
            pixel[3] = if visible { 255 } else { 0 };
        }
        Some(image)
    }

    /// VGAGRAPH pic as an RGBA image (opaque).
    #[must_use]
    pub fn pic_image(&self, chunk: usize, palette: &[(u8, u8, u8)]) -> Option<Image> {
        let pic = self.pic(chunk)?;
        Some(from_indices(pic.width, pic.height, &pic.pixels, palette, false))
    }
}

/// Read a little-endian signed 16-bit field at a byte offset.
fn i16_at(data: &[u8], off: usize) -> Option<i16> {
    u16_at(data, off).map(|v| v as i16)
}

/// Decode map headers and their tile and object planes.
fn parse_levels(maphead: &[u8], gamemaps: &[u8]) -> Result<Vec<RawLevel>> {
    // MAPHEAD: u16 RLEWtag, then 100 i32 header offsets (-1 = absent).
    let mut levels = Vec::new();
    for i in 0..100 {
        let off = need(i32_at(maphead, 2 + i * 4), "maphead: truncated offsets")?;
        if off <= 0 {
            continue; // -1 = sparse/absent, 0 = unused slot
        }
        let off = off as u32;
        let h = off as usize;
        let ps = [
            need(u32_at(gamemaps, h), "gamemaps: truncated header")?,
            need(u32_at(gamemaps, h + 4), "gamemaps: truncated header")?,
            need(u32_at(gamemaps, h + 8), "gamemaps: truncated header")?,
        ];
        let pl = [
            need(u16_at(gamemaps, h + 12), "gamemaps: truncated header")?,
            need(u16_at(gamemaps, h + 14), "gamemaps: truncated header")?,
            need(u16_at(gamemaps, h + 16), "gamemaps: truncated header")?,
        ];
        let name_end = gamemaps
            .get(h + 22..h + 38)
            .ok_or(ParseError("gamemaps: truncated name"))?
            .iter()
            .position(|&b| b == 0)
            .unwrap_or(16);
        let name = String::from_utf8_lossy(&gamemaps[h + 22..h + 22 + name_end]).into_owned();
        let tiles = decode_plane(gamemaps, ps[0] as usize, pl[0] as usize)?;
        let objects = decode_plane(gamemaps, ps[1] as usize, pl[1] as usize)?;
        if tiles.len() != MAP_W * MAP_H || objects.len() != MAP_W * MAP_H {
            return Err(ParseError("level plane bad size"));
        }
        levels.push(RawLevel {
            index: levels.len(),
            episode: levels.len() / 10,
            name,
            tiles,
            objects,
        });
    }
    Ok(levels)
}

/// Expand one plane through Carmack and RLEW decoding.
fn decode_plane(data: &[u8], start: usize, length: usize) -> Result<Vec<u16>> {
    let raw = data.get(start..start + length).ok_or(ParseError("plane truncated"))?;
    // Plane layout: u16 expanded-size word, then Carmack data. The Carmack
    // output starts with another size word which rlew_expand skips.
    let expanded = need(u16_at(raw, 0), "plane: truncated size")? as usize;
    let cdec = carmack_expand(&raw[2..], expanded)?;
    let rlew = rlew_expand(&cdec[2..], MAP_W * MAP_H)?;
    // Convert word bytes to u16 values.
    let mut words = Vec::with_capacity(rlew.len() / 2);
    for pair in rlew.as_chunks::<2>().0 {
        words.push(u16::from_le_bytes([pair[0], pair[1]]));
    }
    Ok(words)
}

/// Decode digitized sound page references from the final VSWAP chunk.
fn parse_digi_table(vswap: &[u8], chunks: &[(u32, u16)]) -> Result<Vec<(u16, u16)>> {
    let last = chunks.last().ok_or(ParseError("vswap: no chunks"))?;
    let data = vswap
        .get(last.0 as usize..last.0 as usize + last.1 as usize)
        .ok_or(ParseError("digi table truncated"))?;
    let mut table = Vec::with_capacity(data.len() / 4);
    let mut i = 0;
    while i + 3 < data.len() {
        table.push((
            need(u16_at(data, i), "digi table truncated")?,
            need(u16_at(data, i + 2), "digi table truncated")?,
        ));
        i += 4;
    }
    Ok(table)
}

/// Decode a `t_compshape` composite sprite.
///
/// Header: `leftpix, rightpix` (u16), then `dataofs[ncols]` — absolute
/// offsets from the chunk start to each column's segment list. Each segment
/// is 6 bytes `(end*2, top, entry*2)`; a zero end word terminates the list.
/// The scaler reads row `r` at `top + r` with 16-bit offset arithmetic.
fn decode_sprite(data: &[u8]) -> Option<Sprite> {
    let left = u16_at(data, 0)? as usize;
    let right = u16_at(data, 2)? as usize;
    if right < left || right >= 64 {
        return None;
    }
    let mut pixels = vec![0u8; 64 * 64];
    let mut opaque = vec![false; 64 * 64];
    for x in left..=right {
        let mut p = usize::from(u16_at(data, 4 + (x - left) * 2)?);
        loop {
            let end = u16_at(data, p)?;
            if end == 0 {
                break;
            }
            let top = u16_at(data, p + 2)?;
            let entry = u16_at(data, p + 4)?;
            p += 6;
            if entry >= end || end > 128 {
                return None;
            }
            for row in (entry / 2)..(end / 2) {
                let dest = usize::from(row) * 64 + x;
                let source = usize::from(top.wrapping_add(row));
                pixels[dest] = *data.get(source)?;
                opaque[dest] = true;
            }
        }
    }
    Some(Sprite { width: 64, height: 64, pixels, opaque })
}
