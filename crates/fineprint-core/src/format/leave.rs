// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Turn-order calculations for multiplayer games (REQ-FMT-001/003).

use fineprint_base::ids::PlayerId;

/// CR 801.2. Compute distance around the ring fixed at turn start.
pub(crate) fn within(
    order: &[PlayerId],
    source: PlayerId,
    other: PlayerId,
    range: Option<u32>,
) -> bool {
    if source == other || range.is_none() {
        return true;
    }
    let Some(a) = order.iter().position(|&p| p == source) else {
        return false;
    };
    let Some(b) = order.iter().position(|&p| p == other) else {
        return false;
    };
    let distance = a.abs_diff(b);
    distance.min(order.len() - distance) <= range.unwrap_or_default() as usize
}
