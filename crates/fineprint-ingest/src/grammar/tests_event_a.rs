// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The whole-clause shapes of clauses.pest. tests_event_a.json pins the complete AST of one
//! invented text for each shape, and lists near misses that must stay residue.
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
    let all: Value = serde_json::from_str(include_str!("tests_event_a.json")).unwrap();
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

/// REQ-ING-005, R4. The copy exception names the card that prints it, whatever its name is.
#[test]
fn req_ing_005_copy_exception_takes_the_printed_name() {
    let text = "You may have Other Sample enter as a copy of any artifact card in a graveyard, \
                except its name is Other Sample and it's a 1/5 Bear in addition to its other \
                types. When you do, exile that card.";
    let raw = json!({"oracle_id":"00000000-0000-0000-0000-000000000093","name":"Other Sample",
        "layout":"normal","type_line":"Creature","mana_cost":"{2}","oracle_text":text,
        "power":"2","toughness":"2"});
    let card = Grammar::new(
        RulesVocabulary::bundled().unwrap(),
        &TokenizerConfig::default(),
    )
    .parse(&normalize_card(&raw).unwrap());
    assert!(card.fully_parsed(), "{:?}", card.abilities);
    let ast = serde_json::to_value(&card.abilities[0][0].ast[0]).unwrap();
    assert_eq!(
        ast["replaceWith"][0]["except"]["names"],
        json!(["Other Sample"])
    );
}

/// REQ-ING-005, REQ-DSL-014. Each printed number changes only its own
/// value in the tree.
#[test]
fn req_ing_005_printed_amounts_reach_the_tree() {
    for (word, n) in [("one", 1), ("three", 3), ("four", 4)] {
        let plus = asts(
            "Sorcery",
            &format!(
                "Put any number of cards from your hand on the bottom of your library, then \
                 draw that many cards plus {word}."
            ),
        );
        assert_eq!(
            plus[0][0]["effect"][2]["count"]["MATH"]["rhs"],
            json!({"LITERAL":n})
        );
        let more = asts(
            "Artifact",
            &format!(
                "As long as you have {word} or fewer cards in hand, if you would draw one or \
                 more cards, you draw that many cards plus one instead."
            ),
        );
        assert_eq!(more[0][0]["condition"]["rhs"], json!({"LITERAL":n}));
        assert_eq!(more[0][0]["replaceWith"][0]["set"], json!({"drawExtra":1}));
    }
}
