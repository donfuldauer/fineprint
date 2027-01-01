// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Keeps the evaluated characteristics of objects while a world is only read (REQ-LAYER-005).
//! Listing what a player can do asks for the same objects many times, and each evaluation can read
//! every permanent.

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use fineprint_base::ids::ObjectId;

use super::{Board, World};
use crate::layers::{Evaluated, RuleSet};

/// What is known of a world while [`World::remembering`] runs, and nothing at any other time. It is
/// never compared, encoded or hashed.
#[derive(Debug, Default)]
pub(in crate::api) struct LiveMemo(Mutex<Known>);

#[derive(Debug, Default)]
struct Known {
    /// How many calls of [`World::remembering`] run.
    readers: usize,
    /// Whether the permanents are being evaluated. That must not ask for itself.
    busy: bool,
    values: BTreeMap<ObjectId, Option<Evaluated>>,
    rules: Option<RuleSet>,
}

/// A copy can change at once, so it knows nothing.
impl Clone for LiveMemo {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl LiveMemo {
    fn known(&self) -> MutexGuard<'_, Known> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Ends one call of [`World::remembering`], also if it panics.
struct Reader<'a>(&'a LiveMemo);

impl Drop for Reader<'_> {
    fn drop(&mut self) {
        let mut known = self.0.known();
        known.readers -= 1;
        if known.readers == 0 {
            *known = Known::default();
        }
    }
}

impl World {
    /// Runs `read` and keeps what it evaluates until it ends. The world is borrowed all that time, so
    /// it can't change.
    pub(super) fn remembering<T>(&self, read: impl FnOnce() -> T) -> T {
        self.live.known().readers += 1;
        let _reader = Reader(&self.live);
        read()
    }

    pub(super) fn is_remembering(&self) -> bool {
        self.live.known().readers > 0
    }

    /// `make`, or what it made before while the world is only read.
    pub(super) fn remembered_rules<E>(
        &self,
        make: impl FnOnce() -> Result<RuleSet, E>,
    ) -> Result<RuleSet, E> {
        let before = self.live.known().rules.clone();
        if let Some(rules) = before {
            #[cfg(test)]
            assert!(make().is_ok_and(|now| now == rules));
            return Ok(rules);
        }
        let rules = make()?;
        let mut known = self.live.known();
        if known.readers > 0 {
            known.rules = Some(rules.clone());
        }
        Ok(rules)
    }
}

impl Board<'_> {
    /// Whether this is the board of `starting` as it is now.
    fn is_current(&self) -> bool {
        let w = self.starting;
        self.departed.is_none()
            && self.copied.is_none()
            && std::ptr::eq(self.game, &raw const w.game)
            && std::ptr::eq(self.zones, &raw const w.zones)
            && std::ptr::eq(self.permanents, &raw const w.permanents)
            && std::ptr::eq(self.memories, &raw const w.memories)
            && std::ptr::eq(self.events, &raw const w.events)
            && self.planar == w.play.variants.planar()
    }

    /// The evaluated characteristics of `id`.
    pub(in crate::api) fn live_value(&self, id: ObjectId) -> Option<Evaluated> {
        let memo = &self.starting.live;
        let mut known = memo.known();
        if known.readers == 0 || known.busy || !self.is_current() {
            drop(known);
            return self.evaluated(id);
        }
        if let Some(value) = known.values.get(&id).cloned() {
            drop(known);
            #[cfg(test)]
            assert_eq!(value, self.evaluated(id));
            return value;
        }
        // The first question about a permanent evaluates all of them in one pass.
        let first = !self.game.effects().is_empty()
            && self.permanents.get(id).is_some()
            && !known
                .values
                .keys()
                .any(|&k| self.permanents.get(k).is_some());
        known.busy = true;
        drop(known);
        let mut values = BTreeMap::new();
        if first {
            let ids = self.permanents.ids();
            let all = crate::layers::evaluate_live(&self.static_inputs(), &ids, None);
            let listed = all.into_iter().filter(|(k, _)| ids.contains(k));
            values.extend(listed.map(|(k, (value, _))| (k, Some(value))));
        }
        let value = match values.get(&id) {
            Some(value) => value.clone(),
            None => {
                let value = self.evaluated(id);
                values.insert(id, value.clone());
                value
            }
        };
        let mut known = memo.known();
        known.busy = false;
        known.values.extend(values);
        value
    }
}
