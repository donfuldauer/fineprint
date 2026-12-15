// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-FMT-005, REQ-FMT-002, REQ-API-002, REQ-SBA-001.
//! SpellLeader community rules 906.4a, 906.9–12 (https://oathbreakermtg.org/rules/).
//! Compare with Leader CR 903.9a, 903.9b and 704.6d using only public sessions.

#[path = "spec_api_support.rs"]
mod support;
use fineprint_base::ids::PlayerId;
use fineprint_core::{
    api::{IRulesEngine, RulesEngine},
    choice::{ChoicePayload, ChoiceResponse},
    events::Outcome,
    format::preset,
    view::{HandEntryView, Viewer},
    zones::ZoneId,
};
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::json;
use support::*;

fn play(mode: &str, seat: u32, destination: &str, accept: bool, restore: bool) -> Vec<String> {
    let with_signature = mode == "spell-leader";
    let active = PlayerId::new(seat.into());
    let other = PlayerId::new((3 - seat).into());
    let mut format = preset(mode).expect("registered preset");
    format.banlist_ref = None;
    let mut leader = def(if with_signature {
        include_str!("../../../tests/fixtures/cards/sba/sba_luminary.json")
    } else {
        include_str!("../../../tests/fixtures/cards/creatures/leader_2_2.json")
    });
    leader.color_identity = def(WHITE_1_1).color_identity;
    let f = &mut leader.faces[0];
    f.supertypes = vec!["Legendary".into()];
    f.mana_cost = Some(ManaCostDSL::parse("{0}").unwrap());
    f.abilities = vec![
        serde_json::from_value(json!({
            "kind":"ACTIVATED","abilityId":"depart",
            "cost":[{"cost":"PAY_MANA","mana":"{0}"}],
            "effect":[{"op":"MOVE","objects":{"ref":"SELF"},"toZone":destination}]
        }))
        .unwrap(),
    ];
    let leader = leader.seal().unwrap();
    let mut signature = def(WHITE_1_1);
    let f = &mut signature.faces[0];
    f.card_types = vec!["Instant".into()];
    f.power = None;
    f.toughness = None;
    f.mana_cost = Some(ManaCostDSL::parse("{0}").unwrap());
    f.abilities = vec![
        serde_json::from_value(json!({
            "kind":"SPELL","abilityId":"boost",
            "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":1}}]
        }))
        .unwrap(),
    ];
    let signature = signature.seal().unwrap();
    let mut land = def(include_str!(
        "../../../tests/fixtures/cards/demo/basic_plains.json"
    ));
    // One land supplies exactly the first repeat tax. No other mana source exists.
    land.faces[0].subtypes.clear();
    land.faces[0].abilities = vec![serde_json::from_value(json!({
        "kind":"ACTIVATED","abilityId":"supply","isManaAbility":true,
        "cost":[{"cost":"TAP_SOURCE"}],
        "effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,"params":{"mana":"{W}{W}"}}]
    })).unwrap()];
    let land = land.seal().unwrap();
    let n = if mode == "leader" { 100 } else { 60 };
    let mut entries = vec![
        (leader.card_def_id.as_str(), 1),
        (land.card_def_id.as_str(), n - 1 - u32::from(with_signature)),
    ];
    let mut command = vec![leader.card_def_id.clone()];
    if with_signature {
        entries.push((&signature.card_def_id, 1));
        command.push(signature.card_def_id.clone());
    }
    let mut d = deck(&entries);
    d.command_zone = command;
    let mut config = config_with(format, vec![d; 2]);
    config.starting_player = Some(active);
    let mut e = RulesEngine::new();
    let report = e.register_card_definitions(vec![leader.clone(), signature.clone(), land]);
    assert!(report.rejected.is_empty(), "{report:?}");
    let mut s = start(&mut e, config, 27);
    let mut casts = 0;
    let mut activated = false;
    let mut choices = 0;
    let mut supplied = false;
    let mut repeat_leader = false;
    let mut repeat_signature = false;
    let mut returned = false;
    let mut opponent_pass = false;
    let mut paid_tax = false;
    let mut moves = vec![];
    let mut trace = vec![];
    for _ in 0..75 {
        let r = pending(&e, s).unwrap();
        let mut answer = scripted_answer(&r);
        if let ChoicePayload::PriorityAction { actions, .. } = &r.payload {
            let view = e.get_player_view(s, Viewer::Player(active)).unwrap();
            if activated && view.zones.stack.is_empty() && choices != 0 && !returned {
                returned = true;
                assert_eq!(choices, 1);
                let target = match destination {
                    "GRAVEYARD" => ZoneId::Graveyard(active),
                    "EXILE" => ZoneId::Exile,
                    "HAND" => ZoneId::Hand(active),
                    _ => ZoneId::Library(active),
                };
                let expected = if !accept {
                    vec![(ZoneId::Battlefield, target)]
                } else if with_signature || matches!(destination, "HAND" | "LIBRARY") {
                    vec![(ZoneId::Battlefield, ZoneId::Command)]
                } else {
                    vec![(ZoneId::Battlefield, target), (target, ZoneId::Command)]
                };
                assert_eq!(moves, expected, "{mode} {destination} {accept}");
                if !with_signature || !accept || seat == 1 {
                    return trace;
                }
                // P2 spends the two mana on a second leader after both cards
                // have been cast once. A joint tax of four would forbid this.
                repeat_leader = true;
            }
            let available = actions
                .iter()
                .filter(|a| matches!(a, ChoiceResponse::InitiateCast { .. }))
                .collect::<Vec<_>>();
            if r.chooser == active
                && view.zones.stack.is_empty()
                && (repeat_leader || repeat_signature)
            {
                if !supplied {
                    assert!(available.is_empty(), "repeat must cost mana");
                    answer = actions
                        .iter()
                        .find(|a| matches!(a, ChoiceResponse::PlayLand { .. }))
                        .expect("land play")
                        .clone();
                    supplied = true;
                } else if casts == 2 {
                    assert_eq!(
                        available.len(),
                        1,
                        "two mana must suffice for exactly one repeat {r:?}"
                    );
                    answer = available[0].clone();
                    casts += 1;
                } else {
                    assert_eq!(casts, 3);
                    assert!(paid_tax);
                    assert!(
                        available.is_empty(),
                        "the land was spent and no more mana is available"
                    );
                    if repeat_leader {
                        assert!(
                            json!(view.zones.battlefield)
                                .as_array()
                                .unwrap()
                                .iter()
                                .any(|v| v["cardDefId"] == leader.card_def_id)
                        );
                    } else {
                        assert_eq!(json!(view)["players"][0]["life"], 22);
                    }
                    return trace;
                }
            } else if r.chooser == active && view.zones.stack.is_empty() && !activated {
                if casts == 0 && !available.is_empty() {
                    assert_eq!(available.len(), 1, "signature requires own leader");
                    let hand = &view.zones.hands[&format!("PLAYER_{}", 3 - seat)];
                    assert_eq!(hand.len(), 7);
                    assert!(hand.iter().all(|entry| matches!(entry, HandEntryView::Hidden(h) if h.hidden && h.card_def_id.is_none())));
                    answer = available[0].clone();
                    casts += 1;
                } else if casts == 1 && with_signature {
                    assert_eq!(available.len(), 1, "associated signature");
                    answer = available[0].clone();
                    casts += 1;
                } else if casts > 0 {
                    if with_signature {
                        assert!(available.is_empty(), "second signature must cost two");
                        let cards = json!(view.zones.command);
                        assert!(
                            cards
                                .as_array()
                                .unwrap()
                                .iter()
                                .any(|v| v["ownerId"] == format!("PLAYER_{seat}")
                                    && v["cardDefId"] == signature.card_def_id),
                            "{cards}"
                        );
                    }
                    if with_signature {
                        assert!(opponent_pass);
                    }
                    if with_signature && accept && seat == 1 {
                        repeat_signature = true;
                        answer = actions
                            .iter()
                            .find(|a| matches!(a, ChoiceResponse::PlayLand { .. }))
                            .expect("land play")
                            .clone();
                        supplied = true;
                    } else {
                        answer = actions
                            .iter()
                            .find(|a| matches!(a, ChoiceResponse::Activate { .. }))
                            .expect("departure action")
                            .clone();
                        activated = true;
                    }
                }
            } else if r.chooser == other
                && casts == 2
                && with_signature
                && !view.zones.stack.is_empty()
                && !activated
            {
                opponent_pass = true;
                assert!(
                    available.is_empty(),
                    "opponent's signature cannot use our leader"
                );
            }
        } else if r.validate(&ChoiceResponse::Yes).is_ok() {
            assert!(activated, "signature return must not ask a question: {r:?}");
            choices += 1;
            assert_eq!(r.chooser, active);
            assert_eq!(choices, 1, "duplicate choice for {mode} {destination}");
            answer = if accept {
                ChoiceResponse::Yes
            } else {
                ChoiceResponse::No
            };
            let before = bytes(&e, s);
            assert!(respond(&mut e, s, other, r.request_id, answer.clone()).is_err());
            assert_eq!(before, bytes(&e, s));
            if restore {
                e = RulesEngine::new();
                s = e.deserialize_state(&before).unwrap();
                assert_eq!(pending(&e, s), Some(r.clone()));
            }
        }
        if let ChoicePayload::PayManaAndCosts {
            locked_total,
            mana_abilities,
            ..
        } = &r.payload
        {
            assert_eq!(locked_total, "{2}");
            paid_tax = true;
            answer = ChoiceResponse::PayCosts {
                auto_pay: false,
                methods: vec![],
                mana_abilities: mana_abilities.clone(),
            };
        }
        let step = respond(&mut e, s, r.chooser, r.request_id, answer.clone())
            .unwrap_or_else(|err| panic!("{mode} {answer:?} {err:?} {r:?}"));
        trace.push(fp(&step));
        if activated && !returned {
            for ev in step.events {
                if let Outcome::ZoneChange(m) = ev.outcome
                    && m.from != ZoneId::Stack
                {
                    moves.push((m.from, m.to));
                }
            }
        }
    }
    panic!("missing return decision: {mode} {destination} casts {casts}, activated {activated}")
}

#[test]
fn req_fmt_005_signature_requires_leader_returns_and_charges_its_own_tax() {
    for accept in [true, false] {
        for seat in [1, 2] {
            assert_eq!(
                play("spell-leader", seat, "GRAVEYARD", accept, false),
                play("spell-leader", seat, "GRAVEYARD", accept, true)
            );
        }
    }
}

#[test]
fn req_fmt_002_req_sba_001_replacement_versus_state_based_return() {
    for mode in ["leader", "short-leader"] {
        for destination in ["HAND", "LIBRARY", "GRAVEYARD", "EXILE"] {
            for accept in [false, true] {
                play(mode, 2, destination, accept, true);
            }
        }
    }
}
