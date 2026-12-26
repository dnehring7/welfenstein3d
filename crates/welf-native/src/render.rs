// SPDX-FileCopyrightText: 2026 Dirk Nehring <dnehring@gmx.net>
// SPDX-License-Identifier: AGPL-3.0-only

//! Desktop presentation at the native window resolution.

use welf_assets::DataSet;
use welf_core::{VIEW_HEIGHT, VIEW_WIDTH};
use welf_render::Scene;

use crate::desktop::Session;
use crate::ui::{Overlay, Rect, Surface};

/// Dark border around the game when the window is wider or taller than 16:9.
const BORDER: u32 = 0x07_0d_11;

/// Reusable scene and window buffers.
pub struct Renderer {
    /// Scene textures and framebuffer at the selected render resolution.
    scene: Scene,
    /// Text, artwork, and clickable menu controls.
    overlay: Overlay,
}

impl Renderer {
    /// Prepare reusable buffers and menu graphics.
    pub fn new(dataset: &DataSet) -> Result<Self, String> {
        Ok(Self { scene: Scene::new(dataset)?, overlay: Overlay::new(dataset) })
    }

    /// Find a clickable menu item at a window position.
    pub fn menu_index(&self, position: (f32, f32)) -> Option<usize> {
        self.overlay.menu_index(position)
    }

    /// Draw directly into the presentation buffer at the window's pixel resolution.
    pub fn draw(&mut self, buffer: &mut [u32], size: (usize, usize), session: &Session) {
        let viewport = fit_viewport(size);
        fill_borders(buffer, size.0, viewport);
        let (pixels, (width, height)) =
            self.scene.draw(&session.game, (viewport.width as u32, viewport.height as u32));
        copy_scene(pixels, (width as usize, height as usize), buffer, size.0, viewport);
        let mut surface = Surface { pixels: buffer, stride: size.0, viewport };
        let menu = session.menu_view();
        self.overlay.draw(&mut surface, &session.game, menu.as_ref(), session.look_notice());
    }
}

/// Paint only the bars around the game in the current presentation buffer.
fn fill_borders(buffer: &mut [u32], stride: usize, viewport: Rect) {
    let (top, body) = buffer.split_at_mut(viewport.y * stride);
    let (body, bottom) = body.split_at_mut(viewport.height * stride);
    top.fill(BORDER);
    bottom.fill(BORDER);
    let right = viewport.x + viewport.width;
    if viewport.x > 0 || right < stride {
        for row in body.chunks_exact_mut(stride) {
            row[..viewport.x].fill(BORDER);
            row[right..].fill(BORDER);
        }
    }
}

/// Fit the game to any nonempty window while retaining the shared aspect ratio.
fn fit_viewport((width, height): (usize, usize)) -> Rect {
    let view_width = width.min(height * VIEW_WIDTH as usize / VIEW_HEIGHT as usize).max(1);
    let view_height = (view_width * VIEW_HEIGHT as usize / VIEW_WIDTH as usize).max(1);
    Rect {
        x: (width - view_width) / 2,
        y: (height - view_height) / 2,
        width: view_width,
        height: view_height,
    }
}

/// Copy the scene with nearest-neighbor sampling and preserve its palette colors.
fn copy_scene(
    source: &[u8],
    (width, height): (usize, usize),
    destination: &mut [u32],
    stride: usize,
    viewport: Rect,
) {
    let rgba = source.as_chunks::<4>().0;
    for (y, output) in
        destination.chunks_exact_mut(stride).skip(viewport.y).take(viewport.height).enumerate()
    {
        let row = y * height / viewport.height * width;
        let input = &rgba[row..row + width];
        let output = &mut output[viewport.x..viewport.x + viewport.width];
        if width == viewport.width {
            for (dest, &[r, g, b, _]) in output.iter_mut().zip(input) {
                *dest = u32::from_be_bytes([0, r, g, b]);
            }
        } else {
            for (x, &[r, g, b, _]) in input.iter().enumerate() {
                let start = (x * viewport.width).div_ceil(width);
                let end = ((x + 1) * viewport.width).div_ceil(width);
                output[start..end].fill(u32::from_be_bytes([0, r, g, b]));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{path::Path, sync::Arc};

    use super::*;
    use welf_core::game::{Game, GameState, MenuAction};

    #[test]
    fn viewport_grows_with_window_and_centers_letterbox() {
        assert_eq!(fit_viewport((1280, 720)), Rect { x: 0, y: 0, width: 1280, height: 720 });
        assert_eq!(fit_viewport((2560, 1440)), Rect { x: 0, y: 0, width: 2560, height: 1440 });
        assert_eq!(fit_viewport((1280, 960)), Rect { x: 0, y: 120, width: 1280, height: 720 });
        assert_eq!(fit_viewport((1, 1)), Rect { x: 0, y: 0, width: 1, height: 1 });
    }

    #[test]
    fn reduced_resolution_preserves_colors_and_letterbox() {
        let mut output = [BORDER; 12];
        let viewport = Rect { x: 1, y: 1, width: 3, height: 1 };
        copy_scene(&[17, 34, 51, 255, 68, 85, 102, 255], (2, 1), &mut output, 4, viewport);
        assert_eq!(&output[4..8], &[BORDER, 0x11_22_33, 0x11_22_33, 0x44_55_66]);
        assert_eq!(&output[..4], &[BORDER; 4]);
    }

    #[test]
    #[ignore = "requires registered WL6 files in web/resources/"]
    fn menu_mouse_targets_follow_the_resized_viewport() {
        let data =
            Arc::new(welf_assets::read_resources(Path::new("../../web/resources")).unwrap().0);
        let mut overlay = Overlay::new(&data);
        for size in [(960, 540), (1600, 1100)] {
            let mut game = Game::new(Arc::clone(&data));
            game.menu_hotkey(MenuAction::BackToDemo.hotkey());
            let viewport = fit_viewport(size);
            let mut pixels = vec![BORDER; size.0 * size.1];
            let mut surface = Surface { pixels: &mut pixels, stride: size.0, viewport };
            let point = |x: f32, y: f32| {
                (
                    viewport.x as f32 + x * viewport.width as f32 / VIEW_WIDTH as f32,
                    viewport.y as f32 + y * viewport.height as f32 / VIEW_HEIGHT as f32,
                )
            };
            overlay.draw(&mut surface, &game, Some(&game.menu_view("")), None);
            assert_eq!(overlay.menu_index((0.0, 0.0)), None);
            game.menu_select(overlay.menu_index(point(160.0, 150.0)).unwrap());
            assert_eq!(game.state(), GameState::MainMenu);
            overlay.draw(&mut surface, &game, Some(&game.menu_view("")), None);
            game.menu_select(overlay.menu_index(point(63.0, 58.0)).unwrap());
            assert_eq!(game.state(), GameState::EpisodeSelect);
        }
    }
}
