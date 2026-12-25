// SPDX-FileCopyrightText: 2026 Dirk Nehring <dnehring@gmx.net>
// SPDX-License-Identifier: AGPL-3.0-only

//! Top-level game state machine and per-frame simulation.
//!
//! Menu flow mirrors `WL_MENU.C`: Main → New Game → episode →
//! difficulty → level (1-10). Keyboard (↑/↓, Enter, Esc, first-letter
//! hotkeys) and mouse selection are handled by the front end; this
//! module owns the state and transitions.

use std::sync::Arc;

use welf_assets::DataSet;

use crate::difficulty::Difficulty;
use crate::enemies::{Enemy, EnemyKind, enemy_near_door};
use crate::input::InputState;
use crate::level::Level;
use crate::levels::{LEVELS_PER_EPISODE, NUM_EPISODES, is_boss_level, load_level, next_level};
use crate::map::Cell;
use crate::math::{Vec2, clamp, normalize_angle};
use crate::pickups::{Pickup, PickupKind};
use crate::player::{Player, STRAFE_SPEED, WALK_SPEED};
use crate::weapon::{ShotOutcome, Weapon, WeaponType, resolve_shot};

mod menu;
mod save;

pub use menu::{AudioSettings, MenuCommand, MenuView, RenderScale};

/// Current screen or simulation state of a game session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GameState {
    /// Main menu (New Game, Sound, ...).
    MainMenu,
    /// Pick an episode (1-6).
    EpisodeSelect,
    /// Pick a difficulty.
    DifficultySelect,
    /// Pick a starting level within the episode (1-10).
    LevelSelect,
    /// The player can move and the simulation advances.
    Playing,
    /// The current level is frozen until play resumes.
    Paused,
    /// The completed level's results, with the destination map index.
    LevelResults(usize),
    /// The player has lost all health.
    Defeated,
    /// The player has completed the episode.
    Victory,
    /// An auxiliary menu opened from the title or pause screen.
    Menu(MenuAction),
    /// The player has confirmed the end of the session.
    Exited,
}

/// Main-menu entries, in `MainMenu` order from `WL_MENU.C`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuAction {
    /// Open the episode selector.
    NewGame,
    /// Sound settings entry.
    Sound,
    /// Controls entry.
    Control,
    /// Load Game entry.
    LoadGame,
    /// Save Game entry.
    SaveGame,
    /// View size entry.
    ChangeView,
    /// Help entry.
    ReadThis,
    /// Scores entry.
    ViewScores,
    /// Return to demo entry.
    BackToDemo,
    /// Exit entry handled by the front end.
    Quit,
}

impl MenuAction {
    /// Menu entries in display order.
    pub const ALL: [Self; 10] = [
        Self::NewGame,
        Self::Sound,
        Self::Control,
        Self::LoadGame,
        Self::SaveGame,
        Self::ChangeView,
        Self::ReadThis,
        Self::ViewScores,
        Self::BackToDemo,
        Self::Quit,
    ];

    /// Visible label for this menu entry.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::NewGame => "New Game",
            Self::Sound => "Sound",
            Self::Control => "Control",
            Self::LoadGame => "Load Game",
            Self::SaveGame => "Save Game",
            Self::ChangeView => "Change View",
            Self::ReadThis => "Read This!",
            Self::ViewScores => "View Scores",
            Self::BackToDemo => "Back to Demo",
            Self::Quit => "Quit",
        }
    }

    /// First-letter hotkey (`HandleMenu`).
    #[must_use]
    pub const fn hotkey(self) -> char {
        match self {
            Self::NewGame => 'n',
            Self::Sound => 's',
            Self::Control => 'c',
            Self::LoadGame => 'l',
            Self::SaveGame => 'v', // "Save" uses 'v' in the original (S is Sound)
            Self::ChangeView => 'h',
            Self::ReadThis => 'r',
            Self::ViewScores => 'w',
            Self::BackToDemo => 'b',
            Self::Quit => 'q',
        }
    }

    /// Find a menu entry by its case-insensitive keyboard shortcut.
    #[must_use]
    pub fn from_hotkey(c: char) -> Option<Self> {
        let c = c.to_ascii_lowercase();
        Self::ALL.iter().copied().find(|a| a.hotkey() == c)
    }
}

/// Gameplay notifications consumed by the front ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GameEvent {
    /// The player used the equipped weapon.
    Fired,
    /// An enemy finished an attack attempt, including a dog bite.
    EnemyFired(EnemyKind),
    /// An enemy began to pursue the player.
    EnemyAlerted(EnemyKind),
    /// A player attack damaged an enemy.
    EnemyHit,
    /// An enemy was defeated by a player attack.
    EnemyDefeated {
        /// Class of the defeated enemy.
        kind: EnemyKind,
        /// Random value for choosing among alternate effects.
        variation: u16,
        /// Whether the enemy was defeated on a secret level.
        secret: bool,
    },
    /// An enemy attack reduced player health.
    PlayerDamaged,
    /// A door began to open.
    DoorOpened,
    /// An open door began to close.
    DoorClosing,
    /// The player tried to open a locked door without meeting its requirement.
    DoorDenied,
    /// A switch was activated.
    SwitchPressed,
    /// A marked wall began sliding to reveal a hidden passage.
    SecretOpened,
    /// The player collected an item of the specified kind.
    Pickup(PickupKind),
    /// A level was completed and the results are ready.
    LevelComplete,
    /// The episode ended in victory.
    Victory,
    /// The player was defeated.
    Defeated,
}

/// Duration of the damage flash in seconds.
const DAMAGE_FLASH_TIME: f32 = 0.28;

/// Simulation, menu and progress for one game session.
#[derive(Debug)]
pub struct Game {
    /// Parsed resources shared by the game and renderers.
    dataset: Arc<DataSet>,
    /// Live map and entities for the selected level.
    level: Level,
    /// Zero-based map index across all episodes.
    level_index: usize,
    /// Zero-based episode containing the current level.
    episode: usize,
    /// Difficulty used when spawning enemies and applying their damage.
    difficulty: Difficulty,
    /// Equipped weapon and its current attack state.
    weapon: Weapon,
    /// Current menu or simulation state.
    state: GameState,
    /// Points earned during this run.
    score: u32,
    /// Whether the player has enabled the minimap.
    minimap_visible: bool,
    /// Selected index in the current menu screen.
    menu_selection: usize,
    /// Screen to return to when closing an auxiliary menu.
    menu_parent: GameState,
    /// Status from the last menu operation.
    menu_notice: &'static str,
    /// A requested operation requiring access to platform storage.
    menu_command: Option<MenuCommand>,
    /// Episode selected for the next new game.
    menu_episode: usize,
    /// Difficulty selected for the next new game.
    menu_difficulty: Difficulty,
    /// Whether a live run is available to resume or save.
    run_active: bool,
    /// Completed score waiting for the front end to record it.
    finished_score: Option<(u32, usize)>,
    /// Audio preferences shared by the device and keyboard controls.
    audio_settings: AudioSettings,
    /// Resolution preset applied by the front end.
    render_scale: RenderScale,
    /// Original heading to restore when leaving the rotating level preview.
    preview_angle: Option<f32>,
    /// Seconds remaining before the transient message expires.
    message_timer: f32,
    /// Text of the current transient message.
    message: Option<&'static str>,
    /// Nearby interaction prompt, if any.
    prompt: Option<&'static str>,
    /// Notifications from the latest simulation step, cleared on the next step.
    pub events: Vec<GameEvent>,
    /// Seconds simulated in the current level.
    elapsed: f32,
    /// Seconds remaining on the player damage flash.
    damage_flash_remaining: f32,
    /// Carried across levels: health/ammo/weapons survive.
    carry_health: f32,
    /// Ammunition carried into the next level.
    carry_ammo: u32,
    /// Pistol ownership carried into the next level.
    carry_has_pistol: bool,
    /// Machine gun ownership carried into the next level.
    carry_has_machinegun: bool,
    /// Chaingun ownership carried into the next level.
    carry_has_chaingun: bool,
}

impl Game {
    /// Create a game from parsed level data.
    ///
    /// # Panics
    ///
    /// Panics if the caller has removed all levels from the dataset.
    #[must_use]
    pub fn new(dataset: Arc<DataSet>) -> Self {
        let level = load_level(&dataset.levels[0], Difficulty::Medium);
        Self {
            dataset,
            level,
            level_index: 0,
            episode: 0,
            difficulty: Difficulty::Medium,
            weapon: Weapon::default(),
            state: GameState::MainMenu,
            score: 0,
            minimap_visible: false,
            menu_selection: 0,
            menu_parent: GameState::MainMenu,
            menu_notice: "",
            menu_command: None,
            menu_episode: 0,
            menu_difficulty: Difficulty::Medium,
            run_active: false,
            finished_score: None,
            audio_settings: AudioSettings::default(),
            render_scale: RenderScale::Full,
            preview_angle: None,
            message_timer: 0.0,
            message: None,
            prompt: None,
            events: Vec::new(),
            elapsed: 0.0,
            damage_flash_remaining: 0.0,
            carry_health: 100.0,
            carry_ammo: 8,
            carry_has_pistol: true,
            carry_has_machinegun: false,
            carry_has_chaingun: false,
        }
    }

    // --- Menu navigation -------------------------------------------------

    /// Current menu or simulation state.
    #[must_use]
    pub const fn state(&self) -> GameState {
        self.state
    }

    /// Zero-based selection within the active menu.
    #[must_use]
    pub const fn menu_selection(&self) -> usize {
        self.menu_selection
    }

    /// Number of selectable items in the current menu screen.
    #[must_use]
    pub const fn menu_count(&self) -> usize {
        match self.state {
            GameState::MainMenu => MenuAction::ALL.len(),
            GameState::EpisodeSelect => NUM_EPISODES,
            GameState::DifficultySelect => Difficulty::ALL.len(),
            GameState::LevelSelect => LEVELS_PER_EPISODE,
            GameState::Paused => Self::PAUSE_ENTRIES.len(),
            GameState::Menu(action) => Self::panel_count(action),
            GameState::Exited | GameState::LevelResults(_) => 1,
            _ => 0,
        }
    }

    /// Move the selection by a signed offset, wrapping at either end.
    pub const fn move_menu(&mut self, delta: isize) {
        let n = self.menu_count();
        if n == 0 {
            return;
        }
        self.menu_selection =
            ((self.menu_selection as isize + delta).rem_euclid(n as isize)) as usize;
    }

    /// Activate an entry by index when it exists in the current menu.
    pub fn menu_select(&mut self, index: usize) {
        if index < self.menu_count() {
            self.menu_selection = index;
            self.confirm_menu();
        }
    }

    /// Activate the currently selected menu entry.
    pub fn confirm_menu(&mut self) {
        self.menu_notice = "";
        match self.state {
            GameState::MainMenu => match MenuAction::ALL[self.menu_selection] {
                MenuAction::NewGame => {
                    self.menu_episode = self.episode;
                    self.menu_difficulty = self.difficulty;
                    self.state = GameState::EpisodeSelect;
                    self.menu_selection = 0;
                }
                action => self.open_panel(action),
            },
            GameState::EpisodeSelect => {
                self.menu_episode = self.menu_selection;
                self.state = GameState::DifficultySelect;
                self.menu_selection = 0;
            }
            GameState::DifficultySelect => {
                self.menu_difficulty = Difficulty::ALL[self.menu_selection];
                self.state = GameState::LevelSelect;
                self.menu_selection = 0;
            }
            GameState::LevelSelect => {
                let index = self.menu_episode * LEVELS_PER_EPISODE + self.menu_selection;
                self.difficulty = self.menu_difficulty;
                self.start(index, true);
            }
            GameState::Paused => self.confirm_pause(),
            GameState::LevelResults(next) => self.load_next_level(next),
            GameState::Menu(action) => self.confirm_panel(action),
            GameState::Exited => self.cancel_menu(),
            _ => {}
        }
    }

    /// First-letter hotkey on the main menu.
    pub fn menu_hotkey(&mut self, c: char) -> bool {
        if self.state != GameState::MainMenu {
            return false;
        }
        if let Some(action) = MenuAction::from_hotkey(c) {
            self.menu_selection = MenuAction::ALL.iter().position(|&a| a == action).unwrap_or(0);
            self.confirm_menu();
            true
        } else {
            false
        }
    }

    /// Return one menu level, resume play or leave an end-of-run screen.
    pub fn cancel_menu(&mut self) {
        self.menu_notice = "";
        match self.state {
            GameState::DifficultySelect => {
                self.state = GameState::EpisodeSelect;
                self.menu_selection = self.menu_episode;
            }
            GameState::LevelSelect => {
                self.state = GameState::DifficultySelect;
                self.menu_selection = self.menu_difficulty.index();
            }
            GameState::Paused => {
                self.resume();
            }
            GameState::LevelResults(next) => self.load_next_level(next),
            GameState::Menu(_) => {
                if let Some(angle) = self.preview_angle.take() {
                    self.level.player.angle = angle;
                }
                self.state = self.menu_parent;
                self.menu_selection = 0;
            }
            GameState::MainMenu if self.run_active => self.state = GameState::Playing,
            GameState::EpisodeSelect
            | GameState::Defeated
            | GameState::Victory
            | GameState::Exited => {
                self.state = GameState::MainMenu;
                self.menu_selection = 0;
            }
            _ => {}
        }
    }

    // --- Level lifecycle -------------------------------------------------

    /// Start a new run at `index` (fresh inventory) or continue.
    pub fn start(&mut self, index: usize, fresh_run: bool) {
        self.start_level(index, fresh_run);
    }

    /// Load a level and optionally reset the score and carried inventory.
    pub fn start_level(&mut self, index: usize, fresh_run: bool) {
        let idx = index.min(self.dataset.num_levels() - 1);
        self.level_index = idx;
        self.episode = idx / LEVELS_PER_EPISODE;
        if fresh_run {
            self.score = 0;
            self.carry_health = 100.0;
            self.carry_ammo = 8;
            self.carry_has_pistol = true;
            self.carry_has_machinegun = false;
            self.carry_has_chaingun = false;
        }
        let raw = &self.dataset.levels[idx];
        self.level = load_level(raw, self.difficulty);
        // Carry health/ammo/weapons into the new level. Keys are per-level.
        self.level.player.health = self.carry_health.min(self.level.player.max_health);
        self.level.player.ammo = self.carry_ammo;
        self.level.player.has_pistol = self.carry_has_pistol;
        self.level.player.has_machinegun = self.carry_has_machinegun;
        self.level.player.has_chaingun = self.carry_has_chaingun;
        let chosen = self.weapon.chosen;
        self.weapon = Weapon::default();
        if !fresh_run {
            self.weapon.chosen = chosen;
        }
        self.weapon.sync_ammo(self.level.player.ammo);
        self.state = GameState::Playing;
        self.run_active = true;
        self.message_timer = 0.0;
        self.message = None;
        self.prompt = None;
        self.events.clear();
        self.elapsed = 0.0;
        self.damage_flash_remaining = 0.0;
    }

    /// Advance to the next level, carrying health/ammo/weapons.
    /// Returns `true` if there is a next level; `false` = episode won.
    pub fn advance_level(&mut self) -> bool {
        self.finish_level(next_level(self.level_index))
    }

    /// Transfer the current inventory to the selected destination or finish the episode.
    fn finish_level(&mut self, next: Option<usize>) -> bool {
        if let Some(next) = next {
            self.load_next_level(next);
            self.events.push(GameEvent::LevelComplete);
            true
        } else {
            self.state = GameState::Victory;
            self.events.push(GameEvent::Victory);
            self.record_finished_run();
            false
        }
    }

    /// Finish play and wait on the results screen before loading another map.
    fn show_level_results(&mut self, next: Option<usize>) {
        if let Some(next) = next {
            self.state = GameState::LevelResults(next);
            self.menu_selection = 0;
            self.menu_notice = "";
            self.prompt = None;
            self.events.push(GameEvent::LevelComplete);
        } else {
            self.finish_level(None);
        }
    }

    /// Load the next map with the inventory from the completed one.
    fn load_next_level(&mut self, next: usize) {
        self.carry_health = self.level.player.health;
        self.carry_ammo = self.level.player.ammo;
        self.carry_has_pistol = self.level.player.has_pistol;
        self.carry_has_machinegun = self.level.player.has_machinegun;
        self.carry_has_chaingun = self.level.player.has_chaingun;
        self.start_level(next, false);
        if self.is_secret_level() {
            self.show_message("Secret level");
        }
    }

    /// Pause an active level and report whether the state changed.
    pub fn pause(&mut self) -> bool {
        if self.state == GameState::Playing {
            self.state = GameState::Paused;
            self.menu_selection = 0;
            true
        } else {
            false
        }
    }

    /// Resume a paused level and report whether the state changed.
    pub fn resume(&mut self) -> bool {
        if self.state == GameState::Paused {
            self.state = GameState::Playing;
            true
        } else {
            false
        }
    }

    /// Start the current episode from its first level with fresh inventory.
    pub fn restart_episode(&mut self) {
        let index = self.episode * LEVELS_PER_EPISODE;
        self.start(index, true);
    }

    // --- Accessors --------------------------------------------------------

    /// Zero-based index of the loaded map across all episodes.
    #[must_use]
    pub const fn level_index(&self) -> usize {
        self.level_index
    }

    /// Zero-based index of the current episode.
    #[must_use]
    pub const fn episode(&self) -> usize {
        self.episode
    }

    /// Currently selected game difficulty.
    #[must_use]
    pub const fn difficulty(&self) -> Difficulty {
        self.difficulty
    }

    /// Live player position, health and inventory.
    #[must_use]
    pub const fn player(&self) -> &Player {
        &self.level.player
    }

    /// Points earned in the current run.
    #[must_use]
    pub const fn score(&self) -> u32 {
        self.score
    }

    /// Whether to draw the local map over the playfield.
    #[must_use]
    pub const fn minimap_visible(&self) -> bool {
        self.minimap_visible
    }

    /// Toggle the map during play or while paused.
    pub const fn toggle_minimap(&mut self) {
        if matches!(self.state, GameState::Playing | GameState::Paused) {
            self.minimap_visible = !self.minimap_visible;
        }
    }

    /// Tile grid and active doors of the current level.
    #[must_use]
    pub const fn grid(&self) -> &crate::map::LevelGrid {
        &self.level.grid
    }

    /// Enemies in the current level, including defeated enemies.
    #[must_use]
    pub fn enemies(&self) -> &[Enemy] {
        &self.level.enemies
    }

    /// Collectible items in the current level, including those already taken.
    #[must_use]
    pub fn pickups(&self) -> &[Pickup] {
        &self.level.pickups
    }

    /// Current weapon selection and attack animation state.
    #[must_use]
    pub const fn weapon(&self) -> &Weapon {
        &self.weapon
    }

    /// Text for an available interaction in front of the player.
    #[must_use]
    pub const fn prompt(&self) -> Option<&'static str> {
        self.prompt
    }

    /// Current transient gameplay message.
    #[must_use]
    pub const fn message(&self) -> Option<&'static str> {
        self.message
    }

    /// Seconds before the current message expires.
    #[must_use]
    pub const fn message_timer(&self) -> f32 {
        self.message_timer
    }

    /// Seconds of simulated play in the current level.
    #[must_use]
    pub const fn elapsed(&self) -> f32 {
        self.elapsed
    }

    /// Damage flash intensity, fading from one to zero.
    #[must_use]
    pub fn damage_flash_strength(&self) -> f32 {
        self.damage_flash_remaining / DAMAGE_FLASH_TIME
    }

    /// Player health as a fraction of maximum health.
    #[must_use]
    pub fn health_fraction(&self) -> f32 {
        clamp(self.level.player.health / self.level.player.max_health, 0.0, 1.0)
    }

    /// Whether the current level is an episode's secret map.
    #[must_use]
    pub const fn is_secret_level(&self) -> bool {
        crate::levels::is_secret_level(self.level_index)
    }

    // --- Simulation -------------------------------------------------------

    /// Advance active play by `dt` seconds and consume single-frame inputs.
    pub fn update(&mut self, dt: f32, input: &mut InputState) {
        self.events.clear();
        if self.state != GameState::Playing {
            input.consume_frame();
            return;
        }
        self.elapsed += dt;
        self.damage_flash_remaining = (self.damage_flash_remaining - dt).max(0.0);
        if self.message_timer > 0.0 {
            self.message_timer -= dt;
            if self.message_timer <= 0.0 {
                self.message = None;
            }
        }

        self.level.player.angle =
            normalize_angle(self.level.player.angle + input.look_delta - input.turn * dt);

        let forward = self.level.player.facing() * (input.forward * WALK_SPEED * dt);
        let strafe = self.level.player.right() * (input.strafe * STRAFE_SPEED * dt);
        let before_move = self.level.player.position;
        self.level.player.move_by(&self.level.grid, forward);
        self.level.player.move_by(&self.level.grid, strafe);
        self.level.player.movement_speed =
            self.level.player.position.distance_to(before_move) / dt.max(f32::EPSILON);

        let player_pos = self.level.player.position;
        let enemies = &self.level.enemies;
        let closing = self.level.grid.update_doors(dt, |door| {
            let cx = door.x as f32 + 0.5;
            let cy = door.y as f32 + 0.5;
            let near_player = (player_pos.x - cx).abs() < 1.1 && (player_pos.y - cy).abs() < 1.1;
            near_player || enemies.iter().any(|e| e.is_alive() && enemy_near_door(e, door))
        });
        self.events.extend(std::iter::repeat_n(GameEvent::DoorClosing, closing));
        self.level.grid.update_wall_slide(dt, |x, y| actors_occupy_tile(player_pos, enemies, x, y));

        let used_secret = input.interact_pressed && self.interact_with_secret();
        if !used_secret && (input.interact_pressed || input.fire_pressed) {
            // The original opens doors on the *use* key (E); firing
            // also opens them only when a door/switch is directly in
            // the facing sector (Cmd_Use). Plain firing against walls
            // or enemies must not trigger doors behind them.
            let door_in_reach = self.use_target().is_some();
            if input.interact_pressed || door_in_reach {
                self.handle_interact();
            }
        }

        if self.state != GameState::Playing {
            input.consume_frame();
            return;
        }

        self.update_weapon(dt, input);
        self.update_enemies(dt);
        self.collect_pickups();

        // Boss levels have no exit door: killing every boss wins.
        if is_boss_level(self.level_index)
            && self.state == GameState::Playing
            && self.level.enemies.iter().any(|e| e.kind.is_boss())
            && self.level.enemies.iter().all(|e| !e.kind.is_boss() || !e.is_alive())
        {
            self.state = GameState::Victory;
            self.events.push(GameEvent::Victory);
        }
        if matches!(self.state, GameState::Defeated | GameState::Victory) {
            self.record_finished_run();
        }

        self.prompt = self.compute_prompt();
        input.consume_frame();
    }

    /// Handle weapon selection, cooldown and trigger input.
    fn update_weapon(&mut self, dt: f32, input: &InputState) {
        if let Some(slot) = input.weapon_select {
            let kind = match slot {
                2 => WeaponType::Pistol,
                3 => WeaponType::MachineGun,
                4 => WeaponType::Chaingun,
                _ => WeaponType::Knife,
            };
            if self.weapon.select(kind, &self.level.player) {
                self.show_message(match kind {
                    WeaponType::Knife => "Knife selected",
                    WeaponType::Pistol => "Pistol selected",
                    WeaponType::MachineGun => "Machine gun selected",
                    WeaponType::Chaingun => "Chaingun selected",
                });
            }
        }

        self.weapon.update(dt);
        self.weapon.sync_ammo(self.level.player.ammo);
        if (input.fire || input.fire_pressed)
            && self.weapon.is_ready()
            && self.weapon.try_fire(&mut self.level.player)
        {
            self.events.push(GameEvent::Fired);
            if self.weapon.current.uses_ammo() {
                let origin = self.level.player.position;
                for enemy in &mut self.level.enemies {
                    if enemy.hear_shot(origin) {
                        self.events.push(GameEvent::EnemyAlerted(enemy.kind));
                    }
                }
            }
            self.resolve_shot();
        }
    }

    /// Advance enemies and apply their attacks and door requests.
    fn update_enemies(&mut self, dt: f32) {
        let mut damage = Vec::new();
        for enemy in &mut self.level.enemies {
            let was_unaware = enemy.is_unaware();
            enemy.update(dt, &self.level.grid, &self.level.player, &mut damage);
            if was_unaware && !enemy.is_unaware() {
                self.events.push(GameEvent::EnemyAlerted(enemy.kind));
            }
            if enemy.attacked {
                self.events.push(GameEvent::EnemyFired(enemy.kind));
            }
            if let Some(door) = enemy.requested_door {
                self.level.grid.open_door(door);
            }
        }
        for dmg in damage {
            let dmg = self.difficulty.damage_taken(dmg);
            if dmg <= 0.0 {
                continue;
            }
            self.damage_flash_remaining = DAMAGE_FLASH_TIME;
            self.events.push(GameEvent::PlayerDamaged);
            if self.level.player.damage(dmg) {
                self.state = GameState::Defeated;
                self.events.push(GameEvent::Defeated);
            }
        }
    }

    /// Apply pickups at the player position and publish pickup events.
    fn collect_pickups(&mut self) {
        let mut collected: Vec<(&'static str, PickupKind)> = Vec::new();
        {
            let Level { player, pickups, .. } = &mut self.level;
            let player_pos = player.position;
            for pickup in pickups.iter_mut() {
                if pickup.collectible_from(player_pos) {
                    let kind = pickup.kind;
                    let message = pickup.apply(player);
                    collected.push((message, kind));
                }
            }
        }
        for (message, kind) in collected {
            self.score = self.score.saturating_add(kind.score_value());
            self.show_message(message);
            self.events.push(GameEvent::Pickup(kind));
        }
        self.weapon.sync_ammo(self.level.player.ammo);
    }

    /// Apply the current attack to the closest enemy intersecting its path.
    fn resolve_shot(&mut self) {
        let origin = self.level.player.position;
        let dir = self.level.player.facing();
        let weapon = self.weapon.current;
        let outcome = resolve_shot(&self.level.grid, origin, dir, &self.level.enemies, weapon);
        if let ShotOutcome::Hit { enemy, .. } = outcome {
            self.events.push(GameEvent::EnemyHit);
            let secret = self.is_secret_level();
            let target = &mut self.level.enemies[enemy];
            if target.take_damage(weapon.damage()) {
                self.score = self.score.saturating_add(target.kind.score_value());
                self.events.push(GameEvent::EnemyDefeated {
                    kind: target.kind,
                    variation: target.death_voice_roll(),
                    secret,
                });
            }
        }
    }

    /// The tile `Cmd_Use` would inspect: the single neighbouring tile
    /// in the cardinal sector the player faces (8 sectors of 45°),
    /// falling back to the player's own tile while standing inside a
    /// door or on a switch. `None` when there is no door/switch there.
    fn use_target(&self) -> Option<(i32, i32)> {
        let player = self.level.player;
        let own = (player.position.x.floor() as i32, player.position.y.floor() as i32);
        if self.level.grid.door_index_at(own.0, own.1).is_some()
            || self.level.grid.switch_index_at(own.0, own.1).is_some()
        {
            return Some(own);
        }
        let sector = ((player.angle / (std::f32::consts::TAU / 8.0)).round() as i32).rem_euclid(8);
        let (dx, dy) = match sector {
            0 => (1, 0),
            1 => (1, 1),
            2 => (0, 1),
            3 => (-1, 1),
            4 => (-1, 0),
            5 => (-1, -1),
            6 => (0, -1),
            _ => (1, -1),
        };
        let (tx, ty) = (own.0 + dx, own.1 + dy);
        if self.level.grid.door_index_at(tx, ty).is_some()
            || self.level.grid.switch_index_at(tx, ty).is_some()
        {
            Some((tx, ty))
        } else {
            None
        }
    }

    /// Resolve the targeted door or switch and emit the resulting event.
    fn handle_interact(&mut self) {
        let Some((tx, ty)) = self.use_target() else {
            return;
        };
        let player = self.level.player;
        if let Some(idx) = self.level.grid.switch_index_at(tx, ty) {
            if self.level.grid.press_switch(idx) {
                self.events.push(GameEvent::SwitchPressed);
                self.show_message("Switch pressed — doors opening");
            }
            return;
        }
        if let Some(idx) = self.level.grid.door_index_at(tx, ty) {
            let door = self.level.grid.doors[idx];
            if door.offset < 1.0 {
                if door.requires_key() && !player.has_key {
                    self.events.push(GameEvent::DoorDenied);
                    self.show_message("Locked — key required");
                    return;
                }
                if door.is_exit() && !self.level.grid.is_secret_elevator_door(&door) {
                    self.level.grid.open_door(idx);
                    self.events.push(GameEvent::DoorOpened);
                    self.show_level_results(next_level(self.level_index));
                    return;
                }
                self.level.grid.open_door(idx);
                self.events.push(GameEvent::DoorOpened);
                self.show_message("Door opened");
            }
        }
    }

    /// Activate a concealed wall or the control panel in a secret elevator.
    fn interact_with_secret(&mut self) -> bool {
        let (x, y, dx, dy) = self.cardinal_aim();
        let player_pos = self.level.player.position;
        let (tx, ty) = (x + dx, y + dy);
        if self.level.grid.can_push_wall(tx, ty) {
            let enemies = &self.level.enemies;
            if self
                .level
                .grid
                .push_wall(tx, ty, (dx, dy), |x, y| actors_occupy_tile(player_pos, enemies, x, y))
            {
                self.events.push(GameEvent::SecretOpened);
                self.show_message("Secret passage opened");
            } else {
                self.show_message("The wall is blocked");
            }
            return true;
        }
        if self.aims_at_secret_elevator() {
            self.show_level_results(Some((self.episode + 1) * LEVELS_PER_EPISODE - 1));
            return true;
        }
        false
    }

    /// Return the current tile and the dominant cardinal facing step.
    fn cardinal_aim(&self) -> (i32, i32, i32, i32) {
        let player = self.level.player;
        let facing = player.facing();
        let (dx, dy) = if facing.x.abs() >= facing.y.abs() {
            (facing.x.signum() as i32, 0)
        } else {
            (0, facing.y.signum() as i32)
        };
        (player.position.x.floor() as i32, player.position.y.floor() as i32, dx, dy)
    }

    /// Check for the hidden elevator control from inside the elevator car.
    fn aims_at_secret_elevator(&self) -> bool {
        let (x, y, dx, _) = self.cardinal_aim();
        !self.is_secret_level()
            && dx != 0
            && self.level.grid.secret_elevator_at(x, y)
            && self.level.grid.cell_at(x + dx, y)
                == Some(Cell::Wall(crate::map::TextureKind::Wall(21)))
    }

    /// Describe an available interaction for the targeted door or switch.
    fn compute_prompt(&self) -> Option<&'static str> {
        let player = self.level.player;
        if self.aims_at_secret_elevator() {
            return Some("E — Take secret elevator");
        }
        let (tx, ty) = self.use_target()?;
        if let Some(idx) = self.level.grid.switch_index_at(tx, ty) {
            if !self.level.grid.switches[idx].pressed {
                return Some("E / fire — Press switch");
            }
            return None;
        }
        if let Some(idx) = self.level.grid.door_index_at(tx, ty) {
            let door = self.level.grid.doors[idx];
            if door.offset < 1.0 {
                if door.requires_key() && !player.has_key {
                    return Some("Locked — key required");
                }
                if door.is_exit() && !self.level.grid.is_secret_elevator_door(&door) {
                    return Some("E / fire — Leave through the exit");
                }
                return Some("E / fire — Open door");
            }
            return None;
        }
        None
    }

    /// Display a transient message and restart its display timer.
    const fn show_message(&mut self, message: &'static str) {
        self.message = Some(message);
        self.message_timer = 2.2;
    }
}

/// Check whether the player or a living enemy overlaps the proposed wall tile.
fn actors_occupy_tile(player: Vec2, enemies: &[Enemy], x: i32, y: i32) -> bool {
    let overlaps = |position: Vec2, radius: f32| {
        let dx = (position.x - (x as f32 + 0.5)).abs();
        let dy = (position.y - (y as f32 + 0.5)).abs();
        dx < 0.5 + radius && dy < 0.5 + radius
    };
    overlaps(player, crate::player::RADIUS)
        || enemies
            .iter()
            .any(|enemy| enemy.is_alive() && overlaps(enemy.position, crate::enemies::ENEMY_RADIUS))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::enemies::EnemyKind;
    use crate::input::InputState;
    use crate::math::Vec2;

    fn dataset() -> Arc<DataSet> {
        Arc::new(
            DataSet::read_from(Path::new("../../web/resources"))
                .expect("read registered WL6 resources"),
        )
    }

    fn playing_game() -> Game {
        let mut game = Game::new(dataset());
        game.start(0, true);
        game
    }

    #[test]
    #[ignore = "requires registered WL6 files in web/resources/"]
    fn save_round_trip_preserves_the_run_and_rejects_a_corrupt_slot() {
        let mut game = playing_game();
        game.level.player.position = Vec2::new(13.5, 54.5);
        game.level.player.angle = 3.0 * std::f32::consts::FRAC_PI_2;
        game.level.player.health = 58.0;
        game.level.player.ammo = 24;
        game.level.pickups[0].taken = true;
        game.level.enemies[0].take_damage(4.0);
        game.score = 500;
        game.update(1.0 / 60.0, &mut InputState::interact());
        game.update(0.425, &mut InputState::default());
        assert!(game.pause());
        let save = game.save_game().unwrap();
        let player = *game.player();
        let enemy = game.enemies()[0].clone();
        let wall = game.grid().sliding_wall();
        assert!(wall.is_some());

        game.start(1, true);
        game.load_game(&save).unwrap();
        assert_eq!(game.state(), GameState::Playing);
        assert_eq!(game.level_index(), 0);
        assert_eq!(*game.player(), player);
        assert_eq!(game.enemies()[0], enemy);
        assert_eq!(game.grid().sliding_wall(), wall);
        assert!(game.pickups()[0].taken);
        assert_eq!(game.score(), 500);

        let mut damaged: serde_json::Value = serde_json::from_str(&save).unwrap();
        damaged["level_index"] = 1000.into();
        assert!(game.load_game(&damaged.to_string()).is_err());
        assert_eq!(*game.player(), player);
        assert_eq!(game.level_index(), 0);
    }

    #[test]
    #[ignore = "requires registered WL6 files in web/resources/"]
    fn finished_run_is_queued_for_the_score_table_once() {
        let mut game = playing_game();
        game.score = 750;
        assert!(!game.finish_level(None));
        assert_eq!(game.take_finished_score(), Some((750, 0)));
        assert_eq!(game.take_finished_score(), None);
        assert!(!game.has_active_run());
        assert!(game.save_game().is_err());
    }

    #[test]
    #[ignore = "requires registered WL6 files in web/resources/"]
    fn menu_actions_open_panels_and_apply_settings() {
        let mut game = Game::new(dataset());
        for action in MenuAction::ALL.into_iter().skip(1) {
            assert!(game.menu_hotkey(action.hotkey()));
            assert_eq!(game.state(), GameState::Menu(action));
            assert_eq!(game.menu_view("").entries.len(), game.menu_count());
            game.cancel_menu();
            assert_eq!(game.state(), GameState::MainMenu);
        }

        assert!(game.menu_hotkey('s'));
        game.menu_select(0);
        game.menu_select(1);
        game.menu_select(3);
        assert_eq!(
            game.audio_settings(),
            AudioSettings { volume: 110, music: false, effects: false }
        );
        game.cancel_menu();
        assert!(game.menu_hotkey('h'));
        game.menu_select(1);
        assert_eq!(game.render_scale(), RenderScale::Balanced);
        game.cancel_menu();
        assert!(game.menu_hotkey('q'));
        game.confirm_menu();
        assert_eq!(game.state(), GameState::Exited);
    }

    #[test]
    #[ignore = "requires registered WL6 files in web/resources/"]
    fn use_opens_a_secret_wall_and_clearance_tracks_the_slide() {
        let mut game = playing_game();
        game.level.enemies.clear();
        game.level.player.position = Vec2::new(13.5, 54.5);
        game.level.player.angle = 3.0 * std::f32::consts::FRAC_PI_2;
        let origin = game.player().position;
        let north = Vec2::new(0.0, -1.0);
        let ray = |game: &Game| crate::raycast::cast_ray(game.grid(), origin, north).unwrap();
        assert_eq!(ray(&game).distance, 0.5);

        game.update(1.0 / 60.0, &mut InputState { fire_pressed: true, ..Default::default() });
        assert!(!game.events.contains(&GameEvent::SecretOpened));
        game.update(1.0 / 60.0, &mut InputState::interact());
        assert!(game.events.contains(&GameEvent::SecretOpened));
        assert!(game.grid().is_blocking(13, 53));

        game.update(0.425, &mut InputState::default());
        assert!((ray(&game).distance - 1.0).abs() < 1e-5);
        game.update(1.3, &mut InputState::default());
        assert!(!game.grid().is_blocking(13, 53));
        assert!(!game.grid().is_blocking(13, 52));
        assert!(game.grid().is_blocking(13, 51));
        assert_eq!(ray(&game).distance, 2.5);
    }

    #[test]
    #[ignore = "requires registered WL6 files in web/resources/"]
    fn hidden_elevator_door_opens_then_its_panel_takes_you_to_the_secret_level() {
        let mut game = playing_game();
        game.level.enemies.clear();
        game.level.player.position = Vec2::new(12.5, 51.5);
        game.level.player.angle = std::f32::consts::PI;
        game.level.player.ammo = 24;
        game.update(1.0 / 60.0, &mut InputState::interact());
        assert_eq!(game.level_index(), 0);
        assert!(game.events.contains(&GameEvent::DoorOpened));
        game.update(0.6, &mut InputState::default());
        for _ in 0..34 {
            game.update(1.0 / 60.0, &mut InputState::forward());
        }
        assert!(game.player().position.x < 11.0);
        assert_eq!(game.prompt(), Some("E — Take secret elevator"));
        game.update(1.0 / 60.0, &mut InputState::interact());
        assert_eq!(game.state(), GameState::LevelResults(9));
        assert_eq!(game.level_index(), 0);
        assert_eq!(crate::audio::music_track(&game), welf_assets::audio::RESULTS_TRACK);
        game.confirm_menu();
        assert_eq!(game.level_index(), 9);
        assert_eq!(game.player().ammo, 24);
        assert!(game.advance_level());
        assert_eq!(game.level_index(), 1);
    }

    #[test]
    #[ignore = "requires registered WL6 files in web/resources/"]
    fn every_episode_has_a_working_secret_elevator() {
        let data = dataset();
        let mut game = Game::new(Arc::clone(&data));
        for episode in 0..NUM_EPISODES {
            let first = episode * LEVELS_PER_EPISODE;
            let hidden = first + LEVELS_PER_EPISODE - 1;
            let (level, position, angle) = data.levels[first..hidden]
                .iter()
                .find_map(|level| {
                    level.tiles.iter().enumerate().filter(|&(_, &tile)| tile == 107).find_map(
                        |(index, _)| {
                            let x = index % 64;
                            let position = Vec2::new(x as f32 + 0.5, (index / 64) as f32 + 0.5);
                            let angle = if x > 0 && level.tiles[index - 1] == 21 {
                                std::f32::consts::PI
                            } else if x < 63 && level.tiles[index + 1] == 21 {
                                0.0
                            } else {
                                return None;
                            };
                            Some((level.index, position, angle))
                        },
                    )
                })
                .expect("a secret elevator in each episode");
            game.start(level, true);
            game.level.player.position = position;
            game.level.player.angle = angle;
            game.update(1.0 / 60.0, &mut InputState::interact());
            assert_eq!(game.state(), GameState::LevelResults(hidden));
            game.confirm_menu();
            assert!(game.is_secret_level());
            assert_eq!(game.level_index(), hidden);
            if episode == 5 {
                assert_eq!(crate::audio::music_track(&game), 15);
            }
        }
    }

    #[test]
    #[ignore = "requires registered WL6 files in web/resources/"]
    fn dog_barks_only_when_it_starts_pursuit() {
        let mut game = playing_game();
        game.level.enemies = vec![Enemy::new(
            EnemyKind::Dog,
            Difficulty::Medium,
            game.player().position + Vec2::new(0.25, 0.0),
        )];
        game.update(1.0 / 60.0, &mut InputState::default());
        let bark = GameEvent::EnemyAlerted(EnemyKind::Dog);
        assert!(game.events.contains(&bark));
        assert_eq!(crate::audio::sound_effect(bark, WeaponType::Pistol).unwrap().0, 41);
        game.update(1.0 / 60.0, &mut InputState::default());
        assert!(!game.events.contains(&bark));
    }

    #[test]
    #[ignore = "requires registered WL6 files in web/resources/"]
    fn menu_flow_new_game() {
        let mut game = Game::new(dataset());
        assert_eq!(game.state(), GameState::MainMenu);
        game.menu_select(0); // New Game
        assert_eq!(game.state(), GameState::EpisodeSelect);
        game.menu_select(1); // episode 2
        assert_eq!(game.state(), GameState::DifficultySelect);
        game.menu_select(3); // hard
        assert_eq!(game.state(), GameState::LevelSelect);
        game.menu_select(2); // level 3
        assert_eq!(game.state(), GameState::Playing);
        assert_eq!(game.level_index(), 12);
        assert_eq!(game.episode(), 1);
        assert_eq!(game.difficulty(), Difficulty::Hard);
    }

    #[test]
    #[ignore = "requires registered WL6 files in web/resources/"]
    fn menu_cancel_steps_back() {
        let mut game = Game::new(dataset());
        game.menu_select(0);
        game.menu_select(0);
        assert_eq!(game.state(), GameState::DifficultySelect);
        game.cancel_menu();
        assert_eq!(game.state(), GameState::EpisodeSelect);
        game.cancel_menu();
        assert_eq!(game.state(), GameState::MainMenu);
    }

    #[test]
    #[ignore = "requires registered WL6 files in web/resources/"]
    fn menu_hotkey_new_game() {
        let mut game = Game::new(dataset());
        assert!(game.menu_hotkey('n'));
        assert_eq!(game.state(), GameState::EpisodeSelect);
    }

    #[test]
    #[ignore = "requires registered WL6 files in web/resources/"]
    fn start_resets_player_and_level() {
        let mut game = playing_game();
        game.level.player.health = 5.0;
        game.level.player.ammo = 1;
        game.restart_episode();
        assert_eq!(game.player().health, 100.0);
        assert_eq!(game.player().ammo, 8);
        assert!(game.player().has_pistol);
        assert_eq!(game.state(), GameState::Playing);
        assert!(game.enemies().iter().all(Enemy::is_alive));
        assert!(game.pickups().iter().all(|p| !p.taken));
    }

    #[test]
    #[ignore = "requires registered WL6 files in web/resources/"]
    fn pause_freezes_simulation() {
        let mut game = playing_game();
        let before = game.player().position;
        assert!(game.pause());
        let mut input = InputState::forward();
        game.update(0.5, &mut input);
        assert_eq!(game.player().position, before);
        assert!(game.resume());
        assert_eq!(game.state(), GameState::Playing);
    }

    #[test]
    #[ignore = "requires registered WL6 files in web/resources/"]
    fn opening_level_sentry_pursues_gunfire_around_the_corner_and_attacks() {
        let mut game = playing_game();
        let sentry_start = Vec2::new(39.5, 61.5);
        let sentry =
            game.enemies().iter().position(|enemy| enemy.position == sentry_start).unwrap();
        game.level.player.position = Vec2::new(35.5, 57.5);
        assert!(!crate::raycast::line_of_sight(game.grid(), sentry_start, game.player().position));
        let mut shot = InputState { fire_pressed: true, ..InputState::default() };
        game.update(1.0 / 60.0, &mut shot);
        assert_eq!(game.enemies()[sentry].state, crate::enemies::EnemyState::Alert);
        assert_eq!(game.player().health, 100.0);

        let mut idle = InputState::default();
        let mut attacked = false;
        for _ in 0..300 {
            game.update(1.0 / 60.0, &mut idle);
            attacked |= game.enemies()[sentry].state == crate::enemies::EnemyState::Rearm;
            if attacked {
                break;
            }
        }
        assert!(game.enemies()[sentry].position.distance_to(sentry_start) > 1.0);
        assert!(attacked);
        assert!(game.player().health < 100.0);
        assert!(game.damage_flash_strength() > 0.9);
        game.level.enemies.clear();
        game.update(0.3, &mut idle);
        assert!(game.damage_flash_strength() <= f32::EPSILON);
    }

    #[test]
    #[ignore = "requires registered WL6 files in web/resources/"]
    fn pursuing_guard_opens_a_plain_door_but_waits_at_a_locked_door() {
        for (row, opens) in [("#..D......#", true), ("#..K......#", false)] {
            let mut game = playing_game();
            game.level.grid = crate::map::LevelGrid::parse(&["###########", row, "###########"]);
            game.level.player.position = Vec2::new(9.5, 1.5);
            game.level.enemies =
                vec![Enemy::new(EnemyKind::Guard, Difficulty::Medium, Vec2::new(1.5, 1.5))];
            game.level.enemies[0].hear_shot(game.level.player.position);
            game.level.pickups.clear();

            let mut idle = InputState::default();
            for _ in 0..480 {
                game.update(1.0 / 60.0, &mut idle);
            }
            assert_eq!(game.grid().doors[0].offset > 0.0, opens);
            assert_eq!(game.enemies()[0].position.x > 3.5, opens);
            assert_eq!(game.player().health < 100.0, opens);
        }
    }

    #[test]
    #[ignore = "requires registered WL6 files in web/resources/"]
    fn locked_door_requires_key() {
        let mut game = Game::new(dataset());
        game.start(2, true); // Map3 has a key-locked door
        let key_door = game.grid().doors.iter().find(|d| d.requires_key()).expect("key door");
        game.level.player.position = Vec2::new(key_door.x as f32 - 0.5, key_door.y as f32 + 0.5);
        game.level.player.angle = 0.0;
        let mut input = InputState::interact();
        game.update(0.016, &mut input);
        assert!(game.events.contains(&GameEvent::DoorDenied));
        game.level.player.has_key = true;
        let mut input = InputState::interact();
        game.update(0.016, &mut input);
        assert!(game.events.contains(&GameEvent::DoorOpened));
        assert_eq!(game.state(), GameState::Playing);
    }

    fn plain_door_pos(game: &Game) -> (u32, u32) {
        game.grid()
            .doors
            .iter()
            .find(|d| !d.requires_key() && !d.is_exit())
            .map_or((0, 0), |d| (d.x, d.y))
    }

    #[test]
    #[ignore = "requires registered WL6 files in web/resources/"]
    fn fire_pressed_opens_door_like_use_key() {
        // In the original, firing at a door in the facing sector
        // opens it (Cmd_Use runs on bt_attack edge too). E also works.
        let mut game = Game::new(dataset());
        game.start(0, true);
        let (dx, dy) = plain_door_pos(&game);
        assert_ne!((dx, dy), (0, 0));
        game.level.player.position = Vec2::new(dx as f32 - 0.5, dy as f32 + 0.5);
        game.level.player.angle = 0.0;
        let mut input = InputState { fire: true, fire_pressed: true, ..InputState::default() };
        game.update(0.016, &mut input);
        assert!(game.events.contains(&GameEvent::DoorOpened));
        assert!(
            game.grid().doors[game.grid().door_index_at(dx as i32, dy as i32).unwrap()].opening
        );
    }

    #[test]
    #[ignore = "requires registered WL6 files in web/resources/"]
    fn fire_held_without_press_does_not_open_door() {
        // Holding fire must not re-open an already-open door or
        // trigger doors after the initial press (edge-triggered).
        let mut game = Game::new(dataset());
        game.start(0, true);
        let (dx, dy) = plain_door_pos(&game);
        assert_ne!((dx, dy), (0, 0));
        game.level.player.position = Vec2::new(dx as f32 - 0.5, dy as f32 + 0.5);
        game.level.player.angle = 0.0;
        let mut input = InputState { fire: true, ..InputState::default() };
        game.update(0.016, &mut input);
        assert!(!game.events.contains(&GameEvent::DoorOpened));
    }

    #[test]
    #[ignore = "requires registered WL6 files in web/resources/"]
    fn exit_advances_to_next_level() {
        let mut game = Game::new(dataset());
        game.start(0, true);
        let exit = game.grid().doors.iter().find(|d| d.is_exit()).expect("exit door");
        game.level.player.position = Vec2::new(exit.x as f32 - 0.5, exit.y as f32 + 0.5);
        game.level.player.angle = 0.0;
        let mut input = InputState::interact();
        game.update(0.016, &mut input);
        assert_eq!(game.state(), GameState::LevelResults(1));
        assert_eq!(game.level_index(), 0);
        assert!(game.events.contains(&GameEvent::LevelComplete));
        game.confirm_menu();
        assert_eq!(game.level_index(), 1);
        assert_eq!(game.state(), GameState::Playing);
    }

    #[test]
    #[ignore = "requires registered WL6 files in web/resources/"]
    fn carry_over_health_and_weapons_between_levels() {
        let mut game = Game::new(dataset());
        game.start(2, true);
        game.level.player.health = 55.0;
        game.level.player.has_pistol = true;
        game.level.player.has_machinegun = true;
        game.level.player.ammo = 30;
        assert!(game.advance_level());
        assert_eq!(game.level_index(), 3);
        assert_eq!(game.player().health, 55.0);
        assert!(game.player().has_pistol);
        assert!(game.player().has_machinegun);
        assert_eq!(game.player().ammo, 30);
        assert!(!game.player().has_key, "keys are per-level");
    }

    #[test]
    #[ignore = "requires registered WL6 files in web/resources/"]
    fn firing_defeats_guard_and_scores_points() {
        let mut game = playing_game();
        let guard = game.level.enemies.iter_mut().find(|e| e.kind == EnemyKind::Guard).unwrap();
        guard.position = Vec2::new(31.5, 57.5);
        guard.health = 10.0;
        game.level.player.position = Vec2::new(29.5, 57.5);
        game.level.player.angle = 0.0;
        game.level.player.has_pistol = true;
        game.level.player.ammo = 10;
        game.weapon.current = crate::weapon::WeaponType::Pistol;
        let mut input = InputState::fire();
        game.update(0.016, &mut input);
        assert!(game.events.contains(&GameEvent::Fired));
        assert!(
            game.events.iter().any(|event| matches!(
                event,
                GameEvent::EnemyDefeated { kind: EnemyKind::Guard, .. }
            ))
        );
        assert_eq!(game.score(), EnemyKind::Guard.score_value());
        assert!(game.advance_level());
        assert_eq!(game.score(), EnemyKind::Guard.score_value());
        game.restart_episode();
        assert_eq!(game.score(), 0);
    }
}
