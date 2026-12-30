// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The whole-clause shapes of compound.pest and the wider trigger subjects. tests_event_b.json
//! pins the complete AST of one invented text for each, and lists near misses that stay residue.
use super::*;
use crate::import::normalize::normalize_card;
use serde_json::{Value, json};

fn parse(type_line: &str, text: &str) -> ParsedCard {
    let mut raw = json!({
        "oracle_id":"00000000-0000-0000-0000-000000000092", "name":"Synthetic Probe",
        "layout":"normal","type_line":type_line,"oracle_text":text,
        "mana_cost":if type_line == "Land" { "" } else { "{X}{2}" },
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
    let all: Value = serde_json::from_str(include_str!("tests_event_b.json")).unwrap();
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

/// REQ-ING-005, REQ-ING-008, REQ-DSL-013, REQ-DSL-014. Every shape keeps its targets, choices,
/// conditions, durations and amounts.
#[test]
fn req_ing_005_whole_clauses_compile_to_their_pinned_asts() {
    for (type_line, text, abilities) in cases("accept") {
        assert_eq!(asts(&type_line, &text), abilities, "{text}");
    }
}

/// REQ-ING-005, REQ-ING-010a, R11. A word that the shape cannot express leaves the whole line
/// as residue: nothing is dropped and nothing is approximated.
#[test]
fn req_ing_005_near_misses_stay_residue() {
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

fn legend(name: &str, layout: &str, text: &str) -> ParsedCard {
    let face = |name: &str| {
        json!({"name":name,"type_line":"Legendary Creature — Bear","mana_cost":"{2}",
            "oracle_text":text,"power":"2","toughness":"2"})
    };
    let mut raw = face(name);
    if layout == "transform" {
        raw = json!({"name":format!("{name}, Awake // {name}, Asleep"),
            "type_line":"Legendary Creature — Bear // Legendary Creature — Bear",
            "card_faces":[face(&format!("{name}, Awake")), face(&format!("{name}, Asleep"))]});
    }
    raw["oracle_id"] = json!("00000000-0000-0000-0000-000000000094");
    raw["layout"] = json!(layout);
    Grammar::new(
        RulesVocabulary::bundled().unwrap(),
        &TokenizerConfig::default(),
    )
    .parse(&normalize_card(&raw).unwrap())
}

/// REQ-ING-005. CR 201.5c: a pair is named by its short name with a plural verb. One of the two
/// names alone is not that.
#[test]
fn req_ing_005_short_name_of_a_pair_is_the_source() {
    let whole = "Alder & Birch, Odd Pair";
    let draw =
        |who: &str| format!("Whenever a player draws a card, {who} deal 1 damage to that player.");
    let card = legend(whole, "normal", &draw("Alder & Birch"));
    assert!(card.fully_parsed(), "{:?}", card.abilities);
    let ast = serde_json::to_value(&card.abilities[0][0].ast[0]).unwrap();
    assert_eq!(ast["effect"][0]["source"], json!({"ref":"SELF"}));
    assert!(!legend(whole, "normal", &draw("Alder")).fully_parsed());
    assert!(!legend(whole, "normal", &draw("Birch")).fully_parsed());
}

/// REQ-ING-005. CR 201.5c, 712.8a: both faces of one legend share a short name.
#[test]
fn req_ing_005_two_faces_share_a_short_name() {
    let card = legend(
        "Zorvak",
        "transform",
        "Whenever Zorvak attacks, draw a card.",
    );
    assert!(card.fully_parsed(), "{:?}", card.abilities);
    assert_eq!(card.abilities.len(), 2);
    for face in &card.abilities {
        let ast = serde_json::to_value(&face[0].ast[0]).unwrap();
        assert_eq!(ast["trigger"]["event"]["subject"], json!({"ref":"SELF"}));
    }
}
