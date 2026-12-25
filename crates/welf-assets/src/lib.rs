// SPDX-FileCopyrightText: 2026 Dirk Nehring <dnehring@gmx.net>
// SPDX-License-Identifier: AGPL-3.0-only

//! Wolfenstein 3D asset parsing: the original `.WL6` files are read at
//! startup and parsed in Rust into a [`DataSet`]. No generated asset
//! binaries, no `include_bytes!` of game data — the source tree only
//! holds code, and `web/resources/` holds the original files.

pub mod audio;
pub mod dataset;
mod files;
pub mod format;
pub mod image;
pub mod palette;

pub use dataset::{DataSet, Pic, RawLevel, Sprite, Texture};
pub use format::ParseError;
pub use image::Image;
pub use palette::palette_rgb;

/// Sprite chunk numbers from `WL_DEF.H` (non-SPEAR, base `SPR_DEMO=106`).
pub mod chunks {
    // Statics (pickups / decoration).
    /// Food bowl pickup sprite.
    pub const FOOD_BOWL: usize = 114;
    /// Key pickup sprite.
    pub const KEY: usize = 128;
    /// Food pickup sprite.
    pub const FOOD: usize = 132;
    /// First-aid kit sprite.
    pub const FIRST_AID: usize = 133;
    /// Ammunition clip sprite.
    pub const CLIP: usize = 134;
    /// Machine gun pickup sprite.
    pub const MACHINE_GUN: usize = 135;
    /// Chaingun pickup sprite.
    pub const CHAINGUN: usize = 136;
    /// Cross treasure pickup sprite.
    pub const CROSS: usize = 137;
    /// Chalice treasure pickup sprite.
    pub const CHALICE: usize = 138;
    /// Book treasure pickup sprite.
    pub const BOOK: usize = 139;
    /// Crown treasure pickup sprite.
    pub const CROWN: usize = 140;
    /// Full-health pickup sprite.
    pub const ONE_UP: usize = 141;

    // Directional walk groups begin at W1_1, facing the viewer.
    /// First guard walk sprite.
    pub const GUARD_W1: usize = 164;
    /// Guard death sprite.
    pub const GUARD_DEAD: usize = 201;
    /// First dog walk sprite.
    pub const DOG_W1: usize = 205;
    /// Dog death sprite.
    pub const DOG_DEAD: usize = 240;
    /// First SS trooper walk sprite.
    pub const SS_W1: usize = 252;
    /// SS trooper death sprite.
    pub const SS_DEAD: usize = 289;
    /// First mutant walk sprite.
    pub const MUTANT_W1: usize = 301;
    /// Mutant death sprite.
    pub const MUTANT_DEAD: usize = 339;
    /// First officer walk sprite.
    pub const OFFICER_W1: usize = 352;
    /// Officer death sprite.
    pub const OFFICER_DEAD: usize = 390;
    /// First Hans walk sprite.
    pub const HANS_W1: usize = 402;
    /// Hans death sprite.
    pub const HANS_DEAD: usize = 409;
    /// First Schabbs walk sprite.
    pub const SCHABBS_W1: usize = 413;
    /// Schabbs death sprite.
    pub const SCHABBS_DEAD: usize = 422;
    /// First Fake Hitler walk sprite.
    pub const FAKE_HITLER_W1: usize = 427;
    /// Fake Hitler death sprite.
    pub const FAKE_HITLER_DEAD: usize = 439;
    /// First Mecha Hitler walk sprite.
    pub const MECHA_HITLER_W1: usize = 440;
    /// Mecha Hitler death sprite.
    pub const MECHA_HITLER_DEAD: usize = 447;
    /// First walk sprite for Hitler after the armor is lost.
    pub const HITLER_W1: usize = 451;
    /// Death sprite for Hitler after the armor is lost.
    pub const HITLER_DEAD: usize = 458;
    /// First Gift walk sprite.
    pub const GIFT_W1: usize = 466;
    /// Gift death sprite.
    pub const GIFT_DEAD: usize = 475;
    /// First Gretel walk sprite.
    pub const GRETEL_W1: usize = 491;
    /// Gretel death sprite.
    pub const GRETEL_DEAD: usize = 498;
    /// First Fat walk sprite.
    pub const FAT_W1: usize = 502;
    /// Fat death sprite.
    pub const FAT_DEAD: usize = 513;
    /// Guard firing sprite.
    pub const GUARD_FIRE: usize = 204;
    /// Dog bite sprite.
    pub const DOG_BITE: usize = 242;
    /// SS trooper firing sprite.
    pub const SS_FIRE: usize = 292;
    /// Mutant firing sprite.
    pub const MUTANT_FIRE: usize = 341;
    /// Officer firing sprite.
    pub const OFFICER_FIRE: usize = 393;
    /// Hans firing sprite.
    pub const HANS_FIRE: usize = 407;
    /// Schabbs attack sprite.
    pub const SCHABBS_FIRE: usize = 418;
    /// Fake Hitler firing sprite.
    pub const FAKE_HITLER_FIRE: usize = 431;
    /// Mecha Hitler firing sprite.
    pub const MECHA_HITLER_FIRE: usize = 445;
    /// Gift firing sprite.
    pub const GIFT_FIRE: usize = 471;
    /// Gretel firing sprite.
    pub const GRETEL_FIRE: usize = 496;
    /// Fat firing sprite.
    pub const FAT_FIRE: usize = 507;

    // Weapons (ready / attack frames).
    /// Knife held at rest.
    pub const KNIFE_READY: usize = 522;
    /// First knife swing frame.
    pub const KNIFE_ATTACK: usize = 524;
    /// Pistol held at rest.
    pub const PISTOL_READY: usize = 527;
    /// First pistol firing frame.
    pub const PISTOL_ATTACK: usize = 529;
    /// Machine gun held at rest.
    pub const MACHINEGUN_READY: usize = 532;
    /// First machine gun firing frame.
    pub const MACHINEGUN_ATTACK: usize = 534;
    /// Chaingun held at rest.
    pub const CHAIN_READY: usize = 537;
    /// First chaingun firing frame.
    pub const CHAIN_ATTACK: usize = 539;
}

/// VGAGRAPH menu and HUD pic chunk numbers (`GFXV_WL6.H`).
pub mod pics {
    /// Control panel options heading.
    pub const OPTIONS: usize = 10;
    /// First selection cursor frame.
    pub const CURSOR1: usize = 11;
    /// Second selection cursor frame.
    pub const CURSOR2: usize = 12;
    /// Background for the mouse sensitivity slider.
    pub const MOUSELBACK: usize = 18;
    /// Illustration for the Baby difficulty.
    pub const BABYMODE: usize = 19;
    /// Illustration for the Easy difficulty.
    pub const EASY: usize = 20;
    /// Illustration for the Medium difficulty.
    pub const NORMAL: usize = 21;
    /// Illustration for the Hard difficulty.
    pub const HARD: usize = 22;
    /// First episode illustration and base index for the episode images.
    pub const EPISODE1: usize = 30;
    /// Center-facing player portraits, ordered by injury, followed by defeat.
    pub const HUD_PORTRAITS: [usize; 8] = [110, 113, 116, 119, 122, 125, 128, 130];
    /// Episode pic for episode `i` (0-based): `EPISODE1 + i`.
    #[must_use]
    pub const fn episode(i: usize) -> usize {
        EPISODE1 + i
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn load() -> DataSet {
        DataSet::read_from(Path::new("../../web/resources")).expect("read registered WL6 resources")
    }

    #[test]
    #[ignore = "requires registered WL6 files in web/resources/"]
    fn loads_all_60_levels() {
        let ds = load();
        assert_eq!(ds.num_levels(), 60);
        assert_eq!(ds.level(0).unwrap().name, "Wolf1 Map1");
        assert_eq!(ds.level(59).unwrap().name, "Wolf6 Secret");
        assert_eq!(ds.level(59).unwrap().episode, 5);
    }

    #[test]
    #[ignore = "requires registered WL6 files in web/resources/"]
    fn level0_has_player_start_and_walls() {
        let ds = load();
        let lvl = ds.level(0).unwrap();
        assert!(lvl.objects.iter().any(|&v| (19..=22).contains(&v)));
        assert!(lvl.tiles.iter().any(|&t| t >= 107));
        assert!(lvl.tiles.iter().any(|&t| (1..=35).contains(&t)));
    }

    #[test]
    #[ignore = "requires registered WL6 files in web/resources/"]
    fn walls_decode() {
        let ds = load();
        let tex = ds.wall(1).expect("wall 1");
        assert_eq!((tex.width, tex.height), (64, 64));
        assert_eq!(tex.pixels[13 * tex.width + 17], 24);
        assert_eq!(tex.pixels[17 * tex.width + 13], 23);
    }

    #[test]
    #[ignore = "requires registered WL6 files in web/resources/"]
    fn sprite_decodes() {
        let ds = load();
        let spr = ds.sprite(chunks::GUARD_W1).expect("guard sprite");
        assert_eq!(spr.width, 64);
        assert!(spr.height > 0 && spr.height <= 64);
        assert!(spr.pixels.iter().any(|&p| p != 0));
    }

    #[test]
    #[ignore = "requires registered WL6 files in web/resources/"]
    fn menu_pic_decodes() {
        let ds = load();
        let pic = ds.pic(pics::EPISODE1).expect("episode 1 pic");
        assert_eq!((pic.width, pic.height), (48, 24));
        assert_eq!(&pic.pixels[12 * pic.width + 12..][..2], &[31, 160]);
    }

    #[test]
    #[ignore = "requires registered WL6 files in web/resources/"]
    fn pistol_pixels_distinguish_black_from_transparency() {
        let ds = load();
        let palette = palette_rgb();
        let pistol = ds.sprite_image(chunks::PISTOL_READY, &palette).unwrap();
        assert_eq!(pistol.get(32, 45), [0, 0, 0, 0]);
        assert_eq!(pistol.get(32, 46), [0, 0, 0, 255]);
        let (r, g, b) = palette[201];
        assert_eq!(pistol.get(25, 60), [r, g, b, 255]);
    }

    #[test]
    #[ignore = "requires registered WL6 files in web/resources/"]
    fn tile_ids_stay_in_renderable_ranges() {
        // Walls 1-63 (MAXWALLTILES = 64; pages (tile-1)*2 and +1,
        // chunks 0-125), ambush marker 106 (removed at load), doors
        // 90-101, floors >= 107 (AREATILE). Any other value would
        // need a special case in the renderer.
        let ds = load();
        let mut bad = std::collections::BTreeMap::new();
        for i in 0..ds.num_levels() {
            for &tile in &ds.level(i).unwrap().tiles {
                if tile != 0
                    && !(1..=63).contains(&tile)
                    && tile != 106
                    && !(90..=101).contains(&tile)
                    && tile < 107
                {
                    *bad.entry(tile).or_insert(0usize) += 1;
                }
            }
        }
        assert!(bad.is_empty(), "unexpected tiles: {bad:?}");
    }

    #[test]
    fn palette_is_authentic() {
        // FNV-1a checksum of the 768 palette bytes in the original GAMEPAL.OBJ.
        let checksum = palette::GAMEPAL_6BIT
            .iter()
            .fold(0x811c_9dc5u32, |hash, &byte| (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193));
        assert_eq!(checksum, 0x9ddb_32ab);
        let rgb = palette_rgb();
        assert_eq!(rgb.len(), 256);
        assert_eq!(rgb[0], (0, 0, 0));
        assert_eq!(rgb[1], (0, 0, 170));
        assert_eq!(rgb[15], (255, 255, 255));
        assert_eq!(rgb[255], (153, 0, 137));
    }
}
