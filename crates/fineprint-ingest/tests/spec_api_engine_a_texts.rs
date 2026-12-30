// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Texts about opening hands, casting bans by mana value and repeated loyalty abilities
//! (REQ-ING-005; CR 103.6, 606.3).

use fineprint_dsl::vocab::RulesVocabulary;
use fineprint_ingest::{
    grammar::Grammar, import::normalize::normalize_card, tokenize::TokenizerConfig,
};
use serde_json::{Value, json};

/// The abilities of an artifact named "Synthetic Prism" with `text`; `None` if text is left over.
fn read(text: &str) -> Option<Value> {
    let config = TokenizerConfig::default();
    let grammar = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
    let card = json!({"oracle_id":"00000000-0000-0000-0000-00000000000a","layout":"normal",
        "name":"Synthetic Prism","type_line":"Artifact","mana_cost":"{3}","oracle_text":text});
    let parsed = grammar.parse(&normalize_card(&card).unwrap());
    let line = &parsed.abilities[0][0];
    line.residue.is_empty().then(|| json!(line.ast))
}

/// REQ-ING-005, CR 103.6a: every term is kept, and a text with another term is not read.
#[test]
fn req_ing_005_beginning_the_game_on_the_battlefield() {
    let start = "If Synthetic Prism is in your opening hand";
    let begin = "you may begin the game with";
    let plain = read(&format!("{start}, {begin} her on the battlefield.")).unwrap();
    assert_eq!(plain[0]["keyword"], "BEGIN_ON_BATTLEFIELD");
    assert!(plain[0]["params"].is_null());
    let terms = read(&format!(
        "{start} and you're not the starting player, {begin} Synthetic Prism on the battlefield \
         with a fate counter on it. If you do, exile a card from your hand."
    ))
    .unwrap();
    assert_eq!(
        terms[0]["params"],
        json!({"counter":"fate","exileFromHand":true,"notStarting":true})
    );
    for other in [
        "it on the battlefield tapped.",
        "it on the battlefield with two fate counters on it.",
        "it on the battlefield. If you do, exile two cards from your hand.",
    ] {
        assert!(
            read(&format!("{start}, {begin} {other}")).is_none(),
            "{other}"
        );
    }
}

/// REQ-ING-005, CR 103.6b: one trigger for each opponent.
#[test]
fn req_ing_005_the_first_spell_of_each_opponent() {
    let a = read(
        "You may reveal Synthetic Prism from your opening hand. If you do, when each opponent \
         casts their first spell of the game, counter that spell unless that player pays {5}.",
    )
    .unwrap();
    assert_eq!(a[0]["keyword"], "REVEAL_FROM_OPENING_HAND");
    assert_eq!(a[0]["params"]["perOpponent"], true);
    let event = &a[0]["params"]["delayed"]["trigger"]["event"];
    assert_eq!(event["kind"], "CAST");
}

/// REQ-ING-005: who may not cast, and which spells.
#[test]
fn req_ing_005_casting_bans_by_mana_value() {
    for (text, cmp, players) in [
        (
            "Your opponents can't cast artifact spells with mana value 6 or greater.",
            "GE",
            json!({"ref":"EACH_OPPONENT"}),
        ),
        (
            "Players can't cast spells with mana value 1 or less.",
            "LE",
            json!({"players":"ALL_PLAYERS"}),
        ),
    ] {
        let a = read(text).unwrap();
        let rule = &a[0]["effects"][0];
        assert_eq!(rule["kind"], "PROHIBITION", "{text}");
        assert_eq!(rule["players"], players, "{text}");
        assert_eq!(rule["objects"]["conditions"][0]["cmp"], cmp, "{text}");
    }
}

/// REQ-ING-005, CR 606.3.
#[test]
fn req_ing_005_loyalty_abilities_twice() {
    let a = read(
        "You may activate the loyalty abilities of Synthetic Prism twice each turn rather than \
         only once.",
    )
    .unwrap();
    assert_eq!(a[0]["effects"][0]["action"], "LOYALTY_TWICE");
}
