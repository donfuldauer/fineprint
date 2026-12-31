// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Unit tests of the control-flow family of effect instructions (REQ-DSL-010, REQ-DSL-011,
// REQ-EVENT-001, REQ-CORE-006): IF, FOR_EACH, REPEAT, REPEAT_WHILE, MAY, UNLESS, CHOOSE_MODE,
// VOTE and REMEMBER. The test host is continuous_tests.rs's `CHost` (real components, real
// `process_batch`) with the `FlowHost` seam implemented here: `execute_nested` records the op
// and its bindings and routes it to the real entry functions; `remember` records. Synthetic
// cards only (`test.*` names).

use std::cell::Cell;
use std::num::NonZeroU32;

use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_dsl::ability::{CostAST, EventSubject};
use fineprint_dsl::choice::{ChoiceCandidates, ChoiceKind, ChoiceSpec};
use fineprint_dsl::effect::{Instruction, InstructionMode, MemoryStore, RememberSource};
use fineprint_dsl::expr::{
    Cmp, ObjectSelectorAST, PlayerAttr, PlayerGroup, PlayerSelectorAST, PredicateAST, ReferenceAST,
    ValueExpressionAST,
};

use super::continuous_tests::{CHost, gain, nobody, sctx, truth};
use super::zones_tests::{all_players, controller, err_text, limit_text, lit, objs, other, p};
use super::*;
use crate::choice::{
    ChoiceContext, ChoiceError, ChoicePayload, ChoiceResponse, ChoiceSession, ChoiceType,
    Interrupt, PendingChoiceRequest, Status,
};
use crate::interp::{EvalContext, Referent};
use crate::txn::Transactional;

// ---------------------------------------------------------------------------------------------
// The FlowHost seam of the test host
// ---------------------------------------------------------------------------------------------

/// Whether `r` is the wrong-family refusal of `op` (any family).
fn is_wrong_family(r: &Result<(), Interrupt>, op: &str) -> bool {
    matches!(r, Err(Interrupt::Error(ChoiceError::Procedure(m)))
        if m.starts_with(&format!("wrong instruction family: {op} is not a ")))
}

/// Routes `ins` to the real entry functions, family by family; an entry that refuses the op
/// as another family's changes nothing, so the next one is tried.
fn route(
    h: &mut CHost,
    ch: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    ins: &Instruction,
) -> Result<(), Interrupt> {
    type Entry =
        fn(&mut CHost, &mut ChoiceContext<'_>, &EvalContext, &Instruction) -> Result<(), Interrupt>;
    let families: [Entry; 7] = [
        execute_flow_instruction::<CHost>,
        execute_continuous_instruction::<CHost>,
        execute_zone_instruction::<CHost>,
        execute_damage_instruction::<CHost>,
        execute_counter_instruction::<CHost>,
        execute_token_instruction::<CHost>,
        execute_state_instruction::<CHost>,
    ];
    let mut last = Ok(());
    for entry in families {
        last = entry(h, ch, ctx, ins);
        if !is_wrong_family(&last, ins.name()) {
            return last;
        }
    }
    last
}

thread_local! {
    /// How many nested instructions use up the budget of the host (SRS 12.1), if anything does.
    static BUDGET: Cell<usize> = const { Cell::new(usize::MAX) };
    /// How often the host was asked whether the budget is used up.
    static ASKED: Cell<usize> = const { Cell::new(0) };
}

impl FlowHost for CHost {
    fn card_names_of_type(&self, filter: &fineprint_dsl::expr::PredicateAST) -> Vec<String> {
        [
            ("Artifact", "Synthetic, Test's Instrument"),
            ("Land", "Sample"),
        ]
        .into_iter()
        .filter(|(kind, _)| fineprint_dsl::choice::face_fits(filter, &[(*kind).to_owned()], &[]))
        .map(|(_, name)| name.to_owned())
        .collect()
    }

    fn resolution_words(&self, kind: ChoiceKind) -> Vec<String> {
        match kind {
            ChoiceKind::CreatureType => vec!["Wizard".into(), "Fox".into()],
            ChoiceKind::CardName => vec!["Synthetic, Test's Instrument".into(), "Sample".into()],
            _ => Vec::new(),
        }
    }

    fn work_exhausted(&self) -> bool {
        ASKED.set(ASKED.get() + 1);
        self.nested.len() >= BUDGET.get()
    }
    fn execute_nested(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        instruction: &Instruction,
    ) -> Result<(), Interrupt> {
        self.nested
            .push((instruction.name().to_owned(), ctx.bindings.clone()));
        route(self, choices, ctx, instruction)
    }
    fn remember(
        &mut self,
        source: Option<ObjectId>,
        key: &str,
        into: MemoryStore,
        value: Remembered,
    ) -> Result<(), ChoiceError> {
        if key == "test.fail" {
            return Err(ChoiceError::Procedure("test.remember failure".to_owned()));
        }
        self.remembered.push((source, key.to_owned(), into, value));
        Ok(())
    }
}

// ---------------------------------------------------------------------------------------------
// Drivers and AST helpers
// ---------------------------------------------------------------------------------------------

/// Runs a flow instruction once, answering every question with its default.
fn fdirect(host: &CHost, ctx: &EvalContext, ins: &Instruction) -> (CHost, Result<(), Interrupt>) {
    let mut h = host.clone();
    let mut ch = ChoiceContext::auto_default();
    let r = execute_flow_instruction(&mut h, &mut ch, ctx, ins);
    (h, r)
}

/// The result of a session run.
#[derive(Debug)]
enum FRun {
    Done(Box<CHost>),
    Pending(Box<PendingChoiceRequest>),
    Failed(ChoiceError),
}

impl FRun {
    fn done(self) -> CHost {
        match self {
            FRun::Done(h) => *h,
            other => panic!("expected done, got {other:?}"),
        }
    }
    fn pending(self) -> PendingChoiceRequest {
        match self {
            FRun::Pending(r) => *r,
            other => panic!("expected pending, got {other:?}"),
        }
    }
}

/// Runs `ins` through a `ChoiceSession` replay with `answers`.
fn frun(host: &CHost, ctx: &EvalContext, ins: &Instruction, answers: &[ChoiceResponse]) -> FRun {
    let c = ctx.clone();
    let i = ins.clone();
    let proc =
        move |h: &mut CHost, ch: &mut ChoiceContext<'_>| execute_flow_instruction(h, ch, &c, &i);
    match ChoiceSession::replay(host.clone(), proc, answers) {
        Ok(session) => match session.status() {
            Status::Done { state, .. } => FRun::Done(Box::new(state.clone())),
            Status::Pending(r) => FRun::Pending(Box::new(r.clone())),
        },
        Err(e) => FRun::Failed(e),
    }
}

/// Asserts that a step-by-step session reaches the same state hash as a one-shot replay of the
/// same answers (REQ-CORE-006).
fn assert_resume(host: &CHost, ctx: &EvalContext, ins: &Instruction, answers: &[ChoiceResponse]) {
    let c = ctx.clone();
    let i = ins.clone();
    let proc =
        move |h: &mut CHost, ch: &mut ChoiceContext<'_>| execute_flow_instruction(h, ch, &c, &i);
    let mut session = ChoiceSession::start(host.clone(), proc.clone()).unwrap();
    for a in answers {
        let id = session.pending().expect("a pending request").request_id;
        session.submit(id, a.clone()).unwrap();
    }
    assert!(session.pending().is_none());
    let replayed = ChoiceSession::replay(host.clone(), proc, answers).unwrap();
    assert_eq!(session.state_hash(), replayed.state_hash());
}

/// The ops `execute_nested` ran, in order.
fn ops(h: &CHost) -> Vec<String> {
    h.nested.iter().map(|(op, _)| op.clone()).collect()
}

/// The value `key` was bound to in each nested call running `op`.
fn bound(h: &CHost, op: &str, key: &str) -> Vec<Vec<Referent>> {
    h.nested
        .iter()
        .filter(|(o, _)| o == op)
        .map(|(_, b)| b.get(key).cloned().unwrap_or_default())
        .collect()
}

/// REMEMBER `value` under `key` in Memory.
fn remember_value(key: &str, v: ValueExpressionAST) -> Instruction {
    Instruction::Remember {
        key: key.to_owned(),
        into: MemoryStore::Memory,
        source: RememberSource::Value(v),
    }
}

/// REMEMBER the objects bound to `var` under `key`.
fn remember_bound(key: &str, var: &str) -> Instruction {
    Instruction::Remember {
        key: key.to_owned(),
        into: MemoryStore::Memory,
        source: RememberSource::Objects(ObjectSelectorAST::Ref(ReferenceAST::Bound {
            var: var.to_owned(),
        })),
    }
}

/// A body that records one call and changes nothing in the game.
fn marker() -> Instruction {
    remember_value("test.mark", lit(1))
}

fn mark_count(h: &CHost) -> usize {
    h.remembered
        .iter()
        .filter(|(_, k, _, _)| k == "test.mark")
        .count()
}

/// The controller's life total as a value.
fn my_life() -> ValueExpressionAST {
    ValueExpressionAST::PlayerAttr {
        reference: ReferenceAST::Controller,
        attr: PlayerAttr::Life,
    }
}

/// "The controller's life is below `n`".
fn life_below(n: i64) -> PredicateAST {
    PredicateAST::Compare {
        cmp: Cmp::Lt,
        lhs: Box::new(my_life()),
        rhs: Box::new(lit(n)),
    }
}

fn opponents() -> PlayerSelectorAST {
    PlayerSelectorAST::Ref(ReferenceAST::EachOpponent)
}

fn mode(id: &str, effect: Vec<Instruction>) -> InstructionMode {
    InstructionMode {
        id: id.to_owned(),
        condition: None,
        targets: None,
        effect,
    }
}

fn choose_mode(min: u32, max: u32, chooser: PlayerSelectorAST) -> Instruction {
    Instruction::ChooseMode {
        random: None,
        hidden: None,
        chooser,
        min,
        max,
        modes: vec![
            mode("test.m0", vec![remember_value("m0", lit(0))]),
            mode("test.m1", vec![remember_value("m1", lit(1))]),
            mode("test.m2", vec![remember_value("m2", lit(2))]),
        ],
    }
}

fn keys(h: &CHost) -> Vec<String> {
    h.remembered.iter().map(|(_, k, _, _)| k.clone()).collect()
}

fn vote(kind: ChoiceKind, candidates: Option<ChoiceCandidates>) -> Instruction {
    Instruction::Vote {
        controller_first: None,
        voter_bind: None,
        voters: all_players(),
        choice: ChoiceSpec {
            candidates,
            ..ChoiceSpec::new(controller(), kind)
        },
        store: "test.votes".to_owned(),
    }
}

fn votes(h: &CHost) -> Vec<(PlayerId, VoteChoice)> {
    match h.remembered.last() {
        Some((_, key, MemoryStore::Memory, Remembered::Votes(v))) if key == "test.votes" => {
            v.clone()
        }
        other => panic!("expected stored votes, got {other:?}"),
    }
}

// ---------------------------------------------------------------------------------------------
// Family routing
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-010: any other op is refused with the pinned wrong-family error.
#[test]
fn wrong_family_is_refused() {
    let h = CHost::new();
    let (_, r) = fdirect(&h, &sctx(1, None, &[]), &gain(1));
    assert_eq!(
        err_text(r),
        "wrong instruction family: GAIN_LIFE is not a flow instruction"
    );
    let (_, r) = fdirect(
        &h,
        &sctx(1, None, &[]),
        &Instruction::CreateContinuousEffect {
            effects: vec![],
            duration: fineprint_dsl::effect::DurationAST::Permanent,
            lock_affected_set: None,
        },
    );
    assert_eq!(
        err_text(r),
        "wrong instruction family: CREATE_CONTINUOUS_EFFECT is not a flow instruction"
    );
}

// ---------------------------------------------------------------------------------------------
// IF
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-010, REQ-EVENT-001: IF runs `then` when the condition holds and `else` otherwise,
/// in order, through the bus (CR 608.2c); no `else` runs nothing.
#[test]
fn if_runs_the_right_branch() {
    let h = CHost::new();
    let c = sctx(1, None, &[]);
    let ins = |holds: bool, otherwise: Option<Vec<Instruction>>| Instruction::If {
        cond: truth(holds),
        then: vec![gain(1), gain(2)],
        otherwise,
    };
    let (out, r) = fdirect(&h, &c, &ins(true, Some(vec![gain(10)])));
    r.unwrap();
    assert_eq!(out.life(1), h.life(1) + 3);
    assert_eq!(ops(&out), vec!["GAIN_LIFE", "GAIN_LIFE"]);
    let (out, r) = fdirect(&h, &c, &ins(false, Some(vec![gain(10)])));
    r.unwrap();
    assert_eq!(out.life(1), h.life(1) + 10);
    let (out, r) = fdirect(&h, &c, &ins(false, None));
    r.unwrap();
    assert_eq!(out.life(1), h.life(1));
    assert!(out.nested.is_empty());
    // The condition's subject is the controller (DECISIONS "#63 FP-061 - IF predicate subject").
    let (out, r) = fdirect(
        &h,
        &c,
        &Instruction::If {
            cond: PredicateAST::IsPlayer,
            then: vec![gain(1)],
            otherwise: None,
        },
    );
    r.unwrap();
    assert_eq!(out.life(1), h.life(1) + 1);
}

/// REQ-DSL-010: an interpreter error in the condition is a `Procedure("interpreter: ...")`;
/// a nested failure propagates unchanged.
#[test]
fn if_errors_propagate() {
    let h = CHost::new();
    let c = sctx(1, None, &[]);
    let (_, r) = fdirect(
        &h,
        &c,
        &Instruction::If {
            cond: PredicateAST::Compare {
                cmp: Cmp::Eq,
                lhs: Box::new(ValueExpressionAST::X),
                rhs: Box::new(lit(0)),
            },
            then: vec![gain(1)],
            otherwise: None,
        },
    );
    assert!(err_text(r).starts_with("interpreter: "));
    let (_, r) = fdirect(
        &h,
        &c,
        &Instruction::If {
            cond: truth(true),
            then: vec![Instruction::Repeat {
                with_x: None,
                times: lit(5000),
                body: vec![marker()],
            }],
            otherwise: None,
        },
    );
    assert_eq!(limit_text(r), "REPEAT count 5000 is above the limit 4096");
}

// ---------------------------------------------------------------------------------------------
// FOR_EACH
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-010: FOR_EACH over objects runs the body per object in ascending id order with the
/// element bound to `$it` (or `bind`), replacing an earlier value of that key (CR 608.2h).
#[test]
fn for_each_objects_in_ascending_order() {
    let mut h = CHost::new();
    let a = h.creature(1);
    let b = h.creature(2);
    let d = h.creature(1);
    let mut c = sctx(1, None, &[d, a, b]);
    c.bindings
        .insert("$it".to_owned(), vec![Referent::Player(p(2))]);
    let ins = Instruction::ForEach {
        include_gone: false,
        iterator: EventSubject::Object(objs()),
        bind: None,
        body: vec![remember_bound("each", "$it")],
    };
    let (out, r) = fdirect(&h, &c, &ins);
    r.unwrap();
    let mut ids = [a, b, d];
    ids.sort_unstable();
    let got: Vec<Remembered> = out
        .remembered
        .iter()
        .map(|(_, _, _, v)| v.clone())
        .collect();
    assert_eq!(
        got,
        ids.iter()
            .map(|o| Remembered::Objects(vec![*o]))
            .collect::<Vec<_>>()
    );
    let ins = Instruction::ForEach {
        include_gone: false,
        iterator: EventSubject::Object(objs()),
        bind: Some("$x".to_owned()),
        body: vec![remember_bound("each", "$x")],
    };
    let (out, r) = fdirect(&h, &c, &ins);
    r.unwrap();
    assert_eq!(
        bound(&out, "REMEMBER", "$x"),
        ids.iter()
            .map(|o| vec![Referent::Object(*o)])
            .collect::<Vec<_>>()
    );
    // `$it` keeps its outer value when another name is bound.
    assert!(
        bound(&out, "REMEMBER", "$it")
            .iter()
            .all(|v| *v == vec![Referent::Player(p(2))])
    );
}

/// REQ-DSL-010: FOR_EACH over players runs in APNAP order (CR 101.4).
#[test]
fn for_each_players_in_apnap_order() {
    let h = CHost::with_players(3, 2);
    let c = sctx(1, None, &[]);
    let ins = Instruction::ForEach {
        include_gone: false,
        iterator: EventSubject::Players(PlayerGroup::AllPlayers),
        bind: None,
        body: vec![marker()],
    };
    let (out, r) = fdirect(&h, &c, &ins);
    r.unwrap();
    assert_eq!(
        bound(&out, "REMEMBER", "$it"),
        vec![
            vec![Referent::Player(p(2))],
            vec![Referent::Player(p(3))],
            vec![Referent::Player(p(1))]
        ]
    );
}

/// REQ-DSL-010: FOR_EACH over a reference runs for the players it names, whatever the binding, in
/// APNAP order (CR 101.4) and after the objects it names.
#[test]
fn for_each_players_of_a_reference() {
    let mut h = CHost::with_players(3, 2);
    let a = h.creature(1);
    let mut c = sctx(1, None, &[]);
    c.targets = vec![Some(Referent::Player(p(3)))];
    c.bindings.insert(
        "$objs".to_owned(),
        vec![
            Referent::Player(p(1)),
            Referent::Object(a),
            Referent::Player(p(2)),
        ],
    );
    let target = ObjectSelectorAST::Ref(ReferenceAST::Target { slot: 0 });
    let [one, two, three] = [1, 2, 3].map(|n| vec![Referent::Player(p(n))]);
    for (named, want) in [
        (target, vec![three]),
        (objs(), vec![vec![Referent::Object(a)], two, one]),
    ] {
        for bind in [None, Some("$x")] {
            let ins = Instruction::ForEach {
                include_gone: false,
                iterator: EventSubject::Object(named.clone()),
                bind: bind.map(str::to_owned),
                body: vec![marker()],
            };
            let (out, r) = fdirect(&h, &c, &ins);
            r.unwrap();
            assert_eq!(bound(&out, "REMEMBER", bind.unwrap_or("$it")), want);
        }
    }
}

/// REQ-DSL-010: an object that left its zone before its turn comes is skipped (CR 101.3,
/// CR 400.7); the elements were fixed once (CR 608.2h).
#[test]
fn for_each_skips_an_object_that_is_gone() {
    let mut h = CHost::new();
    let a = h.creature(1);
    let b = h.creature(1);
    let (first, second) = if a < b { (a, b) } else { (b, a) };
    let mut c = sctx(1, None, &[a, b]);
    c.bindings
        .insert("$other".to_owned(), vec![Referent::Object(second)]);
    let ins = Instruction::ForEach {
        include_gone: false,
        iterator: EventSubject::Object(objs()),
        bind: None,
        body: vec![Instruction::Destroy {
            objects: other(),
            no_regeneration: None,
        }],
    };
    let (out, r) = fdirect(&h, &c, &ins);
    r.unwrap();
    assert_eq!(
        bound(&out, "DESTROY", "$it"),
        vec![vec![Referent::Object(first)]]
    );
    assert!(out.zones().object(second).is_none());
}

// ---------------------------------------------------------------------------------------------
// REPEAT and REPEAT_WHILE
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-010: REPEAT runs the body `times` times, nothing for 0 or less, and refuses more
/// than 4096 before running anything (R3: bounded work).
#[test]
fn repeat_counts_and_limit() {
    let h = CHost::new();
    let c = sctx(1, None, &[]);
    let rep = |n: i64| Instruction::Repeat {
        with_x: None,
        times: lit(n),
        body: vec![marker(), marker()],
    };
    for (n, runs) in [(3, 6), (0, 0), (-2, 0), (1, 2)] {
        let (out, r) = fdirect(&h, &c, &rep(n));
        r.unwrap();
        assert_eq!(mark_count(&out), runs, "REPEAT {n}");
    }
    let (out, r) = fdirect(&h, &c, &rep(4096));
    r.unwrap();
    assert_eq!(mark_count(&out), 8192);
    let (out, r) = fdirect(&h, &c, &rep(4097));
    assert_eq!(limit_text(r), "REPEAT count 4097 is above the limit 4096");
    assert!(out.nested.is_empty());
}

/// Property (REQ-DSL-010, R3): for every count in a range the body runs exactly `max(n, 0)`
/// times and the result is deterministic (REQ-CORE-006).
#[test]
fn repeat_property_bounded_and_deterministic() {
    let h = CHost::new();
    let c = sctx(1, None, &[]);
    for n in -5..=40 {
        let ins = Instruction::Repeat {
            with_x: None,
            times: lit(n),
            body: vec![gain(1)],
        };
        let (x, r) = fdirect(&h, &c, &ins);
        r.unwrap();
        let (y, _) = fdirect(&h, &c, &ins);
        assert_eq!(x.life(1), h.life(1) + n.max(0));
        assert_eq!(x.state_hash(), y.state_hash());
    }
}

fn repeat_while(cond: PredicateAST, max_iter: u32) -> Instruction {
    Instruction::RepeatWhile {
        cond,
        max_iter: NonZeroU32::new(max_iter).unwrap(),
        body: vec![gain(1)],
    }
}

/// REQ-DSL-010: REPEAT_WHILE re-checks its condition before every iteration; a loop that ends
/// on its own after exactly `maxIter` runs is fine; a condition still true after `maxIter` runs
/// is an engine fault, never a silent truncation (SRS §14.4.5 loop safety).
#[test]
fn repeat_while_bounds() {
    let h = CHost::new();
    let start = h.life(1);
    let c = sctx(1, None, &[]);
    let (out, r) = fdirect(&h, &c, &repeat_while(life_below(start + 5), 5));
    r.unwrap();
    assert_eq!(out.life(1), start + 5);
    let (out, r) = fdirect(&h, &c, &repeat_while(life_below(start + 5), 9));
    r.unwrap();
    assert_eq!(out.life(1), start + 5);
    let (out, r) = fdirect(&h, &c, &repeat_while(life_below(start + 5), 4));
    assert_eq!(
        limit_text(r),
        "engine fault: REPEAT_WHILE exceeded maxIter 4"
    );
    assert_eq!(out.life(1), start + 4);
    let (out, r) = fdirect(&h, &c, &repeat_while(truth(false), 1));
    r.unwrap();
    assert_eq!(out.life(1), start);
}

/// Property (REQ-DSL-010, R3): for every `maxIter` and every needed iteration count in a range,
/// the loop succeeds iff the count is at most `maxIter`, and the body runs `min(count,
/// maxIter)` times.
#[test]
fn repeat_while_property() {
    let h = CHost::new();
    let start = h.life(1);
    let c = sctx(1, None, &[]);
    for max_iter in 1..=6u32 {
        for need in 0..=8i64 {
            let (out, r) = fdirect(&h, &c, &repeat_while(life_below(start + need), max_iter));
            let cap = i64::from(max_iter);
            assert_eq!(r.is_ok(), need <= cap, "maxIter {max_iter}, need {need}");
            assert_eq!(out.life(1), start + need.min(cap));
        }
    }
}

// ---------------------------------------------------------------------------------------------
// MAY and UNLESS
// ---------------------------------------------------------------------------------------------

fn may(player: PlayerSelectorAST) -> Instruction {
    Instruction::May {
        bind: None,
        player,
        body: vec![gain(3)],
    }
}

/// REQ-DSL-010, REQ-DSL-011: MAY asks a YES_NO of the first player named while the effect is
/// applied (CR 608.2d, 603.5); yes runs the body, no does nothing.
#[test]
fn may_asks_the_named_player() {
    let h = CHost::new();
    let c = sctx(1, None, &[]);
    let req = frun(&h, &c, &may(opponents()), &[]).pending();
    assert_eq!(req.chooser, p(2));
    assert_eq!(req.choice_type, ChoiceType::ChooseOptionalTrigger);
    assert_eq!(req.reason.cr, "CR 608.2d");
    assert_eq!((req.min, req.max), (1, 1));
    assert!(!req.hidden);
    let yes = frun(&h, &c, &may(opponents()), &[ChoiceResponse::Yes]).done();
    assert_eq!(yes.life(1), h.life(1) + 3);
    let no = frun(&h, &c, &may(opponents()), &[ChoiceResponse::No]).done();
    assert_eq!(no.life(1), h.life(1));
    assert!(no.nested.is_empty());
    assert_resume(&h, &c, &may(controller()), &[ChoiceResponse::Yes]);
}

/// REQ-DSL-010: MAY with nobody named asks nothing and does nothing (CR 101.3).
#[test]
fn may_with_nobody_is_ignored() {
    let h = CHost::new();
    let c = sctx(1, None, &[]);
    let out = frun(&h, &c, &may(nobody()), &[]).done();
    assert_eq!(out.life(1), h.life(1));
}

fn unless(payer: PlayerSelectorAST) -> Instruction {
    Instruction::Unless {
        mandatory: None,
        first_payer: None,
        cost_x: None,
        cost_times: None,
        unpaid_bind: None,
        mana_cost_of: None,
        mana_cost_less: None,
        if_paid: None,
        payer,
        cost: vec![CostAST::Forage],
        body: vec![gain(4)],
    }
}

/// REQ-DSL-010, REQ-DSL-011: UNLESS asks the payer through `pay_unless_cost`; paid skips the
/// body, not paid runs it (CR 118.12a); the pending request propagates.
#[test]
fn unless_asks_the_payer() {
    let h = CHost::new();
    let c = sctx(1, None, &[]);
    let req = frun(&h, &c, &unless(opponents()), &[]).pending();
    assert_eq!(req.chooser, p(2));
    assert_eq!(req.reason.cr, "CR 118.12a");
    let paid = frun(&h, &c, &unless(opponents()), &[ChoiceResponse::Yes]).done();
    assert_eq!(paid.life(1), h.life(1));
    assert_eq!(paid.t.h.unless_asks, vec![p(2)]);
    let unpaid = frun(&h, &c, &unless(opponents()), &[ChoiceResponse::No]).done();
    assert_eq!(unpaid.life(1), h.life(1) + 4);
    assert_resume(&h, &c, &unless(opponents()), &[ChoiceResponse::No]);
}

/// REQ-DSL-010: UNLESS with nobody to pay runs the body without asking (CR 118.12a, 101.3).
#[test]
fn unless_without_payer_runs_the_body() {
    let h = CHost::new();
    let c = sctx(1, None, &[]);
    let out = frun(&h, &c, &unless(nobody()), &[]).done();
    assert_eq!(out.life(1), h.life(1) + 4);
    assert!(out.t.h.unless_asks.is_empty());
}

// ---------------------------------------------------------------------------------------------
// CHOOSE_MODE
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-010, REQ-DSL-011: CHOOSE_MODE asks a MODE choice over the mode ids in listed order
/// (CR 608.2d); the chosen modes run once each in ascending listed order.
#[test]
fn choose_mode_asks_and_runs_in_listed_order() {
    let h = CHost::new();
    let c = sctx(1, None, &[]);
    let ins = choose_mode(1, 2, opponents());
    let req = frun(&h, &c, &ins, &[]).pending();
    assert_eq!(req.chooser, p(2));
    assert_eq!(req.choice_type, ChoiceType::ChooseModes);
    assert_eq!((req.min, req.max), (1, 2));
    assert_eq!(req.reason.cr, "CR 608.2d");
    match &req.payload {
        ChoicePayload::ChooseModes {
            labels,
            repeats_allowed,
            ..
        } => {
            assert_eq!(labels, &vec!["test.m0", "test.m1", "test.m2"]);
            assert!(!repeats_allowed);
        }
        other => panic!("unexpected payload {other:?}"),
    }
    let out = frun(
        &h,
        &c,
        &ins,
        &[ChoiceResponse::SelectModes { modes: vec![2, 0] }],
    )
    .done();
    assert_eq!(keys(&out), vec!["m0", "m2"]);
    assert_resume(
        &h,
        &c,
        &ins,
        &[ChoiceResponse::SelectModes { modes: vec![1] }],
    );
    // An answer the request refuses never reaches the instruction.
    match frun(
        &h,
        &c,
        &ins,
        &[ChoiceResponse::SelectModes {
            modes: vec![0, 1, 2],
        }],
    ) {
        FRun::Failed(e) => assert!(matches!(e, ChoiceError::Invalid { .. }), "{e:?}"),
        other => panic!("expected a refused answer, got {other:?}"),
    }
}

/// REQ-LOOP-001, REQ-DSL-010; SRS 12.1: once the budget is used up, FOR_EACH and CHOOSE_MODE end at
/// the next element or mode. They don't go through all that are left.
#[test]
fn used_up_budget_ends_for_each_and_choose_mode_at_once() {
    let mut h = CHost::new();
    let all: Vec<_> = (0..50).map(|_| h.creature(1)).collect();
    let each = Instruction::ForEach {
        include_gone: false,
        iterator: EventSubject::Object(objs()),
        bind: None,
        body: vec![marker()],
    };
    let modes = Instruction::ChooseMode {
        random: None,
        hidden: None,
        chooser: controller(),
        min: 50,
        max: 50,
        modes: (0..50)
            .map(|i| mode(&format!("test.m{i}"), vec![marker()]))
            .collect(),
    };
    for ins in [each, modes] {
        BUDGET.set(1);
        ASKED.set(0);
        let (out, r) = fdirect(&h, &sctx(1, None, &all), &ins);
        BUDGET.set(usize::MAX);
        assert_eq!(r, Ok(()));
        assert_eq!(mark_count(&out), 1);
        // Before the first element, before its instruction and before the second element.
        assert_eq!(ASKED.get(), 3, "{}", ins.name());
    }
}

/// REQ-DSL-010: nothing is asked when every mode must be chosen (all run in order) or none
/// can be; the chooser defaults to the controller when the selector names nobody.
#[test]
fn choose_mode_without_question() {
    let h = CHost::new();
    let c = sctx(1, None, &[]);
    let out = frun(&h, &c, &choose_mode(3, 3, controller()), &[]).done();
    assert_eq!(keys(&out), vec!["m0", "m1", "m2"]);
    let out = frun(&h, &c, &choose_mode(0, 0, controller()), &[]).done();
    assert!(out.remembered.is_empty());
    let req = frun(&h, &c, &choose_mode(0, 3, nobody()), &[]).pending();
    assert_eq!(req.chooser, p(1));
    assert_eq!((req.min, req.max), (0, 3));
}

// ---------------------------------------------------------------------------------------------
// VOTE
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-010. CR 701.38a. Start with a nonactive controller,
/// preserve every public vote, and count an unchosen option as zero.
#[test]
fn vote_controller_first_counts_all_modes_in_printed_order() {
    let mut h = CHost::with_players(3, 2);
    let src = h.creature(1);
    let c = sctx(1, Some(src), &[]);
    let mut ins = vote(
        ChoiceKind::Mode,
        Some(ChoiceCandidates::Enum(vec!["rain".into(), "dust".into()])),
    );
    let Instruction::Vote {
        controller_first, ..
    } = &mut ins
    else {
        unreachable!()
    };
    *controller_first = Some(true);
    assert_eq!(frun(&h, &c, &ins, &[]).pending().chooser, p(1));
    let answers = [0, 1, 2].map(|_| ChoiceResponse::SelectModes { modes: vec![1] });
    let out = frun(&h, &c, &ins, &answers).done();
    assert_eq!(
        votes(&out),
        [1, 2, 3].map(|i| (p(i), VoteChoice::Mode("dust".into())))
    );
    assert_eq!(out.remembered[0].3, Remembered::Value(0));
    assert_eq!(out.remembered[1].3, Remembered::Value(3));
    assert_resume(&h, &c, &ins, &answers);
}

/// REQ-DSL-010, REQ-DSL-011: each voter votes in APNAP order, starting with the active player
/// (CR 701.38a); the chooser of each request is the voter; the votes, in order, are stored in
/// Memory under `store`.
#[test]
fn vote_yes_no_in_apnap_order() {
    let mut h = CHost::with_players(3, 2);
    let src = h.creature(1);
    let c = sctx(1, Some(src), &[]);
    let ins = vote(ChoiceKind::YesNo, None);
    let first = frun(&h, &c, &ins, &[]).pending();
    assert_eq!(first.chooser, p(2));
    assert_eq!(first.reason.cr, "CR 701.38a");
    let second = frun(&h, &c, &ins, &[ChoiceResponse::Yes]).pending();
    assert_eq!(second.chooser, p(3));
    let third = frun(&h, &c, &ins, &[ChoiceResponse::Yes, ChoiceResponse::No]).pending();
    assert_eq!(third.chooser, p(1));
    let answers = [ChoiceResponse::Yes, ChoiceResponse::No, ChoiceResponse::Yes];
    let out = frun(&h, &c, &ins, &answers).done();
    assert_eq!(
        votes(&out),
        vec![
            (p(2), VoteChoice::YesNo(true)),
            (p(3), VoteChoice::YesNo(false)),
            (p(1), VoteChoice::YesNo(true)),
        ]
    );
    assert_eq!(out.remembered[0].0, Some(src));
    assert_resume(&h, &c, &ins, &answers);
}

/// REQ-DSL-010, REQ-DSL-011: PLAYER votes default to every player; OBJECTS votes pick one of
/// the SELECTOR candidates; MODE votes pick one ENUM label in the mode answer shape.
#[test]
fn vote_player_objects_and_mode() {
    let mut h = CHost::new();
    let a = h.creature(1);
    let b = h.creature(2);
    let c = sctx(1, None, &[a, b]);
    let ins = vote(ChoiceKind::Player, None);
    let req = frun(&h, &c, &ins, &[]).pending();
    assert_eq!(req.choice_type, ChoiceType::ChoosePlayer);
    let out = frun(
        &h,
        &c,
        &ins,
        &[
            ChoiceResponse::SubmitPlayer { player: p(2) },
            ChoiceResponse::SubmitPlayer { player: p(2) },
        ],
    )
    .done();
    assert_eq!(
        votes(&out),
        vec![
            (p(1), VoteChoice::Player(p(2))),
            (p(2), VoteChoice::Player(p(2)))
        ]
    );
    let ins = vote(
        ChoiceKind::Player,
        Some(ChoiceCandidates::Players(opponents())),
    );
    let req = frun(&h, &c, &ins, &[]).pending();
    assert_eq!(
        req.payload,
        ChoicePayload::ChoosePlayer {
            players: vec![p(2)]
        }
    );
    let ins = vote(
        ChoiceKind::Objects,
        Some(ChoiceCandidates::Selector(objs())),
    );
    let req = frun(&h, &c, &ins, &[]).pending();
    assert_eq!((req.min, req.max), (1, 1));
    let out = frun(
        &h,
        &c,
        &ins,
        &[
            ChoiceResponse::SubmitObjectSelection { objects: vec![b] },
            ChoiceResponse::SubmitObjectSelection { objects: vec![a] },
        ],
    )
    .done();
    assert_eq!(
        votes(&out),
        vec![(p(1), VoteChoice::Object(b)), (p(2), VoteChoice::Object(a))]
    );
    let labels = vec!["test.left".to_owned(), "test.right".to_owned()];
    let ins = vote(ChoiceKind::Mode, Some(ChoiceCandidates::Enum(labels)));
    let out = frun(
        &h,
        &c,
        &ins,
        &[
            ChoiceResponse::SelectModes { modes: vec![1] },
            ChoiceResponse::SelectModes { modes: vec![0] },
        ],
    )
    .done();
    assert_eq!(
        votes(&out),
        vec![
            (p(1), VoteChoice::Mode("test.right".to_owned())),
            (p(2), VoteChoice::Mode("test.left".to_owned()))
        ]
    );
}

/// REQ-DSL-010, REQ-DSL-011: a `random` spec votes with the state's PRNG and asks nothing; a
/// `hidden` spec makes hidden requests; no candidates means no vote (CR 101.3).
#[test]
fn vote_random_hidden_and_empty() {
    let mut h = CHost::new();
    let a = h.creature(1);
    let c = sctx(1, None, &[a]);
    for kind in [ChoiceKind::YesNo, ChoiceKind::Player] {
        let ins = Instruction::Vote {
            controller_first: None,
            voter_bind: None,
            voters: all_players(),
            choice: ChoiceSpec {
                random: Some(true),
                ..ChoiceSpec::new(controller(), kind)
            },
            store: "test.votes".to_owned(),
        };
        let out = frun(&h, &c, &ins, &[]).done();
        assert_eq!(votes(&out).len(), 2);
        assert_eq!(out.t.h.random_calls.len(), 2);
    }
    let ins = Instruction::Vote {
        controller_first: None,
        voter_bind: None,
        voters: all_players(),
        choice: ChoiceSpec {
            random: Some(true),
            candidates: Some(ChoiceCandidates::Selector(objs())),
            ..ChoiceSpec::new(controller(), ChoiceKind::Objects)
        },
        store: "test.votes".to_owned(),
    };
    let out = frun(&h, &c, &ins, &[]).done();
    assert_eq!(
        votes(&out),
        vec![(p(1), VoteChoice::Object(a)), (p(2), VoteChoice::Object(a))]
    );
    let ins = Instruction::Vote {
        controller_first: None,
        voter_bind: None,
        voters: all_players(),
        choice: ChoiceSpec {
            random: Some(true),
            candidates: Some(ChoiceCandidates::Enum(vec!["test.only".to_owned()])),
            ..ChoiceSpec::new(controller(), ChoiceKind::Mode)
        },
        store: "test.votes".to_owned(),
    };
    let out = frun(&h, &c, &ins, &[]).done();
    assert_eq!(votes(&out)[0].1, VoteChoice::Mode("test.only".to_owned()));
    let ins = Instruction::Vote {
        controller_first: None,
        voter_bind: None,
        voters: all_players(),
        choice: ChoiceSpec {
            hidden: Some(true),
            ..ChoiceSpec::new(controller(), ChoiceKind::YesNo)
        },
        store: "test.votes".to_owned(),
    };
    assert!(frun(&h, &c, &ins, &[]).pending().hidden);
    let mut empty = c.clone();
    empty.bindings.insert("$objs".to_owned(), Vec::new());
    let ins = vote(
        ChoiceKind::Objects,
        Some(ChoiceCandidates::Selector(objs())),
    );
    let out = frun(&h, &empty, &ins, &[]).done();
    assert!(votes(&out).is_empty());
}

/// REQ-DSL-010: the pinned VOTE errors (unsupported kinds and candidate shapes).
#[test]
fn vote_errors() {
    let h = CHost::new();
    let c = sctx(1, None, &[]);
    let (_, r) = fdirect(&h, &c, &vote(ChoiceKind::Number, None));
    assert_eq!(err_text(r), "unsupported by effects: VOTE kind NUMBER");
    let (_, r) = fdirect(&h, &c, &vote(ChoiceKind::Objects, None));
    assert_eq!(err_text(r), "VOTE OBJECTS needs SELECTOR candidates");
    let (_, r) = fdirect(
        &h,
        &c,
        &vote(ChoiceKind::Player, Some(ChoiceCandidates::Selector(objs()))),
    );
    assert_eq!(err_text(r), "VOTE PLAYER needs PLAYERS candidates");
    let (_, r) = fdirect(&h, &c, &vote(ChoiceKind::Mode, None));
    assert_eq!(err_text(r), "VOTE MODE needs ENUM candidates");
}

// ---------------------------------------------------------------------------------------------
// REMEMBER
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-010: REMEMBER writes a value (read once) or the objects (ascending, distinct) to
/// Memory or the Linked Store of the source (CR 607.1, 607.2d, 608.2h).
#[test]
fn remember_value_and_objects() {
    let mut h = CHost::new();
    let src = h.creature(1);
    let a = h.creature(1);
    let b = h.creature(2);
    let mut c = sctx(1, Some(src), &[b, a, b]);
    c.x = Some(7);
    let (out, r) = fdirect(&h, &c, &remember_value("test.k", ValueExpressionAST::X));
    r.unwrap();
    assert_eq!(
        out.remembered,
        vec![(
            Some(src),
            "test.k".to_owned(),
            MemoryStore::Memory,
            Remembered::Value(7)
        )]
    );
    let ins = Instruction::Remember {
        key: "test.o".to_owned(),
        into: MemoryStore::Linked,
        source: RememberSource::Objects(objs()),
    };
    let (out, r) = fdirect(&h, &c, &ins);
    r.unwrap();
    let mut ids = vec![a, b];
    ids.sort_unstable();
    assert_eq!(
        out.remembered,
        vec![(
            Some(src),
            "test.o".to_owned(),
            MemoryStore::Linked,
            Remembered::Objects(ids)
        )]
    );
    let (_, r) = fdirect(&h, &c, &remember_value("test.fail", lit(1)));
    assert_eq!(err_text(r), "test.remember failure");
}

/// REQ-DSL-014. CR 701.63a. An ability controlled by player one can
/// instruct a permanent controlled by player two to endure.
#[test]
fn req_dsl_014_endure_asks_the_permanents_controller() {
    use fineprint_dsl::ability::{AbilityBase, KeywordInstanceAST};
    let mut h = CHost::new();
    let id = h.creature(2);
    let ctx = sctx(1, Some(id), &[]);
    let mut k = KeywordInstanceAST::new(AbilityBase::new("endure"), "ENDURE");
    k.params = Some(std::collections::BTreeMap::from([("n".into(), 2.into())]));
    let ins = crate::keywords::expand_action(&k).expect("expansion");
    let choice = frun(&h, &ctx, &ins[0], &[]).pending();
    assert_eq!(choice.chooser, p(2));
    let answers = [ChoiceResponse::SelectModes { modes: vec![0] }];
    let done = frun(&h, &ctx, &ins[0], &answers).done();
    assert_eq!(done.t.h.events.markers().counter(id, "+1/+1"), 2);
    assert_resume(&h, &ctx, &ins[0], &answers);
}

/// REQ-DSL-014. Every opponent uses their own total and makes
/// all their choices before the next player (CR 701.55c, 701.55d).
#[test]
fn req_dsl_014_action_each_opponent() {
    use fineprint_dsl::ability::{AbilityBase, KeywordInstanceAST};
    use serde_json::json;
    let h = CHost::with_players(3, 3);
    let ctx = sctx(1, None, &[]);
    let expand = |name: &str, params: serde_json::Value| {
        let mut k = KeywordInstanceAST::new(AbilityBase::new("test.action"), name);
        k.params = Some(serde_json::from_value(params).unwrap());
        crate::keywords::expand_action(&k).unwrap().remove(0)
    };
    let double = expand(
        "DOUBLE",
        json!({"what":"LIFE","player":{"ref":"EACH_OPPONENT"}}),
    );
    let out = frun(&h, &ctx, &double, &[]).done();
    assert_eq!(out.t.h.life(1), 20);
    assert_eq!(out.t.h.life(2), 40);
    assert_eq!(out.t.h.life(3), 40);
    let a = json!([{"op":"GAIN_LIFE","player":{"ref":"THAT_PLAYER"},"amount":{"LITERAL":1}}]);
    let b = json!([{"op":"GAIN_LIFE","player":{"ref":"THAT_PLAYER"},"amount":{"LITERAL":2}}]);
    let villain = expand(
        "FACE_A_VILLAINOUS_CHOICE",
        json!({"optionA":a,"optionB":b,"player":{"ref":"EACH_OPPONENT"},"n":2}),
    );
    let mut answers = vec![];
    for (who, index) in [(3, 0), (3, 0), (2, 1), (2, 1)] {
        assert_eq!(frun(&h, &ctx, &villain, &answers).pending().chooser, p(who));
        answers.push(ChoiceResponse::SelectModes { modes: vec![index] });
    }
    let out = frun(&h, &ctx, &villain, &answers).done();
    assert_eq!(out.t.h.life(2), 24);
    assert_eq!(out.t.h.life(3), 22);
}

/// REQ-DSL-010, REQ-DSL-011. Both answers select exactly one branch, including after resume.
#[test]
fn unless_paid_consequence_and_resume() {
    let h = CHost::new();
    let c = sctx(1, None, &[]);
    let mut step = unless(opponents());
    if let Instruction::Unless { if_paid, .. } = &mut step {
        *if_paid = Some(vec![gain(7)]);
    }
    for (choice, life) in [(ChoiceResponse::Yes, 7), (ChoiceResponse::No, 4)] {
        let answers = [choice];
        let out = frun(&h, &c, &step, &answers).done();
        assert_eq!(out.life(1), h.life(1) + life);
        assert_eq!(out.t.h.unless_asks, vec![p(2)]);
        assert_resume(&h, &c, &step, &answers);
    }
}

/// REQ-DSL-010, REQ-DSL-011, CR 608.2d. A resolution choice
/// neither targets nor changes who controls the effect.
#[test]
fn req_dsl_010_player_binding_and_replay() {
    use serde_json::json;
    let h = CHost::new();
    let c = sctx(1, None, &[]);
    let make = |players| {
        serde_json::from_value::<Instruction>(json!({
        "op":"CHOOSE_FROM","bind":"$person","choice":{
          "kind":"PLAYER","chooser":{"ref":"CONTROLLER"},
          "candidates":{"PLAYERS":players},"min":{"LITERAL":1},"max":{"LITERAL":1}
        },"body":[
            {"op":"GAIN_LIFE","player":{"ref":"BOUND","var":"$person"},"amount":{"LITERAL":5}},
            {"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":1}}
        ]}))
        .unwrap()
    };
    let ins = make(json!({"players":"ALL_PLAYERS"}));
    let req = frun(&h, &c, &ins, &[]).pending();
    assert_eq!(req.choice_type, ChoiceType::ChoosePlayer);
    assert_eq!(req.chooser, p(1));
    let answers = [ChoiceResponse::SubmitPlayer { player: p(2) }];
    let out = frun(&h, &c, &ins, &answers).done();
    assert_eq!(out.life(2), h.life(2) + 5);
    assert_eq!(out.life(1), h.life(1) + 1);
    assert_resume(&h, &c, &ins, &answers);
    let one = make(json!({"ref":"EACH_OPPONENT"}));
    assert_eq!(frun(&h, &c, &one, &[]).done().life(2), h.life(2) + 5);
}

/// REQ-CORE-004, REQ-DSL-010, CR 700.3. Neither the division nor
/// its labels may identify a private card. Piles may be empty.
#[test]
fn req_dsl_010_player_binding_public_piles() {
    use crate::choice::{AllowedValues, ChoiceValue};
    use crate::zones::ZoneKind;
    use serde_json::json;
    let mut h = CHost::new();
    let a = h.t.h.card(1, ZoneKind::Library);
    let b = h.t.h.card(1, ZoneKind::Library);
    let c = sctx(1, None, &[b, a]);
    let ins: Instruction = serde_json::from_value(json!({"op":"CHOOSE_FROM","bind":"$take",
        "choice":{"kind":"OBJECTS","chooser":{"ref":"CONTROLLER"},"min":{"LITERAL":0},
            "max":{"LITERAL":2},"candidates":{"SELECTOR":{"ref":"BOUND","var":"$objs"}}},
        "pileChooser":{"ref":"EACH_OPPONENT"},
        "body":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},
            "amount":{"COUNT":{"ref":"BOUND","var":"$take"}}}]}))
    .unwrap();
    let zones = h.zones().clone();
    h.knowledge_mut().reveal_to_all(&zones, a).unwrap();
    h.knowledge_mut().add_known(&zones, b, p(1)).unwrap();
    assert!(matches!(frun(&h, &c, &ins, &[]), FRun::Failed(_)));
    h.knowledge_mut().reveal_to_all(&zones, b).unwrap();
    let req = frun(&h, &c, &ins, &[]).pending();
    assert_eq!((req.chooser, req.min, req.max), (p(1), 0, 2));
    for split in [vec![], vec![a], vec![b, a]] {
        let answers = vec![ChoiceResponse::SubmitObjectSelection {
            objects: split.clone(),
        }];
        let pick = frun(&h, &c, &ins, &answers).pending();
        assert_eq!(pick.chooser, p(2));
        let ChoicePayload::ChooseOptionOrValue {
            option_type,
            allowed: AllowedValues::Texts(labels),
        } = pick.payload
        else {
            panic!("expected piles")
        };
        assert_eq!(option_type, "PILE");
        assert_eq!(labels.len(), 2);
        assert_ne!(labels[0], labels[1]);
        assert!(labels.iter().all(|label| !label.contains("OBJ_")));
        for (i, label) in labels.into_iter().enumerate() {
            let mut done = answers.clone();
            done.push(ChoiceResponse::SubmitChoiceValue {
                value: ChoiceValue::Text(label),
            });
            let out = frun(&h, &c, &ins, &done).done();
            let n = i64::try_from(split.len()).unwrap();
            assert_eq!(out.life(1), h.life(1) + if i == 0 { n } else { 2 - n });
            assert_resume(&h, &c, &ins, &done);
        }
    }
}

/// REQ-CORE-004, REQ-DSL-010. The private divider can see every card,
/// while the picker sees only the face-up subset and the other size.
#[test]
fn req_dsl_010_player_binding_private_piles() {
    use crate::choice::{AllowedValues, ChoiceValue};
    use crate::zones::ZoneKind;
    use serde_json::json;
    let mut h = CHost::new();
    let a = h.t.h.card(1, ZoneKind::Library);
    let b = h.t.h.card(1, ZoneKind::Library);
    let ca = h.t.h.card_of(a);
    let cb = h.t.h.card_of(b);
    h.t.h.cards.get_mut(&ca).unwrap().name = "Public sample".into();
    h.t.h.cards.get_mut(&cb).unwrap().name = "Private sample".into();
    let c = sctx(1, None, &[b, a]);
    let ins:Instruction=serde_json::from_value(json!({"op":"CHOOSE_FROM","bind":"$take",
        "choice":{"kind":"OBJECTS","chooser":{"ref":"CONTROLLER"},"min":{"LITERAL":0},
            "max":{"LITERAL":2},"hidden":true,"candidates":{"SELECTOR":{"ref":"BOUND","var":"$objs"}}},
        "pileChooser":{"ref":"EACH_OPPONENT"},
        "body":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},
            "amount":{"COUNT":{"ref":"BOUND","var":"$take"}}}]})).unwrap();
    assert!(matches!(frun(&h, &c, &ins, &[]), FRun::Failed(_)));
    let zones = h.zones().clone();
    for id in [a, b] {
        h.knowledge_mut().add_known(&zones, id, p(1)).unwrap();
    }
    let req = frun(&h, &c, &ins, &[]).pending();
    assert_eq!(req.chooser, p(1));
    assert!(req.hidden);
    let mut answers = vec![ChoiceResponse::SubmitObjectSelection { objects: vec![a] }];
    let pick = frun(&h, &c, &ins, &answers).pending();
    let mut unseen = h.clone();
    unseen.t.h.cards.get_mut(&cb).unwrap().name = "Changed hidden sample".into();
    assert_eq!(
        pick,
        frun(&unseen, &sctx(1, None, &[a, b]), &ins, &answers).pending()
    );
    assert_eq!(pick.chooser, p(2));
    let ChoicePayload::ChooseOptionOrValue {
        allowed: AllowedValues::Texts(labels),
        ..
    } = pick.payload
    else {
        panic!("expected piles")
    };
    assert_eq!(
        labels,
        ["Face-up pile (1) — Public sample", "Face-down pile (1)"]
    );
    answers.push(ChoiceResponse::SubmitChoiceValue {
        value: ChoiceValue::Text(labels[1].clone()),
    });
    let out = frun(&h, &c, &ins, &answers).done();
    assert!(out.knowledge().can_identify(out.zones(), p(2), a).unwrap());
    assert!(!out.knowledge().can_identify(out.zones(), p(2), b).unwrap());
    assert_resume(&h, &c, &ins, &answers);
}

/// REQ-DSL-010, CR 201.4. Skip hidden names outside the registered domain.
#[test]
fn req_dsl_010_player_binding_word_and_replay() {
    use crate::zones::ZoneKind;
    use serde_json::json;
    let mut h = CHost::new();
    let name = "Synthetic, Test's Instrument";
    let id = h.t.h.card(1, ZoneKind::Library);
    let card = h.t.h.card_of(id);
    h.t.h.cards.get_mut(&card).unwrap().name = name.to_owned();
    let ctx = sctx(1, None, &[]);
    let ins:Instruction = serde_json::from_value(json!({"op":"CHOOSE_FROM","bind":"$word",
        "choice":{"kind":"CARD_NAME","chooser":{"ref":"CONTROLLER"}},
        "body":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},
            "amount":{"COUNT":{"zones":["LIBRARY"],"pred":"HAS_NAME","value":{"chosen":"$word"}}}}]})).unwrap();
    for (word, n) in [(name, 1), ("Sample", 0)] {
        let answers = [ChoiceResponse::SubmitCardName { name: word.into() }];
        assert_eq!(frun(&h, &ctx, &ins, &answers).done().life(1), h.life(1) + n);
        assert_resume(&h, &ctx, &ins, &answers);
    }
    let bad = [ChoiceResponse::SubmitCardName {
        name: "Synthetic".into(),
    }];
    assert!(matches!(frun(&h, &ctx, &ins, &bad), FRun::Failed(..)));
}

/// REQ-DSL-010, REQ-DSL-011. A registered but disallowed face must
/// not be accepted when a choice is resumed (CR 201.4).
#[test]
fn req_dsl_010_filtered_name_and_color_choices() {
    use serde_json::json;
    let h = CHost::new();
    let ctx = sctx(1, None, &[]);
    let step = |kind: &str, candidates: serde_json::Value| {
        serde_json::from_value::<Instruction>(json!(
            {"op":"CHOOSE_FROM","bind":"$word","choice":{"kind":kind,"chooser":{"ref":"CONTROLLER"},
            "candidates":candidates},"body":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":1}}]}
        ))
    };
    for predicate in [
        json!({"op":"NOT","condition":{"pred":"HAS_CARD_TYPE","value":{"name":"Land"}}}),
        json!({"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}}),
    ] {
        let ins = step("CARD_NAME", json!({"SELECTOR":predicate})).unwrap();
        let yes = [ChoiceResponse::SubmitCardName {
            name: "Synthetic, Test's Instrument".into(),
        }];
        assert_eq!(frun(&h, &ctx, &ins, &yes).done().life(1), h.life(1) + 1);
        assert_resume(&h, &ctx, &ins, &yes);
        let no = [ChoiceResponse::SubmitCardName {
            name: "Sample".into(),
        }];
        assert!(matches!(frun(&h, &ctx, &ins, &no), FRun::Failed(..)));
    }
    assert!(step("CARD_NAME", json!({"SELECTOR":{"pred":"IS_PLAYER"}})).is_err());
    assert!(step("COLOR", json!({"ENUM":["W","C"]})).is_err());
    assert!(step("COLOR", json!({"ENUM":["W","G"]})).is_ok());
}

/// REQ-DSL-010, REQ-DSL-011. CR 101.4, 118.12a. Each payer is asked
/// once in turn order before a single instruction for everyone unpaid.
#[test]
fn req_dsl_010_first_payer_stops_and_replays() {
    let h = CHost::with_players(4, 3);
    let c = sctx(1, None, &[]);
    let ins = Instruction::Unless {
        first_payer: Some("$first".into()),
        cost_x: None,
        cost_times: None,
        unpaid_bind: None,
        mana_cost_of: None,
        mana_cost_less: None,
        mandatory: None,
        if_paid: Some(vec![marker()]),
        payer: opponents(),
        cost: vec![CostAST::Forage],
        body: vec![marker(), marker()],
    };
    use ChoiceResponse::{No, Yes};
    let answers = [No, Yes];
    let out = frun(&h, &c, &ins, &answers).done();
    assert_eq!(out.t.h.unless_asks, vec![p(3), p(4)]);
    assert_eq!(
        bound(&out, "REMEMBER", "$first"),
        vec![vec![Referent::Player(p(4))]]
    );
    assert_resume(&h, &c, &ins, &answers);
    let none = [No, No, No];
    let unpaid = frun(&h, &c, &ins, &none).done();
    assert_eq!(unpaid.t.h.unless_asks, vec![p(3), p(4), p(2)]);
    assert_eq!(ops(&unpaid).len(), 2);
    assert_resume(&h, &c, &ins, &none);
}

#[test]
fn req_dsl_010_unpaid_group_stays_simultaneous_and_replays() {
    let h = CHost::with_players(4, 3);
    let c = sctx(1, None, &[]);
    let ins = Instruction::Unless {
        first_payer: None,
        cost_x: None,
        cost_times: None,
        unpaid_bind: Some("$unpaid".into()),
        mana_cost_of: None,
        mana_cost_less: None,
        mandatory: None,
        if_paid: None,
        payer: opponents(),
        cost: vec![CostAST::Forage],
        body: vec![marker()],
    };
    use ChoiceResponse::{No, Yes};
    let answers = [No, Yes, No];
    let out = frun(&h, &c, &ins, &answers).done();
    assert_eq!(out.t.h.unless_asks, vec![p(3), p(4), p(2)]);
    assert_eq!(
        bound(&out, "REMEMBER", "$unpaid"),
        vec![vec![Referent::Player(p(3)), Referent::Player(p(2))]]
    );
    assert_resume(&h, &c, &ins, &answers);
    let paid = frun(&h, &c, &ins, &[Yes, Yes, Yes]).done();
    assert!(ops(&paid).is_empty());
}
