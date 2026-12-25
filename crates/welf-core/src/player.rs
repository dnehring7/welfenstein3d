// SPDX-FileCopyrightText: 2026 Dirk Nehring <dnehring@gmx.net>
// SPDX-License-Identifier: AGPL-3.0-only

//! Player state and movement with axis-separated collision.

use crate::map::LevelGrid;
use crate::math::{Vec2, clamp};

/// Player movement speeds in tiles per second.
pub const WALK_SPEED: f32 = 3.6;
/// Strafe speed in tiles per second.
pub const STRAFE_SPEED: f32 = 2.8;
/// Turn speed in radians per second (keyboard fallback).
pub const TURN_SPEED: f32 = 3.0;
/// Collision radius around the player, in tiles.
pub const RADIUS: f32 = 0.22;

/// Player position, heading, health and inventory.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Player {
    /// Player center in world coordinates.
    pub position: Vec2,
    /// Actual speed in tiles per second after collision.
    pub(crate) movement_speed: f32,
    /// Heading in radians; 0 = +x (east).
    pub angle: f32,
    /// Remaining health points.
    pub health: f32,
    /// Maximum health points after healing.
    pub max_health: f32,
    /// Current rounds shared by the firearms.
    pub ammo: u32,
    /// Maximum rounds the player can carry.
    pub max_ammo: u32,
    /// Whether the player owns a pistol.
    pub has_pistol: bool,
    /// Whether the player owns a machine gun.
    pub has_machinegun: bool,
    /// Whether the player owns a chaingun.
    pub has_chaingun: bool,
    /// Whether the player holds a key for the current level.
    pub has_key: bool,
}

impl Player {
    /// Spawn at the given position and heading, with the starting inventory.
    #[must_use]
    pub const fn new(position: Vec2, angle: f32) -> Self {
        Self {
            position,
            movement_speed: 0.0,
            angle,
            health: 100.0,
            max_health: 100.0,
            // Original: STARTAMMO = 8, weapon = wp_pistol (WL_MAIN.C).
            ammo: 8,
            max_ammo: 120,
            has_pistol: true,
            has_machinegun: false,
            has_chaingun: false,
            has_key: false,
        }
    }

    /// Unit direction along the player's heading.
    #[must_use]
    pub fn facing(self) -> Vec2 {
        Vec2::from_angle(self.angle)
    }

    /// Unit direction to the player's right.
    #[must_use]
    pub fn right(self) -> Vec2 {
        Vec2::from_angle(self.angle + std::f32::consts::FRAC_PI_2)
    }

    /// Whether the player has run out of health.
    #[must_use]
    pub const fn is_dead(self) -> bool {
        self.health <= 0.0
    }

    /// Restore health up to the player's maximum.
    pub fn heal(&mut self, amount: f32) {
        self.health = clamp(self.health + amount, 0.0, self.max_health);
    }

    /// Subtract health and report whether the player has been defeated.
    pub fn damage(&mut self, amount: f32) -> bool {
        self.health = clamp(self.health - amount, 0.0, self.max_health);
        self.is_dead()
    }

    /// Spend one round and report whether ammunition was available.
    pub const fn consume_ammo(&mut self) -> bool {
        if self.ammo > 0 {
            self.ammo -= 1;
            true
        } else {
            false
        }
    }

    /// Move by a displacement in collision-checked increments.
    pub fn move_by(&mut self, grid: &LevelGrid, delta: Vec2) {
        let steps = (delta.x.abs().max(delta.y.abs()) / 0.08).ceil() as i32;
        if steps <= 1 {
            self.step(grid, delta);
            return;
        }
        let step = Vec2::new(delta.x / steps as f32, delta.y / steps as f32);
        for _ in 0..steps {
            self.step(grid, step);
        }
    }

    /// Try the horizontal and vertical parts of a movement separately.
    fn step(&mut self, grid: &LevelGrid, delta: Vec2) {
        let next = Vec2::new(self.position.x + delta.x, self.position.y);
        if !Self::collides(grid, next) {
            self.position.x = next.x;
        }
        let next = Vec2::new(self.position.x, self.position.y + delta.y);
        if !Self::collides(grid, next) {
            self.position.y = next.y;
        }
    }

    /// Check whether the player's footprint touches a blocking tile.
    fn collides(grid: &LevelGrid, pos: Vec2) -> bool {
        let min_x = (pos.x - RADIUS).floor() as i32;
        let max_x = (pos.x + RADIUS).floor() as i32;
        let min_y = (pos.y - RADIUS).floor() as i32;
        let max_y = (pos.y + RADIUS).floor() as i32;
        for ty in min_y..=max_y {
            for tx in min_x..=max_x {
                if grid.is_blocking(tx, ty) {
                    return true;
                }
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAP: [&str; 5] = ["#####", "#...#", "#.D.#", "#...#", "#####"];

    #[test]
    fn player_cannot_walk_through_wall_or_closed_door() {
        let grid = LevelGrid::parse(&MAP);
        let mut player = Player::new(Vec2::new(1.5, 2.5), 0.0);
        player.move_by(&grid, Vec2::new(2.0, 0.0));
        assert!(player.position.x < 3.0, "stopped by door: {}", player.position.x);
        let mut player = Player::new(Vec2::new(1.5, 1.5), 0.0);
        player.move_by(&grid, Vec2::new(1.0, 0.0));
        assert!((player.position.x - 2.5).abs() < 1e-5);
    }

    #[test]
    fn diagonal_movement_slides_along_wall() {
        // Corridor along y=1 with wall at y=0; moving NE should slide east.
        let grid = LevelGrid::parse(&MAP);
        let mut player = Player::new(Vec2::new(1.5, 1.5), 0.0);
        player.move_by(&grid, Vec2::new(0.5, -0.5));
        assert!(player.position.x > 1.5, "slid east: {}", player.position.x);
        assert!(player.position.y >= 1.2, "blocked north: {}", player.position.y);
    }

    #[test]
    fn health_and_ammo_clamp() {
        let mut p = Player::new(Vec2::new(1.5, 1.5), 0.0);
        p.health = 95.0;
        p.heal(20.0);
        assert_eq!(p.health, 100.0);
        assert!(!p.damage(30.0));
        assert_eq!(p.health, 70.0);
        assert!(p.damage(100.0));
        assert!(p.is_dead());
    }
}
