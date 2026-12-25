// SPDX-FileCopyrightText: 2026 Dirk Nehring <dnehring@gmx.net>
// SPDX-License-Identifier: AGPL-3.0-only

//! World pickups: ammo, health, first aid, keys, weapons, full health.
//! Sprite chunks come from `WL_DEF.H` (`SPR_STAT_*`).

use welf_assets::chunks;

use crate::math::{Vec2, distance};

/// Maximum distance from the player center at which a pickup is collected.
pub const PICKUP_RADIUS: f32 = 0.45;

/// Collectible item type and the effect it grants.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PickupKind {
    /// Key that unlocks doors on the current level.
    Key,
    /// Food that restores a small amount of health.
    Food,
    /// A bowl of food that restores a few health points.
    FoodBowl,
    /// First-aid kit that restores health.
    FirstAid,
    /// Clip that adds ammunition up to the carry limit.
    Ammo,
    /// Machine gun pickup with ammunition.
    MachineGun,
    /// Chaingun pickup with ammunition.
    Chaingun,
    /// Cross that adds points to the score.
    Cross,
    /// Chalice that adds points to the score.
    Chalice,
    /// Book that adds points to the score.
    Book,
    /// Crown that adds points to the score.
    Crown,
    /// Pickup that restores the player's health to full.
    OneUp,
}

impl PickupKind {
    /// Collectibles that may be placed in a level.
    pub const ALL: [Self; 12] = [
        Self::Key,
        Self::Food,
        Self::FoodBowl,
        Self::FirstAid,
        Self::Ammo,
        Self::MachineGun,
        Self::Chaingun,
        Self::Cross,
        Self::Chalice,
        Self::Book,
        Self::Crown,
        Self::OneUp,
    ];

    /// VSWAP chunk for this pickup's sprite.
    #[must_use]
    pub const fn chunk(self) -> usize {
        match self {
            Self::Key => chunks::KEY,
            Self::Food => chunks::FOOD,
            Self::FoodBowl => chunks::FOOD_BOWL,
            Self::FirstAid => chunks::FIRST_AID,
            Self::Ammo => chunks::CLIP,
            Self::MachineGun => chunks::MACHINE_GUN,
            Self::Chaingun => chunks::CHAINGUN,
            Self::Cross => chunks::CROSS,
            Self::Chalice => chunks::CHALICE,
            Self::Book => chunks::BOOK,
            Self::Crown => chunks::CROWN,
            Self::OneUp => chunks::ONE_UP,
        }
    }

    /// Points earned by collecting this item.
    #[must_use]
    pub const fn score_value(self) -> u32 {
        match self {
            Self::Cross => 100,
            Self::Chalice => 500,
            Self::Book => 1_000,
            Self::Crown => 5_000,
            _ => 0,
        }
    }
}

/// One placed instance of a collectible item.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Pickup {
    /// Effect applied when collected.
    pub kind: PickupKind,
    /// Center of the item in world coordinates.
    pub position: Vec2,
    /// Whether the item has already been collected.
    pub taken: bool,
}

impl Pickup {
    /// Place an uncollected item at a world position.
    #[must_use]
    pub const fn new(kind: PickupKind, position: Vec2) -> Self {
        Self { kind, position, taken: false }
    }

    /// Whether an uncollected item is within reach of the supplied position.
    #[must_use]
    pub fn collectible_from(self, pos: Vec2) -> bool {
        !self.taken && distance(self.position.x, self.position.y, pos.x, pos.y) <= PICKUP_RADIUS
    }

    /// Mark the pickup as collected, apply its benefit and return a HUD message.
    pub fn apply(&mut self, player: &mut crate::player::Player) -> &'static str {
        self.taken = true;
        match self.kind {
            PickupKind::Ammo => {
                player.ammo = (player.ammo + 12).min(player.max_ammo);
                "Ammo +12"
            }
            PickupKind::Food => {
                player.heal(15.0);
                "Food +15"
            }
            PickupKind::FoodBowl => {
                player.heal(5.0);
                "Food +5"
            }
            PickupKind::FirstAid => {
                player.heal(25.0);
                "First aid +25"
            }
            PickupKind::OneUp => {
                player.heal(100.0);
                "Full health!"
            }
            PickupKind::Key => {
                player.has_key = true;
                "Key acquired"
            }
            PickupKind::MachineGun => {
                player.has_machinegun = true;
                player.ammo = (player.ammo + 24).min(player.max_ammo);
                "Machine gun acquired"
            }
            PickupKind::Chaingun => {
                player.has_chaingun = true;
                player.ammo = (player.ammo + 24).min(player.max_ammo);
                "Chaingun acquired"
            }
            PickupKind::Cross | PickupKind::Chalice | PickupKind::Book | PickupKind::Crown => {
                "Treasure collected"
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player::Player;

    #[test]
    fn key_sets_flag() {
        let mut p = Player::new(Vec2::new(1.5, 1.5), 0.0);
        let mut key = Pickup::new(PickupKind::Key, Vec2::new(1.5, 1.5));
        assert!(key.collectible_from(p.position));
        key.apply(&mut p);
        assert!(p.has_key);
    }

    #[test]
    fn ammo_and_first_aid_apply() {
        let mut p = Player::new(Vec2::new(1.5, 1.5), 0.0);
        p.ammo = 112;
        p.health = 50.0;
        let mut ammo = Pickup::new(PickupKind::Ammo, Vec2::new(1.6, 1.5));
        ammo.apply(&mut p);
        assert_eq!(p.ammo, 120, "capped at max");
        let mut aid = Pickup::new(PickupKind::FirstAid, Vec2::new(1.6, 1.5));
        aid.apply(&mut p);
        assert_eq!(p.health, 75.0);
    }

    #[test]
    fn weapons_grant_and_ammo() {
        let mut p = Player::new(Vec2::new(1.5, 1.5), 0.0);
        // Player starts with 8 ammo (STARTAMMO); machine gun adds 24.
        assert_eq!(p.ammo, 8);
        let mut mg = Pickup::new(PickupKind::MachineGun, Vec2::new(1.5, 1.5));
        mg.apply(&mut p);
        assert!(p.has_machinegun);
        assert_eq!(p.ammo, 32);
        let mut cg = Pickup::new(PickupKind::Chaingun, Vec2::new(1.5, 1.5));
        cg.apply(&mut p);
        assert!(p.has_chaingun);
    }
}
