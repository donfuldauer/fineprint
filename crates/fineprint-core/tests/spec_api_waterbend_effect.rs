// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Paying the cost of a WATERBEND instruction in a live game (REQ-DSL-010, REQ-DSL-011;
//! CR 701.67a, 601.2g, 701.26a), driven through the public API.

#[path = "spec_api_support.rs"]
mod support;

use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_core::api::{IRulesEngine, RulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse};
use fineprint_core::view::Viewer;
use fineprint_dsl::{card::CardDefinitionDSL, mana::ManaCostDSL};
use serde_json::{Value, json};
use support::*;

const P1: PlayerId = PlayerId::new(1);
const PROBE: &str = "test.probe";

fn card(id: &str, ty: &str, abilities: Value) -> CardDefinitionDSL {
    let mut c = def(GREEN_2_2);
    c.card_def_id = id.into();
    let f = &mut c.faces[0];
    f.name = id.into();
    f.card_types = vec![ty.into()];
    f.mana_cost = Some(ManaCostDSL::parse("{0}").expect("cost"));
    f.subtypes.clear();
    f.power = None;
    f.toughness = None;
    f.abilities = serde_json::from_value(abilities).expect("abilities");
    c.seal().expect("seal")
}

/// Resolves "waterbend {2}" with `rocks` artifacts whose mana ability has `cost`. The first one
/// is chosen to be tapped for the cost, then every offered mana ability is activated once.
/// Returns whether the cost was paid (a trigger gains 1 life for it) and how often a mana
/// ability of the chosen artifact was offered.
fn waterbend(rocks: usize, cost: &Value) -> (bool, usize) {
    let names: Vec<_> = (0..rocks).map(|i| format!("test.rock_{i}")).collect();
    let mut cards = vec![
        card(
            "test.watch",
            "Enchantment",
            json!([{"kind":"TRIGGERED","abilityId":"w",
                "trigger":{"mode":"EVENT","event":{"kind":"WATERBEND"}},
                "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":1}}]}]),
        ),
        card(
            PROBE,
            "Instant",
            json!([{"kind":"SPELL","abilityId":"run",
                "effect":[{"op":"WATERBEND","cost":[{"cost":"PAY_MANA","mana":"{2}"}]}]}]),
        ),
    ];
    cards.extend(names.iter().map(|n| {
        card(
            n,
            "Artifact",
            json!([{"kind":"ACTIVATED","abilityId":"make","isManaAbility":true,"cost":cost,
                "effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,
                    "params":{"mana":"{C}"}}]}]),
        )
    }));
    let mut engine = RulesEngine::new();
    let mut config = cfg();
    config.starting_player = Some(P1);
    // The opening hand is the whole deck.
    config.format.starting_hand_size = cards.len() as u32;
    config.format.deck.min_main = 1;
    config.format.deck.max_main = Some(20);
    config.format.deck.max_copies = 8;
    let main: Vec<_> = cards.iter().map(|c| (c.card_def_id.as_str(), 1)).collect();
    config.decks = vec![deck(&main), deck(&[(ID_LAND_GREEN, 8)])];
    let mut all = library();
    all.extend(cards.iter().cloned());
    let report = engine.register_card_definitions(all);
    assert!(report.rejected.is_empty(), "{report:?}");
    let s = start(&mut engine, config, 5);

    let mut chosen: Option<ObjectId> = None;
    let mut offers = 0;
    let mut cast = false;
    for _ in 0..200 {
        let req = pending(&engine, s).expect("game running");
        let view = json!(engine.get_player_view(s, Viewer::Player(P1)).expect("view"));
        let empty = view["zones"]["stack"] == json!([]);
        let answer = match &req.payload {
            ChoicePayload::PriorityAction { .. } if cast && empty => {
                return (view["players"][0]["life"] == 21, offers);
            }
            ChoicePayload::PriorityAction { actions, .. }
                if req.chooser == P1
                    && empty
                    && view["turnInfo"].to_string().contains("PRECOMBAT_MAIN") =>
            {
                let probe = object_in(&view["zones"], PROBE);
                let is_probe = |a: &&ChoiceResponse| matches!(a, ChoiceResponse::InitiateCast { object, .. } if Some(format!("OBJ_{}", object.get())) == probe);
                let casts = || {
                    actions
                        .iter()
                        .filter(|a| matches!(a, ChoiceResponse::InitiateCast { .. }))
                };
                // The probe is cast last.
                let next = casts().find(|a| !is_probe(a)).or_else(|| {
                    cast = true;
                    casts().next()
                });
                next.expect("a cast is offered").clone()
            }
            ChoicePayload::PayManaAndCosts {
                mana_abilities,
                auto_pay,
                ..
            } if chosen.is_some() => {
                offers += mana_abilities
                    .iter()
                    .filter(|(o, _)| Some(*o) == chosen)
                    .count();
                if *auto_pay || !mana_abilities.is_empty() {
                    ChoiceResponse::PayCosts {
                        auto_pay: *auto_pay,
                        methods: vec![],
                        mana_abilities: if *auto_pay {
                            vec![]
                        } else {
                            vec![mana_abilities[0].clone()]
                        },
                    }
                } else {
                    ChoiceResponse::DeclineOptionalPayment
                }
            }
            ChoicePayload::SelectObjectsFromZone { candidates }
                if req.reason.cr == "CR 701.67a" =>
            {
                assert_eq!(candidates.len(), rocks);
                chosen = Some(candidates[0]);
                ChoiceResponse::SubmitObjectSelection {
                    objects: vec![candidates[0]],
                }
            }
            _ => scripted_answer(&req),
        };
        respond(&mut engine, s, req.chooser, req.request_id, answer)
            .unwrap_or_else(|e| panic!("{req:?}: {e:?}"));
    }
    panic!("not resolved: {:?}", pending(&engine, s));
}

fn object_in(v: &Value, name: &str) -> Option<String> {
    match v {
        Value::Object(m) if m.get("cardDefId").is_some_and(|d| d == name) => {
            m.get("objectId")?.as_str().map(str::to_owned)
        }
        Value::Object(m) => m.values().find_map(|v| object_in(v, name)),
        Value::Array(a) => a.iter().find_map(|v| object_in(v, name)),
        _ => None,
    }
}

/// REQ-DSL-010, REQ-DSL-011. CR 701.67a, 701.26a: an artifact chosen to be tapped for the cost
/// is not tapped or sacrificed for mana as well, so one artifact never pays {2}; two do.
#[test]
fn req_dsl_010_waterbend_counts_each_permanent_once() {
    let tap = json!([{"cost":"TAP_SOURCE"}]);
    let sacrifice = json!([{"cost":"SACRIFICE","selector":{"ref":"SELF"},"count":{"LITERAL":1}}]);
    for cost in [tap, sacrifice] {
        assert_eq!(waterbend(1, &cost), (false, 0), "{cost}");
        assert_eq!(waterbend(2, &cost), (true, 0), "{cost}");
    }
}
