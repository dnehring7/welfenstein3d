// SPDX-FileCopyrightText: 2026 Dirk Nehring <dnehring@gmx.net>
// SPDX-License-Identifier: AGPL-3.0-only

//! Loaded level state.

use crate::enemies::Enemy;
use crate::map::LevelGrid;
use crate::pickups::Pickup;
use crate::player::Player;

/// Runtime map, player and entities for a loaded level.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Level {
    /// Tile grid containing walls, doors and switches.
    pub grid: LevelGrid,
    /// Player state within the level.
    pub player: Player,
    /// Enemies spawned for the chosen difficulty.
    pub enemies: Vec<Enemy>,
    /// Collectible objects placed in the level.
    pub pickups: Vec<Pickup>,
}
