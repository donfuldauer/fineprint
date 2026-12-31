// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Lines that the parts of parts/ read together. tests_parts.json pins the complete AST of invented
//! texts, and lists texts whose parts don't fit, which stay residue.
use super::*;
use crate::import::normalize::normalize_card;
use serde_json::{Value, json};

fn parse(type_line: &str, text: &str) -> ParsedCard {
    let mut raw = json!({
        "oracle_id":"00000000-0000-0000-0000-000000000093", "name":"Synthetic Probe",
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
    let all: Value = serde_json::from_str(include_str!("tests_parts.json")).unwrap();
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

/// REQ-ING-005, REQ-ING-006, REQ-DSL-013. CR 109.5, 603.2, 608.2h. Every step keeps its targets, choices, conditions
/// and amounts, and a word for an earlier step means what that step found.
#[test]
fn req_ing_005_parts_compile_to_their_pinned_asts() {
    for (type_line, text, abilities) in cases("accept") {
        assert_eq!(asts(&type_line, &text), abilities, "{text}");
    }
}

/// REQ-ING-005, REQ-ING-010a, R11. A part without a reading, or one that could mean several
/// things, leaves the whole line as residue: nothing is dropped and nothing is approximated.
#[test]
fn req_ing_005_parts_near_misses_stay_residue() {
    for (type_line, text, _) in cases("residue") {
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
