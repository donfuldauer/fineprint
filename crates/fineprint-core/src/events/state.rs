// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Standalone events-owned state: object markers, the executed-event log and the event state
//! (REQ-EVENT-001, REQ-DSL-003).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use fineprint_base::encode::CanonicalEncode;
use fineprint_base::ids::{CardId, ObjectId, PlayerId};

use super::history::History;
use crate::zones::{MoveRequest, ZoneKind};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CopyStatus {
    Spell,
    Card,
    Prepared { exile: ObjectId, source: ObjectId },
}

impl crate::rename::Rename for CopyStatus {
    fn rename(&mut self, to: &mut dyn crate::rename::Names) {
        match self {
            Self::Prepared { exile, source } => {
                exile.rename(to);
                source.rename(to);
            }
            Self::Spell | Self::Card => (),
        }
    }
}

impl CanonicalEncode for CopyStatus {
    fn encode_canonical(&self, out: &mut Vec<u8>) {
        match self {
            Self::Spell => out.push(0),
            Self::Card => out.push(1),
            Self::Prepared { exile, source } => {
                out.push(2);
                exile.encode_canonical(out);
                source.encode_canonical(out);
            }
        }
    }
}
use super::log::EventLog;
use super::types::{Phase, Step};

/// Per-object state that events change and no other container holds yet (REQ-EVENT-001):
/// counters on objects (CR 122.1), damage marked on permanents (CR 120.3e), which card ids are
/// tokens (CR 111.6), and copy-of links (CR 707.2).
///
/// Counters, marked damage and the copy link of an object cease to exist when it changes zones
/// (CR 122.2, CR 400.7). Every collection is ordered; cloning is a cheap snapshot.
///
/// These markers are the single source of counters on objects for the events module:
/// `AddCounters`, `RemoveCounters` and last-known-information capture all read them, and a
/// `CharacteristicsProvider`'s own counters are never consulted.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ObjectMarkers {
    pub(crate) layer_change: crate::layers::LayerChange,
    counters: Arc<BTreeMap<ObjectId, BTreeMap<String, i64>>>,
    damage: Arc<BTreeMap<ObjectId, i64>>,
    tokens: Arc<BTreeSet<CardId>>,
    status: Arc<BTreeMap<CardId, CopyStatus>>,
    copies: Arc<BTreeMap<ObjectId, ObjectId>>,
    double_faced_copies: Arc<BTreeSet<CardId>>,
}

crate::rename::rename_ids!(ObjectMarkers { counters, damage, tokens, status, copies, double_faced_copies } keep { layer_change });

impl ObjectMarkers {
    /// CR 707.10: called on creation of a spell copy, using its own stand-in.
    pub fn mark_spell_copy(&mut self, card: CardId) {
        self.layer_change.mark(crate::layers::Invalidation::Status);
        Arc::make_mut(&mut self.status).insert(card, CopyStatus::Spell);
    }

    /// CR 707.12: called on creation of a card copy.
    pub fn mark_card_copy(&mut self, card: CardId) {
        self.layer_change.mark(crate::layers::Invalidation::Status);
        Arc::make_mut(&mut self.status).insert(card, CopyStatus::Card);
    }

    /// CR 723.3c: scope the exception to this residency and prepared permanent.
    pub fn mark_prepared_copy(&mut self, card: CardId, exile: ObjectId, source: ObjectId) {
        self.layer_change.mark(crate::layers::Invalidation::Status);
        Arc::make_mut(&mut self.status).insert(card, CopyStatus::Prepared { exile, source });
    }

    /// CR 707.10f: only a spell copy entering as a permanent on resolution
    /// becomes a token. Other departures still need the copy SBA.
    pub fn resolve_permanent_copy(&mut self, card: CardId) {
        self.layer_change.mark(crate::layers::Invalidation::Status);
        if self.is_spell_copy(card) {
            self.retire_copy(card);
            self.mark_token(card);
        }
    }

    /// CR 704.5e: spell copy across zone changes.
    #[must_use]
    pub fn is_spell_copy(&self, card: CardId) -> bool {
        self.status.get(&card) == Some(&CopyStatus::Spell)
    }

    /// CR 704.5e: card copy, including one created for a prepared permanent.
    #[must_use]
    pub fn is_card_copy(&self, card: CardId) -> bool {
        matches!(
            self.status.get(&card),
            Some(CopyStatus::Card | CopyStatus::Prepared { .. })
        )
    }

    /// CR 723.3c: a prepared copy has only the spell face, including on the stack.
    pub(crate) fn is_prepare_spell(&self, card: CardId) -> bool {
        matches!(self.status.get(&card), Some(CopyStatus::Prepared { .. }))
    }

    pub(crate) fn prepared_source(&self, card: CardId, id: ObjectId) -> Option<ObjectId> {
        match self.status.get(&card) {
            Some(CopyStatus::Prepared { exile, source }) if *exile == id => Some(*source),
            _ => None,
        }
    }

    /// CR 707.8a, 707.10g: `card` stands for a copy, a spell or a token, that has both faces of a
    /// nonmodal double-faced object. It stays one when the spell becomes a token (CR 608.3f).
    pub(crate) fn mark_double_faced_copy(&mut self, card: CardId) {
        self.layer_change.mark(crate::layers::Invalidation::Status);
        Arc::make_mut(&mut self.double_faced_copies).insert(card);
    }

    pub(crate) fn is_double_faced_copy(&self, card: CardId) -> bool {
        self.double_faced_copies.contains(&card)
    }

    /// CR 202.3b: whether `card` stands for a copy whose back face has mana value 0.
    pub(crate) fn is_copy(&self, card: CardId) -> bool {
        self.is_double_faced_copy(card) || self.is_spell_copy(card) || self.is_card_copy(card)
    }

    pub(crate) fn retire_copy(&mut self, card: CardId) {
        self.layer_change.mark(crate::layers::Invalidation::Status);
        if self.status.contains_key(&card) {
            Arc::make_mut(&mut self.status).remove(&card);
        }
    }

    /// The counters on `id`: kind to amount, ascending kind, amounts at least 1 (CR 122.1).
    #[must_use]
    pub fn counters(&self, id: ObjectId) -> BTreeMap<String, i64> {
        self.counters.get(&id).cloned().unwrap_or_default()
    }

    /// The number of counters of `kind` on `id` (0 if none).
    #[must_use]
    pub fn counter(&self, id: ObjectId, kind: &str) -> i64 {
        self.counters
            .get(&id)
            .and_then(|m| m.get(kind))
            .copied()
            .unwrap_or(0)
    }

    /// The damage marked on `id` (CR 120.3e); 0 if none.
    #[must_use]
    pub fn damage(&self, id: ObjectId) -> i64 {
        self.damage.get(&id).copied().unwrap_or(0)
    }

    /// Removes all damage marked on every permanent, including phased-out permanents (the
    /// cleanup step, CR 514.2).
    pub fn clear_all_damage(&mut self) {
        self.layer_change.mark(crate::layers::Invalidation::Status);
        // CR 514.2
        if !self.damage.is_empty() {
            self.damage = Arc::new(BTreeMap::new());
        }
    }

    /// Like [`ObjectMarkers::clear_all_damage`], but the damage on `kept` stays.
    pub(crate) fn clear_damage_except(&mut self, kept: &std::collections::BTreeSet<ObjectId>) {
        if kept.is_empty() {
            return self.clear_all_damage();
        }
        self.layer_change.mark(crate::layers::Invalidation::Status);
        Arc::make_mut(&mut self.damage).retain(|id, _| kept.contains(id));
    }

    /// Whether `card` was created as a token (CR 111.6: a token isn't a card; the id names
    /// its physical stand-in).
    #[must_use]
    pub fn is_token(&self, card: CardId) -> bool {
        self.tokens.contains(&card)
    }

    /// The object `id` is a copy of, if it became a copy (CR 707.2, CR 613.1a).
    #[must_use]
    pub fn copy_of(&self, id: ObjectId) -> Option<ObjectId> {
        self.copies.get(&id).copied()
    }

    /// Sets the count of `kind` on `id`; 0 or less removes the entry.
    pub(super) fn set_counter(&mut self, id: ObjectId, kind: &str, amount: i64) {
        self.layer_change
            .mark(crate::layers::Invalidation::CounterChange);
        let counters = Arc::make_mut(&mut self.counters);
        let entry = counters.entry(id).or_default();
        if amount <= 0 {
            entry.remove(kind);
        } else {
            entry.insert(kind.to_owned(), amount);
        }
        if entry.is_empty() {
            counters.remove(&id);
        }
    }

    /// CR 701.69a. Healing leaves counters and combat status untouched.
    pub(crate) fn heal(&mut self, id: ObjectId) {
        if self.damage.contains_key(&id) {
            self.layer_change.mark(crate::layers::Invalidation::Status);
            Arc::make_mut(&mut self.damage).remove(&id);
        }
    }

    /// Sets the damage marked on `id` (at least 1).
    pub(crate) fn set_damage(&mut self, id: ObjectId, amount: i64) {
        self.layer_change.mark(crate::layers::Invalidation::Status);
        Arc::make_mut(&mut self.damage).insert(id, amount);
    }

    /// Marks `card` as a token.
    pub(crate) fn mark_token(&mut self, card: CardId) {
        self.layer_change.mark(crate::layers::Invalidation::Status);
        Arc::make_mut(&mut self.tokens).insert(card);
    }

    /// Records that `id` is a copy of `copied`.
    pub(super) fn set_copy(&mut self, id: ObjectId, copied: ObjectId) {
        self.layer_change.mark(crate::layers::Invalidation::Status);
        Arc::make_mut(&mut self.copies).insert(id, copied);
    }

    /// These markers without the counters that `left_out` names by holder and kind
    /// (REQ-LOOP-001; docs/DECISIONS.md "#422 — Endless chains of state-based actions").
    pub(crate) fn without_counters(
        &self,
        left_out: impl Fn(ObjectId, &str) -> bool,
    ) -> ObjectMarkers {
        let mut counters = BTreeMap::clone(&self.counters);
        for (id, kinds) in &mut counters {
            kinds.retain(|kind, _| !left_out(*id, kind));
        }
        counters.retain(|_, kinds| !kinds.is_empty());
        ObjectMarkers {
            counters: Arc::new(counters),
            ..self.clone()
        }
    }

    /// Forgets every marker of `id`: it changed zones (CR 122.2, CR 400.7). Token marks are
    /// per card and stay.
    pub(super) fn forget(&mut self, id: ObjectId) {
        self.layer_change
            .mark(crate::layers::Invalidation::ZoneChange);
        if self.counters.contains_key(&id) {
            Arc::make_mut(&mut self.counters).remove(&id);
        }
        if self.damage.contains_key(&id) {
            Arc::make_mut(&mut self.damage).remove(&id);
        }
        if self.copies.contains_key(&id) {
            Arc::make_mut(&mut self.copies).remove(&id);
        }
    }
}

impl CanonicalEncode for ObjectMarkers {
    /// The counters map (count, then per object id ascending its kind-to-amount map), the
    /// damage map (count, then id and amount), the token card set (count, then ids ascending)
    /// and the copy map (count, then object id and copied id), in that order (REQ-NFR-006).
    /// The cards of double-faced copies follow under their own name, only if there are any.
    fn encode_canonical(&self, out: &mut Vec<u8>) {
        self.counters.encode_canonical(out);
        self.damage.encode_canonical(out);
        self.tokens.encode_canonical(out);
        // CR-033: an impossible collection length introduces the extended block.
        // Ordinary states retain their original canonical bytes.
        if !self.status.is_empty() {
            out.extend_from_slice(&u32::MAX.to_le_bytes());
            out.extend_from_slice(&u64::MAX.to_le_bytes());
        }
        self.copies.encode_canonical(out);
        if !self.status.is_empty() {
            self.status.encode_canonical(out);
        }
        if !self.double_faced_copies.is_empty() {
            out.extend_from_slice(b"double-faced-copies");
            self.double_faced_copies.encode_canonical(out);
        }
    }
}

/// Every piece of state the events module owns (REQ-EVENT-001, REQ-DSL-003): the object
/// markers, the executed-event log, the history ledger, the current phase and step, and the
/// players who attempted to draw from an empty library.
///
/// Standalone: not part of `GameState`. Cloning is a cheap snapshot.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EventState {
    markers: ObjectMarkers,
    log: EventLog,
    history: History,
    phase: Option<Phase>,
    step: Option<Step>,
    empty_library_draws: Arc<BTreeSet<PlayerId>>,
    /// The other cards of each melded or merged permanent that left the battlefield, by the object
    /// that the log names (CR 731.3a).
    other_cards: Arc<BTreeMap<ObjectId, Vec<ObjectId>>>,
    /// The caller puts the counters that result from damage itself (CR 120.4c). Set before
    /// every live execution, so it is not game state and is never encoded.
    damage_counters_deferred: bool,
    /// Whether every source deals damage as though it had wither. Follows from the rules in force.
    all_wither: bool,
    /// The players to whom every source deals damage as though it had infect. As `all_wither`.
    infected: BTreeSet<PlayerId>,
    /// The players who draw from the bottom of their library. As `all_wither`.
    bottom_draws: BTreeSet<PlayerId>,
    /// The permanents with the kinds of counters that can't be removed from them. As `all_wither`.
    locked_counters: BTreeSet<(ObjectId, String)>,
    /// Whether a number that leaves the 64-bit range stays at its end instead of failing. Set
    /// before every live execution, so it is not game state and is never encoded.
    saturates: bool,
    /// The players whose life total became a number instead of falling to 0 or less in the batch
    /// that is running, and since [`EventState::take_life_saved`]. Never encoded, as `saturated`.
    life_kept: BTreeSet<PlayerId>,
    life_saved: BTreeSet<PlayerId>,
    /// Whether that happened since [`EventState::take_saturated`]. Read right after the execution.
    saturated: bool,
}

crate::rename::rename_ids!(EventState { markers, log, other_cards, locked_counters } keep { history, phase, step, empty_library_draws, damage_counters_deferred, all_wither, infected, saturates, saturated, bottom_draws, life_kept, life_saved });

impl EventState {
    /// A batch starts. Its losses of life are simultaneous.
    pub(crate) fn begin_losses(&mut self) {
        self.life_kept.clear();
    }

    /// Whether the life total of `player` was replaced in this batch.
    pub(crate) fn life_kept(&self, player: PlayerId) -> bool {
        self.life_kept.contains(&player)
    }

    pub(crate) fn keep_life(&mut self, player: PlayerId) {
        self.life_kept.insert(player);
        self.life_saved.insert(player);
    }

    /// The players whose life total was replaced since the last call.
    pub(crate) fn take_life_saved(&mut self) -> BTreeSet<PlayerId> {
        self.life_kept.clear();
        std::mem::take(&mut self.life_saved)
    }

    /// Leaves the counters of CR 120.3b, 120.3d and 120.3g to the caller, which proposes them
    /// to the replacement effects that modify the results of damage (CR 120.4c).
    pub(crate) fn defer_damage_counters(&mut self) {
        self.damage_counters_deferred = true;
    }

    pub(crate) fn set_all_wither(&mut self, on: bool) {
        self.all_wither = on;
    }

    pub(crate) fn set_infected(&mut self, players: BTreeSet<PlayerId>) {
        self.infected = players;
    }

    pub(crate) fn set_bottom_draws(&mut self, players: BTreeSet<PlayerId>) {
        self.bottom_draws = players;
    }

    pub(crate) fn set_locked_counters(&mut self, locked: BTreeSet<(ObjectId, String)>) {
        self.locked_counters = locked;
    }

    /// CR 101.2. Whether the counters of `kind` on `object` can't be removed.
    pub(super) fn counters_locked(&self, object: ObjectId, kind: &str) -> bool {
        (self.locked_counters.iter()).any(|(id, name)| *id == object && name == kind)
    }

    /// CR 121.1. Whether `player` draws from the bottom of their library.
    pub(super) fn draws_from_bottom(&self, player: PlayerId) -> bool {
        self.bottom_draws.contains(&player)
    }

    /// CR 702.90b. Whether damage of a source with `facts` gives `player` poison counters instead of
    /// a loss of life, by its own infect or by an effect.
    pub(crate) fn infects(&self, facts: &crate::keywords::KeywordFacts, player: PlayerId) -> bool {
        facts.infect || self.infected.contains(&player)
    }

    /// CR 702.80. Whether `facts`, those of a source, or an effect make its damage wither.
    pub(crate) fn withers(&self, facts: &crate::keywords::KeywordFacts) -> bool {
        self.all_wither || facts.wither
    }

    pub(crate) fn damage_counters_deferred(&self) -> bool {
        self.damage_counters_deferred
    }

    /// From now on a life total, a number of counters and marked damage stay at the end of the
    /// 64-bit range instead of failing with `Overflow` (docs/DECISIONS.md "#412", point 11).
    pub(crate) fn saturate(&mut self) {
        self.saturates = true;
    }

    /// Whether a number stayed at the end of its range since the last call.
    pub(crate) fn take_saturated(&mut self) -> bool {
        std::mem::take(&mut self.saturated)
    }

    /// `a + b`, or the end of the range it leaves if this state saturates.
    pub(super) fn sum(&mut self, a: i64, b: i64) -> Option<i64> {
        let sum = a.checked_add(b);
        if sum.is_none() && self.saturates {
            self.saturated = true;
            return Some(a.saturating_add(b));
        }
        sum
    }

    /// An empty event state: no markers, no log, no history, no phase or step.
    #[must_use]
    pub fn new() -> EventState {
        EventState::default()
    }

    /// The object markers.
    #[must_use]
    pub fn markers(&self) -> &ObjectMarkers {
        &self.markers
    }

    /// Write access to the object markers (only [`ObjectMarkers::clear_all_damage`] is public).
    pub fn markers_mut(&mut self) -> &mut ObjectMarkers {
        &mut self.markers
    }

    /// The executed-event log.
    #[must_use]
    pub fn log(&self) -> &EventLog {
        &self.log
    }

    /// The history ledger.
    #[must_use]
    pub fn history(&self) -> &History {
        &self.history
    }

    /// The other new objects of the melded or merged permanent that became `id` (CR 731.3a).
    pub(crate) fn other_cards(&self, id: ObjectId) -> &[ObjectId] {
        self.other_cards.get(&id).map_or(&[], Vec::as_slice)
    }

    pub(super) fn add_other_card(&mut self, id: ObjectId, other: ObjectId) {
        let cards = Arc::make_mut(&mut self.other_cards);
        cards.entry(id).or_default().push(other);
    }

    /// Write access to the history ledger (for [`History::record_spell_cast`]).
    pub fn history_mut(&mut self) -> &mut History {
        &mut self.history
    }

    /// The current phase, if one has begun this turn.
    #[must_use]
    pub fn phase(&self) -> Option<Phase> {
        self.phase
    }

    /// The current step, if one has begun in the current phase.
    #[must_use]
    pub fn step(&self) -> Option<Step> {
        self.step
    }

    /// The players who attempted to draw from an empty library since the last
    /// [`EventState::take_empty_library_draws`], ascending, without duplicates (the CR 704.5b
    /// input; CR 121.4).
    #[must_use]
    pub fn empty_library_draws(&self) -> Vec<PlayerId> {
        self.empty_library_draws.iter().copied().collect()
    }

    /// Returns [`EventState::empty_library_draws`] and clears it (for the state-based action
    /// check, CR 704.5b).
    pub fn take_empty_library_draws(&mut self) -> Vec<PlayerId> {
        let players = self.empty_library_draws();
        if !players.is_empty() {
            self.empty_library_draws = Arc::new(BTreeSet::new());
        }
        players
    }

    /// REQ-API-004. Replaces the object ids on both sides of every zone change in the first `end`
    /// batches: `id` gets the id of one side with its zone.
    pub(crate) fn relabel_moves(
        &mut self,
        end: usize,
        mut id: impl FnMut(crate::zones::ZoneId, ObjectId) -> ObjectId,
    ) {
        // The other cards of a permanent would show which hidden cards moved with it.
        let batches = self.log.batches();
        let old: Vec<_> = batches
            .iter()
            .take(end)
            .flat_map(|batch| &batch.events)
            .filter_map(|event| match event.outcome {
                super::Outcome::ZoneChange(m) if self.other_cards.contains_key(&m.new) => {
                    Some(m.new)
                }
                _ => None,
            })
            .collect();
        for id in old {
            Arc::make_mut(&mut self.other_cards).remove(&id);
        }
        self.log = self.log.mapped(end, |batch| {
            for event in &mut batch.events {
                let super::Outcome::ZoneChange(moved) = &mut event.outcome else {
                    continue;
                };
                let same = moved.old == moved.new;
                moved.old = id(moved.from, moved.old);
                moved.new = if same {
                    moved.old
                } else {
                    id(moved.to, moved.new)
                };
                event.instance.rename_moved(moved.old);
            }
        });
    }

    pub(super) fn log_mut(&mut self) -> &mut EventLog {
        &mut self.log
    }

    pub(super) fn set_phase(&mut self, phase: Option<Phase>) {
        self.phase = phase;
    }

    pub(super) fn set_step(&mut self, step: Option<Step>) {
        self.step = step;
    }

    pub(super) fn flag_empty_library_draw(&mut self, player: PlayerId) {
        Arc::make_mut(&mut self.empty_library_draws).insert(player);
    }
}

impl CanonicalEncode for EventState {
    /// The markers, the log, the history, the `Option` phase, the `Option` step and the
    /// empty-library-draw player set, in that order (REQ-NFR-006).
    fn encode_canonical(&self, out: &mut Vec<u8>) {
        self.markers.encode_canonical(out);
        self.log.encode_canonical(out);
        self.history.encode_canonical(out);
        self.phase.encode_canonical(out);
        self.step.encode_canonical(out);
        self.empty_library_draws.encode_canonical(out);
        if !self.other_cards.is_empty() {
            out.extend_from_slice(b"other-cards");
            self.other_cards.encode_canonical(out);
        }
    }
}

// Copy constructors live alongside the event state so callers do not have to
// synchronise two tables or recover a marker after a failed creation.
impl super::EventContext<'_> {
    /// CR 707.10: create the stack object and mark its independent stand-in.
    ///
    /// # Errors
    /// Returns the zone error without creating a marker if allocation fails.
    pub fn create_spell_copy(
        &mut self,
        card: CardId,
        controller: PlayerId,
    ) -> Result<ObjectId, super::EventError> {
        let id = self.zones.create_object(
            self.ids,
            card,
            controller,
            MoveRequest::new(ZoneKind::Stack),
        )?;
        self.events.markers_mut().mark_spell_copy(card);
        Ok(id)
    }

    /// CR 707.12: create a card copy in the specified zone, or, under CR 723.3c,
    /// in exile for the indicated prepared permanent.
    ///
    /// # Errors
    /// Returns the zone error without changing the markers on failure.
    pub fn create_card_copy(
        &mut self,
        card: CardId,
        owner: PlayerId,
        zone: ZoneKind,
        prepared: Option<ObjectId>,
    ) -> Result<ObjectId, super::EventError> {
        let to = if prepared.is_some() {
            ZoneKind::Exile
        } else {
            zone
        };
        let id = self
            .zones
            .create_object(self.ids, card, owner, MoveRequest::new(to))?;
        if let Some(source) = prepared {
            self.events
                .markers_mut()
                .mark_prepared_copy(card, id, source);
        } else {
            self.events.markers_mut().mark_card_copy(card);
        }
        Ok(id)
    }
}
