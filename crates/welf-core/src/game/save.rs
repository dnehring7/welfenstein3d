// SPDX-FileCopyrightText: 2026 Dirk Nehring <dnehring@gmx.net>
// SPDX-License-Identifier: AGPL-3.0-only

//! Versioned snapshots of the mutable simulation state.

use serde::{Deserialize, Serialize};

use super::{Game, GameState};
use crate::difficulty::Difficulty;
use crate::level::Level;
use crate::levels::LEVELS_PER_EPISODE;
use crate::math::Vec2;
use crate::weapon::Weapon;

/// Save layout version understood by this build.
const SAVE_VERSION: u32 = 1;
/// Bound the amount of data accepted from the single local save slot.
const MAX_SAVE_BYTES: usize = 1_000_000;

/// Persistent part of a run. Menus and audio state are independent.
#[derive(Serialize, Deserialize)]
struct Snapshot {
    /// Schema version.
    version: u32,
    /// Current level state, including doors, enemies and pickups.
    level: Level,
    /// Index into the installed resource set.
    level_index: usize,
    /// Difficulty of the saved run.
    difficulty: Difficulty,
    /// Weapon in use, including its cooldown.
    weapon: Weapon,
    /// Points earned so far.
    score: u32,
    /// Minimap preference in this run.
    minimap_visible: bool,
    /// Time spent on the current level.
    elapsed: f32,
}

impl Game {
    /// Encode a live game for the local save slot.
    ///
    /// # Errors
    ///
    /// Returns an error when there is no live run or its data cannot be encoded.
    pub fn save_game(&self) -> Result<String, &'static str> {
        if !self.run_active {
            return Err("Start a game before saving.");
        }
        let mut level = self.level.clone();
        if let Some(angle) = self.preview_angle {
            level.player.angle = angle;
        }
        serde_json::to_string(&Snapshot {
            version: SAVE_VERSION,
            level,
            level_index: self.level_index,
            difficulty: self.difficulty,
            weapon: self.weapon,
            score: self.score,
            minimap_visible: self.minimap_visible,
            elapsed: self.elapsed,
        })
        .map_err(|_| "Could not encode the current game.")
    }

    /// Restore a complete live game from the local slot.
    ///
    /// # Errors
    ///
    /// Returns an error for an incomplete, unsupported or invalid snapshot.
    /// A rejected snapshot leaves the current run intact.
    pub fn load_game(&mut self, data: &str) -> Result<(), &'static str> {
        if data.len() > MAX_SAVE_BYTES {
            return Err("The save is too large.");
        }
        let save: Snapshot = serde_json::from_str(data).map_err(|_| "The save is damaged.")?;
        if save.version != SAVE_VERSION {
            return Err("This save needs a different game version.");
        }
        let in_level =
            |position: Vec2| (0.0..64.0).contains(&position.x) && (0.0..64.0).contains(&position.y);
        let player = save.level.player;
        if save.level_index >= self.dataset.num_levels()
            || !save.level.grid.valid_snapshot()
            || !in_level(player.position)
            || player.is_dead()
            || player.health > player.max_health
            || player.max_health > 100.0
            || player.ammo > player.max_ammo
            || player.max_ammo > 120
            || save.elapsed < 0.0
            || save.level.enemies.iter().any(|enemy| !in_level(enemy.position))
            || save.level.pickups.iter().any(|pickup| !in_level(pickup.position))
        {
            return Err("The save contains invalid level data.");
        }
        self.level = save.level;
        self.level_index = save.level_index;
        self.episode = save.level_index / LEVELS_PER_EPISODE;
        self.difficulty = save.difficulty;
        self.weapon = save.weapon;
        self.score = save.score;
        self.minimap_visible = save.minimap_visible;
        self.elapsed = save.elapsed;
        self.damage_flash_remaining = 0.0;
        self.run_active = true;
        self.state = GameState::Playing;
        self.menu_selection = 0;
        self.preview_angle = None;
        self.events.clear();
        self.prompt = self.compute_prompt();
        self.show_message("Game loaded");
        Ok(())
    }
}
