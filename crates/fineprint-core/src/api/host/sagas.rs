// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Chapter crossings (CR 715) on the same queue as ordinary triggered abilities.
use super::*;
use crate::events::CounterTarget;
use crate::interp::InterpEnv;
use crate::resolve::EntryKind;
use crate::triggers::{PendingTrigger, TriggerOrigin, WaitingTrigger};
use fineprint_dsl::ability::{
    AbilityAST, EventKind, EventSubject, FilterValue, Trigger, TriggeredAbilityAST,
};
use fineprint_dsl::expr::ReferenceAST;

pub(super) fn chapter(a: &TriggeredAbilityAST) -> Option<i64> {
    let Trigger::Event(event) = &a.trigger else {
        return None;
    };
    if event.kind != EventKind::CountersPut
        || !matches!(
            event.subject,
            Some(EventSubject::Object(ObjectSelectorAST::Ref(
                ReferenceAST::SelfRef
            )))
        )
    {
        return None;
    }
    match event.filters.as_ref()?.get("chapter")? {
        FilterValue::Int(n) if *n > 0 => Some(*n),
        _ => None,
    }
}

struct Saga {
    controller: PlayerId,
    abilities: Vec<(i64, TriggeredAbilityAST)>,
}

pub(super) fn lore(id: ObjectId) -> GameEvent {
    GameEvent::AddCounters {
        target: CounterTarget::Object(id),
        kind: "lore".into(),
        amount: 1,
    }
}

impl World {
    fn saga(&self, id: ObjectId) -> Option<Saga> {
        if self.game.effects().is_empty()
            && !self
                .face(id)
                .is_some_and(|f| f.subtypes.iter().any(|t| t == "Saga"))
        {
            return None;
        }
        let card = self.object(id)?;
        if !card.characteristics.subtypes.contains("Saga") {
            return None;
        }
        let abilities = card
            .characteristics
            .abilities
            .into_iter()
            .filter_map(|a| {
                let AbilityAST::Triggered(a) = a else {
                    return None;
                };
                Some((chapter(&a)?, a))
            })
            .collect::<Vec<_>>();
        // CR 715.3a still grants entry lore to a Saga with no chapters.
        Some(Saga {
            controller: card.controller?,
            abilities,
        })
    }

    pub(super) fn is_saga(&self, id: ObjectId) -> bool {
        self.saga(id).is_some()
    }

    pub(super) fn sagas(&self, player: PlayerId) -> Vec<ObjectId> {
        self.permanents
            .ids()
            .into_iter()
            .filter(|&id| {
                self.saga(id)
                    .is_some_and(|s| s.controller == player && !s.abilities.is_empty())
            })
            .collect()
    }

    pub(super) fn entry_lore(&self, id: ObjectId) -> Option<GameEvent> {
        if self
            .face(id)
            .is_some_and(|f| play::keyword(f, "READ_AHEAD"))
        {
            return None;
        }
        self.saga(id).map(|_| lore(id))
    }

    /// CR 702.155b. Whether the entering Saga `id` has read ahead only because an effect gives it.
    /// Its chapter is chosen as the lore counters are put on it.
    pub(super) fn given_read_ahead(&self, id: ObjectId) -> bool {
        self.uses_turn_fact("READ_AHEAD")
            && self.saga(id).is_some()
            && self.object(id).is_some_and(|o| {
                let mut abilities = o.characteristics.abilities.iter();
                abilities.any(|a| matches!(a, AbilityAST::Keyword(k) if k.keyword == "READ_AHEAD"))
            })
    }

    /// CR 715.3a, 614.1c, 122.6. The counters a Saga enters with are open to replacements.
    pub(super) fn place_entry_lore(
        &mut self,
        choices: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt> {
        let mut events = std::mem::take(&mut self.play.hooks.entry_lore);
        for event in &mut events {
            if let GameEvent::AddCounters {
                target: CounterTarget::Object(id),
                amount,
                ..
            } = event
                && self.play.read_ahead.contains(id)
                && let Some(player) = self.live_controller(*id)
            {
                *amount = self.choose_chapter(choices, *id, player)?;
            }
        }
        if !events.is_empty() {
            crate::effects::EffectHost::emit(self, choices, EventBatch::from_events(events))?;
        }
        Ok(())
    }

    /// Queue every crossed number once, even for a single multi-counter event.
    /// Whether the final chapter ability is one of them (CR 715.2d).
    pub(super) fn crossed(&mut self, source: ObjectId, previous: i64, current: i64) -> bool {
        let Some(saga) = self.saga(source) else {
            return false;
        };
        let mut last = false;
        for (number, a) in saga.abilities {
            if (self.play.read_ahead.contains(&source) && current != number)
                || previous >= number
                || current < number
                || !a.effect.iter().all(super::instructions::supported)
            {
                continue;
            }
            let waiting = WaitingTrigger {
                source,
                controller: saga.controller,
                ability_id: a.base.ability_id.clone(),
                look_back: None,
                event_indices: Vec::new(),
                bindings: BTreeMap::new(),
            };
            last |= self.is_final_chapter(source, &a);
            self.play.waiting.push((
                PendingTrigger::from_waiting(waiting, &a, TriggerOrigin::Event),
                a,
            ));
        }
        last
    }

    /// CR 704.5s checks both triggers waiting for APNAP placement and
    /// chapter abilities still on the stack. Unrelated abilities do not defer it.
    pub(super) fn refresh_chapters(&mut self) {
        self.sba_env.saga_final_chapter.clear();
        self.sba_env.chapter_pending.clear();
        let mut laws = None;
        for id in self.permanents.ids() {
            let Some(saga) = self.saga(id) else {
                continue;
            };
            // CR 715.2d, 704.5s: chapterless Sagas have final number zero
            // but are excluded from the sacrifice check.
            let Some(n) = saga.abilities.iter().map(|(n, _)| *n).max() else {
                continue;
            };
            // CR 101.2, 704.5s. A Saga that can't be sacrificed stays. The cached rules can be older
            // than what just resolved.
            let laws = laws.get_or_insert_with(|| self.live_rules().ok());
            if laws
                .as_ref()
                .is_some_and(|laws| self.banned_for(laws, "SACRIFICE", id))
            {
                continue;
            }
            self.sba_env.saga_final_chapter.insert(id, n);
            // CR 704.5s. Only a chapter ability defers the sacrifice. Another trigger of the
            // Saga can carry the same ability id, so the ability itself decides.
            let pending = |t: &PendingTrigger, a: Option<&TriggeredAbilityAST>| {
                t.source == Some(id) && a.is_some_and(|a| chapter(a).is_some())
            };
            if self.play.waiting.iter().any(|(t, a)| pending(t, Some(a)))
                || self.play.stack.iter().any(|entry| {
                    matches!(&entry.kind, EntryKind::Triggered(t)
                        if pending(t, t.snapshot.as_deref()))
                })
            {
                self.sba_env.chapter_pending.insert(id);
            }
        }
    }
}
