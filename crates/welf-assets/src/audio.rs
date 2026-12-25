// SPDX-FileCopyrightText: 2026 Dirk Nehring <dnehring@gmx.net>
// SPDX-License-Identifier: AGPL-3.0-only

//! Playback of the `AdLib` tracks and effects in a registered WL6 audio archive.

use std::{io, path::Path};

use opal_nrp::Opal;

use crate::DataSet;
use crate::files::read_resource;
use crate::format::{ParseError, u16_at, u32_at};

/// Archive index of the first `AdLib` effect.
const ADLIB_START: usize = 87;
/// Archive index of the first music track.
const MUSIC_START: usize = 261;
/// Number of chunks in the registered archive, including empty entries.
const CHUNKS: usize = 288;
/// Music event clock in ticks per second.
const MUSIC_TICK_RATE: u32 = 700;
/// `AdLib` effect note clock in ticks per second.
const EFFECT_TICK_RATE: u32 = 140;
/// Sample rate of the digitized effects in VSWAP.
const DIGITAL_RATE: u32 = 7_042;
/// Mono sample rate used by both playback clients.
pub const PLAYBACK_RATE: u32 = 28_000;

/// Music track used while the main menu is open.
pub const MENU_TRACK: usize = 14;
/// Music track used on the opening screen and during demos.
pub const INTRO_TRACK: usize = 7;
/// Music track used on the level results screen.
pub const RESULTS_TRACK: usize = 16;
/// Music track used on the high scores screen.
pub const SCORES_TRACK: usize = 23;
/// Music track used on the victory screen.
pub const VICTORY_TRACK: usize = 24;

/// Track numbers for the first three episode groups.
const TRACKS: [usize; 30] = [
    3, 11, 9, 12, 3, 11, 9, 12, 2, 0, 8, 18, 17, 4, 8, 18, 4, 17, 2, 1, 6, 20, 22, 21, 6, 20, 22,
    21, 19, 26,
];

/// Look up the music track for an absolute level index.
#[must_use]
pub const fn level_track(index: usize) -> usize {
    if index == 59 { 15 } else { TRACKS[index % TRACKS.len()] }
}

/// An original sound effect identified by its WL6 sound number.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Sound(pub u8);

/// Offset table and original audio archive data.
#[derive(Debug)]
pub struct AudioArchive {
    /// Original audio bytes addressed by the chunk table.
    data: Vec<u8>,
    /// Chunk boundaries, including the end of the archive.
    offsets: Vec<usize>,
}

impl AudioArchive {
    /// Read the original audio archive and offset table from a local directory.
    ///
    /// # Errors
    ///
    /// Returns an error when either file cannot be read or the index is invalid.
    pub fn read_from(directory: &Path) -> io::Result<Self> {
        Self::parse(
            read_resource(directory, "AUDIOT.WL6")?,
            &read_resource(directory, "AUDIOHED.WL6")?,
        )
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
    }

    /// Validate the index and retain the original chunk data for playback.
    ///
    /// # Errors
    ///
    /// Returns an error when the registered header is incomplete or its offsets
    /// do not describe the supplied archive.
    pub fn parse(audio: Vec<u8>, head: &[u8]) -> Result<Self, ParseError> {
        let (words, tail) = head.as_chunks::<4>();
        if !tail.is_empty() || words.len() != CHUNKS + 1 {
            return Err(ParseError("AUDIOHED: invalid registered chunk count"));
        }
        let offsets: Vec<_> = words.iter().map(|&word| u32::from_le_bytes(word) as usize).collect();
        if offsets.first() != Some(&0)
            || offsets.last() != Some(&audio.len())
            || offsets.windows(2).any(|pair| pair[0] > pair[1])
        {
            return Err(ParseError("AUDIOHED: invalid chunk offsets"));
        }
        Ok(Self { data: audio, offsets })
    }

    /// Read the archive chunk at the given index.
    fn chunk(&self, index: usize) -> Option<&[u8]> {
        let next = index.checked_add(1)?;
        self.data.get(*self.offsets.get(index)?..*self.offsets.get(next)?)
    }

    /// Play a stored music track through an AdLib-compatible chip emulator.
    #[must_use]
    pub fn music(&self, track: usize) -> Option<Vec<f32>> {
        let chunk = self.chunk(MUSIC_START.checked_add(track)?)?;
        let length = usize::from(u16_at(chunk, 0)?);
        let (events, tail) = chunk.get(2..2 + length)?.as_chunks::<4>();
        if events.is_empty() || !tail.is_empty() {
            return None;
        }

        let ticks: usize = events.iter().copied().map(delay).map(usize::from).sum();
        if ticks == 0 || ticks > MUSIC_TICK_RATE as usize * 600 {
            return None;
        }
        let mut chip = new_chip();
        let samples_per_tick = (PLAYBACK_RATE / MUSIC_TICK_RATE) as usize;
        let mut samples = Vec::with_capacity(ticks * samples_per_tick);
        for &event in events {
            chip.write(u16::from(event[0]), event[1]);
            append_samples(&mut chip, &mut samples, usize::from(delay(event)) * samples_per_tick);
        }
        Some(samples)
    }

    /// Read the digitized effect when present, otherwise play the stored `AdLib` effect.
    #[must_use]
    pub fn effect(&self, dataset: &DataSet, sound: Sound) -> Option<Vec<f32>> {
        if let Some(samples) = digital_page(sound).and_then(|index| dataset.digi_sound(index)) {
            return Some(digital_samples(&samples));
        }
        self.adlib_effect(sound)
    }

    /// Play the stored register settings and note changes for one effect.
    fn adlib_effect(&self, sound: Sound) -> Option<Vec<f32>> {
        let number = usize::from(sound.0);
        if number >= ADLIB_START {
            return None;
        }
        let chunk = self.chunk(ADLIB_START + number)?;
        let note_count = u32_at(chunk, 0)? as usize;
        let notes = chunk.get(23..23 + note_count)?;
        if notes.is_empty() {
            return None;
        }

        let mut chip = new_chip();
        let key_on = ((chunk[22] & 7) << 2) | 0x20;
        for (i, register) in [0x20, 0x40, 0x60, 0x80, 0xe0].into_iter().enumerate() {
            chip.write(register, chunk[6 + i * 2]);
            chip.write(register + 3, chunk[7 + i * 2]);
        }
        chip.write(0xc0, 0);

        let samples_per_tick = (PLAYBACK_RATE / EFFECT_TICK_RATE) as usize;
        let mut samples = Vec::with_capacity(notes.len() * samples_per_tick);
        for &note in notes {
            chip.write(0xa0, note);
            chip.write(0xb0, if note == 0 { 0 } else { key_on });
            append_samples(&mut chip, &mut samples, samples_per_tick);
        }
        Some(samples)
    }
}

/// Read the delay after one register write.
const fn delay(event: [u8; 4]) -> u16 {
    u16::from_le_bytes([event[2], event[3]])
}

/// Set up the chip for the original two-operator register bank.
fn new_chip() -> Opal {
    let mut chip = Opal::new(PLAYBACK_RATE);
    chip.write(1, 0x20);
    chip
}

/// Append mono samples from the chip's stereo output.
fn append_samples(chip: &mut Opal, samples: &mut Vec<f32>, frames: usize) {
    samples.extend((0..frames).map(|_| {
        let (left, right) = chip.sample();
        (f32::from(left) + f32::from(right)) / 65_536.0
    }));
}

/// Map the digitized effects used by gameplay to their VSWAP sample numbers.
const fn digital_page(sound: Sound) -> Option<usize> {
    match sound.0 {
        10 => Some(16),
        11 => Some(6),
        16 => Some(14),
        18 => Some(3),
        19 => Some(2),
        21 => Some(0),
        22 | 25 => Some(13),
        24 => Some(5),
        26 => Some(4),
        29 => Some(12),
        40 => Some(30),
        41 => Some(1),
        46 => Some(15),
        50 => Some(9),
        51 => Some(7),
        52 => Some(17),
        53 => Some(18),
        55 => Some(8),
        56 => Some(20),
        57 => Some(33),
        58 => Some(21),
        59 => Some(10),
        60 => Some(11),
        62 => Some(23),
        63 => Some(24),
        64 => Some(25),
        65 => Some(26),
        66 => Some(27),
        67 => Some(28),
        68 => Some(29),
        73 => Some(34),
        74 => Some(35),
        75 => Some(39),
        76 => Some(40),
        77 => Some(41),
        78 => Some(42),
        79 => Some(36),
        80 => Some(37),
        81 => Some(38),
        82 => Some(43),
        83 => Some(44),
        84 => Some(45),
        _ => None,
    }
}

/// Convert unsigned PCM samples to the shared playback rate.
fn digital_samples(samples: &[u8]) -> Vec<f32> {
    let count = samples.len() * PLAYBACK_RATE as usize / DIGITAL_RATE as usize;
    (0..count)
        .map(|index| {
            (f32::from(samples[index * DIGITAL_RATE as usize / PLAYBACK_RATE as usize]) - 128.0)
                / 128.0
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires registered WL6 files in web/resources/"]
    fn registered_archive_plays_local_music_and_adlib_effects() {
        let archive = AudioArchive::read_from(Path::new("../../web/resources"))
            .expect("read registered audio");
        let music = archive.music(level_track(0)).expect("first level music");
        let effect = archive.adlib_effect(Sound(6)).expect("door denial effect");
        assert!(music.iter().any(|sample| sample.abs() > 0.001));
        assert!(effect.iter().any(|sample| sample.abs() > 0.001));
        assert!(archive.music(27).is_none());
    }
}
