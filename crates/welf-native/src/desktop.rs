// SPDX-FileCopyrightText: 2026 Dirk Nehring <dnehring@gmx.net>
// SPDX-License-Identifier: AGPL-3.0-only

//! Native event loop and software framebuffer presentation.

use std::error::Error;
use std::num::NonZeroU32;
use std::rc::Rc;
use std::time::{Duration, Instant};

use softbuffer::{Context, SoftBufferError, Surface};
use welf_core::game::GameState;
use welf_core::input::Key;
use welf_core::{VIEW_HEIGHT, VIEW_WIDTH};
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::event::{DeviceEvent, DeviceId, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, DeviceEvents, EventLoop};
use winit::keyboard::PhysicalKey;
use winit::window::{Fullscreen, Window, WindowId};

use crate::audio::AudioOutput;
use crate::mouse::Mouse;
use crate::render::Renderer;
use crate::storage::DesktopStore;

/// Allow two display updates per 60 Hz simulation tick when the display is fast enough.
const PLAY_INTERVAL: Duration = Duration::from_nanos(1_000_000_000 / 120);
/// Menu animation cadence.
const MENU_INTERVAL: Duration = Duration::from_nanos(1_000_000_000 / 60);

/// Shared game session with the desktop's storage and audio.
pub type Session = welf_core::session::Session<DesktopStore, AudioOutput>;

/// Run the game on the native window event loop.
///
/// # Errors
///
/// Returns window, framebuffer, or event loop initialization and presentation errors.
pub fn run(session: Session, renderer: Renderer, fullscreen: bool) -> Result<(), Box<dyn Error>> {
    let event_loop = EventLoop::new()?;
    let mut desktop = Desktop {
        session,
        renderer,
        display: None,
        mouse: Mouse::new(&event_loop)?,
        fullscreen,
        last_frame: None,
        error: None,
    };
    event_loop.run_app(&mut desktop)?;
    desktop.error.map_or(Ok(()), Err)
}

/// The application state used by the native event handlers.
struct Desktop {
    /// Shared game, input and audio state.
    session: Session,
    /// Shared scene renderer and native interface.
    renderer: Renderer,
    /// Platform window and its software presentation buffer.
    display: Option<Display>,
    /// Cursor position and capture.
    mouse: Mouse,
    /// Whether to launch in fullscreen.
    fullscreen: bool,
    /// Time of the previous redraw.
    last_frame: Option<Instant>,
    /// Failure reported through the event loop.
    error: Option<Box<dyn Error>>,
}

impl ApplicationHandler for Desktop {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.display.is_some() {
            return;
        }
        event_loop.listen_device_events(DeviceEvents::WhenFocused);
        match Display::open(event_loop, self.fullscreen) {
            Ok(display) => {
                display.window.request_redraw();
                self.display = Some(display);
            }
            Err(error) => self.fail(event_loop, error),
        }
    }

    fn device_event(&mut self, _: &ActiveEventLoop, _: DeviceId, event: DeviceEvent) {
        if let DeviceEvent::MouseMotion { delta: (x, _) } = event {
            self.session.look(self.mouse.motion(x));
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(display) = self.display.as_ref().filter(|display| display.window.id() == id)
        else {
            return;
        };
        let window = Rc::clone(&display.window);
        match event {
            WindowEvent::CloseRequested => {
                self.session.pause();
                event_loop.exit();
            }
            WindowEvent::Focused(false) => self.session.pause(),
            WindowEvent::KeyboardInput { event, is_synthetic: false, .. } if window.has_focus() => {
                if let Some(key) = game_key(event.physical_key) {
                    if event.state.is_pressed() {
                        self.session.press(key, event.repeat);
                    } else {
                        self.session.release(key);
                    }
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                let pixels = self.mouse.cursor_moved(&window, position.x as f32, position.y as f32);
                self.session.look(pixels);
            }
            WindowEvent::CursorLeft { .. } => self.mouse.position = None,
            WindowEvent::MouseInput { state, button: MouseButton::Left, .. }
                if window.has_focus() =>
            {
                if state.is_pressed() {
                    let row = self.mouse.position.and_then(|pos| self.renderer.menu_index(pos));
                    self.session.click(row);
                } else {
                    self.session.release_click();
                }
            }
            WindowEvent::RedrawRequested => {
                if let Err(error) = self.redraw() {
                    self.fail(event_loop, Box::new(error));
                }
            }
            _ => {}
        }
        self.mouse.set_captured(&window, self.session.is_playing());
        if self.session.game.state() == GameState::Exited {
            event_loop.exit();
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let Some(display) = &self.display else {
            return;
        };
        let interval = if self.session.is_playing() { PLAY_INTERVAL } else { MENU_INTERVAL };
        let now = Instant::now();
        let due = self.last_frame.map_or(now, |last| last + interval);
        let wake = if due <= now {
            display.window.request_redraw();
            now + interval
        } else {
            due
        };
        event_loop.set_control_flow(ControlFlow::WaitUntil(wake));
    }
}

impl Desktop {
    /// Advance the game by one display frame and draw the latest view.
    fn redraw(&mut self) -> Result<(), SoftBufferError> {
        let now = Instant::now();
        let dt = self.last_frame.replace(now).map_or(0.0, |last| (now - last).as_secs_f32());
        self.session.frame(dt);
        let Some(display) = &mut self.display else {
            return Ok(());
        };
        display.present(&mut self.renderer, &self.session)
    }

    /// Leave the event loop and return the underlying failure to the caller.
    fn fail(&mut self, event_loop: &ActiveEventLoop, error: Box<dyn Error>) {
        self.error = Some(error);
        event_loop.exit();
    }
}

/// Native window and its current presentation surface.
struct Display {
    /// Window whose pixel size determines the framebuffer size.
    window: Rc<Window>,
    /// Reusable presentation surfaces allocated by the operating system.
    surface: Surface<Rc<Window>, Rc<Window>>,
}

impl Display {
    /// Create a normal resizable or borderless fullscreen window.
    fn open(event_loop: &ActiveEventLoop, fullscreen: bool) -> Result<Self, Box<dyn Error>> {
        let mut attributes = Window::default_attributes()
            .with_title("Welfenstein 3D")
            .with_inner_size(PhysicalSize::new(VIEW_WIDTH * 4, VIEW_HEIGHT * 4));
        if fullscreen {
            #[cfg(windows)]
            let monitor = fullscreen_monitor(event_loop);
            #[cfg(not(windows))]
            let monitor = None;
            attributes = attributes.with_fullscreen(Some(Fullscreen::Borderless(monitor)));
        }
        let window = Rc::new(event_loop.create_window(attributes)?);
        let surface = Surface::new(&Context::new(Rc::clone(&window))?, Rc::clone(&window))?;
        Ok(Self { window, surface })
    }

    /// Draw and present directly into the current back buffer.
    fn present(
        &mut self,
        renderer: &mut Renderer,
        session: &Session,
    ) -> Result<(), SoftBufferError> {
        let size = self.window.inner_size();
        let Some((width, height)) = NonZeroU32::new(size.width).zip(NonZeroU32::new(size.height))
        else {
            return Ok(());
        };
        self.surface.resize(width, height)?;
        let mut buffer = self.surface.buffer_mut()?;
        renderer.draw(&mut buffer, (size.width as usize, size.height as usize), session);
        self.window.pre_present_notify();
        buffer.present()
    }
}

/// Choose the monitor under the Windows pointer.
#[cfg(windows)]
fn fullscreen_monitor(event_loop: &ActiveEventLoop) -> Option<winit::monitor::MonitorHandle> {
    let cursor = winsafe::GetCursorPos().ok()?;
    event_loop.available_monitors().find(|monitor| {
        let origin = monitor.position();
        let size = monitor.size();
        (origin.x..origin.x.saturating_add(size.width as i32)).contains(&cursor.x)
            && (origin.y..origin.y.saturating_add(size.height as i32)).contains(&cursor.y)
    })
}

/// Map a native physical key, whose winit name is its W3C code, to a shared game control.
fn game_key(key: PhysicalKey) -> Option<Key> {
    let PhysicalKey::Code(code) = key else {
        return None;
    };
    Key::from_code(&format!("{code:?}"))
}

#[cfg(test)]
mod tests {
    use winit::keyboard::KeyCode;

    use super::*;

    #[test]
    fn native_keys_use_the_shared_key_codes() {
        for (code, key) in [
            (KeyCode::ArrowUp, Key::Up),
            (KeyCode::ArrowDown, Key::Down),
            (KeyCode::ArrowLeft, Key::Left),
            (KeyCode::ArrowRight, Key::Right),
            (KeyCode::Enter, Key::Enter),
            (KeyCode::NumpadEnter, Key::Enter),
            (KeyCode::Escape, Key::Escape),
            (KeyCode::Space, Key::Space),
            (KeyCode::F7, Key::SlowerLook),
            (KeyCode::F8, Key::FasterLook),
            (KeyCode::KeyW, Key::Letter('w')),
            (KeyCode::Digit4, Key::Digit(4)),
        ] {
            assert_eq!(game_key(PhysicalKey::Code(code)), Some(key));
        }
        assert_eq!(game_key(PhysicalKey::Code(KeyCode::Digit5)), None);
    }
}
