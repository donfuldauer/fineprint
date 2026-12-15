// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Optional Un-set rules (REQ-OBJ-002, REQ-SBA-001). Supplementary decks
//! share the submission list, but never draw from each other's order.
use super::{CardCatalog, DeckIssueCode, DeckSubmission, FormatConfig};
use fineprint_dsl::card::{CardDefinitionDSL, LayoutBehavior};

/// Constructed play with the Un-set module enabled.
#[must_use]
pub fn preset() -> FormatConfig {
    let mut f = super::multiplayer();
    f.format_id = "unset".into();
    f.players.min = 2;
    f
}
pub(crate) fn enabled(f: &FormatConfig) -> bool {
    f.format_id == "unset"
}
pub(crate) fn contraption(d: &CardDefinitionDSL) -> bool {
    d.faces
        .first()
        .is_some_and(|f| f.subtypes.iter().any(|s| s == "Contraption"))
}
pub(crate) fn supplementary(d: &CardDefinitionDSL) -> bool {
    d.layout == LayoutBehavior::Attraction
        || contraption(d)
        || d.faces
            .first()
            .is_some_and(|f| f.subtypes.iter().any(|s| s == "Attraction"))
}
pub(crate) fn exclusive(d: &CardDefinitionDSL) -> bool {
    d.faces.iter().flat_map(|f| &f.abilities).any(|a| {
        let value = serde_json::to_value(a).unwrap_or_default();
        uses_extension(&value)
    })
}
fn uses_extension(v: &serde_json::Value) -> bool {
    use serde_json::Value;
    match v {
        Value::Object(o) => {
            o.get("keyword")
                .and_then(Value::as_str)
                .is_some_and(|k| matches!(k, "SPACE_SCULPTOR" | "AUGMENT" | "HOST" | "VISIT"))
                || o.get("id").and_then(Value::as_str).is_some_and(|k| {
                    matches!(
                        k,
                        "native.action.augment"
                            | "native.action.open_an_attraction"
                            | "native.action.roll_to_visit_your_attractions"
                            | "native.action.assemble_a_contraption"
                    )
                })
                || o.values().any(uses_extension)
        }
        Value::Array(a) => a.iter().any(uses_extension),
        _ => false,
    }
}

// CR 718.2a. Count supplementary cards separately from the main deck.
pub(crate) fn validate(d: &DeckSubmission, cat: &dyn CardCatalog) -> Result<(), DeckIssueCode> {
    let invalid = DeckIssueCode::InvalidFormatConfig;
    if d.command_zone.len() > 4096 {
        return Err(invalid);
    }
    let mut names = std::collections::BTreeSet::new();
    let mut attractions = 0;
    for key in &d.command_zone {
        let card = cat.definition(key).ok_or(DeckIssueCode::UnknownCard)?;
        let face = card.faces.first().ok_or(invalid)?;
        if !face.card_types.iter().any(|s| s == "Artifact") || !names.insert(&face.name) {
            return Err(invalid);
        }
        if card.layout == LayoutBehavior::Attraction
            && face.subtypes.iter().any(|s| s == "Attraction")
            && !contraption(card)
        {
            attractions += 1;
        } else if !contraption(card) || card.layout != LayoutBehavior::Normal {
            return Err(invalid);
        }
    }
    if (1..10).contains(&attractions) || (1..15).contains(&(d.command_zone.len() - attractions)) {
        return Err(invalid);
    }
    Ok(())
}
