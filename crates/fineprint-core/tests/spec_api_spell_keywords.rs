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
