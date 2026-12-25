// SPDX-FileCopyrightText: 2026 Dirk Nehring <dnehring@gmx.net>
// SPDX-FileCopyrightText: id Software, Inc.
// SPDX-License-Identifier: AGPL-3.0-only AND LicenseRef-id-Software-Limited-Use

//! Difficulty levels, straight from `WL_DEF.H` (`gd_baby`..`gd_hard`)
//! and the `starthitpoints` table in `WL_ACT2.C`.

/// Difficulty selection used for enemy spawns, health and damage.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub enum Difficulty {
    /// Lowest difficulty, with reduced damage to the player.
    Baby,
    /// Standard enemy placements at the easier difficulty setting.
    Easy,
    /// Adds medium-tier enemy placements.
    Medium,
    /// Highest difficulty, including hard-only enemy placements.
    Hard,
}

impl Difficulty {
    /// Difficulty choices in display and hit-point table order.
    pub const ALL: [Self; 4] = [Self::Baby, Self::Easy, Self::Medium, Self::Hard];

    /// Menu label from `WL_MENU.C` `DrawNewGame`.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Baby => "Can I play, Daddy?",
            Self::Easy => "Don't hurt me.",
            Self::Medium => "Bring 'em on!",
            Self::Hard => "I am Death incarnate!",
        }
    }

    /// Zero-based index into the shared difficulty tables.
    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Self::Baby => 0,
            Self::Easy => 1,
            Self::Medium => 2,
            Self::Hard => 3,
        }
    }

    /// Resolve a menu index, using Hard for indices at or above three.
    #[must_use]
    pub const fn from_index(i: usize) -> Self {
        match i {
            0 => Self::Baby,
            1 => Self::Easy,
            2 => Self::Medium,
            _ => Self::Hard,
        }
    }

    /// Scale incoming enemy damage for the selected difficulty.
    pub(crate) const fn damage_taken(self, damage: f32) -> f32 {
        if matches!(self, Self::Baby) { (damage * 0.25).floor() } else { damage }
    }
}

/// `starthitpoints[difficulty][enemy]` from `WL_ACT2.C`, in the
/// `enemy_t` order: guard, officer, SS, dog, Hans, Schabbs, fake
/// Hitler, mecha Hitler, mutant, Gretel, Gift, Fat.
pub const START_HITPOINTS: [[f32; 12]; 4] = [
    [25.0, 50.0, 100.0, 1.0, 850.0, 850.0, 200.0, 800.0, 45.0, 850.0, 850.0, 850.0],
    [25.0, 50.0, 100.0, 1.0, 950.0, 950.0, 300.0, 950.0, 55.0, 950.0, 950.0, 950.0],
    [25.0, 50.0, 100.0, 1.0, 1050.0, 1550.0, 400.0, 1050.0, 55.0, 1050.0, 1050.0, 1050.0],
    [25.0, 50.0, 100.0, 1.0, 1200.0, 2400.0, 500.0, 1200.0, 65.0, 1200.0, 1200.0, 1200.0],
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_and_indices() {
        assert_eq!(Difficulty::Baby.label(), "Can I play, Daddy?");
        assert_eq!(Difficulty::Hard.label(), "I am Death incarnate!");
        for (i, d) in Difficulty::ALL.iter().enumerate() {
            assert_eq!(d.index(), i);
            assert_eq!(Difficulty::from_index(i), *d);
        }
        assert_eq!(START_HITPOINTS[2][5], 1550.0, "Schabbs on medium");
        assert_eq!(START_HITPOINTS[3][5], 2400.0, "Schabbs on hard");
        assert_eq!(START_HITPOINTS[0][3], 1.0, "dogs take one hit");
    }

    #[test]
    fn baby_difficulty_quarters_and_truncates_enemy_damage() {
        assert_eq!(Difficulty::Baby.damage_taken(15.0), 3.0);
        assert_eq!(Difficulty::Baby.damage_taken(3.0), 0.0);
        for difficulty in [Difficulty::Easy, Difficulty::Medium, Difficulty::Hard] {
            assert_eq!(difficulty.damage_taken(15.0), 15.0);
        }
    }
}
