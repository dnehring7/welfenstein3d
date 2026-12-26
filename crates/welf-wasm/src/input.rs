// SPDX-FileCopyrightText: 2026 Dirk Nehring <dnehring@gmx.net>
// SPDX-License-Identifier: AGPL-3.0-only

//! Browser event listeners: keyboard, mouse, pointer lock, focus.
//! Menus are keyboard-driven (↑/↓, Enter, Esc, first-letter hotkeys)
//! and mouse-clickable via the DOM buttons; no joystick support.

use std::cell::RefCell;
use std::rc::Rc;

use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;
use web_sys::{Element, Event, EventTarget, KeyboardEvent, MouseEvent, Window};
use welf_core::input::Key;

use crate::app::AppInner;

/// Application state shared by callback closures on the browser thread.
pub type SharedApp = Rc<RefCell<AppInner>>;

/// Connect the browser input events to the game session.
pub fn attach(app: &SharedApp, window: &Window) {
    let document = app.borrow().document.clone();

    listen(app, window, "keydown", |app, event: &KeyboardEvent| {
        let Some(key) = Key::from_code(&event.code()) else {
            return;
        };
        let confirms = matches!(key, Key::Enter | Key::Space) && !app.session.is_playing();
        if confirms && menu_row(event).is_some() {
            return; // Let the browser activate the focused button.
        }
        let handled = app.press(key, event.repeat());
        if handled || matches!(key, Key::Up | Key::Down | Key::Left | Key::Right | Key::Space) {
            event.prevent_default();
        }
    });
    listen(app, window, "keyup", |app, event: &KeyboardEvent| {
        if let Some(key) = Key::from_code(&event.code()) {
            app.session.release(key);
        }
    });

    listen(app, &document, "mousemove", |app, event: &MouseEvent| {
        if app.pointer_locked() {
            app.session.look(event.movement_x() as f32);
        }
    });
    listen(app, &document, "mousedown", |app, event: &MouseEvent| {
        if event.button() == 0 && menu_row(event).is_none() {
            app.lock_pending = !app.pointer_locked();
            app.session.click(None);
        }
    });
    listen(app, &document, "mouseup", |app, event: &MouseEvent| {
        if event.button() == 0 {
            app.session.release_click();
        }
    });
    listen(app, &document, "click", |app, event: &MouseEvent| {
        if let Some(row) = menu_row(event) {
            app.select(row);
        }
    });

    // Pause when the browser takes the pointer or the focus away.
    listen(app, &document, "pointerlockchange", |app, _: &Event| {
        if !app.pointer_locked() {
            app.session.pause();
        }
    });
    listen(app, window, "blur", |app, _: &Event| app.session.pause());
}

/// Run a handler with the application state for each matching event.
fn listen<E: JsCast>(
    app: &SharedApp,
    target: &EventTarget,
    name: &str,
    handler: impl Fn(&mut AppInner, &E) + 'static,
) {
    let app = Rc::clone(app);
    let closure = Closure::<dyn Fn(Event)>::new(move |event: Event| {
        if let Some(event) = event.dyn_ref() {
            handler(&mut app.borrow_mut(), event);
        }
    });
    let _ = target.add_event_listener_with_callback(name, closure.as_ref().unchecked_ref());
    closure.forget();
}

/// Row of the menu button targeted by an event.
fn menu_row(event: &Event) -> Option<usize> {
    event.target()?.dyn_into::<Element>().ok()?.get_attribute("data-index")?.parse().ok()
}
