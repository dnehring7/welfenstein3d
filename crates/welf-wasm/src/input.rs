// SPDX-FileCopyrightText: 2026 Dirk Nehring <dnehring@gmx.net>
// SPDX-License-Identifier: AGPL-3.0-only

//! Browser event listeners: keyboard, mouse, pointer lock, focus.
//! Menus are keyboard-driven (↑/↓, Enter, Esc, first-letter hotkeys)
//! and mouse-clickable via the DOM buttons; no joystick support.

use std::cell::RefCell;
use std::rc::Rc;

use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;
use web_sys::{Document, Event, KeyboardEvent, MouseEvent, Window};
use welf_core::game::GameState;
use welf_core::input::InputState;
use welf_core::player::TURN_SPEED;

use crate::app::AppInner;

/// Mouse look sensitivity in radians per movement unit.
const LOOK_SENSITIVITY: f32 = 0.0025;

/// Application state shared by callback closures on the browser thread.
pub type SharedApp = Rc<RefCell<AppInner>>;

/// Connect the browser input events to the game state.
pub fn attach(app: &SharedApp, window: &Window, document: &Document) {
    attach_keyboard(app, window);
    attach_mouse(app, document);
    attach_focus(app, window, document);
}

/// Subscribe to key edges for gameplay and menu navigation.
fn attach_keyboard(app: &SharedApp, window: &Window) {
    // Keyboard down.
    let app_c = Rc::clone(app);
    let handler = Closure::wrap(Box::new(move |event: Event| {
        let Ok(event) = event.dyn_into::<KeyboardEvent>() else {
            return;
        };
        let mut app = app_c.borrow_mut();
        let code = event.code();
        if code == "Escape" {
            app.handle_escape();
            return;
        }
        if matches!(code.as_str(), "Enter" | "Space")
            && event
                .target()
                .and_then(|target| target.dyn_into::<web_sys::Element>().ok())
                .is_some_and(|target| target.class_list().contains("menu-option"))
        {
            return; // Let the browser activate the focused button.
        }
        let playing = app.game.state() == GameState::Playing;
        if code == "Space" && playing {
            app.input.fire = true;
            if !event.repeat() {
                app.input.fire_pressed = true;
            }
            event.prevent_default();
        }
        if !event.repeat() {
            match code.as_str() {
                "KeyE" if playing => app.input.interact_pressed = true,
                "Digit1" if playing => app.input.weapon_select = Some(1),
                "Digit2" if playing => app.input.weapon_select = Some(2),
                "Digit3" if playing => app.input.weapon_select = Some(3),
                "Digit4" if playing => app.input.weapon_select = Some(4),
                "KeyM" => app.game.toggle_minimap(),
                "KeyN" if app.game.state() != GameState::MainMenu => app.toggle_sfx_key(),
                "KeyO" => app.toggle_music_key(),
                _ => {}
            }
        }
        match app.game.state() {
            GameState::MainMenu
            | GameState::EpisodeSelect
            | GameState::DifficultySelect
            | GameState::LevelSelect
            | GameState::LevelResults(_)
            | GameState::Menu(_)
            | GameState::Paused
            | GameState::Exited => {
                handle_menu_key(&mut app, &event, &code);
                return;
            }
            GameState::Defeated | GameState::Victory => {
                if code == "Enter" && !event.repeat() {
                    app.init_audio();
                    app.game.restart_episode();
                    app.request_pointer_lock();
                }
            }
            GameState::Playing => {}
        }
        app.keys.insert(code);
        app.recompute_axes();
    }) as Box<dyn FnMut(Event)>);
    let _ = window.add_event_listener_with_callback("keydown", handler.as_ref().unchecked_ref());
    handler.forget();

    // Keyboard up.
    let app_c = Rc::clone(app);
    let handler = Closure::wrap(Box::new(move |event: Event| {
        let Ok(event) = event.dyn_into::<KeyboardEvent>() else {
            return;
        };
        let mut app = app_c.borrow_mut();
        let code = event.code();
        if code == "Space" {
            app.input.fire = false;
        }
        app.keys.remove(&code);
        app.recompute_axes();
    }) as Box<dyn FnMut(Event)>);
    let _ = window.add_event_listener_with_callback("keyup", handler.as_ref().unchecked_ref());
    handler.forget();
}

/// Handle keyboard navigation on title, pause and auxiliary screens.
fn handle_menu_key(app: &mut AppInner, event: &KeyboardEvent, code: &str) {
    if event.repeat() {
        return;
    }
    match code {
        "ArrowUp" | "ArrowDown" => {
            app.game.move_menu(if code == "ArrowUp" { -1 } else { 1 });
            app.menu_key.clear();
            event.prevent_default();
        }
        "Enter" | "Space" => {
            event.prevent_default();
            app.menu_click(app.game.menu_selection());
        }
        _ => {
            let key = event.key();
            if key.len() == 1 && key.chars().next().is_some_and(|c| app.game.menu_hotkey(c)) {
                app.init_audio();
                app.finish_menu_action();
            }
        }
    }
}

/// Subscribe to pointer movement, clicks and button releases.
fn attach_mouse(app: &SharedApp, document: &Document) {
    // Mouse move: pointer-lock look only.
    let app_c = Rc::clone(app);
    let handler = Closure::wrap(Box::new(move |event: Event| {
        let Ok(event) = event.dyn_into::<MouseEvent>() else {
            return;
        };
        let mut app = app_c.borrow_mut();
        if app.pointer_locked && app.game.state() == GameState::Playing {
            let dx = event.movement_x() as f32;
            let dy = event.movement_y() as f32;
            app.input.look_delta += (dx - dy * 0.5) * LOOK_SENSITIVITY;
        }
    }) as Box<dyn FnMut(Event)>);
    let _ =
        document.add_event_listener_with_callback("mousemove", handler.as_ref().unchecked_ref());
    handler.forget();

    // Mouse down: menu buttons, canvas clicks, fire.
    let app_c = Rc::clone(app);
    let handler = Closure::wrap(Box::new(move |event: Event| {
        let Ok(event) = event.dyn_into::<MouseEvent>() else {
            return;
        };
        let mut app = app_c.borrow_mut();
        if event.button() == 0 {
            let Some(target) = event.target() else {
                app.handle_canvas_click();
                return;
            };
            let Ok(target) = target.dyn_into::<web_sys::Element>() else {
                app.handle_canvas_click();
                return;
            };
            if target.class_list().contains("menu-option") {
                return;
            }
            app.handle_canvas_click();
            // Left mouse button fires (and opens doors on press, like
            // the original's use/fire edge). Menu clicks returned
            // above, so this only fires while playing.
            if app.game.state() == GameState::Playing {
                app.input.fire = true;
                app.input.fire_pressed = true;
            }
        }
    }) as Box<dyn FnMut(Event)>);
    let _ =
        document.add_event_listener_with_callback("mousedown", handler.as_ref().unchecked_ref());
    handler.forget();

    let app_c = Rc::clone(app);
    let handler = Closure::wrap(Box::new(move |event: Event| {
        if let Some(target) =
            event.target().and_then(|target| target.dyn_into::<web_sys::Element>().ok())
        {
            if target.class_list().contains("menu-option") {
                if let Some(Ok(index)) =
                    target.get_attribute("data-index").map(|v| v.parse::<usize>())
                {
                    app_c.borrow_mut().menu_click(index);
                }
            }
        }
    }) as Box<dyn FnMut(Event)>);
    let _ = document.add_event_listener_with_callback("click", handler.as_ref().unchecked_ref());
    handler.forget();

    let app_c = Rc::clone(app);
    let handler = Closure::wrap(Box::new(move |event: Event| {
        let Ok(event) = event.dyn_into::<MouseEvent>() else {
            return;
        };
        let mut app = app_c.borrow_mut();
        if event.button() == 0 {
            app.input.fire = false;
        }
    }) as Box<dyn FnMut(Event)>);
    let _ = document.add_event_listener_with_callback("mouseup", handler.as_ref().unchecked_ref());
    handler.forget();
}

/// Clear held input when the user leaves the game window or releases the pointer.
fn attach_focus(app: &SharedApp, window: &Window, document: &Document) {
    // Pointer lock changes.
    let app_c = Rc::clone(app);
    let document_c = document.clone();
    let handler = Closure::wrap(Box::new(move |_event: Event| {
        let mut app = app_c.borrow_mut();
        let locked = document_c.pointer_lock_element().is_some();
        app.lock_pending = false;
        if locked {
            app.pointer_locked = true;
        } else if app.pointer_locked {
            app.pointer_locked = false;
            if app.game.state() == GameState::Playing {
                app.pause_and_clear();
            }
        }
    }) as Box<dyn FnMut(Event)>);
    let _ = document
        .add_event_listener_with_callback("pointerlockchange", handler.as_ref().unchecked_ref());
    handler.forget();

    // Tab blur: pause and clear held inputs.
    let app_c = Rc::clone(app);
    let handler = Closure::wrap(Box::new(move |_event: Event| {
        let mut app = app_c.borrow_mut();
        app.pause_and_clear();
    }) as Box<dyn FnMut(Event)>);
    let _ = window.add_event_listener_with_callback("blur", handler.as_ref().unchecked_ref());
    handler.forget();
}

impl AppInner {
    /// Convert the held directional keys to movement and turn axes.
    pub fn recompute_axes(&mut self) {
        let has = |code: &str| self.keys.contains(code);
        self.input.forward =
            f32::from(has("KeyW") || has("ArrowUp")) - f32::from(has("KeyS") || has("ArrowDown"));
        self.input.strafe = f32::from(has("KeyD")) - f32::from(has("KeyA"));
        self.input.turn = f32::from(has("ArrowLeft")) - f32::from(has("ArrowRight"));
        self.input.turn *= TURN_SPEED;
    }

    /// Release held keys and discard pending input.
    pub fn clear_inputs(&mut self) {
        self.keys.clear();
        self.input = InputState::default();
    }

    /// Pause active play and discard input captured before focus was lost.
    pub fn pause_and_clear(&mut self) {
        self.game.pause();
        self.clear_inputs();
    }

    /// Handle Escape according to the active game or menu state.
    pub fn handle_escape(&mut self) {
        match self.game.state() {
            GameState::Playing => self.pause_and_clear(),
            GameState::Paused => self.resume(),
            _ => {
                self.game.cancel_menu();
                self.clear_inputs();
                self.finish_menu_action();
            }
        }
    }

    /// Handle canvas interaction to resume, restart or acquire pointer lock.
    pub fn handle_canvas_click(&mut self) {
        match self.game.state() {
            GameState::Paused => self.resume(),
            GameState::Defeated | GameState::Victory => {
                self.init_audio();
                self.game.restart_episode();
                self.request_pointer_lock();
            }
            GameState::Playing => self.request_pointer_lock(),
            _ => {}
        }
    }

    /// Resume a paused game, including audio and pointer lock.
    pub fn resume(&mut self) {
        self.init_audio();
        if self.game.resume() {
            self.request_pointer_lock();
        }
    }

    /// Queue a pointer-lock request on the next animation frame.
    pub fn request_pointer_lock(&mut self) {
        if self.pointer_locked || self.lock_pending {
            return;
        }
        if web_sys::window().is_none_or(|w| w.document().is_none_or(|d| d.hidden())) {
            return;
        }
        let Some(canvas) = &self.canvas else {
            return;
        };
        // Defer one frame: requesting pointer lock synchronously from
        // the menu-click handler chain throws WrongDocumentError in
        // some browsers; inside rAF it succeeds reliably.
        self.lock_pending = true;
        let canvas = canvas.clone();
        let closure = Closure::once(Box::new(move || {
            // Call through JS so a synchronous throw (e.g. headless
            // browsers rejecting pointer lock) is caught, not fatal.
            // Modern Chrome also rejects the returned Promise with
            // WrongDocumentError; swallow that too.
            let _ = js_sys::Function::new_no_args(
                "try { const p = this.requestPointerLock(); \
                 if (p && p.catch) p.catch(() => {}); } catch (e) {}",
            )
            .call0(&canvas);
        }) as Box<dyn FnOnce()>);
        if let Some(window) = web_sys::window() {
            let _ = window.request_animation_frame(closure.as_ref().unchecked_ref());
        }
        closure.forget();
    }
}
