// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Writes the [`crate::interp::Chronicle`] of the match (REQ-DSL-003, REQ-EVENT-002), and refuses
//! event filters that nothing would ever fulfil (REQ-ING-008).
use super::*;
use crate::effects::VoteChoice;
use crate::events::GameEvent;
use crate::triggers::{EventField, TriggerEvent};
use fineprint_dsl::ability::{EventKind, EventMatcher, FilterValue, RuleKind};
use std::collections::BTreeSet;

/// The filter for the first such event of an object in a turn.
pub(super) const FIRST_THIS_TURN: &str = "firstThisTurn";

/// The start of the memory key for a completed dungeon, before its name.
const COMPLETED: &str = "controller.completedDungeon.";

/// What is counted for each player, with the memory key. One that doesn't end in `ThisTurn` counts
/// over the whole match.
const DEEDS: [(EventKind, &str); 4] = [
    (EventKind::Cast, "controller.spellsCastThisGame"),
    (EventKind::Cycled, "controller.cyclesThisTurn"),
    (EventKind::Explore, "controller.exploresThisTurn"),
    (
        EventKind::Activated,
        "controller.loyaltyActivationsThisTurn",
    ),
];

fn truth(b: bool) -> EventField {
    EventField::Value(FilterValue::Bool(b))
}

impl World {
    /// Whether a card of the match has one of `keys` in an ability.
    fn asks_for(&self, keys: &[&str]) -> bool {
        let quoted: Vec<String> = keys.iter().map(|key| format!("\"{key}\"")).collect();
        self.uses_text(&quoted.iter().map(String::as_str).collect::<Vec<_>>())
    }

    /// CR 608.2i. The turn ends: keep the attacks of its players for their next turn.
    pub(super) fn end_chronicle_turn(&mut self) {
        self.play.chronicle.begin_turn();
        if !self.asks_for(&["attackedLastTurn", "ATTACKED_LAST_TURN"]) {
            return;
        }
        let Some(active) = self.game.turn().active_player() else {
            return;
        };
        let team: Vec<_> = crate::format::paired::members(&self.game, active).collect();
        for p in team {
            let attacks: crate::interp::Attacks = self
                .play
                .attack_history
                .iter()
                .filter(|(_, by, _)| *by == p)
                .map(|(id, _, to)| (*id, *to))
                .collect();
            if attacks.is_empty() {
                self.play.chronicle.attacks.remove(&p);
            } else {
                self.play.chronicle.attacks.insert(p, attacks);
            }
        }
    }

    /// CR 500.9. Counts the upkeep and end steps of the turn as they begin.
    pub(super) fn count_step(&mut self, step: crate::events::Step) {
        use crate::events::Step;
        let end = step == Step::End;
        if (end || step == Step::Upkeep) && self.asks_for(&["turn.firstUpkeep", "turn.firstEnd"]) {
            let n = self.play.chronicle.steps.entry(end).or_default();
            *n = n.saturating_add(1);
        }
    }

    /// CR 120.1. The sources of the damage in the log from `cursor` on.
    pub(super) fn record_dealt_damage(&mut self, cursor: usize) {
        let batches = self.events.log().batches().iter().skip(cursor);
        let dealt: Vec<(ObjectId, bool)> = batches
            .flat_map(|batch| &batch.events)
            .filter_map(|record| match *record.instance.event() {
                GameEvent::Damage {
                    source: Some(id),
                    amount,
                    combat,
                    ..
                } if amount > 0 => Some((id, combat)),
                _ => None,
            })
            .collect();
        if !dealt.is_empty() && self.asks_for(&["dealtDamage", "dealtCombatDamage"]) {
            self.play.chronicle.dealt.extend(dealt);
        }
    }

    /// CR 122.6. Records the counters that `event` put on an object, and says whether they are the
    /// first of the turn. `true` if a record was made.
    pub(super) fn record_counters(&mut self, event: &mut TriggerEvent) -> bool {
        if !event.kinds.contains(&EventKind::CountersPut)
            || !self.asks_for(&["COUNTERS_PUT_THIS_TURN", FIRST_THIS_TURN])
        {
            return false;
        }
        let Some(id) = event.subject_post else {
            return false;
        };
        let (
            Some(EventField::Value(FilterValue::Name(kind))),
            Some(EventField::Value(FilterValue::Int(amount))),
        ) = (event.fields.get("kind"), event.fields.get("amount"))
        else {
            return false;
        };
        if *amount <= 0 {
            return false;
        }
        let by = match event.fields.get("byPlayer") {
            Some(EventField::Player(p)) => Some(*p),
            _ => None,
        };
        let record = &mut self.play.chronicle;
        let first = record.counters_on(id, None, None) == 0;
        let first_of_kind = record.counters_on(id, Some(kind), None) == 0;
        let n = record.counters.entry((id, kind.clone(), by)).or_default();
        *n = n.saturating_add(*amount);
        event.fields.insert(FIRST_THIS_TURN.into(), truth(first));
        event
            .fields
            .insert("firstOfKindThisTurn".into(), truth(first_of_kind));
        true
    }

    /// CR 502.3, 508.1f. Who tapped the permanent of `event`, and whether it was to attack.
    pub(super) fn note_who_tapped(&self, event: &mut TriggerEvent) {
        if !event.kinds.contains(&EventKind::Tapped) {
            return;
        }
        let hooks = &self.play.hooks;
        let declaring = hooks.tap_actor.is_some_and(|(_, declaring)| declaring);
        event
            .fields
            .insert("declaringAttack".into(), truth(declaring));
        let actor = hooks.tap_actor.map(|(p, _)| p);
        if let Some(p) = actor.or_else(|| Some(hooks.current.as_ref()?.controller)) {
            event
                .fields
                .insert("byPlayer".into(), EventField::Player(p));
        }
    }

    /// CR 701.26. Adds to `event` whether its permanent becomes tapped for the first time this turn.
    pub(super) fn first_tap(&mut self, event: &mut TriggerEvent) {
        if event.kinds.contains(&EventKind::Tapped)
            && let Some(id) = event.subject_post
            && self.uses_turn_fact(FIRST_THIS_TURN)
        {
            let first = self.play.chronicle.tapped.insert(id);
            event.fields.insert(FIRST_THIS_TURN.into(), truth(first));
        }
    }

    /// CR 608.2i. Counts what the players did in `events`, for the memory keys that ask for it.
    pub(super) fn count_deeds(&mut self, events: &[TriggerEvent]) {
        for event in events {
            let Some(player) = event.subject_player else {
                continue;
            };
            for (kind, key) in DEEDS {
                let counts = event.kinds.contains(&kind)
                    && (kind != EventKind::Activated
                        || event.fields.get("loyalty") == Some(&truth(true)));
                if counts && self.uses_turn_fact(key) {
                    let record = &mut self.play.chronicle;
                    let all = if key.ends_with("ThisTurn") {
                        &mut record.deeds
                    } else {
                        &mut record.deeds_ever
                    };
                    let n = all.entry((player, key.to_owned())).or_default();
                    *n = n.saturating_add(1);
                }
            }
        }
    }

    /// CR 309.7. `player` has completed the dungeon `name`.
    pub(super) fn record_dungeon(&mut self, player: PlayerId, name: &str) {
        let key = format!("{COMPLETED}{name}");
        if self.uses_turn_fact(&key) {
            let n = self.play.chronicle.deeds_ever.entry((player, key));
            let n = n.or_default();
            *n = n.saturating_add(1);
        }
    }

    /// The number that [`World::count_deeds`] or [`World::record_dungeon`] keeps under `key`.
    pub(super) fn deed_count(&self, player: PlayerId, key: &str) -> Option<i64> {
        if !key.starts_with(COMPLETED) && DEEDS.iter().all(|(_, known)| *known != key) {
            return None;
        }
        let record = &self.play.chronicle;
        let at = (player, key.to_owned());
        let n = record.deeds.get(&at).or_else(|| record.deeds_ever.get(&at));
        Some(n.copied().unwrap_or(0))
    }

    /// CR 702.122, 702.171. `creatures` were tapped to crew or saddle `source`.
    pub(super) fn record_crew(
        &mut self,
        source: ObjectId,
        creatures: &[ObjectId],
    ) -> Result<(), Interrupt> {
        if !self.uses_turn_fact("CREWED_THIS_TURN") {
            return Ok(());
        }
        let pairs = creatures.iter().map(|&id| (source, id));
        self.play.chronicle.crewed.extend(pairs);
        self.refresh_counts()
    }

    /// Adds to `event` whether it is the first crew or saddle ability of `source` this turn.
    pub(super) fn first_crew(&mut self, source: ObjectId, event: TriggerEvent) -> TriggerEvent {
        if !self.uses_turn_fact(FIRST_THIS_TURN) {
            return event;
        }
        let first = self.play.chronicle.crews_resolved.insert(source);
        event.with_field(FIRST_THIS_TURN, truth(first))
    }

    /// CR 115.1. Adds to `event` whether `target` becomes a target for the first time this turn.
    pub(super) fn first_target(&mut self, target: ObjectId, event: &mut TriggerEvent) {
        if self.uses_turn_fact(FIRST_THIS_TURN) {
            let first = self.play.chronicle.targeted.insert(target);
            event.fields.insert(FIRST_THIS_TURN.into(), truth(first));
        }
    }

    /// CR 701.22, 701.25. `players` scried, or surveilled.
    pub(super) fn record_looks(
        &mut self,
        players: &[PlayerId],
        surveil: bool,
    ) -> Result<(), Interrupt> {
        if !self.uses_turn_fact("SCRIED_OR_SURVEILLED_THIS_TURN") {
            return Ok(());
        }
        for &p in players {
            let n = self.play.chronicle.looks.entry((p, surveil)).or_default();
            *n = n.saturating_add(1);
        }
        self.refresh_counts()
    }

    /// CR 702.140d. The permanent has mutated once more.
    pub(super) fn record_mutation(&mut self, object: ObjectId) {
        if self.uses_turn_fact("source.mutations") {
            let n = self.play.chronicle.mutations.entry(object).or_default();
            *n = n.saturating_add(1);
        }
    }

    /// CR 701.15b. Whether anybody goads the permanent, by a designation or by an effect that
    /// applies now. An effect whose own filters ask for goaded creatures doesn't count, since it
    /// can't be what makes them goaded.
    pub(super) fn goaded_by_anybody(&self, id: ObjectId) -> bool {
        if !crate::combat::AttackHost::goaded_by(self, id).is_empty() {
            return true;
        }
        self.live_rules().is_ok_and(|rules| {
            rules.entries(RuleKind::AttackRequirement).iter().any(|r| {
                let params = &r.modification.params;
                params.get("goaded").and_then(|v| v.as_bool()) == Some(true)
                    && !serde_json::to_string(params).is_ok_and(|text| text.contains("GOADED"))
                    && self.combat_selects(r, "attackers", id)
            })
        })
    }

    /// CR 701.38. One occurrence for each player as a vote ends, with the opponents who voted for
    /// a choice that the player voted for, and those who voted for another one.
    pub(super) fn detect_vote(
        &mut self,
        votes: &[(PlayerId, VoteChoice)],
    ) -> Result<(), Interrupt> {
        let players: Vec<_> = self
            .game
            .turn_order()
            .iter()
            .copied()
            .filter(|&p| !self.has_lost(p))
            .collect();
        let events: Vec<_> = players
            .into_iter()
            .map(|p| {
                let own: Vec<_> = votes.iter().filter(|(v, _)| *v == p).collect();
                let (mut same, mut other) = (BTreeSet::new(), BTreeSet::new());
                for (voter, vote) in votes {
                    if crate::interp::InterpEnv::opponents(self, p, *voter) {
                        let agrees = own.iter().any(|(_, mine)| mine == vote);
                        if agrees { &mut same } else { &mut other }.insert(*voter);
                    }
                }
                TriggerEvent::new(vec![EventKind::Voted])
                    .with_player(p)
                    .with_field("sameVote", EventField::Players(same.into_iter().collect()))
                    .with_field(
                        "otherVote",
                        EventField::Players(other.into_iter().collect()),
                    )
            })
            .collect();
        self.detect_events(&events)
    }

    /// The permanents whose abilities left the stack since it held `before`.
    pub(super) fn countered_sources(&self, before: &[(ObjectId, ObjectId)]) -> Vec<ObjectId> {
        let gone = before
            .iter()
            .filter(|(id, _)| self.play.stack.iter().all(|e| e.id != *id))
            .map(|(_, source)| *source)
            .filter(|source| {
                self.permanents
                    .get(*source)
                    .is_some_and(|p| !p.status().phased_out)
            });
        gone.collect::<BTreeSet<_>>().into_iter().collect()
    }

    /// The abilities on the stack that have a source, with it.
    pub(super) fn ability_sources(&self) -> Vec<(ObjectId, ObjectId)> {
        self.play
            .stack
            .iter()
            .filter(|e| !matches!(e.kind, crate::resolve::EntryKind::Spell(_)))
            .filter_map(|e| Some((e.id, e.source?)))
            .collect()
    }
}

/// The step that the filter `duringStep` calls `name`.
pub(super) fn step_named(step: &str) -> Option<Step> {
    Some(match step {
        "UPKEEP" => Step::Upkeep,
        "DRAW" => Step::Draw,
        "BEGINNING_OF_COMBAT" => Step::BeginningOfCombat,
        "DECLARE_ATTACKERS" => Step::DeclareAttackers,
        "DECLARE_BLOCKERS" => Step::DeclareBlockers,
        "COMBAT_DAMAGE" => Step::CombatDamage,
        "END_OF_COMBAT" => Step::EndOfCombat,
        "END" => Step::End,
        _ => return None,
    })
}

/// REQ-ING-008. Why a filter of `matcher` could never hold.
pub(super) fn filter_fault(matcher: &EventMatcher) -> Option<String> {
    use EventKind as K;
    let filters = matcher.filters.as_ref()?;
    let truth = |v: &FilterValue| matches!(v, FilterValue::Bool(_));
    let faulty = |(key, value): (&String, &FilterValue)| match key.as_str() {
        FIRST_THIS_TURN => {
            !truth(value)
                || match matcher.kind {
                    K::CountersPut | K::BecameTarget | K::Tapped => false,
                    K::Resolved => !filters.contains_key("keyword"),
                    _ => true,
                }
        }
        "duringStep" => !matches!(value, FilterValue::Name(name) if step_named(name).is_some()),
        "duringUntapStep" => !truth(value) || matcher.kind != K::Untapped,
        "gained" => value != &FilterValue::Bool(true) || matcher.kind != K::ControlChanged,
        "declaringAttack" => !truth(value) || matcher.kind != K::Tapped,
        "damagedBySourceThisTurn" => {
            matches!(value, FilterValue::Name(name) if name != "ATTACHED") // guard-allow: card-branch (a role)
                || matcher.kind != K::Dies
        }
        _ => false,
    };
    let (key, _) = filters.iter().find(|entry| faulty(*entry))?;
    Some(format!(
        "a trigger on {} can't have this filter {key}",
        matcher.kind.as_str()
    ))
}

/// CR 701.15b. A static ability is itself read to find out what is goaded, so it can't ask.
pub(super) fn goaded_fault(ability: &fineprint_dsl::ability::StaticAbilityAST) -> Option<String> {
    serde_json::to_string(ability)
        .is_ok_and(|text| text.contains("\"GOADED\""))
        .then(|| "a static ability can't ask for goaded creatures".into())
}
