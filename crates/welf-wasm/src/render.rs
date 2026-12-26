// SPDX-FileCopyrightText: 2026 Dirk Nehring <dnehring@gmx.net>
// SPDX-License-Identifier: AGPL-3.0-only

//! Canvas 2D presentation at the visible canvas's device-pixel resolution.

use js_sys::{Object, Uint8ClampedArray, WebAssembly};
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{CanvasRenderingContext2d, HtmlCanvasElement, ImageData};
use welf_assets::DataSet;
use welf_core::game::Game;
use welf_core::{VIEW_HEIGHT, VIEW_WIDTH};
use welf_render::{Interface, Scene};

/// Software frame buffer presented through a browser canvas.
pub struct Renderer {
    /// Browser context used to copy the rendered frame onto the canvas.
    ctx: CanvasRenderingContext2d,
    /// Canvas whose device-pixel dimensions determine the frame size.
    canvas: HtmlCanvasElement,
    /// Scene textures and framebuffer shared with the desktop renderer.
    scene: Scene,
    /// WebAssembly memory containing the shared renderer's frame pixels.
    memory: WebAssembly::Memory,
    /// Canvas image backed by the current frame buffer in WebAssembly memory.
    image: Option<CanvasFrame>,
}

/// A canvas image and the WebAssembly allocation it views.
struct CanvasFrame {
    /// Memory buffer identity, which changes when WebAssembly memory grows.
    buffer: JsValue,
    /// Location of the frame buffer within WebAssembly memory.
    offset: u32,
    /// Dimensions expected by the canvas.
    size: (u32, u32),
    /// Image data using a view directly on the frame buffer.
    image: ImageData,
}

impl Renderer {
    /// Create a canvas renderer and load the scene textures.
    pub fn new(canvas: HtmlCanvasElement, dataset: &DataSet) -> Result<Self, String> {
        let ctx = canvas
            .get_context("2d")
            .map_err(|_| "Canvas 2d context unavailable".to_string())?
            .ok_or_else(|| "Canvas 2d context unavailable".to_string())?;
        let ctx = ctx.dyn_into().map_err(|_| "not a 2d context".to_string())?;
        Ok(Self {
            ctx,
            canvas,
            scene: Scene::new(dataset)?,
            memory: wasm_bindgen::memory().unchecked_into(),
            image: None,
        })
    }

    /// Render the current game at the canvas backing resolution.
    pub fn draw(&mut self, game: &Game, notice: Option<&str>) {
        let ratio = web_sys::window().map_or(1.0, |window| window.device_pixel_ratio());
        let display = (
            (f64::from(self.canvas.client_width()) * ratio).round() as u32,
            (f64::from(self.canvas.client_height()) * ratio).round() as u32,
        );
        let (pixels, (width, height)) = self.scene.draw(game, display);
        if self.canvas.width() != width || self.canvas.height() != height {
            self.canvas.set_width(width);
            self.canvas.set_height(height);
        }
        let buffer = self.memory.buffer();
        let offset = pixels.as_ptr() as u32;
        let size = (width, height);
        if self.image.as_ref().is_none_or(|frame| {
            frame.offset != offset || frame.size != size || !Object::is(&frame.buffer, &buffer)
        }) {
            let view = Uint8ClampedArray::new_with_byte_offset_and_length(
                &buffer,
                offset,
                pixels.len() as u32,
            );
            self.image = ImageData::new_with_js_u8_clamped_array_and_sh(&view, width, height)
                .ok()
                .map(|image| CanvasFrame { buffer, offset, size, image });
        }
        if let Some(frame) = &self.image {
            let _ = self.ctx.put_image_data(&frame.image, 0.0, 0.0);
        }
        self.draw_notices(game, notice);
    }

    /// Canvas used to present frames.
    pub const fn canvas(&self) -> &HtmlCanvasElement {
        &self.canvas
    }
}

impl Interface for Renderer {
    fn banner(&mut self, y: u32, width: u32, text: &str, [r, g, b]: [u8; 3]) {
        let (y, width, center) = (f64::from(y), f64::from(width), f64::from(VIEW_WIDTH) / 2.0);
        self.ctx.save();
        let _ = self.ctx.scale(
            f64::from(self.canvas.width()) / f64::from(VIEW_WIDTH),
            f64::from(self.canvas.height()) / f64::from(VIEW_HEIGHT),
        );
        self.ctx.set_fill_style_str("rgba(6, 12, 16, 0.72)");
        self.ctx.fill_rect(center - width / 2.0, y, width, 16.0);
        self.ctx.set_fill_style_str(&format!("rgb({r}, {g}, {b})"));
        self.ctx.set_text_align("center");
        self.ctx.set_font("9px monospace");
        let _ = self.ctx.fill_text_with_max_width(text, center, y + 11.0, width - 8.0);
        self.ctx.restore();
    }
}
