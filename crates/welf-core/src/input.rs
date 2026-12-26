// SPDX-FileCopyrightText: 2026 Dirk Nehring <dnehring@gmx.net>
// SPDX-License-Identifier: AGPL-3.0-only

//! Browser-independent input state.

use crate::player::TURN_SPEED;

/// A key understood by the game, independent of the windowing backend.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    /// Letter used for movement, a shortcut or a menu hotkey.
    Letter(char),
    /// Number used to select a weapon.
    Digit(u8),
    /// Walk forward or move up in a menu.
    Up,
    /// Walk backward or move down in a menu.
    Down,
    /// Turn left.
    Left,
    /// Turn right.
    Right,
    /// Fire or confirm a menu choice.
    Space,
    /// Confirm a menu choice or restart a finished run.
    Enter,
    /// Pause a run or go back.
    Escape,
    /// Lower mouse sensitivity.
    SlowerLook,
    /// Raise mouse sensitivity.
    FasterLook,
}

impl Key {
    /// Look up a physical key by its W3C `KeyboardEvent.code` name.
    #[must_use]
    pub const fn from_code(code: &str) -> Option<Self> {
        Some(match code.as_bytes() {
            b"ArrowUp" => Self::Up,
            b"ArrowDown" => Self::Down,
            b"ArrowLeft" => Self::Left,
            b"ArrowRight" => Self::Right,
            b"Enter" | b"NumpadEnter" => Self::Enter,
            b"Escape" => Self::Escape,
            b"Space" => Self::Space,
            b"F7" => Self::SlowerLook,
            b"F8" => Self::FasterLook,
            [b'K', b'e', b'y', letter @ b'A'..=b'Z'] => {
                Self::Letter(letter.to_ascii_lowercase() as char)
            }
            [b'D', b'i', b'g', b'i', b't', digit @ b'1'..=b'4'] => Self::Digit(*digit - b'0'),
            _ => return None,
        })
    }
}

/// Held controls and one-shot input for one simulation step.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct InputState {
    /// W / S axis: +1 forward, -1 backward.
    pub forward: f32,
    /// A / D axis: +1 strafe right, -1 strafe left.
    pub strafe: f32,
    /// Left / Right arrow turn, in radians per second.
    pub turn: f32,
    /// Mouse look accumulated since the last update, in radians.
    pub look_delta: f32,
    /// Fire held (auto-fires on cooldown).
    pub fire: bool,
    /// Fire pressed this frame (edge-triggered; the original's
    /// `buttonstate[bt_attack] && !buttonheld[bt_attack]` gate).
    pub fire_pressed: bool,
    /// E pressed this frame.
    pub interact_pressed: bool,
    /// Weapon select pressed this frame (1=knife, 2=pistol, 3=machinegun,
    /// 4=chaingun).
    pub weapon_select: Option<u8>,
}

impl InputState {
    /// Sample held movement and fire keys without modifying queued key presses.
    pub fn hold_keys(&mut self, held: impl Fn(Key) -> bool) {
        self.forward = f32::from(held(Key::Letter('w')) || held(Key::Up))
            - f32::from(held(Key::Letter('s')) || held(Key::Down));
        self.strafe = f32::from(held(Key::Letter('d'))) - f32::from(held(Key::Letter('a')));
        self.turn = (f32::from(held(Key::Left)) - f32::from(held(Key::Right))) * TURN_SPEED;
        self.fire = held(Key::Space);
    }

    /// Clear one-shot inputs after the simulation has processed them.
    pub const fn consume_frame(&mut self) {
        self.look_delta = 0.0;
        self.fire_pressed = false;
        self.interact_pressed = false;
        self.weapon_select = None;
    }

    /// Create a single interact press with the other controls idle.
    #[cfg(test)]
    #[must_use]
    pub fn interact() -> Self {
        Self { interact_pressed: true, ..Self::default() }
    }

    /// Create held trigger input with the other controls idle.
    #[cfg(test)]
    #[must_use]
    pub fn fire() -> Self {
        Self { fire: true, ..Self::default() }
    }

    /// Create full forward movement with the other controls idle.
    #[cfg(test)]
    #[must_use]
    pub fn forward() -> Self {
        Self { forward: 1.0, ..Self::default() }
    }
}
