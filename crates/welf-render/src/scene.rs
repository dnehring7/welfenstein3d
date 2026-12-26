// SPDX-FileCopyrightText: 2026 Dirk Nehring <dnehring@gmx.net>
// SPDX-License-Identifier: AGPL-3.0-only

//! Reusable scene buffer and artwork for both presentation backends.

use welf_assets::{DataSet, Image, palette_rgb, pics};
use welf_core::difficulty::Difficulty;
use welf_core::game::{Game, GameState};
use welf_core::levels::NUM_EPISODES;

use crate::{Canvas, RenderScratch, TextureSet, draw_screen};

/// Decoded textures and the reusable RGBA buffer for the active view.
#[derive(Debug)]
pub struct Scene {
    /// Textures decoded at startup.
    textures: TextureSet,
    /// Scene pixels at the selected resolution.
    pixels: Vec<u8>,
    /// Reused depth and sprite buffers.
    scratch: RenderScratch,
}

impl Scene {
    /// Decode the game textures.
    ///
    /// # Errors
    ///
    /// Returns an error when a required wall or door texture is missing.
    pub fn new(dataset: &DataSet) -> Result<Self, String> {
        let textures = TextureSet::new(dataset)?;
        Ok(Self { textures, pixels: Vec::new(), scratch: RenderScratch::default() })
    }

    /// Render at the game's selected scale and return RGBA pixels and their dimensions.
    pub fn draw(&mut self, game: &Game, display: (u32, u32)) -> (&[u8], (u32, u32)) {
        let percent = u64::from(game.render_scale().percent());
        let scale = |size| ((u64::from(size) * percent / 100) as u32).max(1);
        let (width, height) = (scale(display.0), scale(display.1));
        self.pixels.resize(width as usize * height as usize * 4, 0);
        let canvas = &mut Canvas::new(&mut self.pixels, (width, height));
        draw_screen(&mut self.textures, game, canvas, &mut self.scratch);
        (&self.pixels, (width, height))
    }
}

/// Episode and difficulty images in the format used by the presentation backend.
#[derive(Debug)]
pub struct MenuArt<T> {
    /// Episode pictures followed by difficulty pictures, in menu order.
    pictures: Vec<Option<T>>,
}

impl<T> MenuArt<T> {
    /// Decode original menu pictures and convert them to the backend's format.
    pub fn new(dataset: &DataSet, mut convert: impl FnMut(Image) -> T) -> Self {
        let palette = palette_rgb();
        let pictures = (0..NUM_EPISODES)
            .map(pics::episode)
            .chain((0..Difficulty::ALL.len()).map(|i| pics::BABYMODE + i))
            .map(|chunk| dataset.pic_image(chunk, &palette).map(&mut convert))
            .collect();
        Self { pictures }
    }

    /// Artwork for the selected menu entry, when that menu uses original pictures.
    #[must_use]
    pub fn selected(&self, game: &Game) -> Option<&T> {
        let index = match game.state() {
            GameState::EpisodeSelect => game.menu_selection(),
            GameState::DifficultySelect => NUM_EPISODES + game.menu_selection(),
            _ => return None,
        };
        self.pictures.get(index).and_then(Option::as_ref)
    }
}
