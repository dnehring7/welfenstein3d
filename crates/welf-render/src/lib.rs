// SPDX-FileCopyrightText: 2026 Dirk Nehring <dnehring@gmx.net>
// SPDX-FileCopyrightText: id Software, Inc.
// SPDX-License-Identifier: AGPL-3.0-only AND LicenseRef-id-Software-Limited-Use

//! Platform-independent RGBA renderer with raycast walls, billboard sprites,
//! and weapon frames. All
//! textures are decoded once from the [`DataSet`] at startup; wall
//! pages follow the original mapping `horizwall[i] = (i-1)*2`,
//! `vertwall[i] = (i-1)*2+1` (`WL_DRAW.C`). Used by both the WASM
//! canvas blitter and the native binary.

use welf_assets::{DataSet, Image, palette_rgb, pics};
use welf_core::game::{Game, GameState};
use welf_core::map::TextureKind;
use welf_core::math::Vec2;
use welf_core::pickups::PickupKind;
use welf_core::{FOV, VIEW_HEIGHT, VIEW_WIDTH};

mod font;
mod hud;

pub use font::glyph;
pub use hud::HUD_HEIGHT;

/// VGA palette index for the floor.
const FLOOR_COLOR: usize = 0x19;
// Palette indices from the WL6 ceiling table in WL_DRAW.C.
/// Ceiling palette index for each map in the registered data.
const CEILING_COLORS: [usize; 60] = [
    0x1d, 0x1d, 0x1d, 0x1d, 0x1d, 0x1d, 0x1d, 0x1d, 0x1d, 0xbf, 0x4e, 0x4e, 0x4e, 0x1d, 0x8d, 0x4e,
    0x1d, 0x2d, 0x1d, 0x8d, 0x1d, 0x1d, 0x1d, 0x1d, 0x1d, 0x2d, 0xdd, 0x1d, 0x1d, 0x98, 0x1d, 0x9d,
    0x2d, 0xdd, 0xdd, 0x9d, 0x2d, 0x4d, 0x1d, 0xdd, 0x7d, 0x1d, 0x2d, 0x2d, 0xdd, 0xd7, 0x1d, 0x1d,
    0x1d, 0x2d, 0x1d, 0x1d, 0x1d, 0x1d, 0xdd, 0xdd, 0x7d, 0xdd, 0xdd, 0xdd,
];

/// Decoded textures for one [`DataSet`], shared by all frames.
#[derive(Debug)]
pub struct TextureSet {
    /// Wall textures: index = VSWAP page (0-105).
    pub wall_textures: Vec<Image>,
    /// Door textures: normal, locked, exit.
    pub door_textures: Vec<Image>,
    /// Sprite images sorted by VSWAP chunk number.
    pub sprite_images: Vec<(usize, Image)>,
    /// Weapon frames by (chunk, attack).
    pub weapon_frames: Vec<(usize, bool, Image)>,
    /// The original HUD portrait pictures decoded with the VGA palette.
    hud_portraits: [Option<Image>; pics::HUD_PORTRAITS.len()],
    /// Expanded VGA palette used to render the scene.
    palette: Vec<(u8, u8, u8)>,
}

impl TextureSet {
    /// Decode the wall, door, sprite and weapon images needed by the renderer.
    ///
    /// # Errors
    ///
    /// Returns an error when a required wall or door texture is missing.
    pub fn new(dataset: &DataSet) -> Result<Self, String> {
        use welf_core::enemies::EnemyKind;
        use welf_core::weapon::WeaponType;

        let palette = palette_rgb();

        // Wall tiles map to pages (tile-1)*2 and (tile-1)*2+1; the
        // VSWAP wall block is chunks 0-105 (PMSpriteStart = 106),
        // covering tiles 1-53. The 60 shipped maps use tiles 1-49.
        let mut wall_textures = Vec::with_capacity(106);
        for page in 1u16..=106 {
            wall_textures.push(
                dataset
                    .wall_image(page, &palette)
                    .ok_or_else(|| format!("wall page {page} missing"))?,
            );
        }
        // Door pages: DOORWALL = PMSpriteStart - 8 = 98 (WL_DRAW.C).
        // HitHorizDoor uses doorpage, HitVertDoor uses doorpage+1, so
        // each kind needs both faces: normal 98/99, exit 102/103,
        // locked 104/105 (VSWAP chunks). wall_image(n) loads chunk
        // n-1, so the pairs are (99, 100), (103, 104), (105, 106).
        // Stored as [normal_h, normal_v, locked_h, locked_v,
        // exit_h, exit_v] and indexed by kind * 2 + side.
        let door_textures = vec![
            dataset.wall_image(99, &palette).ok_or_else(|| "door texture missing".to_string())?,
            dataset.wall_image(100, &palette).ok_or_else(|| "door texture missing".to_string())?,
            dataset
                .wall_image(105, &palette)
                .ok_or_else(|| "locked door texture missing".to_string())?,
            dataset
                .wall_image(106, &palette)
                .ok_or_else(|| "locked door texture missing".to_string())?,
            dataset
                .wall_image(103, &palette)
                .ok_or_else(|| "exit door texture missing".to_string())?,
            dataset
                .wall_image(104, &palette)
                .ok_or_else(|| "exit door texture missing".to_string())?,
        ];

        let mut sprite_images = Vec::new();
        let mut add_sprite = |chunk: usize| {
            if let Some(img) = dataset.sprite_image(chunk, &palette) {
                sprite_images.push((chunk, img));
            }
        };
        // Pickups.
        for kind in PickupKind::ALL {
            add_sprite(kind.chunk());
        }
        // Enemies: movement, attack, and death frames for every kind.
        for kind in EnemyKind::ALL {
            for rotation in 0..kind.rotations() {
                if kind.stand_chunk() != kind.walk_chunk(0) {
                    add_sprite(kind.stand_chunk() + rotation);
                }
                for frame in 0..EnemyKind::WALK_FRAMES {
                    add_sprite(kind.walk_chunk(frame) + rotation);
                }
            }
            if let Some(chunk) = kind.aim_chunk() {
                add_sprite(chunk);
            }
            add_sprite(kind.attack_chunk());
            add_sprite(kind.dead_chunk());
        }
        sprite_images.sort_unstable_by_key(|(chunk, _)| *chunk);

        let mut weapon_frames = Vec::new();
        for kind in
            [WeaponType::Knife, WeaponType::Pistol, WeaponType::MachineGun, WeaponType::Chaingun]
        {
            if let Some(img) = dataset.sprite_image(kind.ready_chunk(), &palette) {
                weapon_frames.push((kind.ready_chunk(), false, img));
            }
            for chunk in kind.attack_chunk()..=kind.attack_chunk() + 2 {
                if let Some(img) = dataset.sprite_image(chunk, &palette) {
                    weapon_frames.push((chunk, true, img));
                }
            }
        }

        let hud_portraits = pics::HUD_PORTRAITS.map(|chunk| {
            dataset
                .pic_image(chunk, &palette)
                .filter(|image| (image.width, image.height) == (24, 32))
        });
        Ok(Self {
            wall_textures,
            door_textures,
            sprite_images,
            weapon_frames,
            hud_portraits,
            palette,
        })
    }
}

/// Render one frame of `game` into `fb` (`VIEW_WIDTH` x `VIEW_HEIGHT` RGBA).
pub fn render_frame(textures: &TextureSet, game: &Game, fb: &mut [u8]) {
    render_frame_at_resolution(textures, game, fb, VIEW_WIDTH, VIEW_HEIGHT);
}

/// Render the playfield and its status rail into a single RGBA buffer.
///
/// The dimensions describe the complete surface, including the status rail.
pub fn render_screen_at_resolution(
    textures: &TextureSet,
    game: &Game,
    fb: &mut [u8],
    width: u32,
    height: u32,
) {
    let show_hud = matches!(
        game.state(),
        GameState::Playing
            | GameState::Paused
            | GameState::LevelResults(_)
            | GameState::Defeated
            | GameState::Victory
    );
    if !show_hud || height < 2 {
        render_frame_at_resolution(textures, game, fb, width, height);
        return;
    }
    let hud_height = (height * HUD_HEIGHT / VIEW_HEIGHT).max(1);
    let view_height = height - hud_height;
    let (view, panel) = fb.split_at_mut(width as usize * view_height as usize * 4);
    render_frame_at_resolution(textures, game, view, width, view_height);
    hud::draw_hud(panel, width as usize, hud_height as usize, game, &textures.hud_portraits);
    if game.minimap_visible() {
        hud::draw_minimap(fb, width as usize, height as usize, view_height as usize, game);
    }
}

/// Render one frame into a nonempty `width` by `height` RGBA framebuffer.
pub fn render_frame_at_resolution(
    textures: &TextureSet,
    game: &Game,
    fb: &mut [u8],
    width: u32,
    height: u32,
) {
    let ceiling_index = CEILING_COLORS.get(game.level_index()).copied().unwrap_or(0x1d);
    let (ceiling, floor) = fb.split_at_mut(width as usize * (height / 2) as usize * 4);
    for (region, index) in [(ceiling, ceiling_index), (floor, FLOOR_COLOR)] {
        let (r, g, b) = textures.palette[index];
        for pixel in region.as_chunks_mut::<4>().0 {
            *pixel = [r, g, b, 255];
        }
    }

    let player = game.player();
    let origin = player.position;
    let angle = player.angle;

    let mut zbuffer = vec![f32::MAX; width as usize];
    let half_fov = FOV / 2.0;
    for (x, depth) in zbuffer.iter_mut().enumerate() {
        let camera_x = (x as f32 / width as f32) * 2.0 - 1.0;
        let ray_angle = angle + camera_x * half_fov;
        let dir = Vec2::from_angle(ray_angle);
        if let Some(hit) = welf_core::raycast::cast_ray(game.grid(), origin, dir) {
            *depth = hit.distance;
            draw_wall_column(
                &textures.wall_textures,
                &textures.door_textures,
                fb,
                width,
                height,
                x,
                &hit,
            );
        }
    }

    let mut drawables: Vec<(f32, usize, Vec2, f32)> = Vec::new();
    for pickup in game.pickups() {
        if !pickup.taken {
            drawables.push((
                origin.distance_to(pickup.position),
                pickup.kind.chunk(),
                pickup.position,
                0.8,
            ));
        }
    }
    for enemy in game.enemies() {
        let fraction = if enemy.kind.is_boss() { 1.1 } else { 0.9 };
        drawables.push((
            origin.distance_to(enemy.position),
            enemy.sprite_chunk(origin),
            enemy.position,
            fraction,
        ));
    }
    drawables.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    for (_, chunk, pos, fraction) in drawables {
        draw_sprite(
            &textures.sprite_images,
            fb,
            &zbuffer,
            width,
            height,
            origin,
            angle,
            chunk,
            fraction,
            pos,
        );
    }

    if matches!(game.state(), GameState::Playing | GameState::Paused) {
        let chunk = game.weapon().frame_chunk();
        if let Some((_, _, frame)) = textures.weapon_frames.iter().find(|(c, _, _)| *c == chunk) {
            draw_weapon(fb, frame, width, height);
        }
    }

    if game.state() == GameState::Playing {
        let damage_flash = game.damage_flash_strength();
        if damage_flash > 0.0 {
            draw_damage_flash(
                fb,
                width as usize,
                height as usize,
                textures.palette[0x20],
                damage_flash,
            );
        }
        let (cx, cy) = (width as i32 / 2, height as i32 / 2);
        let arm = (height / VIEW_HEIGHT).max(1) as i32;
        for d in -arm..=arm {
            for (x, y) in [(cx + d, cy), (cx, cy + d)] {
                if x >= 0 && y >= 0 && (x as u32) < width && (y as u32) < height {
                    let i = (y as usize * width as usize + x as usize) * 4;
                    fb[i..i + 4].copy_from_slice(&[255, 220, 120, 255]);
                }
            }
        }
    }
}

/// Tint the viewport edge with a flash that fades toward the center.
fn draw_damage_flash(
    fb: &mut [u8],
    width: usize,
    height: usize,
    (r, g, b): (u8, u8, u8),
    strength: f32,
) {
    let border = (height / 8).max(1);
    for (y, row) in fb.chunks_exact_mut(width * 4).enumerate() {
        let vertical = y.min(height - 1 - y).min(border);
        for (x, pixel) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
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

/// Project one wall or door column and sample its oriented texture.
fn draw_wall_column(
    wall_textures: &[Image],
    door_textures: &[Image],
    fb: &mut [u8],
    view_w: u32,
    view_h: u32,
    x: usize,
    hit: &welf_core::raycast::RayHit,
) {
    let wall_height = (view_h as f32 / hit.distance.max(1e-4)).max(1.0);
    let top = ((view_h as f32 - wall_height) / 2.0).round() as i32;
    let tex = match hit.texture {
        TextureKind::Wall(tile) => {
            let page =
                if hit.side_x { (tile as usize - 1) * 2 + 1 } else { (tile as usize - 1) * 2 };
            &wall_textures[page.min(wall_textures.len() - 1)]
        }
        // side_x = hit a vertical (x-stepped) face -> the vertical
        // door page (doorpage+1, HitVertDoor); otherwise the
        // horizontal page (doorpage, HitHorizDoor). Kinds are stored
        // as pairs [normal, locked, exit] * 2 + side.
        TextureKind::Door => &door_textures[usize::from(hit.side_x)],
        TextureKind::LockedDoor => &door_textures[2 + usize::from(hit.side_x)],
        TextureKind::ExitDoor => &door_textures[4 + usize::from(hit.side_x)],
    };
    let mut tex_x = ((hit.wall_x - hit.door_offset) * tex.width as f32) as i32;
    // HitVertWall flips westward rays, and HitHorizWall flips southward rays.
    if matches!(hit.texture, TextureKind::Wall(_))
        && ((hit.side_x && hit.dir_x < 0.0) || (!hit.side_x && hit.dir_y > 0.0))
    {
        tex_x = tex.width as i32 - 1 - tex_x;
    }
    for y in top.max(0)..(top + wall_height as i32).min(view_h as i32) {
        let tex_y = ((y - top) as f32 / wall_height * tex.height as f32) as i32;
        let p = tex.get(tex_x, tex_y);
        let i = (y as usize * view_w as usize + x) * 4;
        fb[i..i + 4].copy_from_slice(&p);
    }
}

/// Project a sprite, clipping it against the viewport and wall depths.
#[allow(clippy::too_many_arguments)]
fn draw_sprite(
    sprite_images: &[(usize, Image)],
    fb: &mut [u8],
    zbuffer: &[f32],
    view_w: u32,
    view_h: u32,
    origin: Vec2,
    angle: f32,
    chunk: usize,
    height_fraction: f32,
    pos: Vec2,
) {
    let rel = pos - origin;
    let dist = rel.length();
    if dist < 1e-4 {
        return;
    }
    let bearing = rel.y.atan2(rel.x);
    let mut delta = bearing - angle;
    delta = (delta + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
    if delta.abs() > FOV / 2.0 + 0.2 {
        return;
    }
    let screen_x = ((delta / (FOV / 2.0)) * 0.5 + 0.5) * view_w as f32;
    let scale = view_h as f32 / dist;
    let height = (height_fraction * scale).max(1.0);
    let width = height;
    let top = view_h as f32 / 2.0 - height * 0.5 + (height * 0.5 * (1.0 - height_fraction));
    let Ok(index) = sprite_images.binary_search_by_key(&chunk, |(id, _)| *id) else {
        return;
    };
    let img = &sprite_images[index].1;
    let start_x = (screen_x - width / 2.0).round() as i32;
    let start_y = top.round() as i32;
    let end_x = (start_x + width as i32).min(view_w as i32);
    let end_y = (start_y + height as i32).min(view_h as i32);
    for sx in start_x.max(0)..end_x {
        if dist >= zbuffer[sx as usize] {
            continue;
        }
        let tex_x = ((sx - start_x) as f32 / width) * img.width as f32;
        for sy in start_y.max(0)..end_y {
            let tex_y = ((sy - start_y) as f32 / height) * img.height as f32;
            let p = img.get(tex_x as i32, tex_y as i32);
            if p[3] == 0 {
                continue;
            }
            let i = (sy as usize * view_w as usize + sx as usize) * 4;
            fb[i..i + 4].copy_from_slice(&p);
        }
    }
}

/// Draw the current weapon frame centered along the bottom of the view.
fn draw_weapon(fb: &mut [u8], frame: &Image, view_w: u32, view_h: u32) {
    if frame.width == 0 || frame.height == 0 {
        return;
    }

    let size = view_h as usize;
    let left = (view_w as isize - size as isize) / 2;
    let pixels = frame.pixels.as_chunks::<4>().0;
    for (y, row) in fb.chunks_exact_mut(view_w as usize * 4).take(size).enumerate() {
        let tex_y = y * frame.height / size;
        let source = &pixels[tex_y * frame.width..][..frame.width];
        let dest = row.as_chunks_mut::<4>().0;
        for (x, &pixel) in source.iter().enumerate() {
            if pixel[3] == 0 {
                continue;
            }
            // These are the destination pixels whose nearest-neighbor sample is x.
            let start = left + (x * size).div_ceil(frame.width) as isize;
            let end = left + ((x + 1) * size).div_ceil(frame.width) as isize;
            let start = start.clamp(0, view_w as isize) as usize;
            let end = end.clamp(0, view_w as isize) as usize;
            dest[start..end].fill(pixel);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::Arc;

    use welf_core::enemies::EnemyKind;
    use welf_core::weapon::WeaponType;

    use super::*;

    #[test]
    #[ignore = "requires registered WL6 files in web/resources/"]
    fn status_rail_draws_the_original_healthy_portrait() {
        let dataset = DataSet::read_from(Path::new("../../web/resources")).unwrap();
        let expected = dataset.pic_image(pics::HUD_PORTRAITS[0], &palette_rgb()).unwrap();
        let textures = TextureSet::new(&dataset).unwrap();
        assert!(textures.hud_portraits.iter().all(Option::is_some));
        let mut game = Game::new(Arc::new(dataset));
        game.start(0, true);

        let stride = VIEW_WIDTH as usize * 4;
        let mut frame = vec![0; stride * VIEW_HEIGHT as usize];
        render_screen_at_resolution(&textures, &game, &mut frame, VIEW_WIDTH, VIEW_HEIGHT);
        for (row, pixels) in expected.pixels.chunks_exact(expected.width * 4).enumerate() {
            let start = ((VIEW_HEIGHT - HUD_HEIGHT) as usize + 1 + row) * stride + 12 * 4;
            assert_eq!(&frame[start..start + pixels.len()], pixels);
        }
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
            draw_weapon(&mut frame, &sprite, width as u32, height as u32);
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
        let dataset = DataSet::read_from(Path::new("../../web/resources")).unwrap();
        let textures = TextureSet::new(&dataset).unwrap();
        let enemy_sprites: usize = EnemyKind::ALL
            .iter()
            .map(|kind| {
                let movement =
                    EnemyKind::WALK_FRAMES + usize::from(kind.stand_chunk() != kind.walk_chunk(0));
                kind.rotations() * movement + 2 + usize::from(kind.aim_chunk().is_some())
            })
            .sum();
        assert_eq!(textures.sprite_images.len(), PickupKind::ALL.len() + enemy_sprites);
        assert!(
            textures.sprite_images.iter().all(|(_, image)| image
                .pixels
                .as_chunks::<4>()
                .0
                .iter()
                .any(|rgba| rgba[3] == 255))
        );
        assert_eq!(textures.weapon_frames.len(), 4 * 4);
        let guard = EnemyKind::Guard;
        let aim = dataset.sprite_image(guard.aim_chunk().unwrap(), &textures.palette).unwrap();
        let fire = textures
            .sprite_images
            .iter()
            .find(|(chunk, _)| *chunk == guard.attack_chunk())
            .unwrap();
        let (r, g, b) = textures.palette[53];
        assert_eq!(aim.get(27, 25)[3], 0);
        assert_eq!(fire.1.get(27, 25), [r, g, b, 255]);

        let mut game = Game::new(Arc::new(dataset));
        game.start(0, true);
        assert_eq!(game.weapon().current, WeaponType::Pistol);
        assert_eq!(game.player().ammo, 8);
        let pistol = &textures
            .weapon_frames
            .iter()
            .find(|(chunk, _, _)| *chunk == WeaponType::Pistol.ready_chunk())
            .unwrap()
            .2;
        for (width, height) in [(320u32, 180u32), (1280, 720)] {
            let mut frame = vec![0; (width * height * 4) as usize];
            render_frame_at_resolution(&textures, &game, &mut frame, width, height);
            let x = (width - height) / 2 + (25 * height).div_ceil(64);
            let y = (60 * height).div_ceil(64);
            let i = ((y * width + x) * 4) as usize;
            assert_eq!(frame[i..i + 4], pistol.get(25, 60));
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
        draw_damage_flash(&mut frame, 16, 16, (255, 0, 0), 1.0);
        assert!(frame[0] > 40);
        assert!(frame[1] < 50);
        assert_eq!(frame[3], 255);
        let center = (8 * 16 + 8) * 4;
        assert_eq!(frame[center..center + 4], [40, 50, 60, 255]);
    }
}
