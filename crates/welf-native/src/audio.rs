// SPDX-FileCopyrightText: 2026 Dirk Nehring <dnehring@gmx.net>
// SPDX-License-Identifier: AGPL-3.0-only

//! Play original sound and music through the desktop audio device.

use std::num::{NonZeroU16, NonZeroU32};

use rodio::buffer::SamplesBuffer;
use rodio::{DeviceSinkBuilder, MixerDeviceSink, Player, Source};
use welf_assets::audio::PLAYBACK_RATE;
use welf_core::audio::AudioDevice;

/// Desktop audio device and its current music loop.
pub struct AudioOutput {
    /// Open audio device that owns the output mixer.
    device: MixerDeviceSink,
    /// Player for the current looped music track.
    music: Player,
    /// Gain applied to each new effect.
    effects_gain: f32,
}

impl AudioOutput {
    /// Open the default device when one is available.
    pub fn open() -> Option<Self> {
        let device = DeviceSinkBuilder::open_default_sink().ok()?;
        let music = Player::connect_new(device.mixer());
        Some(Self { device, music, effects_gain: 1.0 })
    }
}

impl AudioDevice for AudioOutput {
    type Clip = SamplesBuffer;

    fn clip(&self, samples: Vec<f32>) -> Option<SamplesBuffer> {
        Some(SamplesBuffer::new(NonZeroU16::MIN, NonZeroU32::new(PLAYBACK_RATE)?, samples))
    }

    fn play_music(&mut self, clip: SamplesBuffer) {
        self.music.clear();
        self.music.append(clip.repeat_infinite());
        self.music.play();
    }

    fn play_effect(&self, clip: &SamplesBuffer) {
        self.device.mixer().add(clip.clone().amplify(self.effects_gain));
    }

    fn set_gains(&mut self, music: f32, effects: f32) {
        self.music.set_volume(music);
        self.effects_gain = effects;
    }
}
