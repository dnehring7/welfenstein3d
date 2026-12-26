// SPDX-FileCopyrightText: 2026 Dirk Nehring <dnehring@gmx.net>
// SPDX-License-Identifier: AGPL-3.0-only

//! Browser playback of original WL6 clips.

use wasm_bindgen::JsValue;
use web_sys::{
    AudioBuffer, AudioBufferSourceNode, AudioContext, AudioScheduledSourceNode, GainNode,
};
use welf_assets::audio::PLAYBACK_RATE;
use welf_core::audio::AudioDevice;

/// Browser mixer for looping music and one-shot sound effects.
pub struct AudioEngine {
    /// Browser context that owns audio buffers and nodes.
    pub context: AudioContext,
    /// Gain bus connected to looped music.
    music_gain: GainNode,
    /// Gain bus connected to one-shot effects.
    effects_gain: GainNode,
    /// Source node for the current music loop.
    music: Option<AudioBufferSourceNode>,
}

impl AudioEngine {
    /// Connect the two playback buses to the browser output.
    pub fn new() -> Result<Self, JsValue> {
        let context = AudioContext::new()?;
        let music_gain = context.create_gain()?;
        let effects_gain = context.create_gain()?;
        music_gain.connect_with_audio_node(&context.destination())?;
        effects_gain.connect_with_audio_node(&context.destination())?;
        Ok(Self { context, music_gain, effects_gain, music: None })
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

impl AudioDevice for AudioEngine {
    type Clip = AudioBuffer;

    fn clip(&self, samples: Vec<f32>) -> Option<AudioBuffer> {
        let rate = PLAYBACK_RATE as f32;
        let buffer = self.context.create_buffer(1, samples.len() as u32, rate).ok()?;
        buffer.copy_to_channel(&samples, 0).ok()?;
        Some(buffer)
    }

    fn play_music(&mut self, clip: AudioBuffer) {
        let next = self.start(&clip, &self.music_gain, true).ok();
        if let Some(previous) = std::mem::replace(&mut self.music, next) {
            let _ = AudioScheduledSourceNode::stop(&previous);
        }
    }

    fn play_effect(&self, clip: &AudioBuffer) {
        let _ = self.start(clip, &self.effects_gain, false);
    }

    fn set_gains(&mut self, music: f32, effects: f32) {
        self.music_gain.gain().set_value(music);
        self.effects_gain.gain().set_value(effects);
    }
}
