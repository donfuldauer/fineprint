// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Unit tests of `NativeRegistry::invoke` (REQ-DSL-015, REQ-EVENT-001: "Native effects' events
// pass through the replacement bus"; CR 614.1). The host's `emit` runs the real
// `replacement::process_batch`. Test natives are registered in the tests (neutral ids).

use fineprint_base::ids::{EffectId, ObjectId};
use fineprint_dsl::choice::{ChoiceKind, ChoiceSpec};
use fineprint_dsl::effect::NativeEffectAST;
use fineprint_dsl::expr::{PlayerSelectorAST, ReferenceAST};
use serde_json::json;

use super::test_host::{Host, p};
use super::{
    NativeCall, NativeDeclaration, NativeHost, NativeKey, NativeOutput, NativeRecord,
    NativeRegistry, NativeReport, NativeSpec,
};
use crate::choice::{
    ChoiceContext, ChoiceError, ChoiceReason, ChoiceResponse, ChoiceSession, Generated, Interrupt,
    ResolvedCandidates, ResolvedChoice, Status, generate_request,
};
use crate::events::{EventBatch, GameEvent};
use crate::replacement::{
    Action, AmountOp, BusEventKind, EventMatcher, Modification, ReplacementEffect,
};

/// The controller gains 3 life, through one `emit`.
fn gain_three(
    host: &mut dyn NativeHost,
    call: &NativeCall<'_>,
    choices: &mut ChoiceContext<'_>,
) -> Result<NativeOutput, Interrupt> {
    let batch = EventBatch::from_events(vec![GameEvent::LifeChange {
        player: call.controller,
        delta: 3,
    }]);
    let report = host.emit(choices, batch)?;
    Ok(NativeOutput { bus: vec![report] })
}

/// Asks the controller yes/no first (before any change); on yes, gains 3 life.
fn ask_then_gain(
    host: &mut dyn NativeHost,
    call: &NativeCall<'_>,
    choices: &mut ChoiceContext<'_>,
) -> Result<NativeOutput, Interrupt> {
    let spec = ChoiceSpec::new(
        PlayerSelectorAST::Ref(ReferenceAST::Controller),
        ChoiceKind::YesNo,
    );
    let resolved = ResolvedChoice {
        chooser: call.controller,
        candidates: ResolvedCandidates::None,
        min: 1,
        max: 1,
        reveal_to: Vec::new(),
        division: None,
        default: None,
        reason: ChoiceReason {
            cr: "CR 608.2d".to_owned(),
            source: call.source,
        },
    };
    let Generated::Ask(request) = generate_request(choices.next_request_id(), &spec, resolved)?
    else {
        return Err(Interrupt::Error(ChoiceError::Procedure(
            "expected an ask".to_owned(),
        )));
    };
    if choices.ask(request)? == ChoiceResponse::Yes {
        gain_three(host, call, choices)
    } else {
        Ok(NativeOutput::default())
    }
}

/// Fails with a text that shows the call it received.
fn echo_call(
    _host: &mut dyn NativeHost,
    call: &NativeCall<'_>,
    _choices: &mut ChoiceContext<'_>,
) -> Result<NativeOutput, Interrupt> {
    Err(Interrupt::Error(ChoiceError::Procedure(format!(
        "{} {:?} {} {:?}",
        call.key,
        call.params,
        call.controller.get(),
        call.source
    ))))
}

fn registry() -> NativeRegistry {
    let mut r = NativeRegistry::builtin();
    for (id, f) in [
        ("native.test.gain_three", gain_three as super::NativeFn),
        ("native.test.ask_then_gain", ask_then_gain),
        ("native.test.echo_call", echo_call),
    ] {
        r.register(NativeSpec::new(
            NativeKey::new(id, 1),
            NativeDeclaration::default(),
            f,
        ))
        .unwrap();
    }
    r
}

fn doubler() -> ReplacementEffect {
    ReplacementEffect::new(
        EffectId::new(1),
        EventMatcher::new(BusEventKind::LifeChange),
        Action::Modify(Modification::Amount(AmountOp::Mul(2))),
    )
}

#[test]
fn req_dsl_015_req_event_001_native_events_pass_through_the_replacement_bus() {
    // REQ-DSL-015, REQ-EVENT-001, CR 614.1: the native's event is seen and modified by a
    // replacement effect; emit is called exactly once and its report is the output.
    let r = registry();
    let mut host = Host::new();
    host.add(doubler());
    let mut ast = NativeEffectAST::new("native.test.gain_three", 1);
    ast.params.insert("ignored".to_owned(), json!(1));
    let mut choices = ChoiceContext::auto_default();
    let report = r
        .invoke(&mut host, &ast, p(1), Some(ObjectId::new(9)), &mut choices)
        .unwrap();
    assert_eq!(host.emitted.len(), 1);
    assert_eq!(host.life(1), 26, "3 doubled by the replacement");
    assert_eq!(host.life(2), 20);
    assert_eq!(report.output.bus.len(), 1);
    assert_eq!(report.output.bus[0].applications, vec![EffectId::new(1)]);
    assert_eq!(report.record, NativeRecord::from_ast(&ast));
    assert_eq!(
        report.record.key,
        NativeKey::new("native.test.gain_three", 1)
    );
    assert_eq!(report.record.params, ast.params);
}

#[test]
fn req_dsl_015_unknown_key_is_a_procedure_error() {
    // REQ-DSL-015: invoke rejects an unknown id@version, an undeclared claim, before any call.
    let r = registry();
    let mut host = Host::new();
    let mut choices = ChoiceContext::auto_default();
    let err = r
        .invoke(
            &mut host,
            &NativeEffectAST::new("native.test.gain_three", 2),
            p(1),
            None,
            &mut choices,
        )
        .unwrap_err();
    let Interrupt::Error(ChoiceError::Procedure(text)) = err else {
        panic!("{err:?}");
    };
    assert_eq!(text, "unknown native effect native.test.gain_three@2");
    let mut wide = NativeEffectAST::new("native.test.gain_three", 1);
    wide.layers = Some(vec![fineprint_dsl::ability::Layer::L1a]);
    assert!(matches!(
        r.invoke(&mut host, &wide, p(1), None, &mut choices),
        Err(Interrupt::Error(ChoiceError::Procedure(_)))
    ));
    assert!(host.emitted.is_empty());
}

#[test]
fn req_dsl_015_call_carries_key_params_controller_and_source() {
    // REQ-DSL-015: the native sees the registered key, the node's params, the controller and
    // the source; the native's own error propagates unchanged.
    let r = registry();
    let mut host = Host::new();
    let mut ast = NativeEffectAST::new("native.test.echo_call", 1);
    ast.params.insert("k".to_owned(), json!("v"));
    let err = r
        .invoke(
            &mut host,
            &ast,
            p(2),
            Some(ObjectId::new(5)),
            &mut ChoiceContext::auto_default(),
        )
        .unwrap_err();
    assert_eq!(
        err,
        Interrupt::Error(ChoiceError::Procedure(format!(
            "native.test.echo_call@1 {:?} 2 {:?}",
            ast.params,
            Some(ObjectId::new(5))
        )))
    );
}

#[test]
fn req_dsl_015_pending_propagates_and_the_run_replays() {
    // REQ-DSL-015 (ChoiceSession contract): the native's ask suspends the run unchanged; with
    // the answer recorded it re-runs from the base state and its event goes through the bus.
    let r = registry();
    let mut host = Host::new();
    host.add(doubler());
    let ast = NativeEffectAST::new("native.test.ask_then_gain", 1);
    let mut session = ChoiceSession::start(host, move |h: &mut Host, c| {
        r.invoke(h, &ast, p(1), None, c)
    })
    .unwrap();
    let Status::Pending(request) = session.status().clone() else {
        panic!("the native must ask");
    };
    assert_eq!(request.chooser, p(1));
    session
        .submit(request.request_id, ChoiceResponse::Yes)
        .unwrap();
    let Status::Done { state, output } = session.status() else {
        panic!("done after the answer");
    };
    let output: &NativeReport = output;
    assert_eq!(state.life(1), 26);
    assert_eq!(state.emitted.len(), 1);
    assert_eq!(output.output.bus.len(), 1);
}

#[test]
fn req_dsl_015_pending_is_returned_unchanged_by_invoke() {
    // REQ-DSL-015: invoke returns the native's Interrupt::Pending as is, and nothing changed.
    let r = registry();
    let base = Host::new();
    let ast = NativeEffectAST::new("native.test.ask_then_gain", 1);
    let session = ChoiceSession::start(base, move |h: &mut Host, c| {
        let out = r.invoke(h, &ast, p(1), None, c);
        assert!(matches!(out, Err(Interrupt::Pending(_))), "{out:?}");
        assert!(h.emitted.is_empty(), "asked before any change");
        out
    })
    .unwrap();
    assert!(matches!(session.status(), Status::Pending(_)));
}
