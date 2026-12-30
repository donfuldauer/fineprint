// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The amounts of quantity_forms.pest. tests_quantity_forms.json
//! pins the complete AST of one invented text for each, and lists near misses that stay residue.
use super::*;
use crate::import::normalize::normalize_card;
use serde_json::{Value, json};

fn parse(type_line: &str, text: &str) -> ParsedCard {
    let mut raw = json!({
        "oracle_id":"00000000-0000-0000-0000-000000000094", "name":"Synthetic Probe",
        "layout":"normal","type_line":type_line,"oracle_text":text,
        "mana_cost":if type_line == "Land" { "" } else { "{X}{2}" },
    });
    if type_line.starts_with("Creature") {
        raw["power"] = json!("2");
        raw["toughness"] = json!("2");
    }
    if type_line == "Luminary" {
        raw["loyalty"] = json!("3");
    }
    Grammar::new(
        RulesVocabulary::bundled().unwrap(),
        &TokenizerConfig::default(),
    )
    .parse(&normalize_card(&raw).unwrap())
}

fn cases(group: &str) -> Vec<(String, String, Value)> {
    let all: Value = serde_json::from_str(include_str!("tests_quantity_forms.json")).unwrap();
    all[group]
        .as_array()
        .unwrap()
        .iter()
        .map(|case| {
            let field = |name: &str| case[name].as_str().unwrap().to_owned();
            (field("type"), field("text"), case["abilities"].clone())
        })
        .collect()
}

fn asts(type_line: &str, text: &str) -> Value {
    let card = parse(type_line, text);
    assert!(card.fully_parsed(), "{text}: {:?}", card.abilities);
    card.abilities[0]
        .iter()
        .map(|line| serde_json::to_value(&line.ast).unwrap())
        .collect()
}

/// REQ-ING-005, REQ-ING-008, REQ-DSL-013. CR 107.1b, 107.3i, 601.2c, 601.2d, 608.2h. Every shape keeps its targets, choices,
/// conditions, durations and amounts.
#[test]
fn req_ing_005_quantity_forms_compile_to_their_pinned_asts() {
    for (type_line, text, abilities) in cases("accept") {
        assert_eq!(asts(&type_line, &text), abilities, "{text}");
    }
}

/// REQ-ING-005, REQ-ING-010a, R11. A word that the shape cannot express leaves the whole line
/// as residue: nothing is dropped and nothing is approximated.
#[test]
fn req_ing_005_quantity_forms_near_misses_stay_residue() {
    for (type_line, text, _) in cases("reject") {
        let card = parse(&type_line, &text);
        assert!(!card.fully_parsed(), "{text}");
        assert!(
            card.abilities[0]
                .iter()
                .any(|line| !line.residue.is_empty() && line.ast.is_empty()),
            "{text}"
        );
    }
}

/// REQ-ING-005, REQ-DSL-005. CR 107.3i, 601.2c. The definition of a number of targets stays on the
/// slot, and an ability that uses the announced X keeps the announced one.
#[test]
fn req_dsl_005_a_defined_number_of_targets_stays_on_its_slot() {
    let defined = asts(
        "Sorcery",
        "Tap up to X target creatures, where X is the number of Swamps you control.",
    );
    assert!(defined[0][0]["targets"][0]["xBound"]["upTo"]["COUNT"].is_object());
    assert!(!defined[0][0]["effect"].to_string().contains("withX"));
    let announced = asts("Sorcery", "Tap up to X target creatures.");
    assert_eq!(announced[0][0]["targets"][0]["xBound"], "UP_TO");
}

/// REQ-ING-004, REQ-ING-005. CR 201.5c. A shortened name can leave out a middle word, end with an
/// initial's full stop, or be the name of a pair with a plural verb. Another word is no name.
#[test]
fn req_ing_004_a_shortened_name_means_the_card() {
    let read = |name: &str, text: &str| {
        let raw = json!({
            "oracle_id":"00000000-0000-0000-0000-000000000095", "name":name, "layout":"normal",
            "type_line":"Legendary Creature — Construct","oracle_text":text,"mana_cost":"{2}",
            "power":"1","toughness":"2",
        });
        Grammar::new(
            RulesVocabulary::bundled().unwrap(),
            &TokenizerConfig::default(),
        )
        .parse(&normalize_card(&raw).unwrap())
        .fully_parsed()
    };
    for (name, text) in [
        (
            "Zorvak Quill Example",
            "Whenever Zorvak Example attacks, draw a card.",
        ),
        (
            "Zorvak and Mira",
            "When Zorvak and Mira enter, draw two cards.",
        ),
    ] {
        assert!(read(name, text), "{name}: {text}");
    }
    assert!(!read(
        "Zorvak Quill Example",
        "Whenever Zorvak Mira attacks, draw a card."
    ));
}
