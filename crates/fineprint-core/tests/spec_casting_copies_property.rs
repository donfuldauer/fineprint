// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Bounded, seeded property tests for copying spells and abilities on the stack and changing
//! targets (REQ-CAST-003; CR 707.10, 707.10c, 707.10d, 115.7a-e). Black-box: written from the
//! work-item brief only. The generator is a seeded xorshift defined in the support file (R3); no
//! system randomness.
//!
//! Every run goes through the support harness, whose procedure panics if a suspension or an
//! error changed the state, and whose driver checks the base hash at every suspension.

#[path = "spec_casting_copies_support.rs"]
mod support;

use std::collections::BTreeSet;

use fineprint_base::ids::PlayerId;
use fineprint_core::casting::{ChangeMode, ChangeOutcome, NewTargets, Proposal, TargetSlotSpec};
use fineprint_core::choice::{ChoiceResponse, ChoiceSession, ChoiceTarget};
use fineprint_core::txn::Transactional;
use support::*;

/// The number of generated cases per property.
const CASES: u64 = 400;

/// The pool every generated candidate list draws from (players first, ascending).
fn pool() -> Vec<ChoiceTarget> {
    let mut v = vec![tp(1), tp(2)];
    v.extend(tos(&[10, 11, 12, 13, 14, 15]));
    v
}

/// A random ascending subset of the pool.
fn random_candidates(rng: &mut Rng) -> Vec<ChoiceTarget> {
    pool().into_iter().filter(|_| rng.below(3) != 0).collect()
}

/// Random slot bounds.
fn random_bounds(rng: &mut Rng) -> (u64, u64) {
    [(1, 1), (0, 1), (1, 2), (2, 2), (0, 2), (1, 3)][rng.below(6) as usize]
}

/// 1..=3 random slots.
fn random_slots(rng: &mut Rng) -> Vec<TargetSlotSpec> {
    let n = 1 + rng.below(3) as usize;
    (0..n)
        .map(|_| {
            let (min, max) = random_bounds(rng);
            slot(min, max, &random_candidates(rng))
        })
        .collect()
}

/// A random distinct selection of 0..=`max_len` items from `from`, in random order.
fn random_distinct(rng: &mut Rng, from: &[ChoiceTarget], max_len: usize) -> Vec<ChoiceTarget> {
    let mut left = from.to_vec();
    let len = rng.below(max_len as u64 + 1) as usize;
    let mut out = Vec::new();
    while out.len() < len && !left.is_empty() {
        let i = rng.below(left.len() as u64) as usize;
        out.push(left.remove(i));
    }
    out
}

/// The slots the fake answers for `controller`.
fn effective_slots(f: &FakeStack, controller: PlayerId) -> Vec<TargetSlotSpec> {
    f.slots_for
        .get(&(ORIGINAL, controller.get()))
        .or_else(|| f.slots.get(&ORIGINAL))
        .cloned()
        .unwrap_or_default()
}

// REQ-CAST-003, CR 707.10d: for random slot tables (with a per-controller override) and random
// candidate lists (duplicates, unsorted, junk), copy_for_each makes exactly one copy per distinct
// candidate that is a candidate of every slot of the copier's table where each slot allows one
// target; each copy's every slot is [candidate]; questions are asked only while more than one
// candidate remains, over the remaining candidates ascending; the copies are in answer order.
#[test]
fn req_cast_003_property_copy_for_each_one_copy_per_legal_candidate_cr_707_10d() {
    let mut rng = Rng::new(0x66_0001);
    for case in 0..CASES {
        let slots = random_slots(&mut rng);
        let mut base = FakeStack::with_original(plain(vec![vec![to(10)]; slots.len()]), slots);
        let copier = if rng.coin() { P1 } else { P2 };
        if rng.below(3) == 0 {
            let n = base.slots[&ORIGINAL].len();
            let over: Vec<TargetSlotSpec> = (0..n)
                .map(|_| {
                    let (min, max) = random_bounds(&mut rng);
                    slot(min, max, &random_candidates(&mut rng))
                })
                .collect();
            base.slots_for.insert((ORIGINAL, copier.get()), over);
        }
        let mut cands = Vec::new();
        for _ in 0..rng.below(9) {
            let mut p = pool();
            p.push(to(20));
            cands.push(p[rng.below(p.len() as u64) as usize]);
        }
        let eff = effective_slots(&base, copier);
        let expected: BTreeSet<ChoiceTarget> = cands
            .iter()
            .copied()
            .filter(|c| {
                eff.iter()
                    .all(|s| s.min <= 1 && 1 <= s.max && s.candidates.contains(c))
            })
            .collect();

        // Drive, picking a random remaining candidate at every question.
        let op = for_each_op(ORIGINAL, copier, &cands);
        let mut answers: Vec<ChoiceResponse> = Vec::new();
        let mut remaining: Vec<ChoiceTarget> = expected.iter().copied().collect();
        let mut order = Vec::new();
        while remaining.len() > 1 {
            let p = pending_after(&base, &op, &answers);
            assert_eq!(p.chooser, copier, "case {case}");
            let (req_slots, may_keep_illegal) = targets_payload(&p);
            assert!(!may_keep_illegal, "case {case}");
            assert_eq!(req_slots.len(), 1, "case {case}");
            assert_eq!((req_slots[0].min, req_slots[0].max), (1, 1), "case {case}");
            assert_eq!(
                req_slots[0].legal, remaining,
                "case {case}: remaining, ascending"
            );
            let c = remaining.remove(rng.below(remaining.len() as u64) as usize);
            order.push(c);
            answers.push(pick(c));
        }
        order.extend(remaining);
        let run = drive(&base, &op, &answers);
        let copies = for_each_copies(&run);
        assert_eq!(
            copies.len(),
            expected.len(),
            "case {case}: one copy per legal candidate"
        );
        let got: Vec<ChoiceTarget> = copies.iter().map(|(c, _)| *c).collect();
        assert_eq!(got, order, "case {case}: creation order");
        for (i, (c, id)) in copies.iter().enumerate() {
            assert!(
                eff.iter().all(|s| s.candidates.contains(c)),
                "case {case}: copy target {c:?} outside a slot's candidates"
            );
            let v = &run.state.stack[base.stack.len() + i];
            assert_eq!(v.id, *id, "case {case}");
            assert_eq!(v.controller, copier, "case {case}");
            assert_eq!(v.proposal.targets, vec![vec![*c]; eff.len()], "case {case}");
        }
        if expected.is_empty() {
            assert_unchanged(&run, &base, &format!("case {case}"));
        }
        assert!(run.state.cast_events.is_empty(), "case {case}");
    }
}

/// The brief's CHOOSE_TARGETS validator model: one list per slot, each list distinct, every
/// target in the slot's `legal` or `current` (may_keep_illegal), the count within min..=max.
fn validator_accepts(
    answer: &[Vec<ChoiceTarget>],
    slots: &[(u64, u64, Vec<ChoiceTarget>, Vec<ChoiceTarget>)],
) -> bool {
    answer.len() == slots.len()
        && answer
            .iter()
            .zip(slots)
            .all(|(a, (min, max, legal, current))| {
                let set: BTreeSet<&ChoiceTarget> = a.iter().collect();
                set.len() == a.len()
                    && (*min..=*max).contains(&(a.len() as u64))
                    && a.iter().all(|t| legal.contains(t) || current.contains(t))
            })
}

/// A random answer to a CHOOSE_TARGETS request with `slots`: usually one list per slot drawn
/// from legal, current and junk targets; sometimes a wrong list count or a duplicate.
fn random_answer(
    rng: &mut Rng,
    slots: &[(u64, u64, Vec<ChoiceTarget>, Vec<ChoiceTarget>)],
) -> Vec<Vec<ChoiceTarget>> {
    let mut lists: Vec<Vec<ChoiceTarget>> = slots
        .iter()
        .map(|(_, max, legal, current)| {
            let mut from: Vec<ChoiceTarget> = legal.clone();
            for c in current {
                if !from.contains(c) {
                    from.push(*c);
                }
            }
            if rng.below(4) == 0 {
                from.push(to(30 + rng.below(3)));
            }
            if rng.coin() && !current.is_empty() {
                // Often keep most of the current targets.
                let mut a = current.clone();
                if rng.coin() {
                    a.pop();
                    if let Some(&t) = from.get(rng.below(from.len().max(1) as u64) as usize) {
                        a.push(t);
                    }
                }
                a
            } else {
                random_distinct(rng, &from, *max as usize + 1)
            }
        })
        .collect();
    match rng.below(12) {
        0 => {
            lists.pop();
        }
        1 => lists.push(vec![to(10)]),
        2 => {
            if let Some(l) = lists.first_mut()
                && let Some(&t) = l.first()
            {
                l.push(t);
            }
        }
        _ => {}
    }
    lists
}

// REQ-CAST-003, CR 601.2c, 707.10c, 115.7d, 115.7e, R12: for random slot tables, original targets and
// answers to the MayChoose request, an answer the validator accepts (one list per slot, distinct,
// each target legal or a kept current target, original count per slot) makes a copy whose targets
// equal the answer; an answer it rejects creates nothing and leaves the session hash unchanged.
// Every suspension and error leaves the state hash unchanged (checked by the harness).
#[test]
fn req_cast_003_property_may_choose_answer_is_the_copys_targets_cr_707_10c() {
    let mut rng = Rng::new(0x66_0002);
    let (mut accepted, mut rejected) = (0u64, 0u64);
    let mut count_changes = 0;
    for case in 0..CASES {
        let slots = random_slots(&mut rng);
        // Original targets: within each slot's bounds, from the pool plus two objects that are never
        // candidates (illegal now).
        let mut from = pool();
        from.push(to(16));
        from.push(to(17));
        let targets: Vec<Vec<ChoiceTarget>> = slots
            .iter()
            .map(|s| {
                loop {
                    let t = random_distinct(&mut rng, &from, s.max as usize);
                    if (s.min..=s.max).contains(&(t.len() as u64)) {
                        break t;
                    }
                }
            })
            .collect();
        let copier = if rng.coin() { P1 } else { P2 };
        let modes = vec![rng.below(4) as u32];
        let base = FakeStack::with_original(
            Proposal {
                modes: modes.clone(),
                ..plain(targets.clone())
            },
            slots.clone(),
        );
        let op = copy_op(ORIGINAL, copier, NewTargets::MayChoose);
        let p = pending_after(&base, &op, &[]);
        let (req_slots, may_keep_illegal) = targets_payload(&p);
        assert!(may_keep_illegal, "case {case}");
        assert_eq!(p.chooser, copier, "case {case}");
        assert_eq!(req_slots.len(), slots.len(), "case {case}");
        let mut model = Vec::new();
        let mut casting = Vec::new();
        for ((r, s), cur) in req_slots.iter().zip(&slots).zip(&targets) {
            assert_eq!(r.legal, s.candidates, "case {case}: legal");
            assert_eq!(&r.current, cur, "case {case}: current");
            let count = cur.len() as u64;
            assert_eq!((r.min, r.max), (count, count), "case {case}: bounds");
            model.push((count, count, s.candidates.clone(), cur.clone()));
            casting.push((s.min, s.max, s.candidates.clone(), cur.clone()));
        }
        // Generate against the original casting range so legal casting choices
        // with the wrong count for this particular copy are still exercised.
        let answer = random_answer(&mut rng, &casting);
        let ok = validator_accepts(&answer, &model);
        if validator_accepts(&answer, &casting) && !ok {
            count_changes += 1;
        }
        match try_drive(&base, &op, &[select_vec(answer.clone())]) {
            Ok(run) => {
                assert!(ok, "case {case}: {answer:?} accepted, the model rejects it");
                let (_, proposal) = copied(&run);
                assert_eq!(proposal.targets, answer, "case {case}: the copy's targets");
                assert_eq!(proposal.modes, modes, "case {case}: modes");
                assert_eq!(run.state.stack.len(), base.stack.len() + 1, "case {case}");
                assert!(run.state.cast_events.is_empty(), "case {case}");
                accepted += 1;
            }
            Err(rej) => {
                assert!(
                    !ok,
                    "case {case}: {answer:?} rejected ({:?}), the model accepts it",
                    rej.error
                );
                assert_eq!(rej.hash_after, base.state_hash(), "case {case}");
                assert_eq!(
                    rej.still_pending.as_ref(),
                    Some(&rej.pending),
                    "case {case}"
                );
                rejected += 1;
            }
        }
    }
    assert!(count_changes > 0, "no otherwise valid count changes");
    assert!(accepted > CASES / 10, "accepted {accepted}");
    assert!(rejected > CASES / 10, "rejected {rejected}");
}

// REQ-CAST-003, CR 115.7a, 115.7b, 115.7c, 115.7e, R12: for random slot tables, current targets,
// modes and answers, change_targets accepts exactly the answers the validator accepts (legal =
// the controller's candidates without the slot's current targets, plus the kept current ones;
// count = the current count) and whose number of new targets fits the mode (All: none or every
// position, One: at most one, Any: any), a slot's kept targets counting as kept wherever they
// are; the result is the answer as given; a rejected answer changes nothing.
#[test]
fn req_cast_003_property_change_targets_modes_cr_115_7a_115_7c() {
    let mut rng = Rng::new(0x66_0003);
    let (mut changed, mut unchanged, mut rejected) = (0u64, 0u64, 0u64);
    for case in 0..CASES {
        let slots = random_slots(&mut rng);
        let mut from = pool();
        from.push(to(16));
        let targets: Vec<Vec<ChoiceTarget>> = slots
            .iter()
            .map(|s| {
                loop {
                    let t = random_distinct(&mut rng, &from, s.max as usize);
                    if (s.min..=s.max).contains(&(t.len() as u64)) {
                        break t;
                    }
                }
            })
            .collect();
        if targets.iter().all(Vec::is_empty) {
            // An object with no targets: nothing to change; see docs/DECISIONS.md, "#66 FP-064 —
            // change_targets on an object with no targets (spec tests)".
            continue;
        }
        let base = FakeStack::with_original(plain(targets.clone()), slots.clone());
        let mode = [ChangeMode::All, ChangeMode::One, ChangeMode::Any][rng.below(3) as usize];
        let chooser = if rng.coin() { P1 } else { P2 };
        let op = change_op(ORIGINAL, chooser, mode);
        let p = pending_after(&base, &op, &[]);
        let (req_slots, may_keep_illegal) = targets_payload(&p);
        assert!(may_keep_illegal, "case {case}");
        assert_eq!(p.chooser, chooser, "case {case}");
        let model: Vec<(u64, u64, Vec<ChoiceTarget>, Vec<ChoiceTarget>)> = req_slots
            .iter()
            .zip(&slots)
            .zip(&targets)
            .map(|((r, s), cur)| {
                let want_legal: Vec<ChoiceTarget> = s
                    .candidates
                    .iter()
                    .copied()
                    .filter(|c| !cur.contains(c))
                    .collect();
                assert_eq!(r.legal, want_legal, "case {case}: legal");
                assert_eq!(&r.current, cur, "case {case}: current");
                let n = cur.len() as u64;
                assert_eq!((r.min, r.max), (n, n), "case {case}: bounds");
                (n, n, r.legal.clone(), r.current.clone())
            })
            .collect();
        let answer = random_answer(&mut rng, &model);
        let total: usize = targets.iter().map(Vec::len).sum();
        let valid = validator_accepts(&answer, &model);
        let new_count: usize = if valid {
            answer
                .iter()
                .zip(&targets)
                .map(|(a, cur)| a.iter().filter(|t| !cur.contains(t)).count())
                .sum()
        } else {
            0
        };
        let mode_ok = match mode {
            ChangeMode::All => new_count == 0 || new_count == total,
            ChangeMode::One => new_count <= 1,
            ChangeMode::Any => true,
        };
        match try_drive(&base, &op, &[select_vec(answer.clone())]) {
            Ok(run) => {
                assert!(
                    valid && mode_ok,
                    "case {case}: {mode:?} {answer:?} accepted"
                );
                match change_outcome(&run) {
                    ChangeOutcome::Changed { targets: got } => {
                        assert!(new_count > 0, "case {case}: Changed with no new target");
                        assert_eq!(got, answer, "case {case}: the answer as given");
                        assert_eq!(run.state.mutations.len(), 1, "case {case}: one retarget");
                        changed += 1;
                    }
                    ChangeOutcome::Unchanged => {
                        assert_eq!(new_count, 0, "case {case}: Unchanged with a new target");
                        assert_unchanged(&run, &base, &format!("case {case}"));
                        unchanged += 1;
                    }
                    ChangeOutcome::NotOnStack => panic!("case {case}: NotOnStack"),
                }
            }
            Err(rej) => {
                assert!(
                    !(valid && mode_ok),
                    "case {case}: {mode:?} {answer:?} rejected: {:?}",
                    rej.error
                );
                assert_eq!(rej.hash_after, base.state_hash(), "case {case}");
                assert_eq!(
                    rej.still_pending.as_ref(),
                    Some(&rej.pending),
                    "case {case}"
                );
                rejected += 1;
            }
        }
    }
    assert!(
        changed > 0 && unchanged > 0 && rejected > 0,
        "{changed} {unchanged} {rejected}"
    );
}

// REQ-CAST-003, CR 707.10, 707.10d, R3: the same random inputs and answers give the same run
// twice, and permuting the copy-for-each candidate list never changes the result.
#[test]
fn req_cast_003_property_runs_deterministic_cr_707_10d() {
    let mut rng = Rng::new(0x66_0004);
    for case in 0..CASES / 4 {
        let slots = random_slots(&mut rng);
        let base = FakeStack::with_original(plain(vec![vec![to(10)]; slots.len()]), slots);
        let mut cands: Vec<ChoiceTarget> = pool().into_iter().filter(|_| rng.coin()).collect();
        let op = for_each_op(ORIGINAL, P2, &cands);
        // Always pick the highest remaining candidate.
        let mut answers = Vec::new();
        loop {
            let s = ChoiceSession::replay(
                base.clone(),
                Box::new(procedure(op.clone())) as Proc,
                &answers,
            )
            .expect("replay");
            match s.pending() {
                Some(p) => {
                    let (sl, _) = targets_payload(p);
                    answers.push(pick(*sl[0].legal.last().expect("a candidate")));
                }
                None => break,
            }
        }
        let a = drive(&base, &op, &answers);
        let b = drive(&base, &op, &answers);
        assert_eq!(a, b, "case {case}");
        // Reverse and rotate the candidates.
        cands.reverse();
        if !cands.is_empty() {
            let k = rng.below(cands.len() as u64) as usize;
            cands.rotate_left(k);
        }
        let c = drive(&base, &for_each_op(ORIGINAL, P2, &cands), &answers);
        assert_eq!(c.out(), a.out(), "case {case}");
        assert_eq!(c.final_hash, a.final_hash, "case {case}");
        assert_eq!(c.requests, a.requests, "case {case}");
    }
}
