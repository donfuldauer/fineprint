// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The shapes of joined_forms.pest and the small trigger extensions beside it. tests_joined_forms.json
//! pins the complete AST of one invented text for each, and lists near misses that stay residue.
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
    let all: Value = serde_json::from_str(include_str!("tests_joined_forms.json")).unwrap();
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

/// REQ-ING-005, REQ-ING-008, REQ-DSL-013, REQ-DSL-014. CR 109.5, 601.2i, 603.2, 608.2h. Every shape keeps its targets, choices,
/// conditions, durations and amounts.
#[test]
fn req_ing_005_joined_forms_compile_to_their_pinned_asts() {
    for (type_line, text, abilities) in cases("accept") {
        assert_eq!(asts(&type_line, &text), abilities, "{text}");
    }
}

/// REQ-ING-005, REQ-ING-010a, R11. A word that the shape cannot express leaves the whole line
/// as residue: nothing is dropped and nothing is approximated.
#[test]
fn req_ing_005_joined_forms_near_misses_stay_residue() {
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

/// REQ-ING-005. CR 607.2a, 607.4. A card that is chosen while the ability resolves is linked like a
/// target. With two exiling abilities "the exiled card" has no single meaning.
#[test]
fn req_ing_005_chosen_exile_supplies_the_returned_card() {
    let back = "When this creature leaves the battlefield, return the exiled card to the battlefield tapped under its owner's control.";
    let all = asts(
        "Creature",
        &format!("When this creature enters, exile an artifact you control.\n{back}"),
    );
    let body = &all[0][0]["effect"][0]["body"];
    let link = &all[0][0]["linkIds"][0];
    assert!(link.is_string());
    assert_eq!(body[0]["op"], "REMEMBER");
    assert_eq!(body[1]["objects"]["key"], body[0]["key"]);
    assert_eq!(body[1]["toZone"], "EXILE");
    assert_eq!(&all[1][0]["effect"][0]["objects"]["linkId"], link);
    let two = parse(
        "Creature",
        &format!(
            "When this creature enters, exile an artifact you control.\n{{T}}: Exile target land.\n{back}"
        ),
    );
    assert!(two.abilities[0][2].ast.is_empty());
}
