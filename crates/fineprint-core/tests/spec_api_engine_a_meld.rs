// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Two cards that are exiled and then melded, and a permanent that activates two loyalty
//! abilities a turn (REQ-OBJ-002, REQ-EVT-001, REQ-CAST-001, REQ-CORE-006).

#[path = "spec_api_checkpoint_live_support.rs"]
mod live;

use fineprint_dsl::mana::ManaCostDSL;
use live::hand::support::def;
use live::*;

const ONE: &str = "test.pair_one";
const TWO: &str = "test.pair_two";

fn bound(var: &str) -> Value {
    json!({"ref": "BOUND", "var": var})
}
/// Exiles every creature on the battlefield, then melds the exiled cards.
fn fuse(attacking: bool) -> Value {
    let meld = if attacking {
        native("native.action.meld", json!({"objects": bound("$m")}))
    } else {
        json!({"op": "MELD", "objects": bound("$m")})
    };
    json!([{"op": "FOLLOW_MOVE", "bind": "$m", "body": [
        {"op": "MOVE", "objects": {"zones": ["BATTLEFIELD"], "pred": "IS_CREATURE"},
            "toZone": "EXILE"},
        meld]}])
}
fn enters(id: &str, subject: Value, n: i64) -> Value {
    triggered(id, on_event("ENTERS", subject), json!([gain(n)]))
}
fn free(json: &str) -> CardDefinitionDSL {
    let mut d = def(json);
    d.faces[0].mana_cost = Some(ManaCostDSL::parse("{0}").unwrap());
    d
}
/// The pair. Each front gains 10 life when it enters, the combined face gains 100.
fn pair(change: impl FnOnce(&mut CardDefinitionDSL)) -> Vec<CardDefinitionDSL> {
    let mut one = free(include_str!(
        "../../../tests/fixtures/cards/layouts/pair_one.json"
    ));
    let mut two = free(include_str!(
        "../../../tests/fixtures/cards/layouts/pair_two.json"
    ));
    let mine = |id: &str, n: i64| {
        serde_json::from_value(json!([enters(id, json!({"ref": "SELF"}), n)])).unwrap()
    };
    one.faces[0].abilities = mine("front", 10);
    one.faces[1].abilities = mine("combined", 100);
    two.faces[0].abilities = mine("front", 10);
    change(&mut one);
    vec![one.seal().unwrap(), two.seal().unwrap()]
}
/// Player 1 has a console that sees every creature enter (1 life).
fn table(cards: Vec<CardDefinitionDSL>) -> Table {
    let creature = json!({"pred": "HAS_CARD_TYPE", "value": {"name": "Creature"}});
    staged_with(
        2,
        vec![
            button("fuse", fuse(false)),
            button("wave", fuse(true)),
            enters("seen", creature, 1),
        ],
        cards,
    )
}
fn offered(t: &Table, ability: &str) -> bool {
    match t.request().payload {
        ChoicePayload::PriorityAction { actions, .. } => actions
            .iter()
            .any(|a| matches!(a, R::Activate { ability_id, .. } if ability_id == ability)),
        _ => false,
    }
}

/// REQ-OBJ-002, REQ-EVT-001, CR 701.42a, 713.6: one permanent enters, with the combined face. No
/// front face enters, so only the combined face's own ability and one observation trigger. The
/// order in which the two cards came to the battlefield does not matter.
#[test]
fn req_obj_002_the_pair_enters_as_one_permanent() {
    for order in [[ONE, TWO], [TWO, ONE]] {
        let mut t = table(pair(|_| {}));
        for name in order {
            t.act(name, None);
        }
        let before = t.life(1);
        let (_, seen) = outcome(&mut t, &|t: &mut Table| {
            press(t, "fuse", &[]);
            let field = &t.view()["zones"]["battlefield"];
            let mine = field.as_array().unwrap().len();
            let exiled = t.count("exile", ONE) + t.count("exile", TWO);
            (
                t.life(1) - before,
                mine,
                exiled,
                t.count("battlefield", ONE),
            )
        });
        assert_eq!(seen, (101, 2, 0, 1), "{order:?}");
    }
}

/// REQ-OBJ-002, CR 701.42b, 701.42c: a card without the other one of its pair stays in exile.
#[test]
fn req_obj_002_a_card_alone_does_not_meld() {
    for cards in [vec![ONE], vec![TWO], vec![ONE, ONE]] {
        let mut t = table(pair(|_| {}));
        for name in &cards {
            t.act(name, None);
        }
        let before = t.life(1);
        press(&mut t, "fuse", &[]);
        assert_eq!(t.life(1), before, "{cards:?}: nothing entered");
        let exiled = t.count("exile", ONE) + t.count("exile", TWO);
        assert_eq!(exiled, cards.len(), "{cards:?}");
    }
}

/// REQ-OBJ-002, CR 508.4: the permanent enters tapped and attacking.
#[test]
fn req_obj_002_a_melded_permanent_can_enter_attacking() {
    let mut t = table(pair(|_| {}));
    t.act(ONE, None);
    t.act(TWO, None);
    while !(has_priority(&t) && t.view()["turnInfo"]["phase"] == "COMBAT") {
        t.step();
    }
    let (_, seen) = outcome(&mut t, &|t: &mut Table| {
        open_action(t, "wave");
        settle(t);
        let permanent = t.objects("battlefield", ONE).remove(0);
        (
            permanent["status"]["tapped"].clone(),
            permanent["combatState"]["attacking"].is_null(),
        )
    });
    assert_eq!(seen, (json!(true), false));
}

/// A combined face that is a luminary with 4 loyalty and a +1 ability.
fn luminary(one: &mut CardDefinitionDSL, twice: bool) {
    let f = &mut one.faces[1];
    f.card_types = vec!["Luminary".into()];
    f.power = None;
    f.toughness = None;
    f.loyalty = Some(4);
    let mut abilities = vec![
        json!({"kind": "ACTIVATED", "abilityId": "plus", "isLoyalty": true,
        "cost": [{"cost": "LOYALTY", "delta": lit(1)}], "effect": [gain(1)]}),
    ];
    if twice {
        abilities.push(json!({"kind": "STATIC", "abilityId": "twice", "effects": [
            {"type": "RULE", "kind": "TIMING_PERMISSION", "action": "LOYALTY_TWICE",
                "objects": {"ref": "SELF"}, "players": you()}]}));
    }
    f.abilities = serde_json::from_value(json!(abilities)).unwrap();
}

/// REQ-OBJ-002, REQ-CAST-001, CR 606.3, 614.12: the entry reads the combined face, so the
/// permanent has its loyalty counters. It activates one loyalty ability a turn, or two with the
/// permission, and again in its controller's next turn.
#[test]
fn req_cast_001_loyalty_abilities_twice_each_turn() {
    for (twice, uses) in [(false, 1), (true, 2)] {
        let mut t = table(pair(|one| luminary(one, twice)));
        t.act(ONE, None);
        t.act(TWO, None);
        press(&mut t, "fuse", &[]);
        assert_eq!(t.count("battlefield", ONE), 1, "it has loyalty");
        let (_, seen) = outcome(&mut t, &|t: &mut Table| {
            let mut n = 0;
            while offered(t, "plus") && n < 5 {
                press(t, "plus", &[]);
                n += 1;
            }
            t.advance_to(3, "MAIN");
            (n, offered(t, "plus"))
        });
        assert_eq!(seen, (uses, true), "{twice}");
    }
}
