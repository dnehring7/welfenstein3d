// SPDX-FileCopyrightText: 2026 Dirk Nehring <dnehring@gmx.net>
// SPDX-License-Identifier: AGPL-3.0-only

//! Filtered wall columns with soft upper and lower edges.
//!
//! Each screen pixel shows the average of the texture area behind it, so walls
//! neither show texels up close nor shimmer in the distance. The columns of the
//! texture are averaged first, which leaves one interpolation for each pixel.

use std::ops::Range;

use welf_core::raycast::RayHit;

use crate::texture::SmoothTexture;
use crate::{Camera, Canvas};

/// Side of the screen tiles drawn at once. Neighboring pixels share cache lines.
const TILE: usize = 16;
/// Even bytes of a color in 16-bit lanes, with room to multiply by up to 256.
const LANES: u64 = 0x00ff_00ff_00ff_00ff;

/// Smoothed wall columns that wait to be drawn together.
#[derive(Debug, Default)]
pub struct SmoothWalls {
    /// Reused columns, of which the first `waiting` are in use.
    columns: Vec<Column>,
    /// Number of columns to draw.
    waiting: usize,
}

impl SmoothWalls {
    /// Prepare the wall at a screen column, where `across` is the position on
    /// the texture as a fraction of its width.
    pub fn add(
        &mut self,
        canvas: &mut Canvas<'_>,
        camera: &Camera,
        texture: &SmoothTexture,
        (x, hit, across): (usize, &RayHit, f32),
    ) {
        if self.waiting == TILE {
            self.draw(canvas);
        }
        if self.waiting == self.columns.len() {
            self.columns.push(Column::default());
        }
        self.columns[self.waiting].prepare(canvas, camera, texture, (x, hit, across));
        self.waiting += 1;
    }

    /// Draw the waiting columns.
    pub fn draw(&mut self, canvas: &mut Canvas<'_>) {
        let columns = &mut self.columns[..std::mem::take(&mut self.waiting)];
        let first = columns.iter().map(|column| column.solid.start).min().unwrap_or(0);
        let end = columns.iter().map(|column| column.solid.end).max().unwrap_or(0);
        for tile in (first..end).step_by(TILE) {
            for column in &mut *columns {
                column.draw_solid(canvas, tile..tile + TILE);
            }
        }
        for column in columns {
            column.draw_edges(canvas);
        }
    }
}

/// One screen column of a wall.
#[derive(Debug, Default)]
struct Column {
    /// Horizontal screen position.
    x: usize,
    /// Upper and lower edge of the wall on the screen.
    edges: Range<f32>,
    /// Rows over which a slanted edge passes through this column.
    slope: f32,
    /// Rows that the wall touches.
    rows: Range<usize>,
    /// Rows that the wall covers completely.
    solid: Range<usize>,
    /// Texels for each row, in 65536ths.
    step: f32,
    /// Filtered colors from top to bottom.
    colors: Vec<[u16; 4]>,
    /// Working copy for filtering distant walls.
    unblurred: Vec<[u16; 4]>,
}

impl Column {
    /// Place a wall on the screen and filter its texture horizontally.
    fn prepare(
        &mut self,
        canvas: &Canvas<'_>,
        camera: &Camera,
        texture: &SmoothTexture,
        (x, hit, across): (usize, &RayHit, f32),
    ) {
        let height = camera.focal_length / hit.distance.max(1e-4);
        // Ray and screen directions as seen by the wall's normal.
        let (facing, sideways) =
            if hit.side_x { (hit.dir_x, camera.right.x) } else { (hit.dir_y, camera.right.y) };
        let top = (canvas.height as f32 - height) * 0.5;
        self.x = x;
        self.edges = top..top + height;
        self.slope = (0.5 * height * sideways / (facing * camera.focal_length)).abs().max(1.0);

        // First row with its center at or below a screen position.
        let row = |y: f32| (y - 0.5).ceil().clamp(0.0, canvas.height as f32) as usize;
        let half = self.slope * 0.5;
        self.rows = row(self.edges.start - half)..row(self.edges.end + half);
        let solid = row(self.edges.start + half);
        self.solid = solid..row(self.edges.end - half).max(solid);

        // Seen at an angle, a pixel covers a wider part of the wall.
        self.filter(texture, across, 1.0 / (height * facing.abs()), height);
    }

    /// Average the texture columns around `center` over a `width`, both as a
    /// fraction of the texture, for a wall of the given height in pixels.
    fn filter(&mut self, texture: &SmoothTexture, center: f32, width: f32, height: f32) {
        let level = texture.level(height);
        let columns = level.width() as f32;
        // Covering at least one texel interpolates between neighboring columns.
        let width = (width * columns).clamp(1.0, columns);
        let start = center * columns - width * 0.5;
        let share = |edge: i32| (((edge as f32 - start) / width).clamp(0.0, 1.0) * 256.0) as u16;
        // The first and last row of `colors` repeat their neighbors.
        self.colors.clear();
        self.colors.resize(level.height + 2, [128; 4]);
        for x in start.floor() as i32..(start + width).ceil() as i32 {
            // The weights add up to 256, so the sums stay in range.
            let weight = share(x + 1) - share(x);
            for (sum, texel) in self.colors[1..].iter_mut().zip(level.column(x)) {
                *sum = std::array::from_fn(|c| sum[c] + texel[c] * weight);
            }
        }
        for color in &mut self.colors {
            *color = color.map(|sum| sum >> 8);
        }
        self.colors[0] = self.colors[1];
        self.colors[level.height + 1] = self.colors[level.height];

        // Up to two texels share a row of a distant wall. Blur them as far as
        // interpolating between two texels does not cover the whole row.
        let density = level.height as f32 / height;
        self.step = density * 65536.0;
        if density > 1.0 {
            let side = ((density.min(2.0).powi(2) - 1.0) * (256.0 / 24.0)) as u16;
            self.unblurred.clone_from(&self.colors);
            for (color, near) in self.colors[1..].iter_mut().zip(self.unblurred.array_windows()) {
                let [above, center, below]: &[[u16; 4]; 3] = near;
                *color = std::array::from_fn(|c| {
                    ((above[c] + below[c]) * side + center[c] * (256 - 2 * side)) >> 8
                });
            }
        }
    }

    /// Distance of a row's center from the first of `colors`, in 65536ths of a texel.
    fn position(&self, y: usize) -> u32 {
        ((y as f32 + 0.5 - self.edges.start) * self.step + 32768.0) as u32
    }

    /// Interpolate between the two closest texels.
    fn color(&self, position: u32) -> [u8; 4] {
        let index = ((position >> 16) as usize).min(self.colors.len() - 2);
        let lanes = |[r, g, b, a]: [u16; 4]| {
            u64::from(r) | u64::from(g) << 16 | u64::from(b) << 32 | u64::from(a) << 48
        };
        let (above, below) = (lanes(self.colors[index]), lanes(self.colors[index + 1]));
        // The difference may borrow between lanes, but the sum is exact again.
        let weight = u64::from(position >> 8 & 0xff);
        let sum = (above << 8).wrapping_add(below.wrapping_sub(above).wrapping_mul(weight));
        let lanes = sum >> 8 & LANES;
        let pairs = (lanes | lanes >> 8) & 0x0000_ffff_0000_ffff;
        ((pairs | pairs >> 16) as u32).to_le_bytes()
    }

    /// Draw the completely covered rows inside a tile.
    fn draw_solid(&self, canvas: &mut Canvas<'_>, tile: Range<usize>) {
        let (start, end) = (self.solid.start.max(tile.start), self.solid.end.min(tile.end));
        if start >= end {
            return;
        }
        let (mut position, step) = (self.position(start), self.step as u32);
        for row in
            canvas.pixels[start * canvas.width..end * canvas.width].chunks_exact_mut(canvas.width)
        {
            row[self.x] = self.color(position);
            position += step;
        }
    }

    /// Blend the rows that the wall covers in part with the floor and ceiling.
    fn draw_edges(&self, canvas: &mut Canvas<'_>) {
        let inside = |distance: f32| (distance / self.slope + 0.5).clamp(0.0, 1.0);
        let upper = self.rows.start..self.solid.start.min(self.rows.end);
        for y in upper.chain(self.solid.end..self.rows.end) {
            let center = y as f32 + 0.5;
            let coverage = inside(center - self.edges.start) + inside(self.edges.end - center);
            let color = self.color(self.position(y));
            for (channel, wall) in canvas.pixel(self.x, y).iter_mut().zip(color) {
                let background = f32::from(*channel);
                let blend = (f32::from(wall) - background) * (coverage - 1.0).max(0.0);
                *channel = (background + blend + 0.5) as u8;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use welf_assets::Image;
    use welf_core::map::LevelGrid;
    use welf_core::math::Vec2;
    use welf_core::player::Player;

    use super::SmoothWalls;
    use crate::texture::WallTexture;
    use crate::{Camera, Canvas, draw_walls};

    /// Size of the views drawn by these tests.
    const SIZE: (u32, u32) = (640, 288);

    /// Draw a long wall that is `distance` tiles away on a black background and
    /// return its red channel by column, together with the expected heights.
    fn draw(
        texel: impl Fn(usize, usize) -> u8,
        distance: f32,
        angle: f32,
        smooth: bool,
    ) -> Vec<(f32, Vec<u8>)> {
        let mut tiles = vec![0; 64 * 64];
        for y in 0..64 {
            tiles[y * 64 + 40] = 1;
        }
        let grid = LevelGrid::from_tiles(&tiles);
        let pixels = (0..64 * 64).flat_map(|i| [texel(i % 64, i / 64); 4]).collect();
        let mut walls = [WallTexture::new(Image { width: 64, height: 64, pixels })];
        let player = Player::new(Vec2::new(40.0 - distance, 32.5), angle);
        let camera = Camera::new(&player, SIZE.0 as usize);
        let mut frame = vec![0; (SIZE.0 * SIZE.1 * 4) as usize];
        let (mut depths, mut columns) = (Vec::new(), SmoothWalls::default());
        draw_walls(
            &mut walls,
            &grid,
            &mut Canvas::new(&mut frame, SIZE),
            &camera,
            &mut depths,
            smooth.then_some(&mut columns),
        );
        let red = |x: usize| frame.iter().copied().skip(x * 4).step_by(SIZE.0 as usize * 4);
        let heights = depths.iter().map(|depth| camera.focal_length / depth);
        heights.enumerate().map(|(x, height)| (height, red(x).collect())).collect()
    }

    /// Largest difference between horizontal neighbors in the middle row.
    fn largest_step(columns: &[(f32, Vec<u8>)]) -> u8 {
        let row = SIZE.1 as usize / 2;
        let pairs = columns.iter().zip(&columns[1..]);
        pairs.map(|(a, b)| a.1[row].abs_diff(b.1[row])).max().unwrap()
    }

    #[test]
    fn close_walls_show_gradients_instead_of_texels() {
        let blocks = |x: usize, y: usize| if (x / 4 + y / 4) % 2 == 0 { 0 } else { 240 };
        assert_eq!(largest_step(&draw(blocks, 0.4, 0.0, false)), 240);
        assert!(largest_step(&draw(blocks, 0.4, 0.0, true)) < 30);
    }

    #[test]
    fn distant_and_slanted_walls_do_not_shimmer() {
        let noise = |x: usize, y: usize| if (x + y) % 2 == 0 { 0 } else { 240 };
        for angle in [0.0, 0.9] {
            for (_, column) in draw(noise, 12.0, angle, true) {
                let middle = column[SIZE.1 as usize / 2];
                assert!((110..=130).contains(&middle) || angle > 0.0 && middle == 0, "{middle}");
            }
        }
    }

    #[test]
    fn slanted_edges_cover_each_column_by_its_exact_height() {
        for angle in [0.0, 0.5, -0.8] {
            for (height, column) in draw(|_, _| 255, 3.0, angle, true) {
                let covered = column.iter().map(|&red| f32::from(red) / 255.0).sum::<f32>();
                let expected = if height.is_normal() { height.min(SIZE.1 as f32) } else { 0.0 };
                assert!((covered - expected).abs() < 0.2, "{covered} instead of {expected}");
            }
        }
    }
}
