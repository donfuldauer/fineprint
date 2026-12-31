// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Dungeons and venture into the dungeon (CR 309, CR 701.49): choosing a dungeon, moving the
//! venture marker and completing a dungeon (REQ-SUB-003). Dungeon layouts are untrusted host
//! data (R12): a malformed one is an error, never a panic.

use std::collections::BTreeMap;

use fineprint_base::ids::{CardId, IdGenerator, ObjectId, PlayerId};

use super::{
    DesignationChange, DesignationHost, DungeonLayout, DungeonProgress, broken, choose_string,
    failure,
};
use crate::choice::{ChoiceContext, Interrupt};
use crate::interp::EvalContext;
use crate::zones::{MoveRequest, OutsidePool, ZoneKind, Zones};

/// The `option_type` of a dungeon choice.
const DUNGEON_CHOICE: &str = "DUNGEON";
/// The `option_type` of a room choice.
const ROOM_CHOICE: &str = "ROOM";

/// `player` ventures into the dungeon, or into `quality` when given (CR 701.49, CR 701.49d).
/// [`DesignationChange::Venture`] is recorded first, then:
///
/// - (a) no dungeon of theirs in the command zone (CR 701.49a, CR 309.2a, CR 309.4a): they
///   choose a dungeon they own outside the game (with the quality, if any); none: nothing else
///   happens (CR 609.3); it goes to the command zone with the marker on the topmost room, which
///   counts as entering that room ([`DesignationChange::DungeonEntered`]);
/// - (b) the marker is not on the bottommost room (CR 701.49b, CR 309.5a): they choose an exit
///   of the current room when there are several, the marker moves there and that room is
///   entered;
/// - (c) the marker is on the bottommost room (CR 701.49c, CR 309.5b, CR 309.7): the dungeon is
///   removed from the game ([`DesignationChange::DungeonCompleted`]), then (a) with the same
///   quality (the completed dungeon may be chosen again if the host lists it).
///
/// The chooser is always `player`; candidates are asked in ascending order and one candidate is
/// never asked.
///
/// # Errors
/// [`Interrupt::Pending`] while a choice is unanswered; a procedure error for an invalid answer,
/// an unknown or malformed dungeon layout (nothing is changed in cases (a) and (b), and in
/// case (c) when the current layout is the malformed one), or a marker on a room the layout
/// does not have.
pub fn venture<H: DesignationHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    player: PlayerId,
    quality: Option<&str>,
) -> Result<(), Interrupt> {
    if !host.may_venture(player) {
        return Ok(());
    }
    let Some(progress) = host.dungeon_progress(player) else {
        // CR 701.49a, CR 701.49d.
        return enter_new_dungeon(host, choices, ctx, player, quality, true);
    };
    let layout = checked_layout(host, &progress.dungeon)?;
    let Some(current) = layout.room(&progress.room) else {
        return Err(failure(format!(
            "venture marker on room {} that dungeon {} does not have",
            progress.room, progress.dungeon
        )));
    };
    if current.exits.is_empty() {
        // CR 701.49c, CR 309.5b: the bottommost room (validated: the unique room without exits).
        host.record(DesignationChange::Venture { player });
        host.remove_dungeon_from_game(player);
        // CR 309.7: removing it completes it.
        host.record(DesignationChange::DungeonCompleted {
            player,
            dungeon: progress.dungeon,
        });
        // CR 701.49c: "an appropriate dungeon card": the same quality filter.
        return enter_new_dungeon(host, choices, ctx, player, quality, false);
    }
    // CR 701.49b, CR 309.5a: follow an arrow pointing away from the current room.
    let mut exits = current.exits.clone();
    exits.sort_unstable();
    exits.dedup();
    let Some(next) = choose_string(choices, ctx, player, exits, ROOM_CHOICE, "CR 701.49b")? else {
        return Err(failure("a room other than the bottommost room has no exit"));
    };
    host.record(DesignationChange::Venture { player });
    host.move_venture_marker(player, &next);
    // CR 309.4c: moving the marker into the room triggers its room ability.
    host.record(DesignationChange::DungeonEntered {
        player,
        dungeon: progress.dungeon,
        room: next,
    });
    Ok(())
}

/// CR 701.49a, CR 701.49d, CR 309.2a, CR 309.4a: choose a dungeon owned outside the game (with
/// `quality`, if any), put it into the command zone and put the marker on its topmost room.
/// `record_venture`: whether [`DesignationChange::Venture`] still has to be recorded.
fn enter_new_dungeon<H: DesignationHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    player: PlayerId,
    quality: Option<&str>,
    record_venture: bool,
) -> Result<(), Interrupt> {
    let chosen = choose_dungeon(choices, ctx, player, host.dungeons_outside(player, quality))?;
    let Some(dungeon) = chosen else {
        // CR 609.3: no dungeon to choose; the venture still happened.
        if record_venture {
            host.record(DesignationChange::Venture { player });
        }
        return Ok(());
    };
    let layout = checked_layout(host, &dungeon)?;
    let Some(top) = layout.topmost().map(|r| r.id.clone()) else {
        return Err(bad_layout(host, format!("dungeon {dungeon} has no rooms")));
    };
    if record_venture {
        host.record(DesignationChange::Venture { player });
    }
    host.put_dungeon(player, &dungeon, &top);
    // CR 309.4a, CR 309.4c: putting the marker on the topmost room enters it
    // (docs/DECISIONS.md, "#62 FP-060").
    host.record(DesignationChange::DungeonEntered {
        player,
        dungeon,
        room: top,
    });
    Ok(())
}

/// A dungeon whose definition can't be used.
fn bad_layout<H: DesignationHost>(host: &H, message: String) -> Interrupt {
    if host.reports_definition_errors() {
        broken(message)
    } else {
        failure(message)
    }
}

/// The host's layout of `dungeon`, checked (R12).
fn checked_layout<H: DesignationHost>(host: &H, dungeon: &str) -> Result<DungeonLayout, Interrupt> {
    let Some(layout) = host.dungeon_layout(dungeon) else {
        return Err(bad_layout(host, format!("unknown dungeon {dungeon}")));
    };
    layout
        .validate()
        .map_err(|e| bad_layout(host, format!("invalid dungeon layout: {e}")))?;
    Ok(layout)
}

/// CR 701.49a: one choice per distinct dungeon, in ascending order.
fn choose_dungeon(
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    player: PlayerId,
    mut candidates: Vec<String>,
) -> Result<Option<String>, Interrupt> {
    candidates.sort_unstable();
    candidates.dedup();
    choose_string(
        choices,
        ctx,
        player,
        candidates,
        DUNGEON_CHOICE,
        "CR 701.49a",
    )
}

/// Choose and enter a dungeon from the owner's outside pool (REQ-SUB-003, CR 701.49a,c).
/// Use this step when the player has no active dungeon, including after CR 704.5t removal.
/// The caller supplies a layout for each eligible card, returning `None` for cards excluded
/// by a quality restriction. Equal dungeon ids refer to the same layout. The lowest card id
/// represents each distinct dungeon. The caller records the venture and, on entry, stores
/// the returned marker on the new object and records [`DesignationChange::DungeonEntered`].
/// With no eligible cards the result is `None` and zones remain unchanged.
///
/// # Errors
/// Suspends for a choice among multiple dungeons. Invalid answers, malformed layouts and
/// failures to allocate a command-zone object leave the pool unchanged.
pub fn venture_from_outside<'a>(
    zones: &mut Zones,
    ids: &mut IdGenerator<ObjectId>,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    player: PlayerId,
    eligible_layout: impl Fn(CardId) -> Option<&'a DungeonLayout>,
) -> Result<Option<(ObjectId, DungeonProgress)>, Interrupt> {
    let mut candidates = BTreeMap::new();
    for card in zones.outside_cards(player, OutsidePool::Dungeon) {
        if let Some(layout) = eligible_layout(card) {
            candidates
                .entry(layout.dungeon.clone())
                .or_insert((card, layout));
        }
    }
    let Some(dungeon) = choose_dungeon(choices, ctx, player, candidates.keys().cloned().collect())?
    else {
        return Ok(None);
    };
    let (card, layout) = candidates
        .remove(&dungeon)
        .ok_or_else(|| failure("unknown dungeon choice"))?;
    layout.validate().map_err(failure)?;
    let room = layout
        .topmost()
        .ok_or_else(|| failure("missing topmost room"))?
        .id
        .clone();
    let object = zones
        .enter_from_outside(
            ids,
            player,
            card,
            OutsidePool::Dungeon,
            MoveRequest::new(ZoneKind::Command),
        )
        .map_err(|e| failure(format!("dungeon entry: {e:?}")))?;
    Ok(Some((object, DungeonProgress { dungeon, room })))
}
