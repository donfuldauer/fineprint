// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Spec tests for `NativeRegistry::invoke` (REQ-DSL-015, REQ-EVENT-001, REQ-CORE-006; SRS §14.8
//! "emit every change through the event bus, so replacements and triggers still apply";
//! acceptance criterion "Native effects' events pass through the replacement bus").
//! Black-box: written from the work-item brief only. The host is the real-bus `Host` of
//! `spec_effects_support.rs`; every native here is a synthetic function (R5).

mod spec_native_support;

use fineprint_base::ids::ObjectId;
use fineprint_core::choice::{ChoiceError, ChoiceSession, RequestId, Status};
use fineprint_core::events::GameEvent;
use fineprint_core::native::{NativeFn, NativeKey, NativeRecord, NativeRegistry, NativeSpec};
use fineprint_core::replacement::{Action, BusEventKind};
use fineprint_dsl::ability::Layer;
use serde_json::json;
use spec_native_support::eff::{eid, fx, m};
use spec_native_support::*;

const GAIN: &str = "native.t.gain";

fn reg() -> NativeRegistry {
    let mut r = NativeRegistry::new();
    let table: [(&str, u32, NativeFn); 7] = [
        (GAIN, 1, n_gain),
        ("native.t.two", 1, n_two_batches),
        ("native.t.probe", 1, n_probe),
        ("native.t.noop", 1, n_noop),
        ("native.t.fail", 1, n_fail),
        ("native.t.emitfail", 1, n_emit_then_fail),
        ("native.t.ask", 1, n_ask_then_gain),
    ];
    for (id, v, f) in table {
        r.register(NativeSpec::new(key(id, v), empty_decl(), f))
            .expect("registers");
    }
    r
}

fn life_events(h: &Host) -> Vec<GameEvent> {
    h.emitted_events()
}

/// REQ-DSL-015, REQ-EVENT-001, acceptance "Native effects' events pass through the replacement
/// bus": the host's `emit` is reached exactly once with the native's batch; the report holds
/// that one `BusReport`; the record is the call's.
#[test]
fn req_dsl_015_invoke_goes_through_the_hosts_emit_once() {
    let base = Host::new();
    let call = ast(GAIN, 1);
    let (after, out) = invoke(&reg(), base.clone(), &call, P1, None);
    let report = out.expect("the native succeeds");
    assert_eq!(after.emitted.len(), 1, "emit reached exactly once");
    assert_eq!(after.reports.len(), 1);
    assert_eq!(
        life_events(&after),
        vec![GameEvent::LifeChange {
            player: P1,
            delta: 3
        }]
    );
    assert_eq!(report.output.bus, vec![after.reports[0].clone()]);
    assert_eq!(report.record, NativeRecord::from_ast(&call));
    assert_eq!(report.record.key, key(GAIN, 1));
    // The change took effect (nothing replaced it).
    assert_eq!(after.life(P1), eff_life() + 3);
    // Nothing was emitted before.
    assert!(base.emitted.is_empty());
}

fn eff_life() -> i64 {
    spec_native_support::eff::STARTING_LIFE
}

/// REQ-DSL-015, REQ-EVENT-001: every `emit` of the native is reported, in order.
#[test]
fn req_dsl_015_invoke_reports_each_emit_in_order() {
    let call = ast("native.t.two", 1);
    let (after, out) = invoke(&reg(), Host::new(), &call, P1, None);
    let report = out.expect("succeeds");
    assert_eq!(after.emitted.len(), 2);
    assert_eq!(report.output.bus.len(), 2);
    assert_eq!(report.output.bus, after.reports);
    assert_eq!(
        life_events(&after),
        vec![
            GameEvent::LifeChange {
                player: P1,
                delta: 1
            },
            GameEvent::LifeChange {
                player: P2,
                delta: 2
            },
        ]
    );
    assert_eq!(after.life(P1), eff_life() + 1);
    assert_eq!(after.life(P2), eff_life() + 2);
}

/// REQ-DSL-015, REQ-EVENT-001, acceptance "Native effects' events pass through the replacement
/// bus": a replacement effect registered in the host applies to the native's event: the change
/// is replaced, not bypassed. Failing twin: without the effect the change happens.
#[test]
fn req_dsl_015_invoke_event_is_replaced_by_a_registered_replacement() {
    let call = ast(GAIN, 1);
    let mut h = Host::new();
    h.register(fx(
        1,
        m(BusEventKind::LifeChange),
        Action::Instead(vec![GameEvent::LifeChange {
            player: P2,
            delta: 5,
        }]),
    ));
    let (after, out) = invoke(&reg(), h, &call, P1, None);
    let report = out.expect("succeeds");
    // The native asked for P1 +3 ...
    assert_eq!(
        life_events(&after),
        vec![GameEvent::LifeChange {
            player: P1,
            delta: 3
        }]
    );
    // ... the replacement applied, so P1 did not gain and P2 gained 5 instead.
    assert_eq!(after.applications(), vec![eid(1)]);
    assert_eq!(after.life(P1), eff_life());
    assert_eq!(after.life(P2), eff_life() + 5);
    assert_eq!(
        after.executed_events(),
        vec![GameEvent::LifeChange {
            player: P2,
            delta: 5
        }]
    );
    // The report carries the bus report that records the application.
    assert_eq!(report.output.bus.len(), 1);
    assert_eq!(report.output.bus[0].applications, vec![eid(1)]);

    // Failing twin: no effect registered, the change happens as asked.
    let (plain, out) = invoke(&reg(), Host::new(), &call, P1, None);
    let plain_report = out.expect("succeeds");
    assert_eq!(plain.life(P1), eff_life() + 3);
    assert!(plain.applications().is_empty());
    assert!(plain_report.output.bus[0].applications.is_empty());
}

/// REQ-DSL-015, REQ-EVENT-001: a replacement that skips the event also stops the native's
/// change; the native still reports the bus report.
#[test]
fn req_dsl_015_invoke_event_can_be_skipped_by_a_replacement() {
    let mut h = Host::new();
    h.register(fx(7, m(BusEventKind::LifeChange), Action::Skip));
    let (after, out) = invoke(&reg(), h, &ast(GAIN, 1), P1, None);
    let report = out.expect("succeeds");
    assert_eq!(after.life(P1), eff_life());
    assert_eq!(after.life(P2), eff_life());
    assert_eq!(after.applications(), vec![eid(7)]);
    assert_eq!(report.output.bus[0].applications, vec![eid(7)]);
    assert_eq!(after.emitted.len(), 1);
}

/// REQ-DSL-015: the call carries the controller, the source and the params to the native, and
/// the record keeps the params.
#[test]
fn req_dsl_015_invoke_passes_controller_source_and_params() {
    let mut call = ast("native.t.probe", 1);
    call.params.insert("n".to_string(), json!(7));
    let (after, out) = invoke(&reg(), Host::new(), &call, P2, Some(ObjectId::new(4)));
    let report = out.expect("succeeds");
    assert_eq!(
        life_events(&after),
        vec![GameEvent::LifeChange {
            player: P2,
            delta: 407
        }]
    );
    assert_eq!(report.record, NativeRecord::from_ast(&call));
    assert_eq!(report.record.params.get("n"), Some(&json!(7)));
    // No source: only the param.
    let (after, out) = invoke(&reg(), Host::new(), &call, P1, None);
    out.expect("succeeds");
    assert_eq!(
        life_events(&after),
        vec![GameEvent::LifeChange {
            player: P1,
            delta: 7
        }]
    );
}

/// REQ-DSL-015: the registered function of the exact `id@version` runs: two versions of one id
/// with different functions each run their own.
#[test]
fn req_dsl_015_invoke_runs_the_function_of_the_exact_version() {
    let mut r = NativeRegistry::new();
    r.register(NativeSpec::new(key("native.t.v", 1), empty_decl(), n_gain))
        .expect("v1");
    r.register(NativeSpec::new(
        key("native.t.v", 2),
        empty_decl(),
        n_two_batches,
    ))
    .expect("v2");
    let (a, out) = invoke(&r, Host::new(), &ast("native.t.v", 1), P1, None);
    assert_eq!(out.expect("v1").output.bus.len(), 1);
    assert_eq!(a.emitted.len(), 1);
    let (b, out) = invoke(&r, Host::new(), &ast("native.t.v", 2), P1, None);
    assert_eq!(out.expect("v2").output.bus.len(), 2);
    assert_eq!(b.emitted.len(), 2);
}

/// REQ-DSL-015: a native that returns an error: the error surfaces as the `Interrupt::Error`
/// and there is no report.
#[test]
fn req_dsl_015_invoke_native_error_surfaces_without_a_report() {
    let (after, out) = invoke(&reg(), Host::new(), &ast("native.t.fail", 1), P1, None);
    assert_eq!(out, Err(ChoiceError::Procedure(FAIL_TEXT.to_string())));
    assert!(after.emitted.is_empty());
    // A native that emitted before failing also reports nothing.
    let (_, out) = invoke(&reg(), Host::new(), &ast("native.t.emitfail", 1), P1, None);
    assert_eq!(out, Err(ChoiceError::Procedure(FAIL_TEXT.to_string())));
}

/// REQ-DSL-015: `invoke` returns the `Interrupt::Error` itself (not only through a session).
#[test]
fn req_dsl_015_invoke_returns_interrupt_error() {
    use fineprint_core::choice::Interrupt;
    let r = reg();
    let call = ast("native.t.fail", 1);
    let session = ChoiceSession::start(Host::new(), |h: &mut Host, c: &mut _| {
        Ok::<_, Interrupt>(r.invoke(h, &call, P1, None, c))
    })
    .expect("runs");
    match session.status() {
        Status::Done { output, .. } => assert_eq!(
            output,
            &Err(Interrupt::Error(ChoiceError::Procedure(
                FAIL_TEXT.to_string()
            )))
        ),
        Status::Pending(_) => panic!("unexpected request"),
    }
}

/// REQ-DSL-015, REQ-NET-003: `Interrupt::Pending` from inside the native propagates unchanged:
/// the session publishes the native's own request, nothing changes while it is pending, and
/// after the answer the invocation completes with its report. Replaying the answers reproduces
/// the same final state.
#[test]
fn req_dsl_015_invoke_pending_propagates_unchanged() {
    let r = reg();
    let call = ast("native.t.ask", 1);
    let base = Host::new();
    let base_hash = base.hash();
    let mut session = ChoiceSession::start(base.clone(), invoke_proc::<Host>(&r, &call, P1, None))
        .expect("starts");
    let mut expected = tc::request(P1, &[], false);
    expected.request_id = RequestId::new(0);
    assert_eq!(session.pending(), Some(&expected));
    // While pending, the visible state is the base state: nothing was emitted.
    assert_eq!(session.state_hash(), base_hash);
    assert_eq!(session.base().hash(), base_hash);
    let id = session.pending().expect("pending").request_id;
    session
        .submit(id, expected.default_on_timeout.clone())
        .expect("accepted");
    assert!(session.pending().is_none());
    let answers = session.answers().to_vec();
    let (state, output) = match session.status() {
        Status::Done { state, output } => (state.clone(), output.clone()),
        Status::Pending(_) => panic!("still pending"),
    };
    let report = output.expect("completes");
    assert_eq!(state.emitted.len(), 1);
    assert_eq!(report.output.bus, vec![state.reports[0].clone()]);
    assert_eq!(state.life(P1), eff_life() + 3);
    // Replay with the recorded answers gives the same state.
    let replayed = ChoiceSession::replay(base, invoke_proc::<Host>(&r, &call, P1, None), &answers)
        .expect("replays");
    assert_eq!(replayed.state_hash(), session.state_hash());
}

/// REQ-DSL-015, REQ-NET-003: an unknown key is a `Procedure` error `unknown native effect
/// id@version`, and the host double is untouched.
#[test]
fn req_dsl_015_invoke_unknown_key_is_a_procedure_error() {
    let base = Host::new();
    for (id, v) in [("native.t.nope", 1u32), (GAIN, 2), (GAIN, 4_294_967_295)] {
        let (after, out) = invoke(&reg(), base.clone(), &ast(id, v), P1, None);
        match out {
            Err(ChoiceError::Procedure(t)) => {
                assert!(t.starts_with("unknown native effect "), "{t}");
                assert!(t.contains(&format!("{id}@{v}")), "{t}");
            }
            other => panic!("expected a Procedure error, got {other:?}"),
        }
        assert_eq!(after.hash(), base.hash(), "the host is untouched");
        assert!(after.emitted.is_empty());
    }
}

/// REQ-DSL-015: `invoke` checks the declaration first: an over-claiming call fails and the
/// native does not run.
#[test]
fn req_dsl_015_invoke_checks_the_declaration_first() {
    let base = Host::new();
    let mut call = ast(GAIN, 1);
    call.layers = Some(vec![Layer::L4]);
    let (after, out) = invoke(&reg(), base.clone(), &call, P1, None);
    assert!(matches!(out, Err(ChoiceError::Procedure(_))), "{out:?}");
    assert!(after.emitted.is_empty());
    assert_eq!(after.hash(), base.hash());
    // With the layer declared by the registration, the same call runs.
    let mut r = NativeRegistry::new();
    r.register(NativeSpec::new(
        key(GAIN, 1),
        decl(&[Layer::L4], &[]),
        n_gain,
    ))
    .expect("registers");
    let (after, out) = invoke(&r, base, &call, P1, None);
    out.expect("runs");
    assert_eq!(after.emitted.len(), 1);
}

/// REQ-DSL-015, REQ-CORE-006: a native that does not call `emit` leaves the host unchanged,
/// and `invoke` records nothing in the host. Invoking twice from clones of one base gives equal
/// states and equal reports.
#[test]
fn req_dsl_015_invoke_without_emit_is_pure() {
    let mut base = Host::new();
    let ids = [base.add(
        fineprint_core::zones::ZoneKind::Battlefield,
        P1,
        eff::Card::Land,
    )];
    let _ = ids;
    let call = ast("native.t.noop", 1);
    let (a, ra) = invoke(&reg(), base.clone(), &call, P1, None);
    let (b, rb) = invoke(&reg(), base.clone(), &call, P1, None);
    assert_eq!(a.hash(), base.hash(), "no emit: nothing changed");
    assert_eq!(a.hash(), b.hash());
    assert_eq!(ra, rb);
    let report = ra.expect("succeeds");
    assert!(report.output.bus.is_empty());
    assert_eq!(report.record, NativeRecord::from_ast(&call));
    assert!(a.emitted.is_empty() && a.calls.is_empty() && a.random_calls.is_empty());
}

/// REQ-DSL-015, REQ-CORE-006: invoking an emitting native twice from clones of one base gives
/// equal states and equal reports; and a different base gives a different state.
#[test]
fn req_dsl_015_invoke_is_deterministic() {
    let call = ast(GAIN, 1);
    let base = Host::new();
    let (a, ra) = invoke(&reg(), base.clone(), &call, P1, None);
    let (b, rb) = invoke(&reg(), base.clone(), &call, P1, None);
    assert_eq!(a.hash(), b.hash());
    assert_eq!(ra, rb);
    assert_ne!(a.hash(), base.hash());
    // The invocation's record is a function of the call alone.
    let (_, rc) = invoke(&reg(), Host::with(3, P2, 99), &call, P1, None);
    assert_eq!(rc.expect("succeeds").record, ra.expect("succeeds").record);
}

/// REQ-DSL-015: `invoke` through the `NativeHost` default seams (no turn seams) on the plain
/// `Host`; a registered key that is not in the registry used is still unknown (registries are
/// independent values).
#[test]
fn req_dsl_015_invoke_uses_only_the_given_registry() {
    let (_, out) = invoke(&NativeRegistry::new(), Host::new(), &ast(GAIN, 1), P1, None);
    assert!(matches!(out, Err(ChoiceError::Procedure(_))));
    let (_, out) = invoke(&reg(), Host::new(), &ast(GAIN, 1), P1, None);
    assert!(out.is_ok());
    let k: NativeKey = key(GAIN, 1);
    assert!(reg().contains(&k));
}
