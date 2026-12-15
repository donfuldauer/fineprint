// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Live synthetic activated abilities with real macro expansions. REQ-DSL-014, REQ-DSL-015.
mod spec_api_support;
use fineprint_base::ids::PlayerId;
use fineprint_core::{
    api::{IRulesEngine, RulesEngine},
    choice::{ChoicePayload as P, ChoiceResponse as R, PendingChoiceRequest},
    view::{HandEntryView, OmniscientGameState, Viewer, object_wire, player_wire},
};
use fineprint_dsl::{
    ability::{AbilityBase, KeywordInstanceAST},
    mana::ManaCostDSL,
};
use serde_json::{Value, json};
use spec_api_support::*;
const SEATS: [PlayerId; 2] = [PlayerId::new(1), PlayerId::new(2)];

fn play(
    active: PlayerId,
    keyword_action: &str,
    params: Value,
    creatures: usize,
    mut answer: impl FnMut(&PendingChoiceRequest) -> R,
) -> OmniscientGameState {
    let mut kw = KeywordInstanceAST::new(AbilityBase::new("probe"), keyword_action);
    kw.params = serde_json::from_value(params).unwrap();
    let effect = fineprint_core::keywords::expand_action(&kw).unwrap();
    let mut card = def(GREEN_2_2);
    card.card_def_id = "test.action_probe".into();
    let face = &mut card.faces[0];
    face.mana_cost = Some(ManaCostDSL::parse("{0}").unwrap());
    let cost = if keyword_action == "MONSTROSITY" {
        "{X}"
    } else {
        "{0}"
    };
    face.abilities = vec![
        serde_json::from_value(json!({
            "kind":"ACTIVATED","abilityId":"probe",
            "cost":[{"cost":"PAY_MANA","mana":cost}],"effect":effect
        }))
        .unwrap(),
    ];

    if keyword_action == "MONSTROSITY" {
        face.abilities.push(serde_json::from_value(json!({
            "kind":"TRIGGERED","abilityId":"remember_x",
            "trigger":{"mode":"EVENT","event":{"kind":"DESIGNATION_GAINED","subject":{"ref":"SELF"},"filters":{"kind":"Monstrous"}}},
            "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":"X"}]
        })).unwrap());
        face.card_types = vec!["Artifact".into()];
        face.power = None;
        face.toughness = None;
        face.subtypes.clear();
        face.abilities.push(serde_json::from_value(json!({
            "kind":"ACTIVATED","abilityId":"supply","isManaAbility":true,
            "cost":[{"cost":"TAP_SOURCE"}],
            "effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,"params":{"mana":"{G}{G}"}}]
        })).unwrap());
    }
    if keyword_action == "SURVEIL" {
        face.abilities.push(
            serde_json::from_value(json!({
                "kind":"TRIGGERED","abilityId":"completion",
                "trigger":{"mode":"EVENT","event":{"kind":"SURVEIL"}},
                "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":1}}]
            }))
            .unwrap(),
        );
    }
    let mut config = cfg();
    config.format.deck.max_copies = 6;
    config.decks = vec![deck(&[(&card.card_def_id, 6)]); 2];
    config.starting_player = Some(active);
    let mut e = RulesEngine::new();
    let registration = e.register_card_definitions(vec![card.seal().unwrap()]);
    assert!(registration.rejected.is_empty(), "{registration:?}");
    let s = start(&mut e, config, 27);
    let mut fork = None;
    let mut activated = false;
    for _ in 0..70 {
        let req = pending(&e, s).unwrap();
        let view = e.get_omniscient_state(s).unwrap();
        let reply = match &req.payload {
            P::PriorityAction { .. } if view.zones.stack.is_empty() && activated => return view,
            P::PriorityAction { actions, .. }
                if view.zones.stack.is_empty() && req.chooser == active =>
            {
                if view.zones.battlefield.len() < creatures {
                    actions
                        .iter()
                        .find(|a| matches!(a, R::InitiateCast { .. }))
                        .cloned()
                        .unwrap_or(R::PassPriority)
                } else {
                    activated = true;
                    actions
                        .iter()
                        .find(|a| matches!(a, R::Activate { ability_id,.. } if ability_id=="probe"))
                        .unwrap()
                        .clone()
                }
            }
            P::ChooseCostsAndX {
                x_range: Some(_), ..
            }
            | P::SelectObjectsFromZone { .. }
            | P::OrderCards { .. }
            | P::ChooseModes { .. }
                if activated =>
            {
                if keyword_action == "SURVEIL" {
                    // CR 701.25d, CR 603.3. Neither the trigger nor its effect
                    // can be visible while the ordering is still pending.
                    assert_eq!(view.zones.stack.len(), 1);
                    assert!(view.players.iter().all(|p| p.life == 20));
                }
                let opponent = other(SEATS, req.chooser);
                let redacted = e.get_player_view(s, Viewer::Player(opponent)).unwrap();
                let who = player_wire(req.chooser);
                assert!(
                    redacted.zones.hands[&who]
                        .iter()
                        .all(|c| matches!(c, HandEntryView::Hidden(_)))
                );
                assert!(redacted.zones.libraries[&who].known_positions.is_none());
                let before = bytes(&e, s);
                let choice = answer(&req);
                assert!(respond(&mut e, s, opponent, req.request_id, choice.clone()).is_err());
                assert!(respond(&mut e, s, req.chooser, req.request_id, R::PassPriority).is_err());
                assert_eq!(bytes(&e, s), before);
                assert_eq!(pending(&e, s).as_ref(), Some(&req));
                if fork.is_none() {
                    let mut restored = RulesEngine::new();
                    let id = restored.deserialize_state(&before).unwrap();
                    fork = Some((restored, id));
                }
                choice
            }
            P::PayManaAndCosts { auto_pay: true, .. } if activated => R::PayCosts {
                auto_pay: true,
                methods: vec![],
                mana_abilities: vec![],
            },
            P::PayManaAndCosts { mana_abilities, .. } if activated => R::PayCosts {
                auto_pay: false,
                methods: vec![],
                mana_abilities: mana_abilities.clone(),
            },
            _ => scripted_answer(&req),
        };
        let result = respond(&mut e, s, req.chooser, req.request_id, reply.clone()).unwrap();
        if let Some((restored, id)) = &mut fork {
            assert_eq!(pending(restored, *id), Some(req.clone()));
            let second = respond(restored, *id, req.chooser, req.request_id, reply).unwrap();
            assert_eq!(fp(&result), fp(&second));
            for seat in SEATS {
                assert_eq!(
                    e.get_player_view(s, Viewer::Player(seat)).unwrap(),
                    restored.get_player_view(*id, Viewer::Player(seat)).unwrap()
                );
            }
        }
    }
    panic!("activation never resolved: {keyword_action}")
}

/// REQ-DSL-015, CR 701.48a
#[test]
fn req_dsl_015_live_learn() {
    for active in SEATS {
        let mut count = 0;
        let state = play(active, "LEARN", Value::Null, 1, |req| {
            assert_eq!(req.chooser, active);
            let P::SelectObjectsFromZone { candidates } = &req.payload else {
                panic!("{req:?}")
            };
            count += 1;
            R::SubmitObjectSelection {
                objects: vec![candidates[1]],
            }
        });
        assert_eq!(count, 1);
        let who = player_wire(active);
        assert_eq!(state.zones.graveyards[&who].len(), 1);
        assert_eq!(state.zones.hands[&who].len(), 2);
        assert_eq!(state.zones.libraries[&who].len(), 2);
    }
}

/// REQ-DSL-014, CR 701.39a
#[test]
fn req_dsl_014_live_bolster() {
    for active in SEATS {
        let mut picked = None;
        let state = play(active, "BOLSTER", json!({"n":2}), 2, |req| {
            assert_eq!(req.chooser, active);
            let P::SelectObjectsFromZone { candidates } = &req.payload else {
                panic!("{req:?}")
            };
            assert_eq!(candidates.len(), 2);
            picked = Some(object_wire(candidates[1]));
            R::SubmitObjectSelection {
                objects: vec![candidates[1]],
            }
        });
        let chosen = picked.expect("chooser must break the tie");
        for c in state.zones.battlefield {
            assert_eq!(
                c.counters.values().sum::<i64>(),
                if c.object_id == chosen { 2 } else { 0 }
            );
        }
    }
}

/// REQ-DSL-014, CR 701.25a, CR 701.25d, CR 603.3
#[test]
fn req_dsl_014_live_surveil() {
    for active in SEATS {
        let mut order = vec![];
        let state = play(active, "SURVEIL", json!({"n":3}), 1, |req| {
            assert_eq!(req.chooser, active);
            match &req.payload {
                P::SelectObjectsFromZone { candidates } => {
                    assert_eq!(candidates.len(), 3);
                    R::SubmitObjectSelection {
                        objects: vec![candidates[0]],
                    }
                }
                P::OrderCards {
                    cards,
                    destinations,
                } => {
                    assert_eq!(cards.len(), 2);
                    assert_eq!(destinations.len(), 1);
                    let top: Vec<_> = cards.iter().rev().copied().collect();
                    order = top.iter().copied().map(object_wire).collect();
                    R::SubmitOrdering {
                        top,
                        bottom: vec![],
                        graveyard: vec![],
                    }
                }
                _ => panic!("{req:?}"),
            }
        });
        assert_eq!(order.len(), 2);
        assert_eq!(
            state
                .players
                .iter()
                .find(|p| p.player_id == player_wire(active))
                .unwrap()
                .life,
            21
        );
        let who = player_wire(active);
        assert_eq!(state.zones.graveyards[&who].len(), 1);
        assert_eq!(
            state.zones.libraries[&who]
                .iter()
                .map(|x| x.object_id.clone())
                .collect::<Vec<_>>(),
            order
        );
    }
}

/// REQ-DSL-014, CR 701.55a, CR 701.55c, CR 701.55d, CR 101.4
#[test]
fn req_dsl_014_live_villainous() {
    for active in SEATS {
        let mut choosers = vec![];
        let gain = |n: i32| json!([{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":n}}]);
        let state = play(
            active,
            "FACE_A_VILLAINOUS_CHOICE",
            json!({"n":2,"player":{"players":"ALL_PLAYERS"},"optionA":gain(1),"optionB":gain(2)}),
            1,
            |req| {
                choosers.push(req.chooser);
                R::SelectModes {
                    modes: vec![u32::from(req.chooser == active)],
                }
            },
        );
        let opponent = other(SEATS, active);
        assert_eq!(choosers, [active, active, opponent, opponent]);
        assert_eq!(
            state
                .players
                .iter()
                .find(|p| p.player_id == player_wire(active))
                .unwrap()
                .life,
            26
        );
    }
}

/// REQ-DSL-014, CR 701.37a, CR 701.37c
#[test]
fn req_dsl_014_live_monstrosity() {
    for active in SEATS {
        let state = play(active, "MONSTROSITY", json!({"n":"X"}), 1, |req| {
            assert_eq!(req.chooser, active);
            let mut response = scripted_answer(req);
            let R::ConfigureCosts { x, .. } = &mut response else {
                panic!("{req:?}")
            };
            *x = Some(2);
            response
        });
        let permanent = &state.zones.battlefield[0];
        assert_eq!(permanent.counters.get("+1/+1"), Some(&2), "{permanent:?}");
        assert!(permanent.designations.contains_key("Monstrous"));
        assert_eq!(
            state
                .players
                .iter()
                .find(|p| p.player_id == player_wire(active))
                .unwrap()
                .life,
            22
        );
    }
}

/// REQ-DSL-015, REQ-NET-003, REQ-CORE-004, CR 701.48a.
#[test]
fn req_dsl_015_live_learn_sideboards() {
    use fineprint_core::choice::{AllowedValues, ChoiceValue};
    let mut probe = def(GREEN_2_2);
    probe.faces[0].mana_cost = Some(ManaCostDSL::parse("{0}").unwrap());
    probe.faces[0].abilities = vec![
        serde_json::from_value(json!({
            "kind":"ACTIVATED","abilityId":"study",
            "cost":[{"cost":"PAY_MANA","mana":"{0}"}],
            "effect":[{"op":"NATIVE_EFFECT","id":"native.action.learn","version":1,"params":{}}]
        }))
        .unwrap(),
    ];
    let lesson = |source: &str| {
        let mut d = def(source);
        let f = &mut d.faces[0];
        f.card_types = vec!["Sorcery".into()];
        f.subtypes = vec!["Lesson".into()];
        f.power = None;
        f.toughness = None;
        if source == BLUE_1_3 {
            f.abilities = vec![
                serde_json::from_value(json!({
                    "kind":"KEYWORD","abilityId":"dual","keyword":"COMPANION",
                    "params":{"condition":"test.condition.even_mana_values"}
                }))
                .unwrap(),
            ];
        }
        d.seal().unwrap()
    };
    let db = vec![
        probe.seal().unwrap(),
        lesson(RED_3_1),
        lesson(BLUE_1_3),
        lesson(BLACK_2_1),
        def(WHITE_1_1),
    ];
    let pick = |s: &str| R::SubmitChoiceValue {
        value: ChoiceValue::Text(s.to_owned()),
    };
    for active in SEATS {
        let mut config = cfg();
        config.format.deck_lists_open = true;
        config.format.deck.max_copies = 6;
        config.format.deck.max_sideboard = 4;
        config.starting_player = Some(active);
        config.decks = SEATS
            .iter()
            .map(|p| {
                let mut d = deck(&[(ID_GREEN_2_2, 6)]);
                d.sideboard = if *p == active {
                    deck(&[(ID_RED_3_1, 2), (ID_BLUE_1_3, 1), (ID_WHITE_1_1, 1)])
                } else {
                    deck(&[(ID_BLACK_2_1, 1)])
                }
                .main;
                d
            })
            .collect();
        let mut e = RulesEngine::new();
        let registration = e.register_card_definitions(db.clone());
        assert!(registration.rejected.is_empty(), "{registration:?}");
        let mut bad = config.clone();
        bad.decks[0].sideboard = deck(&[(ID_GREEN_2_2, 1)]).main;
        assert!(e.create_match(bad, 27).is_err());
        let mut oversized = config.clone();
        oversized.format.deck.max_copies = u32::MAX;
        oversized.format.deck.max_sideboard = u32::MAX;
        oversized.decks[0].sideboard = deck(&[(ID_RED_3_1, u32::MAX)]).main;
        let Err(fineprint_core::api::ApiError::InvalidDeck(report)) = e.create_match(oversized, 27)
        else {
            panic!("unbounded sideboard")
        };
        assert!(report.errors[0].message.contains("engine supports at most"));
        let s = start(&mut e, config.clone(), 27);
        let dual = active == SEATS[1];
        let mut companion_offered = false;
        let other = other(SEATS, active);
        let mut resolving = false;
        let mut attempts = 0;
        let mut lessons = 0;
        let mut selected = vec![];
        let owner = player_wire(active);
        for _ in 0..150 {
            let req = pending(&e, s).unwrap();
            let state = e.get_omniscient_state(s).unwrap();
            let reply = match &req.payload {
                P::PregameAction { eligible } => {
                    assert_eq!(req.chooser, active);
                    companion_offered = true;
                    R::SubmitPregame {
                        objects: if dual { eligible.clone() } else { vec![] },
                    }
                }
                P::PriorityAction { actions, .. }
                    if state.zones.stack.is_empty() && req.chooser == active =>
                {
                    if resolving {
                        resolving = false;
                        attempts += 1;
                        assert_eq!(lessons, attempts.min(4));
                        assert_eq!(state.zones.hands[&owner].len(), 2 + selected.len());
                        for viewer in [Viewer::Player(other), Viewer::Spectator] {
                            let their = e.get_player_view(s, viewer).unwrap();
                            let ids = their.zones.hands[&owner]
                                .iter()
                                .filter_map(|entry| match entry {
                                    HandEntryView::Hidden(h) => h.card_def_id.as_deref(),
                                    _ => panic!(),
                                })
                                .collect::<Vec<_>>();
                            if viewer == Viewer::Spectator {
                                assert!(ids.is_empty());
                                continue;
                            }
                            assert_eq!(ids.len(), selected.len());
                            for id in &selected {
                                assert!(ids.contains(id));
                            }
                        }
                        if attempts == 5 {
                            break;
                        }
                    }
                    if state.zones.battlefield.is_empty() {
                        actions
                            .iter()
                            .find(|a| matches!(a, R::InitiateCast { .. }))
                            .cloned()
                            .unwrap_or(R::PassPriority)
                    } else {
                        if attempts == 0 {
                            check_lesson_forks(&mut e, s, active);
                        }
                        resolving = true;
                        actions
                            .iter()
                            .find(|a| matches!(a,R::Activate{ability_id,..} if ability_id=="study"))
                            .unwrap()
                            .clone()
                    }
                }
                P::SelectObjectsFromZone { .. } if resolving => {
                    R::SubmitObjectSelection { objects: vec![] }
                }
                P::ChooseOptionOrValue {
                    allowed: AllowedValues::Texts(values),
                    ..
                } if resolving => {
                    assert!(req.hidden);
                    assert_eq!(req.chooser, active);
                    assert_eq!(values.len(), 4 - selected.len());
                    assert_eq!(
                        values.iter().any(|s| s.contains("(companion)")),
                        dual && attempts <= 1
                    );
                    assert!(
                        values
                            .iter()
                            .all(|s| !s.contains(ID_BLACK_2_1) && !s.contains(ID_WHITE_1_1))
                    );
                    for viewer in [Viewer::Player(other), Viewer::Spectator] {
                        let public =
                            serde_json::to_string(&e.get_player_view(s, viewer).unwrap()).unwrap();
                        assert!(!public.contains(ID_BLACK_2_1));
                        if !selected.contains(&ID_RED_3_1) {
                            assert!(!public.contains(ID_RED_3_1));
                        }
                    }
                    let before = bytes(&e, s);
                    for who in SEATS {
                        let wrong = if who == active {
                            pick(ID_BLACK_2_1)
                        } else {
                            req.default_on_timeout.clone()
                        };
                        assert!(respond(&mut e, s, who, req.request_id, wrong).is_err());
                        assert_eq!(bytes(&e, s), before);
                    }
                    let mut restored = RulesEngine::new();
                    let r = restored.deserialize_state(&before).unwrap();
                    assert_eq!(pending(&restored, r), Some(req.clone()));
                    let log = e.export_replay_log(s).unwrap();
                    let mut replay = RulesEngine::new();
                    let result = replay.load_replay_log(&log, &db, None).unwrap();
                    assert_eq!(pending(&replay, result.session.unwrap()), Some(req.clone()));
                    lessons += 1;
                    if attempts == 0 {
                        req.default_on_timeout.clone()
                    } else {
                        let id = if attempts == 1 {
                            ID_BLUE_1_3
                        } else {
                            ID_RED_3_1
                        };
                        selected.push(id);
                        pick(values.iter().find(|v| v.contains(id)).unwrap())
                    }
                }
                _ => scripted_answer(&req),
            };
            respond(&mut e, s, req.chooser, req.request_id, reply).unwrap();
        }
        assert_eq!(attempts, 5);
        assert!(companion_offered);
        let log = e.export_replay_log(s).unwrap();
        let result = RulesEngine::new().load_replay_log(&log, &db, None).unwrap();
        assert_eq!(
            result.state_hash,
            Some(e.get_omniscient_state(s).unwrap().state_hash)
        );
        let fresh = start(&mut e, config, 27);
        assert!(matches!(
            pending(&e, fresh).unwrap().payload,
            P::PregameAction { .. }
        ));
    }
}

/// REQ-API-004. A search can use its own submitted cards, never the opponent's.
fn check_lesson_forks(
    e: &mut RulesEngine,
    s: fineprint_core::api::MatchSessionId,
    active: PlayerId,
) {
    use fineprint_core::choice::{AllowedValues, ChoiceValue};
    let owner = player_wire(active);
    let pick = |s: &str| R::SubmitChoiceValue {
        value: ChoiceValue::Text(s.to_owned()),
    };
    let before = bytes(e, s);
    let sample = |viewer| fineprint_core::api::ForkOptions {
        determinize_for: Some(viewer),
        ..Default::default()
    };
    for viewer in SEATS {
        let branch = e.fork_match(s, sample(viewer)).unwrap();
        let saved = bytes(e, branch);
        let private = if viewer == active {
            ID_BLACK_2_1
        } else {
            ID_RED_3_1
        };
        assert!(
            !saved
                .windows(private.len())
                .any(|w| w == private.as_bytes())
        );
        if viewer != active {
            continue;
        }
        let branch = e.deserialize_state(&saved).unwrap();
        let mut started = false;
        let mut offered = false;
        for _ in 0..20 {
            let q = pending(e, branch).unwrap();
            let answer = match &q.payload {
                P::PriorityAction { actions, .. } if !started => {
                    started = true;
                    actions
                        .iter()
                        .find(|a| matches!(a,R::Activate{ability_id,..} if ability_id=="study"))
                        .unwrap()
                        .clone()
                }
                P::ChooseOptionOrValue {
                    allowed: AllowedValues::Texts(v),
                    ..
                } => {
                    assert_eq!(v.len(), 4);
                    offered = true;
                    pick(v.iter().find(|s| s.contains(ID_RED_3_1)).unwrap())
                }
                P::PriorityAction { .. } if offered => break,
                _ => scripted_answer(&q),
            };
            respond(e, branch, q.chooser, q.request_id, answer).unwrap();
        }
        assert!(offered);
        assert_eq!(
            e.get_omniscient_state(branch).unwrap().zones.hands[&owner].len(),
            3
        );
    }
    assert_eq!(bytes(e, s), before);
}
