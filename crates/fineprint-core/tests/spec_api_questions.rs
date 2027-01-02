// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-DSL-010, REQ-CAST-001: the questions a resolution asks. A "may" says what it offers
//! (CR 608.2d), nobody is asked to pay what can't be paid (CR 118.3), nobody orders cards that are
//! shuffled next (CR 401.4, 701.24a), and a paid cost is reported by what was paid.

#[path = "spec_api_hand_support.rs"]
mod hand;

use fineprint_core::api::IRulesEngine;
use fineprint_core::choice::ChoicePayload as Q;
use fineprint_core::view::Viewer;
use hand::*;
use serde_json::{Value, json};

fn you() -> Value {
    json!({"ref": "CONTROLLER"})
}
fn lit(n: i64) -> Value {
    json!({"LITERAL": n})
}
fn draw() -> Value {
    json!({"op": "DRAW", "player": you(), "count": lit(1)})
}
fn may(body: Value) -> Value {
    json!({"op": "MAY", "player": you(), "body": body})
}
fn in_hand() -> Value {
    json!({"zones": ["HAND"], "pred": "OWNED_BY", "player": you()})
}
fn one_of(selector: Value) -> Value {
    json!({"chooser": you(), "kind": "OBJECTS", "hidden": true, "min": lit(1), "max": lit(1),
        "candidates": {"SELECTOR": selector}})
}

/// The questions other than priority that resolving `effect` asks, with the spell and `extra`
/// copies of it in hand and `library` more in the library.
fn asked(effect: Value, extra: u32, library: u32) -> Vec<Q> {
    let spell = sorcery("test.spell", Value::Null, effect, &[]);
    let mut t = Table::new(&[(spell, 1 + extra + library)], 2, library);
    t.asked.clear();
    t.act("test.spell", None);
    t.asked.into_iter().map(|(_, _, payload)| payload).collect()
}

fn words(asked: &[Q]) -> Vec<&str> {
    (asked.iter())
        .filter_map(|q| match q {
            Q::ChooseOptionalTrigger { description } => Some(description.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn an_optional_part_says_what_it_offers() {
    let search = json!({"op": "SEARCH_LIBRARY", "player": you(), "count": lit(1),
        "selector": {"zones": ["LIBRARY"], "pred": "IS_CREATURE"}, "toZone": "HAND"});
    let shuffle = json!({"op": "SHUFFLE", "player": you()});
    let sacrifice = json!({"op": "SACRIFICE", "player": you(), "count": lit(1),
        "selector": {"zones": ["BATTLEFIELD"], "pred": "IS_PERMANENT"}});
    let put = json!({"op": "MOVE", "objects": in_hand(), "toZone": "BATTLEFIELD",
        "choice": one_of(in_hand())});
    let discard = json!({"op": "DISCARD", "player": you(), "count": lit(1)});
    for (body, said) in [
        (json!([search, shuffle]), "Search your library"),
        (json!([draw()]), "Draw a card"),
        (json!([draw(), discard]), "Draw a card, then discard a card"),
        (json!([sacrifice]), "Sacrifice a permanent"),
        (
            json!([put]),
            "Put a card from your hand onto the battlefield",
        ),
    ] {
        let questions = asked(json!([may(body)]), 1, 2);
        assert_eq!(words(&questions).first(), Some(&said), "{questions:?}");
    }
}

#[test]
fn a_payment_that_cannot_be_made_is_not_asked() {
    let unless = |cost: Value| {
        json!({"op": "UNLESS", "payer": you(), "cost": [cost], "ifPaid": [draw()],
            "body": [{"op": "GAIN_LIFE", "player": you(), "amount": lit(1)}]})
    };
    let permanent = json!({"zones": ["BATTLEFIELD"], "pred": "HAS_CARD_TYPE",
        "value": {"name": "Artifact"}});
    let shown = json!({"zones": ["HAND", "BATTLEFIELD"], "pred": "HAS_SUBTYPE",
        "value": {"name": "Beast"}});
    for cost in [
        json!({"cost": "DISCARD", "count": lit(1), "selector": {"zones": ["HAND"]}}),
        json!({"cost": "SACRIFICE", "count": lit(1), "selector": permanent}),
        json!({"cost": "BEHOLD", "exile": false, "selector": shown}),
        json!({"cost": "BLIGHT", "amount": lit(2)}),
        json!({"cost": "PAY_LIFE", "amount": lit(90)}),
    ] {
        let questions = asked(json!([unless(cost.clone())]), 0, 2);
        assert!(questions.is_empty(), "{cost} {questions:?}");
    }
    // Only mana is short: the player may still make some.
    let mana = json!({"cost": "PAY_MANA", "mana": "{5}"});
    let questions = asked(json!([unless(mana)]), 0, 2);
    assert!(
        matches!(questions.as_slice(), [Q::PayManaAndCosts { .. }]),
        "{questions:?}"
    );
}

#[test]
fn a_blight_cost_says_its_number() {
    let creature = card("test.body", "Creature", &[], "{0}", json!([]));
    let effect = json!([{"op": "UNLESS", "payer": you(),
        "cost": [{"cost": "BLIGHT", "amount": lit(2)}], "body": [draw()]}]);
    let spell = sorcery("test.spell", Value::Null, effect, &[]);
    let mut t = Table::new(&[(spell, 1), (creature, 3)], 2, 2);
    t.act("test.body", None);
    t.asked.clear();
    t.act("test.spell", None);
    assert!(
        t.asked.iter().any(|(_, _, q)| matches!(q,
            Q::PayManaAndCosts { locked_total, .. } if locked_total == "{0}, BLIGHT 2")),
        "{:?}",
        t.asked
    );
}

#[test]
fn cards_that_are_shuffled_next_are_not_ordered() {
    let own = json!({"player": {"players": "ALL_PLAYERS"}, "pred": "OWNED_BY",
        "zones": ["HAND", "GRAVEYARD"]});
    let away = json!({"op": "MOVE", "objects": own, "toZone": "LIBRARY"});
    let shuffle = json!({"op": "SHUFFLE", "player": {"players": "ALL_PLAYERS"}});
    let ordered = |q: &Q| matches!(q, Q::OrderCards { .. });
    assert!(!asked(json!([away, shuffle]), 3, 0).iter().any(ordered));
    let inside = json!([may(json!([away, shuffle]))]);
    assert!(!asked(inside, 3, 0).iter().any(ordered));
    // Without the shuffle the order is the owner's.
    assert!(asked(json!([away]), 3, 0).iter().any(ordered));
}

#[test]
fn an_explored_card_is_named_by_what_it_is() {
    let enters = json!({"mode": "EVENT", "event": {"kind": "ENTERS", "subject": {"ref": "SELF"}}});
    let explore = json!([{"op": "EXPLORE", "objects": {"ref": "SELF"}}]);
    let ability = json!([{"kind": "TRIGGERED", "abilityId": "e", "trigger": enters,
        "effect": explore}]);
    let explorer = card("test.scout", "Creature", &[], "{0}", ability);
    let mut t = Table::new(&[(explorer, 4)], 2, 2);
    t.asked.clear();
    t.act("test.scout", None);
    let questions: Vec<_> = t.asked.iter().map(|q| q.2.clone()).collect();
    assert_eq!(
        words(&questions),
        ["Put the revealed card into your graveyard"]
    );
}

#[test]
fn a_paid_cost_lists_what_was_paid() {
    let cost = json!([{"cost": "TAP_SOURCE"}, {"cost": "PAY_LIFE", "amount": lit(1)}]);
    let ability = json!([{"kind": "ACTIVATED", "abilityId": "use", "cost": cost,
        "effect": [draw()]}]);
    let relic = card("test.relic", "Artifact", &[], "{0}", ability);
    let mut t = Table::new(&[(relic, 4)], 2, 2);
    let kinds = |t: &Table| -> Vec<Value> {
        let told = t.engine.get_domain_events(t.session, Viewer::Player(P1));
        (json!(told.unwrap()).as_array().unwrap().iter())
            .filter(|e| e["type"] == "CostPaidEvent")
            .map(|e| e["costKinds"].clone())
            .collect()
    };
    // The free cast paid no mana.
    t.begin("test.relic", None);
    assert_eq!(kinds(&t), [json!([])]);
    while t.stack_len() > 0 {
        t.step();
    }
    t.begin("test.relic", Some("use"));
    assert_eq!(kinds(&t), [json!(["TAP", "PAY_LIFE"])]);
}

#[test]
fn a_missing_question_says_nothing_about_a_hand() {
    let unless = |cost: Value| {
        json!({"op": "UNLESS", "payer": you(), "cost": [cost], "ifPaid": [draw()],
            "body": [{"op": "GAIN_LIFE", "player": you(), "amount": lit(1)}]})
    };
    let beast =
        |zones: Value| json!({"zones": zones, "pred": "HAS_SUBTYPE", "value": {"name": "Beast"}});
    // A card is in hand, but not one that pays. The other player can't know that.
    for cost in [
        json!({"cost": "DISCARD", "count": lit(1), "selector": beast(json!(["HAND"]))}),
        json!({"cost": "BEHOLD", "exile": false, "selector": beast(json!(["HAND", "BATTLEFIELD"]))}),
    ] {
        let questions = asked(json!([unless(cost.clone())]), 1, 2);
        assert!(
            matches!(questions.first(), Some(Q::PayManaAndCosts { .. })),
            "{cost} {questions:?}"
        );
    }
}
