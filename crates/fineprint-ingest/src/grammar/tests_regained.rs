// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Texts that a new production or a stricter registration check once took away.
use super::*;
use crate::import::normalize::normalize_card;
use serde_json::json;

fn lines(type_line: &str, text: &str) -> Vec<Value> {
    let mut raw = json!({
        "oracle_id":"00000000-0000-0000-0000-000000000094", "name":"Synthetic Probe",
        "layout":"normal","type_line":type_line,"oracle_text":text,"mana_cost":"{2}",
    });
    if type_line.starts_with("Creature") {
        raw["power"] = json!("2");
        raw["toughness"] = json!("2");
    }
    let card = Grammar::new(
        RulesVocabulary::bundled().unwrap(),
        &TokenizerConfig::default(),
    )
    .parse(&normalize_card(&raw).unwrap());
    assert!(card.fully_parsed(), "{text}: {:?}", card.abilities);
    card.abilities[0]
        .iter()
        .map(|line| serde_json::to_value(&line.ast[0]).unwrap())
        .collect()
}

/// REQ-ING-008, CR 601.2c. The spell abilities of one face announce their targets together, so each
/// target has a number of its own, and each effect names its own target.
#[test]
fn req_ing_008_spell_abilities_of_a_face_have_distinct_target_numbers() {
    let spells = lines(
        "Sorcery",
        "Destroy target artifact.\nTap up to five target creatures.",
    );
    assert_eq!(spells[0]["targets"][0]["slot"], 0);
    assert_eq!(spells[0]["effect"][0]["objects"]["slot"], 0);
    assert_eq!(spells[1]["targets"][0]["slot"], 1);
    assert_eq!(spells[1]["effect"][0]["objects"]["slot"], 1);
}

/// REQ-ING-005. A type that is added to the others is not the choice that replaces a land type.
#[test]
fn req_ing_005_a_chosen_type_can_be_added_to_the_other_types() {
    let lines = lines(
        "Creature — Golem",
        "As Synthetic Probe enters, choose a creature type.\nSynthetic Probe is the chosen type in addition to its other types.",
    );
    assert_eq!(
        lines[1]["effects"][0]["modification"],
        json!({"op":"ADD_TYPES","chosenSubtype":true})
    );
}

/// REQ-ING-005. Two groups named by a quality are not a pair of subtypes.
#[test]
fn req_ing_005_a_pair_of_controlled_qualities_is_read() {
    for text in [
        "At the beginning of your upkeep, if you control a white permanent and a green permanent, you gain 3 life.",
        "At the beginning of your upkeep, if you control a Bear creature and a non-Bear creature, you gain 3 life.",
    ] {
        let lines = lines("Enchantment", text);
        let written = lines[0].to_string();
        assert_eq!(written.matches("\"CONTROLS\"").count(), 2, "{written}");
    }
}

/// REQ-ING-005, REQ-ING-008, CR 608.2c. An alternative that repeats the actions of a sentence
/// replaces all of them. One that repeats only some of them is not read.
#[test]
fn req_ing_005_an_alternative_replaces_the_whole_sentence() {
    let whole = lines(
        "Sorcery",
        "Draw a card, then discard a card. If you control a Bear, instead draw three cards, then discard a card.",
    );
    let steps = whole[0]["effect"].as_array().unwrap();
    assert_eq!(steps.len(), 1);
    let ops = |v: &Value| -> Vec<Value> {
        v.as_array()
            .unwrap()
            .iter()
            .map(|s| s["op"].clone())
            .collect()
    };
    assert_eq!(ops(&steps[0]["then"]), ["DRAW", "DISCARD"]);
    assert_eq!(ops(&steps[0]["else"]), ["DRAW", "DISCARD"]);
    // The alternative of the last action alone leaves the first one.
    let last = lines(
        "Sorcery",
        "Draw a card. You gain 1 life. If you control a Bear, you gain 5 life instead.",
    );
    assert_eq!(ops(&last[0]["effect"]), ["DRAW", "IF"]);
}

/// REQ-ING-005, CR 107.3i. A sentence after the definition of X uses the same value.
#[test]
fn req_ing_005_a_later_sentence_uses_the_defined_x() {
    let looked = lines(
        "Creature — Golem",
        "Whenever this creature attacks, look at the top X cards of your library, where X is its toughness. You may put an artifact card with mana value X or less from among them onto the battlefield. Put the rest on the bottom of your library in a random order.",
    );
    let text = looked[0]["effect"].to_string();
    assert!(!text.contains("\"X\""), "{text}");
    assert_eq!(text.matches("\"attr\":\"TOUGHNESS\"").count(), 2, "{text}");
}

/// REQ-ING-005, CR 608.2c. "Instead" before the alternative replaces the whole sentence.
#[test]
fn req_ing_005_a_leading_instead_replaces_the_sentence() {
    let drawn = lines(
        "Creature — Golem",
        "When this creature enters, draw a card, then discard a card. If you control three or more artifacts, instead draw three cards.",
    );
    let effect = drawn[0]["effect"].as_array().unwrap();
    assert_eq!(effect.len(), 1, "{effect:?}");
    assert_eq!(effect[0]["then"].as_array().unwrap().len(), 1);
    assert_eq!(effect[0]["else"].as_array().unwrap().len(), 2);
}

/// REQ-ING-005, CR 603.12. A payment with a later trigger can name the object of the event.
#[test]
fn req_ing_005_a_paid_reflexive_trigger_names_the_event_object() {
    let paid = lines(
        "Creature — Golem",
        "Whenever another creature you control enters, you may pay {2}. When you do, put a +1/+1 counter on that creature.",
    );
    assert_eq!(paid[0]["effect"][0]["op"], "REFLEXIVE_TRIGGER");
}
