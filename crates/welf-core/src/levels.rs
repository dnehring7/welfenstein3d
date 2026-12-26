// SPDX-FileCopyrightText: 2026 Dirk Nehring <dnehring@gmx.net>
// SPDX-License-Identifier: AGPL-3.0-only

//! Level loading from the parsed [`RawLevel`] data (60 levels, 6
//! episodes). Map plane tiles: values >= 107 are floors, 90-101 are
//! doors, 1-35 are solid walls. Object plane handling follows
//! `ScanInfoPlane` in `WL_GAME.C`, including difficulty gating:
//! medium-only spawns (144-151 etc.) appear at `gd_medium`+, hard-only
//! spawns (180-187 etc.) at `gd_hard` only.

use welf_assets::RawLevel;

use crate::difficulty::Difficulty;
use crate::enemies::{Enemy, EnemyKind};
use crate::level::Level;
use crate::map::{LevelGrid, PATROL_DIRECTIONS};
use crate::math::Vec2;
use crate::pickups::{Pickup, PickupKind};
use crate::player::Player;

/// Maps per episode, including the secret map.
pub const LEVELS_PER_EPISODE: usize = 10;
/// Episodes in the registered game data.
pub const NUM_EPISODES: usize = 6;
/// Total maps in the registered game data.
pub const NUM_LEVELS: usize = 60;

/// Episode names from `MAPSWL6.H` / the `C_EPISODE*PIC` art.
pub const EPISODE_NAMES: [&str; NUM_EPISODES] = [
    "Operation: Eisenfaust",
    "Return to Castle Wolfenstein",
    "Die, Führer, Die!",
    "A Date with Destiny",
    "Trail of the Madman",
    "The Final Countdown",
];

/// Level position within an episode: 0-7 regular, 8 boss, 9 secret.
#[must_use]
pub const fn is_boss_level(index: usize) -> bool {
    index % LEVELS_PER_EPISODE == 8
}

/// Whether the absolute map index points to an episode's secret map.
#[must_use]
pub const fn is_secret_level(index: usize) -> bool {
    index % LEVELS_PER_EPISODE == 9
}

/// Next level after finishing `index`; `None` on the boss level
/// (episode complete). Secret levels return to their episode's next map.
#[must_use]
pub const fn next_level(index: usize) -> Option<usize> {
    if is_boss_level(index) {
        None
    } else if is_secret_level(index) {
        const RETURN_MAPS: [usize; NUM_EPISODES] = [1, 1, 7, 3, 5, 3];
        let episode = index / LEVELS_PER_EPISODE;
        Some(episode * LEVELS_PER_EPISODE + RETURN_MAPS[episode % NUM_EPISODES])
    } else {
        Some(index + 1)
    }
}

/// Map an object-plane value to an enemy kind and patrol flag, applying
/// the `ScanInfoPlane` difficulty gating. Returns `None` for values that
/// are not (spawnable) enemies.
fn enemy_kind(value: u16, difficulty: Difficulty) -> Option<(EnemyKind, bool)> {
    // Guard: stand 108-111, patrol 112-115; medium adds 144-151,
    // hard adds 180-187.
    let guard = match value {
        108..=111 => Some((EnemyKind::Guard, false)),
        112..=115 => Some((EnemyKind::Guard, true)),
        144..=151 if difficulty >= Difficulty::Medium => Some((EnemyKind::Guard, value >= 148)),
        180..=187 if difficulty >= Difficulty::Hard => Some((EnemyKind::Guard, value >= 184)),
        _ => None,
    };
    if guard.is_some() {
        return guard;
    }
    // Officer: stand 116-119, patrol 120-123; medium 152-159, hard 188-195.
    match value {
        116..=119 => Some((EnemyKind::Officer, false)),
        120..=123 => Some((EnemyKind::Officer, true)),
        152..=159 if difficulty >= Difficulty::Medium => Some((EnemyKind::Officer, value >= 156)),
        188..=195 if difficulty >= Difficulty::Hard => Some((EnemyKind::Officer, value >= 192)),
        _ => None,
    }
    .or_else(|| match value {
        // SS: stand 126-129, patrol 130-133; medium 162-169, hard 198-205.
        126..=129 => Some((EnemyKind::SS, false)),
        130..=133 => Some((EnemyKind::SS, true)),
        162..=169 if difficulty >= Difficulty::Medium => Some((EnemyKind::SS, value >= 166)),
        198..=205 if difficulty >= Difficulty::Hard => Some((EnemyKind::SS, value >= 202)),
        // Dog: stand 134-137, patrol 138-141; medium 170-177, hard 206-213.
        134..=137 => Some((EnemyKind::Dog, false)),
        138..=141 => Some((EnemyKind::Dog, true)),
        170..=177 if difficulty >= Difficulty::Medium => Some((EnemyKind::Dog, value >= 174)),
        206..=213 if difficulty >= Difficulty::Hard => Some((EnemyKind::Dog, value >= 210)),
        // Mutant: stand 216-219, patrol 220-223; medium 234-241, hard 252-259.
        216..=219 => Some((EnemyKind::Mutant, false)),
        220..=223 => Some((EnemyKind::Mutant, true)),
        234..=241 if difficulty >= Difficulty::Medium => Some((EnemyKind::Mutant, value >= 238)),
        252..=259 if difficulty >= Difficulty::Hard => Some((EnemyKind::Mutant, value >= 256)),
        // Bosses always spawn.
        214 => Some((EnemyKind::Hans, false)),
        197 => Some((EnemyKind::Gretel, false)),
        215 => Some((EnemyKind::Gift, false)),
        179 => Some((EnemyKind::Fat, false)),
        196 => Some((EnemyKind::Schabbs, false)),
        160 => Some((EnemyKind::FakeHitler, false)),
        178 => Some((EnemyKind::MechaHitler, false)),
        _ => None,
    })
}

/// Map a static object type (23-74) to a pickup kind, if it is one.
/// `SPR_STAT_*` index is `value - 23`.
const fn static_pickup(value: u16) -> Option<PickupKind> {
    match value {
        29 => Some(PickupKind::FoodBowl),
        43 | 44 => Some(PickupKind::Key), // Key 1 / Key 2
        47 => Some(PickupKind::Food),     // good food
        48 => Some(PickupKind::FirstAid),
        49 => Some(PickupKind::Ammo), // clip
        50 => Some(PickupKind::MachineGun),
        51 => Some(PickupKind::Chaingun),
        52 => Some(PickupKind::Cross),
        53 => Some(PickupKind::Chalice),
        54 => Some(PickupKind::Book),
        55 => Some(PickupKind::Crown),
        56 => Some(PickupKind::OneUp), // one up
        _ => None,
    }
}

/// Build a playable level and spawn the objects allowed by the difficulty.
#[must_use]
pub fn load_level(raw: &RawLevel, difficulty: Difficulty) -> Level {
    let mut grid = LevelGrid::from_tiles(&raw.tiles);
    grid.load_object_markers(&raw.objects);

    let mut enemies = Vec::new();
    let mut pickups = Vec::new();
    let mut start: Option<(usize, usize, u16)> = None;
    for (i, &value) in raw.objects.iter().enumerate() {
        let x = (i % 64) as f32 + 0.5;
        let y = (i / 64) as f32 + 0.5;
        if (19..=22).contains(&value) {
            if start.is_none() {
                start = Some((i % 64, i / 64, value));
            }
        } else if let Some((kind, patrol)) = enemy_kind(value, difficulty) {
            let mut enemy = Enemy::new_with_patrol(kind, difficulty, patrol, Vec2::new(x, y));
            if !kind.is_boss() {
                // Dog and SS spawn groups start at 2 modulo 4. Medium-tier
                // mutant codes also start two positions into a group of four.
                let offset = match kind {
                    EnemyKind::SS | EnemyKind::Dog => 2,
                    EnemyKind::Mutant if (234..=241).contains(&value) => 2,
                    _ => 0,
                };
                enemy.patrol_direction = PATROL_DIRECTIONS[usize::from((value - offset) % 4) * 2];
            }
            enemies.push(enemy);
        } else if (23..=74).contains(&value) {
            if let Some(kind) = static_pickup(value) {
                pickups.push(Pickup::new(kind, Vec2::new(x, y)));
            }
        }
    }

    // Player start: facing 0=NORTH, 1=EAST, 2=SOUTH, 3=WEST.
    let (start_x, start_y, facing) = start.unwrap_or((32, 32, 20));
    let angle = match facing - 19 {
        0 => -std::f32::consts::FRAC_PI_2, // north (-y)
        1 => 0.0,                          // east (+x)
        2 => std::f32::consts::FRAC_PI_2,  // south (+y)
        _ => std::f32::consts::PI,         // west (-x)
    };
    let player = Player::new(Vec2::new(start_x as f32 + 0.5, start_y as f32 + 0.5), angle);
    Level { grid, player, enemies, pickups }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use welf_assets::DataSet;

    use super::*;

    fn load() -> DataSet {
        welf_assets::read_resources(Path::new("../../web/resources"))
            .expect("read registered WL6 resources")
            .0
    }

    #[test]
    #[ignore = "requires registered WL6 files in web/resources/"]
    fn all_60_levels_load() {
        let ds = load();
        assert_eq!(ds.num_levels(), NUM_LEVELS);
        for i in 0..NUM_LEVELS {
            let level = load_level(ds.level(i).unwrap(), Difficulty::Medium);
            let spawn = level.player.position;
            assert!(
                !level.grid.is_blocking(spawn.x.floor() as i32, spawn.y.floor() as i32),
                "level {i} spawn inside a wall"
            );
            if !is_boss_level(i) {
                assert!(
                    level.grid.doors.iter().any(|d| d.kind == crate::map::DoorKind::Exit),
                    "level {i} has no exit door"
                );
            }
        }
    }

    #[test]
    #[ignore = "requires registered WL6 files in web/resources/"]
    fn boss_levels_have_boss() {
        let ds = load();
        for i in (0..NUM_LEVELS).filter(|&i| is_boss_level(i)) {
            let level = load_level(ds.level(i).unwrap(), Difficulty::Easy);
            assert!(level.enemies.iter().any(|e| e.kind.is_boss()), "level {i} has no boss");
        }
    }

    #[test]
    fn next_level_rules() {
        assert_eq!(next_level(0), Some(1));
        assert_eq!(next_level(7), Some(8));
        assert_eq!(next_level(8), None, "boss level ends the episode");
        assert_eq!(next_level(9), Some(1), "episode one secret returns to Map2");
        assert_eq!(next_level(19), Some(11));
        assert_eq!(next_level(29), Some(27));
        assert_eq!(next_level(58), None);
    }

    #[test]
    fn difficulty_gates_spawns() {
        // 144 = medium-only guard stand; 180 = hard-only guard stand.
        assert_eq!(enemy_kind(144, Difficulty::Baby), None, "medium spawn hidden on baby");
        assert_eq!(enemy_kind(144, Difficulty::Medium), Some((EnemyKind::Guard, false)));
        assert_eq!(enemy_kind(180, Difficulty::Medium), None, "hard spawn hidden on medium");
        assert_eq!(enemy_kind(180, Difficulty::Hard), Some((EnemyKind::Guard, false)));
        assert_eq!(
            enemy_kind(214, Difficulty::Baby),
            Some((EnemyKind::Hans, false)),
            "bosses always spawn"
        );
    }
}
