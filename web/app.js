// SPDX-FileCopyrightText: 2026 Dirk Nehring <dnehring@gmx.net>
// SPDX-License-Identifier: AGPL-3.0-only

// The order expected by the App constructor.
const FILES = [
  "MAPHEAD.WL6",
  "GAMEMAPS.WL6",
  "VSWAP.WL6",
  "VGAGRAPH.WL6",
  "VGAHEAD.WL6",
  "VGADICT.WL6",
  "AUDIOT.WL6",
  "AUDIOHED.WL6",
];

// The version that index.html requests this script with.
const { search: version } = new URL(import.meta.url);

async function fetchFile(name) {
  const response = await fetch(`resources/${name}`);
  if (!response.ok) {
    throw new Error(`HTTP ${response.status} fetching resources/${name}`);
  }
  return new Uint8Array(await response.arrayBuffer());
}

async function loadApp() {
  const { default: init, App } = await import(`./pkg/welf_wasm.js${version}`);
  await init({ module_or_path: `pkg/welf_wasm_bg.wasm${version}` });
  return App;
}

try {
  const [App, ...files] = await Promise.all([loadApp(), ...FILES.map(fetchFile)]);
  const app = new App(files);

  const volume = document.getElementById("volume");
  volume.addEventListener("input", () => app.set_volume(volume.valueAsNumber));
  // Keep slider clicks and keys, except for Escape, away from the game.
  const control = document.getElementById("volume-control");
  control.addEventListener("mousedown", (event) => event.stopPropagation());
  control.addEventListener("keydown", (event) => {
    if (event.key !== "Escape") {
      event.stopPropagation();
    }
  });
} catch (error) {
  console.error("Welfenstein 3D failed to start:", error);
  document.getElementById("load-error-reason").textContent = error.message ?? error;
  document.getElementById("load-error").hidden = false;
}
