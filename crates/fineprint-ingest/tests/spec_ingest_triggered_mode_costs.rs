// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-ING-006, REQ-ING-008 (CR 603.3c, 603.3d, 700.2h, 118.12; issue #447, decision point 5):
//! a cost before a mode of a triggered ability in rules text becomes neither a mode `cost` nor a
//! guessed `MAY`, and is never dropped silently. Synthetic text only.

use fineprint_dsl::{
    card::{CardDefinitionDSL, SupportStatus},
    vocab::RulesVocabulary,
};
use fineprint_ingest::{
    grammar::{Grammar, ParsedCard},
    import::normalize::normalize_card,
    status::{Overrides, build},
    tokenize::TokenizerConfig,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;

const ID: &str = "00000000-0000-0000-0000-000000000001";

/// The parsed text and the definition that is built from it.
fn read(text: &str) -> (ParsedCard, CardDefinitionDSL) {
    let raw = json!({"oracle_id":ID,"name":"Synthetic Offer","layout":"normal",
        "type_line":"Artifact","mana_cost":"{2}","oracle_text":text});
    let config = TokenizerConfig::default();
    let grammar = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
    let records = [normalize_card(&raw).unwrap()];
    let parsed = grammar.parse(&records[0]);
    let mut out = build(&records, &grammar, &Overrides::default(), &BTreeMap::new()).unwrap();
    (parsed, out.definitions.remove(ID).unwrap())
}
/// Whether a mode anywhere within has a `cost`, or an instruction is a `MAY`.
fn costed_or_guessed(v: &Value) -> bool {
    match v {
        Value::Object(m) => {
            m.get("op").is_some_and(|op| op == "MAY")
                || m.get("modes")
                    .and_then(Value::as_array)
                    .is_some_and(|all| all.iter().any(|mode| mode.get("cost").is_some()))
                || m.values().any(costed_or_guessed)
        }
        Value::Array(a) => a.iter().any(costed_or_guessed),
        _ => false,
    }
}

/// REQ-ING-006, REQ-ING-008 (CR 603.3c, 603.3d, 700.2h): the cost is before the first or a later
/// mode, or before each; it is mana or another cost; the trigger is one of several.
#[test]
fn req_ing_006_a_cost_before_a_mode_of_a_trigger_is_not_compiled() {
    let triggers = [
        "When Synthetic Offer enters, choose one",
        "Whenever Synthetic Offer attacks, choose one",
        "When Synthetic Offer dies, choose one",
        "At the beginning of your upkeep, choose one",
        "When Synthetic Offer enters, choose two",
    ];
    let modes = [
        "• + {2} — Draw a card.\n• Destroy target land.",
        "• Destroy target land.\n• + {2} — Draw a card.",
        "• + {2} — Draw a card.\n• + {U} — Destroy target land.",
        "• {2} — Draw a card.\n• Destroy target land.",
        "• {2}: Draw a card.\n• Destroy target land.",
        "• Pay 2 life — Draw a card.\n• Destroy target land.",
        "• + Pay 2 life — Draw a card.\n• Destroy target land.",
        "• Sacrifice a creature — Draw a card.\n• Destroy target land.",
    ];
    for trigger in triggers {
        for modes in modes {
            let text = format!("{trigger} —\n{modes}");
            let (parsed, d) = read(&text);
            let faces = serde_json::to_value(&d.faces).unwrap();
            assert!(!costed_or_guessed(&faces), "{text}: {faces}");
            let lines = parsed.abilities.iter().flatten();
            for line in lines {
                let ast = serde_json::to_value(&line.ast).unwrap();
                assert!(!costed_or_guessed(&ast), "{text}: {ast}");
            }
            assert!(!parsed.fully_parsed(), "{text}: the cost is dropped");
            assert!(
                [SupportStatus::Partial, SupportStatus::Unsupported].contains(&d.support_status),
                "{text}: {:?}",
                d.support_status
            );
        }
    }
}

/// The controls: the check above sees a mode cost and a `MAY`, and the parts of the text are
/// read on their own, so it is the cost before the mode that is left over.
#[test]
fn req_ing_006_the_parts_of_the_text_are_read() {
    let modes = json!({"modes": {"min": 1, "max": 1, "modes": [
        {"id": "a", "effect": []}, {"id": "b", "cost": [{"cost": "TAP_SOURCE"}], "effect": []}]}});
    assert!(costed_or_guessed(&json!([modes])));
    assert!(costed_or_guessed(&json!([{"effect": [{"op": "MAY"}]}])));
    let free = json!({"cost": [], "modes": {"modes": [{"id": "a", "effect": []}]}});
    assert!(!costed_or_guessed(&free));
    for text in [
        "When Synthetic Offer enters, draw a card.",
        "Choose one —\n• Draw a card.\n• Destroy target land.",
    ] {
        let (parsed, d) = read(text);
        assert!(parsed.fully_parsed(), "{text}");
        assert!(!d.faces[0].abilities.is_empty(), "{text}");
    }
}
