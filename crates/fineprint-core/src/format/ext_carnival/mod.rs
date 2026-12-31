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
    f.format_id = "carnival".into();
    f.players.min = 2;
    f
}
pub(crate) fn enabled(f: &FormatConfig) -> bool {
    f.format_id == "carnival"
}
pub(crate) fn device(d: &CardDefinitionDSL) -> bool {
    d.faces
        .first()
        .is_some_and(|f| f.subtypes.iter().any(|s| s == "Device"))
}
pub(crate) fn supplementary(d: &CardDefinitionDSL) -> bool {
    d.layout == LayoutBehavior::Venue
        || device(d)
        || d.faces
            .first()
            .is_some_and(|f| f.subtypes.iter().any(|s| s == "Venue"))
}
pub(crate) fn exclusive_action(id: &str) -> bool {
    matches!(
        id,
        "native.action.augment"
            | "native.action.claim_prize"
            | "native.action.open_a_venue"
            | "native.action.roll_to_visit_your_venues"
            | "native.action.assemble"
            | "native.action.assemble_a_device"
    )
}

// CR 718.2a. Count supplementary cards separately from the main deck.
pub(crate) fn validate(d: &DeckSubmission, cat: &dyn CardCatalog) -> Result<(), DeckIssueCode> {
    let invalid = DeckIssueCode::InvalidFormatConfig;
    if d.command_zone.len() > 4096 {
        return Err(invalid);
    }
    let mut names = std::collections::BTreeSet::new();
    let mut venues = 0;
    for key in &d.command_zone {
        let card = cat.definition(key).ok_or(DeckIssueCode::UnknownCard)?;
        let face = card.faces.first().ok_or(invalid)?;
        if !face.card_types.iter().any(|s| s == "Artifact") || !names.insert(&face.name) {
            return Err(invalid);
        }
        if card.layout == LayoutBehavior::Venue
            && face.subtypes.iter().any(|s| s == "Venue")
            && !device(card)
        {
            venues += 1;
        } else if !device(card) || card.layout != LayoutBehavior::Normal {
            return Err(invalid);
        }
    }
    if (1..10).contains(&venues) || (1..15).contains(&(d.command_zone.len() - venues)) {
        return Err(invalid);
    }
    Ok(())
}
