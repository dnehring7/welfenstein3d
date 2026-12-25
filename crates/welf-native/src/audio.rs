// SPDX-FileCopyrightText: 2026 Dirk Nehring <dnehring@gmx.net>
// SPDX-License-Identifier: AGPL-3.0-only

//! Play original sound and music through the desktop audio device.

use std::collections::BTreeMap;
use std::num::{NonZeroU16, NonZeroU32};

use rodio::buffer::SamplesBuffer;
use rodio::{DeviceSinkBuilder, MixerDeviceSink, Player, Source};
use welf_assets::DataSet;
use welf_assets::audio::{AudioArchive, PLAYBACK_RATE, Sound};
use welf_core::audio::{music_track, sound_effect};
use welf_core::game::{AudioSettings, Game};

/// Desktop audio device, current music loop, and decoded effects.
pub struct AudioOutput {
    /// Open audio device that owns the output mixer.
    device: MixerDeviceSink,
    /// Player for the current looped music track.
    music: Player,
    /// Cached decoded buffers, including absent effects.
    effects: BTreeMap<Sound, Option<SamplesBuffer>>,
    /// Archive index most recently selected for music playback.
    track: Option<usize>,
    /// Current music, effects and volume preferences.
    settings: AudioSettings,
}

impl AudioOutput {
    /// Open the default device when one is available.
    pub fn open() -> Option<Self> {
        let device = DeviceSinkBuilder::open_default_sink().ok()?;
        let music = Player::connect_new(device.mixer());
        music.set_volume(0.45);
        Some(Self {
            device,
            music,
            effects: BTreeMap::new(),
            track: None,
            settings: AudioSettings::default(),
        })
    }

    /// Switch the music loop when the game changes tracks.
    pub fn sync_music(&mut self, archive: &AudioArchive, game: &Game) {
        let track = music_track(game);
        if self.track == Some(track) {
            return;
        }
        self.track = Some(track);
        self.music.clear();
        if let Some(samples) = archive.music(track) {
            self.music.append(buffer(samples).repeat_infinite());
        }
        if self.settings.music {
            self.music.play();
        }
    }

    /// Play sounds emitted by the latest simulation step.
    pub fn play_events(&mut self, archive: &AudioArchive, dataset: &DataSet, game: &Game) {
        if !self.settings.effects {
            return;
        }
        for &event in &game.events {
            if let Some(sound) = sound_effect(event, game.weapon().current) {
                let effect = self
                    .effects
                    .entry(sound)
                    .or_insert_with(|| archive.effect(dataset, sound).map(buffer));
                if let Some(effect) = effect {
                    self.device
                        .mixer()
                        .add(effect.clone().amplify(f32::from(self.settings.volume) * 0.0065));
                }
            }
        }
    }

    /// Apply menu and keyboard audio preferences to the current output.
    pub fn apply_settings(&mut self, settings: AudioSettings) {
        if self.settings != settings {
            self.settings = settings;
            self.music.set_volume(f32::from(settings.volume) * 0.0045);
            if settings.music {
                self.music.play();
            } else {
                self.music.pause();
            }
        }
    }
}

/// Wrap decoded mono samples for Rodio playback.
fn buffer(samples: Vec<f32>) -> SamplesBuffer {
    const RATE: NonZeroU32 = match NonZeroU32::new(PLAYBACK_RATE) {
        Some(rate) => rate,
        None => NonZeroU32::MIN,
    };
    SamplesBuffer::new(NonZeroU16::MIN, RATE, samples)
}
