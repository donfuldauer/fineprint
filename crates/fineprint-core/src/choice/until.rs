// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Where a proposed shortcut ends at the latest (REQ-LOOP-001 item 4, REQ-NET-003).

use fineprint_base::encode::{CanonicalEncode, put_variant};
use serde::{Deserialize, Serialize};

/// A point that a proposed shortcut never goes beyond (CR 733.2a), whatever its sequence says. The
/// sequence stays the bound: it can end before this point.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[non_exhaustive]
pub enum ShortcutUntil {
    /// `END_OF_TURN`: the end of the turn in which it was proposed. Only passes can be proposed
    /// with it. It also ends as soon as the stack has a new object that another player than the
    /// proposer controls.
    EndOfTurn,
}

impl CanonicalEncode for ShortcutUntil {
    fn encode_canonical(&self, out: &mut Vec<u8>) {
        match self {
            ShortcutUntil::EndOfTurn => put_variant(out, 0),
        }
    }
}
