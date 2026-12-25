// SPDX-FileCopyrightText: 2026 Dirk Nehring <dnehring@gmx.net>
// SPDX-License-Identifier: AGPL-3.0-only

//! Four Wolfenstein 3D weapons: knife, pistol, machine gun, chaingun.
//! Knife is melee (no ammo, short range); the others are hitscan with
//! different cooldowns and damage. Frame chunks come from `WL_DEF.H`.

use welf_assets::chunks;

use crate::enemies::Enemy;
use crate::math::Vec2;
use crate::raycast::wall_distance;

/// Weapons available to the player.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum WeaponType {
    /// Short-range melee weapon that uses no ammunition.
    Knife,
    /// Starting firearm.
    Pistol,
    /// Automatic firearm obtained from a pickup.
    MachineGun,
    /// Rapid-fire heavy weapon obtained from a pickup.
    Chaingun,
}

impl WeaponType {
    /// VSWAP chunk of the ready frame.
    #[must_use]
    pub const fn ready_chunk(self) -> usize {
        match self {
            Self::Knife => chunks::KNIFE_READY,
            Self::Pistol => chunks::PISTOL_READY,
            Self::MachineGun => chunks::MACHINEGUN_READY,
            Self::Chaingun => chunks::CHAIN_READY,
        }
    }

    /// VSWAP chunk of the attack (muzzle-flash) frame.
    #[must_use]
    pub const fn attack_chunk(self) -> usize {
        match self {
            Self::Knife => chunks::KNIFE_ATTACK,
            Self::Pistol => chunks::PISTOL_ATTACK,
            Self::MachineGun => chunks::MACHINEGUN_ATTACK,
            Self::Chaingun => chunks::CHAIN_ATTACK,
        }
    }

    /// Minimum time in seconds between uses of this weapon.
    #[must_use]
    pub const fn cooldown(self) -> f32 {
        match self {
            Self::Knife | Self::Pistol => 0.6,
            Self::MachineGun => 0.4,
            Self::Chaingun => 0.15,
        }
    }

    /// Hit-point damage dealt by a successful attack.
    #[must_use]
    pub const fn damage(self) -> f32 {
        match self {
            Self::Knife => 12.0,
            _ => 10.0,
        }
    }

    /// Whether using the weapon costs one round.
    #[must_use]
    pub const fn uses_ammo(self) -> bool {
        !matches!(self, Self::Knife)
    }

    /// Whether the weapon is available in the player's inventory.
    #[must_use]
    pub const fn is_owned(self, player: &crate::player::Player) -> bool {
        match self {
            Self::Knife => true,
            Self::Pistol => player.has_pistol,
            Self::MachineGun => player.has_machinegun,
            Self::Chaingun => player.has_chaingun,
        }
    }
}

/// Duration of the opening attack pose and muzzle flash, in seconds.
pub const MUZZLE_FLASH_TIME: f32 = 0.07;
/// Maximum knife attack distance in tiles.
pub const KNIFE_RANGE: f32 = 1.2;
/// Upper bound on an attack animation's duration in seconds.
const MAX_ATTACK_ANIMATION: f32 = 0.24;

/// Selected weapon and timers for attacks and frame selection.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Weapon {
    /// Weapon currently equipped.
    pub current: WeaponType,
    /// Preferred weapon, restored when ammunition becomes available.
    pub(crate) chosen: WeaponType,
    /// Seconds until another attack may begin.
    pub cooldown: f32,
    /// Seconds remaining in the current attack animation.
    attack_timer: f32,
    /// Whether an attack began during the latest weapon update.
    pub fired_this_tick: bool,
}

impl Default for Weapon {
    fn default() -> Self {
        Self {
            // Original: gamestate.weapon = wp_pistol at start (WL_MAIN.C).
            current: WeaponType::Pistol,
            chosen: WeaponType::Pistol,
            cooldown: 0.0,
            attack_timer: 0.0,
            fired_this_tick: false,
        }
    }
}

impl Weapon {
    /// Advance cooldown and animation timers and clear the previous attack flag.
    pub fn update(&mut self, dt: f32) {
        self.cooldown = (self.cooldown - dt).max(0.0);
        self.attack_timer = (self.attack_timer - dt).max(0.0);
        self.fired_this_tick = false;
    }

    /// Whether the cooldown has expired.
    #[must_use]
    pub const fn is_ready(self) -> bool {
        self.cooldown <= 0.0
    }

    /// Switch to an owned weapon with usable ammo.
    pub fn select(&mut self, kind: WeaponType, player: &crate::player::Player) -> bool {
        if kind.is_owned(player) && (!kind.uses_ammo() || player.ammo > 0) {
            self.chosen = kind;
            if kind == self.current {
                return false;
            }
            self.current = kind;
            self.cooldown = 0.3;
            self.attack_timer = 0.0;
            true
        } else {
            false
        }
    }

    /// Start an attack if the weapon is ready and the player can use it.
    pub const fn try_fire(&mut self, player: &mut crate::player::Player) -> bool {
        if !self.is_ready() || !self.current.is_owned(player) {
            return false;
        }
        if self.current.uses_ammo() && !player.consume_ammo() {
            return false;
        }
        self.cooldown = self.current.cooldown();
        self.attack_timer = self.animation_duration();
        self.fired_this_tick = true;
        true
    }

    /// Whether a firearm's muzzle flash is within its display window.
    #[must_use]
    pub fn is_muzzle_flash_active(self) -> bool {
        self.current.uses_ammo()
            && self.attack_timer > 0.0
            && self.animation_duration() - self.attack_timer < MUZZLE_FLASH_TIME
    }

    /// Duration of this weapon's attack animation, capped independently of cooldown.
    const fn animation_duration(self) -> f32 {
        self.current.cooldown().min(MAX_ATTACK_ANIMATION)
    }

    /// Current VSWAP frame for the idle or attack pose.
    #[must_use]
    pub fn frame_chunk(self) -> usize {
        if self.attack_timer <= 0.0 {
            return self.current.ready_chunk();
        }
        let elapsed = self.animation_duration() - self.attack_timer;
        let recovery = (self.animation_duration() - MUZZLE_FLASH_TIME) / 2.0;
        let attack = self.current.attack_chunk();
        if elapsed < MUZZLE_FLASH_TIME {
            attack
        } else if elapsed < MUZZLE_FLASH_TIME + recovery {
            attack + 1
        } else {
            attack + 2
        }
    }

    /// Equip the knife when out of ammunition and restore the chosen weapon when rearmed.
    pub(crate) fn sync_ammo(&mut self, ammo: u32) {
        if self.attack_timer <= 0.0 {
            self.current = if ammo == 0 { WeaponType::Knife } else { self.chosen };
        }
    }
}

/// Result of tracing a player attack through the level.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ShotOutcome {
    /// No living enemy was in reach along the attack path.
    Miss,
    /// The shot hit an enemy before reaching a wall.
    Hit {
        /// Index into the supplied enemy slice.
        enemy: usize,
        /// Whether the shot's damage is enough to defeat the enemy.
        defeated: bool,
    },
}

/// Find the closest living enemy within the weapon's reach along the aim direction.
#[must_use]
pub fn resolve_shot(
    grid: &crate::map::LevelGrid,
    origin: Vec2,
    dir: Vec2,
    enemies: &[Enemy],
    weapon: WeaponType,
) -> ShotOutcome {
    let dir = dir.normalized();
    let max_dist =
        if weapon == WeaponType::Knife { KNIFE_RANGE } else { wall_distance(grid, origin, dir) };
    let mut best: Option<(usize, f32)> = None;
    for (idx, enemy) in enemies.iter().enumerate() {
        if !enemy.is_alive() {
            continue;
        }
        let to = enemy.position - origin;
        let along = to.dot(dir);
        if along <= 0.0 || along >= max_dist {
            continue;
        }
        let closest = origin + dir * along;
        let lateral = (enemy.position - closest).length();
        if lateral <= enemy.hit_radius() {
            match best {
                Some((_, best_dist)) if along >= best_dist => {}
                _ => best = Some((idx, along)),
            }
        }
    }
    match best {
        Some((idx, _)) => {
            ShotOutcome::Hit { enemy: idx, defeated: enemies[idx].health - weapon.damage() <= 0.0 }
        }
        None => ShotOutcome::Miss,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::enemies::EnemyKind;
    use crate::map::LevelGrid;
    use crate::player::Player;

    const MAP: [&str; 5] = ["#####", "#...#", "#...#", "#...#", "#####"];

    fn guard(x: f32, y: f32) -> Enemy {
        Enemy::new(EnemyKind::Guard, crate::difficulty::Difficulty::Easy, Vec2::new(x, y))
    }

    #[test]
    fn shot_hits_guard_in_open_line() {
        let grid = LevelGrid::parse(&MAP);
        let enemies = vec![guard(3.5, 2.5)];
        assert_eq!(
            resolve_shot(
                &grid,
                Vec2::new(1.5, 2.5),
                Vec2::new(1.0, 0.0),
                &enemies,
                WeaponType::Pistol
            ),
            ShotOutcome::Hit { enemy: 0, defeated: false }
        );
    }

    #[test]
    fn wall_blocks_shot() {
        let map = ["#####", "#.#.#", "#####"];
        let grid = LevelGrid::parse(&map);
        let enemies = vec![guard(3.5, 1.5)];
        assert_eq!(
            resolve_shot(
                &grid,
                Vec2::new(1.5, 1.5),
                Vec2::new(1.0, 0.0),
                &enemies,
                WeaponType::Pistol
            ),
            ShotOutcome::Miss
        );
    }

    #[test]
    fn closed_door_blocks_shot_but_open_door_does_not() {
        let map = ["#####", "#.D.#", "#####"];
        let mut grid = LevelGrid::parse(&map);
        let enemies = vec![guard(3.5, 1.5)];
        assert_eq!(
            resolve_shot(
                &grid,
                Vec2::new(1.5, 1.5),
                Vec2::new(1.0, 0.0),
                &enemies,
                WeaponType::Pistol
            ),
            ShotOutcome::Miss
        );
        let idx = grid.door_index_at(2, 1).unwrap();
        grid.open_door(idx);
        grid.update_doors(1.0, |_| false);
        assert_eq!(
            resolve_shot(
                &grid,
                Vec2::new(1.5, 1.5),
                Vec2::new(1.0, 0.0),
                &enemies,
                WeaponType::Pistol
            ),
            ShotOutcome::Hit { enemy: 0, defeated: false }
        );
    }

    #[test]
    fn cooldown_and_ammo_gate_firing() {
        let mut weapon = Weapon { current: WeaponType::Pistol, ..Weapon::default() };
        let mut player = Player::new(Vec2::new(1.5, 2.5), 0.0);
        player.has_pistol = true;
        player.ammo = 1;
        assert!(weapon.try_fire(&mut player));
        assert!(!weapon.try_fire(&mut player), "cooldown blocks");
        weapon.update(WeaponType::Pistol.cooldown() + 0.01);
        assert!(!weapon.try_fire(&mut player), "ammo exhausted");
    }

    #[test]
    fn last_round_keeps_recoil_then_switches_to_knife_until_ammo_returns() {
        let mut weapon = Weapon::default();
        let mut player = Player::new(Vec2::new(1.5, 2.5), 0.0);
        player.ammo = 1;
        assert_eq!(weapon.frame_chunk(), chunks::PISTOL_READY);
        assert!(!weapon.select(WeaponType::MachineGun, &player));
        assert!(weapon.try_fire(&mut player));
        weapon.sync_ammo(player.ammo);
        assert_eq!(weapon.frame_chunk(), chunks::PISTOL_ATTACK);
        assert!(weapon.is_muzzle_flash_active());
        weapon.update(0.10);
        assert_eq!(weapon.frame_chunk(), chunks::PISTOL_ATTACK + 1);
        weapon.update(0.20);
        weapon.sync_ammo(player.ammo);
        assert_eq!(weapon.current, WeaponType::Knife);
        assert!(!weapon.select(WeaponType::Pistol, &player));
        weapon.sync_ammo(8);
        assert_eq!(weapon.current, WeaponType::Pistol);
        assert_eq!(weapon.frame_chunk(), chunks::PISTOL_READY);
    }

    #[test]
    fn knife_needs_no_ammo() {
        let mut weapon = Weapon { current: WeaponType::Knife, ..Weapon::default() };
        let mut player = Player::new(Vec2::new(1.5, 2.5), 0.0);
        player.ammo = 0;
        assert!(weapon.try_fire(&mut player));
        assert_eq!(player.ammo, 0);
    }

    #[test]
    fn knife_range_limited() {
        let grid = LevelGrid::parse(&MAP);
        let enemies = vec![guard(3.5, 2.5)];
        assert_eq!(
            resolve_shot(
                &grid,
                Vec2::new(1.5, 2.5),
                Vec2::new(1.0, 0.0),
                &enemies,
                WeaponType::Knife
            ),
            ShotOutcome::Miss
        );
        let enemies = vec![guard(2.5, 2.5)];
        assert!(matches!(
            resolve_shot(
                &grid,
                Vec2::new(1.5, 2.5),
                Vec2::new(1.0, 0.0),
                &enemies,
                WeaponType::Knife
            ),
            ShotOutcome::Hit { .. }
        ));
    }
}
