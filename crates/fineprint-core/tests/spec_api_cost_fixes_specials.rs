// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Special actions with other costs than one mana cost, with costs that their own card could seem to
//! pay, and of keywords that an effect grants (issues #508, #518 and #496; REQ-DSL-014, REQ-ING-008,
//! REQ-API-002; CR 116.2, 113.1a, 118.3, 400.7, 702.37e, 702.62a, 702.143a, 702.170a). Public match
//! API only; synthetic cards only.

#[path = "spec_api_casting_leads_support.rs"]
mod support;

use fineprint_base::ids::ObjectId;
use fineprint_core::api::IRulesEngine;
use fineprint_core::choice::ChoicePayload;
use fineprint_core::zones::ZoneId;
use fineprint_dsl::card::CardDefinitionDSL;
use serde_json::{Value, json};
use support::*;

const CARD: &str = "test.subject";
const OTHER: &str = "test.other";

fn life(t: &Table) -> i64 {
    t.view()["players"][0]["life"].as_i64().unwrap()
}
fn pay_life(n: i64) -> Value {
    json!({"cost": "PAY_LIFE", "amount": lit(n)})
}
fn composite(costs: Value) -> Value {
    json!({"cost": "COMPOSITE", "costs": costs})
}
/// "Discard a sorcery card."
fn discard(random: bool) -> Value {
    json!({"cost": "DISCARD", "count": lit(1), "random": random,
        "selector": within("HAND", has_type("Sorcery"))})
}
/// Its parameters with `cost`.
fn with_cost(keyword: &str, cost: Value) -> Value {
    match keyword {
        "SUSPEND" => json!({"n": 1, "cost": cost}),
        _ => json!({"cost": cost}),
    }
}
/// A sorcery "you gain 1 life" for {1}, with the keyword.
fn sorcerous(id: &str, name: &str, cost: Value) -> CardDefinitionDSL {
    let gains = json!({"kind": "SPELL", "abilityId": "s", "effect": [gain(1)]});
    let own = keyword("own", name, with_cost(name, cost));
    card(id, "Sorcery", &[], "{1}", json!([gains, own]))
}
fn special_offered(t: &Table, object: ObjectId, kind: &str) -> bool {
    actions(t)
        .iter()
        .any(|a| matches!(a, R::SpecialAction { object: o, kind: k } if *o == object && k == kind))
}
fn take(t: &mut Table, object: ObjectId, kind: &str) {
    assert!(special_offered(t, object, kind), "{kind}: {:?}", actions(t));
    submit(
        t,
        R::SpecialAction {
            object,
            kind: kind.into(),
        },
    );
}

// ---------------------------------------------------------------------------------------------
// #518

/// REQ-CAST-001, CR 116.2, 118.3 (#518): a card doesn't pay for its own special action. The action
/// is offered only with another card, which is the one that is discarded, also at random.
#[test]
fn req_cast_001_a_card_does_not_pay_for_its_own_special_action() {
    for name in ["PLOT", "SUSPEND"] {
        for random in [false, true] {
            let what = format!("{name}, random {random}");
            let def = sorcerous(CARD, name, json!([discard(random)]));
            let other = card(OTHER, "Sorcery", &[], "{9}", json!([]));
            let mut t = game(vec![def, other]);
            let id = in_hand(&mut t, CARD);
            assert!(!special_offered(&t, id, name), "{what}: alone");
            let paid = in_hand(&mut t, OTHER);
            take(&mut t, id, name);
            for q in finish(&mut t) {
                if let ChoicePayload::SelectObjectsFromZone { candidates } = &q.payload {
                    assert_eq!(candidates, &[paid], "{what}");
                }
            }
            assert!(find(&t, "exile", CARD).is_some(), "{what}: exiled");
            assert!(find(&t, "graveyards", OTHER).is_some(), "{what}: discarded");
            assert!(find(&t, "graveyards", CARD).is_none(), "{what}");
        }
    }
}

/// REQ-CAST-001, CR 116.2, 702.37e (#518): the same for a face-down creature and the sacrifice of a
/// creature.
#[test]
fn req_cast_001_a_face_down_creature_is_not_sacrificed_to_be_turned_up() {
    let creatures = within("BATTLEFIELD", json!({"pred": "IS_CREATURE"}));
    let cost = json!([{"cost": "SACRIFICE", "selector": creatures, "count": lit(1)}]);
    let morph = keyword("m", "MORPH", json!({"cost": cost}));
    let mut t = game(vec![
        card(CARD, "Creature", &[], "{9}", json!([morph])),
        creature(OTHER, 1),
    ]);
    let id = in_hand(&mut t, CARD);
    pool(&mut t, units(3, &[]));
    cast(&mut t, id, "MORPH");
    complete(&mut t);
    let down = found(&t, "battlefield", CARD);
    assert!(!special_offered(&t, down, "TURN_FACE_UP"));
    field(&mut t, OTHER);
    take(&mut t, down, "TURN_FACE_UP");
    finish(&mut t);
    assert!(find(&t, "battlefield", CARD).is_some());
    assert!(find(&t, "graveyards", OTHER).is_some());
}

// ---------------------------------------------------------------------------------------------
// #508

/// REQ-ING-008, REQ-DSL-014, CR 702.143a (#508): foretelling costs {2} whatever the foretell cost
/// is, and the cast from exile takes all of that cost.
#[test]
fn req_dsl_014_any_foretell_cost_is_paid_for_the_cast() {
    for cost in [
        json!([pay_life(3)]),
        json!([mana("{1}"), pay_life(3)]),
        json!([composite(json!([mana("{1}"), pay_life(3)]))]),
    ] {
        let mana = i64::from(cost.to_string().contains("PAY_MANA"));
        let mut t = game(vec![sorcerous(CARD, "FORETELL", cost.clone())]);
        let id = in_hand(&mut t, CARD);
        pool(&mut t, units(1, &[]));
        assert!(!special_offered(&t, id, "FORETELL"), "{cost}: {{2}}");
        pool(&mut t, units(2, &[]));
        take(&mut t, id, "FORETELL");
        finish(&mut t);
        assert_eq!((mana_left(&t), life(&t)), (0, 20), "{cost}: only {{2}}");
        until(&mut t, 3, "PRECOMBAT_MAIN", None, P1);
        let id = found(&t, "exile", CARD);
        if mana > 0 {
            assert!(!offered(&t, id), "{cost}: without mana");
        }
        pool(&mut t, units(1, &[]));
        cast(&mut t, id, "FORETELL");
        complete(&mut t);
        // 3 life for the cost, 1 from the spell.
        assert_eq!((mana_left(&t), life(&t)), (1 - mana, 18), "{cost}");
    }
}

/// REQ-ING-008, REQ-DSL-014, CR 702.37e, 702.62a, 702.170a (#508): a COMPOSITE cost is paid like a
/// list of the same costs.
#[test]
fn req_dsl_014_composite_costs_of_special_actions_are_paid() {
    let cost = || composite(json!([mana("{1}"), composite(json!([pay_life(3)]))]));
    for action in ["SUSPEND", "PLOT"] {
        let list = if action == "PLOT" {
            json!([cost()])
        } else {
            cost()
        };
        let mut t = game(vec![sorcerous(CARD, action, list)]);
        let id = in_hand(&mut t, CARD);
        assert!(!special_offered(&t, id, action), "{action}: without mana");
        pool(&mut t, units(1, &[]));
        take(&mut t, id, action);
        finish(&mut t);
        assert_eq!((mana_left(&t), life(&t)), (0, 17), "{action}");
        assert!(find(&t, "exile", CARD).is_some(), "{action}");
    }
    let morph = keyword("m", "MORPH", json!({"cost": cost()}));
    let mut t = game(vec![card(CARD, "Creature", &[], "{9}", json!([morph]))]);
    let id = in_hand(&mut t, CARD);
    pool(&mut t, units(3, &[]));
    cast(&mut t, id, "MORPH");
    complete(&mut t);
    let down = found(&t, "battlefield", CARD);
    assert!(!special_offered(&t, down, "TURN_FACE_UP"));
    pool(&mut t, units(1, &[]));
    take(&mut t, down, "TURN_FACE_UP");
    finish(&mut t);
    assert_eq!((mana_left(&t), life(&t)), (0, 17));
}

/// REQ-ING-008 (#508): a cost that nobody can pay for a special action is refused, printed or
/// granted, and the fault names it.
#[test]
fn req_ing_008_unpayable_special_action_costs_are_refused() {
    let either = json!({"cost": "PAY_ONE_OF", "options": [mana("{1}"), pay_life(1)]});
    for name in ["PLOT", "FORETELL"] {
        for (cost, kind) in [(either.clone(), "PAY_ONE_OF"), (tap(), "TAP_SOURCE")] {
            let printed = sorcerous(CARD, name, json!([cost]));
            let grant = change(
                "6",
                json!({"zones": ["HAND"]}),
                json!({"op": "ADD_KEYWORD", "keyword": name, "params": {"cost": [cost]}}),
            );
            for def in [printed, console(&[("grant", json!([grant]))])] {
                let (ok, faults) = registered(def);
                assert!(!ok, "{name} {kind}");
                assert!(faults.iter().any(|f| f.contains(kind)), "{faults:?}");
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// #496

/// "Until end of turn, cards in your hand gain the keyword."
fn grant_in(zone: &str, name: &str, params: Value) -> Value {
    json!([change(
        "6",
        within(
            zone,
            json!({"pred": "HAS_SUBTYPE", "value": {"name": "Elf"}})
        ),
        json!({"op": "ADD_KEYWORD", "keyword": name, "params": params}),
    )])
}
fn elf() -> CardDefinitionDSL {
    card(CARD, "Creature", &["Elf"], "{9}", json!([]))
}

/// REQ-DSL-014, REQ-ING-008, CR 116.2, 113.1a, 400.7 (#496): plot, foretell and suspend that an
/// effect grants are offered, only while the grant lasts, and exile the card. A foretold card keeps
/// the ability it was foretold with, so it can be cast for that cost; a suspended one has no trigger.
#[test]
fn req_dsl_014_granted_special_actions_of_hand_cards_work() {
    for (granted, mana_cost) in [("PLOT", 1), ("FORETELL", 2), ("SUSPEND", 1)] {
        let params = with_cost(granted, json!([mana("{1}")]));
        let mut t = game(vec![
            elf(),
            console(&[("grant", grant_in("HAND", granted, params))]),
        ]);
        let console = field(&mut t, CONSOLE);
        let id = in_hand(&mut t, CARD);
        pool(&mut t, units(mana_cost, &[]));
        assert!(
            !special_offered(&t, id, granted),
            "{granted}: not granted yet"
        );
        respond_with(&mut t, console, "grant");
        // The next turn of the same player: the grant is over.
        let later = t.engine.serialize_state(t.session).unwrap();
        take(&mut t, id, granted);
        finish(&mut t);
        assert_eq!(mana_left(&t), 0, "{granted}");
        assert!(find(&t, "exile", CARD).is_some(), "{granted}: exiled");
        until(&mut t, 3, "PRECOMBAT_MAIN", None, P1);
        let exiled = found(&t, "exile", CARD);
        pool(&mut t, units(9, &[]));
        // Plotting makes the card plotted, and a foretold one keeps its cost; suspend needs the
        // keyword in exile.
        let expected: &[&str] = match granted {
            "SUSPEND" => &[],
            other => &[other],
        };
        assert_eq!(modes(&t, exiled), expected, "{granted}");

        t.session = t.engine.deserialize_state(&later).unwrap();
        until(&mut t, 3, "PRECOMBAT_MAIN", None, P1);
        pool(&mut t, units(5, &[]));
        assert!(
            !special_offered(&t, id, granted),
            "{granted}: the grant ended"
        );
    }
}

/// REQ-DSL-014, CR 116.2, 702.62b (#496): a card that is exiled with a time counter and gains suspend
/// there is suspended: its last counter goes at the next upkeep and it is cast.
#[test]
fn req_dsl_014_suspend_granted_in_exile_works_there() {
    let printed = keyword("own", "SUSPEND", with_cost("SUSPEND", json!([mana("{1}")])));
    let mut gains = json!([change(
        "6",
        json!({"zones": ["EXILE"]}),
        json!({"op": "ADD_KEYWORD", "keyword": "SUSPEND",
            "params": with_cost("SUSPEND", json!([mana("{1}")]))}),
    )]);
    gains[0]["duration"] = json!({"kind": "PERMANENT"});
    for granted in [false, true] {
        let own = if granted { json!([]) } else { json!([printed]) };
        let mark = json!([{"op": "PUT_COUNTERS", "kind": "time", "count": lit(1),
            "objects": {"zones": ["EXILE"]}}]);
        let mut t = game(vec![
            card(CARD, "Creature", &["Elf"], "{9}", own),
            console(&[("mark", mark), ("grant", gains.clone())]),
        ]);
        let console = field(&mut t, CONSOLE);
        put(&mut t, CARD, ZoneId::Exile, P1);
        respond_with(&mut t, console, "mark");
        if granted {
            respond_with(&mut t, console, "grant");
        }
        until(&mut t, 3, "PRECOMBAT_MAIN", None, P1);
        assert!(
            find(&t, "battlefield", CARD).is_some(),
            "granted: {granted}: {}",
            t.view()["zones"]["exile"]
        );
    }
}

/// REQ-DSL-014, CR 702.37c, 702.37e, 400.7a, 400.7g (#496): a card in hand with granted morph is cast
/// face down for {3}; the ability stays with the spell and the permanent, which can be turned face
/// up. A face-down creature that gains morph can be turned up too.
#[test]
fn req_dsl_014_granted_morph_works_in_hand_and_on_the_battlefield() {
    for (name, cost) in [("MORPH", mana("{1}")), ("DISGUISE", json!([mana("{1}")]))] {
        let grant = grant_in("HAND", name, json!({"cost": cost}));
        let mut t = game(vec![elf(), console(&[("grant", grant)])]);
        let console_id = field(&mut t, CONSOLE);
        let id = in_hand(&mut t, CARD);
        pool(&mut t, units(3, &[]));
        assert!(!offered(&t, id), "{name}");
        respond_with(&mut t, console_id, "grant");
        assert_eq!(modes(&t, id), [name]);
        cast(&mut t, id, name);
        complete(&mut t);
        let down = found(&t, "battlefield", CARD);
        assert_eq!(mana_left(&t), 0, "{name}");
        assert!(!special_offered(&t, down, "TURN_FACE_UP"), "{name}");
        pool(&mut t, units(1, &[]));
        take(&mut t, down, "TURN_FACE_UP");
        finish(&mut t);
        assert_eq!(mana_left(&t), 0, "{name}: turned up");
    }
}
