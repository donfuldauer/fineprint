// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Deterministic property tests for resolution (REQ-CAST-002, REQ-NET-003; CR 608.1, 608.2a-n,
//! 608.3a-f, 603.4, 603.5, 113.7a, 702.34a, 702.180a, 702.27a, 716.3d, 721.3d, 702.192a,
//! 702.103e, 702.140b-c, 707.10f).
//!
//! Black-box: written from the work-item brief only, against the pinned public API of
//! `fineprint_core::resolve`. Cases are generated from a fixed integer seed with a small
//! xorshift generator (no new dependency, R3); every case is checked against an oracle written
//! from the brief's S1-S10 and against the brief's invariants. Synthetic objects only (R5).

#[path = "spec_resolve_support.rs"]
mod support;

use fineprint_core::choice::{ChoiceError, ChoiceResponse, ChoiceTarget, Interrupt, Status};
use fineprint_core::resolve::*;
use fineprint_core::txn::Transactional;
use support::*;

const SEED: u64 = 0x5eed_0608_2b2a_0001;
const CASES: usize = 1500;

/// xorshift64.
#[derive(Clone)]
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    /// True with probability 1/n.
    fn one_in(&mut self, n: u64) -> bool {
        self.below(n) == 0
    }

    fn coin(&mut self) -> bool {
        self.below(2) == 0
    }
}

// ---------------------------------------------------------------------------------------------
// generation
// ---------------------------------------------------------------------------------------------

fn gen_target(rng: &mut Rng) -> ChoiceTarget {
    if rng.one_in(4) {
        tp(1 + rng.below(2))
    } else {
        to(1 + rng.below(4))
    }
}

fn gen_exile(rng: &mut Rng) -> Option<ExileInstead> {
    match rng.below(4) {
        0 => Some(ExileInstead::Flashback),
        1 => Some(ExileInstead::Harmonize),
        _ => None,
    }
}

/// A random fake with one entry on top (sometimes over another entry).
fn gen_case(rng: &mut Rng) -> Fake {
    let n_instr = rng.below(4) as usize;
    let mut entry = match rng.below(4) {
        0 => {
            let mut f = SpellFacts::instant_or_sorcery();
            f.is_copy = rng.one_in(3);
            f.exile_instead = gen_exile(rng);
            f.adventure = rng.one_in(3);
            f.omen = rng.one_in(3);
            f.paradigm = rng.one_in(3);
            f.buyback_paid = rng.one_in(3);
            spell(TOP, f)
        }
        1 => {
            let kind = match rng.below(4) {
                0 => PermanentSpellKind::Plain,
                1 => PermanentSpellKind::Aura,
                2 => PermanentSpellKind::BestowedAura,
                _ => PermanentSpellKind::Mutating,
            };
            let mut f = SpellFacts::permanent(kind);
            f.is_copy = rng.one_in(3);
            f.adventure = rng.one_in(4);
            f.buyback_paid = rng.one_in(4);
            spell(TOP, f)
        }
        2 => activated(TOP),
        _ => {
            let source = if rng.one_in(4) { None } else { Some(SOURCE) };
            triggered(TOP, source, rng.coin(), rng.coin())
        }
    };
    entry.instructions = instructions(n_instr);
    let is_permanent = matches!(&entry.kind, EntryKind::Spell(f) if f.permanent.is_some());
    // Targets: permanent spells get distinct slots (the lowest-slot rule needs a unique
    // lowest slot); others may repeat a slot or a target.
    let n_targets = rng.below(5);
    let mut slots: Vec<u32> = Vec::new();
    for _ in 0..n_targets {
        let mut slot = rng.below(4) as u32;
        if is_permanent {
            while slots.contains(&slot) {
                slot = (slot + 1) % 8;
            }
        }
        slots.push(slot);
        let t = gen_target(rng);
        if !entry.targets.contains(&rec(slot, t)) {
            entry.targets.push(rec(slot, t));
        }
    }

    let mut fake = Fake::new();
    if rng.one_in(4) {
        fake.stack.push(instant(50));
    }
    fake.stack.push(entry.clone());
    fake.source_in_zone = !rng.one_in(3);
    for r in &entry.targets {
        if rng.one_in(3) {
            fake.target_zone.insert(*r, false);
        }
        if rng.one_in(3) {
            fake.match_current.insert(*r, false);
        }
        if rng.one_in(3) {
            fake.match_last_known.insert(*r, false);
        }
    }
    fake.if_current = !rng.one_in(3);
    fake.if_last_known = !rng.one_in(3);
    fake.enter_ok = !rng.one_in(4);
    fake.merge_asks = rng.one_in(3);
    for i in 0..n_instr {
        match rng.below(6) {
            0 => {
                fake.hooks.insert(i, Hook::Ask);
            }
            1 => {
                fake.hooks.insert(i, Hook::LeaveStack);
            }
            2 => {
                fake.hooks.insert(i, Hook::RewriteEntry);
            }
            _ => {}
        }
    }
    fake.marker = rng.below(3);
    fake
}

// ---------------------------------------------------------------------------------------------
// adaptive driver
// ---------------------------------------------------------------------------------------------

struct Done {
    result: Result<(ResolveOutcome, Fake), ChoiceError>,
    final_hash: Option<fineprint_base::hash::Digest>,
    calls: Vec<Call>,
    /// The answer given to the optional-trigger request (CR 603.5), if one was asked.
    optional_answer: Option<bool>,
    asks: usize,
}

/// Drives a session answering every pending request with a random YES/NO from `rng`; checks
/// that the base hash is unchanged and the suspended run left its state unchanged whenever a
/// request is pending (REQ-NET-003).
fn drive_random(fake: &Fake, rng: &mut Rng) -> Done {
    let base = fake.state_hash();
    let mut session = match start(fake) {
        Ok(s) => s,
        Err(e) => {
            let probe = fake.log.probe().expect("probe");
            assert_eq!(probe.before, probe.after, "state changed on error");
            return Done {
                result: Err(e),
                final_hash: None,
                calls: fake.log.calls(),
                optional_answer: None,
                asks: 0,
            };
        }
    };
    let mut optional_answer = None;
    let mut asks = 0;
    loop {
        let pending = match session.status() {
            Status::Pending(p) => p.clone(),
            Status::Done { state, output } => {
                return Done {
                    result: Ok((*output, state.clone())),
                    final_hash: Some(session.state_hash()),
                    calls: fake.log.calls(),
                    optional_answer,
                    asks,
                };
            }
        };
        assert_eq!(
            session.state_hash(),
            base,
            "base hash changed while pending"
        );
        let probe = fake.log.probe().expect("probe");
        assert!(matches!(probe.result, Err(Interrupt::Pending(_))));
        assert_eq!(probe.before, probe.after, "state changed on Interrupt");
        let yes = rng.coin();
        if pending.reason.cr == "CR 603.5" {
            assert_eq!(asks, 0, "the optional ask must come first");
            optional_answer = Some(yes);
        }
        asks += 1;
        let a = if yes {
            ChoiceResponse::Yes
        } else {
            ChoiceResponse::No
        };
        if let Err(e) = session.submit(pending.request_id, a) {
            return Done {
                result: Err(e),
                final_hash: None,
                calls: fake.log.calls(),
                optional_answer,
                asks,
            };
        }
    }
}

// ---------------------------------------------------------------------------------------------
// oracle (from the brief's S1-S10 only)
// ---------------------------------------------------------------------------------------------

fn oracle_route(f: &SpellFacts, resolved: bool) -> FinalRoute {
    match f.exile_instead {
        Some(ExileInstead::Flashback) => return FinalRoute::Exile(ExileReason::Flashback),
        Some(ExileInstead::Harmonize) => return FinalRoute::Exile(ExileReason::Harmonize),
        None => {}
    }
    if !resolved || f.permanent.is_some() {
        return FinalRoute::Graveyard;
    }
    if f.adventure {
        FinalRoute::Exile(ExileReason::Adventure)
    } else if f.omen {
        FinalRoute::ShuffleIntoLibrary
    } else if f.paradigm {
        FinalRoute::Exile(ExileReason::Paradigm)
    } else if f.buyback_paid {
        FinalRoute::Hand
    } else {
        FinalRoute::Graveyard
    }
}

fn oracle_check(fake: &Fake, e: &StackEntry) -> TargetCheck {
    let view = expected_view(fake, e);
    let mut c = TargetCheck::default();
    for r in &e.targets {
        let zone = fake.target_zone.get(r).copied().unwrap_or(true);
        let map = match view {
            SourceView::Current => &fake.match_current,
            SourceView::LastKnown => &fake.match_last_known,
        };
        if zone && map.get(r).copied().unwrap_or(true) {
            c.legal.push(*r);
        } else {
            c.illegal.push(*r);
        }
    }
    c
}

#[derive(Debug, PartialEq, Eq)]
enum Expect {
    Error,
    Outcome {
        outcome: ResolveOutcome,
        finals: Vec<Call>,
        executed: Vec<usize>,
    },
}

fn ability_ceased(reason: Option<NoResolveReason>) -> ResolveOutcome {
    match reason {
        Some(reason) => ResolveOutcome::DidNotResolve {
            object: oid(TOP),
            reason,
            route: FinalRoute::AbilityCeased,
        },
        None => ResolveOutcome::Resolved {
            object: oid(TOP),
            route: FinalRoute::AbilityCeased,
        },
    }
}

fn oracle(fake: &Fake, optional_answer: Option<bool>) -> Expect {
    let e = fake.stack.last().unwrap().clone();
    let id = e.id;
    let view = expected_view(fake, &e);
    let removed = |reason| Expect::Outcome {
        outcome: ability_ceased(Some(reason)),
        finals: vec![Call::RemoveAbility(id)],
        executed: vec![],
    };
    // CR 608.2a, 603.4
    if let EntryKind::Triggered(_) = &e.kind
        && e.has_intervening_if
    {
        let holds = match view {
            SourceView::Current => fake.if_current,
            SourceView::LastKnown => fake.if_last_known,
        };
        if !holds {
            return removed(NoResolveReason::InterveningIfFalse);
        }
    }
    // CR 608.2b, 608.3b
    let c = oracle_check(fake, &e);
    let mut permanent_as_creature = false;
    if c.all_illegal() {
        match &e.kind {
            EntryKind::Triggered(_) | EntryKind::Activated => {
                return removed(NoResolveReason::AllTargetsIllegal);
            }
            EntryKind::Spell(f) => match f.permanent {
                None | Some(PermanentSpellKind::Plain) | Some(PermanentSpellKind::Aura) => {
                    let route = oracle_route(f, false);
                    return Expect::Outcome {
                        outcome: ResolveOutcome::DidNotResolve {
                            object: id,
                            reason: NoResolveReason::AllTargetsIllegal,
                            route,
                        },
                        finals: vec![Call::MoveSpell(id, destination_of(route).unwrap())],
                        executed: vec![],
                    };
                }
                Some(_) => permanent_as_creature = true,
            },
        }
    }
    // CR 603.5
    if let EntryKind::Triggered(t) = &e.kind
        && t.optional
    {
        assert!(
            optional_answer.is_some(),
            "an optional trigger was not asked"
        );
        if optional_answer == Some(false) {
            return removed(NoResolveReason::OptionalDeclined);
        }
    } else {
        assert!(
            optional_answer.is_none(),
            "asked an optional choice of {e:?}"
        );
    }
    let n = e.instructions.len();
    match &e.kind {
        EntryKind::Spell(f) if f.permanent.is_some() => {
            // CR 608.3
            let kind = f.permanent.unwrap();
            let lowest = c.legal.iter().min_by_key(|r| r.slot).map(|r| r.target);
            let attach = match (kind, permanent_as_creature) {
                (PermanentSpellKind::Aura | PermanentSpellKind::BestowedAura, false) => lowest,
                (PermanentSpellKind::Mutating, false) => match lowest {
                    Some(ChoiceTarget::Player(_)) => return Expect::Error,
                    Some(ChoiceTarget::Object(o)) => {
                        return Expect::Outcome {
                            outcome: ResolveOutcome::Resolved {
                                object: id,
                                route: FinalRoute::Merged { into: o },
                            },
                            finals: vec![Call::Merge(id, o)],
                            executed: vec![],
                        };
                    }
                    None => None,
                },
                _ => None,
            };
            let m = EntryMode {
                attach_to: attach,
                as_token: f.is_copy,
            };
            if fake.enter_ok {
                Expect::Outcome {
                    outcome: ResolveOutcome::Resolved {
                        object: id,
                        route: FinalRoute::Battlefield {
                            token: f.is_copy,
                            attached_to: attach,
                        },
                    },
                    finals: vec![Call::Enter(id, m)],
                    executed: vec![],
                }
            } else {
                Expect::Outcome {
                    outcome: ResolveOutcome::Resolved {
                        object: id,
                        route: FinalRoute::Graveyard,
                    },
                    finals: vec![
                        Call::Enter(id, m),
                        Call::MoveSpell(id, SpellDestination::Graveyard),
                    ],
                    executed: vec![],
                }
            }
        }
        kind => {
            // CR 608.2c, 608.2m, 608.2n
            let executed: Vec<usize> = (0..n).collect();
            let left = fake.hooks.values().any(|h| *h == Hook::LeaveStack);
            if left {
                return Expect::Outcome {
                    outcome: ResolveOutcome::Resolved {
                        object: id,
                        route: FinalRoute::LeftTheStack,
                    },
                    finals: vec![],
                    executed,
                };
            }
            match kind {
                EntryKind::Spell(f) => {
                    let route = oracle_route(f, true);
                    Expect::Outcome {
                        outcome: ResolveOutcome::Resolved { object: id, route },
                        finals: vec![Call::MoveSpell(id, destination_of(route).unwrap())],
                        executed,
                    }
                }
                _ => Expect::Outcome {
                    outcome: ability_ceased(None),
                    finals: vec![Call::RemoveAbility(id)],
                    executed,
                },
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// properties
// ---------------------------------------------------------------------------------------------

/// REQ-CAST-002, CR 608.2b: `legal` and `illegal` partition `targets` in order, and
/// `all_illegal` iff non-empty with no legal target.
#[test]
fn prop_recheck_partitions_in_order() {
    let mut rng = Rng(SEED);
    for case in 0..CASES {
        let fake = gen_case(&mut rng);
        let e = fake.stack.last().unwrap().clone();
        let c = recheck_targets(&fake, &e);
        assert_eq!(c, oracle_check(&fake, &e), "case {case}: {e:?}");
        // Partition in order: merging by position in `targets` rebuilds the list.
        let (mut li, mut ii) = (0, 0);
        for r in &e.targets {
            if li < c.legal.len() && c.legal[li] == *r {
                li += 1;
            } else {
                assert_eq!(c.illegal.get(ii), Some(r), "case {case}");
                ii += 1;
            }
        }
        assert_eq!((li, ii), (c.legal.len(), c.illegal.len()), "case {case}");
        assert_eq!(
            c.all_illegal(),
            !e.targets.is_empty() && c.legal.is_empty(),
            "case {case}"
        );
        // Zone-then-match short circuit and source view.
        let calls = fake.log.calls();
        let view = expected_view(&fake, &e);
        for call in &calls {
            if let Call::TargetMatch(r, v) = call {
                assert_eq!(*v, view, "case {case}");
                assert!(
                    fake.target_zone.get(r).copied().unwrap_or(true),
                    "case {case}: match asked for a record that left its zone"
                );
            }
        }
        if e.source.is_none() {
            assert!(!calls.iter().any(|c| matches!(c, Call::SourceZone(_))));
        }
        fake.log.clear();
    }
}

/// REQ-CAST-002, CR 608.1-608.3, 603.4, 603.5, REQ-NET-003: every generated case matches the
/// oracle (outcome, final-step calls, instruction calls), with the invariants: instructions are
/// exactly 0..n in order when the entry resolves (not a permanent) and none otherwise; exactly
/// one final-step call per outcome unless `LeftTheStack` (none) or a failed enter (enter then
/// graveyard); the state is unchanged on every interrupt; resolution is deterministic.
#[test]
fn prop_resolve_matches_oracle() {
    let mut rng = Rng(SEED ^ 0x9e37_79b9_7f4a_7c15);
    let mut seen_error = 0;
    let mut seen_left = 0;
    let mut seen_merge = 0;
    let mut seen_pending = 0;
    for case in 0..CASES {
        let fake = gen_case(&mut rng);
        let answer_seed = rng.next() | 1;
        let done = drive_random(&fake, &mut Rng(answer_seed));
        if done.asks > 0 {
            seen_pending += 1;
        }
        let expect = oracle(&fake, done.optional_answer);
        let e = fake.stack.last().unwrap().clone();
        match (&expect, &done.result) {
            (Expect::Error, Err(_)) => {
                seen_error += 1;
                assert!(
                    !done.calls.iter().any(Call::is_final_step),
                    "case {case}: final step before the error"
                );
            }
            (
                Expect::Outcome {
                    outcome,
                    finals,
                    executed,
                },
                Ok((got, state)),
            ) => {
                assert_eq!(got, outcome, "case {case}: {e:?}\n{fake:?}");
                let got_finals: Vec<Call> = done
                    .calls
                    .iter()
                    .filter(|c| c.is_final_step())
                    .cloned()
                    .collect();
                assert_eq!(&got_finals, finals, "case {case}: {e:?}");
                let got_exec: Vec<usize> = done
                    .calls
                    .iter()
                    .filter_map(|c| match c {
                        Call::Execute { index, .. } => Some(*index),
                        _ => None,
                    })
                    .collect();
                assert_eq!(&got_exec, executed, "case {case}: {e:?}");
                // Every instruction call got the start snapshot, one TargetCheck and the view.
                let view = expected_view(&fake, &e);
                let tc = oracle_check(&fake, &e);
                for c in &done.calls {
                    if let Call::Execute {
                        entry,
                        targets,
                        source,
                        ..
                    } = c
                    {
                        assert_eq!(entry, &e, "case {case}");
                        assert_eq!(targets, &tc, "case {case}");
                        assert_eq!(*source, view, "case {case}");
                    }
                }
                // Final-step count invariant.
                let route = match got {
                    ResolveOutcome::Resolved { route, .. }
                    | ResolveOutcome::DidNotResolve { route, .. } => *route,
                    ResolveOutcome::EmptyStack => unreachable!(),
                };
                if route == FinalRoute::LeftTheStack {
                    seen_left += 1;
                    assert!(got_finals.is_empty(), "case {case}");
                } else if got_finals.len() == 2 {
                    assert!(matches!(got_finals[0], Call::Enter(..)), "case {case}");
                    assert!(!fake.enter_ok, "case {case}");
                } else {
                    assert_eq!(got_finals.len(), 1, "case {case}");
                }
                if matches!(route, FinalRoute::Merged { .. }) {
                    seen_merge += 1;
                }
                // The object below the resolving one is untouched.
                assert_eq!(
                    state.stack.iter().filter(|s| s.id == oid(50)).count(),
                    fake.stack.iter().filter(|s| s.id == oid(50)).count(),
                    "case {case}"
                );
                // Determinism: the same inputs and answers give the same outcome and state.
                let again = drive_random(&fake, &mut Rng(answer_seed));
                match again.result {
                    Ok((o2, s2)) => {
                        assert_eq!(o2, *got, "case {case}");
                        assert_eq!(&s2, state, "case {case}");
                        assert_eq!(again.final_hash, done.final_hash, "case {case}");
                        assert_eq!(again.calls, done.calls, "case {case}");
                    }
                    Err(e) => panic!("case {case}: second run failed: {e}"),
                }
            }
            (x, y) => panic!("case {case}: expected {x:?}, got {y:?}\nentry {e:?}\n{fake:?}"),
        }
    }
    // The generator reaches every interesting branch.
    assert!(seen_error > 0, "no mutating-player error case generated");
    assert!(seen_left > 0, "no LeftTheStack case generated");
    assert!(seen_merge > 0, "no merge case generated");
    assert!(seen_pending > 0, "no pending case generated");
}

/// REQ-CAST-002, CR 608.2n, 702.34a, 702.180a, 702.27a, 716.3d, 721.3d, 702.192a: `spell_route`
/// is total over the 2^5 flag combinations x exile_instead x resolved for an instant or
/// sorcery, matches the precedence, is pure, and `is_copy` never changes it.
#[test]
fn prop_spell_route_totality_and_precedence() {
    for bits in 0u8..32 {
        for exile in [
            None,
            Some(ExileInstead::Flashback),
            Some(ExileInstead::Harmonize),
        ] {
            for resolved in [false, true] {
                let mut f = SpellFacts::instant_or_sorcery();
                f.is_copy = bits & 1 != 0;
                f.adventure = bits & 2 != 0;
                f.omen = bits & 4 != 0;
                f.paradigm = bits & 8 != 0;
                f.buyback_paid = bits & 16 != 0;
                f.exile_instead = exile;
                let r = spell_route(&f, resolved);
                assert_eq!(r, oracle_route(&f, resolved), "{f:?} resolved={resolved}");
                assert_eq!(spell_route(&f, resolved), r, "pure");
                // Never a permanent/ability/stack route for an instant or sorcery.
                assert!(destination_of(r).is_some(), "{r:?}");
                // Precedence invariants.
                if exile.is_some() {
                    assert!(matches!(
                        r,
                        FinalRoute::Exile(ExileReason::Flashback | ExileReason::Harmonize)
                    ));
                } else if !resolved {
                    assert_eq!(r, FinalRoute::Graveyard);
                } else if f.adventure {
                    assert_eq!(r, FinalRoute::Exile(ExileReason::Adventure));
                }
                if r == FinalRoute::Hand {
                    assert!(f.buyback_paid && resolved && !f.adventure && !f.omen && !f.paradigm);
                }
                let mut copy = f.clone();
                copy.is_copy = !f.is_copy;
                assert_eq!(spell_route(&copy, resolved), r);
            }
        }
    }
}

/// REQ-CAST-002, CR 608.1: `resolve_top` is deterministic for the same state and answers, and
/// an empty stack never changes the state.
#[test]
fn prop_empty_stack_and_determinism() {
    let mut rng = Rng(SEED ^ 0x0608);
    for _ in 0..200 {
        let mut fake = gen_case(&mut rng);
        fake.stack.clear();
        let run = drive(&fake, &[]);
        assert_eq!(run.outcome, ResolveOutcome::EmptyStack);
        assert_eq!(run.final_hash, fake.state_hash());
        assert_eq!(run.state, fake);
    }
}
