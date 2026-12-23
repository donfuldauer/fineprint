// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Command-layout selection and starting modifiers (REQ-OBJ-002).
use super::{CardCatalog, DeckSubmission, FormatConfig};
use fineprint_dsl::card::{CardDefinitionDSL, LayoutBehavior};

/// CR 902.2 and CR 905.3. Sideboard submissions carry the selected
/// auxiliary cards in addition to the playing deck.
pub(crate) fn preset(id: &str) -> FormatConfig {
    let mut f = super::multiplayer();
    f.format_id = id.into();
    if id == "intrigue" {
        f.deck.min_main = 40;
        f.deck.max_sideboard = 512;
        f.deck.max_copies = u32::MAX;
    } else {
        f.players.min = 2;
    }
    f
}

pub(crate) fn supplementary(def: &CardDefinitionDSL) -> bool {
    matches!(
        def.layout,
        LayoutBehavior::Persona | LayoutBehavior::Intrigue
    )
}

/// The Memory keys of secretly chosen names, in the order of the choices.
pub(crate) const SECRET_NAME_KEYS: [&str; 2] = ["chosenName", "chosenName2"];

/// How many names are chosen secretly as `def` enters the command zone face down
/// (CR 702.106a, 702.106f). Zero for a card that enters face up.
pub(crate) fn secret_names(def: &CardDefinitionDSL) -> usize {
    let has = |id: &str| {
        def.faces.first().is_some_and(|f| {
            f.abilities.iter().any(|a| {
                matches!(a, fineprint_dsl::card::AbilityAST::Keyword(k)
                    if k.keyword.eq_ignore_ascii_case(id))
            })
        })
    };
    if def.layout != LayoutBehavior::Intrigue {
        0
    } else if has("DOUBLE_AGENDA") {
        2
    } else {
        usize::from(has("HIDDEN_AGENDA"))
    }
}

// CR 902.3, 905.4. A bad hand modifier must not cause an unbounded opening deal.
pub(crate) fn valid(d: &DeckSubmission, f: &FormatConfig, c: &dyn CardCatalog) -> bool {
    let mut personas = 0u64;
    let mut intrigues = 0u64;
    for (entries, side) in [(&d.main, false), (&d.sideboard, true)] {
        for e in entries {
            let Some(def) = c.definition(&e.card_def_id) else {
                continue;
            };
            if !super::ante::allowed(def, f) {
                return false;
            }
            if !supplementary(def) {
                continue;
            }
            let [face] = def.faces.as_slice() else {
                return false;
            };
            if !side {
                return false;
            }
            match def.layout {
                LayoutBehavior::Persona
                    if f.format_id == "persona"
                        && face.card_types.iter().any(|t| t == "Persona") =>
                {
                    personas = personas.saturating_add(e.count.into());
                    if !(-7..=505).contains(&face.hand_modifier.unwrap_or_default())
                        || f.starting_life
                            .checked_add(face.life_modifier.unwrap_or_default())
                            .is_none()
                    {
                        return false;
                    }
                }
                LayoutBehavior::Intrigue
                    if f.format_id == "intrigue"
                        && face.card_types.iter().any(|t| t == "Intrigue") =>
                {
                    intrigues = intrigues.saturating_add(e.count.into());
                }
                _ => return false,
            }
        }
    }
    personas == u64::from(f.format_id == "persona") && intrigues <= 512
}
