// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Desktop shell of the Lumen reference client: one window around the built web client.
//!
//! The shell adds no commands and no plugins. The only thing the page can ask of it is to
//! read and set the window's fullscreen state (`capabilities/main.json`).

// Release builds on Windows must not open a console window.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use tauri::WebviewWindowBuilder;

/// Toggles fullscreen on F11. It runs in the page before the client's own scripts, so the web
/// client needs no desktop-specific code.
const F11_FULLSCREEN: &str = r#"
window.addEventListener("keydown", async (event) => {
  if (event.key !== "F11" || event.repeat) return;
  event.preventDefault();
  const invoke = window.__TAURI_INTERNALS__.invoke;
  const fullscreen = await invoke("plugin:window|is_fullscreen", { label: "main" });
  await invoke("plugin:window|set_fullscreen", { label: "main", value: !fullscreen });
}, true);
"#;

fn main() {
    tauri::Builder::default()
        .setup(|app| {
            // The window is declared in tauri.conf.json with `create: false` so that the
            // script above can be attached to it here.
            for config in &app.config().app.windows {
                WebviewWindowBuilder::from_config(app.handle(), config)?
                    .initialization_script(F11_FULLSCREEN)
                    .build()?;
            }
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("failed to run Lumen");
}
