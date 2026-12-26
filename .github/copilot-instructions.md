<!-- SPDX-FileCopyrightText: 2026 Dirk Nehring <dnehring@gmx.net>
     SPDX-License-Identifier: AGPL-3.0-only -->

# Copilot instructions

## Workspace

- Keep WL6 decoding in `welf-assets`, game rules, saves, and the shared `Session` in `welf-core`,
  and shared drawing in `welf-render`. Keep window, input, audio output, and storage adapters in
  `welf-native` or `welf-wasm`, behind the `Store`, `AudioDevice`, and `Interface` traits.
- Keep `web/` a small static shell using plain HTML, CSS, and modern JavaScript. Build the
  generated Wasm bindings into `web/pkg/` using the Browser section of the [README](../README.md).
- Use `web/resources/` for the `.WL6` files shared by the desktop build, browser build,
  and fixture tests. Compare behavior with the local `source/` reference when available.
  Keep local assets, reference source, and generated output out of Git.

## Changes and checks

- Preserve the original VGA palette and use nearest-neighbor sampling by default. Keep
  wall smoothing optional and preserve the original sampling for sprites and the HUD.
  Play audio from the supplied game data.
- Preserve compatibility with existing local saves. Follow the pinned Rust toolchain and
  workspace lints. Document Rust items and their errors or panics where applicable, and
  preserve SPDX notices.
- Run these checks after Rust changes. With registered game data in place, append
  `-- --include-ignored` to the test command to run the fixture tests.

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-targets --all-features
```
