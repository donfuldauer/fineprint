// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-DSL-014: keywords that stand for spell abilities (CR 113.3a), played in live matches.

#[path = "spec_api_hand_support.rs"]
mod hand;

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
