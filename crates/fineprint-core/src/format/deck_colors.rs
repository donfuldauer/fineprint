// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The two colors chosen for a card as its deck is made (REQ-FMT-002): the card then has only its
//! mana abilities that make one of them.
use super::DeckSubmission;
use crate::objects::symbol_colors;
use fineprint_dsl::ability::AbilityAST;
use fineprint_dsl::card::CardDefinitionDSL as Card;
use fineprint_dsl::effect::Instruction;
use std::collections::BTreeMap;

const WORDS: [&str; 5] = ["white", "blue", "black", "red", "green"];
const LETTERS: [&str; 5] = ["W", "U", "B", "R", "G"];

fn asks(card: &Card) -> bool {
    super::leader::stated_rules(card).any(super::chooses_deck_colors)
}

/// The colors chosen for the cards of `d` that ask for two, by card definition id, as masks. None
/// if the submission names anything but two different color words, or a card that isn't in the deck
/// or doesn't ask.
pub(crate) fn chosen<'a>(
    d: &DeckSubmission,
    definition: &dyn Fn(&str) -> Option<&'a Card>,
) -> Option<BTreeMap<String, u8>> {
    let entries = || d.main.iter().chain(&d.sideboard);
    let asking = |id: &str| definition(id).is_some_and(asks);
    let mut all = BTreeMap::new();
    for (id, words) in &d.card_colors {
        if !asking(id) || !entries().any(|e| e.card_def_id == *id) {
            return None;
        }
        let mut mask = 0u8;
        for word in words {
            mask |= 1 << WORDS.iter().position(|w| w == word)?;
        }
        if words.len() != 2 || mask.count_ones() != 2 {
            return None;
        }
        all.insert(id.clone(), mask);
    }
    for entry in entries() {
        let id = &entry.card_def_id;
        if !all.contains_key(id) && asking(id) {
            all.insert(id.clone(), most_needed(d, id, definition));
        }
    }
    Some(all)
}

/// The two colors with the most symbols in the mana costs of the other cards of the main deck. Of
/// colors with as many, those that come first in the order white, blue, black, red, green.
fn most_needed<'a>(
    d: &DeckSubmission,
    own: &str,
    definition: &dyn Fn(&str) -> Option<&'a Card>,
) -> u8 {
    let mut symbols = [0u64; 5];
    for entry in d.main.iter().filter(|e| e.card_def_id != own) {
        let faces = definition(&entry.card_def_id)
            .into_iter()
            .flat_map(|c| &c.faces);
        let costs = faces.filter_map(|f| f.mana_cost.as_ref());
        for symbol in costs.flat_map(|cost| cost.symbols()) {
            let colors = symbol_colors(*symbol).bits();
            for (i, n) in symbols.iter_mut().enumerate() {
                if colors & (1 << i) != 0 {
                    *n = n.saturating_add(u64::from(entry.count));
                }
            }
        }
    }
    let mut order = [0usize, 1, 2, 3, 4];
    // A stable sort keeps the order of the colors.
    order.sort_by_key(|&i| std::cmp::Reverse(symbols[i]));
    (1 << order[0]) | (1 << order[1])
}

/// `card` as it is in a deck for which the colors `mask` were chosen: without its mana abilities
/// that only make one mana of another color.
pub(crate) fn with_colors(card: &Card, mask: u8) -> Card {
    let other = |a: &AbilityAST| {
        let AbilityAST::Activated(a) = a else {
            return false;
        };
        let [Instruction::NativeEffect(call)] = a.effect.as_slice() else {
            return false;
        };
        let made = call.params.get("chosenColor").and_then(|c| c.as_str());
        call.id == "native.mana.add"
            && (LETTERS.iter().position(|l| Some(*l) == made)).is_some_and(|i| mask & (1 << i) == 0)
    };
    let mut own = card.clone();
    for face in &mut own.faces {
        face.abilities.retain(|a| !other(a));
    }
    // The hash belongs to what the definition says now.
    own.seal().unwrap_or_else(|_| card.clone())
}
