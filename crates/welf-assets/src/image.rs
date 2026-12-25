// SPDX-FileCopyrightText: 2026 Dirk Nehring <dnehring@gmx.net>
// SPDX-License-Identifier: AGPL-3.0-only

//! Palette-indexed → RGBA image conversion for the renderers.

/// An RGBA image decoded from palette indices.
#[derive(Clone, Debug)]
pub struct Image {
    /// Image width in pixels.
    pub width: usize,
    /// Image height in pixels.
    pub height: usize,
    /// RGBA bytes, row-major.
    pub pixels: Vec<u8>,
}

impl Image {
    /// Read an RGBA pixel, returning transparent black outside the image.
    #[must_use]
    pub fn get(&self, x: i32, y: i32) -> [u8; 4] {
        if x < 0 || y < 0 || x as usize >= self.width || y as usize >= self.height {
            return [0, 0, 0, 0];
        }
        let i = (y as usize * self.width + x as usize) * 4;
        [self.pixels[i], self.pixels[i + 1], self.pixels[i + 2], self.pixels[i + 3]]
    }
}

/// Convert palette indices to RGBA. Index 0 is transparent when
/// `transparent_zero` is set (sprites); walls keep full opacity.
#[must_use]
pub fn from_indices(
    width: usize,
    height: usize,
    indices: &[u8],
    palette: &[(u8, u8, u8)],
    transparent_zero: bool,
) -> Image {
    let mut pixels = Vec::with_capacity(width * height * 4);
    for &idx in indices.iter().take(width * height) {
        let (r, g, b) = palette.get(idx as usize).copied().unwrap_or((0, 0, 0));
        let a = if transparent_zero && idx == 0 { 0 } else { 255 };
        pixels.extend_from_slice(&[r, g, b, a]);
    }
    Image { width, height, pixels }
}
