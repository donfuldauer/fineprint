// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Permissions for one cast in all, what an attacker can be made to attack, Sagas that can't be
//! sacrificed, turns and combat phases that an effect ends, and rules that skip a step
//! (REQ-CAST-001, REQ-TURN-002, REQ-TURN-003, REQ-SBA-001, REQ-ING-008; CR 101.2, 310.8, 402.2,
//! 500.5a, 508.7a, 514.1, 601.3, 614.10, 704.5s, 725.1, 725.2).
#[path = "spec_api_siege_defeat_support.rs"]
mod s;
use fineprint_core::api::{IRulesEngine, RulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse as R, ChoiceTarget};
use s::*;
use serde_json::{Value, json};

const BF: &str = "battlefield";
fn native(id: &str, params: Value) -> Value {
    json!({"op": "NATIVE_EFFECT", "id": id, "version": 1, "params": params})
}
fn exile_casts(t: &Table) -> usize {
    let exile = t.view()["zones"]["exile"].to_string();
    let ChoicePayload::PriorityAction { actions, .. } = t.request().payload else {
        panic!()
    };
    assert_eq!(t.request().chooser, P1);
    actions
        .iter()
        .filter(|a| {
            matches!(a, R::InitiateCast { object, .. }
            if exile.contains(&format!("\"OBJ_{}\"", object.get())))
        })
        .count()
}

/// The cards player 1 may cast from exile at first, later in the turn and in the next own turn.
/// `cast_first` uses the permission in the first turn.
fn exile_permission(cast_first: bool, duration: Value) -> (usize, usize, usize) {
    let hand_creatures = json!({"zones": ["HAND"], "op": "AND", "conditions": [
        {"pred": "IS_CREATURE"}, {"pred": "OWNED_BY", "player": you()}]});
    let permit = json!([
        {"op": "MOVE", "objects": hand_creatures, "toZone": "EXILE"},
        {"op": "CREATE_CONTINUOUS_EFFECT", "duration": duration,
         "effects": [{"type": "RULE", "kind": "CAST_PERMISSION", "action": "CAST", "zone": "EXILE",
            "players": you(), "limit": 1,
            "objects": {"zones": ["EXILE"], "pred": "IS_CREATURE"}}]}]);
    let list = vec![
        (console(&[("permit", permit)]), 8),
        (card("test.x", "Creature", &[], "{0}", json!([])), 12),
    ];
    let mut t = Table::new(&list, 2, 8);
    t.act(CONSOLE, None);
    fire(&mut t, "permit");
    let before = exile_casts(&t);
    assert!(before >= 2, "setup: {before}");
    if cast_first {
        t.act("test.x", None);
        assert_eq!(t.count(BF, "test.x"), 1);
    }
    let same = exile_casts(&t);
    t.advance_to(3, "PRECOMBAT_MAIN");
    (before, same, exile_casts(&t))
}
#[test]
fn an_unused_permission_for_one_cast_lasts() {
    let (b, s, l) = exile_permission(false, json!({"kind": "PERMANENT"}));
    assert!(b == s && l == b, "{b} {s} {l}");
}
#[test]
fn a_permission_for_one_cast_in_all_is_used_up_for_good() {
    for d in [
        json!({"kind": "UNTIL_END_OF_NEXT_TURN_OF", "player": you()}),
        json!({"kind": "PERMANENT"}),
    ] {
        let (_, same, later) = exile_permission(true, d.clone());
        assert_eq!(same, 0, "same turn {d}");
        assert_eq!(
            later, 0,
            "the used permission is offered again on turn 3 {d}"
        );
    }
}

#[test]
fn an_attack_can_be_moved_to_an_own_siege() {
    let runner = card(
        "test.runner",
        "Creature",
        &[],
        "{0}",
        json!([{"kind": "KEYWORD", "abilityId": "kw", "keyword": "HASTE"}]),
    );
    let swap = json!([native(
        "native.combat.reselect_attack",
        json!({"objects": {"zones": ["BATTLEFIELD"], "pred": "IS_CREATURE"}})
    )]);
    let mut t = deployed(
        vec![
            battle("test.fort", &["Siege"], Some(3), "{3}", json!([])),
            runner,
            console(&[deploy(), ("swap", swap)]),
        ],
        &["test.runner"],
    );
    let fort = t.objects(BF, "test.fort")[0]["objectId"]
        .as_str()
        .unwrap()
        .to_owned();
    let is_fort = |x: &ChoiceTarget| matches!(x, ChoiceTarget::Object(o) if format!("OBJ_{}", o.get()) == fort);
    let mut declared = String::new();
    for _ in 0..20 {
        let q = t.request();
        if let ChoicePayload::DeclareAttackers { attackers, .. } = &q.payload {
            declared = format!("{attackers:?}");
            let a = attackers[0].0;
            submit(
                &mut t,
                R::SubmitAttackers {
                    attacks: vec![(a, ChoiceTarget::Player(P2))],
                },
            );
            break;
        }
        submit(&mut t, R::PassPriority);
    }
    assert!(
        declared.contains(&fort[4..]),
        "setup: the Siege is a legal attack: {declared}"
    );
    finish(&mut t, true);
    t.begin(CONSOLE, Some("swap"));
    let q = question(&mut t).expect("setup: the reselection asks");
    let ChoicePayload::ChooseTargets { slots, .. } = &q.payload else {
        panic!("{q:?}")
    };
    assert!(
        slots[0].legal.iter().any(is_fort),
        "Siege not offered: {:?}",
        slots[0].legal
    );
}

fn finished_sagas(with_law: bool) -> usize {
    let chapter = json!([{"kind": "TRIGGERED", "abilityId": "c1", "trigger": {"mode": "EVENT",
        "event": {"kind": "COUNTERS_PUT", "subject": itself(), "filters": {"chapter": 1}}},
        "effect": [gain(5)]}]);
    let ench = json!({"zones": ["BATTLEFIELD"], "op": "AND", "conditions": [
        {"pred": "HAS_CARD_TYPE", "value": {"name": "Enchantment"}},
        {"pred": "CONTROLLED_BY", "player": you()}]});
    let ban = law(
        json!({"type": "RULE", "kind": "PROHIBITION", "players": you(),
        "action": "SACRIFICE", "objects": ench}),
    );
    let offer = json!([{"op": "SACRIFICE", "player": you(), "count": lit(1), "selector": ench}]);
    let mut t = table(vec![
        ban,
        card("test.tale", "Enchantment", &["Saga"], "{0}", chapter),
        console(&[("offer", offer)]),
    ]);
    t.act(CONSOLE, None);
    if with_law {
        t.act("test.law", None);
        fire(&mut t, "offer");
        assert_eq!(
            t.count(BF, "test.law"),
            1,
            "setup: the ban works on effects"
        );
    }
    let life = t.life(1);
    t.act("test.tale", None);
    assert_eq!(t.life(1), life + 5, "setup: chapter resolved");
    t.count(BF, "test.tale")
}
#[test]
fn a_finished_saga_is_sacrificed() {
    assert_eq!(finished_sagas(false), 0);
}
#[test]
fn a_finished_saga_that_cannot_be_sacrificed_stays() {
    assert_eq!(finished_sagas(true), 1);
}

fn mana_after_combat(end: bool) -> Value {
    let list = vec![(
        console(&[
            (
                "mana",
                json!([native(
                    "native.mana.add",
                    json!({"mana": "{R}", "keepUntil": "END_OF_COMBAT"})
                )]),
            ),
            ("stop", json!([native("native.turn.end_combat", json!({}))])),
        ]),
        1,
    )];
    let mut t = Table::new(&list, 2, 0);
    t.act(CONSOLE, None);
    for _ in 0..20 {
        if t.view()["turnInfo"]["phase"] == "COMBAT"
            && has_priority(&t)
            && t.request().chooser == P1
        {
            break;
        }
        submit(&mut t, R::PassPriority);
    }
    assert_eq!(
        t.view()["turnInfo"]["phase"],
        "COMBAT",
        "{}",
        t.view()["turnInfo"]
    );
    fire(&mut t, "mana");
    assert_ne!(t.view()["players"][0]["manaPool"], json!([]));
    if end {
        t.begin(CONSOLE, Some("stop"));
    }
    t.advance_to(1, "POSTCOMBAT");
    t.view()["players"][0]["manaPool"].clone()
}
#[test]
fn mana_kept_until_end_of_combat_empties() {
    assert_eq!(mana_after_combat(false), json!([]));
}
#[test]
fn mana_kept_until_end_of_combat_empties_when_an_effect_ends_combat() {
    assert_eq!(mana_after_combat(true), json!([]), "mana survives");
}

fn hand_after_turn(destroy: bool, end: bool) -> usize {
    let mut steps = vec![];
    if destroy {
        steps.push(json!({"op": "DESTROY", "objects": of_type("Enchantment")}));
    }
    if end {
        steps.push(native("native.turn.end_turn", json!({})));
    }
    steps.push(gain(1));
    let list = vec![
        (
            law(
                json!({"type": "RULE", "kind": "MAX_HAND_SIZE", "players": you(), "unlimited": true}),
            ),
            1,
        ),
        (sorcery("test.stop", Value::Null, json!(steps), &[]), 1),
        (card("test.pad", "Artifact", &[], "{9}", json!([])), 10),
    ];
    let mut t = Table::new(&list, 2, 0);
    t.act("test.law", None);
    t.begin("test.stop", None);
    for _ in 0..60 {
        if t.view()["turnInfo"]["turnNumber"] == 2 {
            break;
        }
        t.step();
    }
    assert_eq!(t.view()["turnInfo"]["turnNumber"], 2);
    assert_eq!(t.count(BF, "test.law"), usize::from(!destroy), "setup");
    t.count("hands", "test.pad")
}
#[test]
fn the_hand_limit_follows_the_permanents() {
    assert_eq!(hand_after_turn(false, true), 10, "no maximum");
    assert_eq!(
        hand_after_turn(true, false),
        7,
        "destroyed, ordinary cleanup"
    );
}
#[test]
fn the_hand_limit_is_current_after_an_effect_ended_the_turn() {
    assert_eq!(hand_after_turn(true, true), 7, "no discard was asked");
}

fn skip_faults(rule: Value) -> Vec<String> {
    let mut e = RulesEngine::new();
    let _ = e.register_card_definitions(vec![law(rule)]);
    let report = e.get_card_support_report();
    report.into_iter().flat_map(|r| r.faults).collect()
}
#[test]
fn a_rule_that_skips_another_step_is_reported() {
    let skip = |k: &str, v: &str| {
        let mut rule = json!({"type": "RULE", "kind": "SKIP", "players": you()});
        rule[k] = json!(v);
        skip_faults(rule)
    };
    assert!(skip("step", "DRAW").is_empty());
    assert!(skip("step", "UPKEEP").is_empty());
    assert!(skip("turn", "EXTRA").is_empty());
    for step in ["UNTAP", "END"] {
        assert!(!skip("step", step).is_empty(), "{step}");
    }
}
