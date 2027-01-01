// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Finds words in the JSON text of the abilities of every card of the match. The rules ask for
//! them at most events, and writing that text takes far longer than the rest of an event.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::{Arc, Mutex, PoisonError, Weak};

use fineprint_base::ids::CardId;
use fineprint_dsl::ability::AbilityAST;
use fineprint_dsl::card::CardDefinitionDSL;

type Defs = BTreeMap<CardId, CardDefinitionDSL>;

/// The text of the definitions of a match, kept until they change. It only saves time: clones of a
/// world share it, and it is never compared, encoded or hashed.
#[derive(Clone, Debug, Default)]
pub(in crate::api) struct CardTexts(Arc<Mutex<Known>>);

#[derive(Debug, Default)]
struct Known {
    /// What `text` was written from. Changing shared definitions moves them to another place, and
    /// this keeps the old place from being used again, so the same place means the same content.
    of: Weak<Defs>,
    /// One ability per line.
    text: String,
    found: BTreeMap<String, bool>,
}

/// The JSON text of an ability, empty if it can't be written.
fn json(ability: &AbilityAST) -> String {
    serde_json::to_string(ability).unwrap_or_default()
}

impl CardTexts {
    /// Whether the JSON text of an ability of `defs` has `word`.
    pub(super) fn has(&self, defs: &Arc<Defs>, word: &str) -> bool {
        let mut known = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if !std::ptr::eq(known.of.as_ptr(), Arc::as_ptr(defs)) {
            let mut text = String::new();
            let abilities = defs.values().flat_map(|d| &d.faces);
            for ability in abilities.flat_map(|f| &f.abilities) {
                // Writing to a string can't fail. JSON text has no line breaks.
                let _ = writeln!(text, "{}", json(ability));
            }
            *known = Known {
                of: Arc::downgrade(defs),
                text,
                found: BTreeMap::new(),
            };
        }
        if let Some(&found) = known.found.get(word) {
            return found;
        }
        let found = known.text.contains(word);
        known.found.insert(word.to_owned(), found);
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::test_support::defs;
    use serde_json::json;

    /// REQ-CORE-001. The answer follows the definitions, also when the world changes its own or
    /// another world asks with other ones.
    #[test]
    fn req_core_001_words_follow_the_definitions() {
        let mut card = defs().remove(0);
        card.faces[0].abilities.clear();
        let mut mine: Arc<Defs> = Arc::new([(CardId::new(1), card)].into());
        let texts = CardTexts::default();
        assert!(!texts.has(&mine, "\"test.word\""));
        let theirs = Arc::clone(&mine);
        for shared in [true, false] {
            let kept = shared.then(|| Arc::clone(&mine));
            let ability = json!({"kind": "SPELL", "abilityId": "test.word", "effect": [
                {"op": "DRAW", "player": {"ref": "CONTROLLER"}, "count": {"LITERAL": 1}}]});
            let ability: AbilityAST = serde_json::from_value(ability).unwrap();
            let faces = &mut Arc::make_mut(&mut mine).values_mut().next().unwrap().faces;
            faces[0].abilities.push(ability);
            assert!(texts.has(&mine, "\"test.word\""));
            assert!(texts.clone().has(&mine, "\"DRAW\""));
            assert!(!texts.has(&theirs, "\"test.word\""));
            assert!(texts.has(&mine, "\"test.word\""));
            let faces = &mut Arc::make_mut(&mut mine).values_mut().next().unwrap().faces;
            faces[0].abilities.clear();
            assert!(!texts.has(&mine, "\"test.word\""));
            drop(kept);
        }
    }
}
