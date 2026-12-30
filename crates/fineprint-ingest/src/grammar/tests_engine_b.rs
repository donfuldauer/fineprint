// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Damage, chosen types, equivalent wordings and results of chance. tests_engine_b.json pins the
//! complete AST of one invented text for each shape, and lists near misses that stay residue.
use super::*;
use crate::import::normalize::normalize_card;
use serde_json::{Value, json};

fn parse(type_line: &str, text: &str) -> ParsedCard {
    let mut raw = json!({
        "oracle_id":"00000000-0000-0000-0000-000000000094", "name":"Synthetic Prism",
        "layout":"normal","type_line":type_line,"oracle_text":text,"mana_cost":"{3}",
    });
    if type_line.contains("Creature") {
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
    let all: Value = serde_json::from_str(include_str!("tests_engine_b.json")).unwrap();
    let field = |case: &Value, name: &str| case[name].as_str().unwrap().to_owned();
    let list = all[group].as_array().unwrap();
    list.iter()
        .map(|case| {
            (
                field(case, "type"),
                field(case, "text"),
                case["abilities"].clone(),
            )
        })
        .collect()
}

/// REQ-ING-005, REQ-ING-008, REQ-DSL-009, REQ-DSL-011, REQ-DSL-013, REQ-DSL-014. Every shape keeps
/// its targets, choices, conditions, durations, limits and amounts.
#[test]
fn req_ing_005_engine_b_shapes_compile_to_their_pinned_asts() {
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

/// REQ-ING-005, REQ-ING-010a, R11. A word that no shape can express leaves its whole line as
/// residue: nothing is dropped and nothing is approximated.
#[test]
fn req_ing_005_engine_b_near_misses_stay_residue() {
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
