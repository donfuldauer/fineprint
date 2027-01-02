// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Live flow with synthetic effects (REQ-DSL-010, REQ-API-002, REQ-EVENT-002).
use super::super::test_support::{P1, P2};
use super::host_tests::{with_choices, world};
use super::*;
use crate::choice::{ChoiceSession, Status};
use crate::interp::{self, InterpEnv, PlayerStat};
use crate::layers::PlayerAffected;
use fineprint_dsl::effect::{DurationAST, Instruction, MemoryStore, RememberSource, TapAction};
use fineprint_dsl::expr::{PlayerSelectorAST, ReferenceAST, ValueExpressionAST};
use serde_json::json;

fn gain() -> Instruction {
    serde_json::from_value(
        json!({"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":2}}),
    )
    .expect("gain")
}

#[test]
fn req_api_002_nested_may_replays_once_per_iteration() {
    let (w, id) = world(3, 0);
    let repeat = Instruction::Repeat {
        with_x: None,
        times: ValueExpressionAST::Literal(2),
        body: vec![Instruction::May {
            bind: None,
            player: PlayerSelectorAST::Ref(ReferenceAST::Controller),
            body: vec![gain()],
        }],
    };
    assert!(instructions::supported(&repeat));
    let mut session = ChoiceSession::start(w, move |w, c| {
        w.instruction(c, &environment::context(P1, id), &repeat)
    })
    .expect("start");
    for answer in [ChoiceResponse::Yes, ChoiceResponse::No] {
        let request = session.pending().expect("option").request_id;
        session.submit(request, answer).expect("submit");
    }
    let Status::Done { state, .. } = session.status() else {
        panic!("unfinished")
    };
    assert_eq!(state.player_stat(P1, &PlayerStat::Life), Some(22));
    assert!(state.play.hooks.current.is_none());
}

#[test]
fn req_dsl_010_remembered_lists_follow_live_generations() {
    let (w, id) = world(3, 0);
    with_choices(w, |w, c| {
        let ctx = environment::context(P1, id);
        w.instruction(
            c,
            &ctx,
            &Instruction::Remember {
                key: "seen".into(),
                into: MemoryStore::Linked,
                source: RememberSource::Objects(
                    serde_json::from_value(json!({"zones":["BATTLEFIELD"]})).expect("selector"),
                ),
            },
        )
        .expect("remember");
        let untap = Instruction::TapOrUntap {
            objects: ObjectSelectorAST::Ref(ReferenceAST::Remembered { key: "seen".into() }),
            action: TapAction::Untap,
        };
        w.instruction(c, &ctx, &untap).expect("untap");
        assert!(!w.object(id).expect("live").tapped);
        w.move_card(id, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
            .expect("move");
        let mut local = ctx.clone();
        w.install_links(&mut local);
        // CR 400.7, 608.2h: the list names the object that has gone, not the card in the
        // graveyard, so an action finds nothing and only its information is read.
        assert_eq!(local.linked["seen"], [interp::Referent::Object(id)]);
        let seen = ObjectSelectorAST::Ref(ReferenceAST::Remembered { key: "seen".into() });
        let found = interp::select_objects(w, &local, &seen).expect("selects");
        assert!(found.items.is_empty());
    });
}

#[test]
fn req_event_002_delayed_and_reflexive_snapshots_outlive_source() {
    let (mut w, id) = world(3, 0);
    w.game.set_active_player(Some(P1)).expect("active");
    w.game.set_turn_number(1);
    w.begin_turn(P1).expect("turn");
    with_choices(w, |w, c| {
        let ctx = environment::context(P1, id);
        let delayed = Instruction::CreateDelayedTrigger {
            terms: None,
            targets: None,
            trigger: serde_json::from_value(
                json!({"mode":"PHASE_STEP","step":"UPKEEP","whose":{"ref":"CONTROLLER"}}),
            )
            .expect("trigger"),
            effect: vec![gain()],
            captures: None,
            one_shot: true,
            this_turn: None,
            duration: None,
        };
        w.instruction(c, &ctx, &delayed).expect("delayed");
        let reflexive = Instruction::ReflexiveTrigger {
            payment: None,
            modes: None,
            targets: None,
            if_action_taken: vec![gain()],
            effect: vec![gain()],
        };
        w.instruction(c, &ctx, &reflexive).expect("reflexive");
        w.move_card(id, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
            .expect("move");
        for life in [24, 26] {
            assert_eq!(w.play.waiting.len(), 1);
            assert!(w.play.waiting[0].0.snapshot.is_some());
            w.place_triggers(&[P1, P2], c).expect("stack");
            w.resolve_top(c).expect("resolve");
            assert_eq!(w.player_stat(P1, &PlayerStat::Life), Some(life));
            w.expire_effects(ExpiryPoint::BeginStep(Step::Upkeep))
                .expect("upkeep");
        }
        assert!(w.play.waiting.is_empty());
    });
}

#[test]
fn req_api_002_control_reverts_at_cleanup() {
    let (mut w, id) = world(3, 0);
    w.play.hooks.current = Some(environment::context(P1, id));
    w.change_controllers(&[(id, P2)], &DurationAST::UntilEndOfTurn, Some(id))
        .expect("control");
    assert_eq!(w.combat_object(id).and_then(|e| e.controller), Some(P2));
    assert_eq!(w.permanents.get(id).expect("live").controller(), P2);
    w.change_controllers(&[(id, P1)], &DurationAST::UntilEndOfCombat, Some(id))
        .expect("second control");
    assert_eq!(w.permanents.get(id).expect("live").controller(), P1);
    w.fire_hooks(crate::effects::TurnEvent::CombatPhaseEnds)
        .expect("combat ends");
    assert_eq!(w.combat_object(id).and_then(|e| e.controller), Some(P2));
    assert_eq!(w.permanents.get(id).expect("live").controller(), P2);
    w.end_of_turn_cleanup().expect("cleanup");
    assert_eq!(w.combat_object(id).and_then(|e| e.controller), Some(P1));
    assert_eq!(w.permanents.get(id).expect("live").controller(), P1);
}

#[test]
fn req_loop_001_nested_budget_leaves_out_the_rest_without_a_pause() {
    let (w, id) = world(3, 0);
    with_choices(w, |w, c| {
        c.loops = Some(crate::loops::LoopDetector::new(
            crate::loops::LoopConfig::new(2).expect("budget"),
        ));
        let repeat = Instruction::Repeat {
            with_x: None,
            times: ValueExpressionAST::Literal(2),
            body: vec![gain()],
        };
        // The REPEAT and one gain fit the budget of two (docs/DECISIONS.md #409).
        w.instruction(c, &environment::context(P1, id), &repeat)
            .expect("not refused");
        assert_eq!(w.player_stat(P1, &PlayerStat::Life), Some(22));
        assert!(w.play.hooks.current.is_none());
        assert!(!w.play.loop_paused && !c.loop_halted);
        assert!(w.game_over.is_none());
        let fault = w.work_fault().expect("reported");
        assert!(
            fault.contains("instruction=GAIN_LIFE count=3 limit=2"),
            "{fault}"
        );
    });
}

#[test]
fn req_layer_003_player_parts_observe_only_explicitly_unlocked_sets() {
    for lock in [true, false] {
        let (mut w, id) = world(3, 0);
        w.game.set_active_player(Some(P1)).expect("active");
        with_choices(w, |w, c| {
            let i:Instruction=serde_json::from_value(json!({
                "op":"CREATE_CONTINUOUS_EFFECT",
                "effects":[{"type":"PLAYER","affected":{"ref":"ACTIVE_PLAYER"},"modification":{"op":"TEST_PLAYER_OP"}}],
                "duration":{"kind":"UNTIL_END_OF_TURN"},"lockAffectedSet":lock
            })).expect("player effect");
            w.instruction(c, &environment::context(P1, id), &i)
                .expect("resolve");
            w.game.set_active_player(Some(P2)).expect("second");
            let props = crate::layers::compute_player_properties(
                &w.live_player_effects().expect("live"),
                w,
            );
            assert_eq!(props.applied(P1).len(), usize::from(lock));
            assert_eq!(props.applied(P2).len(), usize::from(!lock));
            w.end_of_turn_cleanup().expect("cleanup");
            assert!(w.live_player_effects().expect("live").is_empty());
        });
    }
}

#[test]
fn req_event_002_reflexive_counts_performed_optional_actions() {
    for (answer, count) in [(ChoiceResponse::No, 0), (ChoiceResponse::Yes, 2)] {
        let (w, id) = world(3, 0);
        let action = Instruction::ReflexiveTrigger {
            payment: None,
            modes: None,
            targets: None,
            if_action_taken: vec![Instruction::May {
                bind: None,
                player: PlayerSelectorAST::Ref(ReferenceAST::Controller),
                body: vec![Instruction::Repeat {
                    with_x: None,
                    times: ValueExpressionAST::Literal(2),
                    body: vec![gain()],
                }],
            }],
            effect: vec![gain()],
        };
        let mut session = ChoiceSession::start(w, move |w, c| {
            w.instruction(c, &environment::context(P1, id), &action)
        })
        .expect("start");
        session
            .submit(session.pending().expect("decision").request_id, answer)
            .expect("choose");
        let Status::Done { state, .. } = session.status() else {
            panic!("unfinished")
        };
        assert_eq!(state.play.waiting.len(), count);
    }
}

#[test]
fn req_dsl_010_repeat_while_is_never_silently_truncated() {
    let (w, id) = world(3, 0);
    with_choices(w, |w, c| {
        let i: Instruction = serde_json::from_value(json!({
            "op":"REPEAT_WHILE",
            "cond":{"pred":"COMPARE","cmp":"EQ","lhs":{"LITERAL":1},"rhs":{"LITERAL":1}},
            "maxIter":1,"body":[gain()]
        }))
        .expect("loop");
        w.instruction(c, &environment::context(P1, id), &i)
            .expect("goes on");
        // The completed iteration stays and the fault tells about the rest.
        assert_eq!(w.player_stat(P1, &PlayerStat::Life), Some(22));
        let fault = w.work_fault().expect("reported");
        assert!(fault.contains("maxIter 1"), "{fault}");
        assert!(w.play.hooks.current.is_none());
    });
}

#[test]
fn req_layer_003_resolved_group_rechecks_duration_but_keeps_affected_objects() {
    let (w, id) = world(3, 0);
    with_choices(w, |w, c| {
        let ctx = environment::context(P1, id);
        let effect:Instruction=serde_json::from_value(json!({
            "op":"CREATE_CONTINUOUS_EFFECT",
            "effects":[
                {"type":"CHAR","layer":"7c","affected":{"ref":"SELF"},"modification":{"op":"MODIFY_PT","power":2,"toughness":1}},
                {"type":"PLAYER","affected":{"ref":"CONTROLLER"},"modification":{"op":"TEST_PLAYER_OP"}}
            ],
            "duration":{"kind":"FOR_AS_LONG_AS","predicate":{"pred":"COMPARE","cmp":"EQ","lhs":{"MEMORY":"stop"},"rhs":{"LITERAL":0}}}
        })).expect("group");
        w.instruction(c, &ctx, &effect).expect("resolve");
        let power = |w: &World| w.object(id).expect("creature").power;
        assert_eq!(power(w), Some(4));
        assert_eq!(w.play.hooks.flow.post.len(), 1);
        let stop = Instruction::Remember {
            key: "stop".into(),
            into: MemoryStore::Memory,
            source: RememberSource::Value(ValueExpressionAST::Literal(1)),
        };
        w.instruction(c, &ctx, &stop).expect("end");
        assert_eq!(power(w), Some(2));
        assert!(w.play.hooks.flow.post.is_empty());
        w.instruction(c, &ctx, &effect).expect("already ended");
        assert_eq!(power(w), Some(2));
        assert!(w.play.hooks.flow.post.is_empty());
    });
}

/// REQ-LOOP-001, REQ-DSL-010, REQ-TEST-001. Replaying earlier answers
/// must neither consume the budget twice nor reset it on every prompt.
#[test]
fn req_loop_001_replayed_may_counts_each_instruction_once() {
    for n in [2, 3] {
        let (w, id) = world(3, 0);
        let repeat = Instruction::Repeat {
            with_x: None,
            times: ValueExpressionAST::Literal(n),
            body: vec![Instruction::May {
                bind: None,
                player: PlayerSelectorAST::Ref(ReferenceAST::Controller),
                body: vec![gain()],
            }],
        };
        let mut session = ChoiceSession::start(w, move |w, c| {
            c.loops = Some(crate::loops::LoopDetector::new(
                crate::loops::LoopConfig::new(3).expect("budget"),
            ));
            w.instruction(c, &environment::context(P1, id), &repeat)
        })
        .expect("start");
        let first = session.pending().expect("first May").request_id;
        session.submit(first, ChoiceResponse::No).expect("decline");
        let second = session.pending().expect("second May").request_id;
        session
            .submit(second, ChoiceResponse::No)
            .expect("never refused");
        let Status::Done { state, .. } = session.status() else {
            panic!("the third May is not asked");
        };
        // Exactly three instructions fit; the fourth is reported.
        assert_eq!(state.work_fault().is_some(), n == 3);
    }
}

/// REQ-DSL-010, CR 702.101a, 614.1: "life lost this way" counts what was lost after
/// replacements, and each LOSE_LIFE starts a new count.
#[test]
fn req_dsl_010_life_lost_this_way_is_measured_after_replacements() {
    use crate::replacement::{
        Action, AmountOp, BusEventKind, EventMatcher, Modification, ReplacementEffect,
    };
    let (mut w, id) = world(3, 0);
    w.replacements
        .add(ReplacementEffect::new(
            fineprint_base::ids::EffectId::new(555),
            EventMatcher::new(BusEventKind::LifeChange),
            Action::Modify(Modification::Amount(AmountOp::Mul(2))),
        ))
        .expect("replacement");
    let ctx = environment::context(P1, id);
    let lost = ValueExpressionAST::Memory("resolution.lifeLostThisWay".to_owned());
    with_choices(w, |w, c| {
        for (amount, total) in [(3, 6), (1, 2), (0, 0)] {
            let lose = serde_json::from_value(json!({"op":"LOSE_LIFE",
                "player":{"ref":"EACH_OPPONENT"},"amount":{"LITERAL":amount}}))
            .expect("lose");
            w.instruction(c, &ctx, &lose).expect("lose");
            assert_eq!(crate::interp::eval_value(w, &ctx, &lost), Ok(total));
        }
    });
}

/// REQ-DSL-010; CR 611.2: the objects a resolving effect remembers, binds or chose are captured
/// when its rule begins, because those references mean nothing later.
#[test]
fn req_dsl_010_rule_effects_capture_resolution_references() {
    use crate::interp::Referent;
    let (w, id) = world(3, 2);
    let hand = w.zones.contents(ZoneId::Hand(P1));
    let ids = [hand[0], hand[1]];
    let cards: Vec<Referent> = ids.map(Referent::Object).into();
    for (reference, count) in [
        (json!({"ref":"REMEMBERED","key":"k"}), 2),
        (json!({"ref":"LINKED","linkId":"k"}), 2),
        (json!({"ref":"BOUND","var":"$k"}), 2),
        (json!({"ref":"CHOSEN","key":"k"}), 1),
    ] {
        with_choices(w.clone(), |w, c| {
            let mut ctx = environment::context(P1, id);
            ctx.linked.insert("k".into(), cards.clone());
            ctx.bindings.insert("$k".into(), cards.clone());
            ctx.chosen
                .insert("k".into(), crate::interp::ChosenValue::Object(ids[0]));
            let effect = serde_json::from_value(json!({"op":"CREATE_CONTINUOUS_EFFECT",
                "duration":{"kind":"UNTIL_END_OF_TURN"},
                "effects":[{"type":"RULE","kind":"TIMING_PERMISSION","action":"CAST",
                    "objects":reference}]}))
            .expect("effect");
            w.instruction(c, &ctx, &effect).expect("resolve");
            let rules = w.live_rules().expect("rules");
            let entry = &rules.entries(fineprint_dsl::ability::RuleKind::TimingPermission)[0];
            let covered = ids
                .iter()
                .filter(|&&o| w.covers(entry, &w.object(o).expect("card")))
                .count();
            assert_eq!(covered, count, "{reference}");
            assert!(!w.covers(entry, &w.object(id).expect("source")));
        });
    }
}

/// REQ-DSL-010; CR 608.2h. A printed rule effect whose `players` is malformed names nobody. One
/// whose `players` can't be evaluated is a definition error: the instruction is left out and
/// registers nothing.
#[test]
fn req_dsl_010_printed_rule_players_that_fail() {
    let (w, id) = world(3, 0);
    let effect = |players: serde_json::Value| -> Instruction {
        serde_json::from_value(json!({"op":"CREATE_CONTINUOUS_EFFECT",
            "duration":{"kind":"PERMANENT"},
            "effects":[{"type":"RULE","kind":"LIFE_RULE","players":players}]}))
        .expect("effect")
    };
    let ctx = environment::context(P1, id);
    with_choices(w, |w, c| {
        for malformed in [json!(1), json!({"ref":"NO_SUCH_REFERENCE"})] {
            w.instruction(c, &ctx, &effect(malformed)).expect("resolve");
            let last = w.play.hooks.flow.post.rule_effects().last();
            let players = &last.expect("registered").1.players;
            assert_eq!(*players, PlayerAffected::Fixed(Default::default()));
        }
        assert!(super::host_tests::faults(w).is_empty());
        let unbound = effect(json!({"ref":"BOUND","var":"$p"}));
        let left_out = super::host_tests::left_out(w, |w| w.instruction(c, &ctx, &unbound));
        assert!(left_out);
        assert_eq!(w.play.hooks.flow.post.rule_effects().count(), 2);
    });
}

/// REQ-DSL-010; CR 608.2h. A printed rule effect is registered with what its references named.
#[test]
fn req_dsl_010_printed_rule_effects_bind_their_references() {
    use crate::interp::Referent;
    let (w, id) = world(3, 1);
    let card = w.zones.contents(ZoneId::Hand(P1))[0];
    let effect = serde_json::from_value(json!({"op":"CREATE_CONTINUOUS_EFFECT",
        "duration":{"kind":"PERMANENT"},
        "effects":[{"type":"RULE","kind":"PROHIBITION","action":"CAST",
            "objects":{"ref":"TARGET","slot":1},"attackTarget":{"ref":"BOUND","var":"$p"}}]}))
    .expect("effect");
    let mut ctx = environment::context(P1, id);
    ctx.targets = vec![Some(Referent::Object(id)), Some(Referent::Object(card))];
    ctx.bindings.insert("$p".into(), vec![Referent::Player(P2)]);
    with_choices(w, |w, c| {
        w.instruction(c, &ctx, &effect).expect("resolve");
        let post = &w.play.hooks.flow.post;
        let params = &post
            .rule_effects()
            .next()
            .expect("rule")
            .1
            .modification
            .params;
        assert_eq!(params["bound:objects"], json!(card.get()));
        assert_eq!(params["boundPlayers:attackTarget"], json!([P2.get()]));
        assert!(!params.contains_key("bound:attackTarget"));
        let mut ctx = ctx.clone();
        ctx.add_target(1, Referent::Object(id));
        w.instruction(c, &ctx, &effect).expect("group");
        let params = &w
            .play
            .hooks
            .flow
            .post
            .rule_effects()
            .last()
            .expect("rule")
            .1
            .modification
            .params;
        assert_eq!(params["bound:objects"], json!([card.get(), id.get()]));
    });
}

/// REQ-EVENT-002, REQ-CAST-002. A delayed or reflexive ability chooses its
/// own target at placement, even after the original source leaves.
#[test]
fn req_event_002_created_trigger_target_scope() {
    use fineprint_dsl::ability::StepId;
    for delayed in [false, true] {
        for supply_target in [true, false] {
            let (mut w, source) = world(2, 0);
            w.begin_turn(P1).unwrap();
            let mut choices = ChoiceContext::auto_default();
            let mut ctx = environment::context(P1, source);
            ctx.targets = vec![Some(interp::Referent::Object(source))];
            let mut op = if delayed {
                json!({"op":"CREATE_DELAYED_TRIGGER","trigger":{"mode":"PHASE_STEP","step":"END","whose":{"ref":"CONTROLLER"}},"oneShot":true})
            } else {
                json!({"op":"REFLEXIVE_TRIGGER","ifActionTaken":[gain()]})
            };
            op["targets"] = json!([{"slot":0,"selector":{"zones":["BATTLEFIELD"],"pred":"IS_PERMANENT"},"min":1,"max":1}]);
            op["effect"] =
                json!([{"op":"TAP_OR_UNTAP","objects":{"ref":"TARGET","slot":0},"action":"TAP"}]);
            w.instruction(&mut choices, &ctx, &serde_json::from_value(op).unwrap())
                .unwrap();
            w.move_card(source, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
                .unwrap();
            if delayed {
                assert!(w.play.waiting.is_empty());
                w.phase_triggers(StepId::End);
                w.phase_triggers(StepId::End);
            }
            assert_eq!(w.play.waiting.len(), 1);
            let other = if supply_target {
                let object = w.library(P1)[0];
                Some(
                    w.move_card(
                        object,
                        ZoneKind::Battlefield,
                        Some(P1),
                        ZoneChangeCause::Other,
                    )
                    .unwrap(),
                )
            } else {
                None
            };
            w.stack_waiting(&[P1, P2], &mut choices).unwrap();
            if let Some(other) = other {
                let entry = w.play.stack.last().unwrap();
                assert_eq!(entry.targets.len(), 1);
                assert_eq!(
                    entry.targets[0].target,
                    crate::choice::ChoiceTarget::Object(other)
                );
                assert!(!w.object(other).unwrap().tapped);
                w.resolve_top(&mut choices).unwrap();
                assert!(w.object(other).unwrap().tapped);
            } else {
                assert!(w.play.stack.is_empty());
            }
        }
    }
}

/// REQ-EVENT-002, CR 118.12, 603.12. An offer during resolution may be
/// declined. Only an actual payment opens the later target choice.
#[test]
fn req_event_002_reflexive_payment_queues_once_only_if_paid() {
    for (life, accept, paid) in [(2, false, false), (21, true, false), (2, true, true)] {
        let (mut w, id) = world(3, 0);
        w.begin_turn(P1).unwrap();
        let action: Instruction = serde_json::from_value(json!({
            "op":"REFLEXIVE_TRIGGER",
            "payment":[{"cost":"PAY_LIFE","amount":{"LITERAL":life}}],
            "targets":[{"slot":0,"selector":{"zones":["BATTLEFIELD"],"pred":"IS_PERMANENT"},"min":1,"max":1}],
            "effect":[{"op":"TAP_OR_UNTAP","objects":{"ref":"TARGET","slot":0},"action":"TAP"}]
        })).unwrap();
        let mut session = ChoiceSession::start(w, move |w, c| {
            w.instruction(c, &environment::context(P1, id), &action)
        })
        .unwrap();
        let answer = if accept {
            ChoiceResponse::PayCosts {
                auto_pay: false,
                methods: vec![],
                mana_abilities: vec![],
            }
        } else {
            ChoiceResponse::DeclineOptionalPayment
        };
        // CR 118.3, 119.4: more life than there is can't be paid, so nobody is asked.
        assert_eq!(session.pending().is_some(), life <= 20);
        if let Some(offer) = session.pending() {
            session.submit(offer.request_id, answer).unwrap();
        }
        let Status::Done { state, .. } = session.status() else {
            panic!("target choice must wait for placement")
        };
        assert_eq!(
            state.player_stat(P1, &PlayerStat::Life),
            Some(if paid { 18 } else { 20 })
        );
        assert_eq!(state.play.waiting.len(), usize::from(paid));
        if paid {
            let mut placed = state.clone();
            placed
                .stack_waiting(&[P1, P2], &mut ChoiceContext::auto_default())
                .unwrap();
            let entry = placed.play.stack.last().unwrap();
            assert_eq!(
                entry.targets[0].target,
                crate::choice::ChoiceTarget::Object(id)
            );
        }
    }
}

/// REQ-EVENT-002, CR 603.7c. Captures remember the entire creation
/// event even when the creator repeats the effect and then leaves play.
#[test]
fn req_event_002_cleanup_captures_each_token_generation() {
    use fineprint_dsl::ability::StepId;
    let (mut w, id) = world(3, 0);
    w.begin_turn(P1).unwrap();
    let mut choices = ChoiceContext::auto_default();
    let ctx = environment::context(P1, id);
    let key = "action.created.7";
    let made = json!({"ref":"REMEMBERED","key":key});
    let objects = json!({"ref":"BOUND","var":"$scheduledObjects"});
    let schedule : Instruction = serde_json::from_value(json!({
        "op":"IF","cond":{"pred":"COMPARE","cmp":"GT","lhs":{"COUNT":made},"rhs":{"LITERAL":0}},
        "then":[{"op":"CREATE_DELAYED_TRIGGER","oneShot":true,
            "trigger":{"mode":"PHASE_STEP","step":"END_OF_COMBAT","whose":{"players":"ALL_PLAYERS"}},
            "captures":{"$scheduledObjects":made},
            "effect":[{"op":"SACRIFICE","player":{"ref":"CONTROLLER"},"selector":objects,"count":{"COUNT":objects}}]}]
    })).unwrap();
    for count in [2, 1, 0] {
        let make: Instruction = serde_json::from_value(json!({
            "op":"CREATE_TOKEN","inline":{"cardTypes":["Artifact"]},"count":{"LITERAL":count},
            "modifiers":{"rememberAs":key}
        }))
        .unwrap();
        w.instruction(&mut choices, &ctx, &make).unwrap();
        w.instruction(&mut choices, &ctx, &schedule).unwrap();
    }
    w.move_card(id, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
        .unwrap();
    assert_eq!(w.permanents.ids().len(), 3);
    let mut replay = w.clone();
    for state in [&mut w, &mut replay] {
        state.phase_triggers(StepId::EndOfCombat);
        state.phase_triggers(StepId::EndOfCombat);
        assert_eq!(state.play.waiting.len(), 2);
        state.stack_waiting(&[P1, P2], &mut choices).unwrap();
        assert_eq!(state.play.stack.len(), 2);
        state.resolve_top(&mut choices).unwrap();
        assert!((1..=2).contains(&state.permanents.ids().len()));
        state.resolve_top(&mut choices).unwrap();
        assert!(state.permanents.ids().is_empty());
    }
}

/// REQ-EVENT-002, REQ-DSL-010, CR 400.7h, 603.7c. A follow-up
/// grant finds the permanent created by the move, but a second move
/// does not carry the grant or the scheduled exile to the next object.
#[test]
fn req_event_002_reanimation_tracks_one_permanent() {
    use fineprint_dsl::ability::{AbilityAST, StepId};
    for blink in [false, true] {
        let (mut w, source) = world(3, 0);
        w.begin_turn(P1).unwrap();
        let mut choices = ChoiceContext::auto_default();
        let grave = w
            .move_card(
                w.library(P1)[0],
                ZoneKind::Graveyard,
                None,
                ZoneChangeCause::Other,
            )
            .unwrap();
        let card = w.zones.object(grave).unwrap().card;
        let mut ctx = environment::context(P1, source);
        ctx.add_target(0, interp::Referent::Object(grave));
        let key = "action.entered.13";
        let object = json!({"ref":"REMEMBERED","key":key});
        for action in [
            json!({"op":"REMEMBER","key":key,"into":"MEMORY","objects":{"ref":"TARGET","slot":0}}),
            json!({"op":"MOVE","toZone":"BATTLEFIELD","objects":object}),
            json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},
                "effects":[{"type":"CHAR","layer":"6","affected":object,"modification":{"op":"ADD_ABILITY",
                "ability":{"abilityId":"grant","kind":"KEYWORD","keyword":"HASTE"}}}]}),
            json!({"op":"CREATE_DELAYED_TRIGGER","oneShot":true,
                "trigger":{"mode":"PHASE_STEP","step":"END","whose":{"players":"ALL_PLAYERS"}},
                "captures":{"$scheduledObjects":object},
                "effect":[{"op":"MOVE","objects":{"ref":"BOUND","var":"$scheduledObjects"},"toZone":"EXILE"}]}),
        ] {
            w.instruction(&mut choices, &ctx, &serde_json::from_value(action).unwrap())
                .unwrap();
        }
        let entered = w.zones.object_of_card(card).unwrap();
        let haste = |w: &World, id| {
            w.object(id)
                .unwrap()
                .characteristics
                .abilities
                .iter()
                .any(|a| matches!(a,AbilityAST::Keyword(k) if k.keyword=="HASTE"))
        };
        assert!(haste(&w, entered));
        if blink {
            let gone = w
                .move_card(entered, ZoneKind::Exile, None, ZoneChangeCause::Other)
                .unwrap();
            let returned = w
                .move_card(
                    gone,
                    ZoneKind::Battlefield,
                    Some(P1),
                    ZoneChangeCause::Other,
                )
                .unwrap();
            assert!(!haste(&w, returned));
        }
        w.phase_triggers(StepId::End);
        w.stack_waiting(&[P1, P2], &mut choices).unwrap();
        assert_eq!(w.play.stack.len(), 1);
        w.resolve_top(&mut choices).unwrap();
        let after = w.zones.object_of_card(card).unwrap();
        assert_eq!(
            w.zones.object(after).unwrap().zone.kind(),
            if blink {
                ZoneKind::Battlefield
            } else {
                ZoneKind::Exile
            }
        );
    }
}

/// REQ-DSL-010, CR 701.9b. The owner discards but a different player
/// chooses from the eligible cards of the revealed hand.
#[test]
fn req_dsl_010_hand_choices() {
    use crate::zones::ZoneId;
    use std::sync::Arc;
    for decline in [true, false] {
        let (mut w, id) = world(3, 3);
        let hand = w.zones.contents(ZoneId::Hand(P1));
        let card = w.zones.object(hand[0]).unwrap().card;
        Arc::make_mut(&mut w.defs).insert(card, super::super::test_support::defs().remove(1));
        let other = w
            .move_card(
                w.zones.contents(ZoneId::Library(P2))[0],
                ZoneKind::Hand,
                None,
                ZoneChangeCause::Other,
            )
            .unwrap();
        let reveal:Instruction=serde_json::from_value(json!({"op":"REVEAL","objects":{"zones":["HAND"],"pred":"OWNED_BY","player":{"ref":"EACH_OPPONENT"}}})).unwrap();
        let mut spec = json!({"kind":"OBJECTS","chooser":{"ref":"CONTROLLER"},"max":{"LITERAL":1},
            "candidates":{"SELECTOR":{"zones":["HAND"],"pred":"HAS_COLOR","value":{"name":"green"}}}});
        if decline {
            spec["upTo"] = json!(true);
        } else {
            spec["min"] = json!({"LITERAL":1});
        }
        let discard:Instruction=serde_json::from_value(json!({"op":"DISCARD","player":{"ref":"EACH_OPPONENT"},"count":{"LITERAL":1},"choice":spec})).unwrap();
        let mut s = ChoiceSession::start(w, move |w, c| {
            let ctx = environment::context(P2, id);
            w.instruction(c, &ctx, &reveal)?;
            w.instruction(c, &ctx, &discard)
        })
        .unwrap();
        let r = s.pending().unwrap();
        assert_eq!(r.chooser, P2);
        assert_eq!(r.min, u64::from(!decline));
        let key = r.request_id;
        for wrong in [hand[0], other, id] {
            assert!(
                s.submit(
                    key,
                    ChoiceResponse::SubmitObjectSelection {
                        objects: vec![wrong]
                    }
                )
                .is_err()
            );
        }
        let objects = if decline { vec![] } else { vec![hand[1]] };
        s.submit(key, ChoiceResponse::SubmitObjectSelection { objects })
            .unwrap();
        let Status::Done { state, .. } = s.status() else {
            panic!("unfinished")
        };
        assert_eq!(
            state.zones.contents(ZoneId::Graveyard(P1)).len(),
            usize::from(!decline)
        );
        assert!(state.zones.object(other).is_some());
        assert!(state.zones.object(hand[0]).is_some());
        assert_eq!(state.zones.object(hand[1]).is_some(), decline);
    }
}

#[test]
fn req_dsl_010_hand_choices_entry_and_simultaneous_discard() {
    use crate::zones::ZoneId;
    let (mut w, id) = world(3, 2);
    w.begin_turn(P1).unwrap();
    let ctx = environment::context(P1, id);
    for _ in 0..2 {
        w.move_card(
            w.zones.contents(ZoneId::Library(P2))[0],
            ZoneKind::Hand,
            None,
            ZoneChangeCause::Other,
        )
        .unwrap();
    }
    let hand = w.zones.contents(ZoneId::Hand(P1));
    let action:Instruction=serde_json::from_value(json!({"op":"MOVE","objects":{"zones":["HAND"],"op":"AND","conditions":[{"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}},{"pred":"IS_CREATURE"}]},"choice":{"kind":"OBJECTS","chooser":{"ref":"CONTROLLER"},"hidden":true,"min":{"LITERAL":1},"max":{"LITERAL":1}},"toZone":"BATTLEFIELD","tapped":true})).unwrap();
    let mut choices = ChoiceContext::auto_default();
    w.instruction(&mut choices, &ctx, &action).unwrap();
    let entered = w.permanents.ids().into_iter().find(|x| *x != id).unwrap();
    assert!(w.object(entered).unwrap().tapped);
    assert_eq!(w.zones.contents(ZoneId::Hand(P2)).len(), 2);
    assert_eq!(
        hand.iter()
            .filter(|&&h| w.zones.object(h).is_some())
            .count(),
        1
    );
    let players = json!({"players":"ALL_PLAYERS"});
    let action=serde_json::from_value(json!({"op":"DISCARD","player":players,"count":{"COUNT":{"zones":["HAND"],"pred":"OWNED_BY","player":players}}})).unwrap();
    w.instruction(&mut choices, &ctx, &action).unwrap();
    for (p, count) in [(P1, 1), (P2, 2)] {
        assert!(w.zones.contents(ZoneId::Hand(p)).is_empty());
        assert_eq!(w.zones.contents(ZoneId::Graveyard(p)).len(), count);
    }
}

/// REQ-DSL-010, REQ-CORE-004/006, CR 701.24b. The searched card is
/// excluded even from the random permutation. Selection and shuffle use
/// the same object identities and never move anything through exile.
#[test]
fn req_dsl_010_search_shuffle_first() {
    for (reveal, fail) in [(true, false), (false, false), (true, true)] {
        let (mut w, source) = world(6, 0);
        w.begin_turn(P1).unwrap();
        let mut expected = w.library(P1);
        let selected = expected[3];
        let found = if fail { vec![] } else { vec![selected] };
        expected.retain(|x| !found.contains(x));
        let mut copy = w.clone();
        copy.game.prng_mut().shuffle(&mut expected);
        expected.splice(0..0, found.iter().copied());
        let opponent = w.library(P2);
        let mark = w.events.log().len();
        let search: Instruction = serde_json::from_value(json!({
            "op":"SEARCH_LIBRARY","player":{"ref":"CONTROLLER"},"reveal":reveal,
            "selector":{"zones":["LIBRARY"],"pred":"IS_CREATURE"},
            "count":{"LITERAL":1},"toZone":"LIBRARY","position":"TOP","shuffleFirst":true
        }))
        .unwrap();
        assert!(instructions::supported(&search));
        let mut session = ChoiceSession::start(w, move |w, c| {
            w.instruction(c, &environment::context(P1, source), &search)
        })
        .unwrap();
        let req = session.pending().unwrap();
        assert_eq!(req.chooser, P1);
        assert_eq!(req.min, 0);
        let key = req.request_id;
        session
            .submit(
                key,
                ChoiceResponse::SubmitObjectSelection { objects: found },
            )
            .unwrap();
        let Status::Done { state, .. } = session.status() else {
            panic!("unfinished")
        };
        assert_eq!(state.library(P1), expected);
        assert_eq!(state.library(P2), opponent);
        assert_eq!(state.events.log().len(), mark);
        for player in [P1, P2] {
            let known = state
                .play
                .knowledge
                .position_known(&state.zones, player, P1);
            let visible = !fail && (player == P1 || reveal);
            assert_eq!(known.len(), usize::from(visible));
            assert_eq!(known.get(&0), visible.then_some(&selected));
        }
    }
}

/// REQ-DSL-010, REQ-CORE-006. CR 115.10, 608.2d, 608.2h. A choice
/// at resolution is not a target. The body sees a fixed group, including
/// after a second decision on which the instruction must pause and replay.
#[test]
fn req_dsl_010_choose_from_uses_one_group_across_interrupts() {
    use std::sync::Arc;
    let (mut w, source) = world(4, 0);
    w.begin_turn(P1).unwrap();
    let mut cards = vec![];
    for keyword in [
        json!({"kind":"KEYWORD","abilityId":"p","keyword":"PROTECTION","params":{"from":"EVERYTHING"}}),
        json!({"kind":"KEYWORD","abilityId":"h","keyword":"HEXPROOF"}),
        json!({"kind":"KEYWORD","abilityId":"s","keyword":"SHROUD"}),
    ] {
        let id = w.library(P2)[0];
        let card = w.zones.object(id).unwrap().card;
        let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
        face.abilities
            .push(serde_json::from_value(keyword).unwrap());
        let perm = w
            .move_card(id, ZoneKind::Battlefield, Some(P2), ZoneChangeCause::Other)
            .unwrap();
        w.permanents.set_tapped(perm, true).unwrap();
        cards.push(perm);
    }
    let group = json!({"ref":"BOUND","var":"$picked"});
    let step:Instruction=serde_json::from_value(json!({
        "op":"CHOOSE_FROM","choice":{"kind":"OBJECTS","chooser":{"ref":"CONTROLLER"},
        "candidates":{"SELECTOR":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[{"pred":"TAPPED"},
          {"pred":"CONTROLLED_BY","player":{"ref":"EACH_OPPONENT"}}]}},
        "max":{"LITERAL":2},"upTo":true},
        "bind":"$picked","body":[{"op":"TAP_OR_UNTAP","objects":group,"action":"UNTAP"},
            {"op":"MAY","player":{"ref":"CONTROLLER"},"body":[{"op":"TAP_OR_UNTAP","action":"TAP","objects":group}]}]
    })).unwrap();
    assert!(instructions::supported(&step));
    let mark = w.events.log().len();
    for retap in [false, true] {
        let action = step.clone();
        let mut session = ChoiceSession::start(w.clone(), move |world, c| {
            world.instruction(c, &environment::context(P1, source), &action)
        })
        .unwrap();
        let choose = session.pending().unwrap();
        assert_eq!(choose.chooser, P1);
        assert_eq!((choose.min, choose.max), (0, 2));
        let key = choose.request_id;
        for objects in [vec![source], vec![cards[0], cards[0]], cards.clone()] {
            assert!(
                session
                    .submit(key, ChoiceResponse::SubmitObjectSelection { objects })
                    .is_err()
            );
        }
        session
            .submit(
                key,
                ChoiceResponse::SubmitObjectSelection {
                    objects: cards[..2].to_vec(),
                },
            )
            .unwrap();
        let second = session.pending().unwrap().request_id;
        assert_ne!(key, second);
        session
            .submit(
                second,
                if retap {
                    ChoiceResponse::Yes
                } else {
                    ChoiceResponse::No
                },
            )
            .unwrap();
        let Status::Done { state, .. } = session.status() else {
            panic!("unfinished")
        };
        assert_eq!(state.events.log().len(), mark + 1 + usize::from(retap));
        for batch in state.events.log().batches().iter().skip(mark) {
            assert_eq!(batch.events.len(), 2);
        }
        for id in &cards[..2] {
            assert_eq!(state.permanents.get(*id).unwrap().status().tapped, retap);
        }
        assert!(state.permanents.get(cards[2]).unwrap().status().tapped);
    }
}

/// REQ-DSL-010, REQ-CORE-004, CR 701.23a–d. A public match does count
/// toward the minimum. Finding a library match instead is still legal.
#[test]
fn req_dsl_010_combined_search_respects_zone_owner_and_shared_bound() {
    use crate::zones::ZoneId;
    let (mut w, source) = world(5, 0);
    w.begin_turn(P1).unwrap();
    let mut to_yard = |p| {
        let id = w.library(p)[0];
        w.move_card(id, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
            .unwrap()
    };
    let own = to_yard(P1);
    let other = to_yard(P2);
    let selected = w.library(P1)[1];
    let excluded = w.library(P2)[1];
    let ctx = environment::context(P1, source);
    for (count, wanted) in [
        (1, vec![own]),
        (1, vec![selected]),
        (2, vec![own, selected]),
    ] {
        let search: Instruction = serde_json::from_value(json!({
            "op":"SEARCH_LIBRARY","player":{"ref":"CONTROLLER"},"includeGraveyard":true,
            "selector":{"zones":["LIBRARY"],"pred":"IS_CREATURE"},
            "count":{"LITERAL":count},"toZone":"HAND","reveal":true
        }))
        .unwrap();
        let run = |w: &mut World, c: &mut ChoiceContext<'_>| w.instruction(c, &ctx, &search);
        let mut session = ChoiceSession::start(w.clone(), run).unwrap();
        let req = session.pending().unwrap();
        assert_eq!(req.chooser, P1);
        assert_eq!((req.min, req.max), (1, count));
        let key = req.request_id;
        for objects in [vec![], vec![excluded], vec![other], vec![own, own]] {
            assert!(
                session
                    .submit(key, ChoiceResponse::SubmitObjectSelection { objects })
                    .is_err()
            );
        }
        session
            .submit(
                key,
                ChoiceResponse::SubmitObjectSelection {
                    objects: wanted.clone(),
                },
            )
            .unwrap();
        let Status::Done { state, .. } = session.status() else {
            panic!("search did not finish")
        };
        assert_eq!(state.zones.contents(ZoneId::Hand(P1)).len(), wanted.len());
        assert_eq!(state.zones.contents(ZoneId::Graveyard(P2)), [other]);
        assert_eq!(state.library(P2), w.library(P2));
        assert_eq!(state.zones.object(own).is_none(), wanted.contains(&own));
        assert_eq!(
            state.zones.object(selected).is_none(),
            wanted.contains(&selected)
        );
        let replay = ChoiceSession::replay(w.clone(), run, session.answers()).unwrap();
        assert!(
            matches!(replay.status(),Status::Done{state:r,..} if r.zones.contents(ZoneId::Hand(P1))==state.zones.contents(ZoneId::Hand(P1)))
        );
    }
}

/// REQ-DSL-010, REQ-CORE-004, CR 401.4, 701.24b. Public card identities
/// do not disclose a private order, nor does a shuffle exchange their ids.
#[test]
fn req_dsl_010_search_shuffle_first_orders_a_revealed_group_privately() {
    let (mut w, source) = world(6, 0);
    w.begin_turn(P1).unwrap();
    let cards = w.library(P1);
    let ctx = environment::context(P1, source);
    let search: Instruction = serde_json::from_value(json!({
        "op":"SEARCH_LIBRARY","player":{"ref":"CONTROLLER"},"reveal":true,
        "selector":{"zones":["LIBRARY"]},"count":{"LITERAL":2},
        "toZone":"LIBRARY","position":"TOP","shuffleFirst":true
    }))
    .unwrap();
    let run = |w: &mut World, c: &mut ChoiceContext<'_>| w.instruction(c, &ctx, &search);
    let mut session = ChoiceSession::start(w.clone(), run).unwrap();
    let req = session.pending().unwrap();
    assert_eq!((req.min, req.max), (2, 2));
    session
        .submit(
            req.request_id,
            ChoiceResponse::SubmitObjectSelection {
                objects: vec![cards[1], cards[4]],
            },
        )
        .unwrap();
    let req = session.pending().unwrap();
    assert_eq!(req.chooser, P1);
    assert!(req.hidden);
    let key = req.request_id;
    let order = |top| ChoiceResponse::SubmitOrdering {
        top,
        bottom: vec![],
        graveyard: vec![],
    };
    assert!(
        session
            .submit(key, order(vec![cards[1], cards[2]]))
            .is_err()
    );
    let wanted = vec![cards[4], cards[1]];
    session.submit(key, order(wanted.clone())).unwrap();
    let Status::Done { state, .. } = session.status() else {
        panic!("missing top block")
    };
    let mut remaining = vec![cards[0], cards[2], cards[3], cards[5]];
    w.clone().game.prng_mut().shuffle(&mut remaining);
    assert_eq!(state.library(P1)[..2], wanted);
    assert_eq!(state.library(P1)[2..], remaining);
    let known =
        |p| crate::effects::EffectHost::knowledge(state).position_known(&state.zones, p, P1);
    assert_eq!(known(P1).values().copied().collect::<Vec<_>>(), wanted);
    assert!(known(P2).is_empty());
    let replay = ChoiceSession::replay(w, run, session.answers()).unwrap();
    assert!(matches!(replay.status(),Status::Done{state:r,..} if r.library(P1)==state.library(P1)));
}

/// REQ-DSL-010, REQ-API-002, CR 101.4, 701.23i. All players decide
/// before anyone sees a library. Declining also skips the shuffle.
#[test]
fn req_dsl_010_combined_search_may_group_is_scoped_and_in_turn_order() {
    use crate::zones::ZoneId;
    let (mut w, source) = world(4, 0);
    w.begin_turn(P1).unwrap();
    let participants = json!({"ref":"BOUND","var":"$participating"});
    let action: Instruction = serde_json::from_value(json!({
        "op":"MAY","player":{"players":"ALL_PLAYERS"},"bind":"$participating",
        "body":[{"op":"SEARCH_LIBRARY","player":participants,"selector":{"zones":["LIBRARY"]},
                 "count":{"LITERAL":1},"toZone":"HAND"},{"op":"SHUFFLE","player":participants}]
    }))
    .unwrap();
    let ctx = environment::context(P1, source);
    let run = |w: &mut World, c: &mut ChoiceContext<'_>| w.instruction(c, &ctx, &action);
    for (p1, p2) in [(true, false), (false, true), (false, false), (true, true)] {
        let mut session = ChoiceSession::start(w.clone(), run).unwrap();
        let replies = [(P1, p1), (P2, p2)];
        for (player, yes) in replies {
            let req = session.pending().unwrap();
            assert_eq!(req.chooser, player);
            session
                .submit(
                    req.request_id,
                    if yes {
                        ChoiceResponse::Yes
                    } else {
                        ChoiceResponse::No
                    },
                )
                .unwrap();
        }
        for (player, yes) in replies {
            if yes {
                let req = session.pending().unwrap();
                assert_eq!(req.chooser, player);
                session
                    .submit(
                        req.request_id,
                        ChoiceResponse::SubmitObjectSelection {
                            objects: vec![w.library(player)[1]],
                        },
                    )
                    .unwrap();
            }
        }
        let Status::Done { state, .. } = session.status() else {
            panic!("additional resolution choice")
        };
        for (player, yes) in replies {
            assert_eq!(
                state.zones.contents(ZoneId::Hand(player)).len(),
                usize::from(yes)
            );
            if !yes {
                assert_eq!(state.library(player), w.library(player));
            }
        }
        assert!(!ctx.bindings.contains_key("$participating"));
        let replay = ChoiceSession::replay(w.clone(), run, session.answers()).unwrap();
        assert!(
            matches!(replay.status(),Status::Done{state:r,..} if r.library(P1)==state.library(P1) && r.library(P2)==state.library(P2))
        );
    }
}

/// REQ-DSL-010, REQ-LAYER-003. CR 611.2b. Both the control change
/// and the untap prohibition need a live tapped source throughout.
#[test]
fn req_dsl_010_source_tap_duration_cannot_restart() {
    for starts in [true, false] {
        let (mut w, source) = world(1, 0);
        let object = w
            .move_card(
                w.library(P2)[0],
                ZoneKind::Battlefield,
                Some(P2),
                ZoneChangeCause::Other,
            )
            .unwrap();
        w.permanents.set_tapped(source, starts).unwrap();
        let mut ctx = environment::context(P1, source);
        ctx.targets = vec![Some(interp::Referent::Object(object))];
        let target = json!({"ref":"TARGET","slot":0});
        let duration = json!({"kind":"FOR_AS_LONG_AS","predicate":{"pred":"COMPARE","cmp":"GT",
            "lhs":{"COUNT":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[
                {"pred":"SAME_AS","ref":"SELF"},{"pred":"TAPPED"},
                {"pred":"CONTROLLED_BY","player":{"ref":"CONTROLLER"}}]}},"rhs":{"LITERAL":0}}});
        let hold =
            serde_json::from_value(json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":duration,
            "effects":[{"type":"RULE","kind":"UNTAP_RULE","objects":target,"untaps":false}]}))
            .unwrap();
        let take = serde_json::from_value(
            json!({"op":"GAIN_CONTROL","objects":target,"duration":duration}),
        )
        .unwrap();
        let mut c = ChoiceContext::auto_default();
        w.instruction(&mut c, &ctx, &hold).unwrap();
        w.instruction(&mut c, &ctx, &take).unwrap();
        let check = |w: &World, active: bool| {
            assert_eq!(
                w.live_controller(object),
                Some(if active { P1 } else { P2 })
            );
            assert_eq!(
                w.can_untap_in_step(&w.live_rules().unwrap(), object),
                !active
            );
            assert_eq!(w.play.hooks.flow.control_effects.is_empty(), !active);
        };
        check(&w, starts);
        for action in [TapAction::Untap, TapAction::Tap] {
            w.instruction(
                &mut c,
                &ctx,
                &Instruction::TapOrUntap {
                    objects: ObjectSelectorAST::Ref(ReferenceAST::SelfRef),
                    action,
                },
            )
            .unwrap();
            check(&w, false);
        }
    }
}

/// REQ-DSL-010, REQ-EVENT-002. CR 608.2c. Only completed actions
/// of this iteration contribute, even when the next attempt is impossible.
#[test]
fn req_dsl_010_measured_followup_uses_executed_events() {
    for (action, noun, hand, expected) in [
        (
            json!({"op":"DISCARD","player":{"ref":"CONTROLLER"},"count":{"LITERAL":1}}),
            "discarded.card",
            1,
            21,
        ),
        (
            json!({"op":"MILL","player":{"ref":"CONTROLLER"},"count":{"LITERAL":1}}),
            "milled.card",
            0,
            22,
        ),
        (
            json!({"op":"DEAL_DAMAGE","source":{"ref":"SELF"},"recipients":{"ref":"EACH_OPPONENT"},"amount":{"LITERAL":2}}),
            "damage",
            0,
            24,
        ),
        (
            json!({"op":"TAP_OR_UNTAP","objects":{"ref":"SELF"},"action":"UNTAP"}),
            "untapped.permanent",
            0,
            21,
        ),
    ] {
        let (w, id) = world(3, hand);
        let key = format!("resolution.action.{noun}");
        let step: Instruction = serde_json::from_value(json!({
            "op":"REPEAT","times":{"LITERAL":2},"body":[action,
            {"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"MEMORY":key}}]
        }))
        .unwrap();
        let ctx = environment::context(P1, id);
        let run = |world: &mut World, c: &mut ChoiceContext<'_>| world.instruction(c, &ctx, &step);
        let session = ChoiceSession::start(w.clone(), run).unwrap();
        let Status::Done { state, .. } = session.status() else {
            panic!("unexpected choice for {noun}")
        };
        assert_eq!(
            state.player_stat(P1, &PlayerStat::Life),
            Some(expected),
            "{noun}"
        );
        assert!(interp::eval_value(state, &ctx, &ValueExpressionAST::Memory(key)).is_err());
        let replay = ChoiceSession::replay(w, run, session.answers()).unwrap();
        assert_eq!(session.state_hash(), replay.state_hash());
    }
}

/// REQ-DSL-010, REQ-API-002. A declined or retried card selection
/// contributes only the cards actually discarded on the completed run.
#[test]
fn req_dsl_010_measured_redraw_is_scoped_and_replayable() {
    let step: Instruction = serde_json::from_value(json!({
        "op":"REPEAT","times":{"LITERAL":1},"body":[
            {"op":"DISCARD","player":{"ref":"CONTROLLER"},"count":{"LITERAL":2},
             "choice":{"kind":"OBJECTS","chooser":{"ref":"CONTROLLER"},"upTo":true,"max":{"LITERAL":2},"hidden":true}},
            {"op":"DRAW","player":{"ref":"CONTROLLER"},"count":{"MATH":{
                "op":"ADD","lhs":{"LITERAL":1},"rhs":{"MEMORY":"resolution.action.discarded.card"}}}}
        ]
    })).unwrap();
    for n in 0..=1 {
        let (w, id) = world(5, 2);
        let hand = w.zones.contents(ZoneId::Hand(P1));
        let ctx = environment::context(P1, id);
        let run = |world: &mut World, c: &mut ChoiceContext<'_>| world.instruction(c, &ctx, &step);
        let mut session = ChoiceSession::start(w.clone(), run).unwrap();
        let request = session.pending().unwrap().clone();
        assert_eq!((request.min, request.max), (0, 2));
        assert!(request.hidden);
        let invalid = ChoiceResponse::SubmitObjectSelection { objects: vec![id] };
        assert!(session.submit(request.request_id, invalid).is_err());
        assert_eq!(session.pending(), Some(&request));
        let selected = ChoiceResponse::SubmitObjectSelection {
            objects: hand[..n].to_vec(),
        };
        session.submit(request.request_id, selected).unwrap();
        let Status::Done { state, .. } = session.status() else {
            panic!("unexpected choice: {:?}", session.pending())
        };
        assert_eq!(state.zones.contents(ZoneId::Graveyard(P1)).len(), n);
        assert_eq!(state.zones.contents(ZoneId::Library(P1)).len(), 4 - n);
        assert_eq!(state.zones.contents(ZoneId::Hand(P1)).len(), 3);
        let replay = ChoiceSession::replay(w, run, session.answers()).unwrap();
        assert_eq!(session.state_hash(), replay.state_hash());
    }
}

/// REQ-DSL-009, REQ-DSL-010. CR 608.2h. The number of cards that were really discarded stays
/// readable for the instructions after the scope of the discard.
#[test]
fn req_dsl_010_a_measured_result_can_be_kept() {
    let steps: Vec<Instruction> = serde_json::from_value(json!([
        {"op":"REPEAT","times":{"LITERAL":1},"body":[
            {"op":"DISCARD","player":{"ref":"CONTROLLER"},"count":{"LITERAL":2},
             "choice":{"kind":"OBJECTS","chooser":{"ref":"CONTROLLER"},"upTo":true,"max":{"LITERAL":2},"hidden":true}},
            {"op":"REMEMBER","key":"tally.discarded.card","into":"MEMORY",
             "value":{"MEMORY":"resolution.action.discarded.card"}}
        ]},
        {"op":"DRAW","player":{"ref":"CONTROLLER"},"count":{"MEMORY":"tally.discarded.card"}}
    ]))
    .unwrap();
    for n in 0..=2 {
        let (w, id) = world(5, 2);
        let hand = w.zones.contents(ZoneId::Hand(P1));
        let ctx = environment::context(P1, id);
        let run = |world: &mut World, c: &mut ChoiceContext<'_>| {
            steps
                .iter()
                .try_for_each(|step| world.instruction(c, &ctx, step))
        };
        let mut session = ChoiceSession::start(w.clone(), run).unwrap();
        let request = session.pending().unwrap().clone();
        let selected = ChoiceResponse::SubmitObjectSelection {
            objects: hand[..n].to_vec(),
        };
        session.submit(request.request_id, selected).unwrap();
        // CR 404.3. The owner orders cards that go to a graveyard at the same time.
        if let Some(order) = session.pending().cloned() {
            assert_eq!((n, order.reason.cr.as_str()), (2, "CR 404.3"));
            session
                .submit(order.request_id, order.default_on_timeout)
                .unwrap();
        }
        let Status::Done { state, .. } = session.status() else {
            panic!("unexpected choice: {:?}", session.pending())
        };
        assert_eq!(state.zones.contents(ZoneId::Graveyard(P1)).len(), n);
        assert_eq!(state.zones.contents(ZoneId::Library(P1)).len(), 5 - n);
        assert_eq!(state.zones.contents(ZoneId::Hand(P1)).len(), 2);
    }
}

#[test]
fn req_event_002_delayed_scope_tracks_one_incarnation() {
    for (next_turn, limited, blink, fires) in [
        (false, true, false, true),
        (true, true, false, false),
        (true, false, false, true),
        (false, true, true, false),
    ] {
        let (mut w, source) = world(3, 0);
        w.game.set_active_player(Some(P1)).unwrap();
        w.game.set_turn_number(1);
        w.begin_turn(P1).unwrap();
        let mut choices = ChoiceContext::auto_default();
        let enter = |w: &mut World| {
            let id = w.library(P1)[0];
            let card = w.zones.object(id).unwrap().card;
            Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].card_types =
                vec!["Creature".into()];
            w.move_card(id, ZoneKind::Battlefield, Some(P1), ZoneChangeCause::Other)
                .unwrap()
        };
        let mut victim = enter(&mut w);
        let other = enter(&mut w);
        let mut ctx = environment::context(P1, source);
        ctx.add_target(0, interp::Referent::Object(victim));
        let action=serde_json::from_value(json!({
            "op":"CREATE_DELAYED_TRIGGER","oneShot":true,"thisTurn":limited,
            "captures":{"$victim":{"ref":"TARGET","slot":0}},
            "trigger":{"mode":"EVENT","event":{"kind":"DIES","subject":{"ref":"BOUND","var":"$victim"}}},
            "effect":[gain()]
        })).unwrap();
        w.instruction(&mut choices, &ctx, &action).unwrap();
        w.move_card(source, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
            .unwrap();
        w.move_card(other, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
            .unwrap();
        assert!(w.play.waiting.is_empty());
        assert_eq!(w.play.hooks.flow.delayed.registrations().len(), 1);
        if blink {
            let exile = w
                .move_card(victim, ZoneKind::Exile, None, ZoneChangeCause::Other)
                .unwrap();
            victim = w
                .move_card(
                    exile,
                    ZoneKind::Battlefield,
                    Some(P1),
                    ZoneChangeCause::Other,
                )
                .unwrap();
        }
        if next_turn {
            w.game.set_turn_number(2);
            w.game.set_active_player(Some(P2)).unwrap();
            w.begin_turn(P2).unwrap();
            assert_eq!(
                w.play.hooks.flow.delayed.registrations().is_empty(),
                limited
            );
        }
        w.move_card(victim, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
            .unwrap();
        assert_eq!(w.play.waiting.len(), usize::from(fires));
        if fires {
            assert!(w.play.hooks.flow.delayed.registrations().is_empty());
            w.place_triggers(&[P1, P2], &mut choices).unwrap();
            w.resolve_top(&mut choices).unwrap();
            assert_eq!(w.player_stat(P1, &PlayerStat::Life), Some(22));
        }
    }
}

#[test]
fn req_event_002_resolution_life_offer_uses_event_amount() {
    for (amount, pay, life) in [(3, true, 19), (4, false, 20), (21, true, 20)] {
        let (w, id) = world(3, 0);
        let action = serde_json::from_value(json!({
            "op":"UNLESS","payer":{"ref":"CONTROLLER"},
            "cost":[{"cost":"PAY_LIFE","amount":{"MEMORY":"event.amount"}}],
            "body":[],"ifPaid":[gain()]
        }))
        .unwrap();
        let mut ctx = environment::context(P1, id);
        ctx.x = Some(1);
        ctx.chosen.insert(
            crate::triggers::EVENT_AMOUNT.into(),
            interp::ChosenValue::Number(amount),
        );
        let mut session =
            ChoiceSession::start(w, move |w, c| w.instruction(c, &ctx, &action)).unwrap();
        let answer = if pay {
            ChoiceResponse::PayCosts {
                auto_pay: false,
                methods: vec![],
                mana_abilities: vec![],
            }
        } else {
            ChoiceResponse::DeclineOptionalPayment
        };
        // CR 118.3, 119.4: more life than there is can't be paid, so nobody is asked.
        assert_eq!(session.pending().is_some(), amount <= 20);
        if let Some(offer) = session.pending() {
            session.submit(offer.request_id, answer).unwrap();
        }
        let Status::Done { state, .. } = session.status() else {
            panic!("offer still pending")
        };
        assert_eq!(state.player_stat(P1, &PlayerStat::Life), Some(life));
    }
}

#[test]
fn req_event_002_random_trial_replays_call_and_modifier_once() {
    for call in [Some(0u32), Some(1), None] {
        let (mut w, id) = world(3, 0);
        w.begin_turn(P1).unwrap();
        let mut expected = w.clone();
        let (action, filters, amount) = if let Some(face) = call {
            let heads = expected.game.prng_mut().next_bounded(2).unwrap() == 0;
            let won = heads == (face == 0);
            (
                json!({"action":"FLIP_COIN"}),
                json!({"won":won,"heads":heads}),
                i64::from(won),
            )
        } else {
            let raw =
                i64::try_from(expected.game.prng_mut().next_bounded(20).unwrap()).unwrap() + 1;
            (
                json!({"action":"ROLL_DIE","sides":20,"modifier":{"LITERAL":3}}),
                json!({"sides":20,"natural":raw,"result":raw+3,"highestNatural":raw==20}),
                raw + 3,
            )
        };
        let card = w.zones.object(id).unwrap().card;
        let kind = if call.is_some() {
            "FLIPPED_COIN"
        } else {
            "ROLLED_DIE"
        };
        Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].abilities = vec![
            serde_json::from_value(json!({
                "abilityId":"watch","kind":"TRIGGERED","trigger":{"mode":"EVENT",
                "event":{"kind":kind,"subject":{"ref":"CONTROLLER"},"filters":filters}},
                "effect":[gain()]
            }))
            .unwrap(),
        ];
        let mut doc = action;
        doc["op"] = json!("RANDOM_TRIAL");
        doc["player"] = json!({"ref":"CONTROLLER"});
        doc["body"] = json!([{"op":"MAY","player":{"ref":"CONTROLLER"},"body":[
            {"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"MEMORY":"trial.result"}}]}]);
        let step: Instruction = serde_json::from_value(doc).unwrap();
        let ctx = environment::context(P1, id);
        let run = |w: &mut World, c: &mut ChoiceContext<'_>| w.instruction(c, &ctx, &step);
        let mut session = ChoiceSession::start(w.clone(), run).unwrap();
        if let Some(index) = call {
            let prompt = session.pending().unwrap().clone();
            assert!(
                session
                    .submit(
                        prompt.request_id,
                        ChoiceResponse::SelectModes { modes: vec![2] }
                    )
                    .is_err()
            );
            assert_eq!(session.pending(), Some(&prompt));
            session
                .submit(
                    prompt.request_id,
                    ChoiceResponse::SelectModes { modes: vec![index] },
                )
                .unwrap();
        }
        session
            .submit(session.pending().unwrap().request_id, ChoiceResponse::Yes)
            .unwrap();
        let Status::Done { state, .. } = session.status() else {
            panic!("unexpected choice")
        };
        assert_eq!(state.player_stat(P1, &PlayerStat::Life), Some(20 + amount));
        assert_eq!(state.play.waiting.len(), 1);
        assert!(
            interp::eval_value(
                state,
                &ctx,
                &ValueExpressionAST::Memory("trial.result".into())
            )
            .is_err()
        );
        let mut after = state.clone();
        assert_eq!(
            after.game.prng_mut().next_bounded(1000),
            expected.game.prng_mut().next_bounded(1000)
        );
        let replay = ChoiceSession::replay(w, run, session.answers()).unwrap();
        assert_eq!(session.state_hash(), replay.state_hash());
    }
}

/// REQ-DSL-010, REQ-CORE-006. Only this movement is visible. A retry
/// must not mill again, include an earlier card, or follow a card twice.
#[test]
fn req_dsl_010_measured_mill_selection_and_resume() {
    let (w, id) = world(6, 0);
    let ctx = environment::context(P1, id);
    let mill = json!({"op":"MILL","player":{"ref":"CONTROLLER"},"count":{"LITERAL":2}});
    let earlier: Instruction = serde_json::from_value(mill.clone()).unwrap();
    let mut session = ChoiceSession::start(w, |w, c| w.instruction(c, &ctx, &earlier)).unwrap();
    let order = session.pending().unwrap();
    assert_eq!(order.choice_type, crate::choice::ChoiceType::OrderCards);
    session.submit_default(order.request_id).unwrap();
    let Status::Done { state, .. } = session.status() else {
        panic!("unexpected question")
    };
    let w = state.clone();
    let before = w.zones.contents(ZoneId::Graveyard(P1));
    let step:Instruction=serde_json::from_value(json!({"op":"FOLLOW_MOVE","bind":"$after",
        "body":[mill,{"op":"MOVE","objects":{"ref":"BOUND","var":"$after"},"toZone":"HAND",
            "choice":{"kind":"OBJECTS","chooser":{"ref":"CONTROLLER"},"min":{"LITERAL":1},"max":{"LITERAL":1}}},
            {"op":"MOVE","objects":{"ref":"BOUND","var":"$after"},"toZone":"EXILE"}
        ]})).unwrap();
    let run = |w: &mut World, c: &mut ChoiceContext<'_>| w.instruction(c, &ctx, &step);
    let mut session = ChoiceSession::start(w.clone(), run).unwrap();
    let order = session.pending().unwrap();
    assert_eq!(order.choice_type, crate::choice::ChoiceType::OrderCards);
    session.submit_default(order.request_id).unwrap();
    let request = session.pending().unwrap().clone();
    assert!(
        session
            .submit(
                request.request_id,
                ChoiceResponse::SubmitObjectSelection {
                    objects: vec![before[0]]
                }
            )
            .is_err()
    );
    assert_eq!(session.pending(), Some(&request));
    session.submit_default(request.request_id).unwrap();
    let Status::Done { state, .. } = session.status() else {
        panic!("unexpected question")
    };
    assert_eq!(state.zones.contents(ZoneId::Graveyard(P1)), before);
    assert_eq!(state.zones.contents(ZoneId::Library(P1)).len(), 2);
    assert_eq!(state.zones.contents(ZoneId::Hand(P1)).len(), 1);
    assert_eq!(state.zones.contents(ZoneId::Exile).len(), 1);
    let replay = ChoiceSession::replay(w, run, session.answers()).unwrap();
    assert_eq!(replay.state_hash(), session.state_hash());
}

/// CR 400.7j, 701.17c. A redirected public card can still be found.
/// An empty group and cards redirected to a hidden zone reveal nothing.
#[test]
fn req_dsl_010_measured_mill_respects_public_replacements() {
    use crate::replacement::{Action, BusEventKind, EventMatcher, Modification, ReplacementEffect};
    for (count, to, expected) in [
        (2, ZoneKind::Exile, 22),
        (2, ZoneKind::Hand, 20),
        (0, ZoneKind::Exile, 20),
    ] {
        let (mut w, id) = world(count, 0);
        w.replacements
            .add(ReplacementEffect::new(
                fineprint_base::ids::EffectId::new(605),
                EventMatcher {
                    cause: Some(ZoneChangeCause::Mill),
                    ..EventMatcher::new(BusEventKind::ZoneChange)
                },
                Action::Modify(Modification::SetDestination(to)),
            ))
            .unwrap();
        let step:Instruction=serde_json::from_value(json!({"op":"FOLLOW_MOVE","bind":"$after","body":[
            {"op":"MILL","player":{"ref":"CONTROLLER"},"count":{"LITERAL":4}},
            {"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"COUNT":{"ref":"BOUND","var":"$after"}}}
        ]})).unwrap();
        let ctx = environment::context(P1, id);
        let run = |w: &mut World, c: &mut ChoiceContext<'_>| w.instruction(c, &ctx, &step);
        let session = ChoiceSession::start(w.clone(), run).unwrap();
        let Status::Done { state, .. } = session.status() else {
            panic!("unexpected question")
        };
        assert_eq!(state.player_stat(P1, &PlayerStat::Life), Some(expected));
        let replay = ChoiceSession::replay(w, run, session.answers()).unwrap();
        assert_eq!(session.state_hash(), replay.state_hash());
    }
}

#[test]
fn req_event_002_delayed_boundaries_use_the_controllers_next_actual_turn() {
    use crate::effects::TurnEvent;
    let (mut w, source) = world(1, 0);
    let ctx = environment::context(P1, source);
    let mut c = ChoiceContext::auto_default();
    for boundary in [
        "UNTIL_END_OF_TURN",
        "UNTIL_END_OF_COMBAT",
        "UNTIL_YOUR_NEXT_TURN",
        "UNTIL_END_OF_YOUR_NEXT_TURN",
    ] {
        let op = serde_json::from_value(json!({
            "op":"CREATE_DELAYED_TRIGGER","oneShot":false,"duration":{"kind":boundary},
            "trigger":{"mode":"EVENT","event":{"kind":"DIES"}},
            "effect":[gain()]
        }))
        .unwrap();
        w.instruction(&mut c, &ctx, &op).unwrap();
    }
    let n = |w: &World| w.play.hooks.flow.delayed.registrations().len();
    assert_eq!(n(&w), 4);
    w.fire_hooks(TurnEvent::CombatPhaseEnds).unwrap();
    assert_eq!(n(&w), 3);
    w.fire_hooks(TurnEvent::PlayerCleanup {
        active: vec![P1],
        turn: 1,
    })
    .unwrap();
    assert_eq!(n(&w), 2);
    for turn in [2, 3] {
        w.fire_hooks(TurnEvent::TurnBegins { player: P2, turn })
            .unwrap();
        w.fire_hooks(TurnEvent::PlayerCleanup {
            active: vec![P2],
            turn,
        })
        .unwrap();
        assert_eq!(n(&w), 2);
    }
    w.fire_hooks(TurnEvent::TurnBegins {
        player: P1,
        turn: 4,
    })
    .unwrap();
    assert_eq!(n(&w), 1);
    w.fire_hooks(TurnEvent::PlayerCleanup {
        active: vec![P1],
        turn: 4,
    })
    .unwrap();
    assert_eq!(n(&w), 0);
}

#[test]
fn req_dsl_010_departures_keep_prior_controllers() {
    use crate::replacement::{Action, BusEventKind, EventMatcher, Modification, ReplacementEffect};
    for redirect in [false, true] {
        let (mut w, id) = world(3, 0);
        // All three arrivals are owned by P1 and controlled by P2.
        // Only two, plus the source, match before the simultaneous exile.
        for tapped in [true, true, false] {
            let old = w.library(P1)[0];
            let entered = w
                .move_card(old, ZoneKind::Battlefield, Some(P2), ZoneChangeCause::Other)
                .unwrap();
            w.permanents.set_tapped(entered, tapped).unwrap();
        }
        if redirect {
            w.replacements
                .add(ReplacementEffect::new(
                    fineprint_base::ids::EffectId::new(606),
                    EventMatcher {
                        cause: Some(ZoneChangeCause::Exile),
                        ..EventMatcher::new(BusEventKind::ZoneChange)
                    },
                    Action::Modify(Modification::SetDestination(ZoneKind::Hand)),
                ))
                .unwrap();
        }
        let step:Instruction=serde_json::from_value(json!({
            "op":"FOLLOW_MOVE","bind":"$after","before":{"pred":"TAPPED"},
            "controllerBind":"$former","body":[
                {"op":"MOVE","objects":{"zones":["BATTLEFIELD"],"pred":"IS_PERMANENT"},"toZone":"EXILE"},
                {"op":"GAIN_LIFE","player":{"ref":"BOUND","var":"$former"},
                    "amount":{"MEMORY":"resolution.movedCount"}}
            ]
        })).unwrap();
        let ctx = environment::context(P1, id);
        let run = |w: &mut World, c: &mut ChoiceContext<'_>| w.instruction(c, &ctx, &step);
        let session = ChoiceSession::start(w.clone(), run).unwrap();
        let Status::Done { state, .. } = session.status() else {
            panic!("unexpected question")
        };
        assert_eq!(
            state.player_stat(P1, &PlayerStat::Life),
            Some(if redirect { 20 } else { 21 })
        );
        assert_eq!(
            state.player_stat(P2, &PlayerStat::Life),
            Some(if redirect { 20 } else { 22 })
        );
        let replay = ChoiceSession::replay(w, run, session.answers()).unwrap();
        assert_eq!(session.state_hash(), replay.state_hash());
    }
}

/// REQ-DSL-010. CR 400.7j. A choice or a condition around a movement doesn't hide what moved, and
/// cards that go to a hidden zone still count.
#[test]
fn req_dsl_010_follow_move_counts_every_destination() {
    for (zone, visible) in [("GRAVEYARD", 2), ("EXILE", 2), ("HAND", 0)] {
        let (w, id) = world(3, 0);
        let before = w.player_stat(P1, &PlayerStat::Life).unwrap();
        let step: Instruction = serde_json::from_value(json!({
            "op":"FOLLOW_MOVE","bind":"$after","body":[
                {"op":"IF","cond":{"pred":"COMPARE","cmp":"EQ","lhs":{"LITERAL":1},"rhs":{"LITERAL":1}},
                    "then":[{"op":"MOVE","toZone":zone,"objects":{"zones":["LIBRARY"],
                        "pred":"OWNED_BY","player":{"ref":"CONTROLLER"},"count":{"LITERAL":2},
                        "ordering":{"by":"ZONE_POSITION","direction":"ASC"}}}]},
                {"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},
                    "amount":{"MEMORY":"resolution.movedCount"}},
                {"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"MATH":{"op":"MUL",
                    "lhs":{"LITERAL":10},"rhs":{"COUNT":{"ref":"BOUND","var":"$after"}}}}}
            ]
        }))
        .unwrap();
        let ctx = environment::context(P1, id);
        let run = |w: &mut World, c: &mut ChoiceContext<'_>| w.instruction(c, &ctx, &step);
        let mut session = ChoiceSession::start(w, run).unwrap();
        // The owner orders cards that reach a graveyard together.
        if let Some(request) = session.pending() {
            assert_eq!(zone, "GRAVEYARD");
            let (key, order) = (request.request_id, request.default_on_timeout.clone());
            session.submit(key, order).unwrap();
        }
        let Status::Done { state, .. } = session.status() else {
            panic!("unexpected question")
        };
        assert_eq!(
            state.player_stat(P1, &PlayerStat::Life),
            Some(before + 2 + 10 * visible),
            "{zone}"
        );
    }
}

/// REQ-DSL-010, REQ-CORE-004. CR 400.2, 701.23a–e. Hand and library
/// have one shared search limit. Only graveyard matches raise the floor.
#[test]
fn req_dsl_010_search_hand_yard_library_is_one_private_decision() {
    use crate::zones::ZoneId;
    let third = PlayerId::new(3);
    let (mut w, source) = super::host_tests::world_with_seats(6, 1, 3);
    w.begin_turn(P1).unwrap();
    let mut put = |zone| {
        let object = w.library(P2)[0];
        w.move_card(object, zone, None, ZoneChangeCause::Other)
            .unwrap()
    };
    let yard = put(ZoneKind::Graveyard);
    let seen = put(ZoneKind::Hand);
    let kept = put(ZoneKind::Hand);
    let library = w.library(P2)[0];
    let unrevealed = w.library(P2)[1];
    let outside = w.library(third)[0];
    let own = w.zones.contents(ZoneId::Hand(P1))[0];
    let mut ctx = environment::context(P1, source);
    ctx.targets = vec![Some(interp::Referent::Player(P2))];
    for (optional, wanted) in [
        (false, vec![yard, seen, library]),
        (false, vec![seen]),
        (true, vec![]),
    ] {
        let search: Instruction = serde_json::from_value(json!({
            "op":"SEARCH_LIBRARY","player":{"ref":"TARGET","slot":0},"includeGraveyard":true,
            "includeHand":true, "selector":{"zones":["LIBRARY"],"pred":"IS_CREATURE"},
            "count":{"LITERAL":3},"toZone":"EXILE",
            "choice":{"kind":"OBJECTS","chooser":{"ref":"CONTROLLER"},"upTo":optional,
                "max":{"LITERAL":3},"hidden":true,"revealTo":{"ref":"CONTROLLER"}}
        }))
        .unwrap();
        let run = |w: &mut World, c: &mut ChoiceContext<'_>| w.instruction(c, &ctx, &search);
        let mut session = ChoiceSession::start(w.clone(), run).unwrap();
        let req = session.pending().unwrap();
        assert_eq!(req.chooser, P1);
        assert_eq!((req.min, req.max), (u64::from(!optional), 3));
        let key = req.request_id;
        for objects in [
            vec![outside],
            vec![own],
            vec![seen, seen],
            vec![seen, kept, yard, library],
        ] {
            assert!(
                session
                    .submit(key, ChoiceResponse::SubmitObjectSelection { objects })
                    .is_err()
            );
        }
        session
            .submit(
                key,
                ChoiceResponse::SubmitObjectSelection {
                    objects: wanted.clone(),
                },
            )
            .unwrap();
        let Status::Done { state, .. } = session.status() else {
            panic!("unfinished search")
        };
        for id in [kept, unrevealed] {
            let knows = crate::effects::EffectHost::knowledge(state)
                .known_to(&state.zones, id)
                .unwrap();
            assert!(knows.contains(&P1));
            assert!(!knows.contains(&third));
        }
        for id in [seen, kept, yard, library, own, outside] {
            assert_eq!(
                state.zones.object(id).is_none(),
                wanted.contains(&id) || !optional && id == yard
            );
        }
        let replay = ChoiceSession::replay(w.clone(), run, session.answers()).unwrap();
        assert!(
            matches!(replay.status(),Status::Done{state:r,..} if r.zones.contents(ZoneId::Hand(P2))==state.zones.contents(ZoneId::Hand(P2)) && r.library(P2)==state.library(P2))
        );
    }
}

/// REQ-DSL-010, REQ-CORE-006. CR 701.9b, 701.20, 608.2d.
#[test]
fn req_dsl_010_hand_owner_reveals_before_opponent_selects() {
    let (w, source) = world(0, 3);
    let hand = w.zones.contents(ZoneId::Hand(P1));
    let step: Instruction = serde_json::from_value(json!({
        "op":"CHOOSE_FROM","bind":"$shown","choice":{
            "kind":"OBJECTS","chooser":{"ref":"EACH_OPPONENT"},"hidden":true,
            "min":{"LITERAL":2},"max":{"LITERAL":2},
            "candidates":{"SELECTOR":{"zones":["HAND"]}}
        },"body":[
            {"op":"REVEAL","objects":{"ref":"BOUND","var":"$shown"}},
            {"op":"DISCARD","player":{"ref":"EACH_OPPONENT"},"count":{"LITERAL":1},
                "choice":{"kind":"OBJECTS","chooser":{"ref":"CONTROLLER"},
                 "min":{"LITERAL":1},"max":{"LITERAL":1},"candidates":{"SELECTOR":{"ref":"BOUND","var":"$shown"}}}}
        ]
    })).unwrap();
    let ctx = environment::context(P2, source);
    let run = |w: &mut World, c: &mut ChoiceContext<'_>| w.instruction(c, &ctx, &step);
    let mut session = ChoiceSession::start(w.clone(), run).unwrap();
    let req = session.pending().unwrap().clone();
    assert!(req.hidden);
    assert_eq!(req.chooser, P1);
    assert_eq!((req.min, req.max), (2, 2));
    session
        .submit(
            req.request_id,
            ChoiceResponse::SubmitObjectSelection {
                objects: hand[..2].to_vec(),
            },
        )
        .unwrap();
    let req = session.pending().unwrap().clone();
    assert_eq!(req.chooser, P2);
    assert!(
        session
            .submit(
                req.request_id,
                ChoiceResponse::SubmitObjectSelection {
                    objects: vec![hand[2]]
                }
            )
            .is_err()
    );
    assert_eq!(session.pending(), Some(&req));
    session
        .submit(
            req.request_id,
            ChoiceResponse::SubmitObjectSelection {
                objects: vec![hand[0]],
            },
        )
        .unwrap();
    let Status::Done { state, .. } = session.status() else {
        panic!("unexpected choice")
    };
    assert_eq!(state.zones.contents(ZoneId::Graveyard(P1)).len(), 1);
    let can_see = |id| {
        crate::effects::EffectHost::knowledge(state)
            .known_to(&state.zones, id)
            .unwrap()
            .contains(&P2)
    };
    assert!(can_see(hand[1]));
    assert!(!can_see(hand[2]));
    let replay = ChoiceSession::replay(w, run, session.answers()).unwrap();
    assert_eq!(session.state_hash(), replay.state_hash());
}

/// REQ-EVENT-002, REQ-FMT-004. A single-use boon keeps the recipient,
/// waits across turns and asks for its target only when it triggers.
#[test]
fn req_event_002_boon_defers_target_and_expires_on_first_event() {
    use crate::choice::{ChoicePayload, ChoiceTarget};
    let (mut w, source) = world(2, 0);
    w.game.set_active_player(Some(P1)).unwrap();
    w.game.set_turn_number(1);
    w.begin_turn(P1).unwrap();
    let boon: Instruction = serde_json::from_value(json!({
        "op":"CREATE_DELAYED_TRIGGER","oneShot":true,
        "trigger":{"mode":"EVENT","event":{"kind":"LIFE_GAINED","subject":{"ref":"CONTROLLER"}}},
        "targets":[{"slot":0,"min":1,"max":1,"selector":{"pred":"IS_PLAYER"}}],
        "effect":[{"op":"GAIN_LIFE","player":{"ref":"TARGET","slot":0},"amount":{"LITERAL":3}}]
    }))
    .unwrap();
    let run = |w: &mut World, c: &mut ChoiceContext<'_>| {
        let ctx = environment::context(P1, source);
        w.instruction(c, &ctx, &boon)?;
        w.move_card(source, ZoneKind::Graveyard, None, ZoneChangeCause::Other)?;
        w.game.set_turn_number(2);
        w.game.set_active_player(Some(P2)).unwrap();
        w.begin_turn(P2)?;
        w.instruction(c, &environment::context(P2, source), &gain())?;
        assert!(w.play.waiting.is_empty());
        assert_eq!(w.play.hooks.flow.delayed.registrations().len(), 1);
        w.instruction(c, &ctx, &gain())?;
        w.instruction(c, &ctx, &gain())?;
        assert_eq!(w.play.waiting.len(), 1);
        assert!(w.play.hooks.flow.delayed.registrations().is_empty());
        w.place_triggers(&[P2, P1], c)?;
        w.resolve_top(c)
    };
    let mut session = ChoiceSession::start(w.clone(), run).unwrap();
    let req = session.pending().unwrap().clone();
    assert_eq!(req.chooser, P1);
    assert!(matches!(req.payload, ChoicePayload::ChooseTargets { .. }));
    session
        .submit(
            req.request_id,
            ChoiceResponse::SelectTargets {
                targets: vec![vec![ChoiceTarget::Player(P2)]],
            },
        )
        .unwrap();
    let Status::Done { state, .. } = session.status() else {
        panic!("unexpected choice")
    };
    assert_eq!(state.player_stat(P1, &PlayerStat::Life), Some(24));
    assert_eq!(state.player_stat(P2, &PlayerStat::Life), Some(25));
    let replay = ChoiceSession::replay(w, run, session.answers()).unwrap();
    assert_eq!(session.state_hash(), replay.state_hash());
}

/// REQ-DSL-010, REQ-CORE-006. CR 608.2h, 701.16. Only the
/// revealed card supplies the amount. Replay must expose that same
/// identity, and an empty hand never produces a spurious gain.
#[test]
fn req_dsl_010_hand_reveal_reads_only_the_random_card() {
    let picked = json!({"ref":"BOUND","var":"$shown"});
    let step: Instruction = serde_json::from_value(json!({
        "op":"CHOOSE_FROM","bind":"$shown","choice":{
            "kind":"OBJECTS","chooser":{"ref":"EACH_OPPONENT"},"hidden":true,"random":true,
            "min":{"LITERAL":1},"max":{"LITERAL":1},
            "candidates":{"SELECTOR":{"zones":["HAND"]}}
        },"body":[
            {"op":"REVEAL","objects":picked},
            {"op":"IF","cond":{"pred":"COMPARE","cmp":"EQ","lhs":{"COUNT":picked},"rhs":{"LITERAL":1}},
             "then":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"ATTR":{"ref":"BOUND","var":"$shown","attr":"MANA_VALUE"}}}]}
        ]
    })).unwrap();
    for count in [0, 2] {
        let (mut w, source) = world(0, count);
        let hand = w.zones.contents(ZoneId::Hand(P1));
        for (&id, cost) in hand.iter().zip(["{3}", "{5}"]) {
            let card = w.zones.object(id).unwrap().card;
            std::sync::Arc::make_mut(&mut w.defs)
                .get_mut(&card)
                .unwrap()
                .faces[0]
                .mana_cost = Some(fineprint_dsl::mana::ManaCostDSL::parse(cost).unwrap());
        }
        let ctx = environment::context(P2, source);
        let run = |w: &mut World, c: &mut ChoiceContext<'_>| w.instruction(c, &ctx, &step);
        let session = ChoiceSession::start(w.clone(), run).unwrap();
        let Status::Done { state, .. } = session.status() else {
            panic!("random selection prompted")
        };
        let seen: Vec<_> = hand
            .iter()
            .enumerate()
            .filter_map(|(i, id)| {
                crate::effects::EffectHost::knowledge(state)
                    .known_to(&state.zones, *id)
                    .unwrap()
                    .contains(&P2)
                    .then_some([3, 5][i])
            })
            .collect();
        assert_eq!(seen.len(), usize::from(count > 0));
        assert_eq!(
            state.player_stat(P2, &PlayerStat::Life),
            Some(20 + seen.first().copied().unwrap_or(0))
        );
        let replay = ChoiceSession::replay(w, run, session.answers()).unwrap();
        assert_eq!(session.state_hash(), replay.state_hash());
    }
}

/// REQ-EVENT-002. A directional guard concerns one player in the
/// specified population. Never sum separate opponents' holdings.
#[test]
fn req_event_002_hand_threshold_tracks_each_opponent() {
    let (mut w, source) = super::host_tests::world_with_seats(2, 2, 3);
    let third = w.game.turn_order()[2];
    let read = |w: &World, who, key: &str| {
        let expr = fineprint_dsl::expr::ValueExpressionAST::Memory(key.into());
        interp::eval_value(w, &environment::context(who, source), &expr).unwrap()
    };
    for (i, player) in [P2, third].into_iter().enumerate() {
        let cards = w.zones.contents(ZoneId::Library(player));
        for (id, zone) in cards.into_iter().zip([ZoneKind::Hand, ZoneKind::Graveyard]) {
            w.move_card(id, zone, None, ZoneChangeCause::Other).unwrap();
        }
        assert_eq!(read(&w, P1, "game.maxHand"), 2);
        assert_eq!(read(&w, P1, "opponent.maxHand"), 1);
        assert_eq!(read(&w, P2, "opponent.maxHand"), 2);
        assert_eq!(read(&w, P1, "opponent.minHand"), i as i64);
        assert_eq!(read(&w, P1, "game.minGraveyard"), 0);
        assert_eq!(read(&w, P1, "opponent.minGraveyard"), i as i64);
    }
}

/// REQ-DSL-010, REQ-EVENT-002. CR 101.4, 608.2d, 701.21a.
#[test]
fn req_dsl_010_each_chooser_collects_before_one_simultaneous_result() {
    let (mut w, source) = world(3, 0);
    w.begin_turn(P2).unwrap();
    let mut options = vec![];
    for who in [P1, P2] {
        for _ in 0..2 {
            let top = w.library(who)[0];
            let id = w
                .move_card(
                    top,
                    ZoneKind::Battlefield,
                    Some(who),
                    ZoneChangeCause::Other,
                )
                .unwrap();
            options.push((who, id));
        }
    }
    let mark = w.events.log().len();
    for first_controller in [false, true] {
        let all = json!({"players":"ALL_PLAYERS"});
        let owner = json!({"zones":["BATTLEFIELD"],"pred":"CONTROLLED_BY","player":{"ref":"BOUND","var":"$seat"}});
        let rest = json!({"zones":["BATTLEFIELD"],"op":"NOT","condition":{"pred":"SAME_AS","ref":"BOUND","var":"$kept"}});
        let step:Instruction=serde_json::from_value(json!({
            "op":"CHOOSE_FROM","eachChooser":"$seat","startWithController":first_controller,
            "choice":{"kind":"OBJECTS","chooser":all,"candidates":{"SELECTOR":owner},
            "min":{"LITERAL":1},"max":{"LITERAL":1}},
            "alsoChoose":[owner],"bind":"$kept","body":[{"op":"SACRIFICE","player":all,"selector":rest,"count":{"COUNT":rest}}]
        })).unwrap();
        assert!(instructions::supported(&step));
        let run = |world: &mut World, c: &mut ChoiceContext<'_>| {
            world.instruction(c, &environment::context(P1, source), &step)
        };
        let mut session = ChoiceSession::start(w.clone(), run).unwrap();
        for who in if first_controller { [P1, P2] } else { [P2, P1] } {
            let keep = options.iter().find(|(p, _)| *p == who).unwrap().1;
            let illegal = options.iter().find(|(p, _)| *p != who).unwrap().1;
            for _ in 0..2 {
                let prompt = session.pending().unwrap().clone();
                assert_eq!(prompt.chooser, who);
                assert!(
                    session
                        .submit(
                            prompt.request_id,
                            ChoiceResponse::SubmitObjectSelection {
                                objects: vec![illegal]
                            }
                        )
                        .is_err()
                );
                assert_eq!(session.pending().unwrap(), &prompt);
                session
                    .submit(
                        prompt.request_id,
                        ChoiceResponse::SubmitObjectSelection {
                            objects: vec![keep],
                        },
                    )
                    .unwrap();
            }
        }
        // CR 404.3. P1 orders the source and the other unchosen permanent
        // as they enter the same graveyard together.
        let order = session
            .pending()
            .expect("order the simultaneous sacrifices");
        assert_eq!(
            (order.chooser, order.choice_type, order.min, order.max),
            (P1, crate::choice::ChoiceType::OrderCards, 2, 2)
        );
        session.submit_default(order.request_id).unwrap();
        let Status::Done { state, .. } = session.status() else {
            panic!("unexpected choice")
        };
        assert_eq!(state.events.log().len(), mark + 1);
        assert_eq!(state.events.log().batches()[mark].events.len(), 3);
        let remaining = state.zones.contents(ZoneId::Battlefield);
        assert_eq!(remaining.len(), 2);
        assert!(remaining.contains(&options[0].1) && remaining.contains(&options[2].1));
        let replay = ChoiceSession::replay(w.clone(), run, session.answers()).unwrap();
        assert_eq!(session.state_hash(), replay.state_hash());
    }
}

/// REQ-DSL-010. CR 107.3c, 107.3i, 608.2h. Read life once at the
/// start, even when earlier steps and nested scopes change that life.
#[test]
fn req_dsl_010_defined_x_is_local_and_evaluated_once() {
    let (w, id) = world(1, 0);
    let mut ctx = environment::context(P1, id);
    ctx.x = Some(7);
    let life = json!({"PLAYER_ATTR":{"ref":"CONTROLLER","attr":"LIFE"}});
    let gain = json!({"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":"X"});
    let loss = json!({"op":"LOSE_LIFE","player":{"ref":"CONTROLLER"},"amount":"X"});
    let step: Instruction = serde_json::from_value(json!({
        "op":"REPEAT","times":{"LITERAL":2},"withX":life,"body":[
           gain,{"op":"REPEAT","times":{"LITERAL":1},"withX":{"LITERAL":3},"body":[gain]},loss
        ]
    }))
    .unwrap();
    assert!(!super::undefined_x::uses_x(&step));
    let outside: Instruction = serde_json::from_value(gain).unwrap();
    let run = |w: &mut World, c: &mut ChoiceContext<'_>| {
        w.instruction(c, &ctx, &step)?;
        assert_eq!(w.player_stat(P1, &PlayerStat::Life), Some(26));
        w.instruction(c, &ctx, &outside)
    };
    let session = ChoiceSession::start(w.clone(), run).unwrap();
    let Status::Done { state, .. } = session.status() else {
        panic!("locally defined X prompted")
    };
    assert_eq!(state.player_stat(P1, &PlayerStat::Life), Some(33));
    let replay = ChoiceSession::replay(w, run, session.answers()).unwrap();
    assert_eq!(session.state_hash(), replay.state_hash());
    let explicit: Instruction = serde_json::from_value(
        json!({"op":"REPEAT","times":{"LITERAL":1},"withX":"X","body":[loss]}),
    )
    .unwrap();
    assert!(super::undefined_x::uses_x(&explicit));
}
