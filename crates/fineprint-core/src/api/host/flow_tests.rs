// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Live flow with synthetic effects (REQ-DSL-010, REQ-API-002, REQ-EVENT-002).
use super::super::test_support::{P1, P2};
use super::host_tests::{with_choices, world};
use super::*;
use crate::choice::{ChoiceSession, Status};
use crate::interp::{InterpEnv, PlayerStat};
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
        times: ValueExpressionAST::Literal(2),
        body: vec![Instruction::May {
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
        assert!(local.linked["seen"].is_empty());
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
            trigger: serde_json::from_value(
                json!({"mode":"PHASE_STEP","step":"UPKEEP","whose":{"ref":"CONTROLLER"}}),
            )
            .expect("trigger"),
            effect: vec![gain()],
            captures: None,
            one_shot: true,
        };
        w.instruction(c, &ctx, &delayed).expect("delayed");
        let reflexive = Instruction::ReflexiveTrigger {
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
    w.end_of_turn_cleanup().expect("cleanup");
    assert_eq!(w.combat_object(id).and_then(|e| e.controller), Some(P1));
}

#[test]
fn req_loop_001_nested_instruction_fault_restores_parent_context() {
    let (w, id) = world(3, 0);
    with_choices(w, |w, c| {
        c.loops = Some(crate::loops::LoopDetector::new(
            crate::loops::LoopConfig::new(2).expect("budget"),
        ));
        let repeat = Instruction::Repeat {
            times: ValueExpressionAST::Literal(2),
            body: vec![gain()],
        };
        let error = w
            .instruction(c, &environment::context(P1, id), &repeat)
            .expect_err("budget exceeded");
        assert!(
            matches!(error,Interrupt::Error(ChoiceError::Procedure(s)) if s.contains(crate::loops::STEP_BUDGET_EXCEEDED))
        );
        assert!(w.play.hooks.current.is_none());
        assert!(w.play.loop_paused);
        assert!(w.game_over.is_none());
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
