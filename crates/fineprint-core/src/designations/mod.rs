// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Game, player and permanent designations (REQ-SUB-003, SRS §10.3): the monarch (CR 726), the
//! initiative (CR 727) with dungeons and venture (CR 309, CR 701.49), day and night (CR 732,
//! CR 502.2, CR 702.145), the Ring tempting you (CR 701.54), speed (CR 702.178, CR 702.179) and
//! the city's blessing (CR 702.131), plus the generic `SET_DESIGNATION` instruction over the
//! open designation registry (SRS §3.1).
//!
//! Designation procedures use [`DesignationHost`]. The [`venture_from_outside`] adapter
//! also supports choosing and entering a dungeon directly from the owner's real zone storage.
//! A designation change has no `GameEvent` (contracts/), so every change is a pinned host
//! bookkeeping call followed by [`DesignationHost::record`] with a [`DesignationChange`]; see
//! docs/DECISIONS.md, "#62 FP-060". The inherent sourceless triggers of the monarch, the
//! initiative and speed (SRS §8.2 item 6, REQ-EVENT-002) are kept registered in
//! [`SourcelessTriggers`] in step with the designations, and this module provides the parts
//! that type leaves to its caller: one monarch and one initiative holder at a time
//! (CR 726.3, CR 727.3), the speed ability's intervening "if" (CR 603.4) and its "only once
//! each turn" (CR 702.179d).
//!
//! Determinism (R3, REQ-CORE-006): ordered containers only, ascending ids, APNAP order for
//! player selections, saturating integer arithmetic, no I/O, no clock and no randomness.
//! Nothing here branches on a card (R4); dungeon layouts are untrusted host data (R12).

use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_dsl::choice::{ChoiceKind, ChoiceSpec};
use fineprint_dsl::expr::{PlayerSelectorAST, ReferenceAST};

use crate::choice::{
    ChoiceContext, ChoiceError, ChoicePayload, ChoiceReason, ChoiceResponse, ChoiceValue,
    Generated, Interrupt, ResolvedCandidates, ResolvedChoice, generate_request,
};
use crate::interp::{EvalContext, InterpEnv, InterpError};
use crate::state::DesignationValue;
use crate::triggers::SourcelessTriggers;

mod day_night;
mod dungeon;
mod instruction;
pub(crate) mod player;
mod ring;
mod speed;

pub use day_night::{
    apply_untap_day_night_check, day_night_check, daybound_nightbound_check, set_day_night_to,
};
pub use dungeon::{venture, venture_from_outside};
pub use instruction::execute_designation_instruction;
pub use player::{
    become_monarch, initiative_combat_damage_triggers, initiative_upkeep_trigger,
    monarch_combat_damage_triggers, monarch_end_step_trigger, resolve_initiative_combat_damage,
    resolve_initiative_venture, resolve_monarch_combat_damage, resolve_monarch_end_step,
    take_initiative,
};
pub use ring::{is_ring_bearer, ring_abilities_unlocked, ring_tempts};
pub use speed::{
    ascend_permanent_check, ascend_spell_resolves, gain_citys_blessing, has_max_speed,
    increase_speed, resolve_speed_trigger, speed_for_effects, speed_trigger,
    sync_speed_registration,
};

#[cfg(test)]
mod choice_tests;
#[cfg(test)]
mod test_host;
#[cfg(test)]
mod tests;

/// The designation key of the monarch (CR 726.1).
pub const MONARCH: &str = "monarch";
/// The designation key of the initiative (CR 727.1).
pub const INITIATIVE: &str = "initiative";
/// The designation key of the game's day/night designation (CR 732.1).
pub const DAY_NIGHT: &str = "dayNight";
/// The designation key of the city's blessing (CR 702.131c).
pub const CITYS_BLESSING: &str = "citysBlessing";
/// The designation key of the number of times the Ring has tempted a player (CR 701.54c).
pub const RING_TEMPT_COUNT: &str = "ringTemptCount";
/// The designation key of a Ring-bearer (CR 701.54b).
pub const RING_BEARER: &str = "ringBearer";
/// The dungeon quality "venture into Undercity" names (CR 727.2, CR 701.49d); the host maps it
/// to card data.
pub const UNDERCITY: &str = "Undercity";
/// The greatest speed: a player with this speed has max speed (CR 702.179e).
pub const MAX_SPEED: i64 = 4;
/// The number of permanents a player must control to get the city's blessing (CR 702.131a,
/// CR 702.131b).
pub const CITYS_BLESSING_THRESHOLD: i64 = 10;

/// The game's day/night designation (CR 732.1): neither at the start of the game, then always
/// day or night.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DayNight {
    /// Neither day nor night (the game starts with neither, CR 732.1).
    Neither,
    /// It is day.
    Day,
    /// It is night.
    Night,
}

/// A player's progress through a dungeon (CR 309.4): the dungeon card they own in the command
/// zone and the room their venture marker is on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DungeonProgress {
    /// The dungeon id.
    pub dungeon: String,
    /// The room id the venture marker is on.
    pub room: String,
}

/// One room of a dungeon (CR 309.4).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DungeonRoom {
    /// The room id.
    pub id: String,
    /// The ids of the rooms an arrow from this room points to (CR 309.5a).
    pub exits: Vec<String>,
}

/// The rooms of one dungeon card (CR 309.4), as rules data from the card database (SRS §10.3
/// item 2). `rooms[0]` is the topmost room; the bottommost room is the unique room with no
/// exits. Untrusted host data (R12): see [`DungeonLayout::validate`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DungeonLayout {
    /// The dungeon id.
    pub dungeon: String,
    /// The rooms, topmost first.
    pub rooms: Vec<DungeonRoom>,
}

impl DungeonLayout {
    /// The topmost room (CR 309.4a): `rooms[0]`, if any.
    #[must_use]
    pub fn topmost(&self) -> Option<&DungeonRoom> {
        self.rooms.first()
    }

    /// The bottommost room (CR 309.5b): the unique room with no exits; `None` unless exactly
    /// one room has no exits.
    #[must_use]
    pub fn bottommost(&self) -> Option<&DungeonRoom> {
        let mut ends = self.rooms.iter().filter(|r| r.exits.is_empty());
        let first = ends.next()?;
        if ends.next().is_some() {
            return None;
        }
        Some(first)
    }

    /// The room with id `id`, if any (the first one, for a malformed layout with duplicates).
    #[must_use]
    pub fn room(&self, id: &str) -> Option<&DungeonRoom> {
        self.rooms.iter().find(|r| r.id == id)
    }

    /// Checks the layout (R12): at least one room, distinct room ids, a unique bottommost room
    /// and every exit naming a room of the layout.
    ///
    /// # Errors
    /// A message naming the broken rule.
    pub fn validate(&self) -> Result<(), String> {
        if self.rooms.is_empty() {
            return Err(format!("dungeon {} has no rooms", self.dungeon));
        }
        let mut ids: Vec<&str> = self.rooms.iter().map(|r| r.id.as_str()).collect();
        ids.sort_unstable();
        if ids.windows(2).any(|w| w[0] == w[1]) {
            return Err(format!("dungeon {} has duplicate room ids", self.dungeon));
        }
        if self.bottommost().is_none() {
            return Err(format!(
                "dungeon {} has no unique bottommost room",
                self.dungeon
            ));
        }
        for room in &self.rooms {
            if let Some(bad) = room.exits.iter().find(|e| self.room(e).is_none()) {
                return Err(format!(
                    "dungeon {}: room {} has an exit to missing room {bad}",
                    self.dungeon, room.id
                ));
            }
        }
        Ok(())
    }
}

/// What a designation is on: a player or an object (SRS §3.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum DesignationSubject {
    /// A player designation.
    Player(PlayerId),
    /// An object designation.
    Object(ObjectId),
}

/// One designation change, passed to [`DesignationHost::record`] after the host setters of the
/// same change, in the order the changes happen (SRS §14.4 `DESIGNATION_GAINED`). The
/// integration unit turns these into trigger events and, for the city's blessing, reapplies
/// continuous effects before trigger detection (CR 702.131d).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum DesignationChange {
    /// A player became the monarch (CR 726.3); only when the holder actually changes.
    Monarch {
        /// The previous monarch, if any.
        from: Option<PlayerId>,
        /// The new monarch.
        to: PlayerId,
    },
    /// A player took the initiative (CR 727.3); also when `from == Some(to)` (CR 727.5).
    InitiativeTaken {
        /// The previous holder, if any.
        from: Option<PlayerId>,
        /// The player who took it.
        to: PlayerId,
    },
    /// The game's day/night designation changed (CR 732.1, CR 732.1a); only on a real change.
    DayNight {
        /// The designation before.
        from: DayNight,
        /// The designation after.
        to: DayNight,
    },
    /// A player got the city's blessing (CR 702.131).
    CitysBlessing {
        /// The player.
        player: PlayerId,
    },
    /// A player ventured into the dungeon (CR 701.49).
    Venture {
        /// The venturing player.
        player: PlayerId,
    },
    /// A venture marker was moved or put into `room` (CR 309.4c: the room ability triggers;
    /// its source is the dungeon card and its controller that card's owner).
    DungeonEntered {
        /// The dungeon's owner.
        player: PlayerId,
        /// The dungeon id.
        dungeon: String,
        /// The room entered.
        room: String,
    },
    /// A player completed a dungeon (CR 309.7).
    DungeonCompleted {
        /// The dungeon's owner.
        player: PlayerId,
        /// The dungeon id.
        dungeon: String,
    },
    /// The Ring tempted a player (CR 701.54d); always, even when no creature became the
    /// Ring-bearer.
    RingTempted {
        /// The tempted player.
        player: PlayerId,
        /// The number of times the Ring has tempted them, after this time.
        count: i64,
    },
    /// A creature became a player's Ring-bearer (CR 701.54a).
    RingBearer {
        /// The player.
        player: PlayerId,
        /// The creature.
        object: ObjectId,
    },
    /// A player's speed changed (CR 702.179).
    SpeedChanged {
        /// The player.
        player: PlayerId,
        /// The speed before (`None` = no speed).
        from: Option<i64>,
        /// The speed after.
        to: i64,
    },
    /// A generic `SET_DESIGNATION` over the open registry (SRS §3.1).
    Other {
        /// The player or object.
        subject: DesignationSubject,
        /// The designation key.
        key: String,
        /// The new value; `None` = removed.
        value: Option<DesignationValue>,
    },
}

/// The game as the designation procedures read and change it (REQ-SUB-003). The integration
/// unit implements it on the real game state; tests implement it with synthetic fakes. Only
/// the question whether a change is prohibited has a default body.
pub trait DesignationHost: InterpEnv {
    /// The game's day/night designation (CR 732.1).
    fn day_night(&self) -> DayNight;
    /// Whether an effect says that it can't become `to` (CR 101.2).
    fn day_night_prohibited(&self, _to: DayNight) -> bool {
        false
    }
    /// Sets the game's day/night designation.
    fn set_day_night(&mut self, to: DayNight);
    /// The monarch, if any (CR 726.1).
    fn monarch(&self) -> Option<PlayerId>;
    /// CR 101.2. Whether nothing keeps `player` from becoming the monarch.
    fn may_become_monarch(&self, _player: PlayerId) -> bool {
        true
    }
    /// CR 101.2. Whether nothing keeps `player` from venturing into the dungeon.
    fn may_venture(&self, _player: PlayerId) -> bool {
        true
    }
    /// Sets the monarch.
    fn set_monarch(&mut self, to: Option<PlayerId>);
    /// The player who has the initiative, if any (CR 727.1).
    fn initiative(&self) -> Option<PlayerId>;
    /// Sets the player who has the initiative.
    fn set_initiative(&mut self, to: Option<PlayerId>);
    /// A player's speed; `None` = no speed (CR 702.179b).
    fn speed(&self, player: PlayerId) -> Option<i64>;
    /// Sets a player's speed.
    fn set_speed(&mut self, player: PlayerId, to: Option<i64>);
    /// The turn number in which the player's speed ability last triggered, if any
    /// (CR 702.179d).
    fn last_speed_trigger_turn(&self, player: PlayerId) -> Option<u64>;
    /// Records the turn number in which the player's speed ability triggered.
    fn set_last_speed_trigger_turn(&mut self, player: PlayerId, turn: u64);
    /// The number of times the Ring has tempted a player (CR 701.54c).
    fn ring_tempt_count(&self, player: PlayerId) -> i64;
    /// Sets the number of times the Ring has tempted a player.
    fn set_ring_tempt_count(&mut self, player: PlayerId, count: i64);
    /// Whether a player has the emblem named The Ring (CR 701.54c).
    fn has_ring_emblem(&self, player: PlayerId) -> bool;
    /// Gives a player the emblem named The Ring (CR 701.54c).
    fn give_ring_emblem(&mut self, player: PlayerId);
    /// A player's Ring-bearer designation, if any (CR 701.54b).
    fn ring_bearer(&self, player: PlayerId) -> Option<ObjectId>;
    /// Sets or clears a player's Ring-bearer.
    fn set_ring_bearer(&mut self, player: PlayerId, to: Option<ObjectId>);
    /// The phased-in battlefield creatures a player controls, ascending id.
    fn creatures_controlled(&self, player: PlayerId) -> Vec<ObjectId>;
    /// The number of permanents a player controls (CR 702.131).
    fn permanents_controlled(&self, player: PlayerId) -> i64;
    /// Whether a player has the city's blessing (CR 702.131c).
    fn has_citys_blessing(&self, player: PlayerId) -> bool;
    /// Gives a player the city's blessing for the rest of the game (CR 702.131a).
    fn set_citys_blessing(&mut self, player: PlayerId);
    /// The player's dungeon progress; `None` = no dungeon card of theirs in the command zone.
    fn dungeon_progress(&self, player: PlayerId) -> Option<DungeonProgress>;
    /// The dungeon ids the player owns outside the game, ascending and distinct; with a
    /// quality, only those having it (CR 309.2a, CR 701.49d).
    fn dungeons_outside(&self, player: PlayerId, quality: Option<&str>) -> Vec<String>;
    /// The layout of a dungeon, if the host knows it.
    fn dungeon_layout(&self, dungeon: &str) -> Option<DungeonLayout>;
    /// Puts a dungeon the player owns into the command zone with the venture marker on `room`
    /// (CR 309.4a).
    fn put_dungeon(&mut self, player: PlayerId, dungeon: &str, room: &str);
    /// Moves the player's venture marker to `room` (CR 309.5a).
    fn move_venture_marker(&mut self, player: PlayerId, room: &str);
    /// Removes the player's dungeon card from the game (CR 309.5b); where it goes is the
    /// host's decision.
    fn remove_dungeon_from_game(&mut self, player: PlayerId);
    /// Sets (`Some`) or removes (`None`) a player designation.
    fn set_player_designation(&mut self, player: PlayerId, key: &str, to: Option<DesignationValue>);
    /// Sets (`Some`) or removes (`None`) an object designation.
    fn set_object_designation(&mut self, object: ObjectId, key: &str, to: Option<DesignationValue>);
    /// The player-scoped sourceless trigger registrations (REQ-EVENT-002).
    fn sourceless_mut(&mut self) -> &mut SourcelessTriggers;
    /// The player draws `count` cards.
    ///
    /// # Errors
    /// Any interrupt of the draw.
    fn draw_cards(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        player: PlayerId,
        count: i64,
    ) -> Result<(), Interrupt>;
    /// Records a designation change, after the setters of that change.
    fn record(&mut self, change: DesignationChange);
}

/// A procedure failure.
fn failure(msg: impl Into<String>) -> Interrupt {
    Interrupt::Error(ChoiceError::Procedure(msg.into()))
}

/// Part of a definition can't be carried out ([`crate::choice::definition_errors`]).
fn broken(msg: impl Into<String>) -> Interrupt {
    crate::choice::DefinitionError::new(msg).into()
}

/// A malformed expression (REQ-DSL-003).
fn interp_err(e: InterpError) -> Interrupt {
    broken(format!("interpreter: {e}"))
}

/// The host as the interpreter's environment.
fn env<H: DesignationHost>(host: &H) -> &dyn InterpEnv {
    host
}

/// Every player in APNAP order (CR 101.4): seat order rotated so the active player is first.
fn apnap(env: &dyn InterpEnv) -> Vec<PlayerId> {
    let mut players = env.players();
    if let Some(active) = env.active_player()
        && let Some(pos) = players.iter().position(|p| *p == active)
    {
        players.rotate_left(pos);
    }
    players
}

/// `players`, de-duplicated and sorted into APNAP order (CR 101.4); players not in the game are
/// dropped (CR 101.3).
fn in_apnap_order(env: &dyn InterpEnv, players: &[PlayerId]) -> Vec<PlayerId> {
    let mut out: Vec<PlayerId> = Vec::new();
    for p in apnap(env) {
        if players.contains(&p) && !out.contains(&p) {
            out.push(p);
        }
    }
    out
}

/// Asks `chooser` to pick one of `candidates` (distinct, ascending) and returns it; never asks
/// for one candidate. `option_type` names what is chosen in the `CHOOSE_OPTION_OR_VALUE`
/// request; the answer is `SubmitChoiceValue` with a `Text` value (docs/DECISIONS.md,
/// "#62 FP-060 — String choices are CHOOSE_OPTION_OR_VALUE requests"). `None` for no
/// candidate (CR 609.3).
fn choose_string(
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    chooser: PlayerId,
    candidates: Vec<String>,
    option_type: &str,
    cr: &str,
) -> Result<Option<String>, Interrupt> {
    if candidates.len() < 2 {
        return Ok(candidates.into_iter().next());
    }
    // The shape of a one-of-several text choice; its label is set to what is chosen below.
    let spec = ChoiceSpec::new(
        PlayerSelectorAST::Ref(ReferenceAST::Controller),
        ChoiceKind::Pile,
    );
    let resolved = ResolvedChoice {
        chooser,
        candidates: ResolvedCandidates::Strings(candidates.clone()),
        min: 1,
        max: 1,
        reveal_to: Vec::new(),
        division: None,
        default: None,
        reason: ChoiceReason {
            cr: cr.to_owned(),
            source: ctx.source,
        },
    };
    let Generated::Ask(mut request) = generate_request(choices.next_request_id(), &spec, resolved)?
    else {
        return Err(failure("random designation choices are not supported"));
    };
    if let ChoicePayload::ChooseOptionOrValue {
        option_type: label, ..
    } = &mut request.payload
    {
        option_type.clone_into(label);
    }
    match choices.ask(request)? {
        ChoiceResponse::SubmitChoiceValue {
            value: ChoiceValue::Text(s),
        } if candidates.contains(&s) => Ok(Some(s)),
        _ => Err(failure(format!(
            "expected one of the {option_type} candidates"
        ))),
    }
}

/// Asks `chooser` to pick one of `candidates` (distinct, ascending) and returns it; never asks
/// for one candidate. `None` for no candidate (CR 609.3).
pub(crate) fn choose_object(
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    chooser: PlayerId,
    candidates: Vec<ObjectId>,
    cr: &str,
) -> Result<Option<ObjectId>, Interrupt> {
    if candidates.len() < 2 {
        return Ok(candidates.into_iter().next());
    }
    let spec = ChoiceSpec::new(
        PlayerSelectorAST::Ref(ReferenceAST::Controller),
        ChoiceKind::Objects,
    );
    let resolved = ResolvedChoice {
        chooser,
        candidates: ResolvedCandidates::Objects(candidates.clone()),
        min: 1,
        max: 1,
        reveal_to: Vec::new(),
        division: None,
        default: None,
        reason: ChoiceReason {
            cr: cr.to_owned(),
            source: ctx.source,
        },
    };
    let Generated::Ask(request) = generate_request(choices.next_request_id(), &spec, resolved)?
    else {
        return Err(failure("random designation choices are not supported"));
    };
    match choices.ask(request)? {
        ChoiceResponse::SubmitObjectSelection { objects }
            if objects.len() == 1 && candidates.contains(&objects[0]) =>
        {
            Ok(Some(objects[0]))
        }
        _ => Err(failure("expected exactly one of the candidate objects")),
    }
}
