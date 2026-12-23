// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-DSL-014: keywords that stand for spell abilities (CR 113.3a), played in live matches.

#[path = "spec_api_hand_support.rs"]
mod hand;

use fineprint_core::choice::{ChoicePayload, ChoiceResponse as R};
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
