// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The remembered choices of one object, for the `memory` member of a view (REQ-NET-002,
//! REQ-CORE-007).
//!
//! Only choices are public for identifiable objects, except those made in secret. Spell history and the linked store
//! may contain references to hidden objects.

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::ids::PlayerId;

use super::ids::player_wire;
use super::schema::MemoryChoiceView;
use crate::memory::{ChoiceValue, Memory};

/// The choices of `memory` that a viewer who sees what `subjects` see may know: a choice made in
/// secret only if one of them knows it. `None` is the omniscient state.
pub(super) fn choices_of(
    memory: &Memory,
    subjects: Option<&BTreeSet<PlayerId>>,
) -> BTreeMap<String, MemoryChoiceView> {
    memory
        .choices()
        .filter(|(key, _)| subjects.is_none_or(|s| memory.knows_choice(key, s)))
        .map(|(key, choice)| {
            let (kind, value) = match choice {
                ChoiceValue::Color(s) => ("COLOR", s.clone()),
                ChoiceValue::CreatureType(s) => ("CREATURE_TYPE", s.clone()),
                ChoiceValue::CardType(s) => ("CARD_TYPE", s.clone()),
                ChoiceValue::CardName(s) => ("CARD_NAME", s.clone()),
                ChoiceValue::Player(p) => ("PLAYER", player_wire(*p)),
                ChoiceValue::Number(n) => ("NUMBER", n.to_string()),
                ChoiceValue::Mode(n) => ("MODE", n.to_string()),
                ChoiceValue::Anchor(s) => ("ANCHOR", s.clone()),
                ChoiceValue::Object(id) => ("OBJECT", super::ids::object_wire(*id)),
            };
            (
                key.to_owned(),
                MemoryChoiceView {
                    kind: kind.to_owned(),
                    value,
                },
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// REQ-NET-002, REQ-CORE-007: choices are ordered across both stores, including after
    /// overwriting a key with the other persistence and without exposing the spell history.
    #[test]
    fn req_net_002_choices_merge_by_key_and_preserve_wire_bytes() {
        let mut memory = Memory::new();
        assert!(memory.choices().next().is_none());
        memory.set_choice("c", ChoiceValue::Number(4));
        memory.set_persistent_choice("a", ChoiceValue::Mode(0));
        memory.set_choice("b", ChoiceValue::Mode(3));
        memory.set_persistent_choice("c", ChoiceValue::Number(-4));
        memory.set_choice("a", ChoiceValue::Anchor("east".to_owned()));
        memory.set_persistent_choice("aa", ChoiceValue::Color("U".to_owned()));
        memory.set_spell_history(crate::memory::SpellHistory {
            cast_face: Some("private".to_owned()),
            ..Default::default()
        });
        let mut keys = Vec::new();
        for (key, value) in memory.choices() {
            keys.push(key);
            assert_eq!(memory.choice(key), Some(value));
        }
        assert_eq!(keys, ["a", "aa", "b", "c"]);
        assert_eq!(
            serde_json::to_string(&choices_of(&memory, None)).expect("json"),
            r#"{"a":{"kind":"ANCHOR","value":"east"},"aa":{"kind":"COLOR","value":"U"},"b":{"kind":"MODE","value":"3"},"c":{"kind":"NUMBER","value":"-4"}}"#
        );
    }
}
