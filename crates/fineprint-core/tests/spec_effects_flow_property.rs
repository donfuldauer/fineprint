// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Seeded property tests for the control-flow family of `fineprint_core::effects`
//! (`execute_flow_instruction`; REQ-DSL-010, REQ-CORE-006), written from the #63 FP-061 brief
//! only. Deterministic seeds only (R3): (1) FOR_EACH visits each selected object once, in
//! ascending ObjectId, whatever the order and duplicates of the selection; (2) REPEAT N runs its
//! body N times for N in 0..=50; (3) REPEAT_WHILE with a counter condition runs min(k, maxIter)
//! times and faults iff k > maxIter; (4) arbitrary generated instruction trees of bounded depth
//! never panic and run identically twice (R12, REQ-CORE-006).

mod spec_effects_flow_support;

use std::collections::BTreeSet;

use fineprint_base::ids::ObjectId;
use spec_effects_flow_support::*;

const CASES: u64 = 64;

/// Property 1 (REQ-DSL-010; CR 608.2h): FOR_EACH visits each object once, ascending.
#[test]
fn prop1_for_each_visits_each_object_once_ascending_req_dsl_010_cr_608_2h() {
    for seed in 0..CASES {
        let mut rng = Lcg::new(0xF0_0063 + seed);
        let mut h = CHost::with(2, P1, seed);
        let n = rng.range(0, 8);
        let objs: Vec<ObjectId> = (0..n)
            .map(|_| h.creature(if rng.coin() { P1 } else { P2 }))
            .collect();
        let mut selection: Vec<ObjectId> = Vec::new();
        for o in &objs {
            if rng.coin() {
                selection.push(*o);
                if rng.coin() {
                    selection.push(*o);
                }
            }
        }
        for i in (1..selection.len()).rev() {
            let j = usize::try_from(rng.below(i as u64 + 1)).expect("fits");
            selection.swap(i, j);
        }
        let want: Vec<ObjectId> = selection
            .iter()
            .copied()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let c = bind(ctx(P1), "x", ro(&selection));
        let r = frun(
            h,
            &c,
            &for_each(EventSubject::Object(sel("x")), None, vec![gain(0)]),
        )
        .ok();
        let got: Vec<Option<Vec<Referent>>> = bound(&r.nested(), "$it");
        let want: Vec<Option<Vec<Referent>>> = want
            .iter()
            .map(|o| Some(vec![Referent::Object(*o)]))
            .collect();
        assert_eq!(got, want, "seed {seed}: selection {selection:?}");
    }
}

/// Property 2 (REQ-DSL-010): REPEAT N runs the body exactly N times, for N in 0..=50.
#[test]
fn prop2_repeat_runs_n_times_req_dsl_010() {
    for n in 0..=50i64 {
        let r = frun(CHost::new(), &ctx(P1), &repeat(lit(n), vec![gain(1)])).ok();
        let runs = usize::try_from(n).expect("n >= 0");
        assert_eq!(r.nested().len(), runs, "REPEAT {n}");
        assert_eq!(r.after.life(P1), 20 + n);
    }
}

/// Property 3 (REQ-DSL-010; SRS §14.4.5 loop safety): REPEAT_WHILE "life below 20 + k: gain 1"
/// runs min(k, maxIter) times; it faults iff k > maxIter, never truncating silently.
#[test]
fn prop3_repeat_while_bounded_or_faults_req_dsl_010() {
    for seed in 0..CASES {
        let mut rng = Lcg::new(0xA0_0063 + seed);
        let k = rng.range(0, 14);
        let m = u32::try_from(rng.range(1, 10)).expect("fits");
        let i = repeat_while(compare(Cmp::Lt, my_life(), lit(20 + k)), m, vec![gain(1)]);
        let r = frun(CHost::new(), &ctx(P1), &i);
        let runs = k.min(i64::from(m));
        assert_eq!(
            r.nested().len(),
            usize::try_from(runs).expect("fits"),
            "k {k} m {m}"
        );
        assert_eq!(r.after.life(P1), 20 + runs, "k {k} m {m}");
        if k > i64::from(m) {
            assert_eq!(
                r.out,
                Err(ChoiceError::Procedure(format!(
                    "engine fault: REPEAT_WHILE exceeded maxIter {m}"
                ))),
                "k {k} m {m}"
            );
        } else {
            assert_eq!(r.out, Ok(()), "k {k} m {m}");
        }
    }
}

/// A random instruction tree of depth at most `depth` (bounded work: counts at most 2).
fn random_instr(rng: &mut Lcg, depth: u32) -> Instruction {
    let leaf = depth == 0 || rng.below(3) == 0;
    if leaf {
        return match rng.below(5) {
            0 => gain(rng.range(-1, 3)),
            1 => draw1(),
            2 => native(),
            3 => remember(
                "test.k",
                if rng.coin() {
                    MemoryStore::Memory
                } else {
                    MemoryStore::Linked
                },
                RememberSource::Value(lit(rng.range(-5, 5))),
            ),
            _ => remember(
                "test.o",
                MemoryStore::Memory,
                RememberSource::Objects(sel("x")),
            ),
        };
    }
    let body = |rng: &mut Lcg| -> Vec<Instruction> {
        let n = rng.range(1, 2);
        (0..n).map(|_| random_instr(rng, depth - 1)).collect()
    };
    match rng.below(10) {
        0 => if_(
            if rng.coin() { truth() } else { falsity() },
            body(rng),
            if rng.coin() { Some(body(rng)) } else { None },
        ),
        1 => for_each(
            if rng.coin() {
                EventSubject::Object(sel("x"))
            } else {
                EventSubject::Players(PlayerGroup::AllPlayers)
            },
            if rng.coin() { Some("$e") } else { None },
            body(rng),
        ),
        2 => repeat(lit(rng.range(-1, 2)), body(rng)),
        3 => repeat_while(
            compare(Cmp::Lt, my_life(), lit(20 + rng.range(0, 3))),
            u32::try_from(rng.range(1, 2)).expect("fits"),
            body(rng),
        ),
        4 => may(if rng.coin() { you() } else { psel("p") }, body(rng)),
        5 => unless(you(), vec![pay_life(1)], body(rng)),
        6 => {
            let n = rng.range(1, 2);
            let modes: Vec<InstructionMode> =
                (0..n).map(|k| mode(&format!("m{k}"), body(rng))).collect();
            let max = u32::try_from(rng.range(0, n)).expect("fits");
            let min = u32::try_from(rng.range(0, i64::from(max))).expect("fits");
            choose_mode(you(), min, max, modes)
        }
        7 => vote(
            all_players(),
            spec(
                you(),
                rng.pick(&[ChoiceKind::YesNo, ChoiceKind::Player, ChoiceKind::Number]),
            ),
            "test.v",
        ),
        8 => cce(vec![rule_fx()], DurationAST::UntilEndOfTurn, None),
        _ => gain(1),
    }
}

/// Property 4 (R12, REQ-DSL-010, REQ-CORE-006): random instruction trees of depth at most 3
/// never panic (any outcome, error or not, is a value), answering every question with its
/// default, and the same tree runs identically twice.
#[test]
fn prop4_random_trees_never_panic_and_are_deterministic_req_dsl_010_req_core_006() {
    for seed in 0..(CASES * 4) {
        let mut rng = Lcg::new(0xB0_0063 + seed);
        let i = random_instr(&mut rng, 3);
        let make = || {
            let mut h = CHost::with(2, P1, seed);
            h.pay = if seed % 2 == 0 {
                PayKnob::Paid
            } else {
                PayKnob::Unpaid
            };
            let src = h.artifact(P1);
            let o = h.creature(P2);
            h.s.h.library(P1, &[Card::Land, Card::Land]);
            let c = bind(bind(sctx(P1, src), "x", ro(&[o])), "p", rp(&[P2]));
            crun_defaults(h, Entry::Flow, &c, &i)
        };
        let (a, b) = (make(), make());
        assert_eq!(a.out, b.out, "seed {seed}: {i:?}");
        assert_eq!(a.hash, b.hash, "seed {seed}");
        assert_eq!(a.calls(), b.calls(), "seed {seed}");
    }
}
