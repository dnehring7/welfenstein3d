// SPDX-FileCopyrightText: 2026 Dirk Nehring <dnehring@gmx.net>
// SPDX-License-Identifier: AGPL-3.0-only

//! Application glue: owns the game, renderer, audio, and input state,
//! runs the requestAnimationFrame loop, and draws the HUD / menus.
//! Simulation advances on a fixed 60 Hz timestep.
//!
//! Menus mirror `WL_MENU.C`: Main → New Game → episode → difficulty →
//! level 1-10, navigable with ↑/↓ + Enter + Esc + first-letter
//! hotkeys, or by clicking the menu buttons (mouse).

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;

use wasm_bindgen::{JsCast, JsValue, closure::Closure, prelude::wasm_bindgen};
use web_sys::{
    CanvasRenderingContext2d, HtmlCanvasElement, HtmlElement, HtmlInputElement, HtmlOutputElement,
};
use welf_assets::audio::AudioArchive;
use welf_assets::{DataSet, palette_rgb};
use welf_core::audio::{music_track, sound_effect};
use welf_core::difficulty::Difficulty;
use welf_core::game::{Game, GameState, MenuAction};
use welf_core::input::InputState;
use welf_core::levels::NUM_EPISODES;
use welf_core::storage::MenuData;
use welf_core::{VIEW_HEIGHT, VIEW_WIDTH};

use crate::audio::AudioEngine;
use crate::input::{SharedApp, attach};
use crate::loader;
use crate::render::Renderer;
use crate::storage::BrowserStore;

/// DOM identifier for the accessible HUD region.
const HUD_ID: &str = "hud";
/// DOM identifier for the current status text.
const STATUS_ID: &str = "status";
/// DOM identifier for the menu overlay container.
const OVERLAY_ID: &str = "overlay";
/// DOM identifier for the menu heading.
const OVERLAY_TITLE_ID: &str = "overlay-title";
/// DOM identifier for the menu description.
const OVERLAY_BODY_ID: &str = "overlay-body";
/// DOM identifier for the active menu's control hints.
const OVERLAY_HINT_ID: &str = "overlay-hint";
/// DOM identifier for the menu entry list.
const MENU_ID: &str = "menu";
/// DOM identifier for the menu illustration.
const MENU_ART_ID: &str = "menu-art";

/// Fixed simulation timestep (60 Hz).
const STEP: f32 = 1.0 / 60.0;
/// Maximum number of fixed updates allowed in one animation frame.
const MAX_STEPS: u32 = 5;

/// Browser state shared by input listeners and the animation loop.
pub struct AppInner {
    /// Active game session and its simulation state.
    pub game: Game,
    /// Parsed maps and artwork used by the game and audio playback.
    pub dataset: Arc<DataSet>,
    /// Held controls and input accumulated since the last simulation step.
    pub input: InputState,
    /// Browser key codes currently held down.
    pub keys: HashSet<String>,
    /// Whether the canvas currently owns pointer lock.
    pub pointer_locked: bool,
    /// A deferred pointer-lock request is waiting on the next frame.
    pub lock_pending: bool,
    /// Canvas renderer used for the active session.
    pub renderer: Option<Renderer>,
    /// Canvas that receives the frame and pointer-lock requests.
    pub canvas: Option<HtmlCanvasElement>,
    /// Audio engine created after the first playback gesture.
    pub audio: Option<AudioEngine>,
    /// Origin-local storage adapter.
    store: BrowserStore,
    /// Score table and pending menu operations.
    menu_data: MenuData,
    /// Original music and effect data for the current resource set.
    pub audio_archive: AudioArchive,
    /// Timestamp of the previous animation frame in milliseconds.
    pub last_frame: f64,
    /// Unsimulated time carried over between animation frames, in seconds.
    pub accumulator: f32,
    /// Cached data-URL art for episode/difficulty pics.
    pub menu_art: Vec<String>,
    /// Last rendered menu key, to avoid rebuilding the DOM every frame.
    pub menu_key: String,
}

impl AppInner {
    /// Advance the fixed-step simulation, then refresh the frame and menus.
    pub fn tick(&mut self) {
        // A deferred pointer-lock request fired this frame; clear the
        // flag (the pointerlockchange handler clears it on success).
        self.lock_pending = false;
        let now = js_sys::Date::now();
        let dt = if self.last_frame == 0.0 {
            0.016
        } else {
            ((now - self.last_frame) / 1000.0).clamp(0.0, 0.1)
        };
        self.last_frame = now;
        self.game.update_preview(dt as f32);

        if self.game.state() == GameState::Playing {
            self.accumulator += dt as f32;
            let mut steps = 0;
            while self.accumulator >= STEP
                && steps < MAX_STEPS
                && self.game.state() == GameState::Playing
            {
                let mut input = self.input;
                self.game.update(STEP, &mut input);
                self.drain_events();
                self.input = input;
                self.accumulator -= STEP;
                steps += 1;
            }
            if self.game.state() != GameState::Playing {
                self.clear_inputs();
                if let Some(document) = web_sys::window()
                    .and_then(|window| window.document())
                    .filter(|_| self.pointer_locked)
                {
                    document.exit_pointer_lock();
                }
            }
            if steps == MAX_STEPS || self.game.state() != GameState::Playing {
                self.accumulator = 0.0;
            }
        }
        self.drain_events();

        self.menu_data.update(&mut self.game, &self.store);
        if self.game.state() != GameState::Exited {
            if let Some(renderer) = &mut self.renderer {
                renderer.fit_canvas(self.game.render_scale().percent());
                renderer.draw(&self.game);
            }
        }
        self.draw_hud();
        self.update_menu();
    }

    /// Drain gameplay notifications and start their sound effects.
    fn drain_events(&mut self) {
        if self.game.events.is_empty() {
            return;
        }
        let weapon = self.game.weapon().current;
        for event in self.game.events.drain(..) {
            if let Some((audio, sound)) = self.audio.as_mut().zip(sound_effect(event, weapon)) {
                audio.play_effect(&self.audio_archive, &self.dataset, sound);
            }
        }
    }

    /// Create and resume browser audio in response to an input gesture.
    pub fn init_audio(&mut self) {
        if self.audio.is_none() {
            if let Ok(engine) = AudioEngine::new() {
                self.audio = Some(engine);
            }
        }
        if let Some(audio) = &mut self.audio {
            audio.apply_settings(self.game.audio_settings());
            audio.resume();
        }
    }

    /// Get the 2D context used to paint browser overlays on the canvas.
    fn ctx(&self) -> Option<CanvasRenderingContext2d> {
        let canvas = self.renderer.as_ref()?.canvas();
        let ctx = canvas.get_context("2d").ok()??;
        ctx.dyn_into::<CanvasRenderingContext2d>().ok()
    }

    /// Update the accessible status text while playing.
    fn draw_hud(&mut self) {
        let Some(document) = web_sys::window().and_then(|w| w.document()) else {
            return;
        };
        let Some(hud) =
            document.get_element_by_id(HUD_ID).and_then(|el| el.dyn_into::<HtmlElement>().ok())
        else {
            return;
        };
        let playing = self.game.state() == GameState::Playing;
        hud.set_hidden(!playing);
        if !playing {
            return;
        }
        if let Some(status) = document.get_element_by_id(STATUS_ID) {
            let player = self.game.player();
            let weapon = match self.game.weapon().current {
                welf_core::weapon::WeaponType::Knife => "KNIFE",
                welf_core::weapon::WeaponType::Pistol => "PISTOL",
                welf_core::weapon::WeaponType::MachineGun => "MACHINEGUN",
                welf_core::weapon::WeaponType::Chaingun => "CHAINGUN",
            };
            let map = if self.game.minimap_visible() { "on" } else { "off" };
            let text = format!(
                "HP {:.0}/{:.0} | {weapon} AMMO {} | SCORE {} | MAP {map}",
                player.health.ceil(),
                player.max_health,
                player.ammo,
                self.game.score()
            );
            if status.text_content().as_deref() != Some(&text) {
                status.set_text_content(Some(&text));
            }
        }
        if let Some((ctx, text)) =
            self.ctx().zip(self.game.prompt().or_else(|| self.game.message()))
        {
            ctx.save();
            if let Some(canvas) = ctx.canvas() {
                let _ = ctx.scale(
                    f64::from(canvas.width()) / f64::from(VIEW_WIDTH),
                    f64::from(canvas.height()) / f64::from(VIEW_HEIGHT),
                );
            }
            ctx.set_fill_style_str("rgba(6, 12, 16, 0.72)");
            let (pw, ph) = (f64::from(VIEW_WIDTH) * 0.47, 18.0);
            let (px, py) = (
                (f64::from(VIEW_WIDTH) - pw) / 2.0,
                f64::from(VIEW_HEIGHT - welf_render::HUD_HEIGHT) - 22.0,
            );
            let () = ctx.fill_rect(px, py, pw, ph);
            ctx.set_fill_style_str("#ffd166");
            ctx.set_font("12px monospace");
            ctx.set_text_align("center");
            let _ = ctx.fill_text(text, f64::from(VIEW_WIDTH) / 2.0, py + 13.0);
            ctx.restore();
        }
    }

    /// Render the current menu state into the overlay DOM. The DOM is
    /// only rebuilt when the menu key (state + selection) changes.
    fn update_menu(&mut self) {
        let Some(document) = web_sys::window().and_then(|w| w.document()) else {
            return;
        };
        let Some(overlay) =
            document.get_element_by_id(OVERLAY_ID).and_then(|el| el.dyn_into::<HtmlElement>().ok())
        else {
            return;
        };
        if self.game.state() == GameState::Playing {
            overlay.set_hidden(true);
            self.menu_key.clear();
            return;
        }
        overlay.set_hidden(false);
        let state = self.game.state();
        let key = format!("{state:?}:{}:{}", self.game.menu_selection(), self.game.menu_episode());
        if key == self.menu_key {
            return;
        }
        self.menu_key = key;
        self.update_volume_control(&document);
        overlay.set_class_name(match state {
            GameState::MainMenu => "main-menu",
            GameState::Menu(MenuAction::BackToDemo) => "demo-menu",
            _ => "",
        });

        let view = self.game.menu_view(&self.menu_data.score_text());
        set_text(&document, OVERLAY_TITLE_ID, view.title);
        set_text(&document, OVERLAY_BODY_ID, &view.body);
        set_text(&document, OVERLAY_HINT_ID, view.hint);
        let art = match state {
            GameState::EpisodeSelect => self.menu_art.get(self.game.menu_selection()),
            GameState::DifficultySelect => {
                self.menu_art.get(NUM_EPISODES + self.game.menu_selection())
            }
            _ => None,
        };
        // Menu art (episode / difficulty pics).
        if let Some(image) = document.get_element_by_id(MENU_ART_ID) {
            if let Some(src) = art.filter(|src| !src.is_empty()) {
                image.set_attribute("src", src).ok();
                image.remove_attribute("hidden").ok();
            } else {
                image.set_attribute("hidden", "hidden").ok();
            }
        }
        // Menu buttons.
        let Some(container) =
            document.get_element_by_id(MENU_ID).and_then(|el| el.dyn_into::<HtmlElement>().ok())
        else {
            return;
        };
        container.set_inner_html("");
        let awaits_intro_audio = self.awaits_intro_audio();
        for (i, label) in view.entries.iter().enumerate() {
            let Ok(button) = document.create_element("button") else {
                return;
            };
            button.set_class_name("menu-option");
            button.set_attribute("data-index", &i.to_string()).ok();
            button.set_text_content(Some(if awaits_intro_audio { "Start" } else { label }));
            if i == self.game.menu_selection() {
                button.set_attribute("aria-pressed", "true").ok();
                let _ = button.set_attribute("class", "menu-option selected");
            }
            container.append_child(&button).ok();
        }
    }

    /// Show and synchronize the slider on screens where audio can be adjusted.
    fn update_volume_control(&self, document: &web_sys::Document) {
        let visible = matches!(
            self.game.state(),
            GameState::MainMenu | GameState::Paused | GameState::Menu(MenuAction::Sound)
        );
        if let Some(control) = document.get_element_by_id("volume-control") {
            if visible {
                let _ = control.remove_attribute("hidden");
            } else {
                let _ = control.set_attribute("hidden", "");
            }
        }
        let volume = self.game.audio_settings().volume;
        if let Some(input) = document
            .get_element_by_id("volume")
            .and_then(|el| el.dyn_into::<HtmlInputElement>().ok())
        {
            input.set_value_as_number(f64::from(volume));
        }
        if let Some(output) = document
            .get_element_by_id("volume-level")
            .and_then(|el| el.dyn_into::<HtmlOutputElement>().ok())
        {
            output.set_value(&format!("{volume}%"));
        }
    }

    /// Activate a clicked menu item and request pointer lock on entering play.
    pub fn menu_click(&mut self, index: usize) {
        let awaits_intro_audio = self.awaits_intro_audio();
        self.init_audio();
        if !awaits_intro_audio || self.audio.is_none() {
            self.game.menu_select(index);
        }
        self.finish_menu_action();
    }

    /// Browsers need a user gesture before the intro can play.
    const fn awaits_intro_audio(&self) -> bool {
        self.audio.is_none() && matches!(self.game.state(), GameState::Menu(MenuAction::BackToDemo))
    }

    /// Resolve storage requests and update the browser after a menu action.
    pub fn finish_menu_action(&mut self) {
        self.menu_data.update(&mut self.game, &self.store);
        self.menu_key.clear();
        match self.game.state() {
            GameState::Playing => {
                self.clear_inputs();
                self.request_pointer_lock();
            }
            GameState::Exited => {
                if let Some(audio) = &self.audio {
                    audio.suspend();
                }
            }
            _ => {}
        }
    }

    /// Select the music track for the current game state.
    pub fn pump_audio(&mut self) {
        if self.game.state() == GameState::Exited {
            return;
        }
        if let Some(audio) = &mut self.audio {
            audio.apply_settings(self.game.audio_settings());
            audio.play_music(&self.audio_archive, music_track(&self.game));
        }
    }

    /// Toggle the music bus in response to the keyboard shortcut.
    pub fn toggle_music_key(&mut self) {
        self.game.toggle_music();
        self.menu_key.clear();
    }

    /// Toggle the effects bus in response to the keyboard shortcut.
    pub fn toggle_sfx_key(&mut self) {
        self.game.toggle_effects();
        self.menu_key.clear();
    }
}

/// Update the text of the named element if it exists.
fn set_text(document: &web_sys::Document, id: &str, text: &str) {
    if let Some(el) = document.get_element_by_id(id) {
        let () = el.set_text_content(Some(text));
    }
}

/// Decode episode + difficulty pics to data URLs for the menu art.
fn build_menu_art(dataset: &DataSet) -> Vec<String> {
    let palette = palette_rgb();
    let mut art = Vec::new();
    for i in 0..NUM_EPISODES {
        art.push(pic_data_url(dataset, welf_assets::pics::episode(i), &palette));
    }
    for i in 0..Difficulty::ALL.len() {
        art.push(pic_data_url(dataset, welf_assets::pics::BABYMODE + i, &palette));
    }
    art
}

/// Decode a menu picture into a data URL for the browser.
fn pic_data_url(dataset: &DataSet, chunk: usize, palette: &[(u8, u8, u8)]) -> String {
    let Some(img) = dataset.pic_image(chunk, palette) else {
        return String::new();
    };
    let document = web_sys::window().and_then(|w| w.document());
    let Some(document) = document else {
        return String::new();
    };
    let Ok(canvas) = document.create_element("canvas") else {
        return String::new();
    };
    let Ok(canvas) = canvas.dyn_into::<HtmlCanvasElement>() else {
        return String::new();
    };
    canvas.set_width(img.width as u32);
    canvas.set_height(img.height as u32);
    let Ok(Some(ctx)) = canvas.get_context("2d") else {
        return String::new();
    };
    let Ok(ctx) = ctx.dyn_into::<CanvasRenderingContext2d>() else {
        return String::new();
    };
    if let Ok(image) = web_sys::ImageData::new_with_u8_clamped_array_and_sh(
        wasm_bindgen::Clamped(&img.pixels[..]),
        img.width as u32,
        img.height as u32,
    ) {
        let _ = ctx.put_image_data(&image, 0.0, 0.0);
    }
    canvas.to_data_url().unwrap_or_default()
}

/// Owns the browser game and its event loop.
#[wasm_bindgen]
pub struct App {
    /// Active browser session retained by the JavaScript wrapper.
    inner: Option<SharedApp>,
}

impl std::fmt::Debug for App {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("App").field("loaded", &self.inner.is_some()).finish()
    }
}

impl Default for App {
    fn default() -> Self {
        console_error_panic_hook::set_once();
        Self { inner: None }
    }
}

#[wasm_bindgen]
impl App {
    /// Create an app ready to load the game data.
    #[wasm_bindgen(constructor)]
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Build the game from the fetched `.WL6` byte buffers (JS
    /// fetches them with `fetch` + `arrayBuffer`, in the order
    /// MAPHEAD, GAMEMAPS, VSWAP, VGAGRAPH, VGAHEAD, VGADICT, AUDIOT and AUDIOHED).
    ///
    /// # Errors
    ///
    /// Returns an error when the files are invalid or the browser cannot start
    /// the canvas and animation loop.
    pub fn load(&mut self, buffers: Vec<JsValue>) -> Result<(), JsValue> {
        let mut bytes = Vec::with_capacity(buffers.len());
        for (i, buffer) in buffers.into_iter().enumerate() {
            let array: js_sys::Uint8Array = buffer
                .dyn_into()
                .map_err(|_| JsValue::from_str(&format!("buffer {i} is not a Uint8Array")))?;
            bytes.push(array.to_vec());
        }
        let window = web_sys::window().ok_or_else(|| JsValue::from_str("no window"))?;
        let document = window.document().ok_or_else(|| JsValue::from_str("no document"))?;
        let canvas: HtmlCanvasElement = document
            .get_element_by_id("game")
            .ok_or_else(|| JsValue::from_str("canvas #game not found"))?
            .dyn_into()
            .map_err(|_| JsValue::from_str("not a canvas"))?;

        let (dataset, audio_archive) =
            loader::parse_dataset(bytes).map_err(|e| JsValue::from_str(&e))?;
        let menu_art = build_menu_art(&dataset);
        let mut game = Game::new(Arc::clone(&dataset));
        game.menu_hotkey(MenuAction::BackToDemo.hotkey());
        let renderer =
            Renderer::new(canvas.clone(), &dataset).map_err(|e| JsValue::from_str(&e))?;
        let store = BrowserStore::open(&window);
        let menu_data = MenuData::open(&store);

        let inner = Rc::new(RefCell::new(AppInner {
            game,
            dataset,
            input: InputState::default(),
            keys: HashSet::new(),
            pointer_locked: false,
            lock_pending: false,
            renderer: Some(renderer),
            canvas: Some(canvas.clone()),
            audio: None,
            store,
            menu_data,
            audio_archive,
            last_frame: 0.0,
            accumulator: 0.0,
            menu_art,
            menu_key: String::new(),
        }));
        request_frame(&inner, &window)?;
        attach(&inner, &window, &document);
        self.inner = Some(inner);
        Ok(())
    }

    /// Toggle music playback for the running game.
    pub fn toggle_music(&mut self) {
        if let Some(inner) = &self.inner {
            inner.borrow_mut().toggle_music_key();
        }
    }

    /// Set music and sound effect volume from 0 to 200 percent.
    pub fn set_volume(&mut self, percent: f32) {
        if let Some(inner) = &self.inner {
            let mut app = inner.borrow_mut();
            if percent.is_finite() {
                app.game.set_volume(percent as u16);
                app.menu_key.clear();
                app.init_audio();
            }
        }
    }

    /// Toggle sound effect playback for the running game.
    pub fn toggle_sfx(&mut self) {
        if let Some(inner) = &self.inner {
            inner.borrow_mut().toggle_sfx_key();
        }
    }
}

/// Schedule the next animation frame and continue the update loop.
fn request_frame(shared: &SharedApp, window: &web_sys::Window) -> Result<(), JsValue> {
    let shared = Rc::clone(shared);
    let next_window = window.clone();
    let closure = Closure::once(move |_now: f64| {
        {
            let mut app = shared.borrow_mut();
            app.tick();
            app.pump_audio();
        }
        let _ = request_frame(&shared, &next_window);
    });
    window.request_animation_frame(closure.as_ref().unchecked_ref())?;
    let _ = closure.into_js_value();
    Ok(())
}
