// SPDX-FileCopyrightText: 2026 Dirk Nehring <dnehring@gmx.net>
// SPDX-FileCopyrightText: id Software, Inc.
// SPDX-License-Identifier: AGPL-3.0-only AND LicenseRef-id-Software-Limited-Use

//! Platform-independent RGBA renderer with raycast walls, billboard sprites,
//! and weapon frames. All
//! textures are decoded once from the [`DataSet`] at startup; wall
//! pages follow the original mapping `horizwall[i] = (i-1)*2`,
//! `vertwall[i] = (i-1)*2+1` (`WL_DRAW.C`). Used by both the WASM
//! canvas blitter and the native binary.

use std::collections::BTreeMap;

use welf_assets::{DataSet, Image, palette_rgb, pics};
use welf_core::enemies::EnemyKind;
use welf_core::game::{Game, GameState};
use welf_core::levels::{LEVELS_PER_EPISODE, NUM_EPISODES};
use welf_core::map::{LevelGrid, TextureKind};
use welf_core::math::Vec2;
use welf_core::pickups::PickupKind;
use welf_core::player::Player;
use welf_core::raycast::{RayHit, cast_ray};
use welf_core::weapon::WeaponType;
use welf_core::{FOV, VIEW_HEIGHT};

mod font;
mod hud;
mod interface;
mod scene;
mod smooth;
mod texture;

pub use font::glyph;
use hud::HUD_HEIGHT;
pub use interface::Interface;
pub use scene::{MenuArt, Scene};
use smooth::SmoothWalls;
use texture::WallTexture;

/// Floor palette index shared by all maps (`VGAClearScreen` in `WL_DRAW.C`).
const FLOOR_COLOR: usize = 0x19;
/// Registered `vgaCeiling` entries from `WL_DRAW.C`, grouped by episode.
const CEILING_COLORS: [[usize; LEVELS_PER_EPISODE]; NUM_EPISODES] = [
    [0x1d, 0x1d, 0x1d, 0x1d, 0x1d, 0x1d, 0x1d, 0x1d, 0x1d, 0xbf],
    [0x4e, 0x4e, 0x4e, 0x1d, 0x8d, 0x4e, 0x1d, 0x2d, 0x1d, 0x8d],
    [0x1d, 0x1d, 0x1d, 0x1d, 0x1d, 0x2d, 0xdd, 0x1d, 0x1d, 0x98],
    [0x1d, 0x9d, 0x2d, 0xdd, 0xdd, 0x9d, 0x2d, 0x4d, 0x1d, 0xdd],
    [0x7d, 0x1d, 0x2d, 0x2d, 0xdd, 0xd7, 0x1d, 0x1d, 0x1d, 0x2d],
    [0x1d, 0x1d, 0x1d, 0x1d, 0xdd, 0xdd, 0x7d, 0xdd, 0xdd, 0xdd],
];

/// RGBA pixels of a view or part of one.
struct Canvas<'a> {
    /// Pixels in row-major order.
    pixels: &'a mut [[u8; 4]],
    /// Row length.
    width: usize,
    /// Number of rows.
    height: usize,
}

impl<'a> Canvas<'a> {
    /// Wrap a buffer of RGBA bytes for a view of the given size.
    const fn new(bytes: &'a mut [u8], (width, height): (u32, u32)) -> Self {
        let pixels = bytes.as_chunks_mut().0;
        Self { pixels, width: width as usize, height: height as usize }
    }

    /// Divide the view above the given row.
    const fn split_at(&mut self, row: usize) -> (Canvas<'_>, Canvas<'_>) {
        let (top, bottom) = self.pixels.split_at_mut(row * self.width);
        let width = self.width;
        (
            Canvas { pixels: top, width, height: row },
            Canvas { pixels: bottom, width, height: self.height - row },
        )
    }

    /// Pixel at a position inside the view.
    const fn pixel(&mut self, x: usize, y: usize) -> &mut [u8; 4] {
        &mut self.pixels[y * self.width + x]
    }

    /// Rows from top to bottom.
    fn rows(&mut self) -> std::slice::ChunksExactMut<'_, [u8; 4]> {
        self.pixels.chunks_exact_mut(self.width)
    }
}

/// Decoded textures for one [`DataSet`], shared by all frames.
#[derive(Debug)]
struct TextureSet {
    /// Wall and door textures: index = VSWAP page (0-105).
    walls: Vec<WallTexture>,
    /// Pickup, enemy and weapon images by VSWAP chunk number.
    sprites: BTreeMap<usize, Image>,
    /// The original HUD portrait pictures decoded with the VGA palette.
    hud_portraits: [Option<Image>; pics::HUD_PORTRAITS.len()],
    /// Expanded VGA palette used to render the scene.
    palette: Vec<(u8, u8, u8)>,
}

impl TextureSet {
    /// Decode the images needed by the renderer, or name a missing wall page.
    fn new(dataset: &DataSet) -> Result<Self, String> {
        let palette = palette_rgb();
        // The VSWAP wall block is chunks 0-105 (PMSpriteStart = 106).
        let walls = (1..=106)
            .map(|page| {
                dataset
                    .wall_image(page, &palette)
                    .map(WallTexture::new)
                    .ok_or_else(|| format!("wall page {page} missing"))
            })
            .collect::<Result<_, _>>()?;

        let pickups = PickupKind::ALL.into_iter().map(PickupKind::chunk);
        // Enemies: movement, attack, and death frames for every kind.
        let enemies = EnemyKind::ALL.into_iter().flat_map(|kind| {
            std::iter::once(kind.stand_chunk())
                .chain((0..EnemyKind::WALK_FRAMES).map(move |frame| kind.walk_chunk(frame)))
                .flat_map(move |pose| pose..pose + kind.rotations())
                .chain(kind.aim_chunk())
                .chain([kind.attack_chunk(), kind.dead_chunk()])
        });
        let weapons =
            [WeaponType::Knife, WeaponType::Pistol, WeaponType::MachineGun, WeaponType::Chaingun]
                .into_iter()
                .flat_map(|kind| {
                    std::iter::once(kind.ready_chunk())
                        .chain(kind.attack_chunk()..=kind.attack_chunk() + 2)
                });
        let sprites = pickups
            .chain(enemies)
            .chain(weapons)
            .filter_map(|chunk| Some((chunk, dataset.sprite_image(chunk, &palette)?)))
            .collect();

        let hud_portraits = pics::HUD_PORTRAITS.map(|chunk| {
            dataset
                .pic_image(chunk, &palette)
                .filter(|image| (image.width, image.height) == (24, 32))
        });
        Ok(Self { walls, sprites, hud_portraits, palette })
    }
}

/// Perspective camera with a flat image plane and square pixels.
struct Camera {
    /// Origin of the view in world coordinates.
    origin: Vec2,
    /// Unit vector along the view axis.
    forward: Vec2,
    /// Unit vector pointing across the image plane.
    right: Vec2,
    /// Horizontal center of the viewport, in pixels.
    center_x: f32,
    /// Focal length in pixels, shared by horizontal and vertical projection.
    focal_length: f32,
}

impl Camera {
    /// Set up a camera for the project's horizontal field of view.
    fn new(player: &Player, width: usize) -> Self {
        let forward = player.facing();
        let center_x = width as f32 * 0.5;
        Self {
            origin: player.position,
            forward,
            right: Vec2::new(-forward.y, forward.x),
            center_x,
            focal_length: center_x / (FOV * 0.5).tan(),
        }
    }

    /// Aim through a pixel center. The forward component is one, so the
    /// DDA's ray parameter directly gives depth along the camera axis.
    fn ray(&self, x: usize) -> Vec2 {
        self.forward + self.right * ((x as f32 + 0.5 - self.center_x) / self.focal_length)
    }

    /// Express a sprite in camera coordinates for projection and depth tests.
    fn sprite(&self, position: Vec2, chunk: usize, height_fraction: f32) -> Sprite {
        let offset = position - self.origin;
        Sprite {
            depth: offset.dot(self.forward),
            lateral: offset.dot(self.right),
            chunk,
            height_fraction,
        }
    }
}

/// Billboard position in camera space and its appearance.
#[derive(Debug)]
struct Sprite {
    /// Distance along the view axis, in tiles.
    depth: f32,
    /// Distance to the right of that axis, in tiles.
    lateral: f32,
    /// Image chunk in the sprite archive.
    chunk: usize,
    /// Sprite height relative to a wall tile.
    height_fraction: f32,
}

/// Per-frame working memory reused by the desktop and browser scene renderers.
#[derive(Debug, Default)]
struct RenderScratch {
    /// Forward depth to the nearest wall for each screen column.
    depth: Vec<f32>,
    /// Wall columns while smoothing is on.
    smooth: SmoothWalls,
    /// Visible-world sprites ordered back to front before drawing.
    sprites: Vec<Sprite>,
}

/// Render the whole game view with reusable working memory.
fn draw_screen(
    textures: &mut TextureSet,
    game: &Game,
    canvas: &mut Canvas<'_>,
    scratch: &mut RenderScratch,
) {
    let show_hud = matches!(
        game.state(),
        GameState::Playing
            | GameState::Paused
            | GameState::LevelResults(_)
            | GameState::Defeated
            | GameState::Victory
    );
    if !show_hud || canvas.height < 2 {
        draw_frame(textures, game, canvas, scratch);
        return;
    }
    let hud_height = (canvas.height * HUD_HEIGHT as usize / VIEW_HEIGHT as usize).max(1);
    let view_height = canvas.height - hud_height;
    let (mut view, mut panel) = canvas.split_at(view_height);
    draw_frame(textures, game, &mut view, scratch);
    hud::draw_hud(&mut panel, game, &textures.hud_portraits);
    if game.minimap_visible() {
        hud::draw_minimap(canvas, view_height, game);
    }
}

/// Fill the two halves of the playfield before projecting walls and sprites.
fn clear_world_planes(canvas: &mut Canvas<'_>, palette: &[(u8, u8, u8)], level: usize) {
    let ceiling_index =
        CEILING_COLORS.as_flattened().get(level).copied().unwrap_or(CEILING_COLORS[0][0]);
    let (ceiling, floor) = canvas.split_at(canvas.height / 2);
    for (region, index) in [(ceiling, ceiling_index), (floor, FLOOR_COLOR)] {
        let (r, g, b) = palette[index];
        region.pixels.fill([r, g, b, 255]);
    }
}

/// Draw the world and weapon with reused ray and sprite storage.
fn draw_frame(
    textures: &mut TextureSet,
    game: &Game,
    canvas: &mut Canvas<'_>,
    scratch: &mut RenderScratch,
) {
    clear_world_planes(canvas, &textures.palette, game.level_index());

    let player = game.player();
    let camera = Camera::new(player, canvas.width);
    draw_walls(
        &mut textures.walls,
        game.grid(),
        canvas,
        &camera,
        &mut scratch.depth,
        game.smooth_walls().then_some(&mut scratch.smooth),
    );

    let sprites = &mut scratch.sprites;
    sprites.clear();
    let pickups = game.pickups().iter().filter(|pickup| !pickup.taken);
    sprites.extend(pickups.map(|pickup| camera.sprite(pickup.position, pickup.kind.chunk(), 0.8)));
    sprites.extend(game.enemies().iter().map(|enemy| {
        let size = if enemy.kind.is_boss() { 1.1 } else { 0.9 };
        camera.sprite(enemy.position, enemy.sprite_chunk(player.position), size)
    }));
    sprites.sort_by(|a, b| b.depth.total_cmp(&a.depth));
    for sprite in sprites.iter() {
        if let Some(image) = textures.sprites.get(&sprite.chunk) {
            draw_sprite(canvas, &scratch.depth, &camera, image, sprite);
        }
    }

    if matches!(game.state(), GameState::Playing | GameState::Paused) {
        if let Some(image) = textures.sprites.get(&game.weapon().frame_chunk()) {
            draw_weapon(canvas, image);
        }
    }

    if game.state() == GameState::Playing {
        let damage_flash = game.damage_flash_strength();
        if damage_flash > 0.0 {
            draw_damage_flash(canvas, textures.palette[0x20], damage_flash);
        }
        draw_crosshair(canvas);
    }
}

/// Cast through the flat image plane and record forward depths for sprite clipping.
/// Walls are smoothed when working memory for it is supplied.
fn draw_walls(
    walls: &mut [WallTexture],
    grid: &LevelGrid,
    canvas: &mut Canvas<'_>,
    camera: &Camera,
    depths: &mut Vec<f32>,
    mut smooth: Option<&mut SmoothWalls>,
) {
    depths.resize(canvas.width, f32::MAX);
    for (x, depth) in depths.iter_mut().enumerate() {
        let hit = cast_ray(grid, camera.origin, camera.ray(x));
        *depth = hit.map_or(f32::MAX, |hit| hit.distance);
        if let Some(hit) = hit {
            draw_wall_column(walls, smooth.as_deref_mut(), canvas, camera, x, &hit);
        }
    }
    if let Some(smooth) = smooth {
        smooth.draw(canvas);
    }
}

/// Mark the center of the view.
fn draw_crosshair(canvas: &mut Canvas<'_>) {
    let (center_x, center_y) = (canvas.width / 2, canvas.height / 2);
    let arm = (canvas.height / VIEW_HEIGHT as usize).max(1);
    for offset in 0..=2 * arm {
        for (x, y) in [(center_x + offset, center_y + arm), (center_x + arm, center_y + offset)] {
            // Offsets start one arm above and left of the center.
            let (Some(x), Some(y)) = (x.checked_sub(arm), y.checked_sub(arm)) else {
                continue;
            };
            if x < canvas.width && y < canvas.height {
                *canvas.pixel(x, y) = [255, 220, 120, 255];
            }
        }
    }
}

/// Tint the viewport edge with a flash that fades toward the center.
fn draw_damage_flash(canvas: &mut Canvas<'_>, (r, g, b): (u8, u8, u8), strength: f32) {
    let (width, height) = (canvas.width, canvas.height);
    let border = (height / 8).max(1);
    for (y, row) in canvas.rows().enumerate() {
        let vertical = y.min(height - 1 - y).min(border);
        for (x, pixel) in row.iter_mut().enumerate() {
            let distance = vertical.min(x.min(width - 1 - x));
            if distance < border {
                let blend = strength * 0.58 * (1.0 - distance as f32 / border as f32);
                for (channel, target) in pixel.iter_mut().zip([r, g, b]) {
                    let base = f32::from(*channel);
                    *channel = (base + (f32::from(target) - base) * blend) as u8;
                }
            }
        }
    }
}

/// Project one wall or door column and sample or smooth its oriented texture.
fn draw_wall_column(
    walls: &mut [WallTexture],
    smooth: Option<&mut SmoothWalls>,
    canvas: &mut Canvas<'_>,
    camera: &Camera,
    x: usize,
    hit: &RayHit,
) {
    // Each texture has a page for horizontal faces, followed by one for vertical
    // (x-stepped) faces. Tiles map to pages (tile-1)*2, and doors start at
    // DOORWALL = PMSpriteStart - 8 = 98 (WL_DRAW.C).
    let page = match hit.texture {
        TextureKind::Wall(tile) => (tile as usize - 1) * 2,
        TextureKind::Door => 98,
        TextureKind::ExitDoor => 102,
        TextureKind::LockedDoor => 104,
    } + usize::from(hit.side_x);
    let page = page.min(walls.len() - 1);
    let texture = &mut walls[page];
    // HitVertWall flips westward rays, and HitHorizWall flips southward rays.
    let mirrored = matches!(hit.texture, TextureKind::Wall(_))
        && ((hit.side_x && hit.dir_x < 0.0) || (!hit.side_x && hit.dir_y > 0.0));
    let across = hit.wall_x - hit.door_offset;
    if let Some(smooth) = smooth {
        let across = if mirrored { 1.0 - across } else { across };
        smooth.add(canvas, camera, texture.smooth(), (x, hit, across));
        return;
    }

    let view_height = canvas.height as f32;
    let wall_height = (camera.focal_length / hit.distance.max(1e-4)).max(1.0);
    let top = ((view_height - wall_height) / 2.0).round() as i32;
    let tex = texture.original();
    let mut tex_x = (across * tex.width as f32) as i32;
    if mirrored {
        tex_x = tex.width as i32 - 1 - tex_x;
    }
    let start = top.max(0);
    let end = (top + wall_height as i32).min(canvas.height as i32).max(start);
    let source = tex.pixels.as_chunks::<4>().0;
    let rows = canvas.rows().take(end as usize).skip(start as usize);
    for (y, row) in (start..end).zip(rows) {
        let tex_y = ((y - top) as f32 / wall_height * tex.height as f32) as i32;
        row[x] =
            if (0..tex.width as i32).contains(&tex_x) && (0..tex.height as i32).contains(&tex_y) {
                source[tex_y as usize * tex.width + tex_x as usize]
            } else {
                [0; 4]
            };
    }
}

/// Project a sprite, clipping it against the viewport and wall depths.
fn draw_sprite(
    canvas: &mut Canvas<'_>,
    wall_depth: &[f32],
    camera: &Camera,
    image: &Image,
    sprite: &Sprite,
) {
    if sprite.depth < 1e-4 {
        return;
    }
    let scale = camera.focal_length / sprite.depth;
    let screen_x = camera.center_x + sprite.lateral * scale;
    let size = (sprite.height_fraction * scale).max(1.0);
    if screen_x + size / 2.0 <= 0.0 || screen_x - size / 2.0 >= canvas.width as f32 {
        return;
    }
    let top = canvas.height as f32 / 2.0 - size * 0.5 * sprite.height_fraction;
    let start_x = (screen_x - size / 2.0).round() as i32;
    let start_y = top.round() as i32;
    let end_x = (start_x + size as i32).min(canvas.width as i32);
    let end_y = (start_y + size as i32).min(canvas.height as i32);
    for x in start_x.max(0)..end_x {
        if sprite.depth >= wall_depth[x as usize] {
            continue;
        }
        let tex_x = ((x - start_x) as f32 / size) * image.width as f32;
        for y in start_y.max(0)..end_y {
            let tex_y = ((y - start_y) as f32 / size) * image.height as f32;
            let pixel = image.get(tex_x as i32, tex_y as i32);
            if pixel[3] != 0 {
                *canvas.pixel(x as usize, y as usize) = pixel;
            }
        }
    }
}

/// Draw the current weapon frame centered along the bottom of the view.
fn draw_weapon(canvas: &mut Canvas<'_>, image: &Image) {
    if image.width == 0 || image.height == 0 {
        return;
    }
    let (width, size) = (canvas.width as isize, canvas.height);
    let left = (width - size as isize) / 2;
    let pixels = image.pixels.as_chunks::<4>().0;
    for (y, row) in canvas.rows().enumerate() {
        let source = &pixels[y * image.height / size * image.width..][..image.width];
        for (x, &pixel) in source.iter().enumerate().filter(|(_, pixel)| pixel[3] != 0) {
            // These are the destination pixels whose nearest-neighbor sample is x.
            let edge = |x: usize| {
                (left + (x * size).div_ceil(image.width) as isize).clamp(0, width) as usize
            };
            row[edge(x)..edge(x + 1)].fill(pixel);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::Arc;

    use welf_core::VIEW_WIDTH;
    use welf_core::levels::NUM_LEVELS;

    use super::*;

    #[test]
    fn world_planes_match_registered_vga_colors_at_every_map_and_horizon() {
        let palette = palette_rgb();
        for (width, height) in [(8, 6), (7, 7)] {
            let mut frame = vec![0; width * height * 4];
            let horizon = width * (height / 2);
            let mut checksum = 0x811c_9dc5u32;
            for level in 0..NUM_LEVELS {
                let mut canvas = Canvas::new(&mut frame, (width as u32, height as u32));
                clear_world_planes(&mut canvas, &palette, level);
                let (upper, lower) = canvas.pixels.split_at(horizon);
                let (ceiling, floor) = (upper[0], lower[0]);
                assert!(upper.iter().all(|&pixel| pixel == ceiling), "level {level} ceiling");
                assert!(lower.iter().all(|&pixel| pixel == floor), "level {level} floor");
                assert_eq!(floor, [113, 113, 113, 255]);
                for channel in [ceiling, floor].into_iter().flatten() {
                    checksum = (checksum ^ u32::from(channel)).wrapping_mul(0x0100_0193);
                }
            }
            // FNV-1a of the RGBA pairs generated from WL_DRAW.C and GAMEPAL.OBJ.
            assert_eq!(checksum, 0x3d6b_6b9a);
        }
    }

    #[test]
    fn flat_wall_has_constant_height_and_even_texture_spacing() {
        let mut tiles = vec![0; 64 * 64];
        for i in 0..64 {
            tiles[i * 64 + 8] = 1;
            tiles[24 * 64 + i] = 1;
        }
        let grid = LevelGrid::from_tiles(&tiles);
        let wall = [200, 36, 12, 255];
        let mut walls = [WallTexture::new(Image { width: 1, height: 1, pixels: wall.to_vec() })];
        let expected_depth = 4.5;
        for (width, height) in [(320, 144), (321, 179)] {
            for (position, angle) in
                [(Vec2::new(3.5, 15.5), 0.0), (Vec2::new(15.5, 19.5), std::f32::consts::FRAC_PI_2)]
            {
                let player = Player::new(position, angle);
                let camera = Camera::new(&player, width as usize);
                let mut frame = vec![0; (width * height * 4) as usize];
                let mut depths = Vec::new();
                draw_walls(
                    &mut walls,
                    &grid,
                    &mut Canvas::new(&mut frame, (width, height)),
                    &camera,
                    &mut depths,
                    None,
                );

                assert!(depths.iter().all(|depth| (depth - expected_depth).abs() < 1e-5));
                let wall_height = camera.focal_length / expected_depth;
                let top = ((height as f32 - wall_height) * 0.5).round() as usize;
                for (y, row) in frame.as_chunks::<4>().0.chunks_exact(width as usize).enumerate() {
                    let expected =
                        if (top..top + wall_height as usize).contains(&y) { wall } else { [0; 4] };
                    assert!(row.iter().all(|&pixel| pixel == expected));
                }

                let tile_position = |x| {
                    let hit = cast_ray(&grid, position, camera.ray(x)).unwrap();
                    let tile = if hit.side_x { hit.tile_y } else { hit.tile_x };
                    tile as f32 + hit.wall_x
                };
                let spacing = expected_depth / camera.focal_length;
                for x in 1..width as usize {
                    assert!(
                        ((tile_position(x) - tile_position(x - 1)).abs() - spacing).abs() < 1e-5
                    );
                }
            }
        }
    }

    #[test]
    fn off_center_sprite_uses_the_same_depth_as_the_wall() {
        let (width, height) = (320, 144);
        let player = Player::new(Vec2::new(12.5, 12.5), 0.0);
        let camera = Camera::new(&player, width as usize);
        let ray_column = 272;
        let ray = camera.ray(ray_column);
        let wall_depth = vec![4.5; width as usize];
        let sprite_pixel = [72, 152, 216, 255];
        let image = Image { width: 1, height: 1, pixels: sprite_pixel.to_vec() };
        for (depth, expected) in [(4.4, sprite_pixel), (4.6, [0; 4])] {
            let sprite = camera.sprite(player.position + ray * depth, 0, 1.0);
            let mut frame = vec![0; (width * height * 4) as usize];
            let mut canvas = Canvas::new(&mut frame, (width, height));
            draw_sprite(&mut canvas, &wall_depth, &camera, &image, &sprite);
            assert_eq!(*canvas.pixel(ray_column, height as usize / 2), expected);
        }
    }

    #[test]
    #[ignore = "requires registered WL6 files in web/resources/"]
    fn wall_smoothing_preserves_the_original_status_rail() {
        let dataset = welf_assets::read_resources(Path::new("../../web/resources")).unwrap().0;
        let expected = dataset.pic_image(pics::HUD_PORTRAITS[0], &palette_rgb()).unwrap();
        let mut textures = TextureSet::new(&dataset).unwrap();
        assert!(textures.hud_portraits.iter().all(Option::is_some));
        let mut game = Game::new(Arc::new(dataset));
        game.start(0);

        let stride = VIEW_WIDTH as usize * 4;
        let mut frame = vec![0; stride * VIEW_HEIGHT as usize];
        let canvas = &mut Canvas::new(&mut frame, (VIEW_WIDTH, VIEW_HEIGHT));
        draw_screen(&mut textures, &game, canvas, &mut RenderScratch::default());
        for (row, pixels) in expected.pixels.chunks_exact(expected.width * 4).enumerate() {
            let start = ((VIEW_HEIGHT - HUD_HEIGHT) as usize + 1 + row) * stride + 12 * 4;
            assert_eq!(&frame[start..start + pixels.len()], pixels);
        }

        assert!(game.pause());
        game.menu_select(4); // Change View
        game.menu_select(3); // Wall smoothing on
        game.menu_select(4); // Back
        assert!(game.resume());

        let mut smooth = vec![0; frame.len()];
        let canvas = &mut Canvas::new(&mut smooth, (VIEW_WIDTH, VIEW_HEIGHT));
        draw_screen(&mut textures, &game, canvas, &mut RenderScratch::default());
        let hud_start = (VIEW_HEIGHT - HUD_HEIGHT) as usize * stride;
        assert_ne!(frame[..hud_start], smooth[..hud_start]);
        assert_eq!(frame[hud_start..], smooth[hud_start..]);

        assert!(game.pause());
        game.menu_select(4);
        game.menu_select(3);
        game.menu_select(4);
        assert!(game.resume());
        let canvas = &mut Canvas::new(&mut smooth, (VIEW_WIDTH, VIEW_HEIGHT));
        draw_screen(&mut textures, &game, canvas, &mut RenderScratch::default());
        assert_eq!(frame, smooth);
    }

    #[test]
    fn weapon_spans_match_nearest_neighbor_on_odd_and_narrow_views() {
        let transparent = [0, 0, 0, 0];
        let background = [48, 64, 80, 255];
        let sprite = Image {
            width: 3,
            height: 2,
            pixels: [
                transparent,
                [220, 0, 0, 255],
                transparent,
                [0, 0, 0, 255],
                [0, 0, 220, 255],
                [0, 220, 0, 255],
            ]
            .concat(),
        };
        for (width, height) in [(1, 1), (3, 8), (7, 3), (9, 5)] {
            let mut frame = background.repeat((width * height) as usize);
            draw_weapon(&mut Canvas::new(&mut frame, (width as u32, height as u32)), &sprite);
            let left = (width - height) / 2;
            for (index, actual) in frame.as_chunks::<4>().0.iter().enumerate() {
                let x = index as i32 % width - left;
                let y = index as i32 / width;
                let sample = if (0..height).contains(&x) {
                    sprite.get(x * 3 / height, y * 2 / height)
                } else {
                    transparent
                };
                assert_eq!(*actual, if sample[3] == 0 { background } else { sample });
            }
        }
    }

    #[test]
    #[ignore = "requires registered WL6 files in web/resources/"]
    fn player_weapon_and_enemy_frames_render_with_palette_colors_at_higher_resolution() {
        let dataset = welf_assets::read_resources(Path::new("../../web/resources")).unwrap().0;
        let mut textures = TextureSet::new(&dataset).unwrap();
        let enemy_sprites: usize = EnemyKind::ALL
            .iter()
            .map(|kind| {
                let movement =
                    EnemyKind::WALK_FRAMES + usize::from(kind.stand_chunk() != kind.walk_chunk(0));
                kind.rotations() * movement + 2 + usize::from(kind.aim_chunk().is_some())
            })
            .sum();
        // Each of the four weapons has a ready pose and three attack frames.
        assert_eq!(textures.sprites.len(), PickupKind::ALL.len() + enemy_sprites + 4 * 4);
        let opaque = |image: &Image| image.pixels.as_chunks::<4>().0.iter().any(|p| p[3] == 255);
        assert!(textures.sprites.values().all(opaque));
        let guard = EnemyKind::Guard;
        let aim = dataset.sprite_image(guard.aim_chunk().unwrap(), &textures.palette).unwrap();
        let fire = &textures.sprites[&guard.attack_chunk()];
        let (r, g, b) = textures.palette[53];
        assert_eq!(aim.get(27, 25)[3], 0);
        assert_eq!(fire.get(27, 25), [r, g, b, 255]);

        let mut game = Game::new(Arc::new(dataset));
        game.start(0);
        assert_eq!(game.weapon().current, WeaponType::Pistol);
        assert_eq!(game.player().ammo, 8);
        let pistol_pixel = textures.sprites[&WeaponType::Pistol.ready_chunk()].get(25, 60);
        for (width, height) in [(320u32, 180u32), (1280, 720)] {
            let mut frame = vec![0; (width * height * 4) as usize];
            let canvas = &mut Canvas::new(&mut frame, (width, height));
            draw_frame(&mut textures, &game, canvas, &mut RenderScratch::default());
            let x = (width - height) / 2 + (25 * height).div_ceil(64);
            let y = (60 * height).div_ceil(64);
            let i = ((y * width + x) * 4) as usize;
            assert_eq!(frame[i..i + 4], pistol_pixel);
            assert!(frame.as_chunks::<4>().0.iter().all(|rgba| {
                rgba[3] == 255
                    && (*rgba == [255, 220, 120, 255]
                        || textures.palette.contains(&(rgba[0], rgba[1], rgba[2])))
            }));
        }
    }

    #[test]
    fn damage_flash_colors_the_viewport_edge() {
        let mut frame = [40, 50, 60, 255].repeat(16 * 16);
        draw_damage_flash(&mut Canvas::new(&mut frame, (16, 16)), (255, 0, 0), 1.0);
        assert!(frame[0] > 40);
        assert!(frame[1] < 50);
        assert_eq!(frame[3], 255);
        let center = (8 * 16 + 8) * 4;
        assert_eq!(frame[center..center + 4], [40, 50, 60, 255]);
    }
}
