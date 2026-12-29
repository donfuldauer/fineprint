// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Redacted player views, the spectator view and the omniscient state, with their wire schema
//! (REQ-NET-001, REQ-NET-002, REQ-CORE-004; SRS 2.4, 15.1, 15.2).
//!
//! **The security boundary.** [`project_view`] builds the SRS 15.2 [`RedactedGameStateView`]
//! of one [`Viewer`] on top of the projection `V(S, P)` of [`Knowledge::project`]: objects
//! appear as objects only where the projection lists them, and their identity (`cardId`,
//! `cardDefId`, `definitionHash`, `supportStatus`, evaluated characteristics, memory) only when
//! the projection identifies them (R12). Another player's hand is a list of opaque slots
//! (`HAND_<owner>_<slot>`), never engine object ids; a library is a count and a set of known
//! `cardDefId`s, with known positions only in the viewer's own library. A spectator sees what
//! a player who knows nothing beyond public information sees. When in doubt, the view
//! withholds.
//!
//! [`omniscient_state`] builds the unredacted [`OmniscientGameState`] for trusted hosts and
//! tests; it must never be sent to a client.
//!
//! **Versioning.** Every view and the omniscient state carry `matchId`, `stateVersion` and
//! `stateHash` (REQ-NET-001). `stateHash` is `0x` and the 64 lowercase hex digits of
//! [`GameState::state_hash`]; `stateVersion` is supplied by the caller
//! ([`ViewSource::with_state_version`]). Both are computed from the omniscient state only and
//! are the same for every viewer at the same moment.
//!
//! **Encodings.** JSON (`to_json` / `from_json`) and MessagePack (`to_msgpack` /
//! `from_msgpack`, `rmp_serde::to_vec_named`). Maps are ordered, there are no floats, so the
//! same value always gives the same bytes (R3). MessagePack is transport only and never feeds a
//! hash. Decoding takes untrusted input: it is strict, bounded and never panics (R12).
//!
//! **Domain events.** [`redact_events`] turns a batch of trusted [`OmniscientEvent`]s (what
//! happened in one engine call) into the ordered SRS 15.4 [`EngineDomainEvent`]s one viewer may
//! see (REQ-NET-004), with the same projection as the views: one output event per input event,
//! in order; hidden objects are withheld, and an event revealing hidden information to one
//! player reaches the others only redacted ("P1 looked at a card"). `RulesTraceEvent` exists in
//! debug builds and with the `rules-trace` feature only. Codecs: [`events_to_json`],
//! [`events_to_msgpack`], [`events_from_json`], [`events_from_msgpack`].
//!
//! **Determinism.** Building a view reads nothing outside the [`ViewSource`] and changes
//! nothing; every collection is ordered (R3).

#![deny(missing_docs)]

mod announce;
mod build;
mod events;
mod ids;
mod memory;
mod schema;

#[cfg(test)]
mod tests;

use core::fmt;
use std::collections::BTreeMap;

use fineprint_base::ids::{CardId, PlayerId};
use fineprint_dsl::card::CardDefinitionDSL;

use crate::designations::DayNight;
use crate::events::EventState;
use crate::format::FormatConfig;
use crate::knowledge::Knowledge;
use crate::layers::RuleSet;
use crate::mana::ManaPool;
use crate::memory::MemoryTable;
use crate::permanent::Permanents;
use crate::state::GameState;
use crate::zones::Zones;

pub use announce::{AnnouncedTargetView, Announcement, AnnouncementView};
pub use events::{
    EngineDomainEvent, EventZone, Holder, HolderKind, HolderView, OmniscientEvent,
    PlayerLeftReason, TraceEffect, TraceLayerStep, TraceReplacementChoice, TriggerRemovedReason,
    events_from_json, events_from_msgpack, events_to_json, events_to_msgpack, redact_events,
};
#[cfg(any(debug_assertions, feature = "rules-trace"))]
pub use events::{RulesTraceInput, TraceLayerStepView, TraceReplacementChoiceView};
pub use ids::{card_wire, effect_wire, hand_slot_wire, object_wire, player_wire};
pub use schema::{
    AbilityDescriptorView, AnteCardView, CombatStateView, DesignationValueView,
    EvaluatedCharacteristicsView, HandEntryView, HiddenCardView, LibraryView, MAX_VIEW_BYTES,
    MAX_VIEW_DEPTH, ManaPoolEntryView, MemoryChoiceView, ObjectEntryView, OmniscientGameState,
    OmniscientZonesView, PlacedStickerView, PlayerDesignationsView, PlayerView,
    RedactedGameStateView, RedactedZonesView, StatusView, TurnInfoView,
};

/// Who a view is for (REQ-NET-002).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Viewer {
    /// A player of the match: sees public information and what that player may know.
    Player(PlayerId),
    /// A spectator: sees public information only.
    Spectator,
}

/// An error of building, encoding or decoding a view (REQ-NET-002). Messages never contain
/// hidden information.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ViewError {
    /// The viewer is not a player of the match.
    UnknownPlayer(PlayerId),
    /// Encoding failed.
    Encode(String),
    /// Untrusted input could not be decoded.
    Decode(String),
    /// Untrusted input is larger than [`MAX_VIEW_BYTES`].
    TooLarge {
        /// The input's length in bytes.
        len: usize,
        /// The limit.
        max: usize,
    },
}

impl fmt::Display for ViewError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ViewError::UnknownPlayer(p) => write!(f, "unknown player {}", p.get()),
            ViewError::Encode(m) => write!(f, "view encoding failed: {m}"),
            ViewError::Decode(m) => write!(f, "view decoding failed: {m}"),
            ViewError::TooLarge { len, max } => {
                write!(f, "view input of {len} bytes exceeds the limit of {max}")
            }
        }
    }
}

impl std::error::Error for ViewError {}

/// The engine components a view is built from, borrowed (REQ-NET-002). Build one with
/// [`ViewSource::new`] and the `with_*` setters.
///
/// **Omniscient.** A `ViewSource` holds every player's hidden information: it stays on the
/// trusted side and only the results of [`project_view`] go to clients.
#[derive(Clone)]
pub struct ViewSource<'a> {
    activations: Vec<(PlayerId, fineprint_base::ids::ObjectId, String)>,
    planar: Option<(fineprint_base::ids::ObjectId, PlayerId)>,
    stack: &'a [crate::resolve::StackEntry],
    announced: Option<&'a BTreeMap<fineprint_base::ids::ObjectId, Announcement>>,
    command_damage: Option<&'a BTreeMap<PlayerId, BTreeMap<CardId, i64>>>,
    // For evaluating public characteristics. Never project the card map.
    leaders: Option<&'a BTreeMap<CardId, PlayerId>>,
    control: Option<&'a crate::turn::PlayerControl>,
    game: &'a GameState,
    zones: &'a Zones,
    permanents: &'a Permanents,
    memories: &'a MemoryTable,
    knowledge: &'a Knowledge,
    defs: &'a BTreeMap<CardId, CardDefinitionDSL>,
    events: Option<&'a EventState>,
    play: Option<PlayState<'a>>,
    back_faces: Option<&'a std::collections::BTreeSet<fineprint_base::ids::ObjectId>>,
    day_night: Option<DayNight>,
    format: Option<&'a FormatConfig>,
    state_version: u64,
    match_id: String,
    sandboxed: bool,
}

#[derive(Clone, Copy)]
struct PlayState<'a> {
    pools: &'a BTreeMap<PlayerId, ManaPool>,
    lands: &'a BTreeMap<PlayerId, i64>,
    rules: &'a RuleSet,
}

impl fmt::Debug for ViewSource<'_> {
    /// Only the non-hidden settings (the components hold hidden information).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ViewSource")
            .field("match_id", &self.match_id)
            .field("state_version", &self.state_version)
            .field("sandboxed", &self.sandboxed)
            .finish_non_exhaustive()
    }
}

impl<'a> ViewSource<'a> {
    /// Only the current priority choice can supply activation highlights.
    pub(crate) fn with_priority(
        mut self,
        pending: Option<crate::choice::PendingChoiceRequest>,
    ) -> Self {
        use crate::choice::{ChoicePayload, ChoiceResponse};
        if let Some(request) = pending
            && let ChoicePayload::PriorityAction { actions, .. } = request.payload
        {
            self.activations = actions
                .into_iter()
                .filter_map(|action| match action {
                    ChoiceResponse::Activate { object, ability_id } => {
                        Some((request.chooser, object, ability_id))
                    }
                    _ => None,
                })
                .collect();
        }
        self
    }

    /// A source over the given components, with no event state (phase and step `null`, no
    /// counters or damage), no format (rules baseline [`crate::format::RULES_BASELINE`]),
    /// state version 0, match id `match-0`, not sandboxed.
    #[must_use]
    pub fn new(
        game: &'a GameState,
        zones: &'a Zones,
        permanents: &'a Permanents,
        memories: &'a MemoryTable,
        knowledge: &'a Knowledge,
        defs: &'a BTreeMap<CardId, CardDefinitionDSL>,
    ) -> ViewSource<'a> {
        ViewSource {
            game,
            zones,
            permanents,
            memories,
            knowledge,
            defs,
            events: None,
            stack: &[],
            announced: None,
            activations: Vec::new(),
            planar: None,
            command_damage: None,
            leaders: None,
            control: None,
            play: None,
            back_faces: None,
            day_night: None,
            format: None,
            state_version: 0,
            match_id: "match-0".to_owned(),
            sandboxed: false,
        }
    }

    pub(crate) fn with_planar(
        mut self,
        planar: Option<(fineprint_base::ids::ObjectId, PlayerId)>,
    ) -> Self {
        self.planar = planar;
        self
    }
    pub(crate) fn with_stack(mut self, stack: &'a [crate::resolve::StackEntry]) -> Self {
        self.stack = stack;
        self
    }

    /// What was announced for the entries of the stack (CR 603.3c, 700.2b).
    pub(crate) fn with_announced(
        mut self,
        announced: &'a BTreeMap<fineprint_base::ids::ObjectId, Announcement>,
    ) -> Self {
        self.announced = Some(announced);
        self
    }

    pub(crate) fn with_control(mut self, control: &'a crate::turn::PlayerControl) -> Self {
        self.control = Some(control);
        self
    }

    pub(crate) fn with_back_faces(
        mut self,
        faces: &'a std::collections::BTreeSet<fineprint_base::ids::ObjectId>,
    ) -> Self {
        self.back_faces = Some(faces);
        self
    }

    /// The event state: phase, step, counters and marked damage on objects, and the turn log
    /// summoning sickness reads.
    #[must_use]
    pub fn with_events(mut self, events: &'a EventState) -> Self {
        self.events = Some(events);
        self
    }

    pub(crate) fn with_command_state(
        mut self,
        d: &'a BTreeMap<PlayerId, BTreeMap<CardId, i64>>,
        leaders: &'a BTreeMap<CardId, PlayerId>,
    ) -> Self {
        self.command_damage = Some(d);
        self.leaders = Some(leaders);
        self
    }
    /// The host's mana pools, land plays this turn, and evaluated rule modifiers.
    /// In a tracked game an absent player entry denotes an empty pool or zero plays.
    #[must_use]
    pub fn with_play_state(
        mut self,
        pools: &'a BTreeMap<PlayerId, ManaPool>,
        lands: &'a BTreeMap<PlayerId, i64>,
        rules: &'a RuleSet,
    ) -> Self {
        self.play = Some(PlayState {
            pools,
            lands,
            rules,
        });
        self
    }

    /// The game-level designation, when tracked by the host. An explicitly tracked
    /// [`DayNight::Neither`] is distinct from an unknown designation.
    #[must_use]
    pub fn with_day_night(mut self, day_night: DayNight) -> Self {
        self.day_night = Some(day_night);
        self
    }

    /// The match's format: its `rules_baseline` is reported.
    #[must_use]
    pub fn with_format(mut self, format: &'a FormatConfig) -> Self {
        self.format = Some(format);
        self
    }

    /// The `stateVersion` to report (REQ-NET-001).
    #[must_use]
    pub fn with_state_version(mut self, version: u64) -> Self {
        self.state_version = version;
        self
    }

    /// The `matchId` to report.
    #[must_use]
    pub fn with_match_id(mut self, match_id: &str) -> Self {
        match_id.clone_into(&mut self.match_id);
        self
    }

    /// Whether the match runs in sandbox mode.
    #[must_use]
    pub fn with_sandboxed(mut self, sandboxed: bool) -> Self {
        self.sandboxed = sandboxed;
        self
    }
}

/// The SRS 15.2 redacted view of `viewer` (REQ-NET-002, REQ-CORE-004): built on the projection
/// `V(S, P)` ([`Knowledge::project`]) for a player, and on the public information only for a
/// spectator. Contains nothing the viewer is not entitled to. Pure and deterministic.
///
/// # Errors
/// [`ViewError::UnknownPlayer`] if a player viewer is not a player of the match.
pub fn project_view(
    src: &ViewSource<'_>,
    viewer: Viewer,
) -> Result<RedactedGameStateView, ViewError> {
    build::project(src, viewer)
}

/// The unredacted state: every object of every zone in full, libraries top first
/// (REQ-NET-001). **For trusted hosts and tests only; never send it to a client** (R12). Pure
/// and deterministic.
///
/// # Errors
/// None today; the `Result` leaves room for checks of the source.
pub fn omniscient_state(src: &ViewSource<'_>) -> Result<OmniscientGameState, ViewError> {
    Ok(build::omniscient(src))
}
