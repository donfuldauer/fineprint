// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Delayed triggered abilities (REQ-EVENT-002, CR 603.7, SRS 8.2 item 5) and reflexive
//! triggered abilities (CR 603.12).

use std::collections::BTreeMap;

use fineprint_base::encode::CanonicalEncode;
use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_dsl::ability::{ActivationLimit, TriggeredAbilityAST};

use super::detect::{TriggerEnv, TriggerRegistration, WaitingTrigger};
use super::event::EventField;
use super::lookback::StateView;
use super::place::{PendingTrigger, TriggerOrigin};

/// The identifier of one delayed triggered ability within one [`DelayedTriggers`]
/// (REQ-EVENT-002): `0, 1, 2, …` in registration order, never reused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DelayedTriggerId(u64);

impl DelayedTriggerId {
    /// The raw number.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }

    /// The ability id its registration carries: `delayed#<n>`.
    fn ability_id(self) -> String {
        format!("{DELAYED_PREFIX}{}", self.0)
    }
}

const DELAYED_PREFIX: &str = "delayed#";

/// One registered delayed triggered ability.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Delayed {
    source: ObjectId,
    controller: PlayerId,
    ability: TriggeredAbilityAST,
    captured: BTreeMap<String, EventField>,
    one_shot: bool,
    /// The trigger-limit counters of this instance (CR 603.2h), counted by
    /// [`DelayedTriggers::take_triggered`] and [`DelayedTriggers::fire`], each only after the
    /// intervening "if" passed (CR 603.4); one shared counter per registration.
    counts: LimitCounts,
}

crate::rename::rename_ids!(Delayed { source, captured } keep { controller, ability, one_shot, counts });

/// The trigger-limit counters of one delayed triggered ability (CR 603.2h).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct LimitCounts {
    /// The turn `this_turn` was last counted for; `None` before the first triggering.
    turn: Option<u64>,
    /// Triggerings during `turn`.
    this_turn: u32,
    /// Triggerings this game.
    this_game: u32,
}

impl LimitCounts {
    /// Counts one triggering in `turn` if `limit` allows it (CR 603.2h); false, with nothing
    /// counted, if the limit is reached.
    fn try_count(&mut self, limit: &ActivationLimit, turn: u64) -> bool {
        let this_turn = if self.turn == Some(turn) {
            self.this_turn
        } else {
            0
        };
        if limit.per_turn.is_some_and(|n| this_turn >= n)
            || limit.per_game.is_some_and(|n| self.this_game >= n)
        {
            return false;
        }
        self.turn = Some(turn);
        self.this_turn = this_turn.saturating_add(1);
        self.this_game = self.this_game.saturating_add(1);
        true
    }
}

/// The registered delayed triggered abilities (REQ-EVENT-002, CR 603.7).
///
/// A delayed triggered ability is created by an effect (CR 603.7a) and captures its bindings
/// when it is created (SRS 8.2 item 5). It does not trigger before it is registered
/// (CR 603.7a). It persists if its source leaves its zone: the CR is silent, so this is a
/// recorded decision (docs/DECISIONS.md, "#31 FP-030 — Inferences and choices").
///
/// A registration's trigger limit (CR 603.2h) is enforced, with one counter per registration,
/// by both [`DelayedTriggers::take_triggered`] and [`DelayedTriggers::fire`] (which take the
/// current turn). Both check the stored intervening "if" first (CR 603.4) and count the limit
/// only if it held.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DelayedTriggers {
    entries: BTreeMap<u64, Delayed>,
    next: u64,
}

crate::rename::rename_ids!(DelayedTriggers { entries } keep { next });

/// A registered delayed triggered ability as stored, without its registration number
/// (REQ-LOOP-001, REQ-EVENT-002).
pub(crate) struct DelayedEntry<'a> {
    pub(crate) source: ObjectId,
    pub(crate) controller: PlayerId,
    /// With its intervening "if" and its limit.
    pub(crate) ability: &'a TriggeredAbilityAST,
    pub(crate) captured: &'a BTreeMap<String, EventField>,
    /// It has no stated duration, so it triggers only once (CR 603.7b).
    pub(crate) one_shot: bool,
    /// The triggerings counted for its limit, this turn and this game.
    pub(crate) uses: (u32, u32),
}

fineprint_base::impl_canonical_struct!(LimitCounts {
    turn,
    this_turn,
    this_game
});

impl CanonicalEncode for Delayed {
    /// The fields in declaration order; the ability as a DSL value.
    fn encode_canonical(&self, out: &mut Vec<u8>) {
        self.source.encode_canonical(out);
        self.controller.encode_canonical(out);
        crate::layers::put_typed(out, &self.ability);
        self.captured.encode_canonical(out);
        self.one_shot.encode_canonical(out);
        self.counts.encode_canonical(out);
    }
}

impl CanonicalEncode for DelayedTriggers {
    /// The registrations by id (REQ-NFR-006).
    fn encode_canonical(&self, out: &mut Vec<u8>) {
        self.entries.encode_canonical(out);
    }
}

// A dot cannot occur in a DSL capture name. Carry the lifetime with
// other creation-time facts so it survives suspension and replay and
// contributes to loop equivalence only for turn-limited registrations.
pub(crate) const TURN_SCOPE: &str = "$timing.thisTurn";

/// The player whose turn ends the lifetime, if it isn't the controller.
pub(crate) const TURN_PLAYER: &str = "$timing.player";

/// The turn in which it was created, if nothing in that turn triggers it.
pub(crate) const AFTER_TURN: &str = "$timing.after";

/// Marks one that is gone after a stated number of uses.
pub(crate) const LIMITED_USES: &str = "$timing.uses";

/// The first registration of one ability with several trigger events (CR 603.7b). As it is
/// registered, the value is how many registrations came before it for the same ability.
pub(crate) const ONE_OF: &str = "$timing.oneOf";

/// Marks a boon of its controller (docs/EXT-DIGITAL.md).
pub(crate) const BOON: &str = "$timing.boon";

impl Delayed {
    /// Whether it still waits for a later turn than `turn`.
    fn sleeps(&self, turn: u64) -> bool {
        use fineprint_dsl::ability::FilterValue as F;
        matches!(self.captured.get(AFTER_TURN), Some(EventField::Value(F::Int(made)))
            if u64::try_from(*made).is_ok_and(|made| turn <= made))
    }
    /// The ability with several trigger events that this is a part of.
    fn part_of(&self) -> Option<&EventField> {
        self.captured.get(ONE_OF)
    }
    /// Whether every use of a limited number is spent, so that it can never trigger again.
    fn spent(&self) -> bool {
        self.captured.contains_key(LIMITED_USES)
            && self
                .ability
                .limit
                .and_then(|limit| limit.per_game)
                .is_some_and(|n| self.counts.this_game >= n)
    }
}

impl DelayedTriggers {
    /// How many boons `player` has.
    pub(crate) fn boons(&self, player: PlayerId) -> i64 {
        let boons = self
            .entries
            .values()
            .filter(|d| d.controller == player && d.captured.contains_key(BOON));
        i64::try_from(boons.count()).unwrap_or(i64::MAX)
    }
    /// CR 603.7b. Only registrations expire, never queued triggers.
    pub(crate) fn expire_turn(&mut self) {
        self.entries.retain(|_, d| {
            use fineprint_dsl::ability::FilterValue as F;
            match d.captured.get(TURN_SCOPE) {
                Some(EventField::Value(F::Bool(true))) => false,
                Some(EventField::Value(F::Name(kind))) => kind != "UNTIL_END_OF_TURN",
                _ => true,
            }
        });
    }

    /// A duration ends detection, never an ability already in the queue.
    /// The host reports actual turn starts for every active teammate. For
    /// the end of the controller's next turn, arm the cleanup boundary
    /// only once that next turn begins (CR 603.7b, 514.2).
    pub(crate) fn expire_at(&mut self, event: &crate::effects::TurnEvent) {
        use crate::effects::TurnEvent as T;
        use fineprint_dsl::ability::FilterValue as F;
        self.entries.retain(|_, d| {
            let holder = match d.captured.get(TURN_PLAYER) {
                Some(EventField::Player(player)) => *player,
                _ => d.controller,
            };
            let Some(EventField::Value(boundary)) = d.captured.get_mut(TURN_SCOPE) else {
                return true;
            };
            match (boundary, event) {
                (F::Bool(true), T::PlayerCleanup { .. } | T::CleanupStep) => false,
                (F::Name(kind), T::CombatPhaseEnds) => kind != "UNTIL_END_OF_COMBAT",
                (F::Name(kind), T::PlayerCleanup { .. } | T::CleanupStep) => {
                    kind != "UNTIL_END_OF_TURN"
                }
                (F::Name(kind), T::TurnBegins { player, .. }) if *player == holder => {
                    if kind == "UNTIL_END_OF_YOUR_NEXT_TURN" || kind == "UNTIL_END_OF_NEXT_TURN_OF"
                    {
                        *kind = "UNTIL_END_OF_TURN".into();
                    }
                    kind != "UNTIL_YOUR_NEXT_TURN"
                }
                _ => true,
            }
        });
    }

    /// No delayed trigger.
    #[must_use]
    pub fn new() -> DelayedTriggers {
        DelayedTriggers::default()
    }

    /// Registers a delayed triggered ability with the bindings `captured` now (REQ-EVENT-002,
    /// CR 603.7, CR 603.7a).
    ///
    /// The **caller** supplies `source` and `controller` per CR 603.7d-g: created by a spell,
    /// the source is that spell and the controller the player who controlled it as it resolved
    /// (CR 603.7d); by an activated or triggered ability, the source is that ability's source
    /// and the controller the player who controlled that ability as it resolved (CR 603.7e);
    /// through a replacement effect of a static ability, the object with that static ability
    /// and its controller when the replacement effect was applied (CR 603.7f); after an action a
    /// static ability allowed, the object with that ability and its controller when the action
    /// was taken (CR 603.7g). `one_shot` is true iff the ability has **no** stated duration: it
    /// then triggers only once, the next time its trigger event occurs (CR 603.7b).
    pub fn register(
        &mut self,
        source: ObjectId,
        controller: PlayerId,
        ability: TriggeredAbilityAST,
        mut captured: BTreeMap<String, EventField>,
        one_shot: bool,
    ) -> DelayedTriggerId {
        let id = self.next;
        if let Some(EventField::Value(fineprint_dsl::ability::FilterValue::Int(n))) =
            captured.get_mut(ONE_OF)
        {
            *n = i64::try_from(id).unwrap_or(i64::MAX).saturating_sub(*n);
        }
        self.next = self.next.saturating_add(1);
        self.entries.insert(
            id,
            Delayed {
                source,
                controller,
                ability,
                captured,
                one_shot,
                counts: LimitCounts::default(),
            },
        );
        DelayedTriggerId(id)
    }

    /// The registrations for [`TriggerEnv::registrations`](super::TriggerEnv::registrations),
    /// ordered by id: each with its stored source, controller and ability, the ability id
    /// replaced by `delayed#<n>` so every delayed instance is distinct (docs/DECISIONS.md,
    /// "#30 FP-029 CR round 1" item 1).
    ///
    /// Each listed ability has its intervening "if" and its trigger limit removed
    /// (`intervening_if` and `limit` are `None`). [`detect`](super::detect) checks an
    /// intervening "if" with the event's bindings only, but a delayed trigger's condition must
    /// see the bindings it captured when it was created (CR 603.4, CR 603.7).
    /// [`DelayedTriggers::take_triggered`] and [`DelayedTriggers::fire`] check the stored
    /// condition instead, with the captured bindings applied, and only then the stored limit
    /// (CR 603.2h), so that an event
    /// that fails the condition neither uses up the limit nor suppresses a later event that
    /// passes it. Detect therefore never keeps limit counters in Memory for a delayed ability.
    #[must_use]
    pub fn registrations(&self) -> Vec<TriggerRegistration> {
        self.entries
            .iter()
            .map(|(&id, d)| registration(id, d, false))
            .collect()
    }

    /// The stored abilities in registration order, with the uses counted as of turn `turn`.
    pub(crate) fn entries(&self, turn: u64) -> impl Iterator<Item = DelayedEntry<'_>> {
        self.entries.values().map(move |d| DelayedEntry {
            source: d.source,
            controller: d.controller,
            ability: &d.ability,
            captured: &d.captured,
            one_shot: d.one_shot,
            uses: (
                if d.counts.turn == Some(turn) {
                    d.counts.this_turn
                } else {
                    0
                },
                d.counts.this_game,
            ),
        })
    }

    /// The registered delayed trigger a `(source, ability id)` pair names, if any.
    fn lookup(&self, source: ObjectId, ability_id: &str) -> Option<u64> {
        let n: u64 = ability_id.strip_prefix(DELAYED_PREFIX)?.parse().ok()?;
        if DelayedTriggerId(n).ability_id() != ability_id {
            return None;
        }
        self.entries
            .get(&n)
            .filter(|d| d.source == source)
            .map(|_| n)
    }

    /// The bindings captured by the delayed trigger a `(source, ability id)` pair names, for
    /// matching its trigger event (CR 603.7c).
    pub(crate) fn captured(
        &self,
        source: ObjectId,
        ability_id: &str,
    ) -> Option<&BTreeMap<String, EventField>> {
        let id = self.lookup(source, ability_id)?;
        self.entries.get(&id).map(|d| &d.captured)
    }

    /// The pending triggers of the delayed abilities among `waiting` (REQ-EVENT-002, CR 603.4,
    /// CR 603.7, CR 603.7b), in input order.
    ///
    /// Each element whose (source, ability id) is a delayed registration is considered with
    /// the event bindings overlaid by the captured bindings (the captured value wins on a name
    /// clash; [`BATCH_PLAYER`](super::BATCH_PLAYER) can't be captured, so it is always the
    /// event's). If the stored ability has an intervening "if", it is checked here with
    /// [`TriggerEnv::condition_holds`] and those overlaid bindings, in the view detection used
    /// for that element ([`StateView::PreEvent`] if `look_back` is set, else
    /// [`StateView::PostEvent`]), for a registration whose ability id is `delayed#<n>` (as in
    /// [`DelayedTriggers::registrations`], which leaves the condition to this method). A false
    /// condition drops the element: it does not trigger (CR 603.4), and nothing is counted.
    ///
    /// Then, if the stored ability has a `limit`, the element is checked against this
    /// registration's own counters for `turn`, the turn number the limit counters are kept for
    /// (the same value the caller passes to [`detect`](super::detect)): it is dropped if the
    /// per-turn or per-game count has reached the limit, otherwise counted (CR 603.2h). The
    /// limit is enforced here, after the condition, rather than by detect, so that an element
    /// that fails its condition neither consumes the limit nor suppresses a later passing
    /// element. Elements are counted in input order. A dropped element does not consume a
    /// one-shot registration.
    ///
    /// Each remaining element yields a [`PendingTrigger`] with origin
    /// [`TriggerOrigin::Delayed`], the `delayed#<n>` ability id, the overlaid bindings, and
    /// option, targets and modes as [`PendingTrigger::from_waiting`]. A one-shot registration
    /// yields at most one pending trigger, holding the passing occurrences for its controller to
    /// choose before placement (CR 603.7b); the groups of a `batchBy: "PLAYER"` matcher are such
    /// occurrences, one per affected player. A dropped element does not consume it. A registration with a stated duration yields one per passing element and
    /// stays. Other elements are ignored.
    pub fn take_triggered<E: TriggerEnv + ?Sized>(
        &mut self,
        env: &E,
        turn: u64,
        waiting: &[WaitingTrigger],
    ) -> Vec<PendingTrigger> {
        let mut fired_once: BTreeMap<u64, usize> = BTreeMap::new();
        let mut out: Vec<PendingTrigger> = Vec::new();
        for w in waiting {
            let Some(n) = self.lookup(w.source, &w.ability_id) else {
                continue;
            };
            let Some(d) = self.entries.get(&n).filter(|d| !d.sleeps(turn)) else {
                continue;
            };
            let mut bindings = w.bindings.clone();
            for (name, value) in &d.captured {
                bindings.insert(name.clone(), value.clone());
            }
            // CR 603.4: the intervening "if" is checked when the trigger event occurs, here
            // with the captured bindings (CR 603.7).
            let view = if w.look_back.is_some() {
                StateView::PreEvent
            } else {
                StateView::PostEvent
            };
            if !condition_ok(env, view, n, d, &bindings) {
                continue;
            }
            // CR 603.7b. Another of its events has already triggered it.
            if d.one_shot
                && d.part_of().is_some()
                && fired_once.keys().any(|k| {
                    *k != n
                        && self
                            .entries
                            .get(k)
                            .is_some_and(|o| o.part_of() == d.part_of())
                })
            {
                continue;
            }
            // CR 603.7b: alternatives of a single triggering spend no extra limit.
            if let Some(&index) = fired_once.get(&n) {
                out[index].occurrences.push(bindings);
                continue;
            }
            // CR 603.2h: the trigger limit, counted only for an element whose condition held.
            if let Some(limit) = d.ability.limit
                && let Some(entry) = self.entries.get_mut(&n)
                && !entry.counts.try_count(&limit, turn)
            {
                continue;
            }
            let Some(d) = self.entries.get(&n) else {
                continue;
            };
            if d.one_shot {
                fired_once.insert(n, out.len());
            }
            let mut pending =
                PendingTrigger::from_waiting(w.clone(), &d.ability, TriggerOrigin::Delayed);
            pending.controller = d.controller;
            pending.bindings = bindings;
            out.push(pending);
        }
        for n in fired_once.into_keys() {
            let gone = self.entries.remove(&n);
            if let Some(whole) = gone.as_ref().and_then(Delayed::part_of) {
                self.entries.retain(|_, d| d.part_of() != Some(whole));
            }
        }
        self.entries.retain(|_, d| !d.spent());
        out
    }

    /// Fires the delayed trigger `id` directly (a phase or step delayed trigger; the turn unit
    /// calls it when the step begins), with its captured bindings. `None` if `id` is unknown.
    ///
    /// If the stored ability has an intervening "if", it is evaluated here first (CR 603.4) with
    /// [`TriggerEnv::condition_holds`], the captured bindings as the only bindings and
    /// [`StateView::PostEvent`] (there is no event), for a registration whose ability id is
    /// `delayed#<n>`. A false condition gives `None`, counts nothing and leaves a one-shot
    /// registered (CR 603.7b).
    ///
    /// Then `turn`, the current turn number (the same value the caller passes to
    /// [`detect`](super::detect) and [`DelayedTriggers::take_triggered`]), is used: if the stored
    /// ability has a `limit`, it is checked and counted against this registration's own
    /// counters, the same ones [`DelayedTriggers::take_triggered`] uses (CR 603.2h): if the
    /// per-turn or per-game count has reached the limit, the result is `None`, nothing is
    /// counted and a one-shot stays registered (a dropped firing does not consume it). The
    /// condition comes before the limit, so a false occurrence does not use the limit up. A
    /// registration with neither is never dropped and `env` is not consulted. A one-shot
    /// trigger that fires is removed (CR 603.7b).
    pub fn fire<E: TriggerEnv + ?Sized>(
        &mut self,
        env: &E,
        turn: u64,
        id: DelayedTriggerId,
    ) -> Option<PendingTrigger> {
        let d = self.entries.get(&id.0).filter(|d| !d.sleeps(turn))?;
        if !condition_ok(env, StateView::PostEvent, id.0, d, &d.captured) {
            return None;
        }
        let d = self.entries.get_mut(&id.0)?;
        if let Some(limit) = d.ability.limit
            && !d.counts.try_count(&limit, turn)
        {
            return None;
        }
        let d = &*d;
        let pending = PendingTrigger::new(
            TriggerOrigin::Delayed,
            d.controller,
            Some(d.source),
            id.ability_id(),
            d.captured.clone(),
            &d.ability,
        );
        if d.one_shot || d.spent() {
            self.entries.remove(&id.0);
        }
        Some(pending)
    }

    /// Removes the delayed trigger `id`; true iff it was registered.
    pub fn cancel(&mut self, id: DelayedTriggerId) -> bool {
        self.entries.remove(&id.0).is_some()
    }

    /// Removes the delayed trigger with this raw number, if it is registered.
    pub(crate) fn cancel_number(&mut self, id: u64) {
        self.entries.remove(&id);
    }

    /// Removes the one-shot delayed triggers that wait for an event of `kind`; true iff any was
    /// registered.
    pub(crate) fn cancel_waiting_for(&mut self, kind: fineprint_dsl::ability::EventKind) -> bool {
        let before = self.entries.len();
        self.entries.retain(|_, d| {
            let waits = matches!(&d.ability.trigger,
                fineprint_dsl::ability::Trigger::Event(event) if event.kind == kind);
            !(d.one_shot && waits)
        });
        self.entries.len() != before
    }

    /// Whether the delayed trigger with this raw number is registered.
    pub(crate) fn holds(&self, id: u64) -> bool {
        self.entries.contains_key(&id)
    }

    /// The raw number of the last trigger that is registered.
    pub(crate) fn newest(&self) -> Option<u64> {
        self.entries.last_key_value().map(|(id, _)| *id)
    }

    /// Removes the delayed triggers `player` controls, who left the game (CR 800.4d).
    pub(crate) fn player_left(&mut self, player: PlayerId) {
        self.entries.retain(|_, d| d.controller != player);
    }

    /// The number of registered delayed triggers.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether no delayed trigger is registered.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Whether delayed trigger `n`'s stored intervening "if" holds (CR 603.4) for `bindings` in
/// `view`; true if it has none (then `env` is not consulted). Shared by
/// [`DelayedTriggers::take_triggered`] and [`DelayedTriggers::fire`], which both evaluate it
/// before the limit (CR 603.2h).
fn condition_ok<E: TriggerEnv + ?Sized>(
    env: &E,
    view: StateView,
    n: u64,
    d: &Delayed,
    bindings: &BTreeMap<String, EventField>,
) -> bool {
    match &d.ability.intervening_if {
        Some(pred) => env.condition_holds(view, &registration(n, d, true), pred, bindings),
        None => true,
    }
}

/// The registration of delayed trigger `id`: its stored source, controller and ability with the
/// ability id `delayed#<n>`; the intervening "if" kept iff `keep_condition`
/// ([`condition_ok`] keeps it; [`DelayedTriggers::registrations`] does not). The `limit` is
/// always removed: [`DelayedTriggers::take_triggered`] and [`DelayedTriggers::fire`] enforce it
/// (CR 603.2h).
fn registration(id: u64, d: &Delayed, keep_condition: bool) -> TriggerRegistration {
    let mut ability = d.ability.clone();
    ability.base.ability_id = DelayedTriggerId(id).ability_id();
    ability.limit = None;
    if !keep_condition {
        ability.intervening_if = None;
    }
    TriggerRegistration {
        source: d.source,
        controller: d.controller,
        ability,
    }
}

/// The reflexive triggers of one resolution (REQ-EVENT-002, CR 603.12, CR 603.12a).
///
/// `occurrences` is how many times the trigger event occurred earlier during the resolution of
/// the spell or ability that created the reflexive ability. It triggers once per occurrence
/// (CR 603.12a), or at most once if `repeated_payment` (a cost paid one or more times,
/// CR 603.12a). Each pending trigger has origin [`TriggerOrigin::Reflexive`], the ability's own
/// id and `bindings`; `source` and `controller` follow CR 603.7d-e as for a delayed trigger
/// (CR 603.12). Zero occurrences yield nothing.
#[must_use]
pub fn reflexive_triggers(
    source: ObjectId,
    controller: PlayerId,
    ability: &TriggeredAbilityAST,
    bindings: BTreeMap<String, EventField>,
    occurrences: u32,
    repeated_payment: bool,
) -> Vec<PendingTrigger> {
    let count = if repeated_payment {
        occurrences.min(1)
    } else {
        occurrences
    };
    (0..count)
        .map(|_| {
            PendingTrigger::new(
                TriggerOrigin::Reflexive,
                controller,
                Some(source),
                ability.base.ability_id.clone(),
                bindings.clone(),
                ability,
            )
        })
        .collect()
}
