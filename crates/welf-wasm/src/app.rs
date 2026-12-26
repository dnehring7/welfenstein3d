// SPDX-FileCopyrightText: 2026 Dirk Nehring <dnehring@gmx.net>
// SPDX-License-Identifier: AGPL-3.0-only

//! Application glue: connects the shared session to the canvas, the menu DOM,
//! pointer lock and the requestAnimationFrame loop.

use std::cell::RefCell;
use std::rc::Rc;

use js_sys::Uint8Array;
use wasm_bindgen::{JsCast, JsError, JsValue, closure::Closure, prelude::wasm_bindgen};
use web_sys::{
    CanvasRenderingContext2d, Document, HtmlCanvasElement, HtmlElement, HtmlImageElement,
    HtmlInputElement, HtmlOutputElement, ImageData, Window,
};
use welf_assets::Image;
use welf_core::game::{GameState, MenuAction, MenuView};
use welf_core::input::Key;
use welf_core::session::Session;
use welf_render::MenuArt;

use crate::audio::AudioEngine;
use crate::input::{SharedApp, attach};
use crate::render::Renderer;
use crate::storage::BrowserStore;

/// Browser state shared by input listeners and the animation loop.
pub struct AppInner {
    /// Shared game, input and audio state.
    pub session: Session<BrowserStore, AudioEngine>,
    /// Page containing the canvas and the menu.
    pub document: Document,
    /// Whether to request pointer lock on the next frame.
    pub lock_pending: bool,
    /// Canvas renderer used for the active session.
    renderer: Renderer,
    /// Timestamp of the previous animation frame in milliseconds.
    last_frame: Option<f64>,
    /// Game state presented by the previous frame.
    state: Option<GameState>,
    /// Cached data-URL art for episode/difficulty pics.
    menu_art: MenuArt<String>,
    /// Volume and menu shown in the DOM, to avoid rebuilding it every frame.
    menu: Option<(u16, MenuView)>,
}

impl AppInner {
    /// Advance the shared session, then refresh the frame and menus.
    fn tick(&mut self, now: f64) {
        let dt = self.last_frame.replace(now).map_or(0.0, |last| ((now - last) / 1000.0) as f32);
        self.session.frame(dt);
        self.update_pointer_lock();
        if self.session.game.state() != GameState::Exited {
            self.renderer.draw(&self.session.game, self.session.look_notice());
        }
        self.update_hud();
        self.update_menu();
    }

    /// Whether the page currently owns the pointer.
    pub fn pointer_locked(&self) -> bool {
        self.document.pointer_lock_element().is_some()
    }

    /// Follow changes between play and menus, and stop the audio after quitting.
    fn update_pointer_lock(&mut self) {
        let state = self.session.game.state();
        if self.state.replace(state) != Some(state) {
            self.lock_pending = state == GameState::Playing;
            if !self.lock_pending {
                self.document.exit_pointer_lock();
            }
            if let Some(audio) = self.session.audio.device.as_ref() {
                if state == GameState::Exited {
                    let _ = audio.context.suspend();
                }
            }
        }
        // Requesting pointer lock synchronously from the menu-click handler
        // throws WrongDocumentError in some browsers; an animation frame works.
        if std::mem::take(&mut self.lock_pending) && self.session.is_playing() {
            // Handle both synchronous exceptions and rejected promises.
            let _ = js_sys::Function::new_no_args(
                "try { const p = this.requestPointerLock(); \
                 if (p && p.catch) p.catch(() => {}); } catch (e) {}",
            )
            .call0(self.renderer.canvas());
        }
    }

    /// Create and resume browser audio in response to an input gesture.
    fn start_audio(&mut self) {
        let device = &mut self.session.audio.device;
        if device.is_none() {
            *device = AudioEngine::new().ok();
        }
        if let Some(audio) = device {
            let _ = audio.context.resume();
        }
    }

    /// Browsers need a user gesture before the intro can play.
    fn awaits_intro_audio(&self) -> bool {
        self.session.audio.device.is_none()
            && self.session.game.state() == GameState::Menu(MenuAction::BackToDemo)
    }

    /// Activate a menu row, unless this first gesture starts the intro music.
    pub fn select(&mut self, row: usize) {
        let awaits_intro_audio = self.awaits_intro_audio();
        self.start_audio();
        if !awaits_intro_audio || self.session.audio.device.is_none() {
            self.session.select(row);
        }
    }

    /// Dispatch a browser key edge through the shared game controls.
    pub fn press(&mut self, key: Key, repeat: bool) -> bool {
        if !repeat && matches!(key, Key::Enter | Key::Space) && self.awaits_intro_audio() {
            self.select(self.session.game.menu_selection());
            return true;
        }
        let in_menu = !self.session.is_playing();
        let handled = self.session.press(key, repeat);
        if handled && in_menu {
            self.start_audio();
        }
        handled
    }

    /// Find a page element of the expected type.
    fn element<T: JsCast>(&self, id: &str) -> Option<T> {
        self.document.get_element_by_id(id)?.dyn_into().ok()
    }

    /// Update the text of the named element if it exists and has changed.
    fn set_text(&self, id: &str, text: &str) {
        if let Some(element) = self.document.get_element_by_id(id) {
            if element.text_content().as_deref() != Some(text) {
                element.set_text_content(Some(text));
            }
        }
    }

    /// Update the accessible status text while playing.
    fn update_hud(&self) {
        let playing = self.session.is_playing();
        if let Some(hud) = self.element::<HtmlElement>("hud") {
            hud.set_hidden(!playing);
        }
        if playing {
            let game = &self.session.game;
            let player = game.player();
            let status = format!(
                "HP {:.0}/{:.0} | {} AMMO {} | SCORE {} | MAP {}",
                player.health.ceil(),
                player.max_health,
                format!("{:?}", game.weapon().current).to_uppercase(),
                player.ammo,
                game.score(),
                if game.minimap_visible() { "on" } else { "off" }
            );
            self.set_text("status", &status);
        }
    }

    /// Show the current menu in the overlay DOM when it has changed.
    fn update_menu(&mut self) {
        let volume = self.session.game.audio_settings().volume;
        let menu = self.session.menu_view().map(|mut view| {
            if self.awaits_intro_audio() {
                view.entries = vec!["Start".into()];
            }
            (volume, view)
        });
        if menu != self.menu {
            self.menu = menu;
            let _ = self.show_menu();
        }
    }

    /// Rebuild the overlay, stopping early if the page lacks one of its elements.
    fn show_menu(&self) -> Option<()> {
        let overlay: HtmlElement = self.element("overlay")?;
        overlay.set_hidden(self.menu.is_none());
        let (volume, view) = self.menu.as_ref()?;
        let state = self.session.game.state();
        overlay.set_class_name(match state {
            GameState::MainMenu => "main-menu",
            GameState::Menu(MenuAction::BackToDemo) => "demo-menu",
            _ => "",
        });
        self.set_text("overlay-title", view.title);
        self.set_text("overlay-body", &view.body);
        self.set_text("overlay-hint", view.hint);

        let art = self.menu_art.selected(&self.session.game).filter(|url| !url.is_empty());
        let image: HtmlImageElement = self.element("menu-art")?;
        image.set_hidden(art.is_none());
        if let Some(url) = art {
            image.set_src(url);
        }

        self.element::<HtmlElement>("volume-control")?.set_hidden(!matches!(
            state,
            GameState::MainMenu | GameState::Paused | GameState::Menu(MenuAction::Sound)
        ));
        self.element::<HtmlInputElement>("volume")?.set_value(&volume.to_string());
        self.element::<HtmlOutputElement>("volume-level")?.set_value(&format!("{volume}%"));

        let container: HtmlElement = self.element("menu")?;
        container.set_inner_html("");
        for (row, label) in view.entries.iter().enumerate() {
            let button = self.document.create_element("button").ok()?;
            button.set_class_name("menu-option");
            button.set_text_content(Some(label));
            button.set_attribute("data-index", &row.to_string()).ok()?;
            if row == view.selected {
                button.set_class_name("menu-option selected");
                button.set_attribute("aria-pressed", "true").ok()?;
            }
            container.append_child(&button).ok()?;
        }
        Some(())
    }
}

/// Encode an original menu picture as a browser image URL.
fn pic_data_url(document: &Document, image: &Image) -> Option<String> {
    let (width, height) = (image.width as u32, image.height as u32);
    let canvas: HtmlCanvasElement = document.create_element("canvas").ok()?.dyn_into().ok()?;
    canvas.set_width(width);
    canvas.set_height(height);
    let context: CanvasRenderingContext2d = canvas.get_context("2d").ok()??.dyn_into().ok()?;
    let pixels = wasm_bindgen::Clamped(&image.pixels[..]);
    let data = ImageData::new_with_u8_clamped_array_and_sh(pixels, width, height).ok()?;
    context.put_image_data(&data, 0.0, 0.0).ok()?;
    canvas.to_data_url().ok()
}

/// Owns the browser game and its event loop.
#[wasm_bindgen]
pub struct App(SharedApp);

impl std::fmt::Debug for App {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("App").finish_non_exhaustive()
    }
}

#[wasm_bindgen]
impl App {
    /// Start the game from the fetched `.WL6` files, in the order taken by
    /// [`welf_assets::parse_resources`].
    ///
    /// # Errors
    ///
    /// Returns an error when the files are invalid or the browser cannot start
    /// the canvas and animation loop.
    #[wasm_bindgen(constructor)]
    pub fn new(files: Vec<Uint8Array>) -> Result<Self, JsError> {
        console_error_panic_hook::set_once();
        let files: [Uint8Array; 8] =
            files.try_into().map_err(|_| JsError::new("expected 8 .WL6 files"))?;
        let (dataset, archive) = welf_assets::parse_resources(files.map(|file| file.to_vec()))?;

        let window = web_sys::window().ok_or_else(|| JsError::new("no window"))?;
        let document = window.document().ok_or_else(|| JsError::new("no document"))?;
        let canvas = document
            .get_element_by_id("game")
            .and_then(|canvas| canvas.dyn_into().ok())
            .ok_or_else(|| JsError::new("canvas #game not found"))?;
        let app = Rc::new(RefCell::new(AppInner {
            renderer: Renderer::new(canvas, &dataset).map_err(|error| JsError::new(&error))?,
            menu_art: MenuArt::new(&dataset, |image| {
                pic_data_url(&document, &image).unwrap_or_default()
            }),
            session: Session::new(dataset, archive, BrowserStore::open(&window), None),
            document,
            lock_pending: false,
            last_frame: None,
            state: None,
            menu: None,
        }));
        request_frame(&app, &window).map_err(|_| JsError::new("cannot animate"))?;
        attach(&app, &window);
        Ok(Self(app))
    }

    /// Set music and sound effect volume from 0 to 200 percent.
    pub fn set_volume(&self, percent: u16) {
        let mut app = self.0.borrow_mut();
        app.session.game.set_volume(percent);
        app.start_audio();
    }
}

/// Schedule the next animation frame and continue the update loop.
fn request_frame(app: &SharedApp, window: &Window) -> Result<(), JsValue> {
    let app = Rc::clone(app);
    let next_window = window.clone();
    let closure = Closure::once_into_js(move |now: f64| {
        app.borrow_mut().tick(now);
        let _ = request_frame(&app, &next_window);
    });
    window.request_animation_frame(closure.unchecked_ref())?;
    Ok(())
}
