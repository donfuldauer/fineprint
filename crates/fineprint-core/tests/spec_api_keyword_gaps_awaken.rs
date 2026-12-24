// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! A spell with two awaken abilities: each is its own alternative cost (REQ-DSL-014,
//! REQ-CAST-001, REQ-API-004; CR 702.113, 118.9a, 601.2b).

#[path = "spec_api_hand_support.rs"]
mod hand;

use fineprint_core::api::{ForkOptions, IRulesEngine, UnknownCardPrior};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse as R, ChoiceTarget};
use fineprint_dsl::card::{CardDefinitionDSL, SupportStatus};
use hand::*;
use serde_json::{Value, json};
use std::collections::BTreeMap;

const SPELL: &str = "test.spell";
const LAND: &str = "test.land";
/// The life gained by the printed spell ability.
const PRINTED: i64 = 100;
/// `(counters, life paid)` of the two awaken abilities.
const INSTANCES: [(i64, i64); 2] = [(2, 3), (5, 1)];

fn awaken(id: &str, (n, life): (i64, i64)) -> Value {
    json!({"kind": "KEYWORD", "abilityId": id, "keyword": "AWAKEN", "params": {"n": n,
        "cost": [{"cost": "PAY_LIFE", "amount": {"LITERAL": life}}]}})
}
fn spell() -> CardDefinitionDSL {
    let gain = json!([{"op": "GAIN_LIFE", "player": {"ref": "CONTROLLER"},
        "amount": {"LITERAL": PRINTED}}]);
    let abilities = [awaken("a1", INSTANCES[0]), awaken("a2", INSTANCES[1])];
    sorcery(SPELL, Value::Null, gain, &abilities)
}
fn copier() -> CardDefinitionDSL {
    card(
        "test.copier",
        "Instant",
        &[],
        "{0}",
        json!([{"kind": "SPELL", "abilityId": "run",
            "targets": [{"slot": 0, "min": 1, "max": 1, "selector": {"zones": ["STACK"]}}],
            "effect": [{"op": "COPY_SPELL_OR_ABILITY",
                "objects": {"ref": "TARGET", "slot": 0}}]}]),
    )
}
fn table() -> Table {
    let land = card(LAND, "Land", &[], "", json!([]));
    let mut t = Table::new(&[(spell(), 1), (land, 1), (copier(), 1)], 2, 0);
    t.act(LAND, None);
    t
}
/// Starts the cast of `name` in cast mode `mode` with the `alternative` cost, leaving it on the
/// stack. Returns the alternative costs offered and the number of target slots asked for.
fn cast(t: &mut Table, name: &str, mode: &str, alternative: Option<u32>) -> (usize, usize) {
    let id = t.objects("hands", name)[0]["objectId"].clone();
    let ChoicePayload::PriorityAction { actions, .. } = t.request().payload else {
        panic!("no priority: {:?}", t.request())
    };
    let action = actions
        .iter()
        .find(|a| {
            matches!(a, R::InitiateCast { object, cast_mode, .. }
                if cast_mode == mode && id == format!("OBJ_{}", object.get()))
        })
        .unwrap_or_else(|| panic!("{mode} not offered: {actions:?}"))
        .clone();
    t.answer(action);
    let (mut offered, mut slots_asked) = (0, 0);
    for _ in 0..20 {
        match t.request().payload {
            ChoicePayload::PriorityAction { .. } => return (offered, slots_asked),
            ChoicePayload::ChooseCostsAndX {
                alternative_costs, ..
            } => {
                offered = alternative_costs.len();
                t.answer(R::ConfigureCosts {
                    alternative,
                    additional: vec![],
                    x: None,
                    symbol_options: vec![],
                    harmonize: None,
                });
            }
            ChoicePayload::ChooseTargets { slots, .. } => {
                slots_asked += slots.len();
                let targets: Vec<Vec<ChoiceTarget>> =
                    slots.iter().map(|s| vec![s.legal[0]]).collect();
                t.answer(R::SelectTargets { targets });
            }
            _ => t.step(),
        }
    }
    panic!("the cast does not finish: {:?}", t.request());
}
fn resolve(t: &mut Table) {
    for _ in 0..40 {
        if matches!(t.request().payload, ChoicePayload::PriorityAction { .. })
            && t.view()["zones"]["stack"] == json!([])
        {
            return;
        }
        t.step();
    }
    panic!("the stack does not empty");
}
/// What the game shows of the result: life, the land's counters, types, power and toughness.
fn outcome(t: &Table) -> (i64, i64, bool, Value) {
    let land = t.objects("battlefield", LAND)[0].clone();
    let shown = land["evaluatedCharacteristics"].clone();
    let types = shown["cardTypes"].to_string();
    assert!(types.contains("LAND"), "still a land: {land}");
    (
        t.life(1),
        land["counters"]["+1/+1"].as_i64().unwrap_or(0),
        types.contains("CREATURE"),
        json!([shown["power"], shown["toughness"]]),
    )
}
/// The outcome of the spell cast with the alternative `i` of [`INSTANCES`], `resolutions`
/// times over (the original and its copies).
fn awakened((n, life): (i64, i64), resolutions: i64) -> (i64, i64, bool, Value) {
    let counters = n * resolutions;
    (
        20 - life + PRINTED * resolutions,
        counters,
        true,
        json!([counters, counters]),
    )
}
/// Casts with alternative `i` and leaves the spell on the stack.
fn on_stack(i: u32) -> Table {
    let mut t = table();
    let (offered, slots) = cast(&mut t, SPELL, "AWAKEN", Some(i));
    assert_eq!(offered, 2, "both alternative costs are offered");
    assert_eq!(slots, 1, "only the chosen ability targets");
    assert_eq!(t.view()["zones"]["stack"].as_array().unwrap().len(), 1);
    t
}
/// Both alternatives, resolved, give the two instances' outcomes, one each.
fn which(outcomes: &[(i64, i64, bool, Value); 2], resolutions: i64) -> [(i64, i64); 2] {
    let [a, b] = INSTANCES;
    let want = |i: (i64, i64)| awakened(i, resolutions);
    if outcomes[0] == want(a) {
        assert_eq!(outcomes[1], want(b));
        [a, b]
    } else {
        assert_eq!(outcomes, &[want(b), want(a)]);
        [b, a]
    }
}

/// REQ-DSL-014, REQ-CAST-001; CR 702.113a, 702.113b, 118.9a, 601.2b: only the chosen ability's
/// cost is paid, and only its target, counters and land effect apply. A face with two awaken
/// abilities is supported.
#[test]
fn req_cast_001_each_awaken_instance_is_its_own_alternative() {
    let t = table();
    let status = t.engine.card_definition(SPELL).unwrap().support_status;
    assert_ne!(status, SupportStatus::Unsupported);
    let outcomes = [0, 1].map(|i| {
        let mut t = on_stack(i);
        resolve(&mut t);
        outcome(&t)
    });
    which(&outcomes, 1);
}

/// REQ-DSL-014; CR 702.113b: cast for its mana cost the spell has no land target and neither
/// ability applies.
#[test]
fn req_dsl_014_normal_cast_applies_no_awaken() {
    let mut t = table();
    let (_, slots) = cast(&mut t, SPELL, "NORMAL", None);
    assert_eq!(slots, 0);
    resolve(&mut t);
    assert_eq!(outcome(&t), (20 + PRINTED, 0, false, json!([null, null])));
}

/// REQ-CAST-001; CR 707.10, 702.113b: a copy keeps the chosen awaken ability, and no cost is
/// paid for it.
#[test]
fn req_cast_001_copy_keeps_the_chosen_instance() {
    let outcomes = [0, 1].map(|i| {
        let mut t = on_stack(i);
        cast(&mut t, "test.copier", "NORMAL", None);
        resolve(&mut t);
        outcome(&t)
    });
    which(&outcomes, 2);
}

/// REQ-API-004; CR 601.2b: the chosen ability is part of the spell's state. A restored save and
/// plain and determinized forks resolve it as the original does.
#[test]
fn req_api_004_fork_and_restore_keep_the_chosen_instance() {
    let outcomes = [0, 1].map(|i| {
        let mut t = on_stack(i);
        let original = t.session;
        let bytes = t.engine.serialize_state(original).unwrap();
        let restored = t.engine.deserialize_state(&bytes).unwrap();
        let mut branches = vec![
            restored,
            t.engine
                .fork_match(original, ForkOptions::default())
                .unwrap(),
        ];
        for viewer in [P1, P2] {
            let other = if viewer == P1 { P2 } else { P1 };
            let list = [SPELL, LAND, "test.copier"].map(|c| (c.to_owned(), 1));
            let options = ForkOptions {
                determinize_for: Some(viewer),
                fork_salt: Some(11),
                unknown_card_prior: UnknownCardPrior {
                    lists: BTreeMap::from([(other, BTreeMap::from(list))]),
                },
            };
            branches.push(t.engine.fork_match(original, options).unwrap());
        }
        resolve(&mut t);
        let expected = outcome(&t);
        for branch in branches {
            t.session = branch;
            resolve(&mut t);
            assert_eq!(outcome(&t), expected, "alternative {i}");
        }
        expected
    });
    which(&outcomes, 1);
}
