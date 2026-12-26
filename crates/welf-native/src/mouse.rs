// SPDX-FileCopyrightText: 2026 Dirk Nehring <dnehring@gmx.net>
// SPDX-License-Identifier: AGPL-3.0-only

//! Desktop cursor capture and signed horizontal movement in pixels.

use std::time::{Duration, Instant};

use winit::dpi::PhysicalPosition;
use winit::event_loop::EventLoop;
use winit::window::{BadImage, CursorGrabMode, CursorIcon, CustomCursor, Window};

/// Cursor pixels per unit of raw device movement.
const RAW_SCALE: f32 = 0.1;
/// How long positions from before a recentering may still arrive, as over Remote Desktop.
const WARP_SETTLE: Duration = Duration::from_millis(500);

/// Motion source selected when play captures the pointer.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Capture {
    /// Cursor is free for interacting with menus.
    #[default]
    None,
    /// Platform sends relative mouse motion while the cursor is captured.
    Raw,
    /// Measure cursor travel and recenter the cursor before it reaches an edge.
    Cursor,
}

/// A recentering of the captured cursor, which must not turn the player.
#[derive(Clone, Copy)]
struct Warp {
    /// Last position from before the recentering.
    old: (f32, f32),
    /// Where the cursor was sent.
    new: (f32, f32),
    /// Time of the recentering.
    at: Instant,
}

/// Desktop mouse state shared by cursor and relative-motion events.
#[derive(Default)]
pub struct Mouse {
    /// Current position in client-area pixels, if inside the window.
    pub position: Option<(f32, f32)>,
    /// Motion source for the active capture.
    capture: Capture,
    /// Latest cursor movement in pixels, used to recognize movement after a warp.
    step: (f32, f32),
    /// Latest recentering until the cursor moves on from its new position.
    warp: Option<Warp>,
    /// Transparent cursor for platforms where the captured cursor must stay movable.
    blank: Option<CustomCursor>,
}

impl Mouse {
    /// Prepare a free pointer and the cursor shown while it is captured.
    ///
    /// # Errors
    ///
    /// Returns an error if the transparent cursor image is rejected.
    pub fn new(event_loop: &EventLoop<()>) -> Result<Self, BadImage> {
        // On Windows, winit pins a confined cursor to one pixel while it is hidden.
        let blank = cfg!(windows)
            .then(|| CustomCursor::from_rgba(vec![0; 4], 1, 1, 0, 0))
            .transpose()?
            .map(|source| event_loop.create_custom_cursor(source));
        Ok(Self { blank, ..Self::default() })
    }

    /// Capture the pointer during play and free it otherwise.
    pub fn set_captured(&mut self, window: &Window, captured: bool) {
        if captured {
            self.capture(window);
        } else {
            self.release(window);
        }
    }

    /// Capture the gameplay cursor with the motion source suited to the platform.
    fn capture(&mut self, window: &Window) {
        if self.capture != Capture::None {
            return;
        }
        // On Windows, winit passes off the absolute coordinates sent by Remote
        // Desktop, virtual machines and tablets as raw relative motion. Cursor
        // positions are correct for those and for a local mouse.
        let grabbed = if cfg!(windows) {
            window.set_cursor_grab(CursorGrabMode::Confined)
        } else {
            window
                .set_cursor_grab(CursorGrabMode::Locked)
                .or_else(|_| window.set_cursor_grab(CursorGrabMode::Confined))
        }
        .is_ok();
        if grabbed {
            if let Some(blank) = &self.blank {
                window.set_cursor(blank.clone());
            } else {
                window.set_cursor_visible(false);
            }
        }
        self.capture = if grabbed && !cfg!(windows) { Capture::Raw } else { Capture::Cursor };
        self.recenter(window);
    }

    /// Track the cursor and return the captured horizontal travel.
    pub fn cursor_moved(&mut self, window: &Window, x: f32, y: f32) -> f32 {
        self.travel(x, y) + self.recenter(window)
    }

    /// Record a cursor position and return the travel since the previous one.
    fn travel(&mut self, x: f32, y: f32) -> f32 {
        let previous = self.position.replace((x, y));
        self.warp = self.warp.filter(|warp| warp.at.elapsed() < WARP_SETTLE);
        // A repeated position is no movement, even while a warp is pending.
        let Some(previous) =
            previous.filter(|&last| self.capture == Capture::Cursor && last != (x, y))
        else {
            return 0.0;
        };
        let mut step = (x - previous.0, y - previous.1);
        if let Some(warp) = &mut self.warp {
            // A remote client keeps moving from the old position until it learns
            // of the warp. Pick the side that continues the latest movement.
            let last = self.step;
            let change = |step: (f32, f32)| (step.0 - last.0).hypot(step.1 - last.1);
            let from_old = (x - warp.old.0, y - warp.old.1);
            step = (x - warp.new.0, y - warp.new.1);
            if change(from_old) < change(step) {
                warp.old = (x, y);
                step = from_old;
            } else if step != (0.0, 0.0) {
                // No old position can follow the first movement from the new one.
                self.warp = None;
            }
        }
        // The warp itself reports a position without any movement.
        if step != (0.0, 0.0) {
            self.step = step;
        }
        step.0
    }

    /// Return a captured cursor to the middle before a window edge stops it.
    ///
    /// Return the travel that no event has reported yet.
    fn recenter(&mut self, window: &Window) -> f32 {
        let size = window.inner_size();
        let center = (size.width as i32 / 2, size.height as i32 / 2);
        // Do not repeat a warp that a remote client has yet to follow.
        let Some(position) = self.position.filter(|&position| {
            self.capture == Capture::Cursor && self.warp.is_none() && nears_edge(position, center)
        }) else {
            return 0.0;
        };
        let old = live_position(window).unwrap_or(position);
        let travel = self.travel(old.0, old.1);
        if window.set_cursor_position(PhysicalPosition::new(center.0, center.1)).is_ok() {
            let new = (center.0 as f32, center.1 as f32);
            self.warp = Some(Warp { old, new, at: Instant::now() });
        }
        travel
    }

    /// Convert one signed raw motion event to pixels when captured.
    pub fn motion(&self, x: f64) -> f32 {
        if self.capture == Capture::Raw { x as f32 * RAW_SCALE } else { 0.0 }
    }

    /// Return the pointer to the menus.
    fn release(&mut self, window: &Window) {
        if self.capture != Capture::None {
            let _ = window.set_cursor_grab(CursorGrabMode::None);
            window.set_cursor(CursorIcon::Default);
            window.set_cursor_visible(true);
            self.capture = Capture::None;
            self.step = (0.0, 0.0);
            self.warp = None;
        }
    }
}

/// Whether the cursor is more than halfway from the center to an edge.
fn nears_edge(position: (f32, f32), center: (i32, i32)) -> bool {
    let center = (center.0 as f32, center.1 as f32);
    (position.0 - center.0).abs() > center.0 / 2.0 || (position.1 - center.1).abs() > center.1 / 2.0
}

/// Client-area cursor position including movement still waiting in the event queue.
#[cfg(windows)]
fn live_position(window: &Window) -> Option<(f32, f32)> {
    let cursor = winsafe::GetCursorPos().ok()?;
    let origin = window.inner_position().ok()?;
    Some(((cursor.x - origin.x) as f32, (cursor.y - origin.y) as f32))
}

/// Other platforms only report the cursor position through events.
#[cfg(not(windows))]
const fn live_position(_: &Window) -> Option<(f32, f32)> {
    None
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::{Capture, Mouse, RAW_SCALE, WARP_SETTLE, Warp, nears_edge};

    /// Window center used by the tests.
    const CENTER: (f32, f32) = (640.0, 360.0);

    /// Create a captured cursor that was just sent back to the center.
    fn recentered(position: (f32, f32), step: (f32, f32)) -> Mouse {
        Mouse {
            position: Some(position),
            capture: Capture::Cursor,
            step,
            warp: Some(Warp { old: position, new: CENTER, at: Instant::now() }),
            ..Mouse::default()
        }
    }

    /// Assert how far moving the cursor should turn the player.
    fn assert_travel(mouse: &mut Mouse, position: (f32, f32), pixels: f32) {
        let travel = mouse.travel(position.0, position.1);
        assert!((travel - pixels).abs() < 1e-3, "{position:?}: {travel}");
    }

    #[test]
    fn raw_input_uses_signed_deltas_and_ignores_cursor_position() {
        let mut mouse = Mouse { capture: Capture::Raw, ..Mouse::default() };
        assert_travel(&mut mouse, (600.0, 100.0), 0.0);
        assert_travel(&mut mouse, (400.0, 120.0), 0.0);
        assert!((mouse.motion(-400.0) + RAW_SCALE * 400.0).abs() < f32::EPSILON);
        assert!((mouse.motion(400.0) - RAW_SCALE * 400.0).abs() < f32::EPSILON);
        assert!(mouse.motion(0.0).abs() < f32::EPSILON);
        mouse.capture = Capture::None;
        assert!(mouse.motion(400.0).abs() < f32::EPSILON);
    }

    #[test]
    fn cursor_travel_turns_only_while_captured_and_ignores_raw_input() {
        let mut mouse = Mouse::default();
        assert_travel(&mut mouse, (600.0, 100.0), 0.0);
        assert_travel(&mut mouse, (640.0, 100.0), 0.0);
        mouse.capture = Capture::Cursor;
        assert_travel(&mut mouse, (650.0, 300.0), 10.0);
        assert_travel(&mut mouse, (630.0, 300.0), -20.0);
        assert!(mouse.motion(32_768.0).abs() < f32::EPSILON);
        mouse.position = None;
        assert_travel(&mut mouse, (100.0, 300.0), 0.0);
    }

    #[test]
    fn recentering_never_turns_even_when_old_positions_arrive_late() {
        let mut mouse = recentered((970.0, 360.0), (10.0, 0.0));
        assert_travel(&mut mouse, CENTER, 0.0);
        // A remote client keeps moving from the old position until it follows.
        assert_travel(&mut mouse, (980.0, 360.0), 10.0);
        assert_travel(&mut mouse, (1000.0, 361.0), 20.0);
        assert_travel(&mut mouse, (652.0, 362.0), 12.0);
        assert_travel(&mut mouse, (660.0, 362.0), 8.0);
        assert!(mouse.warp.is_none());
    }

    #[test]
    fn merged_movement_may_return_to_where_the_cursor_was_recentered() {
        let mut mouse = recentered((115.0, 360.0), (-175.0, 0.0));
        assert_travel(&mut mouse, CENTER, 0.0);
        assert_travel(&mut mouse, (465.0, 360.0), -175.0);
        assert_travel(&mut mouse, (114.0, 360.0), -351.0);
        assert!(mouse.warp.is_none());
    }

    #[test]
    fn fast_flick_keeps_its_direction_across_recentering() {
        for direction in [1.0_f32, -1.0] {
            let x = |distance: f32| direction.mul_add(distance, CENTER.0);
            let mut mouse = recentered((x(340.0), 360.0), (direction * 200.0, 0.0));
            assert_travel(&mut mouse, CENTER, 0.0);
            assert_travel(&mut mouse, (x(210.0), 360.0), direction * 210.0);
            let mut mouse = recentered((x(340.0), 360.0), (direction * 200.0, 0.0));
            assert_travel(&mut mouse, (x(190.0), 360.0), direction * 190.0);
        }
    }

    #[test]
    fn repeated_position_does_not_disturb_the_next_recentering() {
        let mut mouse = recentered((290.0, 360.0), (-175.0, 0.0));
        assert_travel(&mut mouse, (290.0, 360.0), 0.0);
        assert_travel(&mut mouse, (464.0, 360.0), -176.0);
    }

    #[test]
    fn settled_warp_no_longer_reinterprets_movement() {
        let mut mouse = recentered((970.0, 360.0), (0.0, 0.0));
        assert_travel(&mut mouse, CENTER, 0.0);
        let at = Instant::now().checked_sub(WARP_SETTLE).unwrap();
        mouse.warp = mouse.warp.map(|warp| Warp { at, ..warp });
        assert_travel(&mut mouse, (940.0, 360.0), 300.0);
    }

    #[test]
    fn cursor_recenters_halfway_to_an_edge() {
        assert!(!nears_edge(CENTER, (640, 360)));
        assert!(!nears_edge((960.0, 180.0), (640, 360)));
        assert!(nears_edge((961.0, 360.0), (640, 360)));
        assert!(nears_edge((640.0, 100.0), (640, 360)));
    }
}
