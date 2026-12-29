// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Alternative and additional prices that pick objects take part in the one assignment of objects
//! to cost items (issue #448; REQ-CAST-001, REQ-API-002, REQ-CORE-001; CR 118.3, 601.2h, 602.2b):
//! the offer, the candidates and the default count them, whatever the order of entry. Public match
//! API only; synthetic cards only.

#[path = "spec_api_cost_assignment_support.rs"]
mod support;

use support::*;

const SPELL: &str = "test.spell";

fn pay_life(n: i64) -> Value {
    json!({"cost":"PAY_LIFE","amount":lit(n)})
}
/// A required additional price of the spell itself, with the payment that may replace it.
fn price(id: &str, cost: &Value, otherwise: Option<&Value>) -> Value {
    let mut rule = json!({"type":"RULE","kind":"ADDITIONAL_COST_REQUIRE",
        "keyword":format!("ADDITIONAL.{id}"),"optional":false,"cost":cost});
    if let Some(other) = otherwise {
        rule["fallbackCost"] = other.clone();
    }
    json!({"kind":"STATIC","abilityId":id,"functionsIn":["STACK"],"effects":[rule]})
}
/// A spell "gain 1 life" for {0} with these prices in hand, and these permanents.
fn table(prices: &[Value], names: &[&str]) -> (Game, ObjectId) {
    let run = json!({"kind":"SPELL","abilityId":"z","effect":
        [{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":lit(1)}]});
    let abilities = json!([&[run], prices].concat());
    let spell = costing(card(SPELL, &["Sorcery"], &[], 0, abilities), "{0}");
    let mut g = Game::new(vec![spell]);
    for name in names {
        g.spawn(name);
    }
    let it = g.put_new(SPELL, ZoneId::Hand(P1), "hands");
    (g, it)
}
fn cast(g: &Game, it: ObjectId) -> Option<R> {
    let ChoicePayload::PriorityAction { actions, .. } = g.request().payload else {
        panic!("not priority")
    };
    actions
        .into_iter()
        .find(|a| matches!(a, R::InitiateCast { object, .. } if *object == it))
}

/// REQ-CAST-001, REQ-API-002, REQ-CORE-001, CR 118.3, 601.2h: a price "sacrifice a creature, or
/// pay 3 life" next to the price "sacrifice a creature with power 3 or more". One creature can't
/// pay both, so with a lone 5/5 the replacement is the default and the spell stays castable.
#[test]
fn req_cast_001_a_replaceable_price_shares_its_objects_with_another_price() {
    let either = price(
        "a",
        &json!([sacrifice(&creatures(), 1)]),
        Some(&json!([pay_life(3)])),
    );
    let large = price("b", &json!([sacrifice(&big(), 1)]), None);
    for prices in orders(&[either, large]) {
        let (g, it) = table(&prices, &[SMALL, SMALL]);
        assert_eq!(cast(&g, it), None, "nothing pays the second price");

        let mut hashes = vec![];
        for _ in 0..2 {
            let (mut g, it) = table(&prices, &[LARGE]);
            let action = cast(&g, it).expect("life and the 5/5 pay");
            g.answer(action);
            g.settle();
            assert_eq!(g.life(), 20 - 3 + 1, "the default pays life");
            assert!(g.board(LARGE).is_empty());
            hashes.push(g.state_hash());
        }
        assert_eq!(hashes[0], hashes[1], "the same answers, the same state");

        // Announcing the sacrifice: both creatures go, and the 5/5 is kept for its own price.
        for names in orders(&[SMALL, SMALL, LARGE]) {
            let (mut g, it) = table(&prices, &names);
            let action = cast(&g, it).expect("offered");
            g.answer(action);
            let r = g.request();
            let ChoicePayload::ChooseCostsAndX { .. } = &r.payload else {
                panic!("no cost question: {r:?}")
            };
            g.answer(R::ConfigureCosts {
                alternative: None,
                additional: vec![0],
                x: None,
                symbol_options: vec![],
                harmonize: None,
            });
            // Whichever price is paid first, only the 2/2s are a choice.
            let r = g.next_pick().expect("two can pay");
            assert_eq!(candidates(&r), g.board(SMALL), "{names:?}");
            g.settle();
            assert_eq!(g.life(), 21, "{names:?}");
            assert_eq!(g.board(SMALL).len(), 1, "{names:?}");
            assert!(g.board(LARGE).is_empty(), "{names:?}");
        }
    }
}

/// REQ-CAST-001, REQ-API-002, CR 602.2b, 601.2h: an activation cost with a choice of payments. The
/// sacrifice is the default only if another creature is left for the second item.
#[test]
fn req_cast_001_a_choice_of_payments_counts_the_rest_of_the_cost() {
    let choice = json!({"cost":"PAY_ONE_OF",
        "options":[sacrifice(&creatures(), 1), pay_life(3)]});
    let cost = json!([choice, sacrifice(&big(), 1)]);
    for (names, life) in [
        (vec![LARGE], 20 - 3 + 1),
        (vec![SMALL, LARGE], 21),
        (vec![LARGE, SMALL], 21),
    ] {
        let (mut g, id, _) = Game::board_of(&cost, &[], &names);
        g.begin(id);
        g.settle();
        assert_eq!(g.life(), life, "{names:?}");
        assert!(g.board(SMALL).is_empty() && g.board(LARGE).is_empty());
    }
    let (g, id, _) = Game::board_of(&cost, &[], &[SMALL, SMALL]);
    assert!(!g.offered(id, "go"));
}

/// REQ-CAST-001, REQ-API-002, CR 602.2b, 601.2h: "return two creatures" before "sacrifice a
/// creature with power 3 or more": the 5/5 is no candidate for the first item.
#[test]
fn req_cast_001_returning_several_objects_leaves_the_one_needed_later() {
    let back = json!({"cost":"RETURN_TO_HAND","selector":creatures(),"count":lit(2)});
    let cost = json!([back, sacrifice(&big(), 1)]);
    for cost in shapes(&cost) {
        for names in orders(&[SMALL, SMALL, LARGE]) {
            let (mut g, id, _) = Game::board_of(&cost, &[], &names);
            g.pay(id);
            assert_eq!(g.count("hands", SMALL), 2, "{names:?} {cost}");
            assert_eq!(g.count("graveyards", LARGE), 1, "{names:?} {cost}");
        }
        let (mut g, id, _) = Game::board_of(&cost, &[], &[LARGE, SMALL, SMALL, SMALL]);
        g.begin(id);
        let r = g.next_pick().expect("three can pay");
        assert_eq!(candidates(&r), g.board(SMALL), "{cost}");
        for names in [vec![SMALL, LARGE], vec![SMALL, SMALL, SMALL]] {
            let (g, id, _) = Game::board_of(&cost, &[], &names);
            assert!(!g.offered(id, "go"), "{names:?} {cost}");
        }
    }
}
