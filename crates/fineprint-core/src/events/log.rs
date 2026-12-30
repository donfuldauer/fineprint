// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The executed-event log (REQ-EVENT-001, REQ-CORE-006), kept in shared pieces
//! (docs/DECISIONS.md "#422 — Endless chains of state-based actions", decision 3).
//!
//! Every pass of the state-based actions holds a snapshot of the match while it appends, so the
//! log is a persistent vector: sealed blocks of [`BLOCK`] batches that are never written again,
//! grouped by [`BLOCK`] into larger nodes, and a short tail. An append copies at most the tail,
//! and a snapshot keeps its own value whatever is appended elsewhere.

use std::fmt;
use std::iter::FusedIterator;
use std::ops::{Index, Range};
use std::sync::Arc;

use fineprint_base::encode::{CanonicalEncode, put_len};

use super::ExecutedBatch;

/// How many batches a sealed block holds, and how many nodes a larger node holds.
const BLOCK: usize = 64;

/// A full piece of the log.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Node {
    /// [`BLOCK`] batches.
    Leaf(Arc<Vec<ExecutedBatch>>),
    /// [`BLOCK`] nodes of the level below.
    Inner(Arc<Vec<Node>>),
}

/// The executed-event log (REQ-EVENT-001): every batch in which at least one event occurred,
/// in execution order. Trigger detection reads it (CR 603.2, CR 603.10).
///
/// Cloning is a cheap snapshot; appending to a clone never changes the original and copies fewer
/// than 64 batches.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct EventLog {
    /// The full nodes, fewer than [`BLOCK`] for each level. Level `k` holds nodes of
    /// `BLOCK^(k + 1)` batches; a higher level holds older batches. The shape depends only on the
    /// number of batches, so equal logs have equal nodes.
    levels: Arc<Vec<Vec<Node>>>,
    /// The number of batches in `levels`.
    sealed: usize,
    /// The newest batches, fewer than [`BLOCK`].
    tail: Arc<Vec<ExecutedBatch>>,
}

impl crate::rename::Rename for EventLog {
    fn rename(&mut self, to: &mut dyn crate::rename::Names) {
        *self = self.mapped(usize::MAX, |batch| batch.rename(to));
    }
}

impl fmt::Debug for EventLog {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EventLog")
            .field("batches", &self.batches())
            .finish()
    }
}

impl EventLog {
    /// Every logged batch; the batch at position `i` has `index == i`.
    #[must_use]
    pub fn batches(&self) -> Batches<'_> {
        self.batches_since(0)
    }

    /// The number of logged batches.
    #[must_use]
    pub fn len(&self) -> usize {
        self.sealed + self.tail.len()
    }

    /// Whether no batch was logged.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The batches whose index is at least `index`; empty if none. The older ones are not
    /// visited.
    #[must_use]
    pub fn batches_since(&self, index: u64) -> Batches<'_> {
        let end = self.len();
        Batches {
            log: self,
            range: usize::try_from(index).map_or(end, |i| i.min(end))..end,
        }
    }

    /// The index the next logged batch gets.
    pub(super) fn next_index(&self) -> u64 {
        // `usize` is at most 64 bits on every supported target, so this is lossless.
        self.len() as u64
    }

    /// Appends a batch. Copies the tail if a snapshot shares it, and nothing else of the log.
    pub(super) fn push(&mut self, batch: ExecutedBatch) {
        Arc::make_mut(&mut self.tail).push(batch);
        if self.tail.len() < BLOCK {
            return;
        }
        self.sealed += self.tail.len();
        let mut full = Node::Leaf(std::mem::take(&mut self.tail));
        let levels = Arc::make_mut(&mut self.levels);
        for level in levels.iter_mut() {
            level.push(full);
            if level.len() < BLOCK {
                return;
            }
            full = Node::Inner(Arc::new(std::mem::take(level)));
        }
        levels.push(vec![full]);
    }

    /// The log with `change` applied to every batch before `end`. A batch keeps its index.
    pub(super) fn mapped(&self, end: usize, mut change: impl FnMut(&mut ExecutedBatch)) -> Self {
        let mut out = EventLog::default();
        for (at, batch) in self.batches().iter().enumerate() {
            let mut batch = batch.clone();
            if at < end {
                change(&mut batch);
            }
            out.push(batch);
        }
        out
    }

    /// The batch at `index`.
    fn get(&self, index: usize) -> Option<&ExecutedBatch> {
        let Some(mut at) = index.checked_sub(self.sealed) else {
            return self.get_sealed(index);
        };
        // The tail is short, so the index is small.
        at = at.min(self.tail.len());
        self.tail.get(at)
    }

    /// The batch at `at`, which is below `sealed`.
    fn get_sealed(&self, mut at: usize) -> Option<&ExecutedBatch> {
        let mut size = BLOCK.checked_pow(u32::try_from(self.levels.len()).ok()?)?;
        for level in self.levels.iter().rev() {
            let span = level.len() * size;
            if at < span {
                let mut node = level.get(at / size)?;
                loop {
                    at %= size;
                    match node {
                        Node::Leaf(batches) => return batches.get(at),
                        Node::Inner(nodes) => {
                            size /= BLOCK;
                            node = nodes.get(at / size)?;
                        }
                    }
                }
            }
            at -= span;
            size /= BLOCK;
        }
        None
    }
}

impl CanonicalEncode for EventLog {
    /// The batch count, then each batch (index, turn, events) in order (REQ-NFR-006).
    fn encode_canonical(&self, out: &mut Vec<u8>) {
        put_len(out, self.len());
        for batch in self.batches() {
            batch.encode_canonical(out);
        }
    }
}

/// Consecutive batches of an [`EventLog`], oldest first (REQ-EVENT-001). A view: copying it
/// copies no batch.
#[derive(Clone)]
pub struct Batches<'a> {
    log: &'a EventLog,
    range: Range<usize>,
}

impl<'a> Batches<'a> {
    /// The batches, oldest first.
    #[must_use]
    pub fn iter(&self) -> BatchIter<'a> {
        BatchIter {
            log: self.log,
            range: self.range.clone(),
        }
    }

    /// The number of batches.
    #[must_use]
    pub fn len(&self) -> usize {
        self.range.len()
    }

    /// Whether there is no batch.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.range.is_empty()
    }

    /// The batch at position `i` of this view.
    #[must_use]
    pub fn get(&self, i: usize) -> Option<&'a ExecutedBatch> {
        self.iter().nth(i)
    }

    /// The oldest batch.
    #[must_use]
    pub fn first(&self) -> Option<&'a ExecutedBatch> {
        self.iter().next()
    }

    /// The newest batch.
    #[must_use]
    pub fn last(&self) -> Option<&'a ExecutedBatch> {
        self.iter().next_back()
    }

    /// A copy of every batch.
    #[must_use]
    pub fn to_vec(&self) -> Vec<ExecutedBatch> {
        self.iter().cloned().collect()
    }
}

impl fmt::Debug for Batches<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}

impl Index<usize> for Batches<'_> {
    type Output = ExecutedBatch;

    /// The batch at position `i`.
    ///
    /// # Panics
    /// If `i` is not below [`Batches::len`], as for a slice.
    fn index(&self, i: usize) -> &ExecutedBatch {
        let len = self.len();
        self.get(i)
            .unwrap_or_else(|| panic!("batch {i} of a view of {len}"))
    }
}

impl PartialEq for Batches<'_> {
    fn eq(&self, other: &Batches<'_>) -> bool {
        self.iter().eq(other.iter())
    }
}

impl Eq for Batches<'_> {}

impl PartialEq<[ExecutedBatch]> for Batches<'_> {
    fn eq(&self, other: &[ExecutedBatch]) -> bool {
        self.iter().eq(other)
    }
}

impl PartialEq<&[ExecutedBatch]> for Batches<'_> {
    fn eq(&self, other: &&[ExecutedBatch]) -> bool {
        self.iter().eq(*other)
    }
}

impl<const N: usize> PartialEq<&[ExecutedBatch; N]> for Batches<'_> {
    fn eq(&self, other: &&[ExecutedBatch; N]) -> bool {
        self.iter().eq(*other)
    }
}

impl<'a> IntoIterator for Batches<'a> {
    type Item = &'a ExecutedBatch;
    type IntoIter = BatchIter<'a>;

    fn into_iter(self) -> BatchIter<'a> {
        self.iter()
    }
}

impl<'a> IntoIterator for &Batches<'a> {
    type Item = &'a ExecutedBatch;
    type IntoIter = BatchIter<'a>;

    fn into_iter(self) -> BatchIter<'a> {
        self.iter()
    }
}

/// The iterator of [`Batches`], from both ends (REQ-EVENT-001). Skipping visits nothing.
#[derive(Clone, Debug)]
pub struct BatchIter<'a> {
    log: &'a EventLog,
    range: Range<usize>,
}

impl<'a> Iterator for BatchIter<'a> {
    type Item = &'a ExecutedBatch;

    fn next(&mut self) -> Option<&'a ExecutedBatch> {
        self.range.next().and_then(|i| self.log.get(i))
    }

    fn nth(&mut self, n: usize) -> Option<&'a ExecutedBatch> {
        self.range.nth(n).and_then(|i| self.log.get(i))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.range.size_hint()
    }
}

impl<'a> DoubleEndedIterator for BatchIter<'a> {
    fn next_back(&mut self) -> Option<&'a ExecutedBatch> {
        self.range.next_back().and_then(|i| self.log.get(i))
    }

    fn nth_back(&mut self, n: usize) -> Option<&'a ExecutedBatch> {
        self.range.nth_back(n).and_then(|i| self.log.get(i))
    }
}

impl ExactSizeIterator for BatchIter<'_> {}
impl FusedIterator for BatchIter<'_> {}

#[cfg(test)]
mod tests {
    use super::*;
    use fineprint_base::encode::encode_to_vec;

    /// A batch that tells its branch by its turn.
    fn batch(index: usize, turn: u64) -> ExecutedBatch {
        ExecutedBatch {
            index: index as u64,
            turn,
            events: vec![],
        }
    }

    fn filled(n: usize) -> EventLog {
        let mut log = EventLog::default();
        for i in 0..n {
            log.push(batch(i, 1));
        }
        log
    }

    /// How many of its batches `log` does not share with `snapshot`.
    fn copied(log: &EventLog, snapshot: &EventLog) -> usize {
        log.batches()
            .iter()
            .zip(snapshot.batches())
            .filter(|(a, b)| !std::ptr::eq(*a, *b))
            .count()
    }

    /// REQ-EVENT-001, REQ-CORE-006: an append while a snapshot is held copies exactly the tail,
    /// also when it seals a block or a node of blocks. Without a snapshot it copies nothing.
    #[test]
    fn req_event_001_append_copies_only_the_tail() {
        let mut log = EventLog::default();
        for n in 0..4300 {
            let snapshot = log.clone();
            log.push(batch(n, 1));
            assert_eq!(snapshot.len(), n);
            assert_eq!(log.len(), n + 1);
            // Comparing every batch at every length would be quadratic.
            if n < 200 || n % 64 < 2 || n % 64 == 63 {
                assert_eq!(copied(&log, &snapshot), n % 64, "{n}");
            }
        }
        // The tail of an unshared log only moves when its buffer grows, once for each capacity.
        let mut log = filled(4 * 64 + 40);
        let before: *const ExecutedBatch = &log.batches()[4 * 64 + 39];
        log.push(batch(4 * 64 + 40, 1));
        assert!(std::ptr::eq(before, &log.batches()[4 * 64 + 39]));
    }

    /// REQ-EVENT-001: an undo restores the snapshot, and what is then appended on one branch is
    /// not seen on the other.
    #[test]
    fn req_event_001_branches_do_not_mix() {
        for n in [0, 1, 62, 63, 64, 65, 127, 128, 4095, 4096, 4097] {
            let base = filled(n);
            let mut undone = base.clone();
            for i in 0..70 {
                undone.push(batch(n + i, 2));
            }
            let mut other = base.clone();
            for i in 0..70 {
                other.push(batch(n + i, 3));
            }
            assert_eq!(base, filled(n));
            for (log, turn) in [(&undone, 2), (&other, 3)] {
                assert_eq!(log.len(), n + 70);
                assert!(log.batches().iter().enumerate().all(|(i, b)| {
                    b.index == i as u64 && b.turn == if i < n { 1 } else { turn }
                }));
            }
            assert_ne!(undone, other);
        }
    }

    /// REQ-EVENT-001, REQ-NFR-006: the bytes are those of the flat list, and equality is that of
    /// the lists.
    #[test]
    fn req_event_001_req_nfr_006_same_bytes_as_a_flat_list() {
        for n in [0, 1, 63, 64, 65, 200, 4096, 4170] {
            let log = filled(n);
            let flat: Vec<_> = (0..n).map(|i| batch(i, 1)).collect();
            assert_eq!(encode_to_vec(&log), encode_to_vec(&flat));
            assert_eq!(log.batches(), flat.as_slice());
            assert_eq!(log.batches().to_vec(), flat);
            assert_eq!(log, filled(n));
            assert_ne!(log, filled(n + 1));
            assert_eq!(format!("{:?}", log.batches()), format!("{flat:?}"));
        }
    }

    /// REQ-EVENT-001: the view reads as a slice does, from both ends and from any start.
    #[test]
    fn req_event_001_views_read_as_slices() {
        let n = 4096 + 130;
        let log = filled(n);
        let flat: Vec<_> = (0..n).map(|i| batch(i, 1)).collect();
        for start in [0, 1, 63, 64, 4095, 4096, 4160, n - 1, n, n + 5] {
            let view = log.batches_since(start as u64);
            let slice = &flat[start.min(n)..];
            assert_eq!(view, slice);
            assert_eq!(
                (view.len(), view.is_empty()),
                (slice.len(), slice.is_empty())
            );
            assert_eq!((view.first(), view.last()), (slice.first(), slice.last()));
            assert_eq!(view.get(70), slice.get(70));
            assert_eq!(view.get(usize::MAX), None);
            assert!(view.iter().rev().eq(slice.iter().rev()));
            assert!(view.iter().skip(65).eq(slice.iter().skip(65)));
            assert_eq!(view.iter().nth_back(3), slice.iter().nth_back(3));
            assert_eq!(view.iter().len(), slice.len());
        }
        assert!(log.batches_since(u64::MAX).is_empty());
        assert_eq!(log.batches()[4100], flat[4100]);
    }
}
