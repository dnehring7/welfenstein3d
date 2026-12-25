// SPDX-FileCopyrightText: 2026 Dirk Nehring <dnehring@gmx.net>
// SPDX-License-Identifier: AGPL-3.0-only

//! WebAssembly bindings for *Wolfenstein 3D* (registered, 6 episodes).

mod app;
mod audio;
mod input;
mod loader;
mod render;
mod storage;

pub use app::App;
