// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-EVENT-002, REQ-CAST-001, REQ-API-002. A rule that keeps abilities from triggering also stops
//! state triggers (CR 603.8), and a special action is offered with the mana that a triggered mana
//! ability makes in a color of the player's choice (CR 116.2b, 605.4a).

#[path = "spec_api_casting_leads_support.rs"]
mod leads;
use leads::*;
use serde_json::{Value, json};

fn on(id: &str, event: &str, effect: Value) -> Value {
    json!({"kind":"TRIGGERED","abilityId":id,
        "trigger":{"mode":"EVENT","event":{"kind":event,"subject":you()}},"effect":effect})
}

fn leave() -> Value {
    json!({"op":"MOVE","objects":itself(),"toZone":"EXILE"})
}

fn at_least(lhs: Value, cmp: &str, n: i64) -> Value {
    json!({"pred":"COMPARE","cmp":cmp,"lhs":lhs,"rhs":lit(n)})
}

/// The life that P1 gains from a trigger about lands, with or without a rule that stops it.
fn trigger(suppress: bool, state: bool) -> i64 {
    let rule = json!({"type":"RULE","kind":"TRIGGER_RULE","action":"SUPPRESS",
        "objects":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}});
    let mut watch = on("w", "ENTERS", json!([gain(7)]));
    watch["trigger"] = if state {
        json!({"mode":"STATE","state":at_least(json!({"COUNT":
            {"zones":["BATTLEFIELD"],"pred":"HAS_CARD_TYPE","value":{"name":"Land"}}}), "GE", 1)})
    } else {
        json!({"mode":"EVENT","event":{"kind":"ENTERS","subject":{"zones":["BATTLEFIELD"],
            "pred":"HAS_CARD_TYPE","value":{"name":"Land"}}}})
    };
    if state {
        watch["effect"] = json!([gain(7), leave()]);
    }
    let mut t = game(vec![
        card(
            "test.mod",
            "Enchantment",
            &[],
            "{0}",
            json!([fixed("m", json!([rule]))]),
        ),
        card("test.watch", "Creature", &[], "{0}", json!([watch])),
        card("test.land", "Land", &[], "{0}", json!([])),
    ]);
    if suppress {
        field(&mut t, "test.mod");
    }
    field(&mut t, "test.watch");
    let id = in_hand(&mut t, "test.land");
    let play = actions(&t)
        .into_iter()
        .find(|a| matches!(a, R::PlayLand{object,..} if *object==id))
        .unwrap();
    submit(&mut t, play);
    settle(&mut t);
    t.life(1) - 20
}

#[test]
fn a_rule_against_triggers_stops_state_triggers() {
    assert_eq!((trigger(false, false), trigger(false, true)), (7, 7));
    assert_eq!((trigger(true, false), trigger(true, true)), (0, 0));
}

/// Once the rule is gone, the state is still there and the ability triggers. Its one use of the
/// turn is not used up.
#[test]
fn a_stopped_state_trigger_is_neither_outstanding_nor_used() {
    let rule = json!({"type":"RULE","kind":"TRIGGER_RULE","action":"SUPPRESS",
        "objects":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}});
    let mut watch = on("w", "ENTERS", json!([gain(7), leave()]));
    watch["trigger"] = json!({"mode":"STATE","state":at_least(json!({"COUNT":
        {"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}}), "GE", 1)});
    watch["limit"] = json!({"perTurn": 1});
    let off = json!([{"op":"DESTROY","objects":of_type("Enchantment")}]);
    let mut t = game(vec![
        card(
            "test.mod",
            "Enchantment",
            &[],
            "{0}",
            json!([fixed("m", json!([rule]))]),
        ),
        card("test.watch", "Creature", &[], "{0}", json!([watch])),
        console(&[("noop", json!([gain(1)])), ("off", off)]),
    ]);
    field(&mut t, "test.mod");
    let c = field(&mut t, CONSOLE);
    field(&mut t, "test.watch");
    activate(&mut t, c, "noop");
    settle(&mut t);
    assert_eq!(t.life(1), 20, "stopped");
    activate(&mut t, c, "off");
    settle(&mut t);
    assert_eq!(t.life(1), 26, "triggers now");
}

/// (turning up is offered, a spell with the same cost is offered), with three lands of which one
/// can cause a triggered mana ability: none, of one fixed color or of a chosen color.
fn offers(aura: Option<bool>, cost: &str, tap_first: bool) -> (bool, bool) {
    let morph = keyword("m", "MORPH", json!({"cost":[mana(cost)]}));
    let add = |m: &str| {
        json!({"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,
        "params":{"mana":m,"player":{"ref":"THAT_PLAYER"}}})
    };
    let modes =
        ["W", "U", "B", "R", "G"].map(|c| json!({"id":c,"effect":[add(&format!("{{{c}}}"))]}));
    let effect = if aura == Some(true) {
        json!([{"op":"CHOOSE_MODE","chooser":{"ref":"THAT_PLAYER"},"min":1,"max":1,"modes":modes}])
    } else {
        json!([add("{G}")])
    };
    let growth = json!({"kind":"TRIGGERED","abilityId":"more","isManaAbility":true,"effect":effect,
        "trigger":{"mode":"EVENT","event":{"kind":"ACTIVATED","filters":{"tappedForMana":true},
            "subject":{"zones":["BATTLEFIELD"],"pred":"HAS_SUBTYPE","value":{"name":"Gate"}}}}});
    let land = |id: &str, sub: &[&str]| {
        let mut m = activated(
            "make",
            json!([tap()]),
            json!([{"op":"NATIVE_EFFECT",
            "id":"native.mana.add","version":1,"params":{"mana":"{G}"}}]),
        );
        m["isManaAbility"] = json!(true);
        card(id, "Land", sub, "{0}", json!([m]))
    };
    let mut t = game(vec![
        card("test.morph", "Creature", &[], "{9}", json!([morph])),
        card("test.growth", "Enchantment", &[], "{0}", json!([growth])),
        card(
            "test.spell",
            "Sorcery",
            &[],
            cost,
            json!([{"kind":"SPELL","abilityId":"s","effect":[gain(1)]}]),
        ),
        land("test.plain", &[]),
        land("test.meadow", &["Gate"]),
    ]);
    let id = in_hand(&mut t, "test.morph");
    pool(&mut t, units(3, &[]));
    cast(&mut t, id, "MORPH");
    complete(&mut t);
    let down = found(&t, "battlefield", "test.morph");
    if aura.is_some() {
        field(&mut t, "test.growth");
    }
    field(&mut t, "test.plain");
    field(&mut t, "test.plain");
    let meadow = field(&mut t, "test.meadow");
    let spell = in_hand(&mut t, "test.spell");
    if tap_first {
        activate(&mut t, meadow, "make");
        finish(&mut t);
    }
    let up = actions(&t).iter().any(
        |a| matches!(a, R::SpecialAction{object,kind} if *object==down && kind=="TURN_FACE_UP"),
    );
    (up, offered(&t, spell))
}

#[test]
fn turning_up_counts_triggered_mana_of_a_chosen_color() {
    assert_eq!(offers(None, "{3}", false), (true, true));
    assert_eq!(offers(None, "{4}", false), (false, false));
    assert_eq!(offers(Some(false), "{4}", false), (true, true));
    assert_eq!(
        offers(Some(true), "{4}", true),
        (true, true),
        "tapped by hand"
    );
    assert_eq!(offers(Some(true), "{3}", false), (true, true));
    assert_eq!(offers(Some(true), "{4}", false), (true, true));
    assert_eq!(offers(Some(true), "{3}{U}", false), (true, true));
    assert_eq!(offers(Some(true), "{2}{U}{U}", false), (false, false));
    assert_eq!(offers(Some(true), "{5}", false), (false, false));
}
