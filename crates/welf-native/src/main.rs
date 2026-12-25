// SPDX-FileCopyrightText: 2026 Dirk Nehring <dnehring@gmx.net>
// SPDX-License-Identifier: AGPL-3.0-only

//! Native desktop front end: loads the original `.WL6` files from
//! `web/resources/` in the workspace or `resources/` beside a standalone
//! executable, parses them into a [`DataSet`], and plays the game
//! with `minifb`. Keyboard only: ↑/↓ + Enter + Esc in the menus,
//! WASD + arrows + Space + E + 1-4 in game. No joystick support,
//! mirroring the WASM build.

mod audio;
mod storage;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use minifb::{Key, KeyRepeat, ScaleMode, Window, WindowOptions};
use welf_assets::DataSet;
use welf_assets::audio::AudioArchive;
use welf_core::game::{Game, GameState, MenuAction};
use welf_core::input::InputState;
use welf_core::player::TURN_SPEED;
use welf_core::storage::MenuData;
use welf_core::{VIEW_HEIGHT, VIEW_WIDTH};
use welf_render::{TextureSet, glyph, render_screen_at_resolution};

use crate::audio::AudioOutput;
use crate::storage::DesktopStore;

/// Fixed simulation timestep in seconds.
const STEP: f32 = 1.0 / 60.0;
/// Initial window scale relative to the logical view dimensions.
const SCALE: u32 = 4; // 320x180 -> 1280x720 window

/// Find the installed resource directory, preferring files beside the executable.
fn resource_dir() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent().map(|p| p.join("resources")) {
            if dir.join("GAMEMAPS.WL6").is_file() {
                return dir;
            }
        }
    }
    PathBuf::from("web/resources")
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    let resources = resource_dir();
    let dataset = Arc::new(DataSet::read_from(&resources)?);
    let archive = AudioArchive::read_from(&resources)?;
    let textures = TextureSet::new(&dataset)?;
    let mut game = Game::new(Arc::clone(&dataset));

    if let Some(pos) = args.iter().position(|a| a == "--shot") {
        let path = args.get(pos + 1).ok_or("--shot requires a path argument")?;
        write_smoke_frame(&mut game, &textures, path)?;
        return Ok(());
    }
    game.menu_hotkey(MenuAction::BackToDemo.hotkey());

    let mut window = Window::new(
        "Welfenstein 3D",
        VIEW_WIDTH as usize * SCALE as usize,
        VIEW_HEIGHT as usize * SCALE as usize,
        WindowOptions {
            resize: true,
            scale_mode: ScaleMode::AspectRatioStretch,
            ..Default::default()
        },
    )?;
    window.set_target_fps(60);
    let mut audio = AudioOutput::open();
    let store = DesktopStore::open();
    let mut menu_data = MenuData::open(&store);

    let mut frame = Vec::new();
    let mut buffer = Vec::new();
    let mut input = InputState::default();
    let mut last = Instant::now();
    let mut accumulator = 0.0f32;
    while window.is_open() {
        let now = Instant::now();
        let dt = (now - last).as_secs_f32().clamp(0.0, 0.1);
        last = now;

        let pressed = window.get_keys_pressed(KeyRepeat::No);
        let held = |k: Key| window.is_key_down(k);
        let just_pressed = |k: Key| pressed.contains(&k);

        handle_keys(&mut game, just_pressed);
        if game.state() == GameState::Exited {
            break;
        }
        game.update_preview(dt);
        menu_data.update(&mut game, &store);
        if let Some(audio) = &mut audio {
            audio.apply_settings(game.audio_settings());
        }

        if game.state() == GameState::Playing {
            input.forward = f32::from(held(Key::W) || held(Key::Up))
                - f32::from(held(Key::S) || held(Key::Down));
            input.strafe = f32::from(held(Key::D)) - f32::from(held(Key::A));
            input.turn = (f32::from(held(Key::Left)) - f32::from(held(Key::Right))) * TURN_SPEED;
            input.fire = held(Key::Space);
            if just_pressed(Key::Space) {
                input.fire_pressed = true;
            }
            if just_pressed(Key::E) {
                input.interact_pressed = true;
            }
            if let Some(slot) =
                [Key::Key1, Key::Key2, Key::Key3, Key::Key4].iter().position(|k| just_pressed(*k))
            {
                input.weapon_select = Some((slot + 1) as u8);
            }

            accumulator += dt;
            let mut steps = 0;
            while accumulator >= STEP && steps < 5 && game.state() == GameState::Playing {
                game.update(STEP, &mut input);
                if let Some(audio) = &mut audio {
                    audio.play_events(&archive, &dataset, &game);
                }
                accumulator -= STEP;
                steps += 1;
            }
            if steps == 5 || game.state() != GameState::Playing {
                accumulator = 0.0;
            }
        } else {
            input = InputState::default();
            accumulator = 0.0;
        }
        if let Some(audio) = &mut audio {
            audio.sync_music(&archive, &game);
        }
        menu_data.update(&mut game, &store);

        present_frame(&mut window, &game, &menu_data, &textures, &mut frame, &mut buffer)?;
    }
    Ok(())
}

/// Render and present a frame at the selected resolution.
fn present_frame(
    window: &mut Window,
    game: &Game,
    menu_data: &MenuData,
    textures: &TextureSet,
    frame: &mut Vec<u8>,
    buffer: &mut Vec<u32>,
) -> Result<(), minifb::Error> {
    let (window_width, window_height) = window.get_size();
    let physical_width =
        window_width.min(window_height * VIEW_WIDTH as usize / VIEW_HEIGHT as usize);
    let scale = game.render_scale().percent() as usize;
    let width = (physical_width * scale / 100).max(1);
    let height = (width * VIEW_HEIGHT as usize / VIEW_WIDTH as usize).max(1);
    frame.resize(width * height * 4, 0);
    buffer.resize(width * height, 0);
    render_screen_at_resolution(textures, game, frame, width as u32, height as u32);
    if game.state() != GameState::Playing {
        draw_menu_text(frame, game, menu_data, width, height);
    }
    for (dest, &[r, g, b, _]) in buffer.iter_mut().zip(frame.as_chunks::<4>().0) {
        *dest = u32::from_be_bytes([0, r, g, b]);
    }
    window.update_with_buffer(buffer, width, height)
}

/// Render and save a first-level frame without opening a window.
fn write_smoke_frame(game: &mut Game, textures: &TextureSet, path: &str) -> std::io::Result<()> {
    game.confirm_menu();
    game.confirm_menu();
    game.move_menu(2);
    game.confirm_menu();
    game.confirm_menu();
    assert_eq!(game.state(), GameState::Playing);
    let mut frame = vec![0u8; (VIEW_WIDTH * VIEW_HEIGHT * 4) as usize];
    let mut input = InputState { forward: 1.0, ..Default::default() };
    for _ in 0..60 {
        game.update(STEP, &mut input);
    }
    render_screen_at_resolution(textures, game, &mut frame, VIEW_WIDTH, VIEW_HEIGHT);
    write_ppm(path, &frame)?;
    println!("wrote {path}");
    Ok(())
}

/// Save an RGBA frame as a binary PPM, discarding the alpha channel.
fn write_ppm(path: &str, frame: &[u8]) -> std::io::Result<()> {
    let mut out = format!("P6\n{VIEW_WIDTH} {VIEW_HEIGHT}\n255\n").into_bytes();
    for px in frame.as_chunks::<4>().0 {
        out.extend_from_slice(&px[..3]);
    }
    std::fs::write(path, out)
}

/// Dispatch newly pressed keys for the current menu or game state.
fn handle_keys(game: &mut Game, just_pressed: impl Fn(Key) -> bool) {
    if just_pressed(Key::M) {
        game.toggle_minimap();
    }
    if just_pressed(Key::O) {
        game.toggle_music();
    }
    if game.state() != GameState::MainMenu && just_pressed(Key::N) {
        game.toggle_effects();
    }
    match game.state() {
        GameState::MainMenu
        | GameState::EpisodeSelect
        | GameState::DifficultySelect
        | GameState::LevelSelect
        | GameState::LevelResults(_)
        | GameState::Paused
        | GameState::Menu(_) => {
            if just_pressed(Key::Up) {
                game.move_menu(-1);
            } else if just_pressed(Key::Down) {
                game.move_menu(1);
            } else if just_pressed(Key::Enter) || just_pressed(Key::Space) {
                game.confirm_menu();
            } else if just_pressed(Key::Escape) {
                game.cancel_menu();
            } else if game.state() == GameState::MainMenu {
                for (key, shortcut) in [
                    (Key::N, 'n'),
                    (Key::S, 's'),
                    (Key::C, 'c'),
                    (Key::L, 'l'),
                    (Key::V, 'v'),
                    (Key::H, 'h'),
                    (Key::R, 'r'),
                    (Key::W, 'w'),
                    (Key::B, 'b'),
                    (Key::Q, 'q'),
                ] {
                    if just_pressed(key) {
                        game.menu_hotkey(shortcut);
                        break;
                    }
                }
            }
        }
        GameState::Playing => {
            if just_pressed(Key::Escape) {
                game.pause();
            }
        }
        GameState::Defeated | GameState::Victory => {
            if just_pressed(Key::Enter) {
                game.restart_episode();
            } else if just_pressed(Key::Escape) {
                game.cancel_menu();
            }
        }
        GameState::Exited => {}
    }
}

/// Draw the active menu panel, with its selectable entries and help text.
fn draw_menu_text(frame: &mut [u8], game: &Game, data: &MenuData, width: usize, height: usize) {
    let preview = game.state() == GameState::Menu(MenuAction::BackToDemo);
    if !preview {
        for px in frame.as_chunks_mut::<4>().0 {
            px[0] = px[0].saturating_sub(90);
            px[1] = px[1].saturating_sub(90);
            px[2] = px[2].saturating_sub(90);
        }
    }
    let view = game.menu_view(&data.score_text());
    let top = if preview { 132 } else { 14 };
    draw_text(frame, width, height, top, view.title, [127, 245, 224, 255]);
    let mut row = top + 14;
    for line in view.body.lines() {
        draw_text(frame, width, height, row, line, [220, 234, 232, 255]);
        row += 9;
    }
    row += 6;
    for (index, label) in view.entries.iter().enumerate() {
        let color = if index == game.menu_selection() {
            [255, 209, 102, 255]
        } else {
            [220, 234, 232, 255]
        };
        draw_text(frame, width, height, row, label, color);
        row += 10;
    }
    draw_text(frame, width, height, VIEW_HEIGHT as usize - 9, view.hint, [255, 209, 102, 255]);
}

/// Draw centered text at a logical vertical position using the pixel font.
fn draw_text(frame: &mut [u8], width: usize, height: usize, y: usize, text: &str, color: [u8; 4]) {
    let scale = (height / VIEW_HEIGHT as usize).max(1);
    let mut x = width.saturating_sub(text.chars().count() * 4 * scale) / 2;
    let y = y * height / VIEW_HEIGHT as usize;
    for ch in text.chars() {
        for row in 0..5 {
            for col in 0..3 {
                if glyph(ch, row, col) {
                    let (px, py) = (x + col * scale, y + row * scale);
                    for sy in py..(py + scale).min(height) {
                        for sx in px..(px + scale).min(width) {
                            let i = (sy * width + sx) * 4;
                            frame[i..i + 4].copy_from_slice(&color);
                        }
                    }
                }
            }
        }
        x += 4 * scale;
    }
}
