// SPDX-FileCopyrightText: 2026 Dirk Nehring <dnehring@gmx.net>
// SPDX-License-Identifier: AGPL-3.0-only

//! Shared menu panels, options and platform requests.

use super::{Game, GameState, MenuAction};
use crate::difficulty::Difficulty;
use crate::levels::{EPISODE_NAMES, LEVELS_PER_EPISODE};
use crate::math::normalize_angle;

/// Game version shown on the start screen, taken from the workspace manifest.
const VERSION: &str =
    concat!("Version ", env!("CARGO_PKG_VERSION_MAJOR"), ".", env!("CARGO_PKG_VERSION_MINOR"));

/// Output preferences shared by the device and the menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AudioSettings {
    /// Master output percentage, from 0 to 200.
    pub volume: u16,
    /// Whether background music plays.
    pub music: bool,
    /// Whether sound effects play.
    pub effects: bool,
}

impl Default for AudioSettings {
    fn default() -> Self {
        Self { volume: 100, music: true, effects: true }
    }
}

impl AudioSettings {
    /// Linear output gain for background music.
    #[must_use]
    pub const fn music_gain(self) -> f32 {
        if self.music { self.volume as f32 * 0.0045 } else { 0.0 }
    }

    /// Linear output gain for sound effects.
    #[must_use]
    pub const fn effects_gain(self) -> f32 {
        if self.effects { self.volume as f32 / 100.0 } else { 0.0 }
    }
}

/// Render resolution relative to the available display pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenderScale {
    /// Render at the full display resolution.
    Full,
    /// Render at three quarters of the display resolution.
    Balanced,
    /// Render at half the display resolution.
    Pixel,
}

impl RenderScale {
    /// Available presets in menu order.
    const ALL: [Self; 3] = [Self::Full, Self::Balanced, Self::Pixel];

    /// Size of one render axis as a percentage of the display size.
    #[must_use]
    pub const fn percent(self) -> u32 {
        match self {
            Self::Full => 100,
            Self::Balanced => 75,
            Self::Pixel => 50,
        }
    }

    /// Visible preset name.
    const fn label(self) -> &'static str {
        match self {
            Self::Full => "Full resolution",
            Self::Balanced => "Balanced",
            Self::Pixel => "Pixel mode",
        }
    }
}

/// A menu action that needs access to a platform's local storage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuCommand {
    /// Save this run in the local slot.
    Save,
    /// Retrieve the local saved run.
    Load,
}

/// Text and choices in the currently visible menu.
#[derive(Debug, PartialEq, Eq)]
pub struct MenuView {
    /// Panel heading.
    pub title: &'static str,
    /// Instructions or status information.
    pub body: String,
    /// Visible keyboard guidance.
    pub hint: &'static str,
    /// Entry labels in display and navigation order.
    pub entries: Vec<String>,
    /// Index of the highlighted entry.
    pub selected: usize,
}

impl Game {
    /// Selectable entries on the pause screen.
    pub(super) const PAUSE_ENTRIES: [&'static str; 6] =
        ["Resume", "Save Game", "Load Game", "Sound", "Change View", "Start Menu"];

    /// Navigate to a settings, help, preview or storage panel.
    pub(super) const fn open_panel(&mut self, action: MenuAction) {
        self.menu_parent = self.state;
        self.state = GameState::Menu(action);
        self.menu_selection = 0;
        if matches!(action, MenuAction::BackToDemo) {
            self.preview_angle = Some(self.level.player.angle);
        }
    }

    /// Activate a pause-menu choice.
    pub(super) fn confirm_pause(&mut self) {
        match self.menu_selection {
            0 => {
                self.resume();
            }
            1 => self.open_panel(MenuAction::SaveGame),
            2 => self.open_panel(MenuAction::LoadGame),
            3 => self.open_panel(MenuAction::Sound),
            4 => self.open_panel(MenuAction::ChangeView),
            _ => {
                self.state = GameState::MainMenu;
                self.menu_selection = 0;
            }
        }
    }

    /// Number of choices in an auxiliary panel.
    pub(super) const fn panel_count(action: MenuAction) -> usize {
        match action {
            MenuAction::Sound => 5,
            MenuAction::ChangeView => RenderScale::ALL.len() + 2,
            MenuAction::LoadGame | MenuAction::SaveGame | MenuAction::Quit => 2,
            _ => 1,
        }
    }

    /// Apply the currently selected auxiliary-menu option.
    pub(super) fn confirm_panel(&mut self, action: MenuAction) {
        match (action, self.menu_selection) {
            (MenuAction::Sound, 0) => self.toggle_music(),
            (MenuAction::Sound, 1) => self.toggle_effects(),
            (MenuAction::Sound, 2) => {
                self.set_volume(self.audio_settings.volume.saturating_sub(10));
            }
            (MenuAction::Sound, 3) => self.set_volume(self.audio_settings.volume + 10),
            (MenuAction::ChangeView, i) if i < RenderScale::ALL.len() => {
                self.render_scale = RenderScale::ALL[i];
            }
            (MenuAction::ChangeView, i) if i == RenderScale::ALL.len() => {
                self.smooth_walls = !self.smooth_walls;
            }
            (MenuAction::SaveGame, 0) => self.menu_command = Some(MenuCommand::Save),
            (MenuAction::LoadGame, 0) => self.menu_command = Some(MenuCommand::Load),
            (MenuAction::Quit, 0) => {
                self.state = GameState::Exited;
                self.run_active = false;
                self.menu_selection = 0;
            }
            _ => self.cancel_menu(),
        }
    }

    /// Audio settings for the current session.
    #[must_use]
    pub const fn audio_settings(&self) -> AudioSettings {
        self.audio_settings
    }

    /// Change the master output percentage.
    pub const fn set_volume(&mut self, percent: u16) {
        self.audio_settings.volume = if percent > 200 { 200 } else { percent };
    }

    /// Toggle background music for this session.
    pub const fn toggle_music(&mut self) {
        self.audio_settings.music = !self.audio_settings.music;
    }

    /// Toggle sound effects for this session.
    pub const fn toggle_effects(&mut self) {
        self.audio_settings.effects = !self.audio_settings.effects;
    }

    /// View resolution preset selected in the menu.
    #[must_use]
    pub const fn render_scale(&self) -> RenderScale {
        self.render_scale
    }

    /// Whether walls and doors use smoothed textures for the current session.
    #[must_use]
    pub const fn smooth_walls(&self) -> bool {
        self.smooth_walls
    }

    /// Animate the level preview without advancing play.
    pub fn update_preview(&mut self, dt: f32) {
        if self.preview_angle.is_some() {
            self.level.player.angle = normalize_angle(self.level.player.angle + 0.35 * dt);
        }
    }

    /// Take a request from the menu for the front end to process.
    pub const fn take_menu_command(&mut self) -> Option<MenuCommand> {
        self.menu_command.take()
    }

    /// Show feedback for a completed menu operation.
    pub const fn set_menu_notice(&mut self, notice: &'static str) {
        self.menu_notice = notice;
    }

    /// End the live run and queue a nonzero result exactly once.
    pub(super) const fn record_finished_run(&mut self) {
        if self.run_active {
            self.run_active = false;
            if self.score > 0 {
                self.finished_score = Some((self.score, self.level_index));
            }
        }
    }

    /// Take the score and final level of a completed run.
    pub const fn take_finished_score(&mut self) -> Option<(u32, usize)> {
        self.finished_score.take()
    }

    /// Text and choices for the currently visible screen.
    #[must_use]
    pub fn menu_view(&self, scores: &str) -> MenuView {
        let (title, body, entries) = match self.state {
            GameState::MainMenu => (
                "Welfenstein 3D",
                "Find a way out of the fortress. Choose a mission to begin.".into(),
                MenuAction::ALL.iter().map(|action| action.label().into()).collect(),
            ),
            GameState::EpisodeSelect => {
                ("NEW GAME", "Choose an episode.".into(), labels(&EPISODE_NAMES))
            }
            GameState::DifficultySelect => (
                "HOW TOUGH ARE YOU?",
                EPISODE_NAMES[self.menu_episode].into(),
                Difficulty::ALL.iter().map(|difficulty| difficulty.label().into()).collect(),
            ),
            GameState::LevelSelect => (
                "CHOOSE LEVEL",
                format!("{} · {}", EPISODE_NAMES[self.menu_episode], self.menu_difficulty.label()),
                self.level_labels(),
            ),
            GameState::Paused => ("PAUSED", String::new(), labels(&Self::PAUSE_ENTRIES)),
            GameState::LevelResults(_) => (
                "LEVEL COMPLETE",
                format!("Time {}s · Score {}", self.elapsed as u32, self.score),
                labels(&["Continue"]),
            ),
            GameState::Defeated => ("KILLED", format!("Score {}", self.score), Vec::new()),
            GameState::Victory => ("MISSION COMPLETE", format!("Score {}", self.score), Vec::new()),
            GameState::Menu(action) => self.panel_view(action, scores),
            GameState::Exited => ("SESSION ENDED", String::new(), labels(&["Start Menu"])),
            GameState::Playing => ("", String::new(), Vec::new()),
        };
        let hint = match self.state {
            GameState::MainMenu if self.run_active => "Up/Down choose · Enter confirm · Esc resume",
            GameState::MainMenu => "Up/Down choose · Enter confirm · Letter shortcuts",
            GameState::Paused => "Up/Down choose · Enter confirm · Esc resume",
            GameState::LevelResults(_) => "Enter or Esc to continue",
            GameState::Defeated | GameState::Victory => "Enter restart · Esc start menu",
            GameState::Playing => "",
            _ => "Up/Down choose · Enter confirm · Esc back",
        };
        let body = if self.menu_notice.is_empty() { body } else { self.menu_notice.into() };
        MenuView { title, body, hint, entries, selected: self.menu_selection }
    }

    /// Level choices for the episode selected in the new-game menu.
    fn level_labels(&self) -> Vec<String> {
        (0..LEVELS_PER_EPISODE)
            .map(|index| {
                self.dataset.level(self.menu_episode * LEVELS_PER_EPISODE + index).map_or_else(
                    || format!("Level {}", index + 1),
                    |level| format!("{} · {}", index + 1, level.name),
                )
            })
            .collect()
    }

    /// Describe a settings, help, preview or storage panel.
    fn panel_view(&self, action: MenuAction, scores: &str) -> (&'static str, String, Vec<String>) {
        let back = || labels(&["Back"]);
        let on_off = |enabled| if enabled { "on" } else { "off" };
        match action {
            MenuAction::Sound => (
                "SOUND",
                format!("Master volume {}%", self.audio_settings.volume),
                vec![
                    format!("Music {}", on_off(self.audio_settings.music)),
                    format!("Effects {}", on_off(self.audio_settings.effects)),
                    "Lower volume".into(), "Raise volume".into(), "Back".into(),
                ],
            ),
            MenuAction::ChangeView => (
                "CHANGE VIEW",
                format!("Current render scale {}%", self.render_scale.percent()),
                RenderScale::ALL.into_iter().map(|scale| scale.label().into())
                    .chain([format!("Wall smoothing {}", on_off(self.smooth_walls)), "Back".into()])
                    .collect(),
            ),
            MenuAction::Control => (
                "CONTROLS",
                "WASD move and strafe · arrows turn\nMouse looks · Left click or Space fires\nE interacts · 1–4 select weapon\nM map · O music · N effects · Esc pause\nF7/F8 lower/raise mouse sensitivity".into(),
                back(),
            ),
            MenuAction::ReadThis => (
                "FIELD GUIDE",
                "Explore the fortress and find the elevator.\nKeys open locked doors. Food restores health.\nFace a suspicious wall and press E to test it.\nUse the pause menu to save your run.".into(),
                back(),
            ),
            MenuAction::SaveGame => (
                "SAVE GAME",
                if self.run_active { "Saving replaces the local save slot." } else { "Start a game before saving." }.into(),
                labels(&["Save to local slot", "Back"]),
            ),
            MenuAction::LoadGame => (
                "LOAD GAME", "Resume the run saved on this device.".into(), labels(&["Load local save", "Back"]),
            ),
            MenuAction::ViewScores => ("HIGH SCORES", scores.into(), back()),
            MenuAction::BackToDemo => ("Welfenstein 3D", VERSION.into(), labels(&["Start Menu"])),
            MenuAction::Quit => (
                "QUIT GAME", "Any unsaved progress in the current run will be lost.".into(), labels(&["Quit", "Back"]),
            ),
            MenuAction::NewGame => ("NEW GAME", String::new(), back()),
        }
    }
}

/// Collect static menu labels as owned strings.
fn labels(entries: &[&str]) -> Vec<String> {
    entries.iter().map(|&entry| entry.into()).collect()
}
