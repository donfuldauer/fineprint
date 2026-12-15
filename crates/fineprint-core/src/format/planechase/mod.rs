// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Supplementary planar deck. REQ-OBJ-002.
use super::{CardCatalog, DeckIssueCode, DeckSubmission, FormatConfig};
use fineprint_dsl::card::LayoutBehavior;

/// CR 901.2. Individual planar decks with the multiple-defender option.
#[must_use]
pub fn preset() -> FormatConfig {
    let mut f = super::multiplayer();
    f.format_id = "planechase".into();
    f.players.min = 2;
    f
}

pub(crate) fn enabled(f: &FormatConfig) -> bool {
    f.format_id == "planechase"
}

// CR 901.3 and 904.3. Validate printed names, including distinct IDs sharing a name.
pub(crate) fn validate(
    deck: &DeckSubmission,
    fmt: &FormatConfig,
    catalog: &dyn CardCatalog,
) -> Result<(), DeckIssueCode> {
    let invalid = DeckIssueCode::InvalidFormatConfig;
    let planar = enabled(fmt);
    let ids = &deck.command_zone;
    if !planar && ids.is_empty() {
        return Ok(());
    }
    if ids.len() > 4096 || ids.len() < if planar { 10 } else { 20 } {
        return Err(invalid);
    }
    let mut names = std::collections::BTreeMap::new();
    let mut phenomena = 0;
    for id in ids {
        let card = catalog.definition(id).ok_or(DeckIssueCode::UnknownCard)?;
        let face = card.faces.first().ok_or(invalid)?;
        let has = |ty: &str| face.card_types.iter().any(|t| t == ty);
        if planar {
            if card.layout != LayoutBehavior::Planar || has("Plane") == has("Phenomenon") {
                return Err(invalid);
            }
            phenomena += usize::from(has("Phenomenon"));
        } else if card.layout != LayoutBehavior::Scheme || !has("Scheme") {
            return Err(invalid);
        }
        let n = names.entry(&face.name).or_insert(0);
        *n += 1;
        if *n > if planar { 1 } else { 2 } || phenomena > 2 {
            return Err(invalid);
        }
    }
    Ok(())
}
