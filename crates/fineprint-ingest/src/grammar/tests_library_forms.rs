// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The library shapes: library_forms.pest and the further search, look, movement and copy words.
//! tests_library_forms.json pins the complete AST of one invented text for each, and lists near
//! misses that stay residue.
use super::*;
use crate::import::normalize::normalize_card;
use serde_json::{Value, json};

fn parse(type_line: &str, text: &str) -> ParsedCard {
    let mut raw = json!({
        "oracle_id":"00000000-0000-0000-0000-000000000094", "name":"Synthetic Prism",
        "layout":"normal","type_line":type_line,"oracle_text":text,"mana_cost":"{X}{2}",
    });
    if type_line.starts_with("Creature") {
        raw["power"] = json!("2");
        raw["toughness"] = json!("2");
    }
    Grammar::new(
        RulesVocabulary::bundled().unwrap(),
        &TokenizerConfig::default(),
    )
    .parse(&normalize_card(&raw).unwrap())
}

fn cases(group: &str) -> Vec<(String, String, Value)> {
    let all: Value = serde_json::from_str(include_str!("tests_library_forms.json")).unwrap();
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

/// REQ-ING-005, REQ-DSL-013, REQ-DSL-014. Every shape keeps its targets, choices, conditions and
/// amounts.
#[test]
fn req_ing_005_library_shapes_compile_to_their_pinned_asts() {
    for (type_line, text, abilities) in cases("accept") {
        let card = parse(&type_line, &text);
        assert!(card.fully_parsed(), "{text}: {:?}", card.abilities);
        let asts: Value = card.abilities[0]
            .iter()
            .map(|line| serde_json::to_value(&line.ast).unwrap())
            .collect();
        assert_eq!(asts, abilities, "{text}");
    }
}

/// REQ-ING-005, REQ-ING-010a, R11. A word that the shape cannot express leaves the whole line
/// as residue: nothing is dropped and nothing is approximated.
#[test]
fn req_ing_005_library_near_misses_stay_residue() {
    for (type_line, text, _) in cases("reject") {
        assert!(!parse(&type_line, &text).fully_parsed(), "{text}");
    }
}
