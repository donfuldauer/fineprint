// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! INTERIM, to be deleted by #409: the greatest X that a match offers under CR 107.3f.
//!
//! An UNSUPPORTED definition can still enter a match. Until #409 defines what an instruction above
//! a work limit does there, its controller isn't offered an X with which the definition can't be
//! carried out, because the match could not go on (REQ-API-002). This is not a rule of the game.
//! A supported definition always has the whole range. The registration check
//! ([`super::undefined_x_limits`]) doesn't use this file and stays.
use super::resolve::Script;
use super::undefined_x::MAX_CHOSEN_X;
use super::undefined_x_limits::{exceeded, limited};
use super::*;
use crate::casting::CastRequest;
use crate::triggers::PendingTrigger;
use fineprint_dsl::effect::Instruction;

/// The greatest X to offer for an object with this effect: below the first value that makes a
/// count exceed its limit. With X = 0 doing that already, it isn't the choice that causes it.
pub(super) fn greatest_x(effect: &[Instruction]) -> u64 {
    let counts = limited(effect);
    if counts.is_empty() {
        return MAX_CHOSEN_X;
    }
    (0..=MAX_CHOSEN_X)
        .find(|&x| exceeded(&counts, x).is_some())
        .and_then(|x| x.checked_sub(1))
        .unwrap_or(MAX_CHOSEN_X)
}

impl World {
    /// For `req` with these modes.
    pub(super) fn greatest_announced_x(&self, req: &CastRequest, modes: &[u32]) -> u64 {
        greatest_x(&self.script(req).select(modes).effect)
    }

    /// For `req` with any one of the modes `every`, or `hi` if it has none.
    pub(super) fn greatest_x_of_modes(&self, req: &CastRequest, every: &[u32], hi: u64) -> u64 {
        let each = every.iter().map(|&m| self.greatest_announced_x(req, &[m]));
        each.max().unwrap_or(hi)
    }

    /// Whether `x` can be announced for `req` with this mode.
    pub(super) fn mode_allows_x(&self, req: &CastRequest, mode: u32, x: Option<u64>) -> bool {
        x.is_none_or(|x| {
            x <= self.greatest_announced_x(req, &[mode])
                || !self.announces_undefined_x(req, &[mode])
        })
    }

    /// For the triggered ability `t` with these modes.
    pub(super) fn greatest_trigger_x(&self, t: &PendingTrigger, modes: &[u32]) -> u64 {
        t.snapshot.as_ref().map_or(MAX_CHOSEN_X, |a| {
            let script = Script::new(vec![], t.modes.clone(), a.effect.clone());
            greatest_x(&script.select(modes).effect)
        })
    }
}
