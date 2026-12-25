// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The budget of a run of consecutive checks of state-based actions (REQ-LOOP-001, SRS 12.1
//! item 5; CR 704.3; docs/DECISIONS.md "#436 — A budget for a run of state-based-action checks").

use super::types::{EngineFault, LoopConfig};

/// How far the present run has come: the consecutive checks that each performed something. It
/// belongs to one settlement, so it is neither saved nor hashed: running the settlement again
/// counts again.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct CheckRun {
    /// The next request id at the last check; `None` if the answers don't come from players.
    request: Option<u64>,
    /// The checks that performed something.
    checks: u64,
    /// Those of them that created an object.
    creating: u64,
}

impl CheckRun {
    /// Judges the run before its next check: the fault if a limit of `limits` is used up. A
    /// `request` that moved since the last check means that a player was asked something, so a
    /// new run begins here. `what` says what the check belongs to, if not to the heartbeat.
    pub(crate) fn before_check(
        &mut self,
        limits: LoopConfig,
        request: Option<u64>,
        what: Option<&str>,
    ) -> Option<EngineFault> {
        if self.request != request {
            *self = CheckRun {
                request,
                ..CheckRun::default()
            };
        }
        if self.checks >= limits.run_checks() {
            let budget = ("run_checks", limits.run_checks());
            Some(EngineFault::run_budget_exceeded(budget, self.checks, what))
        } else if self.creating >= limits.run_creating_checks() {
            let budget = ("run_creating_checks", limits.run_creating_checks());
            Some(EngineFault::run_budget_exceeded(
                budget,
                self.creating,
                what,
            ))
        } else {
            None
        }
    }

    /// Counts a check that performed something; `created` tells whether it created an object.
    pub(crate) fn performed(&mut self, created: bool) {
        self.checks = self.checks.saturating_add(1);
        self.creating = self.creating.saturating_add(u64::from(created));
    }
}
