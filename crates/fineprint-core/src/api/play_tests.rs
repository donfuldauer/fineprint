// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Two-player end-to-end scripts exercising only the public IRulesEngine protocol.
use super::test_support::{P1, P2, config, deck_of, defs, scripted};
use super::{GameOverReason, IRulesEngine, PlayerAction, RulesEngine};
use crate::choice::{ChoicePayload, ChoiceResponse, ChoiceTarget};
use crate::events::GameEvent;
use crate::format::TimeoutPolicy;
use fineprint_dsl::card::CardDefinitionDSL;
use fineprint_dsl::mana::ManaCostDSL;

fn battle(restore: bool) -> Vec<u8> {
    let mut engine = RulesEngine::new();
    let mut creature = defs().remove(0);
    creature.card_def_id = "test.battle_unit".into();
    creature.faces[0].mana_cost = Some(ManaCostDSL::parse("{G}").expect("mana"));
    creature.faces[0].abilities.push(
        serde_json::from_value(serde_json::json!({
            "kind":"ACTIVATED","abilityId":"recover",
            "cost":[{"cost":"PAY_LIFE","amount":{"LITERAL":1}}],
            "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":1}}]
        }))
        .expect("activated ability"),
    );
    creature.faces[0].abilities.push(
        serde_json::from_value(serde_json::json!({
            "kind":"TRIGGERED","abilityId":"welcome",
            "trigger":{"mode":"EVENT","event":{"kind":"ENTERS"}},
            "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":2}}]
        }))
        .expect("triggered ability"),
    );
    let mut triggered = false;
    let creature = creature.seal().expect("sealed");
    let land = CardDefinitionDSL::from_json(include_bytes!(
        "../../../../tests/fixtures/cards/lands/mana_land_green.json"
    ))
    .expect("land");
    let mut cfg = config(TimeoutPolicy::AutoPass);
    cfg.format.starting_life = 2;
    cfg.format.starting_hand_size = 5;
    cfg.starting_player = Some(P1);
    let mut deck = deck_of(&creature.card_def_id, 4);
    deck.main.extend(deck_of(&land.card_def_id, 4).main);
    cfg.decks = vec![deck.clone(), deck];
    assert!(
        engine
            .register_card_definitions(vec![land, creature])
            .rejected
            .is_empty()
    );
    let mut session = engine.create_match(cfg, 37).expect("match");
    let (mut played, mut cast, mut activated, mut attacked, mut resolved, mut damage) =
        (false, false, false, false, false, false);
    let mut restored = false;
    for _ in 0..200 {
        let req = engine
            .get_pending_choice(session)
            .expect("session")
            .expect("decision");
        let PlayerAction::Respond {
            response: default, ..
        } = scripted(&engine, session).expect("answer").1;
        let response = match &req.payload {
            ChoicePayload::PriorityAction { actions, .. } if req.chooser == P1 => {
                let choice = actions.iter().find(|a| match a {
                    ChoiceResponse::PlayLand { .. } => !played,
                    ChoiceResponse::InitiateCast { .. } => !cast,
                    ChoiceResponse::Activate { ability_id, .. } => {
                        !activated && ability_id == "recover"
                    }
                    _ => false,
                });
                if let Some(a) = choice {
                    played |= matches!(a, ChoiceResponse::PlayLand { .. });
                    cast |= matches!(a, ChoiceResponse::InitiateCast { .. });
                    activated |= matches!(a, ChoiceResponse::Activate { .. });
                }
                choice.cloned().unwrap_or(default)
            }
            ChoicePayload::PayManaAndCosts {
                mana_abilities,
                auto_pay,
                ..
            } => ChoiceResponse::PayCosts {
                auto_pay: *auto_pay,
                methods: vec![],
                mana_abilities: if *auto_pay {
                    vec![]
                } else {
                    mana_abilities.clone()
                },
            },
            ChoicePayload::DeclareAttackers { attackers, .. }
                if req.chooser == P1 && !attackers.is_empty() =>
            {
                attacked = true;
                ChoiceResponse::SubmitAttackers {
                    attacks: vec![(attackers[0].0, ChoiceTarget::Player(P2))],
                }
            }
            _ => default,
        };
        let land_play = matches!(response, ChoiceResponse::PlayLand { .. });
        let result = engine
            .submit_action(
                session,
                req.chooser,
                PlayerAction::Respond {
                    request_id: req.request_id,
                    response,
                },
            )
            .unwrap_or_else(|e| panic!("{req:?}: {e:?}"));
        if land_play {
            assert_eq!(
                engine
                    .get_player_view(session, crate::view::Viewer::Player(P2))
                    .expect("opponent")
                    .players[0]
                    .lands_played_this_turn,
                Some(1)
            );
        }
        for e in result.events {
            match e.instance.event() {
                GameEvent::LifeChange { player, delta: 1 } if *player == P1 => resolved = true,
                GameEvent::LifeChange { player, delta: 2 } if *player == P1 => triggered = true,
                GameEvent::Damage {
                    combat: true,
                    amount: 2,
                    ..
                } => damage = true,
                _ => (),
            }
        }
        if restore && activated && !restored {
            let bytes = engine.serialize_state(session).expect("encode");
            session = engine
                .deserialize_state(&bytes)
                .expect("restore with ability on stack");
            assert_eq!(
                engine.get_pending_choice(session).expect("choice"),
                result.pending
            );
            restored = true;
        }
        if let Some(end) = result.game_over {
            assert!(
                played && cast && activated && resolved && attacked && damage,
                "{played} {cast} {activated} {resolved} {attacked} {damage}"
            );
            assert!(triggered);
            assert_eq!(end.winners, vec![P1]);
            assert_eq!(end.reason, GameOverReason::StateBasedAction);
            return engine.serialize_state(session).expect("final");
        }
    }
    panic!("script did not finish")
}

/// REQ-API-001, REQ-API-002. Payment, stack, attack, and end state survive replay.
/// CR 305.1, 601.2, 602.2, 508.1, 510.2.
#[test]
fn req_api_001_002_land_cast_activate_combat() {
    let final_state = battle(false);
    assert_eq!(final_state, battle(true));
    assert_eq!(final_state, battle(false));
}

/// REQ-CORE-004, REQ-NET-002. Only the player looking sees the other hand and
/// library order. A shuffle clears positions. Session restoration replays knowledge.
/// CR 701.20a, 701.20e, 701.24a.
#[test]
fn req_core_004_net_002_look_reveal_and_shuffle() {
    use crate::view::{HandEntryView, Viewer};
    for public in [false, true] {
        let mut engine = RulesEngine::new();
        let mut spell = defs().remove(0);
        spell.card_def_id = "test.observation".into();
        let face = &mut spell.faces[0];
        face.card_types = vec!["Instant".into()];
        face.power = None;
        face.toughness = None;
        face.mana_cost = Some(ManaCostDSL::parse("{0}").expect("mana"));
        let hand = if public {
            serde_json::json!({"op":"REVEAL","objects":{"zones":["HAND"]}})
        } else {
            serde_json::json!({"op":"LOOK_AT","objects":{"zones":["HAND"]},"player":{"ref":"CONTROLLER"}})
        };
        let mut instructions = vec![
            hand,
            serde_json::json!({"op":"LOOK_AT","objects":{"zones":["LIBRARY"]},"player":{"ref":"CONTROLLER"}}),
        ];
        if public {
            instructions.push(serde_json::json!({"op":"SHUFFLE","player":{"ref":"CONTROLLER"}}));
        }
        face.abilities.push(
            serde_json::from_value(
                serde_json::json!({"kind":"SPELL","abilityId":"observe","effect":instructions}),
            )
            .expect("script"),
        );
        let spell = spell.seal().expect("seal");
        let mut cfg = config(TimeoutPolicy::AutoPass);
        cfg.starting_player = Some(P1);
        cfg.decks[0] = deck_of(&spell.card_def_id, 5);
        assert!(
            engine
                .register_card_definitions(vec![spell, defs().remove(1)])
                .rejected
                .is_empty()
        );
        let mut session = engine.create_match(cfg, 1).expect("session");
        let mut cast = false;
        for _ in 0..20 {
            let req = engine
                .get_pending_choice(session)
                .expect("session")
                .expect("decision");
            let PlayerAction::Respond { mut response, .. } =
                scripted(&engine, session).expect("answer").1;
            if let ChoicePayload::PriorityAction { actions, .. } = &req.payload
                && req.chooser == P1
                && !cast
                && let Some(a) = actions
                    .iter()
                    .find(|a| matches!(a, ChoiceResponse::InitiateCast { .. }))
            {
                assert!(req.hidden);
                assert_eq!(req.reveal_to, vec![P1]);
                response = a.clone();
                cast = true;
            }
            engine
                .submit_action(
                    session,
                    req.chooser,
                    PlayerAction::Respond {
                        request_id: req.request_id,
                        response,
                    },
                )
                .expect("action");
            if cast
                && engine
                    .get_player_view(session, Viewer::Player(P1))
                    .expect("view")
                    .zones
                    .stack
                    .is_empty()
            {
                break;
            }
        }
        assert!(cast);
        for _ in 0..2 {
            let owner = engine
                .get_player_view(session, Viewer::Player(P1))
                .expect("owner");
            let opponent = engine
                .get_player_view(session, Viewer::Player(P2))
                .expect("opponent");
            assert!(owner.zones.hands["PLAYER_2"].iter().all(
                |h| matches!(h,HandEntryView::Hidden(v) if !v.hidden && v.known_because.is_some())
            ));
            assert!(
                opponent.zones.hands["PLAYER_1"]
                    .iter()
                    .all(|h| matches!(h,HandEntryView::Hidden(v) if v.hidden!=public))
            );
            let library = &owner.zones.libraries["PLAYER_1"];
            assert!(!library.known_contents.is_empty());
            assert_eq!(
                library
                    .known_positions
                    .as_ref()
                    .is_none_or(|p| p.is_empty()),
                public
            );
            assert!(
                opponent.zones.libraries["PLAYER_1"]
                    .known_positions
                    .is_none()
            );
            session = engine
                .deserialize_state(&engine.serialize_state(session).expect("encode"))
                .expect("restore");
        }
    }
}

/// REQ-API-002. The target chosen by the caster survives priority passes and
/// the resolving instant deals noncombat damage to the selected player.
/// CR 601.2c, 608.2b.
#[test]
fn req_api_002_choose_target_and_resolve() {
    let mut engine = RulesEngine::new();
    let mut spell = CardDefinitionDSL::from_json(include_bytes!(
        "../../../../tests/fixtures/cards/spells/burn_3_any_target.json"
    ))
    .expect("targeted instant");
    spell.faces[0].mana_cost = Some(ManaCostDSL::parse("{0}").expect("free"));
    let spell = spell.seal().expect("seal");
    let mut cfg = config(TimeoutPolicy::AutoPass);
    cfg.starting_player = Some(P1);
    cfg.decks[0] = deck_of(&spell.card_def_id, 5);
    cfg.format.starting_life = 3;
    assert!(
        engine
            .register_card_definitions(vec![spell, defs().remove(1)])
            .rejected
            .is_empty()
    );
    let session = engine.create_match(cfg, 1).expect("session");
    let mut cast = false;
    let mut targeted = false;
    for _ in 0..20 {
        let req = engine
            .get_pending_choice(session)
            .expect("session")
            .expect("decision");
        let PlayerAction::Respond { mut response, .. } =
            scripted(&engine, session).expect("answer").1;
        match &req.payload {
            ChoicePayload::PriorityAction { actions, .. } if req.chooser == P1 && !cast => {
                response = actions
                    .iter()
                    .find(|a| matches!(a, ChoiceResponse::InitiateCast { .. }))
                    .expect("offered instant")
                    .clone();
                cast = true;
            }
            ChoicePayload::ChooseTargets { .. } => {
                targeted = true;
                response = ChoiceResponse::SelectTargets {
                    targets: vec![vec![ChoiceTarget::Player(P2)]],
                };
            }
            _ => (),
        }
        let result = engine
            .submit_action(
                session,
                req.chooser,
                PlayerAction::Respond {
                    request_id: req.request_id,
                    response,
                },
            )
            .expect("action");
        if let Some(over) = result.game_over {
            assert!(cast && targeted);
            assert_eq!(over.winners, vec![P1]);
            assert!(result.events.iter().any(|e| matches!(
                e.instance.event(),
                GameEvent::Damage {
                    combat: false,
                    amount: 3,
                    ..
                }
            )));
            return;
        }
    }
    panic!("damage not resolved")
}

/// REQ-API-002. Opening actions, special actions and a later cast use the
/// same physical cards. Plot grants no cast in the turn it was taken.
/// CR 702.170a, 702.170b.
#[test]
fn req_api_002_pregame_plot_then_cast() {
    let mut engine = RulesEngine::new();
    let mut unit = defs().remove(0);
    unit.card_def_id = "test.plotted_unit".into();
    for (keyword, params) in [
        ("BEGIN_ON_BATTLEFIELD", serde_json::json!({})),
        ("PLOT", serde_json::json!({"cost":"{0}"})),
    ] {
        unit.faces[0].abilities.push(
            serde_json::from_value(serde_json::json!({
                "abilityId":keyword,"kind":"KEYWORD","keyword":keyword,"params":params
            }))
            .expect("keyword"),
        );
    }
    let unit = unit.seal().expect("seal");
    let mut cfg = config(TimeoutPolicy::AutoPass);
    cfg.starting_player = Some(P1);
    cfg.decks[0] = deck_of(&unit.card_def_id, 5);
    assert!(
        engine
            .register_card_definitions(vec![unit, defs().remove(1)])
            .rejected
            .is_empty()
    );
    let session = engine.create_match(cfg, 41).expect("session");
    let mut started = false;
    let mut plotted = false;
    let mut cast = false;
    for _ in 0..150 {
        let req = engine
            .get_pending_choice(session)
            .expect("session")
            .expect("decision");
        let PlayerAction::Respond { mut response, .. } =
            scripted(&engine, session).expect("answer").1;
        match &req.payload {
            ChoicePayload::PregameAction { eligible } if req.chooser == P1 => {
                response = ChoiceResponse::SubmitPregame {
                    objects: vec![eligible[0]],
                };
                started = true;
            }
            // CR 702.170d: the cast from exile names the alternative cost that plot gives.
            ChoicePayload::ChooseCostsAndX { .. } => {
                if let ChoiceResponse::ConfigureCosts { alternative, .. } = &mut response {
                    *alternative = Some(0);
                }
            }
            ChoicePayload::PriorityAction { actions, .. } if req.chooser == P1 => {
                assert!(started);
                let play = actions.iter().find(
                    |a| matches!(a,ChoiceResponse::InitiateCast{cast_mode,..} if cast_mode=="PLOT"),
                );
                if !plotted
                    && let Some(action) = actions.iter().find(
                        |a| matches!(a,ChoiceResponse::SpecialAction{kind,..} if kind=="PLOT"),
                    )
                {
                    response = action.clone();
                    plotted = true;
                } else if let Some(action) = play
                    && !cast
                {
                    assert!(plotted);
                    assert!(
                        engine
                            .get_player_view(session, crate::view::Viewer::Player(P1))
                            .expect("turn")
                            .turn_info
                            .turn_number
                            > 1
                    );
                    response = action.clone();
                    cast = true;
                }
            }
            _ => (),
        }
        engine
            .submit_action(
                session,
                req.chooser,
                PlayerAction::Respond {
                    request_id: req.request_id,
                    response,
                },
            )
            .expect("action");
        if cast
            && engine
                .get_player_view(session, crate::view::Viewer::Player(P2))
                .expect("public view")
                .zones
                .battlefield
                .len()
                == 2
        {
            return;
        }
    }
    panic!("plotted permanent did not resolve");
}

/// REQ-NET-002, REQ-CORE-004: only an actual offer is highlighted, including after restore.
#[test]
fn req_net_002_activation_offer_tracks_priority_and_tapping() {
    use crate::view::{ObjectEntryView, Viewer};
    let mut engine = RulesEngine::new();
    let land = CardDefinitionDSL::from_json(include_bytes!(
        "../../../../tests/fixtures/cards/lands/mana_land_green.json"
    ))
    .unwrap();
    let deck = deck_of(&land.card_def_id, 5);
    let mut cfg = config(TimeoutPolicy::AutoPass);
    cfg.starting_player = Some(P1);
    cfg.decks = vec![deck.clone(), deck];
    assert!(
        engine
            .register_card_definitions(vec![land])
            .rejected
            .is_empty()
    );
    let mut id = engine.create_match(cfg, 37).unwrap();
    let mut played = false;
    let mut tapped = false;
    for _ in 0..40 {
        let req = engine.get_pending_choice(id).unwrap().unwrap();
        let PlayerAction::Respond {
            response: mut choice,
            ..
        } = scripted(&engine, id).unwrap().1;
        if let ChoicePayload::PriorityAction { actions, .. } = &req.payload {
            if !played && req.chooser == P1 {
                if let Some(a) = actions
                    .iter()
                    .find(|a| matches!(a, ChoiceResponse::PlayLand { .. }))
                {
                    choice = a.clone();
                    played = true;
                }
            } else if played {
                let offer = actions.iter().find(|a| matches!(a, ChoiceResponse::Activate { ability_id, .. } if ability_id == "a0"));
                let expected = !tapped && req.chooser == P1;
                assert_eq!(offer.is_some(), expected);
                let save = engine.serialize_state(id).unwrap();
                id = engine.deserialize_state(&save).unwrap();
                let flag = |entries: &[ObjectEntryView]| {
                    entries[0]
                        .evaluated_characteristics
                        .as_ref()
                        .unwrap()
                        .abilities[0]
                        .is_activatable_now
                };
                for (viewer, visible) in [
                    (Viewer::Player(P1), Some(expected)),
                    (Viewer::Player(P2), None),
                    (Viewer::Spectator, None),
                ] {
                    assert_eq!(
                        flag(
                            &engine
                                .get_player_view(id, viewer)
                                .unwrap()
                                .zones
                                .battlefield
                        ),
                        visible
                    );
                }
                assert_eq!(
                    flag(&engine.get_omniscient_state(id).unwrap().zones.battlefield),
                    Some(expected)
                );
                if tapped {
                    return;
                }
                if let Some(action) = offer {
                    choice = action.clone();
                    tapped = true;
                }
            }
        }
        engine
            .submit_action(
                id,
                req.chooser,
                PlayerAction::Respond {
                    request_id: req.request_id,
                    response: choice,
                },
            )
            .unwrap();
    }
    panic!("expected an offered activation followed by a tapped source");
}
