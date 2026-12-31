// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-EVENT-002, REQ-DSL-010: how many times abilities trigger. Rules that add triggers or take
//! them away also apply to the beginning of a step and to ward (CR 603.2d, 702.21a), combat damage
//! makes a player lose life once (CR 510.2, 603.2c), "when you do" follows each action once
//! (CR 603.12, 603.12a), and nothing triggers for a player who left (CR 800.4d, 800.4j).

#[path = "spec_api_hand_support.rs"]
mod hand;

use fineprint_core::api::IRulesEngine;
use fineprint_core::choice::{ChoicePayload, ChoiceResponse as R, ChoiceTarget};
use fineprint_dsl::card::{CardDefinitionDSL, FaceKind, LayoutBehavior};
use hand::*;
use serde_json::{Value, json};

fn you() -> Value {
    json!({"ref": "CONTROLLER"})
}
fn lit(n: i64) -> Value {
    json!({"LITERAL": n})
}
fn gain(n: i64) -> Value {
    json!({"op": "GAIN_LIFE", "player": you(), "amount": lit(n)})
}
/// A rule about the triggered abilities of the permanents its controller has.
fn modifier(action: &str) -> CardDefinitionDSL {
    let mine = json!({"zones": ["BATTLEFIELD"], "pred": "CONTROLLED_BY", "player": you()});
    let rule = json!({"type": "RULE", "kind": "TRIGGER_RULE", "action": action, "objects": mine});
    let ability = json!({"kind": "STATIC", "abilityId": "m", "effects": [rule]});
    card("test.mod", "Enchantment", &[], "{0}", json!([ability]))
}
fn watcher(trigger: Value, limit: Option<Value>) -> CardDefinitionDSL {
    let mut ability =
        json!({"kind": "TRIGGERED", "abilityId": "w", "trigger": trigger, "effect": [gain(1)]});
    if let Some(limit) = limit {
        ability["limit"] = limit;
    }
    card("test.watch", "Artifact", &[], "{0}", json!([ability]))
}
/// The beginning of each `step`, whoever's turn it is.
fn each(step: &str) -> Value {
    json!({"mode": "PHASE_STEP", "step": step, "whose": {"players": "ALL_PLAYERS"}})
}

/// The life gained in the first turn from a trigger of its end step.
fn end_step_gain(action: Option<&str>, limit: Option<Value>) -> i64 {
    let rule = modifier(action.unwrap_or("ADDITIONAL"));
    let mut t = Table::new(&[(watcher(each("END"), limit), 1), (rule, 1)], 2, 0);
    if action.is_some() {
        t.act("test.mod", None);
    }
    t.act("test.watch", None);
    let mut most = 0;
    while t.view()["turnInfo"]["turnNumber"] == 1 {
        most = most.max(t.life(1));
        t.step();
        if t.engine.get_pending_choice(t.session).unwrap().is_none() {
            break;
        }
    }
    most.max(t.life(1)) - 20
}

#[test]
fn trigger_rules_apply_to_the_beginning_of_a_step() {
    assert_eq!(end_step_gain(None, None), 1);
    assert_eq!(end_step_gain(Some("ADDITIONAL"), None), 2);
    assert_eq!(end_step_gain(Some("SUPPRESS"), None), 0);
}

#[test]
fn an_additional_step_trigger_uses_up_the_limit() {
    let once = json!({"perTurn": 1});
    assert_eq!(end_step_gain(Some("ADDITIONAL"), Some(once)), 1);
}

/// The ward triggers above the spell of player 2 that targets the creature.
fn ward(action: Option<&str>) -> usize {
    let cost = json!({"cost": [{"cost": "PAY_LIFE", "amount": lit(1)}]});
    let keyword = json!({"kind": "KEYWORD", "abilityId": "k", "keyword": "WARD", "params": cost});
    let warded = card("test.ward", "Creature", &[], "{0}", json!([keyword]));
    let slot = json!([{"slot": 0, "min": 1, "max": 1, "selector": of_type("Creature")}]);
    let tap = json!({"op": "TAP_OR_UNTAP", "objects": {"ref": "TARGET", "slot": 0},
        "action": "TAP"});
    let aim = sorcery("test.aim", slot, json!([tap]), &[]);
    let rule = modifier(action.unwrap_or("ADDITIONAL"));
    let mut t = Table::new(&[(warded, 2), (rule, 2), (aim, 2)], 2, 1);
    if action.is_some() {
        t.act("test.mod", None);
    }
    t.act("test.ward", None);
    t.advance_to(2, "MAIN");
    t.begin("test.aim", None);
    t.stack_len() - 1
}

#[test]
fn trigger_rules_apply_to_ward() {
    assert_eq!(ward(None), 1);
    assert_eq!(ward(Some("ADDITIONAL")), 2);
    assert_eq!(ward(Some("SUPPRESS")), 0);
}

/// The triggers on life loss and the life lost when `n` creatures deal combat damage.
fn combat(n: usize) -> (i64, i64) {
    let lost = json!({"mode": "EVENT", "event": {"kind": "LIFE_LOST",
        "subject": {"ref": "EACH_OPPONENT"}}});
    let haste = json!([{"kind": "KEYWORD", "abilityId": "h", "keyword": "HASTE"}]);
    let fast = card("test.fast", "Creature", &[], "{0}", haste);
    let mut t = Table::new(&[(watcher(lost, None), 1), (fast, 2)], 2, 0);
    t.act("test.watch", None);
    t.act("test.fast", None);
    t.act("test.fast", None);
    while !t.view()["turnInfo"]["phase"]
        .to_string()
        .contains("POSTCOMBAT")
    {
        if let ChoicePayload::DeclareAttackers { attackers, .. } = t.request().payload {
            let attackers = attackers.iter().take(n);
            let attacks = attackers.map(|a| (a.0, ChoiceTarget::Player(P2))).collect();
            t.answer(R::SubmitAttackers { attacks });
        } else {
            t.step();
        }
    }
    (t.life(1) - 20, 20 - t.life(2))
}

#[test]
fn simultaneous_combat_damage_is_one_loss_of_life() {
    assert_eq!(combat(1), (1, 2));
    assert_eq!(combat(2), (1, 4));
}

/// How often "you may [action]. When you do, ..." triggered, with `bodies` creatures around.
fn reflexive(action: Value, bodies: usize) -> i64 {
    let may = json!({"op": "MAY", "player": you(), "body": action});
    let go = json!({"op": "REFLEXIVE_TRIGGER", "ifActionTaken": [may], "effect": [gain(100)]});
    let go = sorcery("test.go", Value::Null, json!([go]), &[]);
    let mut body = card("test.body", "Creature", &[], "{0}", json!([]));
    body.layout = LayoutBehavior::DfcNonmodal;
    let mut back = body.faces[0].clone();
    back.face_kind = FaceKind::Back;
    back.name = "test.back".into();
    back.mana_cost = None;
    body.faces.push(back);
    let mut t = Table::new(&[(go, 10), (body.seal().unwrap(), 10)], 2, 9);
    for _ in 0..bodies {
        t.act("test.body", None);
    }
    t.act("test.go", None);
    t.life(1) / 100
}

#[test]
fn every_kind_of_action_is_followed_by_when_you_do() {
    let creatures = || of_type("Creature");
    let hand = json!({"zones": ["HAND"], "pred": "OWNED_BY", "player": you()});
    let mut wrong = vec![];
    for action in [
        json!({"op": "PUT_COUNTERS", "objects": creatures(), "kind": "charge", "count": lit(1)}),
        json!({"op": "BLIGHT", "n": lit(1)}),
        json!({"op": "TRANSFORM", "objects": creatures()}),
        json!({"op": "CONNIVE", "objects": creatures()}),
        json!({"op": "EXPLORE", "objects": creatures()}),
        json!({"op": "AMASS", "n": lit(1)}),
        json!({"op": "GAIN_CONTROL", "objects": creatures(), "player": {"ref": "EACH_OPPONENT"},
            "duration": {"kind": "UNTIL_END_OF_TURN"}}),
        json!({"op": "PHASE_OUT", "objects": creatures()}),
        json!({"op": "INCUBATE", "n": lit(1)}),
        json!({"op": "GOAD", "objects": creatures()}),
        json!({"op": "MANIFEST", "objects": hand}),
        json!({"op": "SHUFFLE", "player": you()}),
        json!({"op": "REVEAL", "objects": hand}),
    ] {
        let n = reflexive(json!([action]), 1);
        if n != 1 {
            wrong.push((action["op"].clone(), n));
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

#[test]
fn an_action_that_did_nothing_is_not_followed() {
    for op in ["TRANSFORM", "GOAD", "PHASE_OUT", "EXPLORE", "TAP"] {
        let action = if op == "TAP" {
            json!({"op": "TAP_OR_UNTAP", "objects": of_type("Creature"), "action": "TAP"})
        } else {
            json!({"op": op, "objects": of_type("Creature")})
        };
        assert_eq!(reflexive(json!([action]), 0), 0, "{op}");
    }
    assert_eq!(reflexive(json!([{"op": "BLIGHT", "n": lit(1)}]), 0), 0);
}

#[test]
fn one_action_with_many_events_is_followed_once() {
    let creatures = || of_type("Creature");
    let mill = || json!({"op": "MILL", "player": you(), "count": lit(3)});
    let draw = || json!({"op": "DRAW", "player": you(), "count": lit(2)});
    let times = |n: i64| json!({"op": "REPEAT", "times": lit(n), "body": [mill()]});
    for (action, wanted) in [
        (json!([mill()]), 1),
        (json!([draw()]), 1),
        (
            json!([{"op": "PUT_COUNTERS", "objects": creatures(), "kind": "charge",
                "count": lit(1)}]),
            1,
        ),
        (json!([{"op": "DESTROY", "objects": creatures()}]), 1),
        (
            json!([{"op": "TAP_OR_UNTAP", "objects": creatures(), "action": "TAP"}]),
            1,
        ),
        // Two parts of one action.
        (json!([mill(), draw()]), 1),
        // The same action twice.
        (json!([times(2)]), 2),
    ] {
        assert_eq!(reflexive(action.clone(), 2), wanted, "{action}");
    }
}

/// Player 2 of three makes a delayed trigger in turn 2 and leaves; the match goes on in turn 3.
fn leaves(trigger: Value, concede: bool) -> Table {
    let later = json!({"op": "CREATE_DELAYED_TRIGGER", "trigger": trigger, "oneShot": true,
        "effect": [gain(1)]});
    let later = sorcery("test.later", Value::Null, json!([later]), &[]);
    let body = card("test.body", "Creature", &[], "{0}", json!([]));
    let mut t = Table::new(&[(later, 3), (body, 6)], 3, 5);
    t.advance_to(2, "MAIN");
    t.begin("test.later", None);
    while t.stack_len() > 0 {
        t.step();
    }
    if concede {
        assert!(t.engine.concede(t.session, P2).unwrap().game_over.is_none());
    }
    t.advance_to(3, "MAIN");
    t
}

#[test]
fn a_delayed_trigger_ends_with_the_player_who_leaves() {
    leaves(each("UPKEEP"), true);
    let mut t = leaves(each("END"), true);
    t.advance_to(4, "MAIN");
    let enters = json!({"mode": "EVENT", "event": {"kind": "ENTERS",
        "subject": of_type("Creature")}});
    for (concede, wanted) in [(false, 1), (true, 0)] {
        let mut t = leaves(enters.clone(), concede);
        let before = t.life(2);
        t.begin("test.body", None);
        while t.stack_len() > 0 {
            t.step();
        }
        assert_eq!(t.life(2) - before, wanted);
    }
}

#[test]
fn each_end_step_triggers_also_in_the_turn_of_a_player_who_left() {
    for concede in [false, true] {
        let mut t = Table::new(&[(watcher(each("END"), None), 7)], 3, 5);
        t.act("test.watch", None);
        t.advance_to(2, "MAIN");
        assert_eq!(t.life(1), 21);
        if concede {
            t.engine.concede(t.session, P2).unwrap();
        }
        t.advance_to(3, "MAIN");
        assert_eq!(t.life(1), 22, "concede: {concede}");
    }
}
