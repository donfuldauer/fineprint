// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The event log of a snapshot and of the state it was taken from are independent values, however
//! long they are and wherever they part, and the canonical bytes say only which batches a log
//! holds (REQ-EVENT-001, REQ-CORE-006; issue #422). Black-box: written from the brief.

#[path = "spec_events_support.rs"]
mod support;

use fineprint_core::events::{EventLog, ExecutedBatch, GameEvent};
use support::*;

/// Lengths around multiples of 64.
const EDGES: [usize; 12] = [0, 1, 2, 62, 63, 64, 65, 127, 128, 129, 192, 200];

/// Executes and logs a batch of `delta` life; gives the batch.
fn push(w: &mut World, delta: i64) -> ExecutedBatch {
    let change = |player, delta| GameEvent::LifeChange { player, delta };
    // Batches of one and of two events.
    let events = if delta % 3 == 0 {
        vec![change(P1, delta), change(P2, 1)]
    } else {
        vec![change(P1, delta)]
    };
    w.batch(events).expect("a life gain")
}
/// Logs a batch for each number; gives the batches.
fn push_all(w: &mut World, deltas: impl IntoIterator<Item = i64>) -> Vec<ExecutedBatch> {
    deltas.into_iter().map(|d| push(w, d)).collect()
}
/// The first `n` numbers of a branch that starts at `from`.
fn branch(from: i64, n: usize) -> impl Iterator<Item = i64> {
    (from..).take(n)
}
fn collected(log: &EventLog) -> Vec<ExecutedBatch> {
    Vec::from_iter(log.batches().iter().cloned())
}

/// The log holds exactly `expected`, by every way to read it.
fn assert_holds(log: &EventLog, expected: &[ExecutedBatch], what: &str) {
    assert_eq!(log.len(), expected.len(), "{what}");
    assert_eq!(log.is_empty(), expected.is_empty(), "{what}");
    let all = log.batches();
    assert_eq!(all.len(), expected.len(), "{what}");
    assert_eq!(all.is_empty(), expected.is_empty(), "{what}");
    assert_eq!(all.last(), expected.last(), "{what}");
    assert!(all.iter().eq(expected.iter()), "{what}: in order");
    let backwards = all.iter().rev();
    assert!(backwards.eq(expected.iter().rev()), "{what}: reversed");
    for (i, batch) in expected.iter().enumerate() {
        assert_eq!(batch.index, i as u64, "{what}: index is position");
        assert_eq!(all.get(i), Some(batch), "{what}: batch {i}");
    }
    assert_eq!(all.get(expected.len()), None, "{what}");
    assert_eq!(all.get(usize::MAX), None, "{what}");
}

/// The documented canonical bytes, built by hand: the number of batches (32 bits, little-endian),
/// then each batch as its index, its turn and its events.
fn by_hand(batches: &[ExecutedBatch]) -> Vec<u8> {
    let count = u32::try_from(batches.len()).unwrap();
    let mut out = count.to_le_bytes().to_vec();
    for b in batches {
        out.extend(b.index.to_le_bytes());
        out.extend(b.turn.to_le_bytes());
        out.extend(bytes(&b.events));
    }
    out
}

/// REQ-EVENT-001: a log of any length gives back its batches, forwards, backwards and by position.
#[test]
fn req_event_001_a_log_holds_its_batches_in_order() {
    let mut w = World::new();
    let mut expected = vec![];
    assert_holds(w.events.log(), &expected, "empty");
    for n in 1..=200 {
        expected.push(push(&mut w, n));
        if EDGES.contains(&expected.len()) {
            assert_holds(w.events.log(), &expected, &format!("{n} batches"));
        }
    }
}

/// REQ-EVENT-001: `batches_since` gives the batches from that index on, for every start and also
/// past the end.
#[test]
fn req_event_001_batches_since_at_every_start() {
    for n in EDGES {
        let mut w = World::new();
        let expected = push_all(&mut w, branch(1, n));
        let log = w.events.log();
        for start in 0..=n + 1 {
            let since = log.batches_since(start as u64);
            let rest = expected.get(start..).unwrap_or(&[]);
            assert_eq!(since.len(), rest.len(), "{n} from {start}");
            assert_eq!(since.is_empty(), rest.is_empty(), "{n} from {start}");
            assert_eq!(since.last(), rest.last(), "{n} from {start}");
            let mut each = rest.iter().enumerate();
            assert!(
                each.all(|(i, b)| since.get(i) == Some(b)),
                "{n} from {start}"
            );
            assert_eq!(since.get(rest.len()), None, "{n} from {start}");
            assert!(since.iter().eq(rest.iter()), "{n} from {start}");
            assert!(since.iter().rev().eq(rest.iter().rev()), "{n} from {start}");
        }
        for past in [n as u64 + 64, u64::from(u32::MAX) + 1, u64::MAX] {
            let since = log.batches_since(past);
            assert!(since.is_empty() && since.iter().next().is_none());
            assert_eq!((since.len(), since.last()), (0, None), "{n} from {past}");
        }
    }
}

/// REQ-EVENT-001, REQ-CORE-006: after a snapshot at any length, batches logged on the original and
/// on the snapshot stay on their own side, whichever is written first.
#[test]
fn req_event_001_a_snapshot_and_its_original_part() {
    for at in EDGES {
        for more in [1, 2, 63, 64, 65, 130] {
            for snapshot_first in [false, true] {
                let what = format!("snapshot at {at}, {more} more, {snapshot_first}");
                let mut original = World::new();
                let common = push_all(&mut original, branch(1, at));
                let mut snapshot = original.clone();
                assert_eq!(snapshot.events, original.events, "{what}");
                let (mut left, mut right) = (common.clone(), common.clone());
                if snapshot_first {
                    right.extend(push_all(&mut snapshot, branch(5000, more)));
                    assert_holds(original.events.log(), &common, &what);
                    left.extend(push_all(&mut original, branch(1000, more)));
                } else {
                    left.extend(push_all(&mut original, branch(1000, more)));
                    assert_holds(snapshot.events.log(), &common, &what);
                    right.extend(push_all(&mut snapshot, branch(5000, more)));
                }
                assert_holds(original.events.log(), &left, &what);
                assert_holds(snapshot.events.log(), &right, &what);
                assert_ne!(original.events.log(), snapshot.events.log(), "{what}");
            }
        }
    }
}

/// REQ-EVENT-001, REQ-CORE-006: batches logged alternately on both sides of a snapshot, across two
/// multiples of 64, never mix.
#[test]
fn req_event_001_alternating_appends_do_not_mix() {
    for at in [63, 64, 65] {
        let mut original = World::new();
        let mut left = push_all(&mut original, branch(1, at));
        let mut snapshot = original.clone();
        let mut right = left.clone();
        for n in 0..130 {
            left.push(push(&mut original, 1000 + n));
            right.push(push(&mut snapshot, 5000 + n));
        }
        assert_holds(original.events.log(), &left, "original");
        assert_holds(snapshot.events.log(), &right, "snapshot");
    }
}

/// REQ-EVENT-001, REQ-CORE-006: undoing, that is going back to a snapshot and logging something
/// else, again and again from the same snapshot, leaves nothing of the branches given up.
#[test]
fn req_event_001_undo_then_append_keeps_nothing_of_the_undone_branch() {
    for at in [0, 1, 63, 64, 65, 128] {
        let mut start = World::new();
        let common = push_all(&mut start, branch(1, at));
        for (round, more) in [1, 70, 2, 64, 1].into_iter().enumerate() {
            let mut w = start.clone();
            let from = 1000 * (i64::try_from(round).unwrap() + 1);
            let mut expected = common.clone();
            expected.extend(push_all(&mut w, branch(from, more)));
            let what = format!("at {at}, round {round}");
            assert_holds(w.events.log(), &expected, &what);
            assert_holds(start.events.log(), &common, &what);
        }
    }
}

/// REQ-EVENT-001, REQ-CORE-006: two logs with the same batches are equal and have the same
/// canonical bytes, with a snapshot kept before every batch, with some, or with none; the bytes
/// are the batch count and then the batches.
#[test]
fn req_core_006_encoding_does_not_depend_on_how_a_log_was_built() {
    for n in EDGES {
        let build = |keep: &dyn Fn(usize) -> bool| {
            let mut w = World::new();
            let mut kept = vec![];
            for (i, delta) in branch(1, n).enumerate() {
                if keep(i) {
                    let mut other = w.clone();
                    push(&mut other, 9000);
                    kept.push((i, w.clone(), other));
                }
                push(&mut w, delta);
            }
            for (i, before, other) in &kept {
                assert_eq!(before.events.log().len(), *i);
                assert_eq!(other.events.log().len(), i + 1);
            }
            w
        };
        let plain = build(&|_| false);
        let log = plain.events.log();
        let expected = by_hand(&collected(log));
        assert_eq!(bytes(log), expected, "{n} batches");
        assert_eq!(bytes(&collected(log)), expected, "{n} batches: as a list");
        let every = build(&|_| true);
        let some = build(&|i| [1, 63, 64, 100, 128].contains(&i));
        for other in [&every, &some, &plain.clone()] {
            assert_eq!(other.events.log(), log, "{n} batches");
            assert_eq!(bytes(other.events.log()), expected, "{n} batches");
            assert_eq!(bytes(&other.events), bytes(&plain.events), "{n} batches");
        }
    }
}

/// REQ-CORE-006, REQ-EVENT-001: logs that differ in one batch, or in length, differ in value and
/// in bytes, wherever the difference is.
#[test]
fn req_core_006_encoding_tells_different_logs_apart() {
    const N: usize = 130;
    let build = |changed: Option<usize>, n: usize| {
        let mut w = World::new();
        for (i, delta) in branch(1, n).enumerate() {
            push(
                &mut w,
                if changed == Some(i) {
                    delta + 3000
                } else {
                    delta
                },
            );
        }
        w
    };
    let base = build(None, N);
    let mut others: Vec<World> = [0, 62, 63, 64, 65, 127, 128, N - 1]
        .map(|i| build(Some(i), N))
        .into();
    others.extend([64, 128, N - 1, N + 1].map(|n| build(None, n)));
    for (i, other) in others.iter().enumerate() {
        assert_ne!(base.events.log(), other.events.log(), "case {i}");
        assert_ne!(
            bytes(base.events.log()),
            bytes(other.events.log()),
            "case {i}"
        );
    }
}

/// REQ-EVENT-001, REQ-CORE-006: random appends, snapshots and undos on several branches agree with
/// a plain list for each branch.
#[test]
fn req_event_001_random_branches_agree_with_plain_lists() {
    let mut rng = Lcg::new(0x422);
    let mut branches: Vec<(World, Vec<ExecutedBatch>)> = vec![(World::new(), vec![])];
    for step in 0..600 {
        let at = usize::try_from(rng.below(branches.len() as u64)).unwrap();
        match rng.below(4) {
            // A snapshot; the oldest branch is given up when there are many.
            0 => {
                let copy = branches[at].clone();
                branches.push(copy);
                if branches.len() > 6 {
                    branches.remove(0);
                }
            }
            _ => {
                let (w, expected) = &mut branches[at];
                let n = usize::try_from(rng.below(12)).unwrap();
                expected.extend(push_all(w, branch(step * 100 + 1, n)));
            }
        }
    }
    assert!(branches.iter().any(|(w, _)| w.events.log().len() > 128));
    for (i, (w, expected)) in branches.iter().enumerate() {
        assert_holds(w.events.log(), expected, &format!("branch {i}"));
        assert_eq!(bytes(w.events.log()), by_hand(expected), "branch {i}");
    }
}
