// SPDX-FileCopyrightText: 2026 Dirk Nehring <dnehring@gmx.net>
// SPDX-License-Identifier: AGPL-3.0-only

//! Browser playback of original WL6 clips.

use std::collections::BTreeMap;

use wasm_bindgen::JsValue;
use web_sys::{
    AudioBuffer, AudioBufferSourceNode, AudioContext, AudioScheduledSourceNode, GainNode,
};
use welf_assets::DataSet;
use welf_assets::audio::{AudioArchive, PLAYBACK_RATE, Sound};
use welf_core::game::AudioSettings;

/// Browser mixer for looping music and one-shot sound effects.
pub struct AudioEngine {
    /// Browser context that owns audio buffers and nodes.
    context: AudioContext,
    /// Gain bus connected to looped music.
    music_gain: GainNode,
    /// Gain bus connected to one-shot effects.
    effects_gain: GainNode,
    /// Adjustable output level for the combined music and effects.
    master_gain: GainNode,
    /// Archive index and source node for the current music loop.
    music: Option<(usize, AudioBufferSourceNode)>,
    /// Decoded effect buffers indexed by archive sound number.
    effects: BTreeMap<Sound, AudioBuffer>,
    /// Settings already applied to the output buses.
    settings: AudioSettings,
}

impl AudioEngine {
    /// Connect the two playback buses to the browser output.
    pub fn new() -> Result<Self, JsValue> {
        let context = AudioContext::new()?;
        let music_gain = context.create_gain()?;
        let effects_gain = context.create_gain()?;
        let master_gain = context.create_gain()?;
        music_gain.connect_with_audio_node(&master_gain)?;
        effects_gain.connect_with_audio_node(&master_gain)?;
        master_gain.connect_with_audio_node(&context.destination())?;
        music_gain.gain().set_value(0.45);
        Ok(Self {
            context,
            music_gain,
            effects_gain,
            master_gain,
            music: None,
            effects: BTreeMap::new(),
            settings: AudioSettings::default(),
        })
    }

    /// Resume playback from a browser input gesture.
    pub fn resume(&self) {
        let _ = self.context.resume();
    }

    /// Suspend playback after the player quits.
    pub fn suspend(&self) {
        let _ = self.context.suspend();
    }

    /// Apply menu and keyboard preferences without interrupting the music loop.
    pub fn apply_settings(&mut self, settings: AudioSettings) {
        if self.settings != settings {
            self.settings = settings;
            self.master_gain.gain().set_value(f32::from(settings.volume) / 100.0);
            self.music_gain.gain().set_value(if settings.music { 0.45 } else { 0.0 });
            self.effects_gain.gain().set_value(f32::from(settings.effects));
        }
    }

    /// Keep the requested archive track looping.
    pub fn play_music(&mut self, archive: &AudioArchive, track: usize) {
        if self.music.as_ref().is_some_and(|(current, _)| *current == track) {
            return;
        }
        let Some(samples) = archive.music(track) else {
            return;
        };
        let Ok(buffer) = self.buffer(&samples) else {
            return;
        };
        let Ok(next) = self.start(&buffer, &self.music_gain, true) else {
            return;
        };
        if let Some((_, previous)) = self.music.replace((track, next)) {
            let _ = AudioScheduledSourceNode::stop(&previous);
        }
    }

    /// Play a cached original effect, decoding it on first use.
    pub fn play_effect(&mut self, archive: &AudioArchive, dataset: &DataSet, sound: Sound) {
        if !self.settings.effects {
            return;
        }
        if !self.effects.contains_key(&sound) {
            let Some(samples) = archive.effect(dataset, sound) else {
                return;
            };
            let Ok(buffer) = self.buffer(&samples) else {
                return;
            };
            self.effects.insert(sound, buffer);
        }
        if let Some(buffer) = self.effects.get(&sound) {
            let _ = self.start(buffer, &self.effects_gain, false);
        }
    }

    /// Copy mono PCM into a buffer owned by Web Audio.
    fn buffer(&self, samples: &[f32]) -> Result<AudioBuffer, JsValue> {
        let buffer = self.context.create_buffer(1, samples.len() as u32, PLAYBACK_RATE as f32)?;
        buffer.copy_to_channel(samples, 0)?;
        Ok(buffer)
    }

    /// Start a buffer on its designated output bus.
    fn start(
        &self,
        buffer: &AudioBuffer,
        gain: &GainNode,
        looping: bool,
    ) -> Result<AudioBufferSourceNode, JsValue> {
        let source = self.context.create_buffer_source()?;
        source.set_buffer(Some(buffer));
        source.set_loop(looping);
        source.connect_with_audio_node(gain)?;
        source.start()?;
        Ok(source)
    }
}
