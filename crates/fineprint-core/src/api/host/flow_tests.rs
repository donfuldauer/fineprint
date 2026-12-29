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
    });
}
