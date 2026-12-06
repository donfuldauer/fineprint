// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Black-box spec tests for "the Ring tempts you" (`fineprint_core::designations`;
//! REQ-SUB-003), written from the #62 FP-060 brief only (CR 701.54). Creatures are plain
//! synthetic object ids (R5).

mod spec_designations_support;

use spec_designations_support::*;

fn tempted(p: PlayerId, count: i64) -> Call {
    Call::Record(DesignationChange::RingTempted { player: p, count })
}

fn bearer_rec(p: PlayerId, o: ObjectId) -> Call {
    Call::Record(DesignationChange::RingBearer {
        player: p,
        object: o,
    })
}

// REQ-SUB-003, CR 701.54c, CR 701.54a: the first temptation gives the emblem BEFORE the
// Ring-bearer choice, then the choice among several creatures (both answers), then the count.
#[test]
fn req_sub_003_ring_emblem_before_choice_both_answers() {
    assert_eq!(dz::RING_TEMPT_COUNT, "ringTemptCount");
    assert_eq!(dz::RING_BEARER, "ringBearer");
    for pick in [11, 12] {
        let mut h = DHost::default();
        let a = h.add_creature(11, P1);
        let b = h.add_creature(12, P1);
        h.add_creature(21, P2);
        let r = tempt_run(h, P1, &[Ans::Object(oid(pick))]);
        r.value();
        let req = &r.requests[0];
        assert_eq!(req.chooser, P1);
        assert_eq!(object_candidates(req), vec![a, b]);
        assert_eq!((req.min, req.max), (1, 1));
        assert_eq!(
            r.calls(),
            vec![
                Call::GiveEmblem(P1),
                Call::SetRingBearer(P1, Some(oid(pick))),
                bearer_rec(P1, oid(pick)),
                Call::SetRingCount(P1, 1),
                tempted(P1, 1),
            ]
        );
        assert!(r.after.emblem.contains(&P1));
        assert_eq!(r.after.bearer.get(&P1), Some(&oid(pick)));
        assert!(dz::is_ring_bearer(&r.after.clone(), P1, oid(pick)));
    }
}

// REQ-SUB-003, CR 701.54a: a single creature: no question; the emblem is given once only.
#[test]
fn req_sub_003_ring_single_creature_no_ask_and_emblem_once() {
    let mut h = DHost::default();
    let a = h.add_creature(5, P2);
    let r = tempt_run(h, P2, &[]);
    r.value();
    assert_eq!(
        r.calls(),
        vec![
            Call::GiveEmblem(P2),
            Call::SetRingBearer(P2, Some(a)),
            bearer_rec(P2, a),
            Call::SetRingCount(P2, 1),
            tempted(P2, 1),
        ]
    );
    // Second temptation: already has the emblem, no GiveEmblem.
    let r2 = tempt_run(r.after, P2, &[]);
    r2.value();
    assert_eq!(
        r2.calls(),
        vec![
            Call::SetRingBearer(P2, Some(a)),
            bearer_rec(P2, a),
            Call::SetRingCount(P2, 2),
            tempted(P2, 2),
        ]
    );
}

// REQ-SUB-003, CR 701.54a: choosing another creature replaces the Ring-bearer.
#[test]
fn req_sub_003_ring_bearer_replaced() {
    let mut h = DHost::default();
    let a = h.add_creature(1, P1);
    let b = h.add_creature(2, P1);
    let r = tempt_run(h, P1, &[Ans::Object(a)]);
    let r = tempt_run(r.after, P1, &[Ans::Object(b)]);
    r.value();
    assert_eq!(r.after.bearer.get(&P1), Some(&b));
    let after = r.after.clone();
    assert!(dz::is_ring_bearer(&after, P1, b));
    assert!(!dz::is_ring_bearer(&after, P1, a));
    assert_eq!(after.ring_count.get(&P1), Some(&2));
}

// REQ-SUB-003, CR 701.54a: a player choosing a creature that is another player's Ring-bearer
// (it changed control) clears the other player's bearer.
#[test]
fn req_sub_003_ring_taking_another_players_bearer_clears_theirs() {
    let mut h = DHost::default();
    let c = h.add_creature(7, P2);
    let r = tempt_run(h, P2, &[]);
    assert_eq!(r.after.bearer.get(&P2), Some(&c));
    let mut h = r.after;
    // The creature changes control to P1 (host setup), then the Ring tempts P1.
    h.creatures.insert(c, P1);
    let r = tempt_run(h, P1, &[]);
    r.value();
    assert_eq!(r.after.bearer.get(&P1), Some(&c));
    assert_eq!(r.after.bearer.get(&P2), None);
    let calls = r.calls();
    assert!(
        calls.contains(&Call::SetRingBearer(P1, Some(c))),
        "{calls:?}"
    );
    assert!(calls.contains(&Call::SetRingBearer(P2, None)), "{calls:?}");
    assert!(calls.contains(&bearer_rec(P1, c)));
    assert_eq!(calls.last(), Some(&tempted(P1, 1)));
}

// REQ-SUB-003, CR 701.54a, CR 701.54d: with no creature the Ring still tempts: emblem, count
// +1 and the RingTempted record; no Ring-bearer change and no RingBearer record.
#[test]
fn req_sub_003_ring_no_creatures_still_tempts() {
    let mut h = DHost::default();
    h.add_creature(30, P2);
    let r = tempt_run(h, P1, &[]);
    r.value();
    assert_eq!(
        r.calls(),
        vec![
            Call::GiveEmblem(P1),
            Call::SetRingCount(P1, 1),
            tempted(P1, 1)
        ]
    );
    assert_eq!(r.after.bearer.get(&P1), None);
    let r = tempt_run(r.after, P1, &[]);
    assert_eq!(r.calls(), vec![Call::SetRingCount(P1, 2), tempted(P1, 2)]);
}

// REQ-SUB-003, CR 701.54c: the count after each of five temptations and the abilities unlocked
// at 1, 2, 3 and 4 or more.
#[test]
fn req_sub_003_ring_count_and_unlocked_abilities() {
    let mut h = DHost::default();
    h.add_creature(1, P1);
    for n in 1..=5i64 {
        let r = tempt_run(h, P1, &[]);
        assert_eq!(r.calls().last(), Some(&tempted(P1, n)));
        h = r.after;
        assert_eq!(h.ring_count.get(&P1), Some(&n));
        assert_eq!(
            dz::ring_abilities_unlocked(n),
            [1u8, 2, 3, 4, 4][(n - 1) as usize]
        );
    }
    assert_eq!(dz::ring_abilities_unlocked(0), 0);
    assert_eq!(dz::ring_abilities_unlocked(-1), 0);
    assert_eq!(dz::ring_abilities_unlocked(i64::MIN), 0);
    assert_eq!(dz::ring_abilities_unlocked(i64::MAX), 4);
    assert_eq!(dz::ring_abilities_unlocked(4), 4);
    assert_eq!(dz::ring_abilities_unlocked(100), 4);
}

// REQ-SUB-003, CR 701.54e: "is your Ring-bearer" is false once the creature has left the
// battlefield (not in creatures_controlled) or is controlled by another player.
#[test]
fn req_sub_003_is_ring_bearer_requires_control_on_battlefield() {
    let mut h = DHost::default();
    let c = h.add_creature(3, P1);
    let r = tempt_run(h, P1, &[]);
    let h = r.after;
    assert!(dz::is_ring_bearer(&h, P1, c));
    assert!(!dz::is_ring_bearer(&h, P2, c), "not P2's bearer");
    // Another controller (the designation itself still recorded on P1 in the host).
    let mut other = h.clone();
    other.creatures.insert(c, P2);
    assert_eq!(other.bearer.get(&P1), Some(&c));
    assert!(!dz::is_ring_bearer(&other, P1, c));
    // Left the battlefield.
    let mut gone = h.clone();
    gone.creatures.remove(&c);
    assert!(!dz::is_ring_bearer(&gone, P1, c));
    // An object that was never the bearer.
    let mut h2 = h.clone();
    let d = h2.add_creature(4, P1);
    assert!(!dz::is_ring_bearer(&h2, P1, d));
}

// REQ-SUB-003: an object answer that is not a candidate is an error, not a panic.
#[test]
fn req_sub_003_ring_invalid_answer() {
    let mut h = DHost::default();
    h.add_creature(1, P1);
    h.add_creature(2, P1);
    h.add_creature(3, P2);
    let base = h.clone();
    for bad in [
        ChoiceResponse::SubmitObjectSelection {
            objects: vec![oid(3)],
        },
        ChoiceResponse::SubmitObjectSelection {
            objects: vec![oid(1), oid(2)],
        },
        ChoiceResponse::SubmitObjectSelection { objects: vec![] },
    ] {
        let probe = submit_bad(
            base.clone(),
            |h: &mut DHost, c: &mut ChoiceContext<'_>| {
                dz::ring_tempts(h, c, &EvalContext::new(P1), P1)
            },
            &[],
            bad,
        );
        assert!(probe.is_error());
    }
}
