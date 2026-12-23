// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Determinized forking: a copy of the game in which everything one player cannot know is
//! resampled consistently with what that player has observed (REQ-API-004, SRS 13.4;
//! REQ-CORE-004, REQ-CORE-001).
//!
//! Engine-level tooling, not a CR procedure: it implements no rule and cites none. This module
//! is the determinized-fork boundary that the omniscient components ([`Zones`],
//! [`Knowledge`], the card definitions) must stay behind.
//!
//! [`fork_components`] takes the engine's public components ([`ForkComponents`]), a
//! [`ForkRequest`] and the host-side [`ForkContext`] and returns the forked components. It is
//! pure: the parent is only borrowed, and an `Err` changes nothing.
//!
//! # Plain fork (S1)
//!
//! With `determinize_for == None` the result is exactly `parent.clone()`: a deep, independent
//! copy. The PRNG is NOT reseeded; `fork_salt` and the context are ignored.
//!
//! # Determinized fork for a player P (S2-S8)
//!
//! P must be a player of `parent.zones` ([`ForkError::UnknownPlayer`]). The procedure:
//!
//! 1. **Classify.** Every object in a zone is IDENTIFIED for P iff
//!    [`Knowledge::can_identify`] is true (a face-up object in a public zone, P's own hand, a
//!    face-down permanent or spell P controls, or P in the card's stored `KnownTo`) for P
//!    or an in-game seat P controls. A teammate shares only their hand. Each component card
//!    of a merged or melded permanent is classified on its own: a face-up component is
//!    identified, a face-down one only for the permanent's controller or through `KnownTo`
//!    (CR 708.5, CR 731.2e), whatever the status of the whole permanent. Every
//!    other object is an UNKNOWN SLOT: an opponent's hand card, a library card (P's own
//!    included) P does not identify, an unidentified face-down object anywhere. An unknown
//!    slot that is a token is [`ForkError::Internal`]: a token has no deck list entry to be
//!    sampled from, and keeping its definition would leak it.
//! 2. **Pools (S5).** For each owner O (ascending [`PlayerId`]) with `k_O >= 1` unknown slots
//!    the list source is `ctx.deck_lists[O]` when `O == P` or `ctx.deck_lists_open` (an EXACT
//!    list; absent: [`ForkError::MissingDeckList`]), else `ctx.prior.lists[O]` (a PRIOR;
//!    absent: [`ForkError::MissingPrior`]). Lists of owners without unknown slots are never
//!    consulted. Every `cardDefId` of a consulted list must be in `ctx.catalog`
//!    ([`ForkError::UnknownCardDef`], the first in ascending order). The constrained multiset
//!    `M_O` is the list minus, per `cardDefId`, the number of non-token objects owned by O that
//!    P identifies anywhere (read from `defs` of IDENTIFIED cards only; an identified card
//!    without a definition counts for nothing). For an exact list a negative count is
//!    [`ForkError::DeckListMismatch`]; for a prior it is clamped at 0. `|M_O| < k_O` is
//!    [`ForkError::PoolTooSmall`]. Every owner is checked before any sampling. An unknown
//!    face-down object in the command zone is a card with a secretly chosen name (CR 702.106a),
//!    never a deck card: those slots draw from the owner's list entries with such an ability,
//!    and every other slot from the entries outside the persona and intrigue layouts. An owner's
//!    deck slots are sampled first.
//! 3. **Audit (S8).** Every component that could still carry the true identity of an unknown
//!    slot is checked (see "Component audit" below). Every last-known-information record whose
//!    card is an unknown slot is DROPPED from the fork's store with [`LkiStore::retain`]
//!    (the predicate reads only the set of unknown-slot cards, never their `defs`); records of
//!    every other card are kept exactly. This step never fails, and it changes only the fork
//!    (the parent is borrowed). It draws no random number.
//! 4. **Reseed (S2).** `prng = parent.game.prng().fork(fork_salt)`
//!    ([`Pcg64Dxsm::fork`](fineprint_base::prng::Pcg64Dxsm::fork): SplitMix64 of the parent
//!    state XOR the salt, bit-exact per `docs/DECISIONS.md` "FP-004 — Resolution of the queued
//!    items"). Every random number below is drawn from it, in the order given here, and the
//!    fork's final PRNG is this generator after sampling. A world whose resampling is fully
//!    forced draws nothing and ends with exactly `parent.game.prng().fork(fork_salt)`.
//! 5. **Identities (S5, rejection sampling).** For each owner O ascending, the unknown slots
//!    sorted by ascending [`ObjectId`] (then component order) receive identities. A CANDIDATE is drawn by sequential
//!    sampling without replacement from `M_O`: for each slot in order, if the remaining pool
//!    holds more than one distinct `cardDefId`, `r = prng.next_bounded(remaining)` picks the
//!    `cardDefId` whose cumulative range (`cardDefId`s in ascending byte order, each with its
//!    remaining count) contains `r`; with a single distinct `cardDefId` left, it is taken
//!    without a draw. The chosen copy is removed from the pool. The REJECTION PREDICATE accepts
//!    a candidate iff it has exactly `k_O` entries, each `cardDefId` is in `ctx.catalog` and in
//!    `M_O`, and no `cardDefId` is used more often than `M_O` allows (identified cards are
//!    never slots, so nothing identified can be contradicted). A rejected candidate is redrawn,
//!    at most [`FORK_SAMPLE_ATTEMPTS`] times in total per owner; then
//!    [`ForkError::Unsatisfiable`]. The proposal satisfies the predicate by construction, so
//!    the first candidate is accepted; the predicate guards the invariants. Each slot's card
//!    gets `defs[card] = ctx.catalog[cardDefId].clone()`. When `|M_O| == k_O` the accepted
//!    multiset is `M_O` itself.
//! 6. **Positions (S6).** For each library (owner ascending), its FREE objects are those whose
//!    index is not in [`Knowledge::position_known`] for P. With two or more free objects, they
//!    are sorted by ascending [`ObjectId`] (never by their parent order),
//!    [`shuffle`](fineprint_base::prng::Pcg64Dxsm::shuffle)d with the PRNG and placed into the
//!    free indices top to bottom; P's position-known objects stay at their indices. The library
//!    is rebuilt with same-zone moves (which keep every [`ObjectId`]), every viewer's position
//!    entries for it are cleared ([`Knowledge::shuffle_library`]) and P's entries are
//!    re-established unchanged ([`Knowledge::set_position_known`]). A P position entry whose
//!    object P cannot identify is [`ForkError::Internal`] (the knowledge API never produces
//!    one). Hands are unordered; other zones are untouched.
//!
//! # What is preserved and what is resampled (S3, S4)
//!
//! Zone contents never change: every object keeps its id, zone, owner, controller, face-down
//! flag and card; the object-id generator is unchanged. Only these change: `defs` of every
//! unknown slot's card, the order of free library objects, position entries of permuted
//! libraries for viewers other than P, the LKI records of unknown slots' cards (dropped), and
//! the PRNG. So for every identified object its record, definition, position (if P knows it),
//! permanent state, Memory and the LKI records of its card are those of the parent, and P's `KnownTo` memberships, position entries, `Knowledge::project` and
//! `project_view` (except `stateHash`, which covers the PRNG) are identical.
//!
//! # No leak (S7)
//!
//! The output depends only on the parent's non-hidden data, the request and the context:
//! `defs` of an unknown slot are never read (not to count, sort or compare), and free library
//! objects are ordered by id before shuffling. Two parents that differ only in the definitions
//! of P's unknown slots or in the order of free library objects fork to equal components, or
//! fail with the same error.
//!
//! # Component audit (S8)
//!
//! - `game` (GameState): no per-card identity; only the PRNG changes.
//! - `zones`, `ids`: unchanged except the order of free library objects.
//! - `permanents`: status, designations, control, attachments, combat and the [`CardId`]s of
//!   merged components; no identity. Unchanged (a hidden component is an unknown slot, so its
//!   definition is resampled in `defs`).
//! - `memories`: spell history uses generic rule identifiers (never card names, REQ-DSL-013)
//!   and no definition is stored. Choices are announced values, except the names chosen
//!   secretly for a face-down object in the command zone (CR 702.106a). Unchanged here: the
//!   facade, which holds the name catalog, replaces those names for every unknown slot.
//! - `lki`: records hold evaluated characteristics, so a record of an unknown slot's card
//!   would reveal its true identity. Such a record is removed ([`LkiStore::retain`]): the fork
//!   has no last-known information for it, which is information P could not see anyway
//!   ([`crate::memory::information_for`] then answers `None` for that id once the object has
//!   left its expected zone, as for any object without a captured record). Records of every
//!   other card are unchanged. No [`ForkError`] is returned for LKI.
//! - `events`: markers (counters, damage, token and copy marks), the log of executed events
//!   (object ids, zones, amounts) and the history ledger hold no definitions. Unchanged.
//! - `knowledge`: P's knowledge is unchanged. Other viewers' `KnownTo` is kept (it names the
//!   card, whose identity is now the sample, so it never contradicts it); their position
//!   entries for permuted libraries are cleared, so no stale entry names a wrong object.
//!
//! # Determinism (S9)
//!
//! Ordered containers only, no floating point, no clock, no threads, no hash-order iteration
//! (REQ-CORE-001, REQ-CORE-006). Equal inputs give equal forks; the default salt is 0
//! ([`ForkRequest::default`]).
//!
//! The facade exposes this through [`crate::api::IRulesEngine::fork_match`].

mod sample;

#[cfg(test)]
mod property_tests;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::fmt;

use fineprint_base::ids::{CardId, IdGenerator, ObjectId, PlayerId};
use fineprint_dsl::card::CardDefinitionDSL;

use crate::events::EventState;
use crate::knowledge::Knowledge;
use crate::memory::{LkiStore, MemoryTable};
use crate::permanent::Permanents;
use crate::state::GameState;
use crate::zones::{ObjectRecord, ZoneId, Zones};

pub(crate) use sample::draw_candidate;

/// The fixed attempt budget of the rejection sampler, per owner: at most this many candidate
/// assignments are drawn before [`ForkError::Unsatisfiable`] (REQ-API-004).
pub const FORK_SAMPLE_ATTEMPTS: u32 = 64;

/// The engine components a fork copies and resamples (REQ-API-004). Public fields, like
/// [`SandboxComponents`](crate::sandbox::SandboxComponents); every field is a cheap
/// structural-sharing clone.
///
/// **Omniscient state.** These components hold every hidden identity; never hand them to a
/// client.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForkComponents {
    /// The game state (players, turn, PRNG, ids).
    pub game: GameState,
    /// The zones.
    pub zones: Zones,
    /// The object-id generator `zones` uses.
    pub ids: IdGenerator<ObjectId>,
    /// The battlefield permanents.
    pub permanents: Permanents,
    /// The per-object Memory table.
    pub memories: MemoryTable,
    /// The last-known-information store.
    pub lki: LkiStore,
    /// The events-owned state (object markers, log, history, phase and step).
    pub events: EventState,
    /// Who knows what.
    pub knowledge: Knowledge,
    /// The definition of every card: a card's identity.
    pub defs: BTreeMap<CardId, CardDefinitionDSL>,
}

/// What to fork (REQ-API-004, SRS 13.2 `forkMatch` options). The default is a plain fork with
/// salt 0.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ForkRequest {
    /// The player to determinize for; `None` is a plain deep copy.
    pub determinize_for: Option<PlayerId>,
    /// The fork salt mixed into the reseed; 0 when the host omits it.
    pub fork_salt: u64,
}

/// The host-supplied prior over unknown cards when deck lists are closed (REQ-API-004,
/// SRS 13.4 `UnknownCardPrior`): per OWNER, `cardDefId` to the number of copies the host
/// believes that owner's deck holds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UnknownCardPrior {
    /// Per owner, `cardDefId` to believed copies.
    pub lists: BTreeMap<PlayerId, BTreeMap<String, u32>>,
}

/// The host-side information a determinized fork samples from (REQ-API-004).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ForkContext {
    /// `FormatConfig.deck_lists_open`: opponents' deck lists are public.
    pub deck_lists_open: bool,
    /// The true main-deck lists per owner, `cardDefId` to copies. A player's own list is always
    /// known to them; opponents' lists are used only when `deck_lists_open`.
    pub deck_lists: BTreeMap<PlayerId, BTreeMap<String, u32>>,
    /// The prior for opponents' unknown cards when lists are closed.
    pub prior: UnknownCardPrior,
    /// The definition of every `cardDefId` a list or the prior names, for sampled identities.
    pub catalog: BTreeMap<String, CardDefinitionDSL>,
}

/// Why a fork failed (REQ-API-004). Messages never contain a hidden identity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ForkError {
    /// `determinize_for` is not a player of the zones.
    UnknownPlayer(PlayerId),
    /// An exact deck list is required for this owner and absent.
    MissingDeckList(PlayerId),
    /// Lists are closed, this opponent has unknown slots, and the prior has no entry for them.
    MissingPrior(PlayerId),
    /// A consulted list or prior names a `cardDefId` absent from the catalog.
    UnknownCardDef(String),
    /// An exact list holds fewer copies of some `cardDefId` than the player has identified.
    DeckListMismatch(PlayerId),
    /// The constrained multiset of an owner is smaller than that owner's unknown slots.
    PoolTooSmall {
        /// The owner.
        owner: PlayerId,
        /// The number of unknown slots.
        needed: usize,
        /// The size of the constrained multiset.
        available: usize,
    },
    /// The rejection-sampling budget ([`FORK_SAMPLE_ATTEMPTS`]) was exhausted.
    Unsatisfiable,
    /// The components are inconsistent or cannot be forked without a leak.
    Internal(String),
}

impl fmt::Display for ForkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ForkError::UnknownPlayer(p) => write!(f, "unknown player {}", p.get()),
            ForkError::MissingDeckList(p) => write!(f, "no deck list for player {}", p.get()),
            ForkError::MissingPrior(p) => {
                write!(f, "no unknown-card prior for player {}", p.get())
            }
            ForkError::UnknownCardDef(d) => {
                write!(f, "card definition {d:?} is not in the catalog")
            }
            ForkError::DeckListMismatch(p) => write!(
                f,
                "the deck list of player {} holds fewer copies than are identified",
                p.get()
            ),
            ForkError::PoolTooSmall {
                owner,
                needed,
                available,
            } => write!(
                f,
                "player {} has {needed} unknown cards but only {available} candidates",
                owner.get()
            ),
            ForkError::Unsatisfiable => write!(f, "the rejection-sampling budget was exhausted"),
            ForkError::Internal(m) => write!(f, "internal fork error: {m}"),
        }
    }
}

impl std::error::Error for ForkError {}

/// Forks `parent` (REQ-API-004, SRS 13.4): a plain deep copy when
/// `request.determinize_for` is `None`, otherwise a determinized fork for that player as the
/// module documentation describes. Pure: `parent` is only borrowed.
///
/// # Errors
/// Every [`ForkError`] variant, as the module documentation describes; nothing changes then.
pub fn fork_components(
    parent: &ForkComponents,
    request: &ForkRequest,
    ctx: &ForkContext,
) -> Result<ForkComponents, ForkError> {
    fork_with_control(parent, request, ctx, &crate::turn::PlayerControl::new())
}

/// The cards that represent an object: every component of a merged or melded permanent
/// (CR 731.2), else its own card.
pub(crate) fn physical_cards(record: &ObjectRecord, permanents: &Permanents) -> Vec<CardId> {
    components(record, permanents).map_or_else(|| vec![record.card], |p| p.components.clone())
}

fn components<'a>(
    record: &ObjectRecord,
    permanents: &'a Permanents,
) -> Option<&'a crate::permanent::Permanent> {
    permanents
        .get(record.id)
        .filter(|p| record.zone == ZoneId::Battlefield && !p.components.is_empty())
}

/// Whether one of `subjects` can identify `card`, a card that represents the object `record`.
/// CR 708.5, CR 731.2e: the status of a merged permanent says nothing about a component below
/// the topmost one, so each component is judged by its own face.
pub(crate) fn identifies_card(
    knowledge: &Knowledge,
    permanents: &Permanents,
    record: ObjectRecord,
    card: CardId,
    subjects: &std::collections::BTreeSet<PlayerId>,
) -> bool {
    let Some(p) = components(&record, permanents) else {
        return knowledge
            .live_object_view(record, subjects, permanents)
            .card
            .is_some();
    };
    !p.hidden_parts.contains(&card)
        || subjects.contains(&p.controller())
        || !knowledge.known_set(card).is_disjoint(subjects)
}

pub(crate) fn fork_with_control(
    parent: &ForkComponents,
    request: &ForkRequest,
    ctx: &ForkContext,
    control: &crate::turn::PlayerControl,
) -> Result<ForkComponents, ForkError> {
    fork_assignments(parent, request, ctx, control, &BTreeMap::new()).map(|(child, _)| child)
}

/// Also return every slot whose physical identity was re-assigned, even
/// when the replacement has the same printed name as the original.
pub(crate) fn fork_assignments(
    parent: &ForkComponents,
    request: &ForkRequest,
    ctx: &ForkContext,
    control: &crate::turn::PlayerControl,
    linked: &BTreeMap<CardId, CardDefinitionDSL>,
) -> Result<(ForkComponents, std::collections::BTreeSet<CardId>), ForkError> {
    match request.determinize_for {
        None => Ok((parent.clone(), std::collections::BTreeSet::new())),
        Some(viewer) => {
            sample::determinize(parent, viewer, request.fork_salt, ctx, control, linked)
        }
    }
}
