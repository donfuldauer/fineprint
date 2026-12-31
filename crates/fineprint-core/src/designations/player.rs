// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The monarch (CR 726) and the initiative (CR 727): gaining, replacing and the inherent
//! sourceless triggers (REQ-SUB-003, REQ-EVENT-002).

use fineprint_base::ids::PlayerId;

use super::{DesignationChange, DesignationHost, UNDERCITY, venture};
use crate::choice::{ChoiceContext, Interrupt};
use crate::interp::EvalContext;
use crate::triggers::{
    EventField, PendingTrigger, SourcelessAbility, SourcelessKind, SourcelessTriggers,
};

/// The binding naming the controller of the damaging creature(s) on a combat-damage trigger.
const CREATURE_CONTROLLER: &str = "creatureController";

/// `player` becomes the monarch (REQ-SUB-003). CR 726.3: only one player can be the monarch at
/// a time; as a player becomes the monarch, the current monarch ceases to be. Returns `false`
/// and changes nothing when `player` already is the monarch (CR 603.2e: no change happened);
/// otherwise moves the sourceless registration (CR 726.2), sets the monarch, records
/// [`DesignationChange::Monarch`] and returns `true`.
pub fn become_monarch<H: DesignationHost>(host: &mut H, player: PlayerId) -> bool {
    let from = host.monarch();
    if from == Some(player) || !host.may_become_monarch(player) {
        return false;
    }
    // CR 726.3: the current monarch ceases to be the monarch.
    if let Some(old) = from {
        host.sourceless_mut()
            .unregister(old, SourcelessKind::Monarch);
    }
    host.set_monarch(Some(player));
    // CR 726.2: the inherent triggered abilities follow the designation.
    host.sourceless_mut()
        .register(player, SourcelessKind::Monarch);
    host.record(DesignationChange::Monarch { from, to: player });
    true
}

/// The monarch's end-step trigger (CR 726.2: "At the beginning of the monarch's end step, that
/// player draws a card"): `Some` iff `active` is the monarch; holder and controller are the
/// monarch (no source, an exception to CR 113.8).
#[must_use]
pub fn monarch_end_step_trigger<H: DesignationHost>(
    host: &H,
    active: PlayerId,
) -> Option<PendingTrigger> {
    if host.monarch() != Some(active) {
        return None;
    }
    fire_for(active, SourcelessAbility::MonarchEndStep)
}

/// The monarch's combat-damage triggers (CR 726.2: "Whenever a creature deals combat damage to
/// the monarch, its controller becomes the monarch"): iff `damaged` is the monarch, one trigger
/// per creature, in the given order, each `damaging_controllers` entry being that creature's
/// controller, bound as `"creatureController"`. Holder and controller are the monarch.
#[must_use]
pub fn monarch_combat_damage_triggers<H: DesignationHost>(
    host: &H,
    damaged: PlayerId,
    damaging_controllers: &[PlayerId],
) -> Vec<PendingTrigger> {
    if host.monarch() != Some(damaged) {
        return Vec::new();
    }
    damaging_controllers
        .iter()
        .filter_map(|c| {
            let mut t = fire_for(damaged, SourcelessAbility::MonarchCombatDamage)?;
            t.bindings
                .insert(CREATURE_CONTROLLER.to_owned(), EventField::Player(*c));
            Some(t)
        })
        .collect()
}

/// Resolves the monarch's end-step trigger (CR 726.2): "that player" (`holder`) draws a card.
///
/// # Errors
/// Any interrupt of [`DesignationHost::draw_cards`].
pub fn resolve_monarch_end_step<H: DesignationHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    holder: PlayerId,
) -> Result<(), Interrupt> {
    host.draw_cards(choices, holder, 1)
}

/// Resolves the monarch's combat-damage trigger (CR 726.2): the creature's controller becomes
/// the monarch ([`become_monarch`]).
pub fn resolve_monarch_combat_damage<H: DesignationHost>(host: &mut H, new_monarch: PlayerId) {
    become_monarch(host, new_monarch);
}

/// `player` takes the initiative (REQ-SUB-003). CR 727.3: only one player can have the
/// initiative; the current holder (if another player) ceases to have it. CR 727.5: retaking it
/// creates no second designation but still triggers "Whenever a player takes the initiative",
/// so [`DesignationChange::InitiativeTaken`] is recorded every time. Returns that third CR 727.2
/// trigger, held and controlled by the new holder (docs/DECISIONS.md, "#62 FP-060"); always
/// `Some`, because the taker is registered first.
pub fn take_initiative<H: DesignationHost>(
    host: &mut H,
    player: PlayerId,
) -> Option<PendingTrigger> {
    let from = host.initiative();
    // CR 727.3: the player who currently has the initiative ceases to have it.
    if let Some(old) = from
        && old != player
    {
        host.sourceless_mut()
            .unregister(old, SourcelessKind::Initiative);
    }
    host.set_initiative(Some(player));
    // CR 727.2: the inherent triggered abilities follow the designation.
    host.sourceless_mut()
        .register(player, SourcelessKind::Initiative);
    // CR 727.5: also on a retake.
    host.record(DesignationChange::InitiativeTaken { from, to: player });
    host.sourceless_mut()
        .fire(player, player, SourcelessAbility::InitiativeTaken)
}

/// The initiative's upkeep trigger (CR 727.2: "At the beginning of the upkeep of the player who
/// has the initiative, that player ventures into Undercity"): `Some` iff `upkeep_player` has the
/// initiative; holder and controller are them.
#[must_use]
pub fn initiative_upkeep_trigger<H: DesignationHost>(
    host: &H,
    upkeep_player: PlayerId,
) -> Option<PendingTrigger> {
    if host.initiative() != Some(upkeep_player) {
        return None;
    }
    fire_for(upkeep_player, SourcelessAbility::InitiativeUpkeep)
}

/// The initiative's combat-damage triggers (CR 727.2: "Whenever one or more creatures a player
/// controls deal combat damage to the player who has the initiative, the controller of those
/// creatures takes the initiative"): iff `damaged` has the initiative, one trigger per distinct
/// damaging player, ascending id, bound as `"creatureController"`. Holder and controller are
/// `damaged`.
#[must_use]
pub fn initiative_combat_damage_triggers<H: DesignationHost>(
    host: &H,
    damaged: PlayerId,
    damaging_players: &[PlayerId],
) -> Vec<PendingTrigger> {
    if host.initiative() != Some(damaged) {
        return Vec::new();
    }
    let mut players = damaging_players.to_vec();
    players.sort_unstable();
    players.dedup();
    players
        .into_iter()
        .filter_map(|c| {
            let mut t = fire_for(damaged, SourcelessAbility::InitiativeCombatDamage)?;
            t.bindings
                .insert(CREATURE_CONTROLLER.to_owned(), EventField::Player(c));
            Some(t)
        })
        .collect()
}

/// Resolves the initiative's combat-damage trigger (CR 727.2): the controller of those
/// creatures takes the initiative ([`take_initiative`]); returns the "takes the initiative"
/// trigger.
pub fn resolve_initiative_combat_damage<H: DesignationHost>(
    host: &mut H,
    taker: PlayerId,
) -> Option<PendingTrigger> {
    take_initiative(host, taker)
}

/// Resolves the initiative's upkeep trigger or its "takes the initiative" trigger (CR 727.2):
/// `player` ventures into Undercity (CR 701.49d).
///
/// # Errors
/// As [`venture`].
pub fn resolve_initiative_venture<H: DesignationHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    player: PlayerId,
) -> Result<(), Interrupt> {
    venture(host, choices, ctx, player, Some(UNDERCITY))
}

/// The pending trigger of `ability` held and controlled by `holder` (CR 113.8 exception: no
/// source). The caller has checked that `holder` has the designation; the registration this
/// module keeps in step with it is therefore present, and the trigger is built exactly as
/// [`SourcelessTriggers::fire`] builds it, from a read-only host.
fn fire_for(holder: PlayerId, ability: SourcelessAbility) -> Option<PendingTrigger> {
    let mut registered = SourcelessTriggers::new();
    registered.register(holder, ability.kind());
    registered.fire(holder, holder, ability)
}

/// CR 726.4, 727.4. Successors start with the active seat, even when
/// several players lose simultaneously. If no seat qualifies, clear the title.
pub(crate) fn transfer_on_exit<H: DesignationHost>(
    host: &mut H,
    departed: PlayerId,
    successors: &[PlayerId],
    eligible: impl Fn(PlayerId) -> bool,
) -> Option<PendingTrigger> {
    if host.monarch() == Some(departed) {
        if let Some(p) = successors.iter().copied().find(|&p| eligible(p)) {
            become_monarch(host, p);
        } else {
            host.sourceless_mut()
                .unregister(departed, SourcelessKind::Monarch);
            host.set_monarch(None);
        }
    }
    if host.initiative() == Some(departed) {
        if let Some(&p) = successors.first() {
            return take_initiative(host, p);
        }
        host.sourceless_mut()
            .unregister(departed, SourcelessKind::Initiative);
        host.set_initiative(None);
    }
    None
}
