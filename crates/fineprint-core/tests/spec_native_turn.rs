// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Spec tests for the first two registered natives, restart game and control player
//! (REQ-DSL-015, REQ-TURN-003; CR 724.1, CR 724.1a, CR 728.1, CR 728.1a, CR 728.4).
//! Black-box: written from the work-item brief only. The restart runs against the recording
//! `RFake` of `spec_turn_control_support.rs`, the control native against a plain
//! `PlayerControl`, and the registered wrappers against [`Combo`] with or without the seams.
//! No card is named (R5).

mod spec_native_support;

use std::collections::BTreeMap;

use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_core::choice::{
    ChoiceContext, ChoiceError, ChoiceResponse, ChoiceSession, Interrupt, PendingChoiceRequest,
    Status,
};
use fineprint_core::native::{
    CONTROL_PLAYER_ID, NativeCall, NativeHost, NativeKey, NativeOutput, NativeRecord,
    NativeRegistry, RESTART_GAME_ID, run_control_player, run_restart_game,
};
use fineprint_core::turn::{PlayerControl, restart_game};
use serde_json::{Value, json};
use spec_native_support::tc::start::{Policy, card};
use spec_native_support::tc::{RFake, pid};
use spec_native_support::*;

fn keep(req: &PendingChoiceRequest) -> ChoiceResponse {
    Policy::keep_all().answer(req)
}

/// A two-player game in progress, as the restart spec tests build it.
fn mid_game() -> RFake {
    let mut h = RFake::new(2, 10);
    h.m.starting = Some(P1);
    for p in [1u64, 2] {
        let lib: Vec<ObjectId> = (5..=10).map(|i| card(p, i)).collect();
        h.m.libs.insert(pid(p), lib);
        h.m.hands.insert(pid(p), vec![card(p, 1), card(p, 2)]);
    }
    h
}

fn restart_key() -> NativeKey {
    key(RESTART_GAME_ID, 1)
}

fn control_key() -> NativeKey {
    key(CONTROL_PLAYER_ID, 1)
}

type Run = Result<NativeOutput, Interrupt>;

/// `run_restart_game` over `host` for `controller` with `params`, driven to completion.
fn run_restart(
    host: RFake,
    controller: PlayerId,
    params: BTreeMap<String, Value>,
) -> Result<(RFake, Result<NativeOutput, ChoiceError>), ChoiceError> {
    let k = restart_key();
    tc::run_session(
        host,
        move |h: &mut RFake, c: &mut ChoiceContext<'_>| {
            let call = NativeCall {
                key: &k,
                params: &params,
                controller,
                source: None,
            };
            match run_restart_game(h, &call, c) {
                Ok(o) => Ok(Ok(o)),
                Err(Interrupt::Error(e)) => Ok(Err(e)),
                Err(p @ Interrupt::Pending(_)) => Err(p),
            }
        },
        keep,
    )
}

/// The free function `restart_game` on an identical double.
fn run_direct(
    host: RFake,
    controller: PlayerId,
) -> Result<(RFake, Result<(), ChoiceError>), ChoiceError> {
    tc::run_session(
        host,
        move |h: &mut RFake, c: &mut ChoiceContext<'_>| match restart_game(h, controller, c) {
            Ok(_) => Ok(Ok(())),
            Err(Interrupt::Error(e)) => Ok(Err(e)),
            Err(p @ Interrupt::Pending(_)) => Err(p),
        },
        keep,
    )
}

fn control_call<'a>(
    k: &'a NativeKey,
    params: &'a BTreeMap<String, Value>,
    controller: PlayerId,
) -> NativeCall<'a> {
    NativeCall {
        key: k,
        params,
        controller,
        source: None,
    }
}

fn params_of(v: Value) -> BTreeMap<String, Value> {
    match v {
        Value::Object(m) => m.into_iter().collect(),
        other => panic!("not an object: {other}"),
    }
}

fn is_procedure_error(r: &Run) -> bool {
    matches!(r, Err(Interrupt::Error(ChoiceError::Procedure(_))))
}

fn control(
    c: &mut PlayerControl,
    players: &[PlayerId],
    controller: PlayerId,
    params: &BTreeMap<String, Value>,
) -> Run {
    let k = control_key();
    run_control_player(c, players, &control_call(&k, params, controller))
}

// ---------------------------------------------------------------------------------------------
// restart game
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-015, REQ-TURN-003, CR 728.1, CR 728.1a, CR 728.4: the native makes exactly the host
/// calls `restart_game` makes for the same controller; the new game's starting player is the
/// controller; the bus is empty.
#[test]
fn req_turn_003_restart_native_matches_restart_game_cr_728() {
    for controller in [P1, P2] {
        let (direct, direct_out) = run_direct(mid_game(), controller).expect("direct runs");
        direct_out.expect("restart_game succeeds");
        let (native, out) = run_restart(mid_game(), controller, BTreeMap::new()).expect("runs");
        let out = out.expect("the native succeeds");
        assert!(out.bus.is_empty(), "a restart emits nothing itself");
        assert_eq!(native.calls(), direct.calls(), "controller {controller:?}");
        assert_eq!(native.state_hash(), direct.state_hash());
        // CR 728.1a: the controller of the ability starts the new game.
        assert_eq!(native.m.starting, Some(controller));
        assert!(
            native
                .calls()
                .contains(&format!("start:{}", controller.get()))
        );
        // CR 728.1: the game ended without a result first; CR 728.4: finishing came last.
        assert_eq!(native.calls().first().map(String::as_str), Some("end_game"));
        assert_eq!(native.calls().last().map(String::as_str), Some("finish"));
    }
    // The two controllers differ in their calls (the controller is really used).
    let (a, _) = run_restart(mid_game(), P1, BTreeMap::new()).expect("runs");
    let (b, _) = run_restart(mid_game(), P2, BTreeMap::new()).expect("runs");
    assert_ne!(a.calls(), b.calls());
}

use fineprint_core::txn::Transactional;

/// REQ-DSL-015: non-empty params are an error and the host is not called at all.
#[test]
fn req_dsl_015_restart_native_rejects_params_with_no_host_call() {
    for params in [
        json!({"x": 1}),
        json!({"player": 1}),
        json!({"a": null}),
        json!({"a": {}}),
    ] {
        let host = mid_game();
        assert!(host.calls().is_empty());
        let (after, out) = run_restart(host, P1, params_of(params.clone())).expect("runs");
        assert!(
            matches!(out, Err(ChoiceError::Procedure(_))),
            "{params}: {out:?}"
        );
        assert!(
            after.calls().is_empty(),
            "{params}: zero recorded host calls"
        );
        assert_eq!(after.m.starting, Some(P1));
    }
}

/// REQ-DSL-015, REQ-TURN-003, CR 728.1a: a controller who is not a player is an error exactly as
/// `restart_game` reports it, with no host call.
#[test]
fn req_turn_003_restart_native_controller_not_a_player_cr_728_1a() {
    let (direct, direct_out) = run_direct(mid_game(), P3).expect("direct runs");
    let direct_err = direct_out.expect_err("restart_game rejects it");
    assert!(direct.calls().is_empty());
    let (native, out) = run_restart(mid_game(), P3, BTreeMap::new()).expect("runs");
    assert_eq!(out.expect_err("the native rejects it"), direct_err);
    assert!(native.calls().is_empty());
}

/// REQ-DSL-015, REQ-NET-003: a question asked while restarting (the game start asks the
/// players) propagates as the same pending request `restart_game` publishes, and the answered
/// run equals the direct one.
#[test]
fn req_dsl_015_restart_native_pending_propagates_unchanged() {
    let k = restart_key();
    let params = BTreeMap::new();
    let native_proc = |h: &mut RFake, c: &mut ChoiceContext<'_>| {
        let call = control_call(&k, &params, P1);
        match run_restart_game(h, &call, c) {
            Ok(o) => Ok(Ok(o)),
            Err(Interrupt::Error(e)) => Ok(Err(e)),
            Err(p @ Interrupt::Pending(_)) => Err(p),
        }
    };
    let direct_proc = |h: &mut RFake, c: &mut ChoiceContext<'_>| match restart_game(h, P1, c) {
        Ok(_) => Ok(Ok(NativeOutput::default())),
        Err(Interrupt::Error(e)) => Ok(Err(e)),
        Err(p @ Interrupt::Pending(_)) => Err(p),
    };
    let mut a = ChoiceSession::start(mid_game(), native_proc).expect("starts");
    let mut b = ChoiceSession::start(mid_game(), direct_proc).expect("starts");
    let mut asked = 0usize;
    loop {
        assert_eq!(a.pending(), b.pending(), "request #{asked}");
        let Some(req) = a.pending().cloned() else {
            break;
        };
        asked += 1;
        assert!(asked < 200, "too many requests");
        let answer = keep(&req);
        a.submit(req.request_id, answer.clone()).expect("accepted");
        b.submit(req.request_id, answer).expect("accepted");
    }
    assert_eq!(a.state_hash(), b.state_hash());
    assert!(
        asked > 0,
        "the game start asks the players (mulligan decisions)"
    );
    match a.status() {
        Status::Done { output, .. } => assert!(output.is_ok()),
        Status::Pending(_) => panic!("still pending"),
    }
}

// ---------------------------------------------------------------------------------------------
// control player
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-015, REQ-TURN-003, CR 724.1: `{"player": 2}` with controller 1 makes player 1 the
/// pending controller of player 2's next turn; nothing is emitted.
#[test]
fn req_turn_003_control_native_sets_the_pending_controller_cr_724_1() {
    let mut c = PlayerControl::new();
    let out = control(&mut c, &[P1, P2, P3], P1, &params_of(json!({"player": 2}))).expect("ok");
    assert!(out.bus.is_empty());
    assert_eq!(c.pending_controller(P2), Some(P1));
    // It applies to the next turn the controlled player takes (CR 724.1).
    assert_eq!(c.controller_of(P2), P2, "not yet");
    assert_eq!(c.pending_controller(P1), None);
    assert_eq!(c.pending_controller(P3), None);
    c.begin_turn(P3);
    assert_eq!(c.pending_controller(P2), Some(P1));
    c.begin_turn(P2);
    assert_eq!(c.controller_of(P2), P1);
    assert_eq!(c.pending_controller(P2), None);
}

/// REQ-DSL-015, REQ-TURN-003, CR 724.1a: a second effect on the same player overwrites the
/// first; the last created wins, whatever the controllers.
#[test]
fn req_turn_003_control_native_last_effect_wins_cr_724_1a() {
    let params = params_of(json!({"player": 2}));
    let mut c = PlayerControl::new();
    control(&mut c, &[P1, P2, P3], P1, &params).expect("first");
    control(&mut c, &[P1, P2, P3], P3, &params).expect("second");
    assert_eq!(c.pending_controller(P2), Some(P3));
    c.begin_turn(P2);
    assert_eq!(c.controller_of(P2), P3);
    // The other order gives the other result (failing twin).
    let mut c = PlayerControl::new();
    control(&mut c, &[P1, P2, P3], P3, &params).expect("first");
    control(&mut c, &[P1, P2, P3], P1, &params).expect("second");
    assert_eq!(c.pending_controller(P2), Some(P1));
}

/// REQ-DSL-015, CR 724.1: effects on different players are independent.
#[test]
fn req_turn_003_control_native_different_players_are_independent_cr_724_1() {
    let mut c = PlayerControl::new();
    control(&mut c, &[P1, P2, P3], P1, &params_of(json!({"player": 2}))).expect("first");
    control(&mut c, &[P1, P2, P3], P2, &params_of(json!({"player": 3}))).expect("second");
    assert_eq!(c.pending_controller(P2), Some(P1));
    assert_eq!(c.pending_controller(P3), Some(P2));
}

/// REQ-DSL-015: a player outside the slice is an error and the control state is unchanged.
#[test]
fn req_dsl_015_control_native_unknown_player_changes_nothing() {
    let mut c = PlayerControl::new();
    control(&mut c, &[P1, P2], P1, &params_of(json!({"player": 2}))).expect("setup");
    let before = c.clone();
    for p in [3u64, 0, 9, u64::MAX] {
        let r = control(&mut c, &[P1, P2], P1, &params_of(json!({ "player": p })));
        assert!(is_procedure_error(&r), "player {p}: {r:?}");
        assert_eq!(c, before, "player {p}: unchanged");
    }
    // An empty player list knows nobody.
    let r = control(&mut c, &[], P1, &params_of(json!({"player": 1})));
    assert!(is_procedure_error(&r));
    assert_eq!(c, before);
}

/// REQ-DSL-015, R12: every bad params shape is a `Procedure` error and leaves the state
/// unchanged: missing or unknown member, float, negative, string, beyond u64, other JSON types.
#[test]
fn req_dsl_015_control_native_bad_params_change_nothing() {
    let before = PlayerControl::new();
    let bad: Vec<(&str, BTreeMap<String, Value>)> = vec![
        ("missing member", BTreeMap::new()),
        ("other member", params_of(json!({"target": 2}))),
        ("extra member", params_of(json!({"player": 2, "extra": 1}))),
        ("negative", params_of(json!({"player": -1}))),
        ("string", params_of(json!({"player": "2"}))),
        ("null", params_of(json!({"player": null}))),
        ("bool", params_of(json!({"player": true}))),
        ("array", params_of(json!({"player": [2]}))),
        ("object", params_of(json!({"player": {"id": 2}}))),
        (
            "float with fraction",
            params_of(serde_json::from_str(r#"{"player": 1.5}"#).expect("json")),
        ),
        (
            "float spelled integral",
            params_of(serde_json::from_str(r#"{"player": 2.0}"#).expect("json")),
        ),
        (
            "beyond u64",
            params_of(serde_json::from_str(r#"{"player": 18446744073709551616}"#).expect("json")),
        ),
        (
            "exponent",
            params_of(serde_json::from_str(r#"{"player": 2e0}"#).expect("json")),
        ),
    ];
    for (why, params) in bad {
        let mut c = before.clone();
        let r = control(&mut c, &[P1, P2, P3], P1, &params);
        assert!(is_procedure_error(&r), "{why}: {r:?}");
        assert_eq!(c, before, "{why}: unchanged");
    }
    // The good shape works on the same players (failing twin).
    let mut c = before.clone();
    control(&mut c, &[P1, P2, P3], P1, &params_of(json!({"player": 2}))).expect("ok");
    assert_ne!(c, before);
}

/// REQ-DSL-015, CR 724.1: controlling yourself is accepted without error, and you are not
/// controlled once your turn begins (as the #50 tests assert).
#[test]
fn req_turn_003_control_native_self_control_is_accepted_cr_724_1() {
    let mut c = PlayerControl::new();
    let r = control(&mut c, &[P1, P2], P1, &params_of(json!({"player": 1})));
    assert!(r.is_ok(), "{r:?}");
    c.begin_turn(P1);
    assert!(!c.is_controlled(P1));
    assert_eq!(c.controller_of(P1), P1);
}

// ---------------------------------------------------------------------------------------------
// through the registry
// ---------------------------------------------------------------------------------------------

fn run_builtin<S: NativeHost + Transactional + Clone>(
    base: S,
    call: &fineprint_dsl::effect::NativeEffectAST,
    controller: PlayerId,
) -> (S, Inv) {
    let r = NativeRegistry::builtin();
    tc::run_session(base, invoke_proc::<S>(&r, call, controller, None), defaults)
        .expect("the session runs")
}

fn call_of(id: &str, params: Value) -> fineprint_dsl::effect::NativeEffectAST {
    let mut c = ast(id, 1);
    c.params = params_of(params);
    c
}

fn assert_names_key(out: &Inv, id: &str) {
    match out {
        Err(ChoiceError::Procedure(t)) => {
            assert!(t.contains(&format!("{id}@1")), "{t:?} must name {id}@1")
        }
        other => panic!("expected a Procedure error naming {id}@1, got {other:?}"),
    }
}

/// REQ-DSL-015: the registered wrappers fail, naming the key, when the host lacks the seam
/// they need, and leave the host untouched.
#[test]
fn req_dsl_015_builtin_wrappers_fail_without_the_seams() {
    let base = Combo::bare();
    let before = base.state_hash();
    let (after, out) = run_builtin(
        base.clone(),
        &call_of(CONTROL_PLAYER_ID, json!({"player": 2})),
        P1,
    );
    assert_names_key(&out, CONTROL_PLAYER_ID);
    assert_eq!(after.state_hash(), before);
    let (after, out) = run_builtin(base.clone(), &call_of(RESTART_GAME_ID, json!({})), P1);
    assert_names_key(&out, RESTART_GAME_ID);
    assert_eq!(after.state_hash(), before);
    // The plain `Host` (default seams) fails the same way.
    let host = Host::new();
    let (after, out) = run_builtin(
        host.clone(),
        &call_of(CONTROL_PLAYER_ID, json!({"player": 2})),
        P1,
    );
    assert_names_key(&out, CONTROL_PLAYER_ID);
    assert_eq!(after.hash(), host.hash());
    let (after, out) = run_builtin(host.clone(), &call_of(RESTART_GAME_ID, json!({})), P1);
    assert_names_key(&out, RESTART_GAME_ID);
    assert_eq!(after.hash(), host.hash());
}

/// REQ-DSL-015: each wrapper needs only its own seam: control works with only the control seam,
/// restart with only the restart seam.
#[test]
fn req_dsl_015_builtin_wrappers_need_only_their_own_seam() {
    let mut only_control = Combo::bare();
    only_control.with_control = true;
    let (after, out) = run_builtin(
        only_control.clone(),
        &call_of(CONTROL_PLAYER_ID, json!({"player": 2})),
        P1,
    );
    out.expect("control works");
    assert_eq!(after.control.pending_controller(P2), Some(P1));
    let (_, out) = run_builtin(only_control, &call_of(RESTART_GAME_ID, json!({})), P1);
    assert_names_key(&out, RESTART_GAME_ID);

    let mut only_restart = Combo::bare();
    only_restart.with_restart = true;
    only_restart.rfake = mid_game();
    let (after, out) = run_restart_via(only_restart.clone(), P2);
    out.expect("restart works");
    assert_eq!(after.rfake.m.starting, Some(P2));
    let (after, out) = run_builtin(
        only_restart.clone(),
        &call_of(CONTROL_PLAYER_ID, json!({"player": 2})),
        P1,
    );
    assert_names_key(&out, CONTROL_PLAYER_ID);
    assert_eq!(after.control, PlayerControl::new());
}

fn run_restart_via(base: Combo, controller: PlayerId) -> (Combo, Inv) {
    let r = NativeRegistry::builtin();
    let call = call_of(RESTART_GAME_ID, json!({}));
    tc::run_session(
        base,
        invoke_proc::<Combo>(&r, &call, controller, None),
        keep,
    )
    .expect("the session runs")
}

/// REQ-DSL-015, REQ-TURN-003, CR 724.1, CR 724.1a: with the seams, the registered control native
/// behaves as the free function; the player list is the host's players; the record is the
/// call's.
#[test]
fn req_turn_003_builtin_control_with_seams_behaves_as_the_function_cr_724_1() {
    let call = call_of(CONTROL_PLAYER_ID, json!({"player": 2}));
    let (after, out) = run_builtin(Combo::new(), &call, P1);
    let report = out.expect("succeeds");
    assert_eq!(after.control.pending_controller(P2), Some(P1));
    assert!(report.output.bus.is_empty());
    assert_eq!(report.record, NativeRecord::from_ast(&call));
    assert_eq!(report.record.key, control_key());
    // The same on a plain control, through the free function.
    let mut plain = PlayerControl::new();
    control(&mut plain, &[P1, P2], P1, &params_of(json!({"player": 2}))).expect("ok");
    assert_eq!(after.control, plain);
    // A player the host does not have: error, no change.
    let (after2, out) = run_builtin(
        Combo::new(),
        &call_of(CONTROL_PLAYER_ID, json!({"player": 3})),
        P1,
    );
    assert!(matches!(out, Err(ChoiceError::Procedure(_))), "{out:?}");
    assert_eq!(after2.control, PlayerControl::new());
    // Bad params through the registry: error, no change.
    for params in [
        json!({}),
        json!({"player": "2"}),
        json!({"player": 2, "x": 1}),
    ] {
        let (after3, out) = run_builtin(Combo::new(), &call_of(CONTROL_PLAYER_ID, params), P1);
        assert!(matches!(out, Err(ChoiceError::Procedure(_))), "{out:?}");
        assert_eq!(after3.control, PlayerControl::new());
    }
}

/// REQ-DSL-015, REQ-TURN-003, CR 724.1a: through the registry, the second control effect on a
/// player replaces the first (three players, so the second controller is a third player).
#[test]
fn req_turn_003_builtin_control_last_wins_through_the_registry_cr_724_1a() {
    let call = call_of(CONTROL_PLAYER_ID, json!({"player": 2}));
    let mut base = Combo::new();
    base.host = Host::three(P1);
    let (after, out) = run_builtin(base, &call, P1);
    out.expect("first");
    assert_eq!(after.control.pending_controller(P2), Some(P1));
    let (after, out) = run_builtin(after, &call, P3);
    out.expect("second, other controller");
    assert_eq!(after.control.pending_controller(P2), Some(P3));
    // Player 3 exists only in the three-player host.
    let (_, out) = run_builtin(
        Combo::new(),
        &call_of(CONTROL_PLAYER_ID, json!({"player": 3})),
        P1,
    );
    assert!(matches!(out, Err(ChoiceError::Procedure(_))), "{out:?}");
}

/// REQ-DSL-015, REQ-TURN-003, CR 728.1a: with the seam, the registered restart native behaves as
/// the free function `restart_game`.
#[test]
fn req_turn_003_builtin_restart_with_seam_behaves_as_the_function_cr_728_1a() {
    for controller in [P1, P2] {
        let mut combo = Combo::new();
        combo.rfake = mid_game();
        let (after, out) = run_restart_via(combo, controller);
        let report = out.expect("succeeds");
        let (direct, direct_out) = run_direct(mid_game(), controller).expect("direct");
        direct_out.expect("direct succeeds");
        assert_eq!(after.rfake.calls(), direct.calls());
        assert_eq!(after.rfake.m.starting, Some(controller));
        assert!(report.output.bus.is_empty());
        assert_eq!(report.record.key, restart_key());
        assert_eq!(
            report.record,
            NativeRecord::from_ast(&call_of(RESTART_GAME_ID, json!({})))
        );
    }
    // Params are rejected through the wrapper too, with no restart call.
    let mut combo = Combo::new();
    combo.rfake = mid_game();
    let r = NativeRegistry::builtin();
    let call = call_of(RESTART_GAME_ID, json!({"x": 1}));
    let (after, out) =
        tc::run_session(combo, invoke_proc::<Combo>(&r, &call, P1, None), keep).expect("runs");
    assert!(matches!(out, Err(ChoiceError::Procedure(_))), "{out:?}");
    assert!(after.rfake.calls().is_empty());
}
