// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Spells whose effect uses the X announced for their cost: the registration smoke test and the
//! live cast (REQ-ING-010, REQ-CAST-001; CR 107.3a, 107.3i, 107.3m). Synthetic cards only.
#[path = "spec_api_hand_support.rs"]
mod hand;
use fineprint_core::api::{IRulesEngine, RulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse as R};
use fineprint_dsl::card::{CardDefinitionDSL, SupportStatus};
use hand::*;
use serde_json::{Value, json};

fn gain_x() -> Value {
    json!([{"op": "GAIN_LIFE", "player": {"ref": "CONTROLLER"}, "amount": "X"}])
}

fn with_cost(cost: &str, effect: Value) -> CardDefinitionDSL {
    let spell = json!([{"kind": "SPELL", "abilityId": "run", "effect": effect}]);
    card("test.spell", "Sorcery", &[], cost, spell)
}

/// Answers the pending question; pays costs with mana abilities.
fn step(t: &mut Table) {
    if let ChoicePayload::PayManaAndCosts {
        auto_pay,
        mana_abilities,
        ..
    } = t.request().payload
    {
        t.answer(R::PayCosts {
            auto_pay,
            methods: vec![],
            mana_abilities: if auto_pay { vec![] } else { mana_abilities },
        });
    } else {
        t.step();
    }
}

/// The registration status of `d` and its reported faults.
fn registered(d: CardDefinitionDSL) -> (bool, Vec<String>) {
    let mut e = RulesEngine::new();
    let id = d.card_def_id.clone();
    let r = e.register_card_definitions(vec![d]);
    assert!(r.rejected.is_empty(), "{r:?}");
    let ok = e.card_definition(&id).unwrap().support_status != SupportStatus::Unsupported;
    let faults = e.get_card_support_report().into_iter();
    (ok, faults.flat_map(|r| r.faults).collect())
}

/// REQ-ING-010, REQ-CAST-001, CR 107.3a, 107.3i: the smoke test accepts a spell that uses its X,
/// and the live spell uses the announced value.
#[test]
fn req_ing_010_spell_with_x_registers_and_resolves() {
    let spell = with_cost("{X}{C}", gain_x());
    assert_eq!(registered(spell.clone()), (true, vec![]));
    let make = json!([{"kind": "ACTIVATED", "abilityId": "make", "isManaAbility": true,
        "cost": [{"cost": "TAP_SOURCE"}],
        "effect": [{"op": "NATIVE_EFFECT", "id": "native.mana.add", "version": 1,
            "params": {"mana": "{C}{C}{C}{C}"}}]}]);
    let rock = card("test.rock", "Artifact", &[], "{0}", make);
    let mut t = Table::new(&[(spell, 1), (rock, 1)], 2, 0);
    t.act("test.rock", None);
    let ChoicePayload::PriorityAction { actions, .. } = t.request().payload else {
        panic!("no priority")
    };
    let cast = actions
        .into_iter()
        .find(|a| matches!(a, R::InitiateCast { .. }))
        .expect("the spell is offered");
    t.answer(cast);
    let ChoicePayload::ChooseCostsAndX { x_range, .. } = t.request().payload else {
        panic!("no cost question: {:?}", t.request())
    };
    assert_eq!(x_range, Some((0, 4)));
    t.answer(R::ConfigureCosts {
        alternative: None,
        additional: vec![],
        x: Some(3),
        symbol_options: vec![],
        harmonize: None,
    });
    for _ in 0..20 {
        if t.count("graveyards", "test.spell") == 1 {
            break;
        }
        step(&mut t);
    }
    assert_eq!(t.life(1), 23);
}

/// REQ-ING-010, CR 107.3a: an X that no cost announces has no value, and an unsupported
/// instruction after a use of X is still found.
#[test]
fn req_ing_010_smoke_test_still_rejects_unsupported_x_spells() {
    let (ok, faults) = registered(with_cost("{1}", gain_x()));
    assert!(!ok && faults[0].contains("X has no value"), "{faults:?}");
    let mut effect = gain_x();
    effect.as_array_mut().unwrap().push(json!(
        {"op": "NATIVE_EFFECT", "id": "native.test.unknown", "version": 1, "params": {}}
    ));
    let (ok, faults) = registered(with_cost("{X}", effect));
    assert!(!ok && !faults.is_empty(), "{faults:?}");
}
