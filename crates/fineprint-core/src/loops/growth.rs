// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! What is remembered of a run of state-based-action checks in which only numbers grow
//! (REQ-LOOP-001; CR 104.4b, 704.3; docs/DECISIONS.md "#422 — Endless chains of state-based
//! actions", decision 1).

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::hash::Digest;

/// The memory of one run of consecutive checks of state-based actions. It belongs to one
/// settlement, so it is neither saved nor hashed: running the settlement again fills it again.
///
/// A host that can judge such a run keeps it up to date in
/// [`HeartbeatHost::loop_growth`](crate::turn::HeartbeatHost::loop_growth).
#[derive(Clone, Debug, Default)]
pub struct GrowthRun {
    /// The next request id when the run began; `None` before the first check. A question, also a
    /// replayed one, advances it.
    pub(crate) request: Option<u64>,
    /// The length of the event log at the last check.
    pub(crate) logged: u64,
    /// The kinds of counters that were put on objects during the run.
    pub(crate) kinds: BTreeSet<String>,
    /// The positions of the run without the numbers that grow.
    pub(crate) seen: BTreeMap<Digest, Seen>,
}

/// One position of a [`GrowthRun`].
#[derive(Clone, Copy, Debug)]
pub(crate) struct Seen {
    /// The step of the loop detector that saw it first.
    pub(crate) step: u64,
    /// Something reads a number that grew. More numbers can only grow, so it stays true.
    pub(crate) read: bool,
}

impl GrowthRun {
    /// Forgets everything and begins again at this check.
    pub(crate) fn restart(&mut self, request: u64, logged: u64) {
        *self = GrowthRun {
            request: Some(request),
            logged,
            ..GrowthRun::default()
        };
    }
}
