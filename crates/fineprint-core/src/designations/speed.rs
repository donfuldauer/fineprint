// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Speed (CR 702.178, CR 702.179) and the city's blessing (CR 702.131) (REQ-SUB-003). The SBA
//! that gives a player speed 1 (CR 704.5aa) lives in `crate::sba`; after it the host calls
//! [`sync_speed_registration`].

use fineprint_base::ids::PlayerId;

use super::{CITYS_BLESSING_THRESHOLD, DesignationChange, DesignationHost, MAX_SPEED};
use crate::triggers::{PendingTrigger, SourcelessAbility, SourcelessKind};

/// `player`'s speed increases by `amount` (CR 702.179): with no speed it becomes `amount`
/// (CR 702.179c); otherwise it goes up by `amount`; either way it is capped at
/// [`MAX_SPEED`] (SRS §10.3 item 5: speed is 1-4; docs/DECISIONS.md, "#62 FP-060"). Returns the
/// new speed, recording [`DesignationChange::SpeedChanged`], only when it changes; `amount <= 0`
/// and a speed already at the cap change nothing (`None`). The sourceless registration is
/// synchronised either way.
pub fn increase_speed<H: DesignationHost>(
    host: &mut H,
    player: PlayerId,
    amount: i64,
) -> Option<i64> {
    let from = host.speed(player);
    let changed = if amount <= 0 {
        None
    } else {
        // CR 702.179c: no speed counts as a base of 0 here.
        let to = from.unwrap_or(0).saturating_add(amount).min(MAX_SPEED);
        if Some(to) == from {
            None
        } else {
            host.set_speed(player, Some(to));
            host.record(DesignationChange::SpeedChanged { player, from, to });
            Some(to)
        }
    };
    sync_speed_registration(host, player);
    changed
}

/// Takes `amount` off the speed of `player`, but never brings it below 1 (CR 702.179). A player
/// without a speed keeps none.
pub(crate) fn reduce_speed<H: DesignationHost>(host: &mut H, player: PlayerId, amount: i64) {
    if let Some(from) = host.speed(player)
        && from > 1
        && amount > 0
    {
        let to = from.saturating_sub(amount).max(1);
        host.set_speed(player, Some(to));
        host.record(DesignationChange::SpeedChanged {
            player,
            from: Some(from),
            to,
        });
    }
    sync_speed_registration(host, player);
}

/// Keeps the sourceless speed registration in step with the speed (CR 702.179d: the inherent
/// ability exists while a player has 1 or more speed): registered iff speed >= 1.
pub fn sync_speed_registration<H: DesignationHost>(host: &mut H, player: PlayerId) {
    if host.speed(player).is_some_and(|s| s >= 1) {
        host.sourceless_mut()
            .register(player, SourcelessKind::Speed);
    } else {
        host.sourceless_mut()
            .unregister(player, SourcelessKind::Speed);
    }
}

/// The speed ability of `life_loser_opponents_during_turn_of` (the active player), for one
/// "one or more opponents lose life during your turn" event batch (CR 702.179d): it triggers
/// iff that player's speed is at least 1 and, as the intervening "if" checked when the event
/// occurs (CR 603.4), less than 4, and it has not triggered this turn ("This ability triggers
/// only once each turn"). On triggering, the turn is remembered. Holder and controller are
/// the player (no source).
pub fn speed_trigger<H: DesignationHost>(
    host: &mut H,
    life_loser_opponents_during_turn_of: PlayerId,
) -> Option<PendingTrigger> {
    let player = life_loser_opponents_during_turn_of;
    let speed = host.speed(player)?;
    // CR 702.179d, CR 603.4: "if your speed is less than 4".
    if !(1..MAX_SPEED).contains(&speed) {
        return None;
    }
    let turn = host.turn_number();
    // CR 702.179d: "This ability triggers only once each turn."
    if host.last_speed_trigger_turn(player) == Some(turn) {
        return None;
    }
    sync_speed_registration(host, player);
    let trigger = host
        .sourceless_mut()
        .fire(player, player, SourcelessAbility::Speed)?;
    host.set_last_speed_trigger_turn(player, turn);
    Some(trigger)
}

/// Resolves the speed ability (CR 702.179d): CR 603.4 checks the intervening "if" again, so the
/// speed increases by 1 only if it is still at least 1 and less than 4; returns the new speed.
pub fn resolve_speed_trigger<H: DesignationHost>(host: &mut H, player: PlayerId) -> Option<i64> {
    let speed = host.speed(player)?;
    // CR 603.4: the condition is checked again on resolution.
    if !(1..MAX_SPEED).contains(&speed) {
        return None;
    }
    increase_speed(host, player, 1)
}

/// A player's speed as effects read it (CR 702.179f): no speed counts as 0.
#[must_use]
pub fn speed_for_effects<H: DesignationHost>(host: &H, player: PlayerId) -> i64 {
    host.speed(player).unwrap_or(0)
}

/// Whether a player has max speed (CR 702.179e): their speed is 4.
#[must_use]
pub fn has_max_speed<H: DesignationHost>(host: &H, player: PlayerId) -> bool {
    host.speed(player) == Some(MAX_SPEED)
}

/// `player` gets the city's blessing for the rest of the game if they control ten or more
/// permanents and don't have it yet (CR 702.131a, CR 702.131b); records
/// [`DesignationChange::CitysBlessing`] and returns `true` then. Any number of players may have
/// it (CR 702.131c); it is never lost. CR 702.131d: the host reapplies continuous effects when
/// it handles that record, before checking trigger conditions.
pub fn gain_citys_blessing<H: DesignationHost>(host: &mut H, player: PlayerId) -> bool {
    if host.has_citys_blessing(player)
        || host.permanents_controlled(player) < CITYS_BLESSING_THRESHOLD
    {
        return false;
    }
    host.set_citys_blessing(player);
    host.record(DesignationChange::CitysBlessing { player });
    true
}

/// Ascend on an instant or sorcery (CR 702.131a): the check as the spell resolves
/// ([`gain_citys_blessing`]).
pub fn ascend_spell_resolves<H: DesignationHost>(host: &mut H, player: PlayerId) -> bool {
    gain_citys_blessing(host, player)
}

/// Ascend on a permanent (CR 702.131b): the static check, whenever the host asks
/// ([`gain_citys_blessing`]).
pub fn ascend_permanent_check<H: DesignationHost>(host: &mut H, player: PlayerId) -> bool {
    gain_citys_blessing(host, player)
}
