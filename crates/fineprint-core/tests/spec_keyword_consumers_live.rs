// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-DSL-014/015, REQ-API-002. End-to-end keyword costs and optional triggers.
//! The cost classifier and spell memory for all 20 extensions are exercised by
//! req_dsl_014_extended_cost_instances. Independent REPLICATE and CONSPIRE
//! payment keys are checked by req_dsl_014_instance_replicate_conspire.
//! Here we require actual casts, payment prompts and resolution.
#[path = "spec_api_support.rs"]
mod support;

use fineprint_base::ids::PlayerId;
use fineprint_core::api::{ApiError, IRulesEngine, RulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse};
use fineprint_core::view::{HandEntryView, Viewer};
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Value, json};
use support::*;

#[derive(Clone, Copy)]
enum Case {
    Bond,
    Replicate,
}

fn exercise(seat: u32, case: Case, restore: bool) -> Value {
    let active = PlayerId::new(seat.into());
    let mut card = def(GREEN_2_2);
    card.card_def_id = "test.consumer".into();
    let f = &mut card.faces[0];
    f.mana_cost = Some(ManaCostDSL::parse("{0}").unwrap());
    let abilities = match case {
        Case::Bond => vec![json!({"kind":"KEYWORD","abilityId":"bind","keyword":"SOULBOND"})],
        Case::Replicate => {
            f.card_types = vec!["Instant".into()];
            f.power = None;
            f.toughness = None;
            let repeat = |id: &str, mana: &str| json!({"kind":"KEYWORD","abilityId":id,"keyword":"REPLICATE","params":{"cost":{"cost":"PAY_MANA","mana":mana}}});
            vec![
                repeat("first", "{1}"),
                repeat("second", "{0}"),
                json!({"kind":"SPELL","abilityId":"life","effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":1}}]}),
            ]
        }
    };
    f.abilities = abilities
        .into_iter()
        .map(|v| serde_json::from_value(v).unwrap())
        .collect();
    let mut engine = RulesEngine::new();
    let mut config = cfg();
    config.starting_player = Some(active);
    config.format.deck.max_copies = 6;
    config.decks = vec![deck(&[(&card.card_def_id, 6)]); 2];
    let report = engine.register_card_definitions(vec![card.seal().unwrap()]);
    assert!(report.rejected.is_empty(), "{report:?}");
    let mut s = start(&mut engine, config, 78);
    let mut casts = 0;
    let limit = match case {
        Case::Bond => 2,
        Case::Replicate => 1,
    };
    let mut choices = 0;
    for _ in 0..60 {
        let req = pending(&engine, s).expect("decision");
        let view = engine.get_player_view(s, Viewer::Player(active)).unwrap();
        assert!(
            view.zones.hands[&format!("PLAYER_{}", 3 - seat)]
                .iter()
                .all(
                    |v| matches!(v,HandEntryView::Hidden(h) if h.hidden && h.card_def_id.is_none())
                )
        );
        let mut answer = scripted_answer(&req);
        match &req.payload {
            ChoicePayload::PriorityAction { actions, .. } if view.zones.stack.is_empty() => {
                if casts == limit {
                    assert_eq!(choices, 1);
                    return json!(view);
                }
                if req.chooser == active
                    && let Some(a) = actions
                        .iter()
                        .find(|a| matches!(a, ChoiceResponse::InitiateCast { .. }))
                {
                    answer = a.clone();
                    casts += 1;
                }
            }
            ChoicePayload::ChooseCostsAndX {
                additional_costs, ..
            } if !additional_costs.is_empty() => {
                assert_eq!(additional_costs, &["REPLICATE", "REPLICATE"]);
                assert_eq!(req.chooser, active);
                let payment = |slot| ChoiceResponse::ConfigureCosts {
                    alternative: None,
                    additional: vec![slot],
                    x: None,
                    symbol_options: vec![],
                    harmonize: None,
                };
                let before = bytes(&engine, s);
                let mut probe = RulesEngine::new();
                let id = probe.deserialize_state(&before).unwrap();
                let p = respond(&mut probe, id, active, req.request_id, payment(0))
                    .unwrap()
                    .pending
                    .unwrap();
                assert!(
                    matches!(p.payload, ChoicePayload::PayManaAndCosts {auto_pay:false,ref locked_total,..} if locked_total=="{1}")
                );
                let locked = bytes(&probe, id);
                let denied = respond(
                    &mut probe,
                    id,
                    active,
                    p.request_id,
                    ChoiceResponse::PayCosts {
                        auto_pay: true,
                        methods: vec![],
                        mana_abilities: vec![],
                    },
                );
                assert!(
                    matches!(denied, Err(ApiError::IllegalResponse(_))),
                    "{denied:?}"
                );
                assert_eq!(bytes(&probe, id), locked);
                assert_eq!(before, bytes(&engine, s));
                answer = payment(1);
                choices += 1;
            }
            ChoicePayload::SelectObjectsFromZone { .. } => {
                answer = ChoiceResponse::SubmitObjectSelection {
                    objects: vec![request_objects(&req)[0]],
                };
            }
            _ if req.validate(&ChoiceResponse::Yes).is_ok() => {
                assert_eq!(active, req.chooser);
                choices += 1;
                answer = ChoiceResponse::Yes;
            }
            _ => {}
        }
        if restore {
            let before = bytes(&engine, s);
            let bad = if req.validate(&ChoiceResponse::PassPriority).is_ok() {
                ChoiceResponse::Yes
            } else {
                ChoiceResponse::PassPriority
            };
            assert!(matches!(
                respond(&mut engine, s, req.chooser, req.request_id, bad),
                Err(ApiError::IllegalResponse(_))
            ));
            assert_eq!(before, bytes(&engine, s));
            engine = RulesEngine::new();
            s = engine.deserialize_state(&before).unwrap();
            assert_eq!(pending(&engine, s), Some(req.clone()));
            assert_eq!(bytes(&engine, s), before);
        }
        respond(&mut engine, s, req.chooser, req.request_id, answer)
            .unwrap_or_else(|e| panic!("{req:?}: {e:?}"));
    }
    panic!("did not finish");
}

// REQ-DSL-014, CR 702.95a–d. Two entrants can form only one pair.
#[test]
fn req_dsl_014_soulbond_live() {
    for seat in [1, 2] {
        let view = exercise(seat, Case::Bond, false);
        assert_eq!(view["zones"]["battlefield"].as_array().unwrap().len(), 2);
        assert_eq!(view, exercise(seat, Case::Bond, true));
    }
}

// REQ-DSL-014, CR 702.56a–b. One paid instance adds exactly one copy.
#[test]
fn req_dsl_014_replicate_live() {
    for seat in [1, 2] {
        let view = exercise(seat, Case::Replicate, false);
        assert_eq!(view["players"][seat as usize - 1]["life"], 22);
        assert_eq!(view, exercise(seat, Case::Replicate, true));
    }
}

// REQ-DSL-014. Cross each alternative with every extended additional or
// mode cost. Two separate Conspire instances each contribute one payment,
// while a single Replicate instance may account for several copies
// (CR 702.78b, CR 702.56a). This tests the consumer, not keyword expansion.
#[test]
fn req_dsl_014_extended_cost_memory_isolated() {
    use fineprint_core::keywords::{
        AdditionalPayment, CostKind, check_cost_choice, cost_kind, paid_times, record_spell_history,
    };
    use fineprint_core::memory::SpellHistory;
    for alt in [
        "AWAKEN",
        "SURGE",
        "EMERGE",
        "PROWL",
        "SPECTACLE",
        "MUTATE",
        "CLEAVE",
        "MORE_THAN_MEETS_THE_EYE",
        "DISGUISE",
        "WEB_SLINGING",
        "SNEAK",
        "BEAM_ME_UP",
        "MAYHEM",
    ] {
        assert_eq!(cost_kind(alt), Some(CostKind::Alternative));
        for extra in [
            "JUMP_START",
            "CONSPIRE",
            "TEAMWORK",
            "TIERED",
            "OFFERING",
            "SPLICE",
            "REPLICATE",
        ] {
            let kind = if extra == "TIERED" {
                CostKind::ModeCost
            } else {
                CostKind::Additional
            };
            assert_eq!(cost_kind(extra), Some(kind));
            let times = if extra == "REPLICATE" { 3 } else { 1 };
            let n = if extra == "CONSPIRE" { 2 } else { 1 };
            let payments = vec![
                AdditionalPayment {
                    keyword: extra.into(),
                    times
                };
                n
            ];
            assert!(check_cost_choice(&[extra], &[]).is_err());
            assert!(check_cost_choice(&[alt, alt], &payments).is_err());
            check_cost_choice(&[alt], &payments).unwrap();
            let mut history = SpellHistory::default();
            record_spell_history(&mut history, Some(alt), &payments);
            let k = extra.to_ascii_lowercase();
            assert_eq!(paid_times(&history, &alt.to_ascii_lowercase()), 1);
            assert_eq!(paid_times(&history, &k), times * n as u64);
            assert_eq!(history.additional_costs.len(), 1);
            assert_eq!(history.additional_costs.get(&k), Some(&true));
            assert_eq!(history.costs_paid.len(), 1 + n * times as usize);
        }
    }
}
