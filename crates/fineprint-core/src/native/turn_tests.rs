// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Unit tests of the turn-control natives (REQ-DSL-015, REQ-TURN-003; CR 724.1, CR 724.1a,
// CR 728.1, CR 728.1a, CR 728.4).

use std::collections::BTreeMap;

use fineprint_base::ids::PlayerId;
use fineprint_dsl::effect::NativeEffectAST;
use serde_json::{Value, json};

use super::test_host::{BareHost, Host, RHost, p};
use super::{
    CONTROL_PLAYER_ID, NativeCall, NativeKey, NativeOutput, NativeRegistry, RESTART_GAME_ID,
    run_control_player, run_restart_game,
};
use crate::choice::{ChoiceContext, ChoiceError, ChoiceSession, Interrupt, Status};
use crate::turn::PlayerControl;

fn params(v: Value) -> BTreeMap<String, Value> {
    serde_json::from_value(v).unwrap()
}

fn procedure_text(r: Result<NativeOutput, Interrupt>) -> String {
    match r {
        Err(Interrupt::Error(ChoiceError::Procedure(t))) => t,
        other => panic!("expected a procedure error, got {other:?}"),
    }
}

/// Runs `run_restart_game` to completion (default answers), returning the host.
fn restart(host: RHost, controller: PlayerId) -> (RHost, NativeOutput) {
    let key = NativeKey::new(RESTART_GAME_ID, 1);
    let empty = BTreeMap::new();
    let mut session = ChoiceSession::start(host, move |h: &mut RHost, c| {
        let call = NativeCall {
            key: &key,
            params: &empty,
            controller,
            source: None,
        };
        run_restart_game(h, &call, c)
    })
    .unwrap();
    loop {
        let r = match session.status() {
            Status::Done { state, output } => return (state.clone(), output.clone()),
            Status::Pending(r) => r.clone(),
        };
        session
            .submit(r.request_id, r.default_on_timeout.clone())
            .unwrap();
    }
}

#[test]
fn req_dsl_015_req_turn_003_restart_game_runs_the_procedure() {
    // REQ-TURN-003, CR 728.1 (the game ends with no result), CR 728.1a (the controller of the
    // restarting ability starts), CR 728.4 (finish before the first untap step).
    for i in [0usize, 1] {
        let host = RHost::new(2);
        let controller = host.game.turn_order()[i];
        let (h, out) = restart(host, controller);
        assert_eq!(
            h.log,
            vec![
                "end".to_owned(),
                "reset 0".to_owned(),
                format!("starting {}", controller.get()),
                "finish".to_owned(),
            ]
        );
        assert!(out.bus.is_empty());
    }
}

#[test]
fn req_dsl_015_restart_game_rejects_params_with_no_host_call() {
    // REQ-DSL-015: non-empty params are BadParams, before any host call.
    let mut host = RHost::new(2);
    let before = format!("{host:?}");
    let key = NativeKey::new(RESTART_GAME_ID, 1);
    let bad = params(json!({"x": 1}));
    let call = NativeCall {
        key: &key,
        params: &bad,
        controller: p(1),
        source: None,
    };
    let text = procedure_text(run_restart_game(
        &mut host,
        &call,
        &mut ChoiceContext::auto_default(),
    ));
    assert!(text.contains("native.turn.restart_game@1"), "{text}");
    assert!(text.contains("bad params"), "{text}");
    assert_eq!(format!("{host:?}"), before);
}

#[test]
fn req_dsl_015_restart_game_by_a_non_player_is_an_error() {
    // REQ-TURN-003, CR 728.1a: the procedure's own error propagates unchanged.
    let mut host = RHost::new(2);
    let key = NativeKey::new(RESTART_GAME_ID, 1);
    let empty = BTreeMap::new();
    let call = NativeCall {
        key: &key,
        params: &empty,
        controller: p(99),
        source: None,
    };
    let r = run_restart_game(&mut host, &call, &mut ChoiceContext::auto_default());
    assert!(matches!(
        r,
        Err(Interrupt::Error(ChoiceError::Procedure(_)))
    ));
    assert!(host.log.is_empty());
}

fn control(
    control: &mut PlayerControl,
    v: Value,
    controller: u64,
) -> Result<NativeOutput, Interrupt> {
    let key = NativeKey::new(CONTROL_PLAYER_ID, 1);
    let ps = params(v);
    let call = NativeCall {
        key: &key,
        params: &ps,
        controller: p(controller),
        source: None,
    };
    run_control_player(control, &[p(1), p(2), p(3)], &call)
}

#[test]
fn req_dsl_015_req_turn_003_control_player_last_effect_wins() {
    // REQ-TURN-003, CR 724.1 (the controlled player's next turn), CR 724.1a (the last created
    // works).
    let mut pc = PlayerControl::new();
    assert!(
        control(&mut pc, json!({"player": 2}), 1)
            .unwrap()
            .bus
            .is_empty()
    );
    assert_eq!(pc.pending_controller(p(2)), Some(p(1)));
    control(&mut pc, json!({"player": 2}), 3).unwrap();
    assert_eq!(pc.pending_controller(p(2)), Some(p(3)));
    pc.begin_turn(p(2));
    assert_eq!(pc.controller_of(p(2)), p(3));
    // Self-control is accepted (PlayerControl handles it).
    control(&mut pc, json!({"player": 1}), 1).unwrap();
    assert_eq!(pc.pending_controller(p(1)), Some(p(1)));
}

#[test]
fn req_dsl_015_control_player_rejects_every_bad_params_shape() {
    // REQ-DSL-015, R12: exactly {"player": non-negative integer that fits u64, a player}.
    let base = {
        let mut pc = PlayerControl::new();
        control(&mut pc, json!({"player": 3}), 1).unwrap();
        pc
    };
    for v in [
        json!({}),
        json!({"who": 2}),
        json!({"player": 2, "extra": 1}),
        json!({"player": 2.0}),
        json!({"player": 2.5}),
        json!({"player": -2}),
        json!({"player": "2"}),
        json!({"player": null}),
        json!({"player": [2]}),
        json!({"player": {"id": 2}}),
        json!({"player": true}),
        serde_json::from_str::<Value>(r#"{"player": 18446744073709551616}"#).unwrap(),
        json!({"player": 99}),
        json!({"player": 0}),
    ] {
        let mut pc = base.clone();
        let text = procedure_text(control(&mut pc, v.clone(), 1));
        assert!(text.contains("native.turn.control_player@1"), "{v}: {text}");
        assert_eq!(pc, base, "{v}: unchanged");
    }
}

#[test]
fn req_dsl_015_registered_wrappers_use_the_host_seams() {
    // REQ-DSL-015, REQ-TURN-003: the registered natives reach the procedures through the
    // NativeHost seams; the controller is the restarter (CR 728.1a).
    let r = NativeRegistry::builtin();
    let mut host = Host::new();
    host.control = Some(PlayerControl::new());
    host.restart = Some(RHost::new(2));
    let mut ast = NativeEffectAST::new(CONTROL_PLAYER_ID, 1);
    ast.params.insert("player".to_owned(), json!(1));
    let report = r
        .invoke(
            &mut host,
            &ast,
            p(2),
            None,
            &mut ChoiceContext::auto_default(),
        )
        .unwrap();
    assert!(report.output.bus.is_empty());
    assert_eq!(
        host.control.as_ref().unwrap().pending_controller(p(1)),
        Some(p(2))
    );
    let report = r
        .invoke(
            &mut host,
            &NativeEffectAST::new(RESTART_GAME_ID, 1),
            p(2),
            None,
            &mut ChoiceContext::auto_default(),
        )
        .unwrap();
    assert!(report.output.bus.is_empty());
    let log = &host.restart.as_ref().unwrap().log;
    assert_eq!(log.first().map(String::as_str), Some("end"));
    assert!(log.contains(&"starting 2".to_owned()), "{log:?}");
    assert_eq!(log.last().map(String::as_str), Some("finish"));
    assert!(host.emitted.is_empty());
    // A player not in the host's game is refused through the wrapper too.
    let mut ast = NativeEffectAST::new(CONTROL_PLAYER_ID, 1);
    ast.params.insert("player".to_owned(), json!(7));
    assert!(
        r.invoke(
            &mut host,
            &ast,
            p(2),
            None,
            &mut ChoiceContext::auto_default()
        )
        .is_err()
    );
}

#[test]
fn req_dsl_015_registered_wrappers_fail_without_seams() {
    // REQ-DSL-015: a host without the seam fails clearly, naming the key and the seam.
    let r = NativeRegistry::builtin();
    let mut ast = NativeEffectAST::new(CONTROL_PLAYER_ID, 1);
    ast.params.insert("player".to_owned(), json!(1));
    for host in [
        &mut BareHost(Host::new()) as &mut dyn super::NativeHost,
        &mut Host::new(),
    ] {
        let text = procedure_text(
            r.invoke(host, &ast, p(2), None, &mut ChoiceContext::auto_default())
                .map(|rep| rep.output),
        );
        assert!(text.contains("native.turn.control_player@1"), "{text}");
        assert!(text.contains("player control"), "{text}");
        let text = procedure_text(
            r.invoke(
                host,
                &NativeEffectAST::new(RESTART_GAME_ID, 1),
                p(2),
                None,
                &mut ChoiceContext::auto_default(),
            )
            .map(|rep| rep.output),
        );
        assert!(text.contains("native.turn.restart_game@1"), "{text}");
        assert!(text.contains("restart host"), "{text}");
    }
}
