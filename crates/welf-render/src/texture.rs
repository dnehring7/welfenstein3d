// SPDX-FileCopyrightText: 2026 Dirk Nehring <dnehring@gmx.net>
// SPDX-License-Identifier: AGPL-3.0-only

//! Wall textures with an optional smooth enlargement.

use welf_assets::Image;

/// Color channels as numbers while enlarging a texture.
type Color = [f32; 4];

/// Passes that straighten stair steps between the two enlargements.
const ROUNDING_PASSES: usize = 3;
/// Strength of one pass. Colors start to oscillate above one quarter.
const ROUNDING_RATE: f32 = 0.24;
/// Squared color gradient below which an area counts as flat rather than an edge.
const FLAT_GRADIENT: f32 = 20.0;

/// A wall or door texture and its optional smooth copy.
#[derive(Debug)]
pub struct WallTexture {
    /// Original palette colors at their decoded size.
    original: Image,
    /// Enlarged copy, generated the first time this surface is drawn with smoothing.
    smooth: Option<SmoothTexture>,
}

impl WallTexture {
    /// Keep a decoded image and defer the smooth copy until needed.
    pub const fn new(original: Image) -> Self {
        Self { original, smooth: None }
    }

    /// Original palette colors.
    pub const fn original(&self) -> &Image {
        &self.original
    }

    /// Generate the smooth copy or reuse it.
    pub fn smooth(&mut self) -> &SmoothTexture {
        self.smooth.get_or_insert_with(|| SmoothTexture::new(&self.original))
    }
}

/// Texture at four times its size, with successively halved copies for distant walls.
#[derive(Debug)]
pub struct SmoothTexture {
    /// Copies from the largest to the smallest.
    levels: Vec<Level>,
}

/// Texture stored by column, as walls are drawn.
#[derive(Debug)]
pub struct Level {
    /// Texels from top to bottom, starting with the left column. Their channels
    /// leave room for weighted sums.
    texels: Vec<[u16; 4]>,
    /// Number of texels in a column.
    pub height: usize,
}

impl Level {
    /// Number of columns.
    pub const fn width(&self) -> usize {
        self.texels.len() / self.height
    }

    /// Texels of a column, repeating the outer ones beyond the texture.
    pub fn column(&self, x: i32) -> &[[u16; 4]] {
        let x = x.clamp(0, self.width() as i32 - 1) as usize;
        &self.texels[x * self.height..][..self.height]
    }
}

impl SmoothTexture {
    /// Enlarge a texture and prepare its smaller copies.
    fn new(image: &Image) -> Self {
        let source = image.pixels.as_chunks::<4>().0;
        let mut height = image.height;
        let mut texels: Vec<Color> = (0..image.width)
            .flat_map(|x| source.iter().skip(x).step_by(image.width))
            .map(|texel| texel.map(f32::from))
            .collect();
        texels = double(&double(&texels, height), image.width);
        height *= 2;
        for _ in 0..ROUNDING_PASSES {
            texels = round_edges(&texels, height);
        }
        texels = double(&double(&texels, height), image.width * 2);
        height *= 2;

        let mut levels = Vec::new();
        loop {
            let rounded = texels.iter().map(|color| color.map(|channel| (channel + 0.5) as u16));
            levels.push(Level { texels: rounded.collect(), height });
            if height % 2 != 0 || (texels.len() / height) % 2 != 0 {
                return Self { levels };
            }
            texels = halve(&texels, height);
            height /= 2;
        }
    }

    /// Smallest copy that still has a texel for each pixel of a wall's height.
    pub fn level(&self, height: f32) -> &Level {
        let fits = |level: &&Level| level.height as f32 >= height;
        self.levels.iter().rev().find(fits).unwrap_or(&self.levels[0])
    }
}

/// Double the length of each line along a cubic curve, and swap rows with columns.
fn double(texels: &[Color], length: usize) -> Vec<Color> {
    let mut output = Vec::with_capacity(texels.len() * 2);
    for i in 0..length * 2 {
        // New texel centers lie a quarter to either side of the original ones.
        let near = i / 2;
        let (left, right) = (near.saturating_sub(1), (near + 1).min(length - 1));
        let [next, far, opposite] = if i % 2 == 0 {
            [left, left.saturating_sub(1), right]
        } else {
            [right, (right + 1).min(length - 1), left]
        };
        for line in texels.chunks_exact(length) {
            let (near, next, far, opposite) = (line[near], line[next], line[far], line[opposite]);
            let cubic = std::array::from_fn(|c| {
                (111.0 * near[c] + 29.0 * next[c] - 9.0 * opposite[c] - 3.0 * far[c]) / 128.0
            });
            // Overshooting would add halos in other colors.
            output.push(lower(higher(cubic, lower(near, next)), higher(near, next)));
        }
    }
    output
}

/// Diffuse colors along edges but not across them, which straightens stair steps.
fn round_edges(texels: &[Color], height: usize) -> Vec<Color> {
    // Repeat the outer texels so that each one has all its neighbors.
    let mut padded = Vec::with_capacity(texels.len() + height * 8);
    let columns = texels.chunks_exact(height);
    let (first, last) = (&texels[..height], &texels[texels.len() - height..]);
    for column in std::iter::once(first).chain(columns).chain(std::iter::once(last)) {
        padded.push(column[0]);
        padded.extend_from_slice(column);
        padded.push(column[height - 1]);
    }

    let mut output = Vec::with_capacity(texels.len());
    let column = |x: usize| padded[x * (height + 2)..][..height + 2].array_windows::<3>();
    for x in 0..texels.len() / height {
        let neighbors = column(x).zip(column(x + 1)).zip(column(x + 2));
        output.extend(neighbors.map(|((left, middle), right)| round_edge(left, middle, right)));
    }
    output
}

/// New color for the texel in the middle of three columns.
fn round_edge(left: &[Color; 3], middle: &[Color; 3], right: &[Color; 3]) -> Color {
    let ([north, center, south], west, east) = (middle, left[1], right[1]);
    let dx: Color = std::array::from_fn(|c| 0.5 * (east[c] - west[c]));
    let dy: Color = std::array::from_fn(|c| 0.5 * (south[c] - north[c]));
    // All channels follow the common edge direction.
    let dot = |a: Color, b: Color| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let (xx, yy, xy) = (dot(dx, dx), dot(dy, dy), dot(dx, dy));
    let rate = ROUNDING_RATE / (xx + yy + FLAT_GRADIENT);
    let (rate_x, rate_y, rate_xy) = (rate * yy, rate * xx, -0.5 * rate * xy);
    let low = lower(*center, lower(lower(west, east), lower(*north, *south)));
    let high = higher(*center, higher(higher(west, east), higher(*north, *south)));
    let color = std::array::from_fn(|c| {
        let bend_x = east[c] + west[c] - 2.0 * center[c];
        let bend_y = south[c] + north[c] - 2.0 * center[c];
        let twist = left[0][c] + right[2][c] - left[2][c] - right[0][c];
        center[c] + rate_x * bend_x + rate_y * bend_y + rate_xy * twist
    });
    // Overshooting would add halos in other colors.
    lower(higher(color, low), high)
}

/// Smaller value of each channel. Unlike `f32::min`, this is one instruction.
fn lower(a: Color, b: Color) -> Color {
    std::array::from_fn(|c| if a[c] < b[c] { a[c] } else { b[c] })
}

/// Larger value of each channel.
fn higher(a: Color, b: Color) -> Color {
    std::array::from_fn(|c| if a[c] > b[c] { a[c] } else { b[c] })
}

/// Average each block of two by two texels.
fn halve(texels: &[Color], height: usize) -> Vec<Color> {
    let mut output = Vec::with_capacity(texels.len() / 4);
    for pair in texels.chunks_exact(height * 2) {
        let (left, right) = pair.split_at(height);
        for (a, b) in left.as_chunks::<2>().0.iter().zip(right.as_chunks::<2>().0) {
            output.push(std::array::from_fn(|c| 0.25 * (a[0][c] + a[1][c] + b[0][c] + b[1][c])));
        }
    }
    output
}

#[cfg(test)]
mod tests {
    use welf_assets::Image;

    use super::WallTexture;

    /// Create a square texture from a function of the texel position.
    fn texture(size: usize, color: impl Fn(usize, usize) -> [u8; 4]) -> WallTexture {
        let texels = (0..size * size).flat_map(|i| color(i % size, i / size));
        WallTexture::new(Image { width: size, height: size, pixels: texels.collect() })
    }

    #[test]
    fn smooth_copy_is_built_once_and_keeps_the_original_and_its_orientation() {
        let colors = [[10, 0, 0, 255], [250, 0, 0, 255], [10, 200, 0, 255], [250, 200, 0, 255]];
        let mut texture = texture(2, |x, y| colors[y * 2 + x]);
        assert!(texture.smooth.is_none());
        let level = &texture.smooth().levels[0];
        assert_eq!((level.width(), level.height), (8, 8));
        assert!(level.column(0)[0][0] < 60 && level.column(7)[0][0] > 200);
        assert!(level.column(0)[0][1] < 50 && level.column(0)[7][1] > 150);
        assert_eq!(level.column(-1), level.column(0));
        assert_eq!(level.column(8), level.column(7));
        let allocation = level.texels.as_ptr();
        assert_eq!(texture.smooth().levels[0].texels.as_ptr(), allocation);
        assert_eq!(texture.original().pixels, colors.concat());
    }

    #[test]
    fn smoothing_keeps_flat_colors_and_adds_no_halos() {
        let mut flat = texture(16, |_, _| [90, 17, 203, 255]);
        for level in &flat.smooth().levels {
            assert!(level.texels.iter().all(|&texel| texel == [90, 17, 203, 255]));
        }
        assert_eq!(flat.smooth().levels.last().unwrap().texels.len(), 1);

        // Yellow slime on gray stone must not turn the stone blue.
        let mut slime =
            texture(
                16,
                |x, y| {
                    if x + y / 2 < 12 { [120, 120, 120, 255] } else { [220, 200, 0, 255] }
                },
            );
        for &[r, g, b, a] in &slime.smooth().levels[0].texels {
            assert!((120..=220).contains(&r) && (120..=200).contains(&g) && b <= 120 && a == 255);
        }
    }

    #[test]
    fn diagonal_edges_lose_their_stair_steps() {
        let mut diagonal = texture(16, |x, y| if x > y { [240; 4] } else { [0; 4] });
        let level = &diagonal.smooth().levels[0];
        // The edge crosses each row about one enlarged texel later than the last.
        let crossing = |x: usize| {
            let column = level.column(x as i32);
            let y = column.iter().position(|texel| texel[0] < 120).unwrap();
            let (above, below) = (f32::from(column[y - 1][0]), f32::from(column[y][0]));
            y as f32 - (120.0 - below) / (above - below)
        };
        for x in 16..48 {
            let advance = crossing(x + 1) - crossing(x);
            assert!((advance - 1.0).abs() < 0.35, "column {x}: {advance}");
        }
    }

    #[test]
    fn distant_walls_use_the_smallest_copy_with_enough_texels() {
        let mut texture = texture(64, |_, _| [1; 4]);
        for (height, expected) in [(2000.0, 256), (256.0, 256), (128.0, 128), (65.0, 128), (0.1, 1)]
        {
            assert_eq!(texture.smooth().level(height).height, expected);
        }
    }
}
