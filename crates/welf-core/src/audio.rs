// SPDX-FileCopyrightText: 2026 Dirk Nehring <dnehring@gmx.net>
// SPDX-License-Identifier: AGPL-3.0-only

//! Select original audio cues and play them through a platform's output device.

use std::collections::BTreeMap;
use std::sync::Arc;

use welf_assets::DataSet;
use welf_assets::audio::{
    AudioArchive, INTRO_TRACK, MENU_TRACK, RESULTS_TRACK, SCORES_TRACK, Sound, VICTORY_TRACK,
    level_track,
};

use crate::enemies::EnemyKind;
use crate::game::{AudioSettings, Game, GameEvent, GameState, MenuAction};
use crate::pickups::PickupKind;
use crate::weapon::WeaponType;

/// Platform audio output with separate gains for music and effects.
pub trait AudioDevice {
    /// Decoded audio in the device's own format.
    type Clip: std::fmt::Debug;

    /// Prepare mono samples recorded at [`welf_assets::audio::PLAYBACK_RATE`].
    fn clip(&self, samples: Vec<f32>) -> Option<Self::Clip>;

    /// Replace the looping music.
    fn play_music(&mut self, clip: Self::Clip);

    /// Start an effect alongside any others.
    fn play_effect(&self, clip: &Self::Clip);

    /// Change the linear output gains.
    fn set_gains(&mut self, music: f32, effects: f32);
}

/// Original audio data and what the output device is currently playing.
#[derive(Debug)]
pub struct Mixer<D: AudioDevice> {
    /// Output device once the platform provides one.
    pub device: Option<D>,
    /// Digitized effects.
    dataset: Arc<DataSet>,
    /// Music and `AdLib` effects.
    archive: AudioArchive,
    /// Decoded effects, including absent ones.
    effects: BTreeMap<Sound, Option<D::Clip>>,
    /// Music track selected on the device.
    track: Option<usize>,
    /// Settings applied to the device.
    settings: Option<AudioSettings>,
}

impl<D: AudioDevice> Mixer<D> {
    /// Hold the audio data for a device that may open later.
    pub(crate) const fn new(
        dataset: Arc<DataSet>,
        archive: AudioArchive,
        device: Option<D>,
    ) -> Self {
        Self { device, dataset, archive, effects: BTreeMap::new(), track: None, settings: None }
    }

    /// Follow the current scene's music and the audio preferences.
    pub(crate) fn update(&mut self, game: &Game) {
        let Some(device) = &mut self.device else {
            return;
        };
        let settings = game.audio_settings();
        if self.settings.replace(settings) != Some(settings) {
            device.set_gains(settings.music_gain(), settings.effects_gain());
        }
        let track = music_track(game);
        if self.track.replace(track) != Some(track) {
            if let Some(clip) = self.archive.music(track).and_then(|music| device.clip(music)) {
                device.play_music(clip);
            }
        }
    }

    /// Play an effect, decoding it on first use.
    pub(crate) fn play(&mut self, sound: Sound) {
        let Some(device) = &self.device else {
            return;
        };
        let effect = self.effects.entry(sound).or_insert_with(|| {
            self.archive.effect(&self.dataset, sound).and_then(|samples| device.clip(samples))
        });
        if let Some(clip) = effect {
            device.play_effect(clip);
        }
    }
}

/// Music track associated with the current game scene.
pub(crate) const fn music_track(game: &Game) -> usize {
    match game.state() {
        GameState::Playing | GameState::Paused | GameState::Defeated => {
            level_track(game.level_index())
        }
        GameState::Victory => VICTORY_TRACK,
        GameState::LevelResults(_) => RESULTS_TRACK,
        GameState::Menu(MenuAction::ViewScores) => SCORES_TRACK,
        GameState::Menu(MenuAction::BackToDemo) => INTRO_TRACK,
        _ => MENU_TRACK,
    }
}

/// Return the archive sound number for a simulation event.
pub(crate) const fn sound_effect(event: GameEvent, weapon: WeaponType) -> Option<Sound> {
    let number = match event {
        GameEvent::Fired => match weapon {
            WeaponType::Knife => 23,
            WeaponType::Pistol => 24,
            WeaponType::MachineGun => 26,
            WeaponType::Chaingun => 11,
        },
        GameEvent::EnemyFired(kind) => match kind {
            EnemyKind::Dog => 68,
            EnemyKind::SS => 60,
            kind if kind.is_boss() => 59,
            _ => 58,
        },
        GameEvent::EnemyAlerted(kind) => return alert_sound(kind),
        GameEvent::EnemyHit => 27,
        GameEvent::EnemyDefeated { kind, variation, secret } => {
            death_sound(kind, variation, secret)
        }
        GameEvent::PlayerDamaged => 16,
        GameEvent::DoorOpened => 18,
        GameEvent::DoorClosing => 19,
        GameEvent::DoorDenied => 6,
        GameEvent::SwitchPressed => 2,
        GameEvent::SecretOpened => 46,
        GameEvent::Pickup(pickup) => match pickup {
            PickupKind::Ammo => 31,
            PickupKind::Food | PickupKind::FoodBowl => 33,
            PickupKind::FirstAid => 34,
            PickupKind::MachineGun => 30,
            PickupKind::Chaingun => 38,
            PickupKind::Key => 12,
            PickupKind::Cross => 35,
            PickupKind::Chalice => 36,
            PickupKind::Book => 37,
            PickupKind::Crown => 45,
            PickupKind::OneUp => 44,
        },
        GameEvent::LevelComplete => 40,
        GameEvent::Defeated => 9,
        GameEvent::Victory => return None,
    };
    Some(Sound(number))
}

/// Original effect associated with an enemy noticing the player.
const fn alert_sound(kind: EnemyKind) -> Option<Sound> {
    Some(Sound(match kind {
        EnemyKind::Guard => 21,
        EnemyKind::Officer => 66,
        EnemyKind::SS => 51,
        EnemyKind::Dog => 41,
        EnemyKind::Mutant => return None,
        EnemyKind::Hans => 55,
        EnemyKind::Schabbs => 64,
        EnemyKind::FakeHitler => 62,
        EnemyKind::MechaHitler => 53,
        EnemyKind::Gretel => 82,
        EnemyKind::Gift => 80,
        EnemyKind::Fat => 81,
    }))
}

/// Select the death effect by enemy class, including the rare secret-level cue.
const fn death_sound(kind: EnemyKind, variation: u16, secret: bool) -> u8 {
    const GUARD_SOUNDS: [u8; 8] = [29, 22, 25, 73, 74, 76, 77, 78];
    let [secret_roll, guard_roll] = variation.to_le_bytes();
    if secret && secret_roll == 0 && !kind.is_boss() {
        return 75;
    }
    match kind {
        EnemyKind::Guard => GUARD_SOUNDS[guard_roll as usize % GUARD_SOUNDS.len()],
        EnemyKind::Officer => 67,
        EnemyKind::SS => 56,
        EnemyKind::Dog => 10,
        EnemyKind::Mutant => 52,
        EnemyKind::Hans => 50,
        EnemyKind::Schabbs => 63,
        EnemyKind::FakeHitler => 65,
        EnemyKind::MechaHitler => 57,
        EnemyKind::Gretel => 83,
        EnemyKind::Gift => 79,
        EnemyKind::Fat => 84,
    }
}
