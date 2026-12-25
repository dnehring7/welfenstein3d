// SPDX-FileCopyrightText: 2026 Dirk Nehring <dnehring@gmx.net>
// SPDX-License-Identifier: AGPL-3.0-only

//! Wolfenstein 3D enemy AI: guards, officers, SS, dogs, mutants, and
//! the seven bosses. Enemies follow patrol routes until alerted, then pursue
//! the player or investigate the last sighting. Dogs bite at close range.
//!
//! Hit points come from `starthitpoints` in `WL_ACT2.C` (see
//! [`crate::difficulty`]); sprite chunks from `WL_DEF.H`.
//! Movement rates are tuned against the original 70 Hz clock and its
//! 65,536 position units per tile. The common patrol and chase cycles
//! move for 70 of 80 ticks and 36 of 42 ticks, respectively.

use std::collections::VecDeque;
use std::f32::consts::FRAC_PI_4;

use welf_assets::chunks;

use crate::difficulty::{Difficulty, START_HITPOINTS};
use crate::map::{Cell, DoorKind, LevelGrid, TextureKind};
use crate::math::{Vec2, distance};
use crate::player::Player;
use crate::raycast::line_of_sight;

/// Seconds a stationary guard telegraphs its first shot.
pub const SENTRY_TELEGRAPH_TIME: f32 = 0.9;
/// Seconds a ranged enemy waits after completing a burst.
pub const SENTRY_REARM_TIME: f32 = 1.6;
/// Base maximum firing range for ranged enemies, in tiles.
pub const PATROL_SHOOT_RANGE: f32 = 5.5;
/// Walking speed on a patrol route, in tiles per second.
pub const PATROL_SPEED: f32 = 0.48;
/// Pursuit speed for guards and mutants, in tiles per second.
pub const PATROL_CHASE_SPEED: f32 = 1.4;
/// Maximum distance at which enemies detect the player by sight.
const SIGHT_RANGE: f32 = 12.0;
/// Default lateral hit radius used for shot resolution, in tiles.
pub const ENEMY_HIT_RADIUS: f32 = 0.44;
/// Half-width of the enemy collision footprint, in tiles.
pub const ENEMY_RADIUS: f32 = 0.30;
/// Maximum distance at which idle or patrolling enemies hear gunfire.
pub const HEAR_RANGE: f32 = 9.0;
/// Dog patrol speed in tiles per second.
pub const DOG_SPEED: f32 = 1.4;
/// Dog pursuit speed in tiles per second.
pub const DOG_CHASE_SPEED: f32 = 2.75;
/// Maximum range of a dog bite, in tiles.
pub const DOG_BITE_RANGE: f32 = 0.9;
/// Boss pursuit speed without line of sight, in tiles per second.
pub const BOSS_SPEED: f32 = 1.1;
/// Boss pursuit speed with line of sight, in tiles per second.
pub const BOSS_CHASE_SPEED: f32 = 1.4;

/// Integer map coordinates for routes and tile lookups.
type Tile = (i32, i32);
/// Neighbor offsets visited by the path search.
const CARDINAL_STEPS: [Tile; 4] = [(1, 0), (0, -1), (-1, 0), (0, 1)];

/// Find the tile containing a world position.
const fn tile_at(position: Vec2) -> Tile {
    (position.x.floor() as i32, position.y.floor() as i32)
}

/// Convert tile coordinates to the tile's world-space center.
fn tile_center((x, y): Tile) -> Vec2 {
    Vec2::new(x as f32 + 0.5, y as f32 + 0.5)
}

/// Enemy class used for movement, combat and sprite selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum EnemyKind {
    /// Basic ranged guard.
    Guard,
    /// Ranged officer with extended firing range.
    Officer,
    /// SS trooper who fires four-shot bursts.
    SS,
    /// Pursuing dog with a short-range bite.
    Dog,
    /// Ranged mutant.
    Mutant,
    /// Hans boss.
    Hans,
    /// Schabbs boss.
    Schabbs,
    /// Fake Hitler boss.
    FakeHitler,
    /// Mecha Hitler boss.
    MechaHitler,
    /// Gretel boss.
    Gretel,
    /// Gift boss.
    Gift,
    /// Fat boss.
    Fat,
}

impl EnemyKind {
    /// Enemy classes supported by the simulation and renderer.
    pub const ALL: [Self; 12] = [
        Self::Guard,
        Self::Officer,
        Self::SS,
        Self::Dog,
        Self::Mutant,
        Self::Hans,
        Self::Schabbs,
        Self::FakeHitler,
        Self::MechaHitler,
        Self::Gretel,
        Self::Gift,
        Self::Fat,
    ];

    /// Walk poses available per enemy class.
    pub const WALK_FRAMES: usize = 4;

    /// Whether this enemy is treated as an episode boss.
    #[must_use]
    pub const fn is_boss(self) -> bool {
        matches!(
            self,
            Self::Hans
                | Self::Schabbs
                | Self::FakeHitler
                | Self::MechaHitler
                | Self::Gretel
                | Self::Gift
                | Self::Fat
        )
    }

    /// Index into `starthitpoints` (`enemy_t` order).
    #[must_use]
    pub const fn hitpoint_index(self) -> usize {
        match self {
            Self::Guard => 0,
            Self::Officer => 1,
            Self::SS => 2,
            Self::Dog => 3,
            Self::Hans => 4,
            Self::Schabbs => 5,
            Self::FakeHitler => 6,
            Self::MechaHitler => 7,
            Self::Mutant => 8,
            Self::Gretel => 9,
            Self::Gift => 10,
            Self::Fat => 11,
        }
    }

    /// Starting health for this enemy class at the selected difficulty.
    #[must_use]
    pub const fn max_health(self, difficulty: Difficulty) -> f32 {
        START_HITPOINTS[difficulty.index()][self.hitpoint_index()]
    }

    /// Lateral distance from the center within which a shot connects.
    #[must_use]
    pub const fn hit_radius(self) -> f32 {
        match self {
            Self::Dog => 0.36,
            Self::Hans
            | Self::Schabbs
            | Self::FakeHitler
            | Self::MechaHitler
            | Self::Gretel
            | Self::Gift
            | Self::Fat => 0.55,
            _ => ENEMY_HIT_RADIUS,
        }
    }

    /// Base damage before range, random variation and difficulty modifiers.
    #[must_use]
    pub const fn damage(self) -> f32 {
        match self {
            Self::Dog => 10.0,
            Self::Hans
            | Self::Schabbs
            | Self::FakeHitler
            | Self::MechaHitler
            | Self::Gretel
            | Self::Gift
            | Self::Fat => 12.0,
            _ => 9.0,
        }
    }

    /// Points earned for defeating this enemy.
    #[must_use]
    pub const fn score_value(self) -> u32 {
        match self {
            Self::Dog => 50,
            Self::Guard => 100,
            Self::Officer => 200,
            Self::SS => 300,
            Self::Mutant => 400,
            _ => 1_500,
        }
    }

    /// Maximum attack distance for this enemy class, in tiles.
    const fn attack_range(self) -> f32 {
        match self {
            Self::Dog => DOG_BITE_RANGE,
            Self::SS | Self::Officer => PATROL_SHOOT_RANGE + 1.5,
            kind if kind.is_boss() => PATROL_SHOOT_RANGE + 2.5,
            _ => PATROL_SHOOT_RANGE,
        }
    }

    /// Probability of hitting the player at the given range and movement speed.
    fn attack_accuracy(self, distance: f32, player_speed: f32) -> f32 {
        let movement = (player_speed / crate::player::WALK_SPEED).min(1.0);
        let falloff = if self == Self::Dog {
            (distance - 0.55).max(0.0) * 0.8
        } else {
            let aim_distance = if matches!(self, Self::SS | Self::Hans) {
                distance * (2.0 / 3.0)
            } else {
                distance
            };
            (aim_distance - 2.0).max(0.0) / self.attack_range()
        };
        (1.0 - falloff - movement * 0.3).clamp(0.15, 1.0)
    }

    /// Attacks per burst and seconds between them, based on the 70 Hz attack states.
    const fn attack_burst(self) -> (u32, f32) {
        let (attacks, ticks) = match self {
            Self::Mutant => (2, 26),
            Self::SS => (4, 30),
            Self::Hans | Self::Gretel => (6, 10),
            Self::MechaHitler | Self::Fat => (5, 10),
            Self::FakeHitler => (8, 8),
            Self::Guard | Self::Officer | Self::Dog | Self::Schabbs | Self::Gift => (1, 0),
        };
        (attacks, ticks as f32 / 70.0)
    }

    /// VSWAP chunk for the first front-facing walk frame.
    #[must_use]
    pub const fn sprite_chunk(self) -> usize {
        match self {
            Self::Guard => chunks::GUARD_W1,
            Self::Officer => chunks::OFFICER_W1,
            Self::SS => chunks::SS_W1,
            Self::Dog => chunks::DOG_W1,
            Self::Mutant => chunks::MUTANT_W1,
            Self::Hans => chunks::HANS_W1,
            Self::Schabbs => chunks::SCHABBS_W1,
            Self::FakeHitler => chunks::FAKE_HITLER_W1,
            Self::MechaHitler => chunks::MECHA_HITLER_W1,
            Self::Gretel => chunks::GRETEL_W1,
            Self::Gift => chunks::GIFT_W1,
            Self::Fat => chunks::FAT_W1,
        }
    }

    /// VSWAP chunk for a zero-based walk pose in the animation cycle.
    #[must_use]
    pub const fn walk_chunk(self, frame: usize) -> usize {
        self.sprite_chunk() + frame * self.rotations()
    }

    /// Number of stored viewing angles for each walking pose.
    #[must_use]
    pub const fn rotations(self) -> usize {
        if self.is_boss() { 1 } else { 8 }
    }

    /// Base standing pose. Dogs and bosses reuse their first walking pose.
    #[must_use]
    pub const fn stand_chunk(self) -> usize {
        match self {
            Self::Guard | Self::Officer | Self::SS | Self::Mutant => self.sprite_chunk() - 8,
            _ => self.sprite_chunk(),
        }
    }

    /// VSWAP chunk for the attack pose.
    #[must_use]
    pub const fn attack_chunk(self) -> usize {
        match self {
            Self::Guard => chunks::GUARD_FIRE,
            Self::Officer => chunks::OFFICER_FIRE,
            Self::SS => chunks::SS_FIRE,
            Self::Dog => chunks::DOG_BITE,
            Self::Mutant => chunks::MUTANT_FIRE,
            Self::Hans => chunks::HANS_FIRE,
            Self::Schabbs => chunks::SCHABBS_FIRE,
            Self::FakeHitler => chunks::FAKE_HITLER_FIRE,
            Self::MechaHitler => chunks::MECHA_HITLER_FIRE,
            Self::Gretel => chunks::GRETEL_FIRE,
            Self::Gift => chunks::GIFT_FIRE,
            Self::Fat => chunks::FAT_FIRE,
        }
    }

    /// Optional VSWAP chunk for the pose that precedes an attack.
    #[must_use]
    pub const fn aim_chunk(self) -> Option<usize> {
        match self {
            Self::FakeHitler => None,
            _ => Some(self.attack_chunk() - 1),
        }
    }

    /// VSWAP chunk for the death frame.
    #[must_use]
    pub const fn dead_chunk(self) -> usize {
        match self {
            Self::Guard => chunks::GUARD_DEAD,
            Self::Officer => chunks::OFFICER_DEAD,
            Self::SS => chunks::SS_DEAD,
            Self::Dog => chunks::DOG_DEAD,
            Self::Mutant => chunks::MUTANT_DEAD,
            Self::Hans => chunks::HANS_DEAD,
            Self::Schabbs => chunks::SCHABBS_DEAD,
            Self::FakeHitler => chunks::FAKE_HITLER_DEAD,
            Self::MechaHitler => chunks::MECHA_HITLER_DEAD,
            Self::Gretel => chunks::GRETEL_DEAD,
            Self::Gift => chunks::GIFT_DEAD,
            Self::Fat => chunks::FAT_DEAD,
        }
    }
}

/// Phase of an enemy's patrol, pursuit or attack.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum EnemyState {
    /// Following the patrol route.
    Patrol,
    /// Pursuing a visible player or investigating a noise.
    Alert,
    /// Waiting for sight or sound of the player.
    Idle,
    /// Preparing or continuing an attack burst.
    Telegraph,
    /// Waiting for the cooldown after an attack burst.
    Rearm,
    /// Briefly recovering from a nonlethal hit.
    Hit,
    /// Defeated and no longer acting.
    Dead,
}

/// One enemy's position, health and behavior state.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Enemy {
    /// Class defining this enemy's movement and combat behavior.
    pub kind: EnemyKind,
    /// Enemy center in world coordinates.
    pub position: Vec2,
    /// Initial spawn point in world coordinates.
    pub origin: Vec2,
    /// Remaining hit points.
    pub health: f32,
    /// Current phase of enemy behavior.
    pub state: EnemyState,
    /// Seconds remaining in the current timed phase.
    pub state_timer: f32,
    /// Current destination, such as a patrol tile or the last known player position.
    pub waypoint: Vec2,
    /// Whether the enemy can see the player this step.
    pub has_los: bool,
    /// Whether the enemy spawned on a patrol route.
    pub patrol: bool,
    /// Initial facing and signed tile offset followed on the patrol route.
    pub(crate) patrol_direction: Tile,
    /// Current facing in radians, once the enemy has moved or aimed.
    #[serde(default)]
    heading: Option<f32>,
    /// Index of a closed door the enemy wants opened this step.
    pub(crate) requested_door: Option<usize>,
    /// Whether an attack was attempted this step, including misses.
    pub(crate) attacked: bool,
    /// Next tile on the current pursuit route.
    next_tile: Option<Tile>,
    /// Seconds until a failed route search can be retried.
    search_retry: f32,
    /// Attacks still scheduled in the current burst.
    burst_remaining: u32,
    /// Seconds the attack sprite should remain visible.
    attack_pose_timer: f32,
    /// Cumulative movement scaled to walk animation frames.
    travel: f32,
    /// Whether the enemy moved far enough to animate this step.
    moving: bool,
    /// Deterministic random state used for attack rolls.
    roll_state: u32,
}

impl Enemy {
    /// Spawn a stationary enemy with health set by difficulty.
    #[must_use]
    pub const fn new(kind: EnemyKind, difficulty: Difficulty, position: Vec2) -> Self {
        Self::new_with_patrol(kind, difficulty, false, position)
    }

    /// Spawn an enemy that either patrols or waits at its starting point.
    #[must_use]
    pub const fn new_with_patrol(
        kind: EnemyKind,
        difficulty: Difficulty,
        patrol: bool,
        position: Vec2,
    ) -> Self {
        Self {
            kind,
            position,
            origin: position,
            health: kind.max_health(difficulty),
            state: if patrol { EnemyState::Patrol } else { EnemyState::Idle },
            state_timer: 0.0,
            waypoint: position,
            has_los: false,
            patrol,
            patrol_direction: (1, 0),
            heading: None,
            requested_door: None,
            attacked: false,
            next_tile: None,
            search_retry: 0.0,
            burst_remaining: 0,
            attack_pose_timer: 0.0,
            travel: 0.0,
            moving: false,
            roll_state: position.x.to_bits().rotate_left(11) ^ position.y.to_bits() ^ kind as u32,
        }
    }

    /// Whether the enemy has health and has yet to enter the defeated state.
    #[must_use]
    pub fn is_alive(&self) -> bool {
        self.health > 0.0 && self.state != EnemyState::Dead
    }

    /// Lateral hit radius of this enemy, in tiles.
    #[must_use]
    pub const fn hit_radius(&self) -> f32 {
        self.kind.hit_radius()
    }

    /// VSWAP chunk to render this enemy from the viewer's position.
    #[must_use]
    pub fn sprite_chunk(&self, viewer: Vec2) -> usize {
        if self.state == EnemyState::Dead {
            self.kind.dead_chunk()
        } else if self.attack_pose_timer > 0.0 {
            self.kind.attack_chunk()
        } else if self.state == EnemyState::Telegraph {
            self.kind.aim_chunk().unwrap_or_else(|| self.kind.sprite_chunk())
        } else {
            let base = if self.moving {
                self.kind.walk_chunk(self.travel as usize % EnemyKind::WALK_FRAMES)
            } else {
                self.kind.stand_chunk()
            };
            base + self.sprite_rotation(viewer)
        }
    }

    /// Select the stored viewing angle relative to the enemy's heading.
    fn sprite_rotation(&self, viewer: Vec2) -> usize {
        if self.kind.rotations() == 1 {
            return 0;
        }
        let heading = self.heading.unwrap_or_else(|| {
            let (dx, dy) = self.patrol_direction;
            (dy as f32).atan2(dx as f32)
        });
        let view = viewer - self.position;
        let relative = heading - view.y.atan2(view.x);
        ((relative / FRAC_PI_4 + 0.5).floor() as i32).rem_euclid(8) as usize
    }

    /// Whether this enemy is waiting or patrolling before it notices the player.
    pub(crate) const fn is_unaware(&self) -> bool {
        matches!(self.state, EnemyState::Idle | EnemyState::Patrol)
    }

    /// Alert to a nearby shot and report whether it started pursuit.
    pub fn hear_shot(&mut self, from: Vec2) -> bool {
        if self.is_alive()
            && self.is_unaware()
            && distance(self.position.x, self.position.y, from.x, from.y) <= HEAR_RANGE
        {
            self.state = EnemyState::Alert;
            self.waypoint = from;
            true
        } else {
            false
        }
    }

    /// Draw a random value for a defeated enemy's sound effect.
    pub(crate) fn death_voice_roll(&mut self) -> u16 {
        (self.roll() * 65_536.0) as u16
    }

    /// Apply damage and report whether it defeated a previously living enemy.
    pub fn take_damage(&mut self, amount: f32) -> bool {
        if !self.is_alive() {
            return false;
        }
        self.health = (self.health - amount).max(0.0);
        if self.health <= 0.0 {
            self.state = EnemyState::Dead;
            self.state_timer = 1.2;
            return true;
        }
        self.state = EnemyState::Hit;
        self.state_timer = 0.18;
        self.attack_pose_timer = 0.0;
        false
    }

    /// Advance behavior by the elapsed seconds and append landed attack damage.
    pub fn update(
        &mut self,
        dt: f32,
        grid: &LevelGrid,
        player: &Player,
        damage_out: &mut Vec<f32>,
    ) {
        self.requested_door = None;
        self.attacked = false;
        self.moving = false;
        self.state_timer = (self.state_timer - dt).max(0.0);
        self.attack_pose_timer = (self.attack_pose_timer - dt).max(0.0);
        if !self.is_alive() {
            return;
        }

        let dist = self.position.distance_to(player.position);
        self.has_los = dist <= SIGHT_RANGE && line_of_sight(grid, self.position, player.position);
        if self.is_unaware() {
            if !self.has_los {
                if self.state == EnemyState::Patrol {
                    self.follow_patrol(grid, dt);
                }
                return;
            }
            self.state = EnemyState::Alert;
        }
        if self.has_los {
            if tile_at(self.waypoint) != tile_at(player.position) {
                self.next_tile = None;
                self.search_retry = 0.0;
            }
            self.waypoint = player.position;
        }

        let can_attack = self.has_los && dist <= self.kind.attack_range();
        let (burst_size, burst_interval) = self.kind.attack_burst();
        match self.state {
            EnemyState::Hit | EnemyState::Rearm if self.state_timer > 0.0 => return,
            EnemyState::Telegraph if can_attack => {
                if self.state_timer <= 0.0 {
                    self.attacked = true;
                    if self.roll() < self.kind.attack_accuracy(dist, player.movement_speed) {
                        let falloff = if self.kind == EnemyKind::Dog {
                            1.0
                        } else {
                            (1.3 - dist * 0.10).clamp(0.45, 1.2)
                        };
                        let variation = 0.75 + self.roll() * 0.5;
                        damage_out.push((self.kind.damage() * falloff * variation).round());
                    }
                    self.attack_pose_timer = 0.18;
                    self.burst_remaining = self.burst_remaining.saturating_sub(1);
                    if self.burst_remaining > 0 {
                        self.state_timer = burst_interval;
                    } else {
                        self.state = EnemyState::Rearm;
                        self.state_timer =
                            if self.kind == EnemyKind::Dog { 0.6 } else { SENTRY_REARM_TIME };
                    }
                }
                return;
            }
            _ => self.state = EnemyState::Alert,
        }

        if can_attack {
            let aim = player.position - self.position;
            self.heading = Some(aim.y.atan2(aim.x));
            self.next_tile = None;
            self.state = EnemyState::Telegraph;
            self.state_timer = if self.patrol || self.kind.is_boss() || self.kind == EnemyKind::Dog
            {
                0.25
            } else {
                SENTRY_TELEGRAPH_TIME
            };
            self.burst_remaining = burst_size;
        } else {
            let speed = match self.kind {
                EnemyKind::Dog => DOG_CHASE_SPEED,
                EnemyKind::Officer => 2.3,
                EnemyKind::SS => 1.9,
                kind if kind.is_boss() && self.has_los => BOSS_CHASE_SPEED,
                kind if kind.is_boss() => BOSS_SPEED,
                _ => PATROL_CHASE_SPEED,
            };
            self.pursue(grid, speed, dt);
        }
    }

    /// Draw the next deterministic attack roll in the range from zero to one, exclusive of one.
    fn roll(&mut self) -> f32 {
        self.roll_state = self.roll_state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.roll_state >> 8) as f32 / 16_777_216.0
    }

    /// Follow the current patrol heading and turn at route markers.
    fn follow_patrol(&mut self, grid: &LevelGrid, dt: f32) {
        if self.position.distance_to(self.waypoint) < 1e-4 {
            let (x, y) = tile_at(self.position);
            let (dx, dy) = grid.patrol_turn(x, y).unwrap_or(self.patrol_direction);
            let next = (x + dx, y + dy);
            // Diagonal arrows need room on both sides of the corner.
            if !self.can_enter(grid, next)
                || (dx != 0
                    && dy != 0
                    && (grid.is_blocking(x + dx, y) || grid.is_blocking(x, y + dy)))
            {
                self.patrol_direction = (-dx, -dy);
                return;
            }
            self.patrol_direction = (dx, dy);
            self.waypoint = tile_center(next);
        }
        if self.can_enter(grid, tile_at(self.waypoint)) {
            self.advance_to(
                grid,
                self.waypoint,
                if self.kind == EnemyKind::Dog { DOG_SPEED } else { PATROL_SPEED },
                dt,
            );
        }
    }

    /// Follow the route to the last known destination, replanning at tile boundaries.
    fn pursue(&mut self, grid: &LevelGrid, speed: f32, dt: f32) {
        let start = tile_at(self.position);
        let goal = tile_at(self.waypoint);
        if self.next_tile.is_none() && start == goal {
            self.move_toward(grid, self.waypoint, speed, dt);
            return;
        }
        if self.next_tile.is_some_and(|tile| !self.can_enter(grid, tile)) {
            self.next_tile = None;
        }
        self.search_retry = (self.search_retry - dt).max(0.0);
        if self.next_tile.is_none() && self.search_retry <= 0.0 {
            self.next_tile = self.route_step(grid, start, goal);
            if self.next_tile.is_none() {
                self.search_retry = 0.25;
            }
        }
        if let Some(tile) = self.next_tile {
            let target = tile_center(tile);
            self.advance_to(grid, target, speed, dt);
            if self.position.distance_to(target) < 1e-4 {
                self.next_tile = None;
            }
        }
    }

    /// Find a single step around walls. Replan at the next tile so enemies
    /// react to changes in the target position and door state.
    fn route_step(&self, grid: &LevelGrid, start: Tile, goal: Tile) -> Option<Tile> {
        let index = |(x, y): Tile| y as usize * grid.width as usize + x as usize;
        grid.cell_at(start.0, start.1)?;
        let mut visited = vec![false; grid.width as usize * grid.height as usize];
        let mut pending = VecDeque::from([(start, start)]);
        visited[index(start)] = true;
        while let Some((tile, first)) = pending.pop_front() {
            if tile == goal {
                return Some(first);
            }
            for (dx, dy) in CARDINAL_STEPS {
                let next = (tile.0 + dx, tile.1 + dy);
                if self.can_enter(grid, next) && !visited[index(next)] {
                    visited[index(next)] = true;
                    pending.push_back((next, if tile == start { next } else { first }));
                }
            }
        }
        None
    }

    /// Check whether a tile can be traversed or opened by this enemy.
    fn can_enter(&self, grid: &LevelGrid, (x, y): Tile) -> bool {
        match grid.cell_at(x, y) {
            Some(Cell::Empty | Cell::Switch(_)) => true,
            Some(Cell::Door(_, idx)) => {
                let door = &grid.doors[idx];
                !door.blocks()
                    || (self.kind != EnemyKind::Dog
                        && door.kind == DoorKind::Plain
                        && door.texture == TextureKind::Door)
            }
            _ => false,
        }
    }

    /// Approach the next waypoint or queue a door request when the panel blocks it.
    fn advance_to(&mut self, grid: &LevelGrid, target: Vec2, speed: f32, dt: f32) {
        let (x, y) = tile_at(target);
        if let Some(idx) = grid.door_index_at(x, y) {
            let door = &grid.doors[idx];
            if door.blocks() && self.position.distance_to(target) <= 1.0 {
                self.requested_door = Some(idx);
                return;
            }
        }
        self.move_toward(grid, target, speed, dt);
    }

    /// Move toward a destination using separate collision checks for each axis.
    fn move_toward(&mut self, grid: &LevelGrid, target: Vec2, speed: f32, dt: f32) {
        let initial = self.position;
        let delta = target - initial;
        let distance = delta.length();
        if distance < 1e-4 {
            return;
        }
        let step = delta * (speed * dt / distance).min(1.0);
        let next_x = Vec2::new(initial.x + step.x, initial.y);
        if !Self::collides(grid, next_x) {
            self.position.x = next_x.x;
        }
        let next_y = Vec2::new(self.position.x, initial.y + step.y);
        if !Self::collides(grid, next_y) {
            self.position.y = next_y.y;
        }
        let displacement = self.position - initial;
        let moved = displacement.length();
        self.moving = moved > 1e-4;
        if self.moving {
            self.heading = Some(displacement.y.atan2(displacement.x));
        }
        self.travel += moved * EnemyKind::WALK_FRAMES as f32;
    }

    /// Check whether the enemy footprint overlaps a blocking tile.
    fn collides(grid: &LevelGrid, pos: Vec2) -> bool {
        for ty in (pos.y - ENEMY_RADIUS).floor() as i32..=(pos.y + ENEMY_RADIUS).floor() as i32 {
            for tx in (pos.x - ENEMY_RADIUS).floor() as i32..=(pos.x + ENEMY_RADIUS).floor() as i32
            {
                if grid.is_blocking(tx, ty) {
                    return true;
                }
            }
        }
        false
    }
}

/// Check whether the enemy lies within one tile of the door center.
#[must_use]
pub fn enemy_near_door(enemy: &Enemy, door: &crate::map::Door) -> bool {
    let cx = door.x as f32 + 0.5;
    let cy = door.y as f32 + 0.5;
    distance(enemy.position.x, enemy.position.y, cx, cy) < 1.0
}

/// Check whether a ray reaches the target within the shot's hit tolerance.
#[must_use]
pub fn enemy_can_shoot(grid: &LevelGrid, from: Vec2, target: Vec2) -> bool {
    let dir = target - from;
    let len = dir.length();
    if len < 1e-6 {
        return false;
    }
    crate::raycast::wall_distance(grid, from, dir.normalized()) > len - 0.3
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difficulty::Difficulty;

    const MAP: [&str; 5] = ["#####", "#...#", "#...#", "#...#", "#####"];

    #[test]
    fn difficulty_hitpoints() {
        assert_eq!(EnemyKind::Guard.max_health(Difficulty::Baby), 25.0);
        assert_eq!(EnemyKind::Hans.max_health(Difficulty::Hard), 1200.0);
        assert_eq!(EnemyKind::Schabbs.max_health(Difficulty::Medium), 1550.0);
        assert_eq!(EnemyKind::Dog.max_health(Difficulty::Hard), 1.0);
    }

    #[test]
    fn sentry_telegraphs_then_fires_only_with_los() {
        let grid = LevelGrid::parse(&MAP);
        let mut sentry = Enemy::new(EnemyKind::Guard, Difficulty::Easy, Vec2::new(1.5, 2.5));
        let player = Player::new(Vec2::new(3.5, 2.5), 0.0);
        let mut damage = Vec::new();
        sentry.update(0.1, &grid, &player, &mut damage);
        assert_eq!(sentry.state, EnemyState::Telegraph);
        assert!(damage.is_empty(), "no shot before the telegraph ends");
        sentry.update(SENTRY_TELEGRAPH_TIME + 0.01, &grid, &player, &mut damage);
        assert_eq!(damage.len(), 1);
        assert_eq!(sentry.state, EnemyState::Rearm);
    }

    #[test]
    fn sentry_does_not_fire_through_wall() {
        let map = ["#####", "#.#.#", "#####"];
        let grid = LevelGrid::parse(&map);
        let mut sentry = Enemy::new(EnemyKind::Guard, Difficulty::Easy, Vec2::new(1.5, 1.5));
        let player = Player::new(Vec2::new(3.5, 1.5), 0.0);
        let mut damage = Vec::new();
        sentry.update(0.1, &grid, &player, &mut damage);
        assert_eq!(sentry.state, EnemyState::Idle, "no LOS, no telegraph");
        sentry.update(SENTRY_TELEGRAPH_TIME + 0.01, &grid, &player, &mut damage);
        assert_eq!(damage, [] as [f32; 0]);
    }

    #[test]
    fn patrol_alerts_and_shoots_at_close_range() {
        let grid = LevelGrid::parse(&MAP);
        let mut guard =
            Enemy::new_with_patrol(EnemyKind::Guard, Difficulty::Easy, true, Vec2::new(1.5, 1.5));
        let player = Player::new(Vec2::new(3.5, 1.5), 0.0);
        let mut damage = Vec::new();
        guard.update(0.2, &grid, &player, &mut damage);
        assert_eq!(guard.state, EnemyState::Telegraph);
        assert_eq!(Some(guard.sprite_chunk(player.position)), EnemyKind::Guard.aim_chunk());
        assert_eq!(damage, [] as [f32; 0]);
        guard.update(0.26, &grid, &player, &mut damage);
        assert_eq!(damage.len(), 1);
        assert_eq!(guard.sprite_chunk(player.position), EnemyKind::Guard.attack_chunk());
    }

    #[test]
    fn patrol_hears_shot() {
        let mut guard =
            Enemy::new_with_patrol(EnemyKind::Guard, Difficulty::Easy, true, Vec2::new(1.5, 1.5));
        guard.hear_shot(Vec2::new(3.5, 1.5));
        assert_eq!(guard.state, EnemyState::Alert);
        let mut far =
            Enemy::new_with_patrol(EnemyKind::Guard, Difficulty::Easy, true, Vec2::new(1.5, 1.5));
        far.hear_shot(Vec2::new(12.5, 1.5));
        assert_eq!(far.state, EnemyState::Patrol, "too far to hear");
    }

    #[test]
    fn patrol_chases_when_beyond_shoot_range() {
        let grid = LevelGrid::parse(&["#############", "#...........#", "#############"]);
        let origin = Vec2::new(1.5, 1.5);
        let player = Player::new(Vec2::new(11.5, 1.5), 0.0);
        for (kind, travel) in [
            (EnemyKind::Guard, 0.28),
            (EnemyKind::Officer, 0.46),
            (EnemyKind::SS, 0.38),
            (EnemyKind::Dog, 0.55),
            (EnemyKind::Hans, 0.28),
        ] {
            let mut enemy = Enemy::new_with_patrol(kind, Difficulty::Easy, true, origin);
            let mut damage = Vec::new();
            enemy.update(0.2, &grid, &player, &mut damage);
            assert_eq!(enemy.state, EnemyState::Alert);
            assert!((enemy.position.x - origin.x - travel).abs() < 1e-4, "{kind:?}");
            assert!(damage.is_empty(), "no shot while beyond shoot range");
        }
    }

    #[test]
    fn pursuit_turns_with_actual_movement_for_every_enemy() {
        let grid = LevelGrid::parse(&[
            "########################",
            "#......................#",
            "########################",
        ]);
        let origin = Vec2::new(11.5, 1.5);
        let east = Player::new(Vec2::new(21.5, 1.5), 0.0);
        let west = Player::new(Vec2::new(1.5, 1.5), 0.0);
        for kind in EnemyKind::ALL {
            let mut enemy = Enemy::new(kind, Difficulty::Medium, origin);
            let mut damage = Vec::new();
            enemy.update(0.1, &grid, &east, &mut damage);
            assert!(enemy.position.x > origin.x, "{kind:?}");
            let previous = enemy.position;
            enemy.update(0.1, &grid, &west, &mut damage);
            assert!(enemy.position.x < previous.x, "{kind:?} must abandon the eastbound route");
            let heading = Vec2::from_angle(enemy.heading.unwrap());
            assert!(heading.dot((enemy.position - previous).normalized()) > 0.99);
            let front = kind.walk_chunk(enemy.travel as usize % EnemyKind::WALK_FRAMES);
            assert_eq!(enemy.sprite_chunk(west.position), front);
            assert_eq!(enemy.sprite_chunk(east.position), front + 4 % kind.rotations());
        }
    }

    #[test]
    fn each_enemy_fights_at_every_difficulty() {
        let grid = LevelGrid::parse(&MAP);
        let player = Player::new(Vec2::new(2.25, 2.5), 0.0);
        for (kind, burst) in [
            (EnemyKind::Guard, 1),
            (EnemyKind::Officer, 1),
            (EnemyKind::SS, 4),
            (EnemyKind::Dog, 1),
            (EnemyKind::Mutant, 2),
            (EnemyKind::Hans, 6),
            (EnemyKind::Schabbs, 1),
            (EnemyKind::FakeHitler, 8),
            (EnemyKind::MechaHitler, 5),
            (EnemyKind::Gretel, 6),
            (EnemyKind::Gift, 1),
            (EnemyKind::Fat, 5),
        ] {
            for difficulty in Difficulty::ALL {
                let mut enemy = Enemy::new(kind, difficulty, Vec2::new(1.5, 2.5));
                let mut damage = Vec::new();
                assert_eq!(enemy.health, kind.max_health(difficulty));
                enemy.update(1.0 / 60.0, &grid, &player, &mut damage);
                assert_eq!(enemy.state, EnemyState::Telegraph);
                let mut attacks = 0;
                for _ in 0..240 {
                    enemy.update(1.0 / 60.0, &grid, &player, &mut damage);
                    attacks += u32::from(enemy.attacked);
                    if enemy.state == EnemyState::Rearm {
                        break;
                    }
                }
                assert_eq!(enemy.state, EnemyState::Rearm, "{kind:?}, {difficulty:?}");
                assert_eq!(attacks, burst, "{kind:?}, {difficulty:?}");
            }
        }
    }

    #[test]
    fn old_enemy_save_uses_spawn_heading_until_it_moves() {
        let origin = Vec2::new(1.5, 1.5);
        let mut enemy = Enemy::new(EnemyKind::Guard, Difficulty::Easy, origin);
        enemy.patrol_direction = (0, -1);
        let mut save = serde_json::to_value(enemy).unwrap();
        save.as_object_mut().unwrap().remove("heading");
        let restored: Enemy = serde_json::from_value(save).unwrap();
        let north = origin + Vec2::new(0.0, -1.0);
        assert_eq!(restored.sprite_chunk(north), EnemyKind::Guard.stand_chunk());
    }

    #[test]
    fn patrol_follows_a_map_arrow_at_the_tile_center() {
        let mut grid = LevelGrid::parse(&["######", "#..#.#", "#..#.#", "#..#.#", "######"]);
        let mut objects = [0; 30];
        objects[8] = 96; // south at (2, 1)
        grid.load_object_markers(&objects);
        let mut guard =
            Enemy::new_with_patrol(EnemyKind::Guard, Difficulty::Easy, true, Vec2::new(1.5, 1.5));
        let player = Player::new(Vec2::new(4.5, 1.5), 0.0);
        let mut damage = Vec::new();
        for _ in 0..60 {
            guard.update(1.0 / 60.0, &grid, &player, &mut damage);
        }
        assert!((guard.position.x - 1.98).abs() < 1e-4);
        for _ in 0..140 {
            guard.update(1.0 / 60.0, &grid, &player, &mut damage);
        }
        assert_eq!(guard.state, EnemyState::Patrol);
        assert!((guard.position.x - 2.5).abs() < 1e-4);
        assert!(guard.position.y > 2.0);
        assert_eq!(damage, [] as [f32; 0]);
    }

    #[test]
    fn damage_defeats_guard() {
        let mut guard = Enemy::new(EnemyKind::Guard, Difficulty::Easy, Vec2::new(2.5, 2.5));
        assert!(!guard.take_damage(10.0));
        assert_eq!(guard.state, EnemyState::Hit);
        assert!(guard.take_damage(100.0));
        assert_eq!(guard.state, EnemyState::Dead);
        assert!(!guard.is_alive());
    }

    #[test]
    fn dog_bites_at_close_range() {
        let grid = LevelGrid::parse(&MAP);
        let mut dog = Enemy::new(EnemyKind::Dog, Difficulty::Easy, Vec2::new(1.5, 2.5));
        let player = Player::new(Vec2::new(2.0, 2.5), 0.0);
        let mut damage = Vec::new();
        dog.update(0.1, &grid, &player, &mut damage);
        assert_eq!(dog.state, EnemyState::Telegraph);
        dog.update(0.26, &grid, &player, &mut damage);
        assert_eq!(damage.len(), 1);
        assert!((8.0..=13.0).contains(&damage[0]));
    }
}
