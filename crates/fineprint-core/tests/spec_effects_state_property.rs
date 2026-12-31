// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Seeded property tests for the state family of `fineprint_core::effects`
//! (`execute_state_instruction`; REQ-DSL-010, REQ-CORE-006), written from the #61 FP-059 brief
//! only. Deterministic seeds only (R3), the same seeded-loop style as the sibling spec tests:
//! (1) TAP then UNTAP never emits an event for an object already in the target state and the
//! events are ascending; (2) DISCOVER's bottom moves are a permutation of the non-hit exiled
//! cards; (3) PHASE_OUT covers each indirect object exactly once and never phases a
//! direct-and-indirect object directly.

mod spec_effects_state_support;

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::ids::{CardId, ObjectId};
use spec_effects_state_support::*;

const CASES: u64 = 64;

/// Property 1 (REQ-DSL-010, REQ-EVENT-001, CR 701.26a, CR 701.26b): for random tapped /
/// untapped boards and random selections (in random order, with gone and phased-out objects),
/// TAP emits one batch of Tap events for exactly the selected untapped live objects,
/// ascending; then UNTAP emits Untap for exactly the selected tapped live ones, ascending.
#[test]
fn prop1_tap_then_untap_only_changes_and_ascending_req_dsl_010_cr_701_26a_cr_701_26b() {
    for seed in 0..CASES {
        let mut rng = Lcg::new(0x7A90 + seed);
        let mut h = SHost::two(P1, seed);
        let n = rng.range(1, 8);
        let mut live = Vec::new();
        let mut all = Vec::new();
        for _ in 0..n {
            let o = h.creature(if rng.coin() { P1 } else { P2 });
            if rng.coin() {
                h.tap(o);
            }
            match rng.below(6) {
                0 => {
                    h.phased.insert(o);
                }
                1 => {
                    h.kill(o, ZoneKind::Graveyard);
                }
                _ => live.push(o),
            }
            all.push(o);
        }
        let mut selected: Vec<ObjectId> = all.iter().copied().filter(|_| rng.coin()).collect();
        // Random selector order.
        for i in (1..selected.len()).rev() {
            let j = usize::try_from(rng.below(i as u64 + 1)).expect("fits");
            selected.swap(i, j);
        }
        let c = cx(P1, &selected);
        let in_sel: BTreeSet<ObjectId> = selected.iter().copied().collect();
        let eligible: Vec<ObjectId> = live
            .iter()
            .copied()
            .filter(|o| in_sel.contains(o))
            .collect();
        let want_tap: Vec<GameEvent> = eligible
            .iter()
            .copied()
            .filter(|o| !h.tapped(*o))
            .map(|object| GameEvent::Tap { object })
            .collect();
        let r = srun(
            h,
            &c,
            &Instruction::TapOrUntap {
                objects: x(),
                action: TapAction::Tap,
            },
        )
        .ok();
        let got: Vec<Vec<GameEvent>> = r.batches();
        if want_tap.is_empty() {
            assert!(got.is_empty(), "seed {seed}: {got:?}");
        } else {
            assert_eq!(got, vec![want_tap], "seed {seed}");
        }
        let h = r.after;
        let want_untap: Vec<GameEvent> = eligible
            .iter()
            .copied()
            .filter(|o| h.tapped(*o))
            .map(|object| GameEvent::Untap { object })
            .collect();
        assert_eq!(
            want_untap.len(),
            eligible.len(),
            "seed {seed}: all tapped now"
        );
        let r = srun(
            h,
            &c,
            &Instruction::TapOrUntap {
                objects: x(),
                action: TapAction::Untap,
            },
        )
        .ok();
        let got = r.batches();
        if want_untap.is_empty() {
            assert!(got.is_empty(), "seed {seed}");
        } else {
            assert_eq!(got, vec![want_untap], "seed {seed}");
        }
    }
}

/// Property 2 (REQ-DSL-010, REQ-CORE-006, CR 701.57a, CR 701.57c): for random library shapes
/// and N, the exiled cards are the top cards down to the first nonland with MV <= N (or the
/// whole library), and the bottom moves are a permutation of the exiled cards other than the
/// hit, each moved exactly once; two hosts with the same seed give the same order.
#[test]
fn prop2_discover_bottom_is_permutation_of_non_hit_req_dsl_010_req_core_006_cr_701_57a() {
    for seed in 0..CASES {
        let mut rng = Lcg::new(0xD15C_0000 + seed);
        let len = usize::try_from(rng.below(9)).expect("fits");
        let n = rng.range(0, 5);
        let shape: Vec<(Card, i64)> = (0..len)
            .map(|_| {
                if rng.below(3) == 0 {
                    (Card::Land, 0)
                } else {
                    (Card::Creature(1, 1), rng.range(0, 6))
                }
            })
            .collect();
        let mut h = SHost::two(P1, seed);
        let lib = h.library_mv(P1, &shape);
        let hit = shape
            .iter()
            .position(|(c, mv)| *c != Card::Land && *mv <= n);
        let exiled_n = hit.map_or(len, |i| i + 1);
        let card = |o: ObjectId| h.h.card_of(o);
        let exiled: Vec<CardId> = lib[..exiled_n].iter().map(|o| card(*o)).collect();
        let hit_card = hit.map(|i| card(lib[i]));
        let i = Instruction::Discover { n: lit(n) };
        let r1 = sdrive(h.clone(), &ctx(P1), &i, |_, _| no()).ok();
        let r2 = sdrive(h.clone(), &ctx(P1), &i, |_, _| no()).ok();
        assert_eq!(
            r1.batches(),
            r2.batches(),
            "seed {seed}: same seed, same events"
        );
        let mut exiled_got = Vec::new();
        let mut bottoms = Vec::new();
        for b in r1.batches() {
            for (o, q, cause) in zcs(&b) {
                if q.to == ZoneKind::Exile {
                    assert_eq!(cause, ZoneChangeCause::Exile);
                    exiled_got.push(r1.after.h.card_of(o));
                } else if q.to == ZoneKind::Library && q.position == ZPos::Bottom {
                    bottoms.push(r1.after.h.card_of(o));
                }
            }
        }
        assert_eq!(
            exiled_got, exiled,
            "seed {seed}: exiled one at a time from the top"
        );
        let mut want: Vec<CardId> = exiled
            .iter()
            .copied()
            .filter(|c| Some(*c) != hit_card)
            .collect();
        want.sort();
        let mut got = bottoms.clone();
        got.sort();
        assert_eq!(
            got, want,
            "seed {seed}: bottom moves are a permutation of the rest"
        );
        if let Some(hc) = hit_card {
            assert!(
                !bottoms.contains(&hc),
                "seed {seed}: the hit is not at the bottom"
            );
        }
        assert_eq!(r1.requests.len(), usize::from(hit.is_some()), "seed {seed}");
    }
}

/// Property 3 (REQ-DSL-010, CR 702.26g, CR 702.26h): for random boards of creatures with
/// (possibly nested) attachments and random selections, `phase_out` is called once per
/// object; every transitive attachment of a selected live host is phased out indirectly
/// exactly once and never directly; every other selected object directly; no bus event.
#[test]
fn prop3_phase_out_indirect_once_never_direct_req_dsl_010_cr_702_26g_cr_702_26h() {
    for seed in 0..CASES {
        let mut rng = Lcg::new(0x9_4A5E + seed);
        let mut h = SHost::two(P1, seed);
        let hosts: Vec<ObjectId> = (0..rng.range(1, 4)).map(|_| h.creature(P1)).collect();
        let mut attached_to: BTreeMap<ObjectId, ObjectId> = BTreeMap::new();
        let mut objs = hosts.clone();
        for _ in 0..rng.range(0, 6) {
            let target = rng.pick(&objs);
            let att = h.perm(P1, Card::Artifact);
            h.attach(att, target);
            attached_to.insert(att, target);
            objs.push(att);
        }
        let selected: Vec<ObjectId> = objs.iter().copied().filter(|_| rng.coin()).collect();
        let sel_set: BTreeSet<ObjectId> = selected.iter().copied().collect();
        // Expected indirect set: transitive attachments of any selected object.
        let mut indirect = BTreeSet::new();
        let mut frontier: Vec<ObjectId> = selected.clone();
        while let Some(o) = frontier.pop() {
            for (att, host) in &attached_to {
                if *host == o && indirect.insert(*att) {
                    frontier.push(*att);
                }
            }
        }
        let direct: BTreeSet<ObjectId> = sel_set.difference(&indirect).copied().collect();
        let r = srun(
            h,
            &cx(P1, &selected),
            &Instruction::PhaseOut {
                objects: x(),
                until_visit_roll: None,
                until_source_leaves: false,
                until_source_untaps: false,
                tap_on_phase_in: false,
            },
        )
        .ok();
        assert!(r.batches().is_empty(), "seed {seed}: no event");
        let mut seen: BTreeMap<ObjectId, Vec<bool>> = BTreeMap::new();
        for c in r.calls() {
            match c {
                Call::PhaseOut(o, ind) => seen.entry(o).or_default().push(ind),
                other => panic!("seed {seed}: unexpected call {other:?}"),
            }
        }
        for o in &indirect {
            assert_eq!(
                seen.get(o),
                Some(&vec![true]),
                "seed {seed}: {o:?} indirect once"
            );
        }
        for o in &direct {
            assert_eq!(
                seen.get(o),
                Some(&vec![false]),
                "seed {seed}: {o:?} direct once"
            );
        }
        let covered: BTreeSet<ObjectId> = seen.keys().copied().collect();
        let want: BTreeSet<ObjectId> = indirect.union(&direct).copied().collect();
        assert_eq!(covered, want, "seed {seed}");
    }
}
