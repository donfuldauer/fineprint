// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! WebAssembly bindings for the Fine Print rules engine.

// non-rules crate: REQ-CORE-006 applies to the rules crates only
#![allow(clippy::disallowed_types)]
#![forbid(unsafe_code)]

use fineprint_bindings::Engine;
use wasm_bindgen::prelude::*;

/// One isolated engine instance. The JS wrapper converts errors into exceptions and
/// presents typed methods instead of JSON strings to application code.
#[wasm_bindgen]
#[derive(Default)]
pub struct WasmEngine {
    engine: Engine,
}

#[wasm_bindgen]
impl WasmEngine {
    /// Create an unregistered engine.
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        Self::default()
    }

    /// Dispatch a method and its JSON argument array.
    pub fn call(&mut self, method: &str, args: &str) -> Result<String, String> {
        if args.len() > 16 * 1024 * 1024 {
            return Err("binding input exceeds 16 MiB".into());
        }
        let parameters = serde_json::from_str(args).map_err(|e| e.to_string())?;
        Ok(self.engine.call(method, parameters)?.to_string())
    }

    /// Register a database, restore a state or load a replay directly from bytes.
    pub fn bytes(&mut self, method: &str, data: &[u8]) -> Result<String, String> {
        Ok(self.engine.bytes(method, data)?.to_string())
    }

    /// Replay through a particular action index.
    pub fn replay(&mut self, data: &[u8], index: Option<u32>) -> Result<String, String> {
        Ok(self
            .engine
            .load(data, index.map(|i| i as usize))?
            .to_string())
    }

    /// Export an opaque session or replay as a Uint8Array.
    pub fn export(&self, method: &str, id: u64) -> Result<Vec<u8>, String> {
        self.engine.export(method, id)
    }
}

/// Read an interchange file locally, outside engine state.
#[wasm_bindgen]
pub fn parse_deck_list(text: &str, catalog: &str) -> Result<String, String> {
    lumen_decklist::parse(text, catalog).map(|v| v.to_string())
}

#[cfg(test)]
mod tests {
    #[test]
    fn deck_list_uses_local_ids() {
        let parsed = super::parse_deck_list("2 Example", r#"{"a":{"name":"Example"}}"#).unwrap();
        let data: serde_json::Value = serde_json::from_str(&parsed).unwrap();
        assert_eq!(data["deck"]["main"][0]["cardDefId"], "a");
        assert!(super::parse_deck_list("2 Unknown", "{}").is_err());
    }

    use super::*;
    #[test]
    fn req_nfr_002_dispatch_and_reject_corruption() {
        let mut e = WasmEngine::new();
        assert!(
            e.call("getEngineInfo", "[]")
                .unwrap()
                .contains("rulesBaseline")
        );
        assert!(e.call("getEngineInfo", "[").is_err());
        assert!(e.call("missing", "[]").is_err());
        assert!(e.bytes("deserializeState", &[0; 4]).is_err());
        assert!(e.replay(&[0; 4], Some(1)).is_err());
        assert!(e.export("serializeState", u64::MAX).is_err());
        assert!(
            e.call("getFormats", &" ".repeat(16 * 1024 * 1024 + 1))
                .is_err()
        );
    }
}
