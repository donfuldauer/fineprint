// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Godot extension of the native Lumen client.

use godot::prelude::*;

struct Lumen;

#[gdextension]
unsafe impl ExtensionLibrary for Lumen {}

/// Hosts matches of the rules engine.
#[derive(GodotClass)]
#[class(init, base = RefCounted)]
struct LumenHost {
    #[init(val = fineprint_bindings::Engine::new())]
    engine: fineprint_bindings::Engine,
}

#[godot_api]
impl LumenHost {
    #[func]
    fn load(&mut self, database: PackedByteArray) -> GString {
        match self.engine.bytes("registerCardDatabase", database.as_slice()) {
            Ok(v) => GString::from(&v.to_string()),
            Err(e) => GString::from(&format!("ERROR {e}")),
        }
    }
}
