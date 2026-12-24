// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-DSL-014: keywords that stand for spell abilities (CR 113.3a), played in live matches.

#[path = "spec_api_hand_support.rs"]
mod hand;

use fineprint_core::choice::{ChoicePayload, ChoiceResponse as R, ChoiceTarget};
use fineprint_dsl::card::CardDefinitionDSL;
use hand::*;
use serde_json::{Value, json};

fn keyword(name: &str, params: Value) -> Value {
    let mut k = json!({"kind": "KEYWORD", "abilityId": "kw", "keyword": name});
    if !params.is_null() {
        k["params"] = params;
    }
    k
}

fn gain_life() -> Value {
    json!([{"op": "GAIN_LIFE", "player": {"ref": "CONTROLLER"}, "amount": {"LITERAL": 1}}])
}

/// A free sorcery that gains its controller 1 life and has the keyword `name`.
fn spell(name: &str) -> CardDefinitionDSL {
    sorcery(
        "test.spell",
        Value::Null,
        gain_life(),
        &[keyword(name, Value::Null)],
    )
}

fn creature(id: &str, abilities: Value) -> CardDefinitionDSL {
    card(id, "Creature", &[], "{0}", abilities)
}

fn blessed(t: &Table, player: usize) -> bool {
    t.view()["players"][player - 1]["designations"]["citysBlessing"] == true
}

/// REQ-DSL-014, REQ-SUB-003 (CR 702.131a): ascend on a sorcery is checked as it resolves.
#[test]
fn ascend_on_a_spell_needs_ten_permanents() {
    for bears in [9, 10] {
        let mut t = Table::new(
            &[
                (spell("ASCEND"), 1),
                (creature("test.bear", json!([])), bears),
            ],
            2,
            0,
        );
        for _ in 0..bears {
            t.act("test.bear", None);
        }
        assert!(!blessed(&t, 1), "nothing with ascend resolved");
        t.act("test.spell", None);
        assert_eq!(t.life(1), 21);
        assert_eq!(blessed(&t, 1), bears == 10);
    }
}

/// REQ-DSL-014, REQ-SUB-003 (CR 702.131b): with ascend on a permanent, the tenth permanent
/// gives the blessing at once, whichever comes last. The other player gets nothing.
#[test]
fn ascend_on_a_permanent_applies_at_any_time() {
    let ascending = || creature("test.ascending", json!([keyword("ASCEND", Value::Null)]));
    let bear = || creature("test.bear", json!([]));
    for last in ["test.ascending", "test.bear"] {
        let mut t = Table::new(&[(ascending(), 1), (bear(), 10)], 2, 0);
        if last == "test.bear" {
            t.act("test.ascending", None);
        }
        for _ in 0..9 - usize::from(last == "test.bear") {
            t.act("test.bear", None);
        }
        assert!(!blessed(&t, 1), "nine permanents");
        t.act(last, None);
        assert!(blessed(&t, 1), "ten permanents");
        assert!(!blessed(&t, 2));
    }
}

/// Casts `card` in the cast mode `mode`, its first alternative cost, and resolves it.
fn cast_with(t: &mut Table, card: &str, mode: &str) {
    let ChoicePayload::PriorityAction { actions, .. } = t.request().payload else {
        panic!("no priority")
    };
    let id = t.objects("hands", card)[0]["objectId"].clone();
    let action = actions
        .iter()
        .find(|a| {
            matches!(a, R::InitiateCast { object, cast_mode, .. }
                if cast_mode == mode && id == format!("OBJ_{}", object.get()))
        })
        .unwrap_or_else(|| panic!("{mode} not offered: {actions:?}"))
        .clone();
    t.answer(action);
    for _ in 0..40 {
        match t.request().payload {
            ChoicePayload::PriorityAction { .. } if t.view()["zones"]["stack"] == json!([]) => {
                return;
            }
            ChoicePayload::ChooseCostsAndX { .. } => t.answer(R::ConfigureCosts {
                alternative: (mode != "NORMAL").then_some(0),
                additional: vec![],
                x: None,
                symbol_options: vec![],
                harmonize: None,
            }),
            _ => t.step(),
        }
    }
    panic!("the stack does not empty");
}

fn awaken(id: &str, targets: Value, effect: Value) -> CardDefinitionDSL {
    let params = json!({"n": 2, "cost": [{"cost": "PAY_MANA", "mana": "{0}"}]});
    sorcery(id, targets, effect, &[keyword("AWAKEN", params)])
}

fn land() -> CardDefinitionDSL {
    card("test.land", "Land", &[], "", json!([]))
}

/// REQ-DSL-014 (CR 702.113a): the awaken cost puts the counters on the land and makes it a
/// 0/0 Elemental creature with haste that is still a land. The printed text runs too.
#[test]
fn awaken_animates_the_target_land() {
    let mut t = Table::new(
        &[
            (awaken("test.spell", Value::Null, gain_life()), 1),
            (land(), 1),
        ],
        2,
        0,
    );
    t.act("test.land", None);
    cast_with(&mut t, "test.spell", "AWAKEN");
    assert_eq!(t.life(1), 21);
    let land = t.objects("battlefield", "test.land")[0].clone();
    assert_eq!(land["counters"]["+1/+1"], 2, "{land}");
    let text = land.to_string();
    for part in ["LAND", "CREATURE", "Elemental", "HASTE"] {
        assert!(text.contains(part), "{part}: {text}");
    }
}

/// REQ-DSL-014 (CR 702.113b): cast for its mana cost the spell has no land target, and without
/// a land the awaken cost is not offered.
#[test]
fn awaken_needs_its_cost_and_a_land() {
    let mut t = Table::new(
        &[
            (awaken("test.spell", Value::Null, gain_life()), 1),
            (land(), 1),
        ],
        2,
        0,
    );
    let offered = format!("{:?}", t.request().payload);
    assert!(!offered.contains("AWAKEN"), "{offered}");
    t.act("test.land", None);
    t.asked.clear();
    cast_with(&mut t, "test.spell", "NORMAL");
    assert_eq!(t.life(1), 21);
    assert!(
        !t.asked
            .iter()
            .any(|(_, _, q)| matches!(q, ChoicePayload::ChooseTargets { .. })),
        "{:?}",
        t.asked
    );
    let land = t.objects("battlefield", "test.land")[0].clone();
    assert!(land["counters"]["+1/+1"].is_null(), "{land}");
}

/// REQ-DSL-014 (CR 702.113a, 601.2c): the land is a target beside those the spell prints.
#[test]
fn awaken_adds_its_target_to_the_printed_ones() {
    let spell = awaken(
        "test.spell",
        json!([{"slot": 0, "selector": {"zones": ["BATTLEFIELD"], "pred": "IS_CREATURE"}, "min": 1, "max": 1}]),
        json!([{"op": "DESTROY", "objects": {"ref": "TARGET", "slot": 0}}]),
    );
    let mut t = Table::new(
        &[
            (spell, 1),
            (land(), 1),
            (creature("test.bear", json!([])), 1),
        ],
        2,
        0,
    );
    t.act("test.land", None);
    t.act("test.bear", None);
    cast_with(&mut t, "test.spell", "AWAKEN");
    assert_eq!(t.count("graveyards", "test.bear"), 1);
    assert_eq!(
        t.objects("battlefield", "test.land")[0]["counters"]["+1/+1"],
        2
    );
}

/// Passes to the main phase after combat of `turn`, attacking player 2 with everything.
fn attack(t: &mut Table, turn: u64) {
    for _ in 0..200 {
        let info = t.view()["turnInfo"].clone();
        let phase = info["phase"].as_str().unwrap_or_default().to_owned();
        let q = t.request();
        if info["turnNumber"] == turn
            && phase.contains("POST")
            && matches!(q.payload, ChoicePayload::PriorityAction { .. })
        {
            return;
        }
        match q.payload {
            ChoicePayload::DeclareAttackers { attackers, .. } if q.chooser == P1 => {
                t.answer(R::SubmitAttackers {
                    attacks: attackers
                        .iter()
                        .map(|(id, _)| (*id, ChoiceTarget::Player(P2)))
                        .collect(),
                });
            }
            _ => t.step(),
        }
    }
    panic!("no combat: {}", t.view()["turnInfo"]);
}

/// REQ-DSL-014 (CR 702.99a, 702.99b): the card is exiled encoded on a creature, which then
/// casts a copy each time it deals combat damage to a player.
#[test]
fn cipher_casts_a_copy_after_combat_damage() {
    let mut t = Table::new(
        &[(spell("CIPHER"), 7), (creature("test.bear", json!([])), 7)],
        2,
        7,
    );
    t.act("test.bear", None);
    t.act("test.spell", None);
    t.act("test.spell", None);
    assert_eq!(t.life(1), 22);
    assert_eq!(t.count("exile", "test.spell"), 2);
    for (turn, life, damaged) in [(3, 24, 18), (5, 26, 16)] {
        attack(&mut t, turn);
        assert_eq!(t.life(2), damaged);
        assert_eq!(t.life(1), life, "each encoded card is copied");
        assert_eq!(t.count("exile", "test.spell"), 2, "copies are not encoded");
    }
}

/// REQ-DSL-014 (CR 702.99a): without a creature, or if its controller declines, the card is
/// put into the graveyard.
#[test]
fn cipher_is_optional_and_needs_a_creature() {
    for bears in [0, 1] {
        let mut t = Table::new(
            &[(spell("CIPHER"), 1), (creature("test.bear", json!([])), 1)],
            2,
            0,
        );
        for _ in 0..bears {
            t.act("test.bear", None);
        }
        t.accept = false;
        t.act("test.spell", None);
        assert_eq!(t.life(1), 21);
        assert_eq!(t.count("graveyards", "test.spell"), 1);
        assert_eq!(t.count("exile", "test.spell"), 0);
    }
}

/// REQ-DSL-014 (CR 702.99c): a creature that left the battlefield and came back is a new
/// object without the ability; the card stays exiled.
#[test]
fn cipher_ends_when_the_creature_leaves() {
    let kill = sorcery(
        "test.kill",
        Value::Null,
        json!([{"op": "DESTROY", "objects": of_type("Creature")}]),
        &[],
    );
    let mut t = Table::new(
        &[
            (spell("CIPHER"), 1),
            (creature("test.bear", json!([])), 1),
            (kill, 1),
        ],
        2,
        0,
    );
    t.act("test.bear", None);
    t.act("test.spell", None);
    let bear = t.objects("battlefield", "test.bear")[0].to_string();
    assert!(bear.contains("kw.k1.granted"), "{bear}");
    t.act("test.kill", None);
    assert_eq!(t.count("graveyards", "test.bear"), 1);
    assert_eq!(t.count("exile", "test.spell"), 1);
    let bear = t.objects("graveyards", "test.bear")[0].to_string();
    assert!(!bear.contains("kw.k1.granted"), "{bear}");
}

/// REQ-DSL-014 (CR 702.50a, 702.50b): after an epic spell resolves its controller casts no
/// spells, and each of that player's upkeeps puts one copy on the stack. The copies have no
/// epic ability, so their number does not grow.
#[test]
fn epic_copies_the_spell_each_upkeep() {
    let mut t = Table::new(&[(spell("EPIC"), 14)], 2, 7);
    t.act("test.spell", None);
    assert_eq!(t.life(1), 21);
    for (turn, life) in [(1, 21), (3, 22), (5, 23), (7, 24)] {
        t.advance_to(turn, "MAIN");
        assert_eq!(t.life(1), life, "turn {turn}");
        let offered = format!("{:?}", t.request().payload);
        assert!(!offered.contains("InitiateCast"), "turn {turn}: {offered}");
    }
    assert_eq!(t.life(2), 20);
    t.advance_to(8, "MAIN");
    assert_eq!(t.life(1), 24, "only its controller's upkeeps");
    let offered = format!("{:?}", t.request().payload);
    assert!(
        offered.contains("InitiateCast"),
        "player 2 may cast: {offered}"
    );
}

/// REQ-DSL-014 (CR 702.50a, 707.10c): the copy may have new targets, and is made although the
/// original target is gone.
#[test]
fn epic_copies_choose_new_targets() {
    let spell = sorcery(
        "test.spell",
        json!([{"slot": 0, "selector": {"zones": ["BATTLEFIELD"], "pred": "IS_CREATURE"}, "min": 1, "max": 1}]),
        json!([{"op": "DESTROY", "objects": {"ref": "TARGET", "slot": 0}}]),
        &[keyword("EPIC", Value::Null)],
    );
    let mut t = Table::new(&[(spell, 7), (creature("test.bear", json!([])), 7)], 2, 7);
    let bears = t.count("hands", "test.bear");
    assert!(bears >= 2 && t.count("hands", "test.spell") >= 1, "seed");
    for _ in 0..bears {
        t.act("test.bear", None);
    }
    t.act("test.spell", None);
    assert_eq!(t.count("graveyards", "test.bear"), 1);
    t.asked.clear();
    t.advance_to(3, "MAIN");
    assert_eq!(t.count("graveyards", "test.bear"), 2, "{:?}", t.asked);
}

/// REQ-DSL-014 (CR 702.192a): the first resolved spell of its name is exiled and copied in each
/// of its controller's precombat main phases. A later one is exiled and adds nothing.
#[test]
fn paradigm_copies_the_spell_each_main_phase() {
    let mut t = Table::new(&[(spell("PARADIGM"), 14)], 2, 7);
    t.act("test.spell", None);
    t.act("test.spell", None);
    assert_eq!(t.life(1), 22);
    assert_eq!(t.count("exile", "test.spell"), 2);
    for (turn, life) in [(3, 23), (5, 24)] {
        t.advance_to(turn, "POST");
        assert_eq!(t.life(1), life, "turn {turn}");
        assert_eq!(
            t.count("exile", "test.spell"),
            2,
            "the copy ceased to exist"
        );
        assert_eq!(t.life(2), 20);
    }
}

/// REQ-DSL-014 (CR 702.192a, 704.5e): the copy need not be cast; it then ceases to exist.
#[test]
fn paradigm_copy_is_optional() {
    let mut t = Table::new(&[(spell("PARADIGM"), 14)], 2, 7);
    t.act("test.spell", None);
    t.accept = false;
    t.advance_to(3, "POST");
    assert_eq!(t.life(1), 21);
    assert_eq!(t.count("exile", "test.spell"), 1);
}

/// A free sorcery that gains 1 life, with an awaken ability for each (N, cost).
fn awakens(instances: &[(u32, Value)], extra: &[Value]) -> CardDefinitionDSL {
    let mut abilities: Vec<_> = instances
        .iter()
        .enumerate()
        .map(|(i, (n, cost))| {
            let mut k = keyword("AWAKEN", json!({"n": n, "cost": cost}));
            k["abilityId"] = json!(format!("awaken{i}"));
            k
        })
        .collect();
    abilities.extend_from_slice(extra);
    sorcery("test.spell", Value::Null, gain_life(), &abilities)
}

fn pay_life(n: u32) -> Value {
    json!({"cost": "PAY_LIFE", "amount": {"LITERAL": n}})
}

fn free() -> Value {
    json!({"cost": "PAY_MANA", "mana": "{0}"})
}

/// An artifact with one free activated ability that targets something on the stack.
fn stack_tool(id: &str, op: &str) -> CardDefinitionDSL {
    let a = json!({"kind": "ACTIVATED", "abilityId": "use", "cost": [free()],
        "targets": [{"slot": 0, "min": 1, "max": 1, "selector": {"zones": ["STACK"]}}],
        "effect": [{"op": op, "objects": {"ref": "TARGET", "slot": 0}}]});
    card(id, "Artifact", &[], "{0}", json!([a]))
}

/// Casts the spell for its awaken cost `index` and leaves it on the stack.
fn begin_awakened(t: &mut Table, index: u32) {
    let ChoicePayload::PriorityAction { actions, .. } = t.request().payload else {
        panic!("no priority")
    };
    let action = actions
        .iter()
        .find(|a| matches!(a, R::InitiateCast { cast_mode, .. } if cast_mode == "AWAKEN"))
        .unwrap_or_else(|| panic!("not offered: {actions:?}"))
        .clone();
    t.asked.clear();
    t.answer(action);
    loop {
        match t.request().payload {
            ChoicePayload::PriorityAction { .. } => return,
            ChoicePayload::ChooseCostsAndX {
                alternative_costs, ..
            } => {
                assert_eq!(alternative_costs, ["AWAKEN"; 2]);
                t.answer(R::ConfigureCosts {
                    alternative: Some(index),
                    additional: vec![],
                    x: None,
                    symbol_options: vec![],
                    harmonize: None,
                });
            }
            _ => t.step(),
        }
    }
}

fn settle(t: &mut Table) {
    while t.view()["zones"]["stack"] != json!([]) || t.request().chooser != P1 {
        t.step();
    }
}

/// The +1/+1 counters on the only land.
fn counters(t: &Table) -> Value {
    t.objects("battlefield", "test.land")[0]["counters"]["+1/+1"].clone()
}

fn target_questions(t: &Table) -> Vec<usize> {
    t.asked
        .iter()
        .filter_map(|(_, _, q)| match q {
            ChoicePayload::ChooseTargets { slots, .. } => Some(slots.len()),
            _ => None,
        })
        .collect()
}

/// REQ-CAST-001, REQ-DSL-014 (CR 118.9a, 601.2b, 702.113a, 702.113b): of two awaken abilities the
/// player picks one. Only its cost, target and counters apply.
#[test]
fn awaken_twice_pays_for_one_instance() {
    for (index, n, life) in [(0, 2, 18), (1, 5, 21)] {
        let spell = awakens(&[(2, pay_life(3)), (5, free())], &[]);
        let mut t = Table::new(&[(spell, 1), (land(), 1)], 2, 0);
        t.act("test.land", None);
        begin_awakened(&mut t, index);
        assert_eq!(target_questions(&t), [1], "one question about one target");
        settle(&mut t);
        assert_eq!(counters(&t), n);
        assert_eq!(t.life(1), life);
        let text = t.objects("battlefield", "test.land")[0].to_string();
        assert!(
            text.contains("Elemental") && text.contains("HASTE"),
            "{text}"
        );
    }
}

/// REQ-CAST-001 (CR 601.2b, 702.113b): the cast is offered when only the second cost can be paid,
/// not when neither can, and without an awaken cost the spell has no target.
#[test]
fn awaken_twice_is_offered_for_one_payable_cost() {
    for (second, offered) in [(free(), true), (pay_life(100), false)] {
        let spell = awakens(&[(2, pay_life(100)), (5, second)], &[]);
        let mut t = Table::new(&[(spell, 1), (land(), 1)], 2, 0);
        assert!(!format!("{:?}", t.request().payload).contains("AWAKEN"));
        t.act("test.land", None);
        let actions = format!("{:?}", t.request().payload);
        assert_eq!(actions.contains("AWAKEN"), offered, "{actions}");
        if offered {
            begin_awakened(&mut t, 1);
            settle(&mut t);
            assert_eq!(counters(&t), 5);
        } else {
            t.asked.clear();
            t.act("test.spell", None);
            assert_eq!(target_questions(&t), [0; 0]);
            assert!(counters(&t).is_null());
        }
    }
}

/// REQ-CAST-001 (CR 601.2c, 702.113b): the target of the chosen ability is numbered after the
/// printed one.
#[test]
fn awaken_twice_keeps_the_printed_target() {
    let mut spell = awakens(&[(2, free()), (5, free())], &[]);
    let printed = awaken(
        "test.spell",
        json!([{"slot": 0, "selector": {"zones": ["BATTLEFIELD"], "pred": "IS_CREATURE"}, "min": 1, "max": 1}]),
        json!([{"op": "DESTROY", "objects": {"ref": "TARGET", "slot": 0}}]),
    );
    spell.faces[0].abilities[0] = printed.faces[0].abilities[0].clone();
    let bear = creature("test.bear", json!([]));
    let mut t = Table::new(&[(spell.seal().unwrap(), 1), (land(), 1), (bear, 1)], 2, 0);
    t.act("test.land", None);
    t.act("test.bear", None);
    begin_awakened(&mut t, 1);
    assert_eq!(target_questions(&t), [2]);
    settle(&mut t);
    assert_eq!(t.count("graveyards", "test.bear"), 1);
    assert_eq!(counters(&t), 5);
}

/// REQ-CAST-001 (CR 118.9a, 702.113a): a copy has the same awaken ability, also when storm makes
/// it after the original was countered.
#[test]
fn awaken_twice_is_copied() {
    for storm in [false, true] {
        let extra = [keyword("STORM", Value::Null)];
        let mut spell = awakens(
            &[(2, free()), (5, free())],
            if storm { &extra } else { &[] },
        );
        if storm {
            spell.faces[0].abilities.rotate_left(1);
            spell = spell.seal().unwrap();
        }
        let op = if storm {
            "COUNTER_SPELL"
        } else {
            "COPY_SPELL_OR_ABILITY"
        };
        let mut t = Table::new(
            &[(spell, 1), (land(), 1), (stack_tool("test.tool", op), 1)],
            2,
            0,
        );
        t.act("test.land", None);
        t.act("test.tool", None);
        begin_awakened(&mut t, 1);
        t.begin("test.tool", Some("use"));
        settle(&mut t);
        assert_eq!(counters(&t), if storm { 5 } else { 10 }, "storm: {storm}");
    }
}

/// REQ-CAST-001 (CR 118.9a): a cast without paying the mana cost, or for another alternative
/// cost, runs no awaken ability.
#[test]
fn awaken_twice_needs_its_own_cost() {
    for how in [
        json!({"withoutPaying": true}),
        json!({"altCost": [pay_life(1)]}),
    ] {
        let mut step = json!({"op": "CAST_FROM",
            "objects": {"zones": ["HAND"], "pred": "HAS_CARD_TYPE", "value": {"name": "Sorcery"}}});
        step.as_object_mut()
            .unwrap()
            .extend(how.as_object().unwrap().clone());
        let a =
            json!({"kind": "ACTIVATED", "abilityId": "use", "cost": [free()], "effect": [step]});
        let tool = card("test.tool", "Artifact", &[], "{0}", json!([a]));
        let spell = awakens(&[(2, free()), (5, free())], &[]);
        let mut t = Table::new(&[(spell, 1), (land(), 1), (tool, 1)], 2, 0);
        t.act("test.land", None);
        t.act("test.tool", None);
        t.act("test.tool", Some("use"));
        assert_eq!(t.count("graveyards", "test.spell"), 1, "{how}");
        assert!(counters(&t).is_null(), "{how}");
    }
}

/// REQ-CORE-006, REQ-NFR-006, REQ-API-004: a match saved with the spell on the stack goes on the
/// same way.
#[test]
fn awaken_twice_survives_a_save() {
    use fineprint_core::api::IRulesEngine;
    let spell = awakens(&[(2, free()), (5, free())], &[]);
    let mut t = Table::new(&[(spell, 1), (land(), 1)], 2, 0);
    t.act("test.land", None);
    begin_awakened(&mut t, 1);
    let bytes = t.engine.serialize_state(t.session).unwrap();
    let copy = t.engine.deserialize_state(&bytes).unwrap();
    let live = t.session;
    let mut ends = vec![];
    for session in [live, copy] {
        t.session = session;
        let before = t.view()["stateHash"].clone();
        settle(&mut t);
        assert_eq!(counters(&t), 5);
        ends.push((before, t.view()["stateHash"].clone()));
    }
    assert!(ends[0].0.is_string());
    assert_eq!(ends[0], ends[1]);
}
