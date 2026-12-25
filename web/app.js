// SPDX-FileCopyrightText: 2026 Dirk Nehring <dnehring@gmx.net>
// SPDX-License-Identifier: AGPL-3.0-only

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

async function fetchBuffer(name) {
  const response = await fetch(`resources/${name}`);
  if (!response.ok) {
    throw new Error(`HTTP ${response.status} fetching resources/${name}`);
  }
  return new Uint8Array(await response.arrayBuffer());
}

try {
  const [{ default: init, App }, buffers] = await Promise.all([
    import("./pkg/welf_wasm.js"),
    Promise.all(FILES.map(fetchBuffer)),
  ]);
  await init("./pkg/welf_wasm_bg.wasm?v=1");
  const app = new App();
  app.load(buffers);
  const volumeControl = document.getElementById("volume-control");
  const volume = document.getElementById("volume");
  const volumeLevel = document.getElementById("volume-level");
  if (volumeControl && volume instanceof HTMLInputElement && volumeLevel instanceof HTMLOutputElement) {
    volume.addEventListener("input", () => {
      app.set_volume(volume.valueAsNumber);
      volumeLevel.value = `${volume.value}%`;
    });
    volumeControl.addEventListener("mousedown", (event) => {
      event.stopPropagation();
    });
    volumeControl.addEventListener("keydown", (event) => {
      if (event.key !== "Escape") {
        event.stopPropagation();
      }
    });
  }
} catch (error) {
  console.error("Welfenstein 3D failed to start:", error);
  const loadError = document.getElementById("load-error");
  const overlay = document.getElementById("overlay");
  if (loadError) {
    loadError.hidden = false;
  }
  if (overlay) {
    overlay.hidden = true;
  }
}
