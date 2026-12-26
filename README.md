<!-- SPDX-FileCopyrightText: 2026 Dirk Nehring <dnehring@gmx.net>
     SPDX-License-Identifier: AGPL-3.0-only -->

# Welfenstein 3D

A Wolfenstein 3D clone written in Rust, playable on desktop and in the browser via WebAssembly. It
supports all 60 maps from registered Wolfenstein 3D v1.4, with original graphics and audio, a live
minimap, and local saves.

## Game data

Get `WOLF3D.zip` from the [Internet Archive directory](https://archive.org/download/wolfenstein-3d).
Extract these eight files and keep their names uppercase.

- `MAPHEAD.WL6`, `GAMEMAPS.WL6`, `VSWAP.WL6`
- `VGAGRAPH.WL6`, `VGAHEAD.WL6`, `VGADICT.WL6`
- `AUDIOT.WL6`, `AUDIOHED.WL6`

Place all eight files in `web/resources/`. The desktop build, browser build, and fixture tests share
this folder. Keeping it inside `web/` lets a static server serve the game data alongside the browser
files.

## Build and run

Install Rust with [rustup](https://rustup.rs/). The toolchain file pins Rust 1.101.0 and requests
the WebAssembly target.

### Desktop

On Linux, build and run from a Wayland session. On Debian or Ubuntu, install
`build-essential`, `pkg-config`, `libasound2-dev`, `libwayland-dev`, and `libxkbcommon-dev`.

```sh
cargo run --release -p welf-native
```

Resize or maximize the window to render at its current pixel size. Use **Change View** to adjust
the scene resolution while keeping the menus and prompts at window resolution.

Start fullscreen with `cargo run --release -p welf-native -- --fullscreen`. Windows uses the
monitor under the pointer, and Wayland lets the compositor choose the output.

Starting or resuming play captures the mouse. Press **Esc** to pause and release it. On Windows,
mouse look follows the cursor, so it also works over Remote Desktop. Other desktops use relative
movement when the platform supports cursor capture.

### Browser

Install `wasm-pack` once, then build the files served by the browser. The build puts the JavaScript
bindings and WebAssembly binary in `web/pkg/`.

```powershell
cargo install wasm-pack --locked
wasm-pack build crates/welf-wasm --target web --out-dir ../../web/pkg `
  --release --no-pack --no-typescript --no-gitignore
python -m http.server 8123 --directory web
```

Open <http://127.0.0.1:8123/> in a modern browser. Any static HTTP server can serve `web/`.

### Deploy to a web server

Upload `index.html`, `app.js`, `style.css`, `pkg/`, and `resources/` from `web/` to a static web
server, keeping the same paths. Serve `.wasm` as `application/wasm` and `.js` as `text/javascript`.
Open the site or subdirectory URL with a trailing slash.

The browser downloads the `.WL6` files. For public deployment, include only copies you have
permission to distribute.

## Controls

| Input | Action |
| --- | --- |
| WASD | Move and strafe |
| Mouse | Look |
| F7 / F8 | Lower / raise mouse sensitivity for the current session |
| Arrow keys | Turn or navigate menus |
| Left click or Space | Fire or open a door within reach |
| E | Use doors, switches, elevators, and secret panels |
| 1–4 | Select knife, pistol, machine gun, or chaingun |
| Esc | Pause or go back |
| M | Toggle the heading-up minimap |
| O / N | Toggle music / sound effects |

The minimap shows enemies, nearby items, and secret entrances. To open a secret passage, face the
wall panel at close range and press `E`. Use the pause menu to save the current run and
**Load Game** to resume it. Saves and scores stay local to the desktop profile or browser site.

To reach a secret level, open the hidden elevator door, step inside, and press `E` while facing
its control panel. Choose **Continue** on the results screen to enter the secret level.

In either build, open **Change View** from the start or pause menu and toggle **Wall smoothing**.
It redraws walls and doors with rounded shapes and soft edges, without visible pixels up close or
shimmering in the distance. It applies to the current session and is off by default. Use it with
**Full resolution**, because the lower settings enlarge the finished picture.

## Project layout

- `crates/welf-assets` decodes maps, graphics, palette data, and audio.
- `crates/welf-core` handles the simulation, menus, and saves. Its `Session` runs the game for both
  platforms, which supply a `Store` for saves and an `AudioDevice` for sound.
- `crates/welf-render` shares the software framebuffer, HUD, minimap, and menu artwork. Platforms
  implement `Interface` to draw text in their own fonts.
- `crates/welf-native` and `crates/welf-wasm` connect the shared game to each platform.
- `web/` contains the static browser entry point.

`source/` is an optional local reference copy of the original release. Git ignores it, the local
`.WL6` files, and generated build output.

## Development checks

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features
cargo test --workspace --all-targets --all-features
```

With registered game data in `web/resources/`, add `-- --include-ignored` to the test command to
check all 60 maps, weapon and enemy sprites, and audio.

## License

The original Welfenstein 3D code by Dirk Nehring <dnehring@gmx.net> is licensed under the
[GNU Affero General Public License v3.0 only](LICENSE) (`AGPL-3.0-only`).

The original game data and reference source have separate terms. The source files credit the
embedded VGA palette and lookup-table data in their SPDX headers. See the
[id Software license agreement](https://github.com/id-Software/wolf3d#licencedoc).

If you distribute a desktop or browser build, make its corresponding source available under the
AGPL. Section 13 also requires modified versions that support remote interaction to offer their
corresponding source to those users.
