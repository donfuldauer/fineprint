// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-CORE-004, REQ-NET-001, REQ-DSL-010, REQ-CAST-001. Static abilities that let a player look at
//! the top card of their library or reveal it to every player, and a fixed cost for casting from
//! there (CR 118.9, 401.5, 601.3, #389). Black-box, with synthetic cards.

#[path = "spec_api_casting_leads_support.rs"]
mod support;

use fineprint_base::ids::ObjectId;
use fineprint_core::view::Viewer;
use fineprint_core::zones::ZoneId;
use fineprint_dsl::card::CardDefinitionDSL;
use serde_json::{Value, json};
use support::*;

/// "You may look at the top card of your library any time."
const LOOK: &str = "test.look_law";
/// "Play with the top card of your library revealed."
const REVEAL: &str = "test.reveal_law";
/// Cards that nobody has seen.
const TOP: &str = "test.top_beast";
const NEXT: &str = "test.next_beast";
const DRILL: &str = "test.drill";
/// "You may cast creature spells from the top of your library by paying {2} rather than their
/// mana costs."
const PRICE: &str = "test.price_law";
/// The same with 3 life.
const LIFE: &str = "test.life_law";
/// "You may cast creature spells from the top of your library."
const FREE: &str = "test.creature_law";

fn law(id: &str, effects: Value) -> CardDefinitionDSL {
    let a = json!([fixed("law", effects)]);
    card(id, "Enchantment", &[], "{0}", a)
}
fn top_rule(action: &str) -> Value {
    json!({"type": "RULE", "kind": "ZONE_RULE", "action": action, "zone": "LIBRARY",
        "players": you()})
}
fn permission(cost: Option<Value>) -> Value {
    let mut rule = json!({"type": "RULE", "kind": "CAST_PERMISSION", "action": "CAST",
        "zone": "LIBRARY", "objects": within("STACK", has_type("Creature"))});
    if let Some(cost) = cost {
        rule["cost"] = json!([cost]);
    }
    rule
}
fn pay_life(n: i64) -> Value {
    json!({"cost": "PAY_LIFE", "amount": lit(n)})
}
fn cards() -> Vec<CardDefinitionDSL> {
    let top_card = json!({"zones": ["LIBRARY"], "count": lit(1), "ordering": {"by": "ZONE_POSITION",
        "direction": "ASC"}, "pred": "OWNED_BY", "player": you()});
    let dig = activated(
        "deep",
        json!([{"cost": "EXILE_FROM_ZONE", "zone": "LIBRARY", "selector": top_card,
                "count": lit(1)},
            {"cost": "SACRIFICE", "selector": of_type("Creature"), "count": lit(1)}]),
        json!([gain(5)]),
    );
    let own_price = json!({"kind": "STATIC", "abilityId": "own", "functionsIn": ["STACK"],
        "effects": [{"type": "RULE", "kind": "ALT_COST_GRANT", "keyword": "ALTERNATIVE",
            "cost": [pay_life(1)]}]});
    vec![
        law(LOOK, json!([top_rule("LOOK_AT_TOP")])),
        law(REVEAL, json!([top_rule("REVEAL_TOP")])),
        law(PRICE, json!([permission(Some(mana("{2}")))])),
        law(LIFE, json!([permission(Some(pay_life(3)))])),
        law(FREE, json!([permission(None)])),
        card(TOP, "Creature", &[], "{0}", json!([])),
        card(NEXT, "Creature", &[], "{0}", json!([])),
        card("test.costly", "Creature", &[], "{6}", json!([])),
        card("test.priced", "Creature", &[], "{6}", json!([own_price])),
        card("test.trinket", "Artifact", &[], "{0}", json!([])),
        card(DRILL, "Artifact", &[], "{0}", json!([dig])),
        creature("test.bear", 2),
        rock("test.rock", "{C}{C}"),
        console(&[
            (
                "wreck",
                json!([{"op": "DESTROY", "objects": of_type("Enchantment")}]),
            ),
            (
                "mill",
                json!([{"op": "MILL", "player": you(), "count": lit(1)}]),
            ),
        ]),
    ]
}
/// Whether the view of `viewer` names the card `id`.
fn sees(t: &Table, viewer: Viewer, id: &str) -> bool {
    seen_by(t, viewer).to_string().contains(id)
}
/// Whether each player sees the card `id`.
fn both_see(t: &Table, id: &str) -> [bool; 2] {
    [P1, P2].map(|p| sees(t, Viewer::Player(p), id))
}
/// The definition of the real top card of player 1's library.
fn real_top(t: &Table) -> String {
    let top = &t.view()["zones"]["libraries"]["PLAYER_1"][0]["cardDefId"];
    top.as_str().unwrap().to_owned()
}

/// REQ-CORE-004, REQ-NET-001, R12, CR 401.5. Player 1 alone, or every player, sees the top card and
/// no other one. The next card has its turn when the top one is gone. Neither ability lets anybody
/// cast the card.
#[test]
fn req_core_004_a_static_look_or_reveal_shows_the_top_card() {
    for (law, seen) in [(LOOK, [true, false]), (REVEAL, [true, true])] {
        let mut t = game(cards());
        let c = field(&mut t, CONSOLE);
        on_top(&mut t, NEXT);
        let top = on_top(&mut t, TOP);
        assert_eq!(both_see(&t, TOP), [false; 2], "{law}: not in force");
        field(&mut t, law);
        assert_eq!(known_top(&t).as_deref(), Some(TOP), "{law}");
        assert_eq!(both_see(&t, TOP), seen, "{law}");
        assert_eq!(both_see(&t, NEXT), [false; 2], "{law}: below it");
        assert!(!offered(&t, top), "{law}: no permission to cast");
        activate(&mut t, c, "mill");
        complete(&mut t);
        assert_eq!(known_top(&t).as_deref(), Some(NEXT), "{law}");
        assert_eq!(both_see(&t, NEXT), seen, "{law}: the new top card");
    }
}

/// REQ-CORE-004, R12, CR 401.5. The library of player 2 has nothing to do with it.
#[test]
fn req_core_004_a_static_look_is_about_the_own_library() {
    for law in [LOOK, REVEAL] {
        let mut t = game(cards());
        put(&mut t, NEXT, ZoneId::Library(P2), P2);
        field(&mut t, law);
        assert_eq!(both_see(&t, NEXT), [false; 2], "{law}");
    }
}

/// REQ-CORE-004, CR 401.5. When the ability ends, a card that comes to the top stays unknown.
#[test]
fn req_core_004_a_static_look_ends_with_its_ability() {
    for law in [LOOK, REVEAL] {
        let mut t = game(cards());
        let c = field(&mut t, CONSOLE);
        on_top(&mut t, TOP);
        field(&mut t, law);
        assert_eq!(known_top(&t).as_deref(), Some(TOP), "{law}");
        activate(&mut t, c, "wreck");
        complete(&mut t);
        assert_eq!(t.count("graveyards", law), 1);
        on_top(&mut t, NEXT);
        assert_eq!(known_positions(&t)["0"], Value::Null, "{law}");
        assert_eq!(both_see(&t, NEXT), [false; 2], "{law}");
    }
}

/// Answers every question until a player has priority; nobody learns of `next` before that.
fn unseen_until_done(t: &mut Table, next: &str, why: &str) {
    let mut asked = 0;
    while !has_priority(t) {
        assert_eq!(both_see(t, next), [false; 2], "{why}: too early");
        let q = t.request();
        assert!(!format!("{q:?}").contains(next), "{why}: {q:?}");
        submit(t, reply(&q, true));
        asked += 1;
        assert!(asked < 20, "{why}");
    }
    assert!(asked > 0, "{why}: a question on the way");
}

/// REQ-CORE-004, CR 401.5, 602.2. A cost takes the top card away: the new one is unknown to every
/// player until the ability is activated.
#[test]
fn req_core_004_the_next_card_is_unknown_during_an_activation() {
    for (law, seen) in [(LOOK, [true, false]), (REVEAL, [true, true])] {
        let mut t = game(cards());
        field(&mut t, "test.bear");
        field(&mut t, "test.bear");
        on_top(&mut t, NEXT);
        on_top(&mut t, TOP);
        let drill = field(&mut t, DRILL);
        field(&mut t, law);
        activate(&mut t, drill, "deep");
        unseen_until_done(&mut t, NEXT, law);
        assert_eq!(t.count("exile", TOP), 1);
        assert_eq!(both_see(&t, NEXT), seen, "{law}: activated");
    }
}

/// REQ-CORE-004, REQ-CAST-001, CR 401.5, 601.2i. The same while the top card is cast, here for the
/// fixed cost of the permission.
#[test]
fn req_core_004_the_next_card_is_unknown_during_a_cast() {
    for (law, seen) in [(LOOK, [true, false]), (REVEAL, [true, true])] {
        let mut t = game(cards());
        on_top(&mut t, NEXT);
        let top = on_top(&mut t, "test.costly");
        field(&mut t, "test.rock");
        field(&mut t, law);
        field(&mut t, PRICE);
        cast(&mut t, top, "ALTERNATIVE");
        unseen_until_done(&mut t, NEXT, law);
        assert_eq!(stack(&t), 1);
        assert_eq!(both_see(&t, NEXT), seen, "{law}: cast");
    }
}

/// REQ-CORE-004, REQ-NET-001, REQ-NFR-006, R12. A saved and restored match shows the same. A copy
/// made for a player keeps the top card exactly if that player knows it.
#[test]
fn req_core_004_saves_and_forks_keep_what_each_player_knows() {
    let list = [(FILLER, 40), (TOP, 1), (LOOK, 1), (REVEAL, 1)];
    for (law, seen) in [(LOOK, [true, false]), (REVEAL, [true, true])] {
        let mut t = game(cards());
        on_top(&mut t, TOP);
        field(&mut t, law);
        let root = t.session;
        for copy in [t.restored(), t.fork(None, &[])] {
            t.session = copy;
            assert_eq!(real_top(&t), TOP, "{law}");
            assert_eq!(both_see(&t, TOP), seen, "{law}");
            t.session = root;
        }
        for (viewer, knows) in [P1, P2].into_iter().zip(seen) {
            let tops: Vec<String> = (0..8)
                .map(|salt| {
                    let copy = t.salted_fork(Some(viewer), &list, salt);
                    t.session = copy;
                    let top = real_top(&t);
                    t.session = root;
                    top
                })
                .collect();
            let kept = tops.iter().all(|top| top == TOP);
            assert_eq!(kept, knows, "{law}, for {viewer:?}: {tops:?}");
        }
    }
}

/// The modes in which `card` is offered from the top of the library under `laws` with `n` mana.
fn from_top(laws: &[&str], card: &str, n: usize) -> (Table, ObjectId, Vec<String>) {
    let mut t = game(cards());
    let it = on_top(&mut t, card);
    for law in laws {
        field(&mut t, law);
    }
    pool(&mut t, units(n, &[]));
    let modes = modes(&t, it);
    (t, it, modes)
}

/// REQ-CAST-001, REQ-DSL-010, CR 118.9, 601.3. The permission has a price: the card is cast for
/// that and for nothing else.
#[test]
fn req_cast_001_a_library_permission_has_a_fixed_cost() {
    for card in [TOP, "test.costly"] {
        assert!(from_top(&[PRICE], card, 1).2.is_empty(), "{card}");
        let (mut t, it, offers) = from_top(&[PRICE], card, 7);
        assert_eq!(offers, ["ALTERNATIVE"], "{card}");
        assert_eq!(known_top(&t).as_deref(), Some(card));
        assert_hidden(&t, card);
        cast(&mut t, it, "ALTERNATIVE");
        complete(&mut t);
        assert_eq!(mana_left(&t), 5, "{card}: exactly {{2}}");
        assert_eq!(t.count("battlefield", card), 1);
    }
    let (mut t, it, offers) = from_top(&[LIFE], "test.costly", 0);
    assert_eq!(offers, ["ALTERNATIVE"]);
    cast(&mut t, it, "ALTERNATIVE");
    complete(&mut t);
    assert_eq!(t.life(1), 17);
    // Another card is not covered, nor is the same one in a hand.
    assert!(from_top(&[PRICE], "test.trinket", 7).2.is_empty());
    let mut t = game(cards());
    field(&mut t, PRICE);
    let held = in_hand(&mut t, "test.costly");
    pool(&mut t, units(7, &[]));
    assert_eq!(modes(&t, held), ["NORMAL"]);
}

/// REQ-CAST-001, CR 118.9a, 601.3. An alternative cost of the card itself isn't the price of the
/// permission. With a second permission that has no price, every way is open.
#[test]
fn req_cast_001_a_library_price_excludes_other_alternative_costs() {
    assert!(from_top(&[PRICE], "test.priced", 0).2.is_empty());
    let (mut t, it, offers) = from_top(&[PRICE], "test.priced", 2);
    assert_eq!(offers, ["ALTERNATIVE"]);
    cast(&mut t, it, "ALTERNATIVE");
    complete(&mut t);
    assert_eq!((t.life(1), mana_left(&t)), (20, 0), "the price was paid");

    let (_, _, offers) = from_top(&[PRICE, FREE], "test.priced", 0);
    assert_eq!(offers, ["ALTERNATIVE"], "its own cost");
    let (_, _, offers) = from_top(&[PRICE, FREE], "test.costly", 6);
    assert_eq!(offers, ["ALTERNATIVE", "NORMAL"]);
}

/// REQ-ING-008, REQ-CAST-001. A price that isn't one fixed payment is reported at registration.
#[test]
fn req_ing_008_a_library_price_that_cannot_be_charged_is_reported() {
    let (ok, faults) = registered(law(PRICE, json!([permission(Some(mana("{2}")))])));
    assert!(ok && faults.is_empty(), "{faults:?}");
    for cost in [mana("{X}"), tap()] {
        let (ok, faults) = registered(law(PRICE, json!([permission(Some(cost.clone()))])));
        assert!(!ok, "{cost}");
        assert!(faults[0].contains("CAST_PERMISSION"), "{cost}: {faults:?}");
    }
}
