// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Live state actions using synthetic definitions only.
use super::super::test_support::{P1, P2, defs};
use super::host_tests::{with_choices, world};
use super::*;
use crate::choice::{ChoiceSession, Status};
use crate::designations::DesignationHost;
use crate::effects::EffectHost;
use crate::interp::{InterpEnv, PlayerStat};
use crate::zones::OutsidePool;
use fineprint_dsl::card::LayoutBehavior;
use fineprint_dsl::effect::Instruction;
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::json;

fn dungeon() -> CardDefinitionDSL {
    let mut d = defs().remove(0);
    d.card_def_id = "test.vault".into();
    d.layout = LayoutBehavior::Dungeon;
    let face = &mut d.faces[0];
    face.card_types = vec!["Dungeon".into()];
    face.abilities=serde_json::from_value(json!([
        {"kind":"KEYWORD","abilityId":"layout","keyword":"DUNGEON_LAYOUT","params":{"rooms":[
          {"id":"hall","exits":["vault"]},{"id":"vault","exits":[]}
        ]}},
        {"kind":"TRIGGERED","abilityId":"vault","trigger":{"mode":"EVENT","event":{"kind":"VENTURE"}},
        "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":2}}]}
    ])).expect("room data");
    d.seal().expect("sealed")
}

/// REQ-SUB-003, REQ-SBA-001. CR 309.6 and CR 701.49c both return the same
/// physical card to its owner, even while a prior room trigger is pending.
#[test]
fn req_sub_003_live_dungeon_returns_for_reentry() {
    for early in [true, false] {
        let (mut w, id) = world(3, 0);
        let d = dungeon();
        let card = w.game.issue_card_id().unwrap();
        Arc::make_mut(&mut w.catalog).insert(d.card_def_id.clone(), d.clone());
        Arc::make_mut(&mut w.defs).insert(card, d);
        w.zones
            .add_outside_card(P2, OutsidePool::Dungeon, card)
            .unwrap();
        with_choices(w, |w, c| {
            let ctx = environment::context(P2, id);
            assert!(w.dungeons_outside(P1, None).is_empty());
            w.instruction(c, &ctx, &Instruction::Venture).unwrap();
            let first = w.zones.object_of_card(card).unwrap();
            // CR 109.4, 309.2c, 309.4c. The room ability below still
            // resolves for P2 despite the card having no controller.
            let record = w.zones.object(first).unwrap();
            assert_eq!((record.zone, record.owner), (ZoneId::Command, P2));
            let base = Board::of(w).base(first).expect("dungeon characteristics");
            assert!(base.characteristics.card_types.contains("Dungeon"));
            assert_eq!(base.controller, None);
            assert_eq!(w.dungeon_progress(P2).unwrap().room, "hall");
            w.instruction(c, &ctx, &Instruction::Venture).unwrap();
            assert_eq!(w.dungeon_progress(P2).unwrap().room, "vault");
            assert_eq!(w.play.waiting.len(), 1);
            w.sba_pass(c).unwrap();
            assert_eq!(w.zones.object_of_card(card), Some(first));
            w.place_triggers(&[P1, P2], c).unwrap();
            w.sba_pass(c).unwrap();
            assert_eq!(w.zones.object_of_card(card), Some(first));
            if early {
                w.instruction(c, &ctx, &Instruction::Venture).unwrap();
            }
            w.resolve_top(c).unwrap();
            assert_eq!(w.game.player(P2).unwrap().life(), 22);
            w.sba_pass(c).unwrap();
            if !early {
                assert!(w.dungeon_progress(P2).is_none());
                assert_eq!(w.zones.outside_cards(P2, OutsidePool::Dungeon), vec![card]);
                w.instruction(c, &ctx, &Instruction::Venture).unwrap();
            }
            assert_ne!(w.zones.object_of_card(card).unwrap(), first);
            assert_eq!(w.dungeon_progress(P2).unwrap().room, "hall");
        });
    }
}

/// REQ-DSL-010. CR 701.54a and CR 702.179c feed the evaluated player state.
#[test]
fn req_dsl_010_live_designations() {
    let (w, id) = world(3, 0);
    with_choices(w, |w, c| {
        let ctx = environment::context(P1, id);
        w.instruction(c, &ctx, &Instruction::RingTempts).unwrap();
        assert_eq!(w.ring_bearer(P1), Some(id));
        assert!(w.has_ring_emblem(P1));
        assert_eq!(w.ring_tempt_count(P1), 1);
        w.set_speed(P1, Some(3));
        let speed =
            serde_json::from_value(json!({"op":"INCREASE_SPEED","player":{"ref":"CONTROLLER"}}))
                .unwrap();
        w.instruction(c, &ctx, &speed).unwrap();
        assert_eq!(w.player_stat(P1, &PlayerStat::Speed), Some(4));
        assert!(w.has_max_speed(P1));
        assert!(!w.has_max_speed(P2));
    });
}

/// REQ-OBJ-003. CR 701.40b, 701.58b, 708.8. Face up is a priority action
/// for the controller, which preserves the permanent's identity.
#[test]
fn req_obj_003_live_manifest_cloak_priority() {
    for cloak in [true, false] {
        let (mut w, id) = world(1, 1);
        let old = w.zones.contents(ZoneId::Hand(P1))[0];
        let card = w.zones.object(old).unwrap().card;
        let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
        face.mana_cost = Some(ManaCostDSL::parse("{0}").unwrap());
        with_choices(w, |w, c| {
            let objects = serde_json::from_value(json!({"zones":["HAND"]})).unwrap();
            let i = if cloak {
                Instruction::Cloak {
                    player: None,
                    shuffled: false,
                    tapped: false,
                    objects,
                }
            } else {
                Instruction::Manifest {
                    shuffled: false,
                    tapped: false,
                    player: None,
                    objects,
                }
            };
            w.instruction(c, &environment::context(P1, id), &i).unwrap();
            let object = w.zones.object_of_card(card).unwrap();
            let view = w.object(object).unwrap();
            assert!(view.face_down);
            assert!(view.characteristics.names.is_empty());
            assert_eq!(view.characteristics.abilities.len(), usize::from(cloak));
            let flip = ChoiceResponse::SpecialAction {
                object,
                kind: "TURN_FACE_UP".into(),
            };
            assert!(!w.priority_actions(P2).contains(&flip));
            assert!(w.priority_actions(P1).contains(&flip));
            w.take_action(P1, &flip, c).unwrap();
            assert!(!w.object(object).unwrap().face_down);
            assert!(!w.priority_actions(P1).contains(&flip));
            assert!(!w.object(object).unwrap().characteristics.names.is_empty());
        });
    }
}

/// REQ-OBJ-002. CR 701.27c, CR 701.28a, CR 702.26a.
#[test]
fn req_obj_002_live_transform_convert_and_phasing() {
    let (mut w, id) = world(1, 0);
    let card = w.zones.object(id).unwrap().card;
    let d = Arc::make_mut(&mut w.defs).get_mut(&card).unwrap();
    d.layout = LayoutBehavior::DfcNonmodal;
    let mut back = d.faces[0].clone();
    back.face_kind = fineprint_dsl::card::FaceKind::Back;
    back.name = "Synthetic reverse".into();
    d.faces.push(back);
    with_choices(w, |w, c| {
        let ctx = environment::context(P1, id);
        let objects: ObjectSelectorAST =
            serde_json::from_value(json!({"zones":["BATTLEFIELD"]})).unwrap();
        w.instruction(
            c,
            &ctx,
            &Instruction::Transform {
                objects: objects.clone(),
            },
        )
        .unwrap();
        assert_eq!(w.face(id).unwrap().name, "Synthetic reverse");
        w.instruction(
            c,
            &ctx,
            &Instruction::Convert {
                objects: objects.clone(),
            },
        )
        .unwrap();
        assert_ne!(w.face(id).unwrap().name, "Synthetic reverse");
        w.instruction(
            c,
            &ctx,
            &Instruction::PhaseOut {
                until_visit_roll: None,
                objects,
                until_source_leaves: false,
                until_source_untaps: false,
                tap_on_phase_in: false,
            },
        )
        .unwrap();
        assert!(w.permanents.get(id).unwrap().status().phased_out);
        w.apply_phasing(P2).unwrap();
        assert!(w.permanents.get(id).unwrap().status().phased_out);
        w.apply_phasing(P1).unwrap();
        assert!(!w.permanents.get(id).unwrap().status().phased_out);
    });
}

/// REQ-API-002, REQ-TEST-001, REQ-SUB-003. A pending venture by either
/// seat restores identically. A forged answer cannot spend the choice.
#[test]
fn req_api_002_live_state_restores_venture_for_each_player() {
    use crate::api::{
        IRulesEngine, PlayerAction, RulesEngine,
        test_support::{config, deck_of, scripted},
    };
    use crate::choice::{ChoicePayload, ChoiceValue};
    use crate::format::TimeoutPolicy;
    for seat in [P1, P2] {
        let mut engine = RulesEngine::new();
        let mut spell = defs().remove(0);
        spell.card_def_id = "test.journey".into();
        let face = &mut spell.faces[0];
        face.card_types = vec!["Instant".into()];
        face.power = None;
        face.toughness = None;
        face.mana_cost = Some(ManaCostDSL::parse("{0}").unwrap());
        face.abilities = serde_json::from_value(
            json!([{"kind":"SPELL","abilityId":"journey","effect":[{"op":"VENTURE"}]}]),
        )
        .unwrap();
        let mut cfg = config(TimeoutPolicy::AutoPass);
        cfg.decks = vec![deck_of(&spell.card_def_id, 5); 2];
        cfg.starting_player = Some(seat);
        let mut other = dungeon();
        other.card_def_id = "test.tower".into();
        let report = engine.register_card_definitions(vec![
            spell.seal().unwrap(),
            dungeon(),
            other.seal().unwrap(),
        ]);
        assert!(report.rejected.is_empty(), "{report:?}");
        let id = engine.create_match(cfg, 119).unwrap();
        let mut cast = false;
        let mut chosen = false;
        for _ in 0..30 {
            let q = engine.get_pending_choice(id).unwrap().unwrap();
            let PlayerAction::Respond { mut response, .. } = scripted(&engine, id).unwrap().1;
            if let ChoicePayload::PriorityAction { actions, .. } = &q.payload
                && !cast
                && q.chooser == seat
                && let Some(a) = actions
                    .iter()
                    .find(|a| matches!(a, ChoiceResponse::InitiateCast { .. }))
            {
                response = a.clone();
                cast = true;
            }
            if let ChoicePayload::ChooseOptionOrValue { option_type, .. } = &q.payload
                && option_type == "DUNGEON"
            {
                assert_eq!(q.chooser, seat);
                let bytes = engine.serialize_state(id).unwrap();
                let restored = engine.deserialize_state(&bytes).unwrap();
                assert_eq!(
                    engine.get_pending_choice(restored).unwrap(),
                    Some(q.clone())
                );
                let answer = |name: &str| PlayerAction::Respond {
                    request_id: q.request_id,
                    response: ChoiceResponse::SubmitChoiceValue {
                        value: ChoiceValue::Text(name.into()),
                    },
                };
                assert!(
                    engine
                        .submit_action(id, seat, answer("test.missing"))
                        .is_err()
                );
                assert_eq!(engine.serialize_state(id).unwrap(), bytes);
                let live = engine
                    .submit_action(id, seat, answer("test.vault"))
                    .unwrap();
                let replayed = engine
                    .submit_action(restored, seat, answer("test.vault"))
                    .unwrap();
                assert_eq!(live, replayed);
                assert_eq!(
                    engine.serialize_state(id).unwrap(),
                    engine.serialize_state(restored).unwrap()
                );
                chosen = true;
                break;
            }
            engine
                .submit_action(
                    id,
                    q.chooser,
                    PlayerAction::Respond {
                        request_id: q.request_id,
                        response,
                    },
                )
                .unwrap();
        }
        assert!(cast && chosen);
    }
}

/// REQ-DSL-010. CR 701.71a. A second empowerment reuses the token.
#[test]
fn req_dsl_010_empower_ally() {
    let (w, id) = world(4, 0);
    with_choices(w, |w, c| {
        let ctx = environment::context(P2, id);
        let action = Instruction::EmpowerAlly {
            n: fineprint_dsl::expr::ValueExpressionAST::Literal(2),
        };
        for count in [2, 4] {
            w.instruction(c, &ctx, &action).unwrap();
            assert_eq!(w.permanents.ids().len(), 2);
            let token = w.permanents.ids().into_iter().find(|&t| t != id).unwrap();
            let v = w.object(token).unwrap();
            assert!(v.is_token);
            assert_eq!(v.controller, Some(P2));
            assert_eq!(w.events.markers().counter(token, "loyalty"), count);
            assert_eq!(v.characteristics.abilities.len(), 2);
            assert!(v.characteristics.subtypes.contains("Beacon034"));
        }
    });
}

/// REQ-EVENT-002. The monarch draw and speed are counterable triggers.
#[test]
fn req_event_002_live_sourceless_designations() {
    let (w, _) = world(4, 0);
    with_choices(w, |w, c| {
        w.game.set_active_player(Some(P1)).unwrap();
        crate::designations::become_monarch(w, P1);
        w.phase_triggers(fineprint_dsl::ability::StepId::End);
        w.place_triggers(&[P1, P2], c).unwrap();
        assert_eq!(w.play.stack.len(), 1);
        assert_eq!(w.play.stack[0].source, None);
        w.resolve_top(c).unwrap();
        assert_eq!(w.zones.contents(ZoneId::Hand(P1)).len(), 1);
        crate::designations::increase_speed(w, P1, 1);
        for _ in 0..2 {
            w.execute_one(GameEvent::LifeChange {
                player: P2,
                delta: -1,
            })
            .unwrap();
        }
        w.place_triggers(&[P1, P2], c).unwrap();
        assert_eq!(w.play.stack.len(), 1);
        w.resolve_top(c).unwrap();
        assert_eq!(w.speed(P1), Some(2));
    });
}

/// REQ-CAST-002. CR 702.140a-c. The spell's controller chooses over or
/// under only while the creature still satisfies the generated selector.
#[test]
fn req_cast_002_mutate_choice_and_illegal_target() {
    use crate::casting::{CastKind, CastRequest, CastState, CostChoice, Proposal};
    use crate::choice::{ChoiceSession, ChoiceTarget, Status};
    let (mut w, host) = world(1, 1);
    let object = w.zones.contents(ZoneId::Hand(P1))[0];
    let card = w.zones.object(object).unwrap().card;
    let host_card = w.zones.object(host).unwrap().card;
    let defs = Arc::make_mut(&mut w.defs);
    defs.get_mut(&host_card).unwrap().faces[0].subtypes.clear();
    defs.get_mut(&card).unwrap().faces[0].abilities.push(serde_json::from_value(json!({
        "kind":"KEYWORD","abilityId":"merge","keyword":"MUTATE","params":{"cost":[{"cost":"PAY_MANA","mana":"{0}"}]}
    })).unwrap());
    let req = CastRequest {
        caster: P1,
        object,
        kind: CastKind::Spell {
            face_index: 0,
            cast_mode: "MUTATE".into(),
        },
    };
    assert!(w.can_announce(&req));
    let slots = w.target_slots(&req, &[], &CostChoice::default());
    assert_eq!(slots[0].candidates, [ChoiceTarget::Object(host)]);
    let id = w.put_on_stack(&req);
    w.finish_entry(
        &req,
        id,
        &Proposal {
            targets: vec![vec![ChoiceTarget::Object(host)]],
            ..Default::default()
        },
    )
    .unwrap();
    for top in [Some(true), Some(false), None] {
        let mut game = w.clone();
        if top.is_none() {
            game.permanents.set_phased_out(host, true).unwrap();
        }
        let mut session = ChoiceSession::start(game, |g: &mut World, c: &mut ChoiceContext<'_>| {
            g.resolve_top(c)
        })
        .unwrap();
        if let Some(over) = top {
            let q = session.pending().unwrap();
            assert_eq!(q.chooser, P1);
            session
                .submit(
                    q.request_id,
                    if over {
                        ChoiceResponse::Yes
                    } else {
                        ChoiceResponse::No
                    },
                )
                .unwrap();
        }
        let Status::Done { state, .. } = session.status() else {
            panic!("merge unfinished")
        };
        assert!(state.stack_is_empty());
        if let Some(over) = top {
            let parts = &state.permanents.get(host).unwrap().components;
            assert_eq!(parts.len(), 2);
            assert_eq!(parts[usize::from(!over)], card);
        } else {
            assert!(
                state
                    .permanents
                    .get(state.zones.object_of_card(card).unwrap())
                    .is_some()
            );
        }
    }
}

/// REQ-NFR-006, REQ-CORE-006, CR 716.3d: a permission to cast an exiled card changes the
/// legal plays, so it is part of the state hash.
#[test]
fn req_nfr_006_exile_cast_permission_changes_the_state_hash() {
    let (mut w, _) = world(3, 1);
    let card = w.zones.contents(ZoneId::Hand(P1))[0];
    let spell = w
        .move_card(card, ZoneKind::Exile, None, ZoneChangeCause::Exile)
        .unwrap();
    // A free spell, so that the cast is offered.
    let id = w.zones.object(spell).unwrap().card;
    let face = &mut Arc::make_mut(&mut w.defs).get_mut(&id).unwrap().faces[0];
    face.card_types = vec!["Creature".into()];
    face.mana_cost = Some(fineprint_dsl::mana::ManaCostDSL::parse("{0}").unwrap());
    w.game.set_active_player(Some(P1)).unwrap();
    w.begin_phase(Phase::PrecombatMain).unwrap();
    let plain = w.clone();
    // Exactly what after_spell_move records.
    w.play.exiled.insert(spell, (P1, 0, "ADVENTURE".into()));
    let a = w.clone().priority_actions(P1);
    let p = plain.clone().priority_actions(P1);
    assert_ne!(
        a, p,
        "precondition: the permission changes the legal actions"
    );
    assert_ne!(
        w.state_hash(),
        plain.state_hash(),
        "permission missing from the hash"
    );
}

/// REQ-NFR-006, REQ-CORE-006, CR 903.9c: while the second component's owner decides, the answer
/// already given for the first component is part of the live state and of its hash.
#[test]
fn req_nfr_006_pending_component_return_changes_the_state_hash() {
    let run = |first: ChoiceResponse| {
        let (mut w, id) = world(2, 1);
        let other = w.zones.contents(ZoneId::Hand(P1))[0];
        let a = w.zones.object(id).unwrap().card;
        let b = w.zones.object(other).unwrap().card;
        w.zones.fold_component(other).unwrap();
        w.permanents.get_mut(id).unwrap().components = vec![a, b];
        w.play.command.leaders.insert(a, P1);
        w.play.command.leaders.insert(b, P1);
        w.format = Arc::new(crate::format::leader());
        let tap: Tap = Arc::new(Mutex::new(None));
        let inner = Arc::clone(&tap);
        let session = ChoiceSession::replay(
            w,
            move |w: &mut World, c: &mut ChoiceContext<'_>| {
                let r = w.emit(
                    c,
                    EventBatch::from_events(vec![GameEvent::ZoneChange {
                        object: id,
                        request: MoveRequest::new(ZoneKind::Hand),
                        cause: ZoneChangeCause::Other,
                    }]),
                );
                // As `procedure` does for the match's live world.
                if r.is_err() {
                    write_tap(&inner, Some(w.clone()));
                }
                r?;
                Ok::<_, Interrupt>(())
            },
            std::slice::from_ref(&first),
        )
        .unwrap();
        assert!(
            matches!(session.status(), Status::Pending(_)),
            "second component"
        );
        let live = read_tap(&tap).unwrap();
        let held = live.permanents.get(id).unwrap().command_returns.len();
        (held, live.state_hash())
    };
    let (yes, no) = (run(ChoiceResponse::Yes), run(ChoiceResponse::No));
    assert_eq!((yes.0, no.0), (1, 0), "precondition: live states differ");
    assert_ne!(yes.1, no.1, "first answer missing from the hash");
}
