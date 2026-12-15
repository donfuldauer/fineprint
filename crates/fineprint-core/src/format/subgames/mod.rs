// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Opt-in subgames (REQ-ZONE-002).
use super::FormatConfig;

/// Built-in effect that suspends its resolving procedure.
pub const START: &str = "native.subgame.start";

/// CR 730.2. A duel whose libraries can become child decks.
#[must_use]
pub fn preset() -> FormatConfig {
    let mut f = super::presets::constructed("subgame");
    f.banlist_ref = None;
    f
}

pub(crate) fn enabled(f: &FormatConfig) -> bool {
    f.format_id == "subgame"
}

pub(crate) fn requires(card: &fineprint_dsl::card::CardDefinitionDSL) -> bool {
    fn visit(node: &serde_json::Value) -> bool {
        match node {
            serde_json::Value::Object(o) => {
                (o.get("op").and_then(|x| x.as_str()) == Some("NATIVE_EFFECT")
                    && o.get("id").and_then(|x| x.as_str()) == Some(START))
                    || o.values().any(visit)
            }
            serde_json::Value::Array(a) => a.iter().any(visit),
            _ => false,
        }
    }
    card.faces
        .iter()
        .any(|f| serde_json::to_value(&f.abilities).is_ok_and(|v| visit(&v)))
}
