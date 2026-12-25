// SPDX-FileCopyrightText: 2026 Dirk Nehring <dnehring@gmx.net>
// SPDX-License-Identifier: AGPL-3.0-only

//! Browser-independent input state.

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
    /// E pressed this frame (edge-triggered by the wasm layer).
    pub interact_pressed: bool,
    /// Weapon select pressed this frame (1=knife, 2=pistol, 3=machinegun,
    /// 4=chaingun), edge-triggered by the wasm layer.
    pub weapon_select: Option<u8>,
}

impl InputState {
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
