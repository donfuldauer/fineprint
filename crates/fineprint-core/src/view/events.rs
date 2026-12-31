// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The SRS 15.4 domain event stream with per-viewer redaction (REQ-NET-004, REQ-NET-001,
//! REQ-CORE-004).
//!
//! The engine describes what happened in one call as a batch of trusted, omniscient
//! [`OmniscientEvent`]s. [`redact_events`] turns that batch into the ordered array of
//! [`EngineDomainEvent`]s one [`Viewer`] may see: one output event per input event, in the
//! input order. What is shown is decided only by the viewer's projection `V(S, P)`
//! ([`crate::knowledge::Knowledge::project`]; the spectator's public-only projection for a
//! spectator), with the same notions of "visible" (the object is listed as an object) and
//! "identified" (the viewer may know its card) as the redacted views. An event that reveals
//! hidden information to one player ("P1 looked at the top card") reaches everyone else only in
//! redacted form ("P1 looked at a card"). When in doubt, the event withholds (R12).
//!
//! Redaction reads the CURRENT state of the [`ViewSource`]: redact right after the engine call
//! that produced the events. An object that has since moved to a hidden zone is withheld.
//!
//! **Encodings.** A plain JSON / MessagePack array of event objects, internally tagged by
//! `type` (the SRS name verbatim), camelCase members, UPPER_SNAKE enum values, no floats, every
//! member always present (`null` when withheld). Decoding takes untrusted input: strict, bounded
//! and never panics (R12).
//!
//! **Debug gate.** [`OmniscientEvent::RulesTrace`] and [`EngineDomainEvent::RulesTrace`] exist
//! only in debug builds and with the `rules-trace` feature.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Cursor;

use fineprint_base::ids::{EffectId, ObjectId, PlayerId};
use serde::{Deserialize, Serialize};

use super::build::spectator_projection;
#[cfg(any(debug_assertions, feature = "rules-trace"))]
use super::ids::effect_wire;
use super::ids::{object_wire, player_wire};
use super::schema::{DesignationValueView, MAX_VIEW_BYTES, MAX_VIEW_DEPTH};
use super::{Announcement, AnnouncementView, ViewError, ViewSource, Viewer};
use crate::knowledge::{HandView, ObjectView, ZonesView};

// -------------------------------------------------------------------------------------------
// Input: trusted, omniscient events (never sent to a client)
// -------------------------------------------------------------------------------------------

/// What a designation or an attachment is held by (trusted input).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Holder {
    /// An object.
    Object(ObjectId),
    /// A player.
    Player(PlayerId),
}

/// Why a triggered ability was removed instead of being put on the stack (SRS 15.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TriggerRemovedReason {
    /// Its intervening "if" condition was false (`INTERVENING_IF_FALSE`).
    InterveningIfFalse,
    /// It had no legal targets (`NO_LEGAL_TARGETS`).
    NoLegalTargets,
}

/// Why a player left the game (SRS 15.4 `PlayerLeftGameEvent{reason}`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayerLeftReason {
    /// The player conceded (`CONCEDED`; CR 104.3a).
    Conceded,
    /// The player's clock ran out (`TIMED_OUT`).
    TimedOut,
    /// The player lost the game (`LOST_THE_GAME`).
    LostTheGame,
}

/// A zone kind named by an event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventZone {
    /// A library (`LIBRARY`).
    Library,
    /// A hand (`HAND`).
    Hand,
    /// The battlefield (`BATTLEFIELD`).
    Battlefield,
    /// A graveyard (`GRAVEYARD`).
    Graveyard,
    /// The stack (`STACK`).
    Stack,
    /// Exile (`EXILE`).
    Exile,
    /// The command zone (`COMMAND`).
    Command,
}

/// A continuous or replacement effect named by a rules trace, with the object it comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TraceEffect {
    /// The effect.
    pub effect: EffectId,
    /// The object the effect comes from, if any.
    pub source: Option<ObjectId>,
}

/// One step of the layer order applied (a rules trace entry).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TraceLayerStep {
    /// The layer (or sublayer) name.
    pub layer: String,
    /// The effect applied in that layer.
    pub effect: TraceEffect,
}

/// One replacement tier choice made (a rules trace entry).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TraceReplacementChoice {
    /// The tier name.
    pub tier: String,
    /// The effect chosen in that tier.
    pub effect: TraceEffect,
}

/// The rules trace of one engine call (SRS 15.4 `RulesTraceEvent`; debug builds only).
#[cfg(any(debug_assertions, feature = "rules-trace"))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RulesTraceInput {
    /// The layer order applied, in application order.
    pub layer_order: Vec<TraceLayerStep>,
    /// The dependency loops resolved, each as its effects.
    pub dependency_loops_resolved: Vec<Vec<TraceEffect>>,
    /// The replacement tier choices made, in order.
    pub replacement_tier_choices: Vec<TraceReplacementChoice>,
}

/// One thing that happened, with every hidden detail (REQ-NET-004). **Trusted and omniscient:
/// never send it to a client**; [`redact_events`] gives what a viewer may see.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OmniscientEvent {
    /// A decision was accepted. The choice payload stays private.
    ChoiceMade {
        /// The acting or affected player.
        player: PlayerId,
    },
    /// A moved card under its new identity (CR 400.7).
    ZoneChanged {
        /// The object.
        object: ObjectId,
        /// The origin zone.
        from: EventZone,
        /// The destination zone.
        to: EventZone,
    },
    /// A token entered the battlefield.
    TokenCreated {
        /// The object.
        object: ObjectId,
    },
    /// A spell was cast.
    SpellCast {
        /// The acting or affected player.
        player: PlayerId,
        /// The object.
        object: ObjectId,
        /// Its modes and its targets.
        announcement: Option<Announcement>,
    },
    /// An ability was activated, including mana abilities.
    AbilityActivated {
        /// The acting or affected player.
        player: PlayerId,
        /// The ability source.
        source: ObjectId,
        /// The ability's object on the stack; `None` for a mana ability.
        stack_object: Option<ObjectId>,
        /// The ability, its modes and its targets.
        announcement: Option<Announcement>,
    },
    /// Resolution of the top stack entry finished.
    StackResolved {
        /// The controller.
        controller: PlayerId,
        /// The object.
        object: ObjectId,
    },
    /// An attacker and its attack target.
    AttackDeclared {
        /// The attacker.
        attacker: ObjectId,
        /// The recipient.
        target: Holder,
    },
    /// A blocker and the attacking creature it blocked.
    BlockDeclared {
        /// The blocker.
        blocker: ObjectId,
        /// The attacker.
        attacker: ObjectId,
    },
    /// Damage dealt after replacement and prevention.
    DamageDealt {
        /// The recipient.
        target: Holder,
        /// The amount dealt.
        amount: i64,
        /// Whether this was combat damage.
        combat: bool,
    },
    /// The actual counter change after replacement, signed.
    CountersChanged {
        /// The recipient.
        target: Holder,
        /// The signed change.
        delta: i64,
    },
    /// Life gained or lost.
    LifeChanged {
        /// The acting or affected player.
        player: PlayerId,
        /// The signed change.
        delta: i64,
    },
    /// A permanent tapped or untapped.
    TappedChanged {
        /// The object.
        object: ObjectId,
        /// The resulting tapped state.
        tapped: bool,
    },
    /// CR 708.9. A compulsory public reveal before departure or game end.
    FaceDownRevealed {
        /// Public object, including the merged permanent for a component.
        object: ObjectId,
        /// Revealed definition, never the physical card ID.
        card_def_id: String,
    },
    /// A reveal action. The object is named only if still visible.
    CardRevealed {
        /// The object.
        object: ObjectId,
    },

    /// A triggered ability was put on the stack.
    TriggerPutOnStack {
        /// The ability's controller.
        controller: PlayerId,
        /// The object the ability comes from.
        source: ObjectId,
        /// The ability's object on the stack.
        stack_object: ObjectId,
        /// The ability's id in the source's definition.
        ability_id: String,
        /// The ability, its modes and its targets; `None` for one that a sandbox command made.
        announcement: Option<Announcement>,
    },
    /// A triggered ability was removed instead of being put on the stack.
    TriggerRemoved {
        /// The ability's controller.
        controller: PlayerId,
        /// The object the ability comes from.
        source: ObjectId,
        /// The ability's id in the source's definition.
        ability_id: String,
        /// Why it was removed.
        reason: TriggerRemovedReason,
    },
    /// A cost was paid.
    CostPaid {
        /// The paying player.
        player: PlayerId,
        /// The object whose spell or ability the cost is for.
        source: ObjectId,
        /// The kinds of cost paid (rules vocabulary kinds).
        cost_kinds: Vec<String>,
        /// The objects used to pay (sacrificed, discarded, exiled, tapped, ...).
        objects: Vec<ObjectId>,
    },
    /// A designation was set, changed or removed.
    DesignationChanged {
        /// The designation key.
        designation: String,
        /// Who holds it.
        holder: Holder,
        /// The new value, `None` when removed.
        value: Option<DesignationValueView>,
    },
    /// An object transformed.
    Transform {
        /// The object.
        object: ObjectId,
        /// The face now up.
        face_index: u32,
    },
    /// Objects merged.
    Merge {
        /// The merged permanent.
        result: ObjectId,
        /// The objects merged into it.
        merged: Vec<ObjectId>,
    },
    /// Objects melded.
    Meld {
        /// The melded permanent.
        result: ObjectId,
        /// The melded parts.
        parts: Vec<ObjectId>,
    },
    /// An object's controller changed.
    ControlChanged {
        /// The object.
        object: ObjectId,
        /// The old controller.
        from: PlayerId,
        /// The new controller.
        to: PlayerId,
    },
    /// An attachment moved.
    AttachmentChanged {
        /// The attached object.
        attachment: ObjectId,
        /// What it was attached to, if anything.
        from: Option<Holder>,
        /// What it is attached to now, if anything.
        to: Option<Holder>,
    },
    /// A player left the game (CR 800.4 in a multiplayer game).
    PlayerLeftGame {
        /// The player.
        player: PlayerId,
        /// Why.
        reason: PlayerLeftReason,
    },
    /// A loop shortcut was applied.
    ShortcutApplied {
        /// The player who proposed it.
        player: PlayerId,
        /// How many iterations were applied.
        iterations: u64,
    },
    /// The engine detected a fault.
    EngineFault {
        /// The fault kind.
        kind: String,
        /// Details (may contain hidden information; never shown to a viewer).
        details: String,
    },
    /// A player drew cards.
    CardsDrawn {
        /// The drawing player.
        player: PlayerId,
        /// The drawn objects (their ids after the draw).
        objects: Vec<ObjectId>,
    },
    /// A player looked at cards.
    LookedAtCards {
        /// The looking player.
        player: PlayerId,
        /// The objects looked at.
        objects: Vec<ObjectId>,
        /// The zone they were looked at in.
        zone: EventZone,
    },
    /// CR 706. A player rolled a die that shows numbers.
    DieRolled {
        /// The rolling player.
        player: PlayerId,
        /// The number of sides.
        sides: i64,
        /// The face that came up.
        natural: i64,
        /// The result after modifiers.
        result: i64,
    },
    /// CR 705. A player flipped a coin.
    CoinFlipped {
        /// The flipping player.
        player: PlayerId,
        /// Whether it came up heads.
        heads: bool,
        /// Whether the player won the flip, `None` for a flip that nobody wins or loses.
        won: Option<bool>,
    },
    /// CR 701.38. A player voted.
    VoteCast {
        /// The voter.
        player: PlayerId,
        /// The player or object voted for.
        target: Option<Holder>,
        /// The word voted for, `yes` or `no` for a yes-or-no vote.
        label: Option<String>,
        /// The players who may know a secret vote; `None` for an open one.
        known_to: Option<BTreeSet<PlayerId>>,
    },
    /// The rules trace of the call (debug builds only).
    #[cfg(any(debug_assertions, feature = "rules-trace"))]
    RulesTrace(RulesTraceInput),
}

// -------------------------------------------------------------------------------------------
// Output: the redacted wire events
// -------------------------------------------------------------------------------------------

/// The kind of a [`HolderView`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum HolderKind {
    /// An object (`OBJECT`).
    Object,
    /// A player (`PLAYER`).
    Player,
}

/// What a designation or an attachment is held by, as one viewer may see it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HolderView {
    /// `OBJECT` or `PLAYER`.
    pub kind: HolderKind,
    /// `OBJ_<n>` / `PLAYER_<n>`; `null` when an object is not visible to the viewer.
    pub id: Option<String>,
}

/// One layer step of a redacted rules trace.
#[cfg(any(debug_assertions, feature = "rules-trace"))]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TraceLayerStepView {
    /// The layer name.
    pub layer: String,
    /// `EFF_<n>`, only when the effect's source is identified by the viewer.
    pub effect_id: Option<String>,
}

/// One replacement tier choice of a redacted rules trace.
#[cfg(any(debug_assertions, feature = "rules-trace"))]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TraceReplacementChoiceView {
    /// The tier name.
    pub tier: String,
    /// `EFF_<n>`, only when the effect's source is identified by the viewer.
    pub effect_id: Option<String>,
}

/// One SRS 15.4 domain event as one viewer may see it (REQ-NET-004). Safe to send to that
/// viewer. On the wire an object with `type` the SRS event name (`TriggerPutOnStackEvent`, ...)
/// and camelCase members; withheld values are `null` (or omitted from a list and counted).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", deny_unknown_fields)]
pub enum EngineDomainEvent {
    /// A decision was accepted. The choice payload stays private.
    #[serde(rename = "ChoiceMadeEvent", rename_all = "camelCase")]
    ChoiceMade {
        /// The acting or affected player.
        player_id: String,
    },
    /// A moved card under its new identity (CR 400.7).
    #[serde(rename = "ZoneChangedEvent", rename_all = "camelCase")]
    ZoneChanged {
        /// The object.
        object_id: Option<String>,
        /// The origin zone.
        from: String,
        /// The destination zone.
        to: String,
    },
    /// A token entered the battlefield.
    #[serde(rename = "TokenCreatedEvent", rename_all = "camelCase")]
    TokenCreated {
        /// The object.
        object_id: Option<String>,
    },
    /// A spell was cast.
    #[serde(rename = "SpellCastEvent", rename_all = "camelCase")]
    SpellCast {
        /// The acting or affected player.
        player_id: String,
        /// The object.
        object_id: Option<String>,
        /// What the viewer may know of its announcement (CR 603.3c, 700.2b); `null` when withheld.
        #[serde(default)]
        announcement: Option<AnnouncementView>,
    },
    /// An ability was activated, including mana abilities.
    #[serde(rename = "AbilityActivatedEvent", rename_all = "camelCase")]
    AbilityActivated {
        /// The acting or affected player.
        player_id: String,
        /// The ability source.
        source_id: Option<String>,
        /// `OBJ_<n>` iff the ability is on the stack; `null` for a mana ability.
        #[serde(default)]
        stack_object_id: Option<String>,
        /// What the viewer may know of its announcement (CR 603.3c, 700.2b); `null` when withheld.
        #[serde(default)]
        announcement: Option<AnnouncementView>,
    },
    /// Resolution of the top stack entry finished.
    #[serde(rename = "StackResolvedEvent", rename_all = "camelCase")]
    StackResolved {
        /// The controller.
        controller_id: String,
        /// `OBJ_<n>` of the stack entry, which has left the stack.
        object_id: Option<String>,
    },
    /// An attacker and its attack target.
    #[serde(rename = "AttackDeclaredEvent", rename_all = "camelCase")]
    AttackDeclared {
        /// The attacker.
        attacker_id: Option<String>,
        /// The recipient.
        target: HolderView,
    },
    /// A blocker and the attacking creature it blocked.
    #[serde(rename = "BlockDeclaredEvent", rename_all = "camelCase")]
    BlockDeclared {
        /// The blocker.
        blocker_id: Option<String>,
        /// The attacker.
        attacker_id: Option<String>,
    },
    /// Damage dealt after replacement and prevention.
    #[serde(rename = "DamageDealtEvent", rename_all = "camelCase")]
    DamageDealt {
        /// The recipient.
        target: HolderView,
        /// The amount dealt.
        amount: i64,
        /// Whether this was combat damage.
        combat: bool,
    },
    /// The actual counter change after replacement, signed.
    #[serde(rename = "CountersChangedEvent", rename_all = "camelCase")]
    CountersChanged {
        /// The recipient.
        target: HolderView,
        /// The signed change.
        delta: i64,
    },
    /// Life gained or lost.
    #[serde(rename = "LifeChangedEvent", rename_all = "camelCase")]
    LifeChanged {
        /// The acting or affected player.
        player_id: String,
        /// The signed change.
        delta: i64,
    },
    /// A permanent tapped or untapped.
    #[serde(rename = "TappedChangedEvent", rename_all = "camelCase")]
    TappedChanged {
        /// The object.
        object_id: Option<String>,
        /// The resulting tapped state.
        tapped: bool,
    },
    /// CR 708.9. Public identity preserved after the object disappears.
    #[serde(rename = "FaceDownRevealedEvent", rename_all = "camelCase")]
    FaceDownRevealed {
        /// Last public object.
        object_id: String,
        /// Disclosed definition.
        card_def_id: String,
    },
    /// A reveal action. The object is named only if still visible.
    #[serde(rename = "CardRevealedEvent", rename_all = "camelCase")]
    CardRevealed {
        /// The object.
        object_id: Option<String>,
    },

    /// `TriggerPutOnStackEvent`.
    #[serde(rename = "TriggerPutOnStackEvent", rename_all = "camelCase")]
    TriggerPutOnStack {
        /// `PLAYER_<n>`.
        controller_id: String,
        /// `OBJ_<n>` iff the source is visible.
        source_id: Option<String>,
        /// `OBJ_<n>` iff the stack object is visible.
        stack_object_id: Option<String>,
        /// The ability id iff the source is identified.
        ability_id: Option<String>,
        /// What the viewer may know of its announcement (CR 603.3c, 700.2b); `null` when withheld.
        #[serde(default)]
        announcement: Option<AnnouncementView>,
    },
    /// `TriggerRemovedEvent`.
    #[serde(rename = "TriggerRemovedEvent", rename_all = "camelCase")]
    TriggerRemoved {
        /// `PLAYER_<n>`.
        controller_id: String,
        /// `OBJ_<n>` iff the source is visible.
        source_id: Option<String>,
        /// The ability id iff the source is identified.
        ability_id: Option<String>,
        /// `INTERVENING_IF_FALSE` or `NO_LEGAL_TARGETS`.
        reason: String,
    },
    /// `CostPaidEvent`.
    #[serde(rename = "CostPaidEvent", rename_all = "camelCase")]
    CostPaid {
        /// `PLAYER_<n>`.
        player_id: String,
        /// `OBJ_<n>` iff the source is visible.
        source_id: Option<String>,
        /// The cost kinds.
        cost_kinds: Vec<String>,
        /// The visible objects used to pay, `OBJ_<n>`, in event order.
        object_ids: Vec<String>,
        /// How many objects used to pay are not visible.
        withheld_object_count: u64,
    },
    /// `DesignationChangedEvent`.
    #[serde(rename = "DesignationChangedEvent", rename_all = "camelCase")]
    DesignationChanged {
        /// The designation key, `null` when the holder is an object that is not visible.
        designation: Option<String>,
        /// The holder.
        holder: HolderView,
        /// The new value (`null` when removed or withheld).
        value: Option<DesignationValueView>,
    },
    /// `TransformEvent`.
    #[serde(rename = "TransformEvent", rename_all = "camelCase")]
    Transform {
        /// `OBJ_<n>` iff visible.
        object_id: Option<String>,
        /// The face now up, iff the object is identified.
        face_index: Option<u32>,
    },
    /// `MergeEvent`.
    #[serde(rename = "MergeEvent", rename_all = "camelCase")]
    Merge {
        /// `OBJ_<n>` iff visible.
        result_id: Option<String>,
        /// The visible merged objects, in event order.
        merged_ids: Vec<String>,
        /// How many merged objects are not visible.
        withheld_count: u64,
    },
    /// `MeldEvent`.
    #[serde(rename = "MeldEvent", rename_all = "camelCase")]
    Meld {
        /// `OBJ_<n>` iff visible.
        result_id: Option<String>,
        /// The visible parts, in event order.
        part_ids: Vec<String>,
        /// How many parts are not visible.
        withheld_count: u64,
    },
    /// `ControlChangedEvent`.
    #[serde(rename = "ControlChangedEvent", rename_all = "camelCase")]
    ControlChanged {
        /// `OBJ_<n>` iff visible.
        object_id: Option<String>,
        /// `PLAYER_<n>`.
        from_player_id: String,
        /// `PLAYER_<n>`.
        to_player_id: String,
    },
    /// `AttachmentChangedEvent`.
    #[serde(rename = "AttachmentChangedEvent", rename_all = "camelCase")]
    AttachmentChanged {
        /// `OBJ_<n>` iff visible.
        attachment_id: Option<String>,
        /// What it was attached to (`null` for nothing).
        from: Option<HolderView>,
        /// What it is attached to now (`null` for nothing).
        to: Option<HolderView>,
    },
    /// `PlayerLeftGameEvent`.
    #[serde(rename = "PlayerLeftGameEvent", rename_all = "camelCase")]
    PlayerLeftGame {
        /// `PLAYER_<n>`.
        player_id: String,
        /// `CONCEDED`, `TIMED_OUT` or `LOST_THE_GAME`.
        reason: String,
    },
    /// `ShortcutAppliedEvent`.
    #[serde(rename = "ShortcutAppliedEvent", rename_all = "camelCase")]
    ShortcutApplied {
        /// `PLAYER_<n>`.
        player_id: String,
        /// The number of iterations.
        iterations: u64,
    },
    /// `EngineFaultEvent`.
    #[serde(rename = "EngineFaultEvent", rename_all = "camelCase")]
    EngineFault {
        /// The fault kind.
        kind: String,
        /// Always `null`: details may contain hidden information (R12).
        details: Option<String>,
    },
    /// `CardsDrawnEvent`.
    #[serde(rename = "CardsDrawnEvent", rename_all = "camelCase")]
    CardsDrawn {
        /// `PLAYER_<n>` of the drawing player.
        player_id: String,
        /// How many cards were drawn.
        count: u64,
        /// The drawing player only: the drawn objects visible to them; `[]` for everyone else.
        object_ids: Vec<String>,
    },
    /// `LookedAtCardsEvent`.
    #[serde(rename = "LookedAtCardsEvent", rename_all = "camelCase")]
    LookedAtCards {
        /// `PLAYER_<n>` of the looking player.
        player_id: String,
        /// How many cards were looked at.
        count: u64,
        /// `LIBRARY`, `HAND`, `BATTLEFIELD`, `GRAVEYARD`, `STACK`, `EXILE` or `COMMAND`.
        zone: String,
        /// The looking player only: the objects visible to them; `[]` for everyone else.
        object_ids: Vec<String>,
    },
    /// `DieRolledEvent`.
    #[serde(rename = "DieRolledEvent", rename_all = "camelCase")]
    DieRolled {
        /// `PLAYER_<n>` of the rolling player.
        player_id: String,
        /// The number of sides.
        sides: i64,
        /// The face that came up.
        natural: i64,
        /// The result after modifiers.
        result: i64,
    },
    /// `CoinFlippedEvent`.
    #[serde(rename = "CoinFlippedEvent", rename_all = "camelCase")]
    CoinFlipped {
        /// `PLAYER_<n>` of the flipping player.
        player_id: String,
        /// Whether it came up heads.
        heads: bool,
        /// Whether the player won the flip; `null` for a flip that nobody wins or loses.
        won: Option<bool>,
    },
    /// `VoteCastEvent`. Both members are `null` when the vote is secret from the viewer.
    #[serde(rename = "VoteCastEvent", rename_all = "camelCase")]
    VoteCast {
        /// `PLAYER_<n>` of the voter.
        player_id: String,
        /// `PLAYER_<n>`, or `OBJ_<n>` iff visible, for a vote for a player or an object.
        target_id: Option<String>,
        /// The word voted for: `yes`, `no` or a printed option.
        label: Option<String>,
    },
    /// `RulesTraceEvent` (debug builds only).
    #[cfg(any(debug_assertions, feature = "rules-trace"))]
    #[serde(rename = "RulesTraceEvent", rename_all = "camelCase")]
    RulesTrace {
        /// The layer order applied.
        layer_order: Vec<TraceLayerStepView>,
        /// The dependency loops resolved, each as its effects' ids (`null` when withheld).
        dependency_loops_resolved: Vec<Vec<Option<String>>>,
        /// The replacement tier choices made.
        replacement_tier_choices: Vec<TraceReplacementChoiceView>,
    },
}

// -------------------------------------------------------------------------------------------
// Redaction
// -------------------------------------------------------------------------------------------

/// What one viewer can see: visible object ids, each with whether it is identified.
pub(super) struct Sight {
    /// The viewer, `None` for a spectator.
    viewer: Option<PlayerId>,
    /// The players whose information the viewer sees (CR 724.4); none for a spectator.
    subjects: BTreeSet<PlayerId>,
    /// Visible object id to identified.
    objects: BTreeMap<ObjectId, bool>,
}

impl Sight {
    /// The sight of `viewer` with the projection `zv` of `src`.
    pub(super) fn of(src: &ViewSource<'_>, viewer: Option<PlayerId>, zv: &ZonesView) -> Sight {
        let mut sight = Sight::new(viewer, zv);
        if let (Some(p), Some(control)) = (viewer, src.control) {
            sight.subjects = control.viewing_players(p);
        }
        // A cardless stack entry has a public ID but never identifies its source.
        for entry in src.stack {
            sight.objects.entry(entry.id).or_insert(false);
        }
        sight
    }

    /// The objects listed as objects by the projection `zv` (REQ-CORE-004): the viewer's own
    /// hand, every graveyard, the battlefield, the stack, exile and the command zone. Libraries
    /// and other players' hands list no object (CR 400.2: they are hidden zones).
    fn new(viewer: Option<PlayerId>, zv: &ZonesView) -> Sight {
        let mut objects = BTreeMap::new();
        let mut add = |list: &[ObjectView]| {
            for o in list {
                objects.insert(o.id, o.card.is_some());
            }
        };
        for pz in zv.players.values() {
            if let HandView::Own(list) = &pz.hand {
                add(list);
            }
            add(&pz.graveyard);
        }
        add(&zv.battlefield);
        add(&zv.stack);
        add(&zv.exile);
        add(&zv.command);
        Sight {
            viewer,
            subjects: viewer.into_iter().collect(),
            objects,
        }
    }

    /// Whether the viewer may know what was announced.
    pub(super) fn told(&self, announcement: &Announcement) -> bool {
        announcement.known_by(&self.subjects)
    }

    /// What the viewer may know of an announcement.
    fn announcement(&self, announcement: Option<&Announcement>) -> Option<AnnouncementView> {
        announcement
            .filter(|a| self.told(a))
            .map(|a| a.shown(|o| self.visible(o)))
    }

    pub(super) fn visible(&self, id: ObjectId) -> bool {
        self.objects.contains_key(&id)
    }

    /// Visible and its card may be known (CR 708.5: a face-down object only to those
    /// entitled).
    fn identified(&self, id: ObjectId) -> bool {
        self.objects.get(&id).copied().unwrap_or(false)
    }

    /// `OBJ_<n>` iff visible.
    fn id(&self, id: ObjectId) -> Option<String> {
        self.visible(id).then(|| object_wire(id))
    }

    /// The visible ids of `ids` in order, and how many were withheld.
    fn split(&self, ids: &[ObjectId]) -> (Vec<String>, u64) {
        let shown: Vec<String> = ids.iter().filter_map(|&o| self.id(o)).collect();
        let withheld = ids.len().saturating_sub(shown.len());
        (shown, count(withheld))
    }

    fn holder(&self, h: Holder) -> HolderView {
        match h {
            Holder::Object(o) => HolderView {
                kind: HolderKind::Object,
                id: self.id(o),
            },
            Holder::Player(p) => HolderView {
                kind: HolderKind::Player,
                id: Some(player_wire(p)),
            },
        }
    }

    /// Whether the viewer is `player` (a spectator never is).
    fn is(&self, player: PlayerId) -> bool {
        self.viewer == Some(player)
    }

    #[cfg(any(debug_assertions, feature = "rules-trace"))]
    fn effect(&self, e: TraceEffect) -> Option<String> {
        e.source
            .filter(|&o| self.identified(o))
            .map(|_| effect_wire(e.effect))
    }

    /// The redacted form of one event (the per-event policy, docs/DEVELOPMENT.md "Domain event
    /// stream").
    fn redact(&self, event: &OmniscientEvent) -> EngineDomainEvent {
        match event {
            OmniscientEvent::ChoiceMade { player } => EngineDomainEvent::ChoiceMade {
                player_id: player_wire(*player),
            },
            OmniscientEvent::ZoneChanged { object, from, to } => EngineDomainEvent::ZoneChanged {
                object_id: self.id(*object),
                from: zone_wire(*from).to_owned(),
                to: zone_wire(*to).to_owned(),
            },
            OmniscientEvent::TokenCreated { object } => EngineDomainEvent::TokenCreated {
                object_id: self.id(*object),
            },
            OmniscientEvent::SpellCast {
                player,
                object,
                announcement,
            } => EngineDomainEvent::SpellCast {
                player_id: player_wire(*player),
                object_id: self.id(*object),
                announcement: self.announcement(announcement.as_ref()),
            },
            OmniscientEvent::AbilityActivated {
                player,
                source,
                stack_object,
                announcement,
            } => EngineDomainEvent::AbilityActivated {
                player_id: player_wire(*player),
                source_id: self.id(*source),
                stack_object_id: stack_object.and_then(|o| self.id(o)),
                announcement: self.announcement(announcement.as_ref()),
            },
            OmniscientEvent::StackResolved { controller, object } => {
                // The stack is public, and the entry has left it by now.
                EngineDomainEvent::StackResolved {
                    controller_id: player_wire(*controller),
                    object_id: Some(object_wire(*object)),
                }
            }
            OmniscientEvent::AttackDeclared { attacker, target } => {
                EngineDomainEvent::AttackDeclared {
                    attacker_id: self.id(*attacker),
                    target: self.holder(*target),
                }
            }
            OmniscientEvent::BlockDeclared { blocker, attacker } => {
                EngineDomainEvent::BlockDeclared {
                    blocker_id: self.id(*blocker),
                    attacker_id: self.id(*attacker),
                }
            }
            OmniscientEvent::DamageDealt {
                target,
                amount,
                combat,
            } => EngineDomainEvent::DamageDealt {
                target: self.holder(*target),
                amount: *amount,
                combat: *combat,
            },
            OmniscientEvent::CountersChanged { target, delta } => {
                EngineDomainEvent::CountersChanged {
                    target: self.holder(*target),
                    delta: *delta,
                }
            }
            OmniscientEvent::LifeChanged { player, delta } => EngineDomainEvent::LifeChanged {
                player_id: player_wire(*player),
                delta: *delta,
            },
            OmniscientEvent::TappedChanged { object, tapped } => EngineDomainEvent::TappedChanged {
                object_id: self.id(*object),
                tapped: *tapped,
            },
            OmniscientEvent::FaceDownRevealed {
                object,
                card_def_id,
            } => EngineDomainEvent::FaceDownRevealed {
                object_id: object_wire(*object),
                card_def_id: card_def_id.clone(),
            },
            OmniscientEvent::CardRevealed { object } => EngineDomainEvent::CardRevealed {
                object_id: self.id(*object),
            },

            OmniscientEvent::TriggerPutOnStack {
                controller,
                source,
                stack_object,
                ability_id,
                announcement,
            } => EngineDomainEvent::TriggerPutOnStack {
                controller_id: player_wire(*controller),
                source_id: self.id(*source),
                stack_object_id: self.id(*stack_object),
                ability_id: self.identified(*source).then(|| ability_id.clone()),
                announcement: self.announcement(announcement.as_ref()),
            },
            OmniscientEvent::TriggerRemoved {
                controller,
                source,
                ability_id,
                reason,
            } => EngineDomainEvent::TriggerRemoved {
                controller_id: player_wire(*controller),
                source_id: self.id(*source),
                ability_id: self.identified(*source).then(|| ability_id.clone()),
                reason: match reason {
                    TriggerRemovedReason::InterveningIfFalse => "INTERVENING_IF_FALSE",
                    TriggerRemovedReason::NoLegalTargets => "NO_LEGAL_TARGETS",
                }
                .to_owned(),
            },
            OmniscientEvent::CostPaid {
                player,
                source,
                cost_kinds,
                objects,
            } => {
                let (object_ids, withheld_object_count) = self.split(objects);
                EngineDomainEvent::CostPaid {
                    player_id: player_wire(*player),
                    source_id: self.id(*source),
                    cost_kinds: cost_kinds.clone(),
                    object_ids,
                    withheld_object_count,
                }
            }
            OmniscientEvent::DesignationChanged {
                designation,
                holder,
                value,
            } => {
                // Designations of players and of visible objects are public in the views.
                let shown = match *holder {
                    Holder::Player(_) => true,
                    Holder::Object(o) => self.visible(o),
                };
                EngineDomainEvent::DesignationChanged {
                    designation: shown.then(|| designation.clone()),
                    holder: self.holder(*holder),
                    value: if shown { value.clone() } else { None },
                }
            }
            OmniscientEvent::Transform { object, face_index } => EngineDomainEvent::Transform {
                object_id: self.id(*object),
                // CR 708.5: an unidentified face-down object must not reveal its face.
                face_index: self.identified(*object).then_some(*face_index),
            },
            OmniscientEvent::Merge { result, merged } => {
                let (merged_ids, withheld_count) = self.split(merged);
                EngineDomainEvent::Merge {
                    result_id: self.id(*result),
                    merged_ids,
                    withheld_count,
                }
            }
            OmniscientEvent::Meld { result, parts } => {
                let (part_ids, withheld_count) = self.split(parts);
                EngineDomainEvent::Meld {
                    result_id: self.id(*result),
                    part_ids,
                    withheld_count,
                }
            }
            OmniscientEvent::ControlChanged { object, from, to } => {
                EngineDomainEvent::ControlChanged {
                    object_id: self.id(*object),
                    from_player_id: player_wire(*from),
                    to_player_id: player_wire(*to),
                }
            }
            OmniscientEvent::AttachmentChanged {
                attachment,
                from,
                to,
            } => EngineDomainEvent::AttachmentChanged {
                attachment_id: self.id(*attachment),
                from: from.map(|h| self.holder(h)),
                to: to.map(|h| self.holder(h)),
            },
            OmniscientEvent::PlayerLeftGame { player, reason } => {
                EngineDomainEvent::PlayerLeftGame {
                    player_id: player_wire(*player),
                    reason: match reason {
                        PlayerLeftReason::Conceded => "CONCEDED",
                        PlayerLeftReason::TimedOut => "TIMED_OUT",
                        PlayerLeftReason::LostTheGame => "LOST_THE_GAME",
                    }
                    .to_owned(),
                }
            }
            OmniscientEvent::ShortcutApplied { player, iterations } => {
                EngineDomainEvent::ShortcutApplied {
                    player_id: player_wire(*player),
                    iterations: *iterations,
                }
            }
            OmniscientEvent::EngineFault { kind, details: _ } => EngineDomainEvent::EngineFault {
                kind: kind.clone(),
                // R12: details may name hidden objects; never shown.
                details: None,
            },
            OmniscientEvent::CardsDrawn { player, objects } => EngineDomainEvent::CardsDrawn {
                player_id: player_wire(*player),
                count: count(objects.len()),
                object_ids: self.own_ids(*player, objects),
            },
            OmniscientEvent::LookedAtCards {
                player,
                objects,
                zone,
            } => EngineDomainEvent::LookedAtCards {
                player_id: player_wire(*player),
                count: count(objects.len()),
                zone: zone_wire(*zone).to_owned(),
                object_ids: self.own_ids(*player, objects),
            },
            OmniscientEvent::DieRolled {
                player,
                sides,
                natural,
                result,
            } => EngineDomainEvent::DieRolled {
                player_id: player_wire(*player),
                sides: *sides,
                natural: *natural,
                result: *result,
            },
            OmniscientEvent::CoinFlipped { player, heads, won } => EngineDomainEvent::CoinFlipped {
                player_id: player_wire(*player),
                heads: *heads,
                won: *won,
            },
            OmniscientEvent::VoteCast {
                player,
                target,
                label,
                known_to,
            } => {
                let told = known_to
                    .as_ref()
                    .is_none_or(|known| !known.is_disjoint(&self.subjects));
                EngineDomainEvent::VoteCast {
                    player_id: player_wire(*player),
                    target_id: target.filter(|_| told).and_then(|h| self.holder(h).id),
                    label: label.clone().filter(|_| told),
                }
            }
            #[cfg(any(debug_assertions, feature = "rules-trace"))]
            OmniscientEvent::RulesTrace(trace) => EngineDomainEvent::RulesTrace {
                layer_order: trace
                    .layer_order
                    .iter()
                    .map(|s| TraceLayerStepView {
                        layer: s.layer.clone(),
                        effect_id: self.effect(s.effect),
                    })
                    .collect(),
                dependency_loops_resolved: trace
                    .dependency_loops_resolved
                    .iter()
                    .map(|l| l.iter().map(|&e| self.effect(e)).collect())
                    .collect(),
                replacement_tier_choices: trace
                    .replacement_tier_choices
                    .iter()
                    .map(|c| TraceReplacementChoiceView {
                        tier: c.tier.clone(),
                        effect_id: self.effect(c.effect),
                    })
                    .collect(),
            },
        }
    }

    /// For the acting `player` only: the visible ids of `objects`; nobody else gets an id
    /// (SRS 15.1: "P1 looked at a card").
    fn own_ids(&self, player: PlayerId, objects: &[ObjectId]) -> Vec<String> {
        if self.is(player) {
            objects.iter().filter_map(|&o| self.id(o)).collect()
        } else {
            Vec::new()
        }
    }
}

fn zone_wire(z: EventZone) -> &'static str {
    match z {
        EventZone::Library => "LIBRARY",
        EventZone::Hand => "HAND",
        EventZone::Battlefield => "BATTLEFIELD",
        EventZone::Graveyard => "GRAVEYARD",
        EventZone::Stack => "STACK",
        EventZone::Exile => "EXILE",
        EventZone::Command => "COMMAND",
    }
}

/// A length as a wire count.
fn count(n: usize) -> u64 {
    u64::try_from(n).unwrap_or(u64::MAX)
}

/// The ordered, redacted domain events `viewer` may see of the omniscient batch `events`
/// (REQ-NET-004, REQ-NET-001, REQ-CORE-004): exactly one output event per input event, in the
/// input order. Visibility and identity come from the viewer's projection of the CURRENT state
/// of `src` (`Knowledge::project` for a player, public information only for a spectator), so
/// redact right after the call that produced the events. Ids unknown to the zones count as not
/// visible. Pure and deterministic; never panics.
///
/// # Errors
/// [`ViewError::UnknownPlayer`] if a player viewer is not a player of the match.
pub fn redact_events(
    src: &ViewSource<'_>,
    events: &[OmniscientEvent],
    viewer: Viewer,
) -> Result<Vec<EngineDomainEvent>, ViewError> {
    let sight = match viewer {
        Viewer::Player(p) => Sight::of(src, Some(p), &super::build::player_projection(src, p)?),
        Viewer::Spectator => Sight::of(src, None, &spectator_projection(src)?),
    };
    Ok(events.iter().map(|e| sight.redact(e)).collect())
}

// -------------------------------------------------------------------------------------------
// Codecs
// -------------------------------------------------------------------------------------------

/// Refuses input larger than [`MAX_VIEW_BYTES`].
fn check_len(len: usize) -> Result<(), ViewError> {
    if len > MAX_VIEW_BYTES {
        Err(ViewError::TooLarge {
            len,
            max: MAX_VIEW_BYTES,
        })
    } else {
        Ok(())
    }
}

/// The JSON encoding of an event array (byte-stable: the same value always gives the same
/// text).
///
/// # Errors
/// [`ViewError::Encode`] (not expected).
pub fn events_to_json(events: &[EngineDomainEvent]) -> Result<String, ViewError> {
    serde_json::to_string(events).map_err(|e| ViewError::Encode(e.to_string()))
}

/// The MessagePack encoding of an event array (`rmp_serde::to_vec_named`; byte-stable;
/// transport only, never hashed).
///
/// # Errors
/// [`ViewError::Encode`] (not expected).
pub fn events_to_msgpack(events: &[EngineDomainEvent]) -> Result<Vec<u8>, ViewError> {
    rmp_serde::to_vec_named(events).map_err(|e| ViewError::Encode(e.to_string()))
}

/// Decodes an untrusted JSON event array (R12): strict (unknown members and unknown `type`
/// values refused), bounded in size, one value spanning all of `text`, never panics.
///
/// # Errors
/// [`ViewError::TooLarge`], [`ViewError::Decode`].
pub fn events_from_json(text: &str) -> Result<Vec<EngineDomainEvent>, ViewError> {
    check_len(text.len())?;
    serde_json::from_str(text).map_err(|e| ViewError::Decode(e.to_string()))
}

/// Decodes an untrusted MessagePack event array (R12): strict, bounded in size and in nesting
/// depth ([`MAX_VIEW_DEPTH`]), no trailing bytes, never panics.
///
/// # Errors
/// [`ViewError::TooLarge`], [`ViewError::Decode`].
pub fn events_from_msgpack(bytes: &[u8]) -> Result<Vec<EngineDomainEvent>, ViewError> {
    check_len(bytes.len())?;
    let mut de = rmp_serde::Deserializer::new(Cursor::new(bytes));
    de.set_max_depth(MAX_VIEW_DEPTH);
    let value = Vec::<EngineDomainEvent>::deserialize(&mut de)
        .map_err(|e| ViewError::Decode(e.to_string()))?;
    if usize::try_from(de.position()).ok() != Some(bytes.len()) {
        return Err(ViewError::Decode(
            "trailing bytes after the value".to_owned(),
        ));
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    //! Unit tests of the domain event stream (REQ-NET-004, REQ-NET-001, REQ-CORE-004).
    //! Synthetic ids and names only (R5).

    use std::collections::{BTreeMap, BTreeSet};

    #[cfg(any(debug_assertions, feature = "rules-trace"))]
    use fineprint_base::ids::EffectId;
    use fineprint_base::ids::{CardId, IdGenerator, ObjectId, PlayerId};
    use fineprint_base::prng::SplitMix64;
    use fineprint_dsl::card::CardDefinitionDSL;
    use serde_json::Value;

    use super::*;
    use crate::knowledge::Knowledge;
    use crate::memory::MemoryTable;
    use crate::permanent::Permanents;
    use crate::state::GameState;
    use crate::zones::{MoveRequest, Position, ZoneKind, Zones, ZonesConfig};

    const P1: PlayerId = PlayerId::new(1);
    const P2: PlayerId = PlayerId::new(2);
    const VIEWERS: [Viewer; 3] = [Viewer::Player(P1), Viewer::Player(P2), Viewer::Spectator];
    const UNKNOWN: ObjectId = ObjectId::new(9_999);

    /// A hand-built world (no card definitions are needed to redact events).
    struct World {
        game: GameState,
        zones: Zones,
        ids: IdGenerator<ObjectId>,
        permanents: Permanents,
        memories: MemoryTable,
        knowledge: Knowledge,
        defs: BTreeMap<CardId, CardDefinitionDSL>,
    }

    impl World {
        fn new(players: usize) -> World {
            let game = GameState::new(11, players, 20).expect("game");
            let seats: Vec<PlayerId> = (1..=players)
                .map(|p| PlayerId::new(u64::try_from(p).expect("small")))
                .collect();
            World {
                game,
                zones: Zones::new(&seats, ZonesConfig::default()),
                ids: IdGenerator::new(),
                permanents: Permanents::new(),
                memories: MemoryTable::new(),
                knowledge: Knowledge::new(),
                defs: BTreeMap::new(),
            }
        }

        fn add(&mut self, owner: PlayerId, kind: ZoneKind, face_down: bool) -> ObjectId {
            let card = self.game.issue_card_id().expect("card id");
            let req = MoveRequest {
                position: Position::Bottom,
                face_down,
                ..MoveRequest::new(kind)
            };
            self.zones
                .create_object(&mut self.ids, card, owner, req)
                .expect("object")
        }

        fn src(&self) -> ViewSource<'_> {
            ViewSource::new(
                &self.game,
                &self.zones,
                &self.permanents,
                &self.memories,
                &self.knowledge,
                &self.defs,
            )
        }

        fn red(&self, events: &[OmniscientEvent], viewer: Viewer) -> Vec<EngineDomainEvent> {
            redact_events(&self.src(), events, viewer).expect("redact")
        }

        fn one(&self, event: OmniscientEvent, viewer: Viewer) -> EngineDomainEvent {
            let mut out = self.red(&[event], viewer);
            assert_eq!(out.len(), 1);
            out.remove(0)
        }
    }

    /// The standard fixture: hidden and public objects of both players.
    struct Fx {
        w: World,
        p1_hand: [ObjectId; 2],
        p2_hand: [ObjectId; 2],
        p1_lib: [ObjectId; 2],
        p2_lib: [ObjectId; 2],
        /// A face-up P1 permanent.
        p1_field: ObjectId,
        /// A face-down P2 permanent (identified by P2 only, CR 708.5).
        p2_face_down: ObjectId,
        /// A face-up P2 object on the stack.
        p2_stack: ObjectId,
        /// A card in P1's graveyard.
        p1_grave: ObjectId,
        /// A face-down card exiled by P2 (identified by nobody).
        exiled_fd: ObjectId,
    }

    fn fx() -> Fx {
        let mut w = World::new(2);
        let p1_hand = [0, 1].map(|_| w.add(P1, ZoneKind::Hand, false));
        let p2_hand = [0, 1].map(|_| w.add(P2, ZoneKind::Hand, false));
        let p1_lib = [0, 1].map(|_| w.add(P1, ZoneKind::Library, false));
        let p2_lib = [0, 1].map(|_| w.add(P2, ZoneKind::Library, false));
        let p1_field = w.add(P1, ZoneKind::Battlefield, false);
        let p2_face_down = w.add(P2, ZoneKind::Battlefield, true);
        let p2_stack = w.add(P2, ZoneKind::Stack, false);
        let p1_grave = w.add(P1, ZoneKind::Graveyard, false);
        let exiled_fd = w.add(P2, ZoneKind::Exile, true);
        Fx {
            w,
            p1_hand,
            p2_hand,
            p1_lib,
            p2_lib,
            p1_field,
            p2_face_down,
            p2_stack,
            p1_grave,
            exiled_fd,
        }
    }

    fn o(id: ObjectId) -> Option<String> {
        Some(object_wire(id))
    }

    fn ow(id: ObjectId) -> String {
        object_wire(id)
    }

    /// One event of every kind (the trace too in debug builds), touching hidden and public
    /// objects.
    fn batch(f: &Fx) -> Vec<OmniscientEvent> {
        #[allow(unused_mut)]
        let mut v = vec![
            OmniscientEvent::TriggerPutOnStack {
                controller: P2,
                source: f.p2_face_down,
                stack_object: f.p2_stack,
                announcement: None,
                ability_id: "ab.hidden_trigger".to_owned(),
            },
            OmniscientEvent::TriggerRemoved {
                controller: P2,
                source: f.p2_hand[0],
                ability_id: "ab.removed".to_owned(),
                reason: TriggerRemovedReason::NoLegalTargets,
            },
            OmniscientEvent::CostPaid {
                player: P2,
                source: f.p2_stack,
                cost_kinds: vec!["SACRIFICE".to_owned()],
                objects: vec![f.p2_hand[1], f.p1_grave],
            },
            OmniscientEvent::DesignationChanged {
                designation: "monarch".to_owned(),
                holder: Holder::Player(P1),
                value: Some(DesignationValueView::Flag(true)),
            },
            OmniscientEvent::Transform {
                object: f.p2_face_down,
                face_index: 1,
            },
            OmniscientEvent::Merge {
                result: f.p1_field,
                merged: vec![f.p1_hand[0]],
            },
            OmniscientEvent::Meld {
                result: f.p1_field,
                parts: vec![f.p1_lib[0], f.p1_field],
            },
            OmniscientEvent::ControlChanged {
                object: f.p2_face_down,
                from: P2,
                to: P1,
            },
            OmniscientEvent::AttachmentChanged {
                attachment: f.p1_field,
                from: None,
                to: Some(Holder::Object(f.p2_face_down)),
            },
            OmniscientEvent::PlayerLeftGame {
                player: P2,
                reason: PlayerLeftReason::Conceded,
            },
            OmniscientEvent::ShortcutApplied {
                player: P1,
                iterations: 3,
            },
            OmniscientEvent::EngineFault {
                kind: "INVARIANT".to_owned(),
                details: format!("object {}", ow(f.p2_hand[0])),
            },
            OmniscientEvent::CardsDrawn {
                player: P1,
                objects: f.p1_hand.to_vec(),
            },
            OmniscientEvent::LookedAtCards {
                player: P2,
                objects: vec![f.p2_lib[0]],
                zone: EventZone::Library,
            },
        ];
        #[cfg(any(debug_assertions, feature = "rules-trace"))]
        v.push(OmniscientEvent::RulesTrace(RulesTraceInput {
            layer_order: vec![TraceLayerStep {
                layer: "L7C".to_owned(),
                effect: TraceEffect {
                    effect: EffectId::new(4),
                    source: Some(f.p2_face_down),
                },
            }],
            dependency_loops_resolved: vec![vec![TraceEffect {
                effect: EffectId::new(5),
                source: Some(f.p1_field),
            }]],
            replacement_tier_choices: vec![TraceReplacementChoice {
                tier: "SELF_REPLACEMENT".to_owned(),
                effect: TraceEffect {
                    effect: EffectId::new(6),
                    source: None,
                },
            }],
        }));
        v
    }

    /// The wire `type` of an event.
    fn type_of(e: &EngineDomainEvent) -> String {
        let v: Value = serde_json::to_value(e).expect("value");
        v["type"].as_str().expect("type").to_owned()
    }

    // ---------------------------------------------------------------------------------------
    // Per-event policy (rows a-l), for P1, P2 and the spectator
    // ---------------------------------------------------------------------------------------

    /// REQ-NET-004, REQ-CORE-004 (row a, CR 708.5): a trigger's source and stack object are
    /// shown iff visible, its ability id iff the source is identified; the controller always.
    #[test]
    fn req_net_004_a_trigger_put_on_stack() {
        let f = fx();
        let ev = OmniscientEvent::TriggerPutOnStack {
            controller: P2,
            source: f.p2_face_down,
            stack_object: f.p2_stack,
            announcement: None,
            ability_id: "ab.t".to_owned(),
        };
        for viewer in VIEWERS {
            let ability = (viewer == Viewer::Player(P2)).then(|| "ab.t".to_owned());
            assert_eq!(
                f.w.one(ev.clone(), viewer),
                EngineDomainEvent::TriggerPutOnStack {
                    controller_id: "PLAYER_2".to_owned(),
                    source_id: o(f.p2_face_down),
                    stack_object_id: o(f.p2_stack),
                    announcement: None,
                    ability_id: ability,
                },
                "{viewer:?}"
            );
        }
        // A source in a hand: visible and identified to its owner only.
        let ev = OmniscientEvent::TriggerPutOnStack {
            controller: P1,
            source: f.p1_hand[0],
            stack_object: f.p1_lib[0],
            announcement: None,
            ability_id: "ab.h".to_owned(),
        };
        for viewer in VIEWERS {
            let mine = viewer == Viewer::Player(P1);
            assert_eq!(
                f.w.one(ev.clone(), viewer),
                EngineDomainEvent::TriggerPutOnStack {
                    controller_id: "PLAYER_1".to_owned(),
                    source_id: mine.then(|| ow(f.p1_hand[0])),
                    stack_object_id: None,
                    announcement: None,
                    ability_id: mine.then(|| "ab.h".to_owned()),
                },
                "{viewer:?}"
            );
        }
    }

    /// REQ-NET-004, REQ-CORE-004 (row a): a removed trigger shows the reason always, and its
    /// source and ability id under the same rules as a trigger put on the stack.
    #[test]
    fn req_net_004_a_trigger_removed() {
        let f = fx();
        for (source, reason, wire) in [
            (
                f.p1_field,
                TriggerRemovedReason::InterveningIfFalse,
                "INTERVENING_IF_FALSE",
            ),
            (
                f.p2_hand[0],
                TriggerRemovedReason::NoLegalTargets,
                "NO_LEGAL_TARGETS",
            ),
        ] {
            let ev = OmniscientEvent::TriggerRemoved {
                controller: P2,
                source,
                ability_id: "ab.r".to_owned(),
                reason,
            };
            for viewer in VIEWERS {
                let seen = source == f.p1_field || viewer == Viewer::Player(P2);
                assert_eq!(
                    f.w.one(ev.clone(), viewer),
                    EngineDomainEvent::TriggerRemoved {
                        controller_id: "PLAYER_2".to_owned(),
                        source_id: seen.then(|| ow(source)),
                        ability_id: seen.then(|| "ab.r".to_owned()),
                        reason: wire.to_owned(),
                    },
                    "{viewer:?}"
                );
            }
        }
    }

    /// REQ-NET-004, REQ-CORE-004 (row b): a cost lists the visible objects paid with, in order,
    /// and counts the others.
    #[test]
    fn req_net_004_b_cost_paid() {
        let f = fx();
        let ev = OmniscientEvent::CostPaid {
            player: P2,
            source: f.p2_hand[0],
            cost_kinds: vec!["DISCARD".to_owned(), "TAP".to_owned()],
            objects: vec![f.p2_hand[1], f.p1_grave, f.p2_lib[0], f.p2_face_down],
        };
        for viewer in VIEWERS {
            let owner = viewer == Viewer::Player(P2);
            let object_ids = if owner {
                vec![ow(f.p2_hand[1]), ow(f.p1_grave), ow(f.p2_face_down)]
            } else {
                vec![ow(f.p1_grave), ow(f.p2_face_down)]
            };
            assert_eq!(
                f.w.one(ev.clone(), viewer),
                EngineDomainEvent::CostPaid {
                    player_id: "PLAYER_2".to_owned(),
                    source_id: owner.then(|| ow(f.p2_hand[0])),
                    cost_kinds: vec!["DISCARD".to_owned(), "TAP".to_owned()],
                    object_ids,
                    withheld_object_count: if owner { 1 } else { 2 },
                },
                "{viewer:?}"
            );
        }
    }

    /// REQ-NET-004, REQ-CORE-004 (row c): designations of players and visible objects are
    /// shown; on a hidden object everything but the holder kind is withheld.
    #[test]
    fn req_net_004_c_designation_changed() {
        let f = fx();
        let val = Some(DesignationValueView::Int(2));
        for viewer in VIEWERS {
            assert_eq!(
                f.w.one(
                    OmniscientEvent::DesignationChanged {
                        designation: "speed".to_owned(),
                        holder: Holder::Player(P2),
                        value: val.clone(),
                    },
                    viewer
                ),
                EngineDomainEvent::DesignationChanged {
                    designation: Some("speed".to_owned()),
                    holder: HolderView {
                        kind: HolderKind::Player,
                        id: Some("PLAYER_2".to_owned()),
                    },
                    value: val.clone(),
                }
            );
            assert_eq!(
                f.w.one(
                    OmniscientEvent::DesignationChanged {
                        designation: "ring_bearer".to_owned(),
                        holder: Holder::Object(f.p2_face_down),
                        value: None,
                    },
                    viewer
                ),
                EngineDomainEvent::DesignationChanged {
                    designation: Some("ring_bearer".to_owned()),
                    holder: HolderView {
                        kind: HolderKind::Object,
                        id: o(f.p2_face_down),
                    },
                    value: None,
                }
            );
            let owner = viewer == Viewer::Player(P1);
            assert_eq!(
                f.w.one(
                    OmniscientEvent::DesignationChanged {
                        designation: "secret_mark".to_owned(),
                        holder: Holder::Object(f.p1_hand[1]),
                        value: Some(DesignationValueView::Text("x".to_owned())),
                    },
                    viewer
                ),
                EngineDomainEvent::DesignationChanged {
                    designation: owner.then(|| "secret_mark".to_owned()),
                    holder: HolderView {
                        kind: HolderKind::Object,
                        id: owner.then(|| ow(f.p1_hand[1])),
                    },
                    value: owner.then(|| DesignationValueView::Text("x".to_owned())),
                },
                "{viewer:?}"
            );
        }
    }

    /// REQ-NET-004, REQ-CORE-004 (row d, CR 708.5): a transform shows the object iff visible
    /// and the face iff identified.
    #[test]
    fn req_net_004_d_transform() {
        let f = fx();
        for viewer in VIEWERS {
            let controller = viewer == Viewer::Player(P2);
            assert_eq!(
                f.w.one(
                    OmniscientEvent::Transform {
                        object: f.p2_face_down,
                        face_index: 1,
                    },
                    viewer
                ),
                EngineDomainEvent::Transform {
                    object_id: o(f.p2_face_down),
                    face_index: controller.then_some(1),
                },
                "{viewer:?}"
            );
            assert_eq!(
                f.w.one(
                    OmniscientEvent::Transform {
                        object: f.p1_field,
                        face_index: 0,
                    },
                    viewer
                ),
                EngineDomainEvent::Transform {
                    object_id: o(f.p1_field),
                    face_index: Some(0),
                }
            );
            assert_eq!(
                f.w.one(
                    OmniscientEvent::Transform {
                        object: f.p1_lib[1],
                        face_index: 1,
                    },
                    viewer
                ),
                EngineDomainEvent::Transform {
                    object_id: None,
                    face_index: None,
                }
            );
        }
    }

    /// REQ-NET-004, REQ-CORE-004 (row e): merge and meld list the visible ids in order and
    /// count the others.
    #[test]
    fn req_net_004_e_merge_and_meld() {
        let f = fx();
        let list = vec![f.p1_hand[0], f.p2_face_down, f.p2_lib[1]];
        for viewer in VIEWERS {
            let mine = viewer == Viewer::Player(P1);
            let (ids, withheld) = if mine {
                (vec![ow(f.p1_hand[0]), ow(f.p2_face_down)], 1)
            } else {
                (vec![ow(f.p2_face_down)], 2)
            };
            assert_eq!(
                f.w.one(
                    OmniscientEvent::Merge {
                        result: f.p1_field,
                        merged: list.clone(),
                    },
                    viewer
                ),
                EngineDomainEvent::Merge {
                    result_id: o(f.p1_field),
                    merged_ids: ids.clone(),
                    withheld_count: withheld,
                },
                "{viewer:?}"
            );
            assert_eq!(
                f.w.one(
                    OmniscientEvent::Meld {
                        result: f.p2_hand[0],
                        parts: list.clone(),
                    },
                    viewer
                ),
                EngineDomainEvent::Meld {
                    result_id: (viewer == Viewer::Player(P2)).then(|| ow(f.p2_hand[0])),
                    part_ids: ids,
                    withheld_count: withheld,
                },
                "{viewer:?}"
            );
        }
    }

    /// REQ-NET-004, REQ-CORE-004 (row f): a control change shows the object iff visible and
    /// both players always.
    #[test]
    fn req_net_004_f_control_changed() {
        let f = fx();
        for viewer in VIEWERS {
            for (object, shown) in [
                (f.p2_face_down, true),
                (f.p1_hand[0], viewer == Viewer::Player(P1)),
            ] {
                assert_eq!(
                    f.w.one(
                        OmniscientEvent::ControlChanged {
                            object,
                            from: P1,
                            to: P2,
                        },
                        viewer
                    ),
                    EngineDomainEvent::ControlChanged {
                        object_id: shown.then(|| ow(object)),
                        from_player_id: "PLAYER_1".to_owned(),
                        to_player_id: "PLAYER_2".to_owned(),
                    },
                    "{viewer:?}"
                );
            }
        }
    }

    /// REQ-NET-004, REQ-CORE-004 (row g): an attachment change shows the attachment and an
    /// object holder iff visible; player holders always; nothing stays `null`.
    #[test]
    fn req_net_004_g_attachment_changed() {
        let f = fx();
        for viewer in VIEWERS {
            let owner = viewer == Viewer::Player(P2);
            assert_eq!(
                f.w.one(
                    OmniscientEvent::AttachmentChanged {
                        attachment: f.p2_hand[0],
                        from: Some(Holder::Object(f.p2_hand[1])),
                        to: Some(Holder::Player(P1)),
                    },
                    viewer
                ),
                EngineDomainEvent::AttachmentChanged {
                    attachment_id: owner.then(|| ow(f.p2_hand[0])),
                    from: Some(HolderView {
                        kind: HolderKind::Object,
                        id: owner.then(|| ow(f.p2_hand[1])),
                    }),
                    to: Some(HolderView {
                        kind: HolderKind::Player,
                        id: Some("PLAYER_1".to_owned()),
                    }),
                },
                "{viewer:?}"
            );
            assert_eq!(
                f.w.one(
                    OmniscientEvent::AttachmentChanged {
                        attachment: f.p1_field,
                        from: Some(Holder::Object(f.p2_face_down)),
                        to: None,
                    },
                    viewer
                ),
                EngineDomainEvent::AttachmentChanged {
                    attachment_id: o(f.p1_field),
                    from: Some(HolderView {
                        kind: HolderKind::Object,
                        id: o(f.p2_face_down),
                    }),
                    to: None,
                }
            );
        }
    }

    /// REQ-NET-004 (row h, CR 104.3a concession): a player leaving and a shortcut are public
    /// in full.
    #[test]
    fn req_net_004_h_player_left_and_shortcut() {
        let f = fx();
        for viewer in VIEWERS {
            for (reason, wire) in [
                (PlayerLeftReason::Conceded, "CONCEDED"),
                (PlayerLeftReason::TimedOut, "TIMED_OUT"),
                (PlayerLeftReason::LostTheGame, "LOST_THE_GAME"),
            ] {
                assert_eq!(
                    f.w.one(
                        OmniscientEvent::PlayerLeftGame { player: P1, reason },
                        viewer
                    ),
                    EngineDomainEvent::PlayerLeftGame {
                        player_id: "PLAYER_1".to_owned(),
                        reason: wire.to_owned(),
                    }
                );
            }
            assert_eq!(
                f.w.one(
                    OmniscientEvent::ShortcutApplied {
                        player: P2,
                        iterations: u64::MAX,
                    },
                    viewer
                ),
                EngineDomainEvent::ShortcutApplied {
                    player_id: "PLAYER_2".to_owned(),
                    iterations: u64::MAX,
                }
            );
        }
    }

    /// REQ-NET-004, REQ-CORE-004 (row i, R12): an engine fault's details are withheld from
    /// every viewer.
    #[test]
    fn req_net_004_i_engine_fault_details_withheld() {
        let f = fx();
        for viewer in VIEWERS {
            let e = f.w.one(
                OmniscientEvent::EngineFault {
                    kind: "INVARIANT".to_owned(),
                    details: format!("hidden {}", ow(f.p2_hand[0])),
                },
                viewer,
            );
            assert_eq!(
                e,
                EngineDomainEvent::EngineFault {
                    kind: "INVARIANT".to_owned(),
                    details: None,
                }
            );
            let json = events_to_json(&[e]).expect("json");
            assert!(json.contains("\"details\":null"));
            assert!(!json.contains("hidden"));
        }
    }

    /// REQ-NET-004, REQ-NET-001, REQ-CORE-004 (row j): the drawing player sees the drawn ids
    /// visible to them; everyone else sees the count only, never an id, even of an object that
    /// is public by now.
    #[test]
    fn req_net_004_j_cards_drawn() {
        let f = fx();
        let ev = OmniscientEvent::CardsDrawn {
            player: P1,
            objects: vec![f.p1_hand[0], f.p1_hand[1], f.p1_field],
        };
        for viewer in VIEWERS {
            let object_ids = if viewer == Viewer::Player(P1) {
                vec![ow(f.p1_hand[0]), ow(f.p1_hand[1]), ow(f.p1_field)]
            } else {
                Vec::new()
            };
            assert_eq!(
                f.w.one(ev.clone(), viewer),
                EngineDomainEvent::CardsDrawn {
                    player_id: "PLAYER_1".to_owned(),
                    count: 3,
                    object_ids,
                },
                "{viewer:?}"
            );
        }
    }

    /// REQ-NET-004, REQ-NET-001, REQ-CORE-004 (row k): "P1 looked at the top card" reaches
    /// others as "P1 looked at a card": count and zone only.
    #[test]
    fn req_net_004_k_looked_at_cards() {
        let f = fx();
        let cases = [
            (vec![f.p1_lib[0]], EventZone::Library, "LIBRARY", vec![]),
            (
                vec![f.p2_hand[0], f.p2_hand[1]],
                EventZone::Hand,
                "HAND",
                vec![],
            ),
            (
                vec![f.p1_grave, f.exiled_fd],
                EventZone::Graveyard,
                "GRAVEYARD",
                vec![ow(f.p1_grave), ow(f.exiled_fd)],
            ),
        ];
        for (objects, zone, wire, own) in cases {
            let ev = OmniscientEvent::LookedAtCards {
                player: P1,
                objects: objects.clone(),
                zone,
            };
            for viewer in VIEWERS {
                assert_eq!(
                    f.w.one(ev.clone(), viewer),
                    EngineDomainEvent::LookedAtCards {
                        player_id: "PLAYER_1".to_owned(),
                        count: count(objects.len()),
                        zone: wire.to_owned(),
                        object_ids: if viewer == Viewer::Player(P1) {
                            own.clone()
                        } else {
                            Vec::new()
                        },
                    },
                    "{viewer:?}"
                );
            }
        }
        for (zone, wire) in [
            (EventZone::Battlefield, "BATTLEFIELD"),
            (EventZone::Stack, "STACK"),
            (EventZone::Exile, "EXILE"),
            (EventZone::Command, "COMMAND"),
        ] {
            let e = f.w.one(
                OmniscientEvent::LookedAtCards {
                    player: P2,
                    objects: Vec::new(),
                    zone,
                },
                Viewer::Spectator,
            );
            assert!(matches!(e, EngineDomainEvent::LookedAtCards { zone: z, .. } if z == wire));
        }
    }

    /// REQ-NET-004, REQ-CORE-004 (row l, debug only): a rules trace keeps its structure; an
    /// effect id is shown iff its source is identified by the viewer.
    #[cfg(any(debug_assertions, feature = "rules-trace"))]
    #[test]
    fn req_net_004_l_rules_trace() {
        let f = fx();
        let eff = |n: u64, source: Option<ObjectId>| TraceEffect {
            effect: EffectId::new(n),
            source,
        };
        let ev = OmniscientEvent::RulesTrace(RulesTraceInput {
            layer_order: vec![
                TraceLayerStep {
                    layer: "L4".to_owned(),
                    effect: eff(1, Some(f.p2_face_down)),
                },
                TraceLayerStep {
                    layer: "L7B".to_owned(),
                    effect: eff(2, Some(f.p1_field)),
                },
            ],
            dependency_loops_resolved: vec![
                vec![eff(3, None), eff(4, Some(UNKNOWN))],
                vec![],
                vec![eff(5, Some(f.p1_hand[0]))],
            ],
            replacement_tier_choices: vec![TraceReplacementChoice {
                tier: "CONTROLLER".to_owned(),
                effect: eff(6, Some(f.exiled_fd)),
            }],
        });
        for viewer in VIEWERS {
            let p1 = viewer == Viewer::Player(P1);
            let p2 = viewer == Viewer::Player(P2);
            assert_eq!(
                f.w.one(ev.clone(), viewer),
                EngineDomainEvent::RulesTrace {
                    layer_order: vec![
                        TraceLayerStepView {
                            layer: "L4".to_owned(),
                            effect_id: p2.then(|| "EFF_1".to_owned()),
                        },
                        TraceLayerStepView {
                            layer: "L7B".to_owned(),
                            effect_id: Some("EFF_2".to_owned()),
                        },
                    ],
                    dependency_loops_resolved: vec![
                        vec![None, None],
                        vec![],
                        vec![p1.then(|| "EFF_5".to_owned())],
                    ],
                    replacement_tier_choices: vec![TraceReplacementChoiceView {
                        tier: "CONTROLLER".to_owned(),
                        effect_id: None,
                    }],
                },
                "{viewer:?}"
            );
        }
    }

    // ---------------------------------------------------------------------------------------
    // Order, errors, purity
    // ---------------------------------------------------------------------------------------

    /// REQ-NET-004: exactly one output event per input event, in the input order, for every
    /// viewer; repeated calls give equal results and the source is unchanged (R3).
    #[test]
    fn req_net_004_order_and_one_to_one() {
        let f = fx();
        let mut events = batch(&f);
        let mut rev = events.clone();
        rev.reverse();
        events.extend(rev);
        let before = f.w.zones.clone();
        for viewer in VIEWERS {
            let out = f.w.red(&events, viewer);
            assert_eq!(out.len(), events.len());
            let types: Vec<String> = out.iter().map(type_of).collect();
            let n = events.len() / 2;
            let mut back = types[n..].to_vec();
            back.reverse();
            assert_eq!(types[..n], back[..]);
            for (i, e) in events.iter().enumerate() {
                assert_eq!(out[i], f.w.one(e.clone(), viewer), "{i} {viewer:?}");
            }
            assert_eq!(out, f.w.red(&events, viewer));
            assert!(f.w.red(&[], viewer).is_empty());
        }
        assert_eq!(f.w.zones, before);
    }

    /// REQ-NET-004, REQ-CORE-004: ids unknown to the zones are withheld for every viewer and
    /// never cause a panic.
    #[test]
    fn req_net_004_unknown_ids_withheld() {
        let f = fx();
        let u = UNKNOWN;
        let events = vec![
            OmniscientEvent::TriggerPutOnStack {
                controller: PlayerId::new(77),
                source: u,
                stack_object: u,
                announcement: None,
                ability_id: "ab.u".to_owned(),
            },
            OmniscientEvent::CostPaid {
                player: P1,
                source: u,
                cost_kinds: Vec::new(),
                objects: vec![u, u],
            },
            OmniscientEvent::DesignationChanged {
                designation: "d".to_owned(),
                holder: Holder::Object(u),
                value: Some(DesignationValueView::Flag(true)),
            },
            OmniscientEvent::Transform {
                object: u,
                face_index: 1,
            },
            OmniscientEvent::Merge {
                result: u,
                merged: vec![u],
            },
            OmniscientEvent::AttachmentChanged {
                attachment: u,
                from: Some(Holder::Object(u)),
                to: None,
            },
            OmniscientEvent::CardsDrawn {
                player: P1,
                objects: vec![u],
            },
            OmniscientEvent::LookedAtCards {
                player: P1,
                objects: vec![u],
                zone: EventZone::Exile,
            },
        ];
        for viewer in VIEWERS {
            let out = f.w.red(&events, viewer);
            assert_eq!(out.len(), events.len());
            let json = events_to_json(&out).expect("json");
            assert!(!json.contains(&ow(u)), "{json}");
            assert!(!json.contains("ab.u"));
            assert!(!json.contains("\"d\""));
            assert!(json.contains("\"withheldObjectCount\":2"));
            assert!(json.contains("\"count\":1"));
        }
    }

    /// REQ-NET-004: an unknown player viewer is an error (as for the views); a match without
    /// players still redacts for a spectator.
    #[test]
    fn req_net_004_unknown_player_error() {
        let f = fx();
        let events = batch(&f);
        assert_eq!(
            redact_events(&f.w.src(), &events, Viewer::Player(PlayerId::new(9))),
            Err(ViewError::UnknownPlayer(PlayerId::new(9)))
        );
        // A player of the zones that the game state does not know.
        let mut w = World::new(1);
        w.zones = Zones::new(&[P1, PlayerId::new(5)], ZonesConfig::default());
        assert_eq!(
            redact_events(&w.src(), &events, Viewer::Player(PlayerId::new(5))),
            Err(ViewError::UnknownPlayer(PlayerId::new(5)))
        );
        // No players at all: everything object-related is withheld for the spectator.
        let mut w = World::new(1);
        w.zones = Zones::new(&[], ZonesConfig::default());
        let out = w.red(&events, Viewer::Spectator);
        assert_eq!(out.len(), events.len());
        let json = events_to_json(&out).expect("json");
        assert!(!json.contains("OBJ_"));
    }

    // ---------------------------------------------------------------------------------------
    // Wire shape and codecs
    // ---------------------------------------------------------------------------------------

    fn keys(v: &Value) -> BTreeSet<String> {
        v.as_object().expect("object").keys().cloned().collect()
    }

    fn set(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|s| (*s).to_owned()).collect()
    }

    /// REQ-NET-004 (SRS 15.4): the wire `type` strings are the SRS names verbatim and every
    /// member is camelCase and always present (`null` when withheld).
    #[test]
    fn req_net_004_wire_types_and_members() {
        let f = fx();
        let out = f.w.red(&batch(&f), Viewer::Player(P1));
        let json: Value =
            serde_json::from_str(&events_to_json(&out).expect("json")).expect("parse");
        #[allow(unused_mut)]
        let mut expected: Vec<(&str, BTreeSet<String>)> = vec![
            (
                "TriggerPutOnStackEvent",
                set(&[
                    "type",
                    "controllerId",
                    "sourceId",
                    "stackObjectId",
                    "abilityId",
                    "announcement",
                ]),
            ),
            (
                "TriggerRemovedEvent",
                set(&["type", "controllerId", "sourceId", "abilityId", "reason"]),
            ),
            (
                "CostPaidEvent",
                set(&[
                    "type",
                    "playerId",
                    "sourceId",
                    "costKinds",
                    "objectIds",
                    "withheldObjectCount",
                ]),
            ),
            (
                "DesignationChangedEvent",
                set(&["type", "designation", "holder", "value"]),
            ),
            ("TransformEvent", set(&["type", "objectId", "faceIndex"])),
            (
                "MergeEvent",
                set(&["type", "resultId", "mergedIds", "withheldCount"]),
            ),
            (
                "MeldEvent",
                set(&["type", "resultId", "partIds", "withheldCount"]),
            ),
            (
                "ControlChangedEvent",
                set(&["type", "objectId", "fromPlayerId", "toPlayerId"]),
            ),
            (
                "AttachmentChangedEvent",
                set(&["type", "attachmentId", "from", "to"]),
            ),
            ("PlayerLeftGameEvent", set(&["type", "playerId", "reason"])),
            (
                "ShortcutAppliedEvent",
                set(&["type", "playerId", "iterations"]),
            ),
            ("EngineFaultEvent", set(&["type", "kind", "details"])),
            (
                "CardsDrawnEvent",
                set(&["type", "playerId", "count", "objectIds"]),
            ),
            (
                "LookedAtCardsEvent",
                set(&["type", "playerId", "count", "zone", "objectIds"]),
            ),
        ];
        #[cfg(any(debug_assertions, feature = "rules-trace"))]
        expected.push((
            "RulesTraceEvent",
            set(&[
                "type",
                "layerOrder",
                "dependencyLoopsResolved",
                "replacementTierChoices",
            ]),
        ));
        let arr = json.as_array().expect("array");
        assert_eq!(arr.len(), expected.len());
        for (v, (ty, members)) in arr.iter().zip(&expected) {
            assert_eq!(v["type"], *ty);
            assert_eq!(keys(v), *members, "{ty}");
        }
        assert_eq!(
            keys(&arr[3]["holder"]),
            set(&["kind", "id"]),
            "HolderView members"
        );
        assert_eq!(arr[3]["holder"]["kind"], "PLAYER");
        assert_eq!(arr[8]["to"]["kind"], "OBJECT");
        assert_eq!(arr[8]["from"], Value::Null);
        assert_eq!(arr[11]["details"], Value::Null);
        #[cfg(any(debug_assertions, feature = "rules-trace"))]
        {
            assert_eq!(keys(&arr[14]["layerOrder"][0]), set(&["layer", "effectId"]));
            assert_eq!(
                keys(&arr[14]["replacementTierChoices"][0]),
                set(&["tier", "effectId"])
            );
        }
    }

    /// Asserts no JSON number in `v` is a float (R3).
    fn no_floats(v: &Value) {
        match v {
            Value::Number(n) => assert!(n.is_u64() || n.is_i64(), "float {n}"),
            Value::Array(a) => a.iter().for_each(no_floats),
            Value::Object(m) => m.values().for_each(no_floats),
            _ => {}
        }
    }

    /// REQ-NET-004: JSON and MessagePack round trips, byte-stable encodings, for every viewer.
    #[test]
    fn req_net_004_codec_round_trips() {
        let f = fx();
        for viewer in VIEWERS {
            let out = f.w.red(&batch(&f), viewer);
            let json = events_to_json(&out).expect("json");
            assert_eq!(json, events_to_json(&out).expect("json"));
            assert_eq!(events_from_json(&json).expect("decode"), out);
            let mp = events_to_msgpack(&out).expect("mp");
            assert_eq!(mp, events_to_msgpack(&out).expect("mp"));
            assert_eq!(events_from_msgpack(&mp).expect("decode"), out);
            no_floats(&serde_json::from_str(&json).expect("parse"));
        }
        assert_eq!(events_to_json(&[]).expect("json"), "[]");
        assert_eq!(events_from_msgpack(&[0x90]).expect("empty"), Vec::new());
    }

    /// REQ-NET-004, R12: the decoders refuse unknown members, unknown `type` values, a missing
    /// `type`, oversize input, trailing bytes and over-deep MessagePack, and survive a bounded
    /// deterministic run of random bytes, truncations and bit flips without panicking.
    #[test]
    fn req_net_004_decoders_strict_and_bounded() {
        let f = fx();
        let out = f.w.red(&batch(&f), Viewer::Player(P2));
        let json = events_to_json(&out).expect("json");
        let mp = events_to_msgpack(&out).expect("mp");
        let ok = r#"[{"type":"ShortcutAppliedEvent","playerId":"PLAYER_1","iterations":2}]"#;
        assert_eq!(events_from_json(ok).expect("ok").len(), 1);
        for bad in [
            r#"[{"type":"ShortcutAppliedEvent","playerId":"PLAYER_1","iterations":2,"leak":1}]"#,
            r#"[{"type":"UnknownEvent","playerId":"PLAYER_1","iterations":2}]"#,
            r#"[{"playerId":"PLAYER_1","iterations":2}]"#,
            r#"[{"type":"ShortcutAppliedEvent","playerId":"PLAYER_1"}]"#,
            r#"[{"type":"ShortcutAppliedEvent","playerId":"PLAYER_1","iterations":2.5}]"#,
            r#"[{"type":"DesignationChangedEvent","designation":null,"holder":{"kind":"OBJECT","id":null,"x":1},"value":null}]"#,
            r#"[{"type":"DesignationChangedEvent","designation":null,"holder":{"kind":"CARD","id":null},"value":null}]"#,
            r#"{"type":"ShortcutAppliedEvent","playerId":"PLAYER_1","iterations":2}"#,
            "[] []",
            "",
        ] {
            assert!(
                matches!(events_from_json(bad), Err(ViewError::Decode(_))),
                "{bad}"
            );
        }
        let extra = json.replacen("\"type\"", "\"secret\":1,\"type\"", 1);
        assert!(events_from_json(&extra).is_err());
        let mut long = mp.clone();
        long.push(0xc0);
        assert!(matches!(
            events_from_msgpack(&long),
            Err(ViewError::Decode(m)) if m.contains("trailing")
        ));
        let big = " ".repeat(MAX_VIEW_BYTES + 1);
        assert!(matches!(
            events_from_json(&big),
            Err(ViewError::TooLarge { .. })
        ));
        assert!(matches!(
            events_from_msgpack(big.as_bytes()),
            Err(ViewError::TooLarge { .. })
        ));
        assert!(events_from_json(&"[".repeat(100_000)).is_err());
        assert!(events_from_msgpack(&vec![0x91_u8; 100_000]).is_err());
        // Complete nested arrays under a non-tag key, so an ordinary type mismatch
        // must be distinguished from the configured MessagePack depth error.
        for (depth, exceeds) in [(MAX_VIEW_DEPTH - 4, false), (MAX_VIEW_DEPTH + 1, true)] {
            let key = b"dependencyLoopsResolved";
            let mut deep = vec![0x91_u8, 0x81, 0xa0 + u8::try_from(key.len()).unwrap()];
            deep.extend_from_slice(key);
            deep.extend(std::iter::repeat_n(0x91_u8, depth));
            deep.push(0xc0);
            let Err(ViewError::Decode(message)) = events_from_msgpack(&deep) else {
                panic!("bad event tag")
            };
            assert_eq!(
                message.contains("depth limit exceeded"),
                exceeds,
                "{message}"
            );
        }
        let mut rng = SplitMix64::new(0x5eed_0079);
        for _ in 0..2_000 {
            let len = usize::try_from(rng.next_u64() % 256).expect("small");
            let bytes: Vec<u8> = (0..len)
                .map(|_| u8::try_from(rng.next_u64() & 0xff).expect("byte"))
                .collect();
            let _ = events_from_msgpack(&bytes);
            let _ = events_from_json(&String::from_utf8_lossy(&bytes));
        }
        for cut in 0..mp.len() {
            assert!(events_from_msgpack(&mp[..cut]).is_err());
        }
        for cut in (0..json.len()).step_by(7) {
            assert!(events_from_json(&json[..cut]).is_err());
        }
        for i in 0..mp.len() {
            let mut flipped = mp.clone();
            flipped[i] ^= 0x5a;
            let _ = events_from_msgpack(&flipped);
        }
    }

    // ---------------------------------------------------------------------------------------
    // Leak property (as for the views)
    // ---------------------------------------------------------------------------------------

    /// Where a random-world object is and how it lies.
    #[derive(Clone, Copy)]
    struct Placed {
        id: ObjectId,
        owner: PlayerId,
        kind: ZoneKind,
        face_down: bool,
    }

    /// Ground truth, independent of the projection: may `viewer` see the object as an object?
    fn truly_visible(p: &Placed, viewer: Viewer) -> bool {
        match p.kind {
            ZoneKind::Library => false,
            ZoneKind::Hand => viewer == Viewer::Player(p.owner),
            _ => true,
        }
    }

    /// Ground truth upper bound for identity: visible and either face up, or a face-down
    /// permanent or spell of the viewer (CR 708.5), or a face-down exiled card the viewer was
    /// granted a look at (`looked`).
    fn may_identify(p: &Placed, viewer: Viewer, looked: &BTreeSet<(ObjectId, PlayerId)>) -> bool {
        truly_visible(p, viewer)
            && (!p.face_down
                || match viewer {
                    Viewer::Player(v) => {
                        (matches!(p.kind, ZoneKind::Battlefield | ZoneKind::Stack) && v == p.owner)
                            || looked.contains(&(p.id, v))
                    }
                    Viewer::Spectator => false,
                })
    }

    /// Whether the MessagePack `bytes` contain the string `s` as a whole str value.
    fn mp_has_str(bytes: &[u8], s: &str) -> bool {
        let mut needle = vec![0xa0_u8 | u8::try_from(s.len()).expect("short")];
        needle.extend_from_slice(s.as_bytes());
        bytes.windows(needle.len()).any(|w| w == needle.as_slice())
    }

    fn pick<T: Copy>(rng: &mut SplitMix64, items: &[T]) -> T {
        let i = usize::try_from(rng.next_u64() % u64::try_from(items.len()).expect("len"))
            .expect("index");
        items[i]
    }

    /// REQ-NET-004, REQ-CORE-004, REQ-NET-001: for random worlds and random event batches, the
    /// JSON text and MessagePack bytes a viewer receives never contain the `OBJ_<n>` of an
    /// object that viewer cannot see, any `CARD_<n>`, the ability id or face of an object the
    /// viewer cannot identify, an engine fault's details, or an id of a card someone else drew
    /// or looked at.
    #[test]
    fn req_core_004_event_leak_property() {
        let mut rng = SplitMix64::new(0x00e7_e275);
        let kinds = [
            ZoneKind::Library,
            ZoneKind::Hand,
            ZoneKind::Battlefield,
            ZoneKind::Graveyard,
            ZoneKind::Stack,
            ZoneKind::Exile,
            ZoneKind::Command,
        ];
        for round in 0..60 {
            let players = 2 + usize::try_from(rng.next_u64() % 2).expect("small");
            let mut w = World::new(players);
            let seats = w.zones.players();
            let mut placed = Vec::new();
            for _ in 0..(6 + rng.next_u64() % 14) {
                let owner = pick(&mut rng, &seats);
                let kind = pick(&mut rng, &kinds);
                let face_down = matches!(
                    kind,
                    ZoneKind::Battlefield | ZoneKind::Exile | ZoneKind::Stack
                ) && rng.next_u64().is_multiple_of(2);
                let id = w.add(owner, kind, face_down);
                placed.push(Placed {
                    id,
                    owner,
                    kind,
                    face_down,
                });
            }
            // Random knowledge: reveals of hidden cards and looks at face-down exiled cards.
            let mut looked = BTreeSet::new();
            let zones = w.zones.clone();
            for p in &placed {
                let who = pick(&mut rng, &seats);
                if !rng.next_u64().is_multiple_of(3) {
                    continue;
                }
                match p.kind {
                    ZoneKind::Library | ZoneKind::Hand => {
                        w.knowledge.add_known(&zones, p.id, who).expect("known");
                    }
                    ZoneKind::Exile if p.face_down => {
                        w.knowledge.grant_look(&zones, p.id, who).expect("look");
                        looked.insert((p.id, who));
                    }
                    _ => {}
                }
            }
            let ids: Vec<ObjectId> = placed.iter().map(|p| p.id).chain([UNKNOWN]).collect();
            let mut events = Vec::new();
            let mut ability_of: BTreeMap<String, ObjectId> = BTreeMap::new();
            for k in 0..24 {
                let a = pick(&mut rng, &ids);
                let b = pick(&mut rng, &ids);
                let pl = pick(&mut rng, &seats);
                let ab = format!("ab.r{round}_{k}");
                ability_of.insert(ab.clone(), a);
                let ev = match rng.next_u64() % 14 {
                    0 => OmniscientEvent::TriggerPutOnStack {
                        controller: pl,
                        source: a,
                        stack_object: b,
                        announcement: None,
                        ability_id: ab,
                    },
                    1 => OmniscientEvent::TriggerRemoved {
                        controller: pl,
                        source: a,
                        ability_id: ab,
                        reason: TriggerRemovedReason::NoLegalTargets,
                    },
                    2 => OmniscientEvent::CostPaid {
                        player: pl,
                        source: a,
                        cost_kinds: vec!["EXILE".to_owned()],
                        objects: vec![a, b],
                    },
                    3 => OmniscientEvent::DesignationChanged {
                        designation: ab,
                        holder: Holder::Object(a),
                        value: Some(DesignationValueView::Int(1)),
                    },
                    4 => OmniscientEvent::Transform {
                        object: a,
                        face_index: 777,
                    },
                    5 => OmniscientEvent::Merge {
                        result: a,
                        merged: vec![b, a],
                    },
                    6 => OmniscientEvent::Meld {
                        result: b,
                        parts: vec![a],
                    },
                    7 => OmniscientEvent::ControlChanged {
                        object: a,
                        from: pl,
                        to: pl,
                    },
                    8 => OmniscientEvent::AttachmentChanged {
                        attachment: a,
                        from: Some(Holder::Object(b)),
                        to: Some(Holder::Player(pl)),
                    },
                    9 => OmniscientEvent::EngineFault {
                        kind: "FAULT".to_owned(),
                        details: format!("secret detail {ab}"),
                    },
                    10 => OmniscientEvent::CardsDrawn {
                        player: pl,
                        objects: vec![a, b],
                    },
                    11 => OmniscientEvent::LookedAtCards {
                        player: pl,
                        objects: vec![a, b],
                        zone: EventZone::Library,
                    },
                    #[cfg(any(debug_assertions, feature = "rules-trace"))]
                    12 => OmniscientEvent::RulesTrace(RulesTraceInput {
                        layer_order: vec![TraceLayerStep {
                            layer: "L1".to_owned(),
                            effect: TraceEffect {
                                effect: EffectId::new(1_000 + a.get()),
                                source: Some(a),
                            },
                        }],
                        dependency_loops_resolved: vec![vec![TraceEffect {
                            effect: EffectId::new(1_000 + b.get()),
                            source: Some(b),
                        }]],
                        replacement_tier_choices: Vec::new(),
                    }),
                    _ => OmniscientEvent::ShortcutApplied {
                        player: pl,
                        iterations: 1,
                    },
                };
                events.push(ev);
            }
            let mut viewers: Vec<Viewer> = seats.iter().map(|&p| Viewer::Player(p)).collect();
            viewers.push(Viewer::Spectator);
            for &viewer in &viewers {
                let out = w.red(&events, viewer);
                assert_eq!(out.len(), events.len());
                let json = events_to_json(&out).expect("json");
                let mp = events_to_msgpack(&out).expect("mp");
                assert!(!json.contains("CARD_") && !json.contains("secret detail"));
                for p in &placed {
                    let wire = ow(p.id);
                    if !truly_visible(p, viewer) {
                        assert!(!json.contains(&format!("\"{wire}\"")), "{viewer:?} {json}");
                        assert!(!mp_has_str(&mp, &wire), "{viewer:?}");
                    }
                    if !may_identify(p, viewer, &looked) {
                        let eff = format!("\"EFF_{}\"", 1_000 + p.id.get());
                        assert!(!json.contains(&eff), "{viewer:?} {json}");
                    }
                }
                assert!(!json.contains(&format!("\"{}\"", ow(UNKNOWN))));
                for (ab, src) in &ability_of {
                    let identified = placed
                        .iter()
                        .find(|p| p.id == *src)
                        .is_some_and(|p| may_identify(p, viewer, &looked));
                    let visible = placed
                        .iter()
                        .find(|p| p.id == *src)
                        .is_some_and(|p| truly_visible(p, viewer));
                    if !identified && !visible {
                        assert!(!json.contains(&format!("\"{ab}\"")), "{viewer:?} {ab}");
                        assert!(!mp_has_str(&mp, ab));
                    }
                }
                // The face index of an unidentified object never shows.
                for (e, r) in events.iter().zip(&out) {
                    if let (
                        OmniscientEvent::Transform { object, .. },
                        EngineDomainEvent::Transform { face_index, .. },
                    ) = (e, r)
                    {
                        let ok = placed
                            .iter()
                            .find(|p| p.id == *object)
                            .is_some_and(|p| may_identify(p, viewer, &looked));
                        assert!(face_index.is_none() || ok, "{viewer:?}");
                    }
                    if let (
                        OmniscientEvent::TriggerPutOnStack { source, .. }
                        | OmniscientEvent::TriggerRemoved { source, .. },
                        EngineDomainEvent::TriggerPutOnStack { ability_id, .. }
                        | EngineDomainEvent::TriggerRemoved { ability_id, .. },
                    ) = (e, r)
                    {
                        let ok = placed
                            .iter()
                            .find(|p| p.id == *source)
                            .is_some_and(|p| may_identify(p, viewer, &looked));
                        assert!(ability_id.is_none() || ok, "{viewer:?}");
                    }
                    if let (
                        OmniscientEvent::CardsDrawn { player, .. }
                        | OmniscientEvent::LookedAtCards { player, .. },
                        EngineDomainEvent::CardsDrawn { object_ids, .. }
                        | EngineDomainEvent::LookedAtCards { object_ids, .. },
                    ) = (e, r)
                    {
                        assert!(object_ids.is_empty() || viewer == Viewer::Player(*player));
                    }
                }
            }
        }
    }
}
