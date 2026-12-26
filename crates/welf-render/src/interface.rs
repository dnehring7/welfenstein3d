// SPDX-FileCopyrightText: 2026 Dirk Nehring <dnehring@gmx.net>
// SPDX-License-Identifier: AGPL-3.0-only

//! Layout of the text that each platform draws over the scene.

use welf_core::VIEW_HEIGHT;
use welf_core::game::{Game, GameState};

use crate::hud::HUD_HEIGHT;

/// Text drawing with the platform's own fonts, in logical view coordinates.
pub trait Interface {
    /// Draw centered text on a translucent strip 16 units high.
    fn banner(&mut self, y: u32, width: u32, text: &str, color: [u8; 3]);

    /// Show the interaction prompt and an optional settings notice during play.
    fn draw_notices(&mut self, game: &Game, setting: Option<&str>) {
        if game.state() != GameState::Playing {
            return;
        }
        if let Some(text) = setting {
            self.banner(8, 160, text, [220, 234, 232]);
        }
        if let Some(text) = game.notice() {
            self.banner(VIEW_HEIGHT - HUD_HEIGHT - 22, 206, text, [255, 209, 102]);
        }
    }
}
