// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The Ring tempts you (CR 701.54): the emblem, the Ring-bearer and the tempt count
//! (REQ-SUB-003). The emblem's abilities live on the emblem (CR 701.54c); this module only
//! counts how many of them are unlocked.

use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_dsl::expr::Zone;

use super::{DesignationChange, DesignationHost, choose_object};
use crate::choice::{ChoiceContext, Interrupt};
use crate::interp::EvalContext;

/// The number of abilities the Ring emblem can have (CR 701.54c).
const RING_ABILITIES: i64 = 4;

/// The Ring tempts `player` (CR 701.54a, CR 701.54c, CR 701.54d):
///
/// 1. CR 701.54c: without the emblem named The Ring, they get it first;
/// 2. CR 701.54a: they choose a creature they control (asked only among several); it becomes
///    their Ring-bearer, replacing the previous one, and stops being any other player's
///    Ring-bearer ([`DesignationChange::RingBearer`]); with no creature, nothing changes here;
/// 3. CR 701.54d: the Ring has tempted them even if choosing was impossible: the count goes up
///    by one (saturating) and [`DesignationChange::RingTempted`] is recorded.
///
/// # Errors
/// [`Interrupt::Pending`] while the choice is unanswered; a procedure error for an invalid
/// answer.
pub fn ring_tempts<H: DesignationHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    player: PlayerId,
) -> Result<(), Interrupt> {
    // CR 701.54c: the emblem comes before choosing a creature.
    if !host.has_ring_emblem(player) {
        host.give_ring_emblem(player);
    }
    let mut candidates = host.creatures_controlled(player);
    candidates.sort_unstable();
    candidates.dedup();
    let chosen = choose_object(choices, ctx, player, candidates, "CR 701.54a")?;
    if let Some(creature) = chosen {
        // CR 701.54a: one Ring-bearer per player; a creature bears the Ring for one player.
        let mut others = host.players();
        others.sort_unstable();
        for other in others {
            if other != player && host.ring_bearer(other) == Some(creature) {
                host.set_ring_bearer(other, None);
            }
        }
        host.set_ring_bearer(player, Some(creature));
        host.record(DesignationChange::RingBearer {
            player,
            object: creature,
        });
    }
    // CR 701.54d: the Ring tempted them, even if choosing a creature was impossible.
    let count = host.ring_tempt_count(player).saturating_add(1);
    host.set_ring_tempt_count(player, count);
    host.record(DesignationChange::RingTempted { player, count });
    Ok(())
}

/// Whether `object` "is your Ring-bearer" for `player` (CR 701.54e): it has `player`'s
/// Ring-bearer designation and is on the battlefield under `player`'s control.
#[must_use]
pub fn is_ring_bearer<H: DesignationHost>(host: &H, player: PlayerId, object: ObjectId) -> bool {
    if host.ring_bearer(player) != Some(object) {
        return false;
    }
    host.object(object)
        .is_some_and(|v| v.zone == Zone::Battlefield && v.controller == Some(player))
}

/// The number of the Ring emblem's abilities a player has unlocked after being tempted `count`
/// times (CR 701.54c): 0 for no temptation, otherwise `min(count, 4)` (1: legendary and the
/// blocking restriction; 2: adds the loot; 3: adds the blocker sacrifice; 4: adds the life
/// loss).
#[must_use]
pub fn ring_abilities_unlocked(count: i64) -> u8 {
    // CR 701.54c: the thresholds are 1, 2, 3 and 4 or more.
    u8::try_from(count.clamp(0, RING_ABILITIES)).unwrap_or(0)
}
