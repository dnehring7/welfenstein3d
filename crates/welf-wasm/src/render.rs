// SPDX-FileCopyrightText: 2026 Dirk Nehring <dnehring@gmx.net>
// SPDX-License-Identifier: AGPL-3.0-only

//! Canvas 2D presentation at the visible canvas's device-pixel resolution.

use wasm_bindgen::JsCast;
use web_sys::{CanvasRenderingContext2d, HtmlCanvasElement, ImageData};
use welf_assets::DataSet;
use welf_core::game::Game;
use welf_render::{TextureSet, render_screen_at_resolution};

/// Software frame buffer presented through a browser canvas.
pub struct Renderer {
    /// Browser context used to copy the rendered frame onto the canvas.
    ctx: CanvasRenderingContext2d,
    /// Canvas whose device-pixel dimensions determine the frame size.
    canvas: HtmlCanvasElement,
    /// Reusable row-major RGBA frame buffer.
    frame: Vec<u8>,
    /// Decoded textures and sprites shared by rendered frames.
    textures: TextureSet,
}

impl Renderer {
    /// Create a canvas renderer and load the scene textures.
    pub fn new(canvas: HtmlCanvasElement, dataset: &DataSet) -> Result<Self, String> {
        let ctx = canvas
            .get_context("2d")
            .map_err(|_| "Canvas 2d context unavailable".to_string())?
            .ok_or_else(|| "Canvas 2d context unavailable".to_string())?;
        let ctx = ctx.dyn_into().map_err(|_| "not a 2d context".to_string())?;
        Ok(Self { ctx, canvas, frame: Vec::new(), textures: TextureSet::new(dataset)? })
    }

    /// Render the current game at the canvas backing resolution.
    pub fn draw(&mut self, game: &Game) {
        let (width, height) = (self.canvas.width(), self.canvas.height());
        self.frame.resize(width as usize * height as usize * 4, 0);
        render_screen_at_resolution(&self.textures, game, &mut self.frame, width, height);
        if let Ok(image) = ImageData::new_with_u8_clamped_array_and_sh(
            wasm_bindgen::Clamped(&self.frame[..]),
            width,
            height,
        ) {
            let _ = self.ctx.put_image_data(&image, 0.0, 0.0);
        }
    }

    /// Match the backing store to the laid-out canvas at the current pixel ratio.
    pub fn fit_canvas(&self, render_percent: u32) {
        let Some(window) = web_sys::window() else {
            return;
        };
        let ratio = window.device_pixel_ratio() * f64::from(render_percent) / 100.0;
        let width = ((f64::from(self.canvas.client_width()) * ratio).round() as u32).max(1);
        let height = ((f64::from(self.canvas.client_height()) * ratio).round() as u32).max(1);
        if self.canvas.width() != width || self.canvas.height() != height {
            self.canvas.set_width(width);
            self.canvas.set_height(height);
        }
    }

    /// Canvas used to present frames.
    pub const fn canvas(&self) -> &HtmlCanvasElement {
        &self.canvas
    }
}
