// SPDX-FileCopyrightText: 2026 Dirk Nehring <dnehring@gmx.net>
// SPDX-License-Identifier: AGPL-3.0-only

//! Status rail and heading-up overlay shared by both game clients.

use welf_assets::{Image, pics};
use welf_core::VIEW_WIDTH;
use welf_core::game::Game;
use welf_core::map::{Cell, LevelGrid, TextureKind};
use welf_core::math::Vec2;
use welf_core::pickups::PickupKind;
use welf_core::weapon::WeaponType;

use crate::glyph;

/// Status rail height in logical pixels at the base resolution.
pub const HUD_HEIGHT: u32 = 34;
/// Logical width of the status display.
const HUD_WIDTH: usize = VIEW_WIDTH as usize;
/// Status display height in logical pixels.
const RAIL_HEIGHT: usize = HUD_HEIGHT as usize;
/// Color for status values in the HUD.
const TEXT: [u8; 4] = [228, 238, 233, 255];
/// Color for secondary labels in the HUD.
const LABEL: [u8; 4] = [146, 182, 180, 255];
/// Accent color for the health bar.
const ACCENT: [u8; 4] = [111, 230, 199, 255];
/// High-contrast color of the player dot on the minimap.
const PLAYER_MARKER: [u8; 4] = [255, 238, 93, 255];
/// Color of living enemies on the minimap.
const ENEMY_MARKER: [u8; 4] = [244, 98, 102, 255];
/// Color of unopened passages and entrances to secret elevators.
const SECRET_MARKER: [u8; 4] = [57, 245, 255, 255];
/// Accent color for low health.
const WARNING: [u8; 4] = [253, 158, 111, 255];
/// Background color for recessed HUD elements.
const INSET: [u8; 4] = [10, 23, 29, 255];

/// Paint a rectangular span on the logical status rail.
fn rect(pixels: &mut [[u8; 4]], x: usize, y: usize, w: usize, h: usize, color: [u8; 4]) {
    for row in pixels.as_chunks_mut::<HUD_WIDTH>().0.iter_mut().skip(y).take(h) {
        row[x..x + w].fill(color);
    }
}

/// Draw the pixel font at an integer scale on the status rail.
fn text(pixels: &mut [[u8; 4]], x: usize, y: usize, value: &str, scale: usize, color: [u8; 4]) {
    for (i, ch) in value.chars().enumerate() {
        for row in 0..5 {
            for col in 0..3 {
                if glyph(ch, row, col) {
                    rect(pixels, x + (i * 4 + col) * scale, y + row * scale, scale, scale, color);
                }
            }
        }
    }
}

/// Draw the shared health, ammo and score rail at the viewport width.
pub fn draw_hud(
    frame: &mut [u8],
    width: usize,
    height: usize,
    game: &Game,
    portraits: &[Option<Image>; pics::HUD_PORTRAITS.len()],
) {
    let mut rail = vec![[17, 34, 41, 255]; HUD_WIDTH * RAIL_HEIGHT];
    rect(&mut rail, 0, 0, HUD_WIDTH, 1, [55, 121, 119, 255]);

    let player = game.player();
    let portrait_index =
        if player.is_dead() { 7 } else { (100.0 - player.health.ceil()) as usize / 16 };
    if let Some(portrait) = &portraits[portrait_index] {
        let pixels = portrait.pixels.as_chunks::<4>().0;
        for (y, row) in pixels.chunks_exact(portrait.width).enumerate() {
            let start = (y + 1) * HUD_WIDTH + 12;
            rail[start..start + row.len()].copy_from_slice(row);
        }
    }

    let health = game.health_fraction();
    let health_color = if health <= 0.3 { WARNING } else { ACCENT };
    let map_visible = game.minimap_visible();
    let (ammo_left, score_left) = if map_visible { (130, 174) } else { (136, 218) };
    for x in [45, ammo_left, score_left] {
        rect(&mut rail, x, 5, 1, 24, [51, 79, 82, 255]);
    }
    text(&mut rail, 53, 7, "HEALTH", 1, LABEL);
    text(&mut rail, 53, 15, &format!("{:.0}", player.health.ceil()), 2, TEXT);
    rect(&mut rail, 83, 21, 43, 3, INSET);
    rect(&mut rail, 83, 21, (43.0 * health).round() as usize, 3, health_color);
    let ammo_x = ammo_left + 8;
    text(&mut rail, ammo_x, 7, "AMMO", 1, LABEL);
    text(&mut rail, ammo_x, 15, &player.ammo.to_string(), 2, TEXT);
    let weapon = match game.weapon().current {
        WeaponType::Knife => "KNIFE",
        WeaponType::Pistol => "PISTOL",
        WeaponType::MachineGun => "MG",
        WeaponType::Chaingun => "CHAIN",
    };
    let (weapon_x, weapon_y) = if map_visible { (ammo_x, 26) } else { (178, 15) };
    text(&mut rail, weapon_x, weapon_y, weapon, 1, LABEL);
    if player.has_key {
        let (key_x, key_y) = if map_visible { (ammo_x + 20, 7) } else { (178, 23) };
        text(&mut rail, key_x, key_y, "KEY", 1, WARNING);
    }
    let score = format!("{:06}", game.score());
    let score_scale = if map_visible && score.len() > 6 { 1 } else { 2 };
    text(&mut rail, score_left + 8, 7, "SCORE", 1, LABEL);
    text(&mut rail, score_left + 8, 15, &score, score_scale, TEXT);

    let stride = width * 4;
    for (y, source) in rail.as_chunks::<HUD_WIDTH>().0.iter().enumerate() {
        let start = (y * height).div_ceil(RAIL_HEIGHT);
        let end = ((y + 1) * height).div_ceil(RAIL_HEIGHT);
        let rows = &mut frame[start * stride..end * stride];
        if let Some((first, rest)) = rows.split_at_mut_checked(stride) {
            for (x, pixel) in first.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                *pixel = source[x * HUD_WIDTH / width];
            }
            for row in rest.chunks_exact_mut(stride) {
                row.copy_from_slice(first);
            }
        }
    }
}

/// Convert an offset on the overlay to a tile-space position, with forward up.
fn map_position(origin: Vec2, forward: Vec2, right: Vec2, x: f32, y: f32) -> Vec2 {
    origin + right * x - forward * y
}

/// Color used for each collectible category on the minimap.
const fn pickup_color(kind: PickupKind) -> [u8; 4] {
    match kind {
        PickupKind::Key => [248, 248, 255, 255],
        PickupKind::Food | PickupKind::FoodBowl | PickupKind::FirstAid | PickupKind::OneUp => {
            [75, 235, 137, 255]
        }
        PickupKind::Ammo => [86, 169, 255, 255],
        PickupKind::MachineGun | PickupKind::Chaingun => [211, 144, 255, 255],
        PickupKind::Cross | PickupKind::Chalice | PickupKind::Book | PickupKind::Crown => {
            [255, 172, 81, 255]
        }
    }
}

/// Blend the overlay while preserving the alpha of the playfield.
fn blend(pixel: &mut [u8], rgb: [u8; 3], opacity: u16) {
    for (channel, map) in pixel.iter_mut().zip(rgb) {
        *channel = ((u16::from(*channel) * (255 - opacity) + u16::from(map) * opacity) / 255) as u8;
    }
}

/// Draw a round marker at a pixel offset from the center, clipped to the map.
fn draw_map_dot(
    frame: &mut [u8],
    width: usize,
    map_center: Vec2,
    offset: Vec2,
    map_radius_squared: f32,
    marker_radius: f32,
    color: [u8; 4],
) {
    if offset.dot(offset) > map_radius_squared {
        return;
    }
    let center = map_center + offset;
    let marker_radius_squared = marker_radius * marker_radius;
    for y in (center.y - marker_radius).floor() as usize..(center.y + marker_radius).ceil() as usize
    {
        for x in
            (center.x - marker_radius).floor() as usize..(center.x + marker_radius).ceil() as usize
        {
            let pixel = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
            let from_marker = pixel - center;
            let from_map = pixel - map_center;
            if from_marker.dot(from_marker) <= marker_radius_squared
                && from_map.dot(from_map) <= map_radius_squared
            {
                let i = (y * width + x) * 4;
                frame[i..i + 4].copy_from_slice(&color);
            }
        }
    }
}

/// Draw cyan rings at pushable walls and secret elevator entrances.
fn draw_secret_markers(
    frame: &mut [u8],
    width: usize,
    grid: &LevelGrid,
    map_center: Vec2,
    radius_squared: f32,
    marker_radius: f32,
    project: impl Fn(Vec2) -> Vec2,
) {
    for (x, y) in grid.secret_passages() {
        let offset = project(Vec2::new(x as f32 + 0.5, y as f32 + 0.5));
        draw_map_dot(
            frame,
            width,
            map_center,
            offset,
            radius_squared,
            marker_radius,
            SECRET_MARKER,
        );
        draw_map_dot(frame, width, map_center, offset, radius_squared, marker_radius - 1.5, INSET);
    }
}

/// Draw the 13.5-tile minimap against the lower-right border of the frame.
pub fn draw_minimap(
    frame: &mut [u8],
    width: usize,
    height: usize,
    view_height: usize,
    game: &Game,
) {
    let diameter = (view_height * 60 / 100).min(width * 28 / 100);
    if diameter < 12 {
        return;
    }
    let left = width - diameter;
    let top = height - diameter;
    let radius = diameter as f32 * 0.5;
    let radius_squared = radius * radius;
    let ring = (radius * 0.045).max(1.0);
    let inner_radius_squared = (radius - ring) * (radius - ring);
    let enemy_marker_radius = ((diameter as f32 * 0.012).clamp(1.0, 6.0) * 0.8).max(1.0);
    let scale = 13.5 / radius;
    let player = game.player();
    let forward = player.facing();
    let right = Vec2::new(-forward.y, forward.x);
    let grid = game.grid();
    for y in 0..diameter {
        let dy = y as f32 + 0.5 - radius;
        for x in 0..diameter {
            let dx = x as f32 + 0.5 - radius;
            let distance_squared = dx * dx + dy * dy;
            if distance_squared > radius_squared {
                continue;
            }
            let offset = ((top + y) * width + left + x) * 4;
            let pixel = &mut frame[offset..offset + 4];
            let (rgb, opacity) = if distance_squared >= inner_radius_squared {
                ([94, 181, 170], 210)
            } else {
                let point = map_position(player.position, forward, right, dx * scale, dy * scale);
                let cell = grid.cell_at(point.x.floor() as i32, point.y.floor() as i32);
                match cell {
                    Some(Cell::Wall(_) | Cell::MovingWall) => ([11, 21, 24], 210),
                    Some(Cell::Door(texture, index)) if grid.doors[index].blocks() => {
                        if matches!(texture, TextureKind::LockedDoor | TextureKind::ExitDoor) {
                            ([225, 160, 91], 220)
                        } else {
                            ([106, 224, 184], 198)
                        }
                    }
                    Some(_) => ([111, 145, 132], 210),
                    None => ([7, 15, 20], 210),
                }
            };
            blend(pixel, rgb, opacity);
        }
    }

    let map_center = Vec2::new(left as f32 + radius, top as f32 + radius);
    let project = |position| {
        let delta: Vec2 = position - player.position;
        Vec2::new(delta.dot(right) / scale, -delta.dot(forward) / scale)
    };
    let secret_radius = (diameter as f32 * 0.018).clamp(2.0, 7.0);
    draw_secret_markers(frame, width, grid, map_center, radius_squared, secret_radius, project);
    for pickup in game.pickups().iter().filter(|pickup| !pickup.taken) {
        draw_map_dot(
            frame,
            width,
            map_center,
            project(pickup.position),
            radius_squared,
            enemy_marker_radius,
            pickup_color(pickup.kind),
        );
    }
    for enemy in game.enemies().iter().filter(|enemy| enemy.is_alive()) {
        draw_map_dot(
            frame,
            width,
            map_center,
            project(enemy.position),
            radius_squared,
            enemy_marker_radius,
            ENEMY_MARKER,
        );
    }
    let player_radius = (diameter as f32 * 0.016).clamp(1.5, 8.0);
    let center_offset = Vec2::default();
    draw_map_dot(
        frame,
        width,
        map_center,
        center_offset,
        radius_squared,
        player_radius + 1.0,
        INSET,
    );
    draw_map_dot(
        frame,
        width,
        map_center,
        center_offset,
        radius_squared,
        player_radius,
        PLAYER_MARKER,
    );
}

#[cfg(test)]
mod tests {
    use std::{path::Path, sync::Arc};

    use welf_assets::DataSet;
    use welf_core::input::InputState;

    use super::*;

    #[test]
    fn minimap_projects_forward_and_right_relative_to_player() {
        let origin = Vec2::new(5.5, 8.5);
        let east = Vec2::new(1.0, 0.0);
        let south = Vec2::new(0.0, 1.0);
        assert_eq!(map_position(origin, east, south, 0.0, -2.0), Vec2::new(7.5, 8.5));
        assert_eq!(
            map_position(origin, south, Vec2::new(-1.0, 0.0), 0.0, -2.0),
            Vec2::new(5.5, 10.5)
        );
        assert_eq!(
            map_position(origin, south, Vec2::new(-1.0, 0.0), 2.0, 0.0),
            Vec2::new(3.5, 8.5)
        );
    }

    #[test]
    #[ignore = "requires registered WL6 files in web/resources/"]
    fn minimap_displays_a_wall_twelve_tiles_ahead() {
        let mut dataset = DataSet::read_from(Path::new("../../web/resources")).unwrap();
        let level = &mut dataset.levels[0];
        level.tiles.fill(107);
        level.objects.fill(0);
        level.objects[32 * 64 + 32] = 20;
        level.tiles[32 * 64 + 44] = 1;
        let game = Game::new(Arc::new(dataset));

        let (width, height) = (800, 400);
        let mut frame = [0, 0, 0, 255].repeat(width * height);
        draw_minimap(&mut frame, width, height, height, &game);
        let pixel = |x, y| frame.as_chunks::<4>().0[y * width + x];
        assert_eq!(pixel(688, 288), PLAYER_MARKER);
        assert_eq!(pixel(692, 288), INSET);
        assert_eq!(pixel(688, 188), [9, 17, 19, 255]);
        assert_eq!(pixel(693, 288), [91, 119, 108, 255]);
        assert_eq!(pixel(688, 175), [0, 0, 0, 255]);
        assert_eq!(pixel(688, 399), [77, 149, 140, 255]);
    }

    #[test]
    #[ignore = "requires registered WL6 files in web/resources/"]
    fn minimap_marks_secret_walls_until_pushed_and_keeps_elevator_markers() {
        let mut dataset = DataSet::read_from(Path::new("../../web/resources")).unwrap();
        let level = &mut dataset.levels[0];
        level.tiles.fill(140);
        level.objects.fill(0);
        level.objects[32 * 64 + 32] = 20;
        level.tiles[32 * 64 + 33] = 1;
        level.objects[32 * 64 + 33] = 98;
        level.tiles[32 * 64 + 36] = 100;
        level.tiles[32 * 64 + 37] = 107;
        let mut game = Game::new(Arc::new(dataset));
        game.start(0, true);

        let (width, height) = (800, 400);
        let mut frame = [0, 0, 0, 255].repeat(width * height);
        let marker = |frame: &[u8], y: usize| frame.as_chunks::<4>().0[y * width + 691];
        draw_minimap(&mut frame, width, height, height, &game);
        assert_eq!(marker(&frame, 280), SECRET_MARKER);
        assert_eq!(marker(&frame, 255), SECRET_MARKER);

        game.update(1.0 / 60.0, &mut InputState { interact_pressed: true, ..Default::default() });
        frame.fill(0);
        draw_minimap(&mut frame, width, height, height, &game);
        assert_ne!(marker(&frame, 280), SECRET_MARKER);
        assert_eq!(marker(&frame, 255), SECRET_MARKER);
    }

    #[test]
    #[ignore = "requires registered WL6 files in web/resources/"]
    fn minimap_tracks_moving_and_defeated_enemies() {
        let mut dataset = DataSet::read_from(Path::new("../../web/resources")).unwrap();
        let level = &mut dataset.levels[0];
        level.tiles.fill(107);
        level.objects.fill(0);
        level.objects[32 * 64 + 32] = 20;
        level.objects[32 * 64 + 36] = 134; // Dog, defeated by one pistol shot.
        level.objects[32 * 64 + 41] = 108; // Guard, starts beyond firing range.
        level.objects[32 * 64 + 48] = 108; // Guard outside the minimap.
        let mut game = Game::new(Arc::new(dataset));
        game.start(0, true);

        let (width, height) = (800, 400);
        let render = |game: &Game| {
            let mut frame = [0, 0, 0, 255].repeat(width * height);
            draw_minimap(&mut frame, width, height, height, game);
            frame
        };
        let pixel = |frame: &[u8], x, y| frame.as_chunks::<4>().0[y * width + x];
        let before = render(&game);
        assert_eq!(pixel(&before, 688, 255), ENEMY_MARKER);
        assert_eq!(pixel(&before, 688, 213), ENEMY_MARKER);
        assert!(
            before
                .as_chunks::<4>()
                .0
                .iter()
                .enumerate()
                .all(|(i, color)| { *color != ENEMY_MARKER || (210..=258).contains(&(i / width)) })
        );

        game.update(0.25, &mut InputState { fire_pressed: true, ..Default::default() });
        assert!(!game.enemies()[0].is_alive());
        let after = render(&game);
        assert_ne!(pixel(&after, 688, 255), ENEMY_MARKER);
        assert_ne!(pixel(&after, 688, 213), ENEMY_MARKER);
        assert_eq!(pixel(&after, 688, 216), ENEMY_MARKER);
    }

    #[test]
    #[ignore = "requires registered WL6 files in web/resources/"]
    fn minimap_distinguishes_pickups_and_removes_collected_items() {
        let mut dataset = DataSet::read_from(Path::new("../../web/resources")).unwrap();
        let level = &mut dataset.levels[0];
        level.tiles.fill(140);
        level.objects.fill(0);
        level.objects[32 * 64 + 32] = 20;
        level.objects[32 * 64 + 34] = 43;
        level.objects[32 * 64 + 36] = 29;
        level.objects[32 * 64 + 39] = 49;
        level.objects[32 * 64 + 41] = 50;
        level.objects[32 * 64 + 44] = 55;
        let mut game = Game::new(Arc::new(dataset));
        game.start(0, true);

        let (width, height) = (800, 400);
        let mut frame = [0, 0, 0, 255].repeat(width * height);
        draw_minimap(&mut frame, width, height, height, &game);
        let pixel = |frame: &[u8], y: usize| frame.as_chunks::<4>().0[y * width + 688];
        for (y, kind) in [
            (271, PickupKind::Key),
            (255, PickupKind::FoodBowl),
            (230, PickupKind::Ammo),
            (213, PickupKind::MachineGun),
            (188, PickupKind::Crown),
        ] {
            assert_eq!(pixel(&frame, y), pickup_color(kind));
        }
        let mut forward = InputState { forward: 1.0, ..Default::default() };
        for _ in 0..50 {
            game.update(1.0 / 60.0, &mut forward);
        }
        assert!(game.player().has_key);
        frame.fill(0);
        draw_minimap(&mut frame, width, height, height, &game);
        assert!(!frame.as_chunks::<4>().0.contains(&pickup_color(PickupKind::Key)));
        assert!(frame.as_chunks::<4>().0.contains(&pickup_color(PickupKind::FoodBowl)));
        for _ in 0..150 {
            game.update(1.0 / 60.0, &mut forward);
        }
        assert_eq!(game.score(), PickupKind::Crown.score_value());
    }
}
