// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Shared part of the `spec_api_undefined_x_*` tests: spells and abilities that use an X no cost
//! announces (REQ-CAST-001, REQ-CAST-002; CR 107.3f). Included with `#[path]`; on its own it is an
//! empty test target. Synthetic cards only.

// Each test file uses its own part of this file.
#![allow(dead_code, unused_imports)]

#[path = "spec_api_casting_leads_support.rs"]
mod leads;

pub use fineprint_base::ids::{ObjectId, PlayerId};
pub use fineprint_core::choice::{
    AllowedValues, ChoicePayload, ChoiceTarget, ChoiceType, ChoiceValue, PendingChoiceRequest,
};
pub use fineprint_core::zones::ZoneId;
pub use fineprint_dsl::card::CardDefinitionDSL;
pub use leads::*;
pub use serde_json::{Value, json};

pub const SPELL: &str = "test.spell";
pub const DEVICE: &str = "test.device";

/// "`player` gains X life."
pub fn gains_x(player: Value) -> Value {
    json!({"op": "GAIN_LIFE", "player": player, "amount": "X"})
}
pub fn gain_x() -> Value {
    gains_x(you())
}
/// "Each opponent loses X life."
pub fn drain_x() -> Value {
    json!({"op": "LOSE_LIFE", "player": {"ref": "EACH_OPPONENT"}, "amount": "X"})
}
pub fn destroy_target() -> Value {
    json!({"op": "DESTROY", "objects": {"ref": "TARGET", "slot": 0}})
}
/// A creature on the battlefield whose power compares `cmp` with X.
pub fn sized(cmp: &str) -> Value {
    within(
        "BATTLEFIELD",
        both(&[json!({"pred": "IS_CREATURE"}), power(cmp, json!("X"))]),
    )
}
/// A sorcery or instant with this SPELL ability, whose members `ability` gives.
pub fn spell_of(id: &str, kind: &str, cost: &str, mut ability: Value) -> CardDefinitionDSL {
    ability["kind"] = json!("SPELL");
    ability["abilityId"] = json!("run");
    card(id, kind, &[], cost, json!([ability]))
}
/// A sorcery without targets.
pub fn plain(cost: &str, effect: Value) -> CardDefinitionDSL {
    spell_of(SPELL, "Sorcery", cost, json!({ "effect": effect }))
}
/// A sorcery with one target of [`sized`].
pub fn aimed(cost: &str, cmp: &str, effect: Value) -> CardDefinitionDSL {
    let members = json!({"targets": [target(0, sized(cmp))], "effect": effect});
    spell_of(SPELL, "Sorcery", cost, members)
}
pub fn triggered(id: &str, event: Value, effect: Value) -> Value {
    json!({"kind": "TRIGGERED", "abilityId": id, "trigger": {"mode": "EVENT", "event": event},
        "effect": effect})
}

/// The range of the pending number question; `None` for any other question.
pub fn number(q: &PendingChoiceRequest) -> Option<(i64, i64)> {
    let ChoicePayload::ChooseOptionOrValue {
        option_type,
        allowed,
    } = &q.payload
    else {
        return None;
    };
    assert_eq!(q.choice_type, ChoiceType::ChooseOptionOrValue);
    assert_eq!(option_type, "NUMBER", "{q:?}");
    assert!(matches!(allowed, AllowedValues::Range), "{q:?}");
    let (min, max) = (
        i64::try_from(q.min).expect("min"),
        i64::try_from(q.max).expect("max"),
    );
    // CR 107.1b, D2: nonnegative, finite and not empty.
    assert!(0 <= min && min <= max, "{q:?}");
    q.validate(&q.default_on_timeout).expect("a valid default");
    Some((min, max))
}
pub fn value(n: i64) -> R {
    R::SubmitChoiceValue {
        value: ChoiceValue::Number(n),
    }
}
/// Whether the question announces an X (CR 601.2b).
pub fn announces_x(q: &PendingChoiceRequest) -> bool {
    matches!(
        q.payload,
        ChoicePayload::ChooseCostsAndX {
            x_range: Some(_),
            ..
        }
    )
}

/// Resolves the whole stack. The number questions must be exactly `numbers`, in order: who is
/// asked, and the answer. No X may be announced. Gives every question asked.
pub fn resolve(t: &mut Table, numbers: &[(PlayerId, i64)]) -> Vec<PendingChoiceRequest> {
    let mut left = numbers.iter();
    let mut asked = vec![];
    for _ in 0..200 {
        let q = t.request();
        if has_priority(t) {
            if stack(t) == 0 {
                assert_eq!(left.next(), None, "never asked; asked: {asked:?}");
                return asked;
            }
            submit(t, R::PassPriority);
            continue;
        }
        assert!(!announces_x(&q), "X is announced: {q:?}");
        if number(&q).is_some() {
            let (who, n) = left.next().unwrap_or_else(|| panic!("asked again: {q:?}"));
            assert_eq!(q.chooser, *who, "{q:?}");
            submit(t, value(*n));
        } else {
            submit(t, reply(&q, true));
        }
        asked.push(q);
    }
    panic!("the match does not go on: {asked:?}");
}
/// Passes until a number question is pending.
pub fn until_number(t: &mut Table) -> PendingChoiceRequest {
    for _ in 0..60 {
        let q = t.request();
        if number(&q).is_some() {
            return q;
        }
        assert!(!has_priority(t) || stack(t) > 0, "no X was asked");
        let a = if has_priority(t) {
            R::PassPriority
        } else {
            reply(&q, true)
        };
        submit(t, a);
    }
    panic!("no number question");
}
/// The match goes on into the next player's turn.
pub fn goes_on(t: &mut Table) {
    until(t, 2, "PRECOMBAT_MAIN", None, P2);
}
/// Arranges a match with `cards`, casts [`SPELL`] and gives priority with it on the stack.
pub fn begin_spell(cards: Vec<CardDefinitionDSL>, mana: usize) -> Table {
    let mut t = game(cards);
    pool(&mut t, units(mana, &[]));
    let it = in_hand(&mut t, SPELL);
    cast(&mut t, it, "NORMAL");
    for q in finish(&mut t) {
        assert!(!announces_x(&q) && number(&q).is_none(), "{q:?}");
    }
    assert_eq!(stack(&t), 1);
    t
}
/// Creatures of power 0 to 4: `test.power_N`.
pub fn creatures() -> Vec<CardDefinitionDSL> {
    (0..5)
        .map(|n| creature(&format!("test.power_{n}"), n))
        .collect()
}
/// The engine's greatest X, read from the question a resolving spell asks (D2: finite and
/// documented, so never written down here).
pub fn greatest_x() -> i32 {
    let mut t = begin_spell(vec![plain("{0}", json!([gain_x()]))], 0);
    let (_, max) = number(&until_number(&mut t)).unwrap();
    // A power is an i32; a greater bound is tested at a large power.
    i32::try_from(max).unwrap_or(1_000_000).min(1_000_000)
}
