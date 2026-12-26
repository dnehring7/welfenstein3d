// SPDX-FileCopyrightText: 2026 Dirk Nehring <dnehring@gmx.net>
// SPDX-License-Identifier: AGPL-3.0-only

//! Native desktop front end: loads the original `.WL6` files from
//! `web/resources/` in the workspace or `resources/` beside a standalone
//! executable, parses them into a [`DataSet`], and plays the game
//! through a native window. Menus support the mouse or ↑/↓ + Enter + Esc.
//! In game, use the mouse or WASD, arrows, Space, E and 1-4.

mod audio;
mod desktop;
mod mouse;
mod render;
mod storage;
mod ui;

use std::path::PathBuf;

use welf_core::session::STEP;
use welf_core::{VIEW_HEIGHT, VIEW_WIDTH};
use welf_core::{game::Game, input::InputState};
use welf_render::Scene;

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
    let (dataset, archive) = welf_assets::read_resources(&resource_dir())?;
    if let Some(pos) = args.iter().position(|a| a == "--shot") {
        let path = args.get(pos + 1).ok_or("--shot requires a path argument")?;
        let mut scene = Scene::new(&dataset)?;
        write_smoke_frame(&mut Game::new(dataset.into()), &mut scene, path)?;
        return Ok(());
    }
    let renderer = render::Renderer::new(&dataset)?;
    let session = desktop::Session::new(
        dataset,
        archive,
        storage::DesktopStore::open(),
        audio::AudioOutput::open(),
    );
    desktop::run(session, renderer, args.iter().any(|arg| arg == "--fullscreen"))
}

/// Render and save a first-level frame without opening a window.
fn write_smoke_frame(game: &mut Game, scene: &mut Scene, path: &str) -> std::io::Result<()> {
    game.confirm_menu();
    game.confirm_menu();
    game.move_menu(2);
    game.confirm_menu();
    game.confirm_menu();
    let mut input = InputState { forward: 1.0, ..Default::default() };
    for _ in 0..60 {
        game.update(STEP, &mut input);
    }
    write_ppm(path, scene.draw(game, (VIEW_WIDTH, VIEW_HEIGHT)).0)?;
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
