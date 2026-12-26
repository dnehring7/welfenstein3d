// SPDX-FileCopyrightText: 2026 Dirk Nehring <dnehring@gmx.net>
// SPDX-License-Identifier: AGPL-3.0-only

//! Browser-independent game logic for *Wolfenstein 3D* (v1.4 registered,
//! 6 episodes × 10 levels). All game data is parsed at runtime from the
//! original `.WL6` files by [`welf_assets`].

pub mod audio;
pub mod difficulty;
pub mod enemies;
pub mod game;
pub mod input;
pub mod level;
pub mod levels;
pub mod map;
pub mod math;
pub mod pickups;
pub mod player;
pub mod raycast;
pub mod session;
pub mod storage;
pub mod weapon;

/// Logical render width before display scaling.
pub const VIEW_WIDTH: u32 = 320;
/// Logical render height before display scaling.
pub const VIEW_HEIGHT: u32 = 180;
/// Horizontal field of view in radians.
pub const FOV: f32 = 66.0_f32.to_radians();
