// SPDX-FileCopyrightText: 2026 Dirk Nehring <dnehring@gmx.net>
// SPDX-License-Identifier: AGPL-3.0-only

//! Frame timing, input actions, audio and menu storage shared by the frontends.

use std::collections::HashSet;
use std::sync::Arc;

use welf_assets::DataSet;
use welf_assets::audio::AudioArchive;

use crate::audio::{AudioDevice, Mixer, sound_effect};
use crate::game::{Game, GameState, MenuAction, MenuView};
use crate::input::{InputState, Key};
use crate::storage::{MenuData, Store};

/// Length of a simulation step in seconds.
pub const STEP: f32 = 1.0 / 60.0;
/// Maximum catch-up steps after a slow display frame.
const MAX_STEPS: u8 = 5;
/// Turning speed in radians per pixel of mouse movement.
const LOOK_SPEED: f32 = 0.0025;

/// A running game with its input, audio and local storage.
#[derive(Debug)]
pub struct Session<S, D: AudioDevice> {
    /// Current game and scene.
    pub game: Game,
    /// Original audio and the platform's output device.
    pub audio: Mixer<D>,
    /// Held controls and unconsumed input edges.
    input: InputState,
    /// Keys held since play began.
    keys: HashSet<Key>,
    /// Whether a click that began during play is still held.
    fire: bool,
    /// Local save and score access.
    store: S,
    /// Local scores and handling of menu requests.
    menu_data: MenuData,
    /// Time left over from the previous display frame, in seconds.
    accumulator: f32,
    /// Mouse sensitivity as a percentage of the default.
    sensitivity: i16,
    /// Text shown after a sensitivity adjustment.
    look_notice: String,
    /// Remaining time to show the sensitivity notice, in seconds.
    notice_time: f32,
}

impl<S: Store, D: AudioDevice> Session<S, D> {
    /// Start at the intro and open the local score table.
    #[must_use]
    pub fn new(dataset: DataSet, archive: AudioArchive, store: S, device: Option<D>) -> Self {
        let dataset = Arc::new(dataset);
        let mut game = Game::new(Arc::clone(&dataset));
        game.menu_hotkey(MenuAction::BackToDemo.hotkey());
        let menu_data = MenuData::open(&store);
        Self {
            game,
            audio: Mixer::new(dataset, archive, device),
            input: InputState::default(),
            keys: HashSet::new(),
            fire: false,
            store,
            menu_data,
            accumulator: 0.0,
            sensitivity: 100,
            look_notice: String::new(),
            notice_time: 0.0,
        }
    }

    /// Whether the player is in control, with the pointer captured for looking around.
    #[must_use]
    pub fn is_playing(&self) -> bool {
        self.game.state() == GameState::Playing
    }

    /// Build the visible menu, if any, from the current game and local scores.
    #[must_use]
    pub fn menu_view(&self) -> Option<MenuView> {
        (!self.is_playing()).then(|| self.game.menu_view(&self.menu_data.score_text()))
    }

    /// Activate a menu row and complete any save or load request.
    pub fn select(&mut self, index: usize) {
        self.game.menu_select(index);
        self.menu_data.update(&mut self.game, &self.store);
        self.clear_input();
    }

    /// Fire during play, or activate the clicked menu row.
    ///
    /// Clicking beside the menu resumes a paused run or restarts a finished one.
    pub fn click(&mut self, row: Option<usize>) {
        match (self.game.state(), row) {
            (GameState::Playing, _) => {
                self.fire = true;
                self.input.fire_pressed = true;
            }
            (_, Some(index)) => self.select(index),
            (GameState::Paused, None) => _ = self.press(Key::Escape, false),
            (GameState::Defeated | GameState::Victory, None) => _ = self.press(Key::Enter, false),
            _ => {}
        }
    }

    /// Release the mouse button.
    pub const fn release_click(&mut self) {
        self.fire = false;
    }

    /// Hold a key and handle its first press. Return whether it triggered an action.
    pub fn press(&mut self, key: Key, repeat: bool) -> bool {
        let playing = self.is_playing();
        let handled = !repeat && self.act(key);
        if playing && self.is_playing() {
            self.keys.insert(key);
        } else {
            self.clear_input();
        }
        handled
    }

    /// Release a held key.
    pub fn release(&mut self, key: Key) {
        self.keys.remove(&key);
    }

    /// Handle one newly pressed key. Return whether it triggered an action.
    fn act(&mut self, key: Key) -> bool {
        match (self.game.state(), key) {
            (_, Key::Letter('m')) => self.game.toggle_minimap(),
            (_, Key::Letter('o')) => self.game.toggle_music(),
            (state, Key::Letter('n')) if state != GameState::MainMenu => self.game.toggle_effects(),
            (GameState::Playing, Key::Escape) => self.pause(),
            (_, Key::Escape) => self.game.cancel_menu(),
            (GameState::Playing, Key::Space) => self.input.fire_pressed = true,
            (GameState::Playing, Key::Letter('e')) => self.input.interact_pressed = true,
            (GameState::Playing, Key::Digit(slot @ 1..=4)) => self.input.weapon_select = Some(slot),
            (GameState::Playing, Key::SlowerLook | Key::FasterLook) => {
                let change = if key == Key::SlowerLook { -10 } else { 10 };
                self.sensitivity = (self.sensitivity + change).clamp(10, 400);
                self.look_notice = format!("Mouse sensitivity {}%", self.sensitivity);
                self.notice_time = 2.0;
            }
            (GameState::Playing, _) => return false,
            (GameState::Defeated | GameState::Victory, Key::Enter) => self.game.restart_episode(),
            (_, Key::Up | Key::Down) if self.game.menu_count() > 0 => {
                self.game.move_menu(if key == Key::Up { -1 } else { 1 });
            }
            (_, Key::Enter | Key::Space) if self.game.menu_count() > 0 => {
                self.select(self.game.menu_selection());
            }
            (GameState::MainMenu, Key::Letter(letter)) => return self.game.menu_hotkey(letter),
            _ => return false,
        }
        true
    }

    /// Drop held controls and pending input when switching between play and menus.
    fn clear_input(&mut self) {
        self.input = InputState::default();
        self.keys.clear();
        self.fire = false;
        self.accumulator = 0.0;
    }

    /// Pause and drop input captured before focus was lost.
    pub fn pause(&mut self) {
        self.game.pause();
        self.clear_input();
    }

    /// Turn by a signed horizontal mouse movement in pixels.
    pub fn look(&mut self, pixels: f32) {
        if self.is_playing() {
            self.input.look_delta += pixels * LOOK_SPEED * f32::from(self.sensitivity) / 100.0;
        }
    }

    /// Confirmation text while the mouse sensitivity adjustment is visible.
    #[must_use]
    pub fn look_notice(&self) -> Option<&str> {
        (self.notice_time > 0.0).then_some(self.look_notice.as_str())
    }

    /// Advance the preview or fixed-step simulation and its audio by one display frame.
    pub fn frame(&mut self, dt: f32) {
        let dt = dt.clamp(0.0, 0.1);
        self.notice_time = (self.notice_time - dt).max(0.0);
        self.input.hold_keys(|key| self.keys.contains(&key));
        self.input.fire |= self.fire;
        self.game.update_preview(dt);
        self.play_sounds();

        if self.is_playing() {
            self.accumulator += dt;
            let mut steps = 0;
            while self.accumulator >= STEP && steps < MAX_STEPS && self.is_playing() {
                self.game.update(STEP, &mut self.input);
                self.play_sounds();
                self.accumulator -= STEP;
                steps += 1;
            }
            if steps == MAX_STEPS {
                self.accumulator = 0.0;
            }
        }
        if self.is_playing() {
            // Show mouse movement now, even between simulation steps.
            self.game.turn(std::mem::take(&mut self.input.look_delta));
        } else {
            self.clear_input();
        }
        self.menu_data.update(&mut self.game, &self.store);
        self.audio.update(&self.game);
    }

    /// Consume every gameplay notification, even with no audio output available.
    fn play_sounds(&mut self) {
        let weapon = self.game.weapon().current;
        let enabled = self.game.audio_settings().effects;
        for event in self.game.events.drain(..) {
            if let Some(sound) = sound_effect(event, weapon).filter(|_| enabled) {
                self.audio.play(sound);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, io, path::Path};

    use welf_assets::audio::Sound;

    use super::*;
    use crate::math::normalize_angle;
    use crate::storage::Slot;

    struct EmptyStore;

    impl Store for EmptyStore {
        fn read(&self, _slot: Slot) -> io::Result<Option<String>> {
            Ok(None)
        }

        fn write(&self, _slot: Slot, _value: &str) -> io::Result<()> {
            Ok(())
        }
    }

    /// Device that records what the game plays.
    #[derive(Default)]
    struct Recorder {
        music: usize,
        effects: RefCell<Vec<Vec<f32>>>,
        gains: (f32, f32),
    }

    impl AudioDevice for Recorder {
        type Clip = Vec<f32>;

        fn clip(&self, samples: Vec<f32>) -> Option<Self::Clip> {
            Some(samples)
        }

        fn play_music(&mut self, _clip: Self::Clip) {
            self.music += 1;
        }

        fn play_effect(&self, clip: &Self::Clip) {
            self.effects.borrow_mut().push(clip.clone());
        }

        fn set_gains(&mut self, music: f32, effects: f32) {
            self.gains = (music, effects);
        }
    }

    /// Open the first level through the menus.
    fn playing(device: Option<Recorder>) -> Session<EmptyStore, Recorder> {
        let (data, archive) =
            welf_assets::read_resources(Path::new("../../web/resources")).unwrap();
        let mut session = Session::new(data, archive, EmptyStore, device);
        for _ in 0..5 {
            assert!(!session.is_playing());
            assert!(session.menu_view().is_some());
            assert!(session.press(Key::Enter, false));
        }
        assert!(session.is_playing());
        assert_eq!(session.menu_view(), None);
        session
    }

    #[test]
    #[ignore = "requires registered WL6 files in web/resources/"]
    fn signed_mouse_turns_show_in_short_frames_and_apply_once() {
        let mut session = playing(None);
        let heading = session.game.player().angle;
        let turned = |session: &Session<EmptyStore, Recorder>, radians: f32| {
            (session.game.player().angle - normalize_angle(heading + radians)).abs() < 1e-5
        };
        session.look(80.0);
        assert!(turned(&session, 0.0));
        session.frame(STEP / 2.0);
        assert!(turned(&session, 0.2));
        session.frame(STEP);
        assert!(turned(&session, 0.2));

        assert!(session.press(Key::SlowerLook, false));
        assert_eq!(session.look_notice(), Some("Mouse sensitivity 90%"));
        session.look(-80.0);
        session.frame(STEP * 2.0);
        assert!(turned(&session, 0.02));

        session.pause();
        session.look(80.0);
        session.frame(STEP);
        assert!(turned(&session, 0.02));
    }

    #[test]
    #[ignore = "requires registered WL6 files in web/resources/"]
    fn held_input_ends_with_play_and_clicks_fire_or_resume() {
        let mut session = playing(None);
        session.click(None);
        session.press(Key::Letter('w'), false);
        assert!(session.fire && session.keys.contains(&Key::Letter('w')));
        assert!(session.press(Key::Escape, false));
        assert_eq!(session.game.state(), GameState::Paused);
        assert!(!session.fire && session.keys.is_empty());

        session.click(None);
        assert!(session.is_playing() && !session.fire);
        assert!(!session.press(Key::Letter('w'), true), "a repeat only holds the key");
        assert!(session.keys.contains(&Key::Letter('w')));
        session.release(Key::Letter('w'));
        assert!(session.keys.is_empty());
        session.click(None);
        session.release_click();
        assert!(!session.fire && session.input.fire_pressed);
    }

    #[test]
    #[ignore = "requires registered WL6 files in web/resources/"]
    fn mixer_plays_each_cue_once_and_follows_the_preferences() {
        let mut session = playing(Some(Recorder::default()));
        let (data, archive) =
            welf_assets::read_resources(Path::new("../../web/resources")).unwrap();
        let shot = archive.effect(&data, Sound(24)).unwrap();
        assert!(session.press(Key::Space, false));
        session.release(Key::Space);
        session.frame(STEP * 2.0);
        session.frame(STEP * 2.0);
        let device = session.audio.device.as_ref().unwrap();
        assert_eq!(device.effects.borrow().iter().filter(|&clip| *clip == shot).count(), 1);
        assert_eq!((device.music, device.gains), (1, (0.45, 1.0)));

        session.press(Key::Letter('o'), false);
        session.press(Key::Letter('n'), false);
        session.frame(STEP);
        let device = session.audio.device.as_ref().unwrap();
        assert_eq!((device.music, device.gains), (1, (0.0, 0.0)));
    }
}
