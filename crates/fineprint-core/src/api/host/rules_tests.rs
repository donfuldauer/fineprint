// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-DSL-013, REQ-API-002. Exercise the live host, including player scope and expiry.
use super::super::test_support::{P1, P2};
use super::host_tests::{with_choices, world};
use super::*;
use crate::casting::PayState;
use crate::events::{DamageTarget, HistoryQuery, HistoryScope, HistoryStat};
use crate::mana::{ManaType, ManaUnit};
use fineprint_dsl::expr::ValueExpressionAST;
use serde_json::{Value, json};

fn rules(w: &mut World, id: ObjectId, mut effects: Vec<Value>) {
    let card = w.zones.object(id).unwrap().card;
    let f = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
    for e in &mut effects {
        e["type"] = json!("RULE");
        e["players"] = json!({"ref":"CONTROLLER"});
    }
    f.abilities.push(
        serde_json::from_value(json!({"abilityId":"live","kind":"STATIC","effects":effects}))
            .unwrap(),
    );
}

/// REQ-DSL-013, CR 101.2.
#[test]
fn req_dsl_013_step_mana_and_draw_limits_expire() {
    let (mut w, source) = world(4, 0);
    rules(
        &mut w,
        source,
        vec![
            json!({"kind":"SKIP","step":"DRAW"}),
            json!({"kind":"MANA_RULE","action":"KEEP_MANA"}),
            json!({"kind":"DRAW_RULE","maxPerTurn":2}),
            json!({"kind":"DRAW_RULE","maxPerTurn":1}),
        ],
    );
    with_choices(w, move |w, c| {
        assert!(w.skip_draw_step(P1).unwrap());
        assert!(!w.skip_draw_step(P2).unwrap());
        for p in [P1, P2] {
            w.mana_pool_mut(p).add(ManaUnit::new(ManaType::Red, source));
            for _ in 0..2 {
                w.draw_card(p, c).unwrap();
            }
        }
        w.empty_mana_pools().unwrap();
        assert_eq!(w.mana_pool(P1).len(), 1);
        assert_eq!(w.mana_pool(P2).len(), 0);
        assert_eq!(TurnHost::hand(w, P1).len(), 1);
        assert_eq!(TurnHost::hand(w, P2).len(), 2);
        w.game.set_turn_number(2);
        w.draw_card(P1, c).unwrap();
        assert_eq!(TurnHost::hand(w, P1).len(), 2);
        w.move_card(source, ZoneKind::Exile, None, ZoneChangeCause::Exile)
            .unwrap();
        assert!(!w.skip_draw_step(P1).unwrap());
        w.empty_mana_pools().unwrap();
        assert_eq!(w.mana_pool(P1).len(), 0);
        w.draw_card(P1, c).unwrap();
        assert_eq!(TurnHost::hand(w, P1).len(), 3);
    });
}

/// REQ-EVENT-001, CR 119.8, 120.3a, 120.4b, 120.4c, 120.4d, 101.2.
#[test]
fn req_event_001_damage_occurs_even_when_life_is_locked() {
    let (mut w, source) = world(2, 0);
    rules(
        &mut w,
        source,
        vec![
            json!({"kind":"LIFE_RULE","action":"CANT_GAIN_LIFE"}),
            json!({"kind":"LIFE_RULE","action":"CANT_LOSE_LIFE"}),
        ],
    );
    assert!(w.pay_life(P1, 1).is_err());
    w.pay_life(P1, 0).unwrap();
    for p in [P1, P2] {
        w.execute_one(GameEvent::LifeChange {
            player: p,
            delta: 1,
        })
        .unwrap();
        w.execute_one(GameEvent::Damage {
            source: None,
            source_controller: None,
            target: DamageTarget::Player(p),
            amount: 3,
            combat: false,
        })
        .unwrap();
        assert_eq!(
            w.events.history().query(&HistoryQuery {
                stat: HistoryStat::DamageDealtToPlayer,
                scope: HistoryScope::Game,
                player: Some(p)
            }),
            3
        );
    }
    assert_eq!(w.game.player(P1).unwrap().life(), 20);
    assert_eq!(w.game.player(P2).unwrap().life(), 18);
}

/// REQ-DSL-013, CR 101.2.
#[test]
fn req_dsl_013_loss_immunity_until_source_leaves() {
    let (mut w, source) = world(1, 0);
    rules(
        &mut w,
        source,
        vec![json!({"kind":"WIN_LOSE_RULE","action":"CANT_LOSE"})],
    );
    w.execute_one(GameEvent::LifeChange {
        player: P1,
        delta: -20,
    })
    .unwrap();
    with_choices(w, move |w, c| {
        assert!(w.sba_pass(c).unwrap().lost_players.is_empty());
        assert!(w.game_over.is_none());
        w.move_card(source, ZoneKind::Exile, None, ZoneChangeCause::Exile)
            .unwrap();
        assert_eq!(w.sba_pass(c).unwrap().lost_players, vec![P1]);
        assert!(w.game_over.is_some());
    });
}

/// REQ-DSL-013, CR 702.184a, 702.184c.
#[test]
fn req_dsl_013_graveyard_payment_and_station() {
    use crate::interp::InterpEnv;
    let (mut w, source) = world(2, 1);
    w.game
        .stamp_object(source, crate::layers::StampReason::EntersZone)
        .unwrap();
    let card = w.zones.object(source).unwrap().card;
    let f = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
    f.card_types = vec!["Creature".into()];
    f.power = Some(ValueExpressionAST::Literal(2));
    f.toughness = Some(ValueExpressionAST::Literal(5));
    rules(
        &mut w,
        source,
        vec![
            json!({"kind":"STATION_SUBSTITUTE","characteristic":"TOUGHNESS"}),
            json!({"kind":"PAYMENT_METHOD","method":"delve"}),
            json!({"kind":"ZONE_RULE","zone":"GRAVEYARD","action":"LOSE_ABILITIES"}),
        ],
    );
    let spell = TurnHost::hand(&w, P1)[0];
    let grave = w
        .move_card(
            w.library(P1)[0],
            ZoneKind::Graveyard,
            None,
            ZoneChangeCause::Other,
        )
        .unwrap();
    rules(
        &mut w,
        grave,
        vec![json!({"kind":"ALT_COST_GRANT","keyword":"FLASHBACK"})],
    );
    assert!(w.cost_rules(grave, 0).is_empty());
    assert!(w.active_faces(grave).is_empty());
    assert!(
        w.object(grave)
            .unwrap()
            .characteristics
            .abilities
            .is_empty()
    );
    assert_eq!(w.station_count(P1, source).unwrap(), 5);
    assert_eq!(w.station_count(P2, source).unwrap(), 2);
    assert!(w.granted_methods(P2, spell).is_empty());
    assert_eq!(
        w.granted_methods(P1, spell),
        vec![crate::keywords::PaymentMethod::Delve]
    );
    w.move_card(source, ZoneKind::Exile, None, ZoneChangeCause::Exile)
        .unwrap();
    assert_eq!(w.station_count(P1, source).unwrap(), 2);
    assert!(w.granted_methods(P1, spell).is_empty());
    assert_eq!(w.cost_rules(grave, 0).len(), 1);
    assert_eq!(w.active_faces(grave).len(), 1);
    assert_eq!(w.object(grave).unwrap().characteristics.abilities.len(), 1);
}

/// REQ-EVENT-001, CR 616.1e, 616.1f.
#[test]
fn req_event_001_order_then_accept_or_decline_counter_multipliers() {
    use crate::choice::{ChoiceSession, Status};
    use crate::effects::EffectHost;
    use crate::events::CounterTarget;
    for (answer, expected) in [(ChoiceResponse::No, 2), (ChoiceResponse::Yes, 6)] {
        let (mut w, source) = world(2, 0);
        let card = w.zones.object(source).unwrap().card;
        let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
        for (id, n, optional) in [("double", 2, false), ("triple", 3, true)] {
            face.abilities.push(
                serde_json::from_value(json!({
                    "abilityId":id,"kind":"REPLACEMENT","optional":optional,
                    "match":{"event":"COUNTERS_PUT","affected":{"ref":"SELF"}},
                    "replaceWith":[{"op":"MODIFY_EVENT","set":{"multiply":n}}]
                }))
                .unwrap(),
            );
        }
        let mut session = ChoiceSession::start(w, move |w, c| {
            w.emit(
                c,
                EventBatch::from_events(vec![GameEvent::AddCounters {
                    target: CounterTarget::Object(source),
                    kind: "charge".into(),
                    amount: 1,
                }]),
            )?;
            Ok::<(), Interrupt>(())
        })
        .unwrap();
        for response in [ChoiceResponse::SelectReplacement { index: 1 }, answer] {
            let request = session.pending().unwrap();
            assert_eq!(request.chooser, P1);
            session.submit(request.request_id, response).unwrap();
        }
        let Status::Done { state, .. } = session.status() else {
            panic!("unexpected extra choice")
        };
        assert_eq!(state.events.markers().counter(source, "charge"), expected);
    }
}

/// REQ-EVENT-001, CR 118.11, 701.21a.
#[test]
fn req_event_001_optional_replacement_during_payment() {
    use crate::casting::CostAction;
    use crate::choice::{ChoiceSession, Status};
    for (answer, zone) in [
        (ChoiceResponse::No, ZoneId::Graveyard(P1)),
        (ChoiceResponse::Yes, ZoneId::Exile),
    ] {
        let (mut w, source) = world(1, 0);
        let card = w.zones.object(source).unwrap().card;
        let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
        face.abilities.push(serde_json::from_value(json!({
            "abilityId":"redirect","kind":"REPLACEMENT","optional":true,
            "match":{"event":"ZONE_CHANGE","affected":{"ref":"SELF"},"filters":{"to":"GRAVEYARD"}},
            "replaceWith":[{"op":"MODIFY_EVENT","set":{"to":"EXILE"}}]
        })).unwrap());
        let mut session = ChoiceSession::start(w, move |w, c| {
            w.apply_with_replacements(P1, source, &CostAction::Sacrifice, &[source], Some(c))?
                .unwrap();
            Ok::<(), Interrupt>(())
        })
        .unwrap();
        let request = session.pending().unwrap();
        assert_eq!(request.chooser, P1);
        session.submit(request.request_id, answer).unwrap();
        let Status::Done { state, .. } = session.status() else {
            panic!("unexpected extra choice")
        };
        let new = state.zones.object_of_card(card).unwrap();
        assert_eq!(state.zones.object(new).unwrap().zone, zone);
    }
}

/// REQ-EVENT-001, CR 116.2a, 614.1c.
#[test]
fn req_event_001_land_play_applies_entry_replacement_once() {
    let (mut w, source) = world(1, 1);
    let land = TurnHost::hand(&w, P1)[0];
    let card = w.zones.object(land).unwrap().card;
    Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].card_types = vec!["Land".into()];
    let origin = w.zones.object(source).unwrap().card;
    let face = &mut Arc::make_mut(&mut w.defs).get_mut(&origin).unwrap().faces[0];
    face.abilities.push(
        serde_json::from_value(json!({
            "abilityId":"land","kind":"REPLACEMENT",
            "match":{"event":"ENTERS","affected":{"pred":"IS_LAND"}},
            "replaceWith":[{"op":"MODIFY_EVENT","set":{"counterKind":"charge","amount":2}}]
        }))
        .unwrap(),
    );
    with_choices(w, move |w, c| {
        w.perform(
            P1,
            &ChoiceResponse::PlayLand {
                object: land,
                face_index: 0,
            },
            c,
        )
        .unwrap();
        let id = w.zones.object_of_card(card).unwrap();
        assert_eq!(w.events.markers().counter(id, "charge"), 2);
    });
}

/// REQ-API-002, REQ-TEST-001. A replacement is a live seat decision while
/// resolving a real spell, including after restoring the pending request.
/// REQ-API-002, CR 614.1c.
#[test]
fn req_api_002_replay_optional_entry_at_either_seat() {
    use crate::api::{
        IRulesEngine, PlayerAction, RulesEngine,
        test_support::{config, deck_of, defs, scripted},
    };
    use crate::choice::ChoicePayload;
    use crate::format::TimeoutPolicy;
    use fineprint_dsl::mana::ManaCostDSL;
    for (seat, other) in [(P1, P2), (P2, P1)] {
        let mut engine = RulesEngine::new();
        let mut card = defs().remove(0);
        card.card_def_id = "test.entry".into();
        card.faces[0].mana_cost = Some(ManaCostDSL::parse("{0}").unwrap());
        card.faces[0].abilities = serde_json::from_value(json!([{
            "kind":"REPLACEMENT","abilityId":"charge","optional":true,
            "match":{"event":"ENTERS","affected":{"ref":"SELF"}},
            "replaceWith":[{"op":"MODIFY_EVENT","set":{"counterKind":"charge","amount":2}}]
        }]))
        .unwrap();
        let mut cfg = config(TimeoutPolicy::AutoPass);
        cfg.decks = vec![deck_of(&card.card_def_id, 5); 2];
        cfg.starting_player = Some(seat);
        let report = engine.register_card_definitions(vec![card.seal().unwrap()]);
        assert!(report.rejected.is_empty(), "{report:?}");
        let id = engine.create_match(cfg, 121).unwrap();
        let (mut cast, mut replaced) = (false, false);
        for _ in 0..40 {
            let req = engine.get_pending_choice(id).unwrap().unwrap();
            let PlayerAction::Respond { mut response, .. } = scripted(&engine, id).unwrap().1;
            if let ChoicePayload::PriorityAction { actions, .. } = &req.payload
                && req.chooser == seat
                && !cast
                && let Some(a) = actions
                    .iter()
                    .find(|a| matches!(a, ChoiceResponse::InitiateCast { .. }))
            {
                response = a.clone();
                cast = true;
            }
            let answer = |response| PlayerAction::Respond {
                request_id: req.request_id,
                response,
            };
            if matches!(&req.payload,ChoicePayload::ChooseOptionalTrigger{description} if description=="charge")
            {
                assert_eq!(req.chooser, seat);
                let bytes = engine.serialize_state(id).unwrap();
                let copy = engine.deserialize_state(&bytes).unwrap();
                assert_eq!(engine.get_pending_choice(copy).unwrap(), Some(req.clone()));
                assert!(
                    engine
                        .submit_action(id, other, answer(ChoiceResponse::Yes))
                        .is_err()
                );
                assert_eq!(engine.serialize_state(id).unwrap(), bytes);
                let result = engine
                    .submit_action(id, seat, answer(ChoiceResponse::Yes))
                    .unwrap();
                assert_eq!(
                    result,
                    engine
                        .submit_action(copy, seat, answer(ChoiceResponse::Yes))
                        .unwrap()
                );
                assert_eq!(
                    engine.serialize_state(id).unwrap(),
                    engine.serialize_state(copy).unwrap()
                );
                assert!(result.events.iter().any(|e|matches!(e.instance.event(), GameEvent::AddCounters{kind,amount:2,..} if kind=="charge")));
                replaced = true;
                break;
            }
            engine
                .submit_action(id, req.chooser, answer(response))
                .unwrap();
        }
        assert!(cast && replaced);
    }
}

/// REQ-CORE-005. Expiration is part of a transaction even when both
/// permissions currently allow exactly the same play.
#[test]
fn req_core_005_grant_digest_includes_expiry() {
    use crate::effects::{ExpiryHook, PlayPermission};
    use crate::txn::Transactional;
    let (mut w, source) = world(1, 0);
    let object = w
        .move_card(
            w.library(P1)[0],
            ZoneKind::Exile,
            None,
            ZoneChangeCause::Exile,
        )
        .unwrap();
    let before = w.state_hash();
    w.play.hooks.grants.push((
        PlayPermission {
            object,
            who: P1,
            source: Some(source),
            granted_by: P1,
            also_as: None,
            exile_on_graveyard: false,
        },
        ExpiryHook::EndOfTurnCleanup,
    ));
    let temporary = w.state_hash();
    assert_ne!(before, temporary);
    w.play.hooks.grants[0].1 = ExpiryHook::Never;
    assert_ne!(w.state_hash(), temporary);
    assert_eq!(w.state_hash(), w.clone().state_hash());
    w.play.hooks.grants.clear();
    assert_eq!(w.state_hash(), before);
}

/// REQ-CORE-006, REQ-NFR-006. CR 610.3, 615.3. Scheduled and due returns of exiled cards
/// and the ends of shields are part of the digest; a state without any keeps its bytes.
#[test]
fn req_core_006_digest_includes_returns_and_shields() {
    use crate::effects::{ExileReturn, ExpiryHook};
    use crate::txn::Transactional;
    let (mut w, source) = world(1, 0);
    let ret = ExileReturn {
        object: source,
        owner: P1,
        return_to: ZoneKind::Battlefield,
        source: Some(source),
        face_down: false,
    };
    let effect = fineprint_base::ids::EffectId::new(9);
    let mut seen = std::collections::BTreeSet::from([w.state_hash()]);
    for hook in [
        ExpiryHook::EndOfTurnCleanup,
        ExpiryHook::SourceLeavesBattlefield(source),
    ] {
        w.play.hooks.returns = vec![(ret, hook.clone())];
        assert!(seen.insert(w.state_hash()), "return: {hook:?}");
        w.play.hooks.returns.clear();
        w.play.hooks.shields = vec![(effect, hook.clone())];
        assert!(seen.insert(w.state_hash()), "shield: {hook:?}");
        w.play.hooks.shields.clear();
    }
    w.play.hooks.due = vec![(0, ret)];
    assert!(seen.insert(w.state_hash()), "due");
    w.play.hooks.due.clear();
    assert!(!seen.insert(w.state_hash()));
}

/// REQ-CAST-001, REQ-TURN-002. CR 302.6, 305.6, 702.10c. Both intrinsic
/// and printed tap abilities use the current type, not the printed type.
#[test]
fn req_cast_001_animated_land_mana() {
    use crate::layers::{Affected, ContinuousEffect, EffectOrigin, LayerModification};
    let (mut w, id) = world(1, 0);
    let card = w.zones.object(id).unwrap().card;
    let f = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
    f.card_types = vec!["Land".into()];
    f.subtypes = vec!["Forest".into()];
    f.abilities = vec![serde_json::from_value(json!({
        "kind":"ACTIVATED","abilityId":"tap","isManaAbility":true,
        "cost":[{"cost":"TAP_SOURCE"}],
        "effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,"params":{"mana":"{U}"}}]
    })).unwrap()];
    w.permanents.set_tapped(id, false).unwrap();
    assert_eq!(w.mana_abilities(P1).len(), 2);
    let timestamp = w.game.stamp_resolved_effect().unwrap();
    let effect = w
        .game
        .register_effect(
            ContinuousEffect {
                source: Some(id),
                controller: P1,
                timestamp,
                origin: EffectOrigin::Resolved,
                layer: fineprint_dsl::ability::Layer::L4,
                is_cda: false,
                affected: Affected::Objects([id].into()),
                modification: LayerModification::AddTypes {
                    card_types: ["Creature".into()].into(),
                    supertypes: Default::default(),
                    subtypes: Default::default(),
                },
            },
            None,
        )
        .unwrap();
    assert!(w.mana_abilities(P1).is_empty());
    assert!(w.activate_mana_ability(P1, id, "intrinsic:Forest").is_err());
    let mut quick = w.clone();
    quick.grant_suspend_haste(id, P1).unwrap();
    assert_eq!(quick.mana_abilities(P1).len(), 2);
    w.game.remove_effect(effect);
    assert_eq!(w.mana_abilities(P1).len(), 2);
}

/// REQ-TURN-002. CR 116.2a, 305.2a, 614.6, 712.9.
#[test]
fn req_turn_002_land_play_requires_entry() {
    for op in [
        json!({"op":"SKIP"}),
        json!({"op":"MODIFY_EVENT","set":{"to":"EXILE"}}),
    ] {
        let (mut w, source) = world(1, 1);
        let land = TurnHost::hand(&w, P1)[0];
        let card = w.zones.object(land).unwrap().card;
        let def = Arc::make_mut(&mut w.defs).get_mut(&card).unwrap();
        def.layout = fineprint_dsl::card::LayoutBehavior::DfcModal;
        let mut back = def.faces[0].clone();
        back.face_kind = fineprint_dsl::card::FaceKind::Back;
        back.name = "test.back_land".into();
        back.card_types = vec!["Land".into()];
        def.faces.push(back);
        let fineprint_dsl::ability::AbilityAST::Replacement(replacement)=serde_json::from_value(json!({
            "kind":"REPLACEMENT","abilityId":"replace",
            "match":{"event":"ZONE_CHANGE","affected":{"zones":["HAND"]},"filters":{"to":"BATTLEFIELD"}},
            "replaceWith":[op]
        })).unwrap() else {unreachable!()};
        w.play.injected_replacements.push((source, P1, replacement));
        with_choices(w, move |w, c| {
            w.perform(
                P1,
                &ChoiceResponse::PlayLand {
                    object: land,
                    face_index: 1,
                },
                c,
            )
            .unwrap();
            assert_eq!(w.play.play_back, None);
            assert_eq!(w.play.lands.get(&P1).copied().unwrap_or_default(), 0);
            let id = w.zones.object_of_card(card).unwrap();
            assert_eq!(
                w.zones.object(id).unwrap().zone,
                if op["op"] == "SKIP" {
                    ZoneId::Hand(P1)
                } else {
                    ZoneId::Exile
                }
            );
        });
    }
}

/// REQ-DSL-013, REQ-CAST-002. CR 702.184c, 608.2h. The substituted
/// characteristic uses the tapped object's last battlefield snapshot.
#[test]
fn req_dsl_013_station_selector_uses_snapshot() {
    let (mut w, source) = world(1, 1);
    let hand = TurnHost::hand(&w, P1)[0];
    let card = w.zones.object(hand).unwrap().card;
    let f = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
    f.card_types = vec!["Creature".into()];
    f.power = Some(ValueExpressionAST::Literal(1));
    f.toughness = Some(ValueExpressionAST::Literal(5));
    let tapped = w
        .move_card(
            hand,
            ZoneKind::Battlefield,
            Some(P1),
            ZoneChangeCause::Other,
        )
        .unwrap();
    rules(
        &mut w,
        source,
        vec![
            json!({"kind":"STATION_SUBSTITUTE","characteristic":"TOUGHNESS","creatures":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}}),
        ],
    );
    assert_eq!(w.station_count(P1, tapped).unwrap(), 5);
    w.move_card(tapped, ZoneKind::Exile, None, ZoneChangeCause::Exile)
        .unwrap();
    assert_eq!(w.station_count(P1, tapped).unwrap(), 5);
    w.move_card(source, ZoneKind::Exile, None, ZoneChangeCause::Exile)
        .unwrap();
    assert_eq!(w.station_count(P1, tapped).unwrap(), 1);
}
