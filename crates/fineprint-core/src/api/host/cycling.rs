// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The "cycled" part of the discard that pays for a cycling ability (REQ-TRG-001, CR 702.29c,
//! 702.29d, 702.29f).
use super::*;
use crate::casting::CostAction;
use crate::triggers::TriggerEvent;
use fineprint_dsl::ability::{EventKind, EventSubject, Trigger, TriggeredAbilityAST};
use fineprint_dsl::expr::{ObjectSelectorAST, ReferenceAST};

/// The cycling ability being activated and its discard. It exists only during the activation,
/// which is replayed from its start after a question: never encoded or hashed.
#[derive(Clone, Debug, Default)]
pub(super) struct Cycling {
    /// The card and the id of its cycling ability.
    ability: Option<(ObjectId, String)>,
    /// The card, while its discard is carried out and not yet observed.
    discarding: Option<ObjectId>,
    /// What the card became, while the discard is observed.
    cycled: Option<ObjectId>,
}

crate::rename::rename_ids!(Cycling { ability, discarding, cycled } keep {});

/// Marks a cycling ability on the stack in its memory.
pub(super) const BY_CYCLING: &str = "activation.cycling";

/// Whether `a` is a "when you cycle this card" ability.
pub(super) fn on_cycling_self(a: &TriggeredAbilityAST) -> bool {
    matches!(&a.trigger, Trigger::Event(m) if m.kind == EventKind::Cycled
    && matches!(
        m.subject,
        Some(EventSubject::Object(ObjectSelectorAST::Ref(ReferenceAST::SelfRef)))
    ))
}

impl World {
    /// CR 702.29c, 702.29f. Notes at the announcement whether the ability `name` of `id` is a
    /// cycling ability, printed or granted; typecycling is one. Returns what was noted before.
    pub(super) fn begin_cycling(&mut self, id: ObjectId, name: &str) -> Cycling {
        let ability = self
            .is_keyword_activation(id, name, "CYCLING")
            .then(|| (id, name.to_owned()));
        std::mem::replace(
            &mut self.play.cycling,
            Cycling {
                ability,
                ..Cycling::default()
            },
        )
    }

    /// Before the cost `action` moves `objects`: whether it is the discard of the card being
    /// cycled. A mana ability activated meanwhile has its own costs.
    pub(super) fn begin_cycled_discard(
        &mut self,
        action: &CostAction,
        objects: &[ObjectId],
    ) -> Option<CardId> {
        let (id, name) = self.play.cycling.ability.as_ref()?;
        let ours = matches!(action, CostAction::Discard { .. })
            && objects.contains(id)
            && self
                .play
                .activating
                .as_ref()
                .is_some_and(|(source, a, _)| source == id && a.base.ability_id == *name);
        let id = *id;
        let card = self.zones.object(id).filter(|_| ours)?.card;
        self.play.cycling.discarding = Some(id);
        Some(card)
    }

    /// CR 702.29a. Whether `id` is the card that is discarded now for its own cycling ability.
    pub(super) fn is_being_cycled(&self, id: ObjectId) -> bool {
        self.play.cycling.discarding == Some(id)
    }

    /// CR 702.29d. Makes the discard of the card being cycled, if `event` is it, the one
    /// occurrence that is both.
    pub(super) fn mark_cycled(&mut self, event: &mut TriggerEvent) {
        if event.subject_pre.is_some()
            && event.subject_pre == self.play.cycling.discarding
            && event.kinds.contains(&EventKind::Discarded)
        {
            event.kinds.push(EventKind::Cycled);
            self.play.cycling.discarding = None;
            self.play.cycling.cycled = event.subject_post;
        }
    }

    /// CR 118.11, 702.29c. After the discard of `card`: the cost is paid even if an effect did
    /// something else instead, so the card is cycled all the same.
    pub(super) fn end_cycled_discard(&mut self, card: CardId) -> Result<(), Interrupt> {
        if let Some(old) = self.play.cycling.discarding {
            let new = self.zones.object_of_card(card);
            let owner = new
                .and_then(|id| self.zones.object(id))
                .map(|o| o.owner)
                .or_else(|| crate::interp::InterpEnv::lki(self, old).map(|o| o.owner));
            let mut event =
                TriggerEvent::new(vec![EventKind::Discarded]).with_object(Some(old), new);
            event.subject_player = owner;
            self.mark_cycled(&mut event);
            self.detect_events(&[event])?;
        }
        self.play.cycling.cycled = None;
        Ok(())
    }

    /// CR 702.29a, 400.7j. The card whose cycling ability is resolving: what its discard made of it,
    /// in a public zone, or else as it last was in the hand.
    pub(super) fn resolving_cycled_card(&self) -> Option<ObjectId> {
        let id = self.play.hooks.resolving?;
        self.memories.get(id)?.choice(BY_CYCLING)?;
        let source = self.play.stack.iter().find(|e| e.id == id)?.source?;
        Some(self.public_successor(source).unwrap_or(source))
    }

    /// CR 400.2. Whether `id` is a card in a library: no request may name it (REQ-CORE-004).
    pub(in crate::api) fn in_library(&self, id: ObjectId) -> bool {
        let object = self.zones.object(id);
        object.is_some_and(|o| o.zone.kind() == ZoneKind::Library)
    }

    /// Whether `player` may know which card `id` is (REQ-CORE-004).
    pub(in crate::api) fn identifies(&self, player: PlayerId, id: ObjectId) -> bool {
        self.play.knowledge.can_identify(&self.zones, player, id) == Ok(true)
    }

    /// CR 702.29c. The object whose "when you cycle this card" abilities trigger now from
    /// whatever zone it is in.
    pub(super) fn just_cycled(&self) -> Option<ObjectId> {
        self.play.cycling.cycled
    }
}

#[cfg(test)]
mod tests {
    use super::super::host_tests::world;
    use super::*;
    use crate::choice::ChoiceResponse;
    use crate::layers::{Affected, ContinuousEffect, EffectOrigin, LayerModification, StampReason};
    use fineprint_dsl::ability::Layer;
    use serde_json::{Value, json};

    const P: PlayerId = PlayerId::new(1);

    fn set_abilities(w: &mut World, id: ObjectId, abilities: Value) {
        let card = w.zones.object(id).expect("object").card;
        let defs = Arc::make_mut(&mut w.defs);
        let f = &mut defs.get_mut(&card).expect("definition").faces[0];
        f.abilities = serde_json::from_value(abilities).expect("abilities");
    }
    fn trigger(id: &str, kind: &str, subject: Value) -> Value {
        json!({"kind": "TRIGGERED", "abilityId": id,
            "trigger": {"mode": "EVENT", "event": {"kind": kind, "subject": subject}},
            "effect": [{"op": "GAIN_LIFE", "player": {"ref": "CONTROLLER"},
                "amount": {"LITERAL": 1}}]})
    }

    /// REQ-TRG-001, CR 702.29c, 702.29d, 702.29f: a printed and a granted cycling ability give
    /// one occurrence that is a discard and a cycling, which triggers although the cycling
    /// ability is countered. Nothing of it is left in the state.
    #[test]
    fn req_trg_001_granted_and_countered_cycling() {
        let free = json!({"cost": "PAY_MANA", "mana": "{0}"});
        let cycling = json!({"kind": "KEYWORD", "abilityId": "c", "keyword": "CYCLING",
            "params": {"cost": free}});
        for granted in [false, true] {
            let (mut w, watcher) = world(2, 1);
            let hand = w.zones.contents(ZoneId::Hand(P))[0];
            let mine = json!({"pred": "OWNED_BY", "player": {"ref": "CONTROLLER"}});
            let both = json!([
                trigger("discarded", "DISCARDED", mine.clone()),
                trigger("cycled", "CYCLED", mine),
            ]);
            set_abilities(&mut w, watcher, both);
            let own = trigger("self", "CYCLED", json!({"ref": "SELF"}));
            let printed = if granted {
                json!([own])
            } else {
                json!([cycling, own])
            };
            set_abilities(&mut w, hand, printed);
            w.game
                .stamp_object(watcher, StampReason::EntersZone)
                .expect("stamp");
            w.game.set_active_player(Some(P)).expect("player");
            w.game.set_turn_number(1);
            w.begin_turn(P).expect("turn");
            w.begin_phase(Phase::PrecombatMain).expect("phase");
            w.play.rules = w.live_rules().expect("rules");
            if granted {
                let ability = serde_json::from_value(cycling.clone()).expect("ability");
                let timestamp = w.game.stamp_resolved_effect().expect("timestamp");
                let effect = ContinuousEffect {
                    source: None,
                    controller: P,
                    timestamp,
                    layer: Layer::L6,
                    is_cda: false,
                    origin: EffectOrigin::Resolved,
                    affected: Affected::Objects([hand].into()),
                    modification: LayerModification::AddAbility(ability),
                };
                w.game.register_effect(effect, None).expect("effect");
            }
            let action = ChoiceResponse::Activate {
                object: hand,
                ability_id: "c.k0".into(),
            };
            let actions = w.priority_actions(P);
            assert!(actions.contains(&action), "{granted}: {actions:?}");
            let mut c = ChoiceContext::auto_default();
            w.take_action(P, &action, &mut c).expect("activated");
            let ability = w.play.stack.last().expect("on the stack").id;
            assert!(w.play.cycling.ability.is_none() && w.play.cycling.cycled.is_none());

            // CR 701.6a. The ability is countered: it leaves the stack and draws nothing.
            w.pop_entry(ability);
            let drawn = w.zones.contents(ZoneId::Hand(P)).len();
            assert_eq!(drawn, 0);

            w.place_triggers(&[P, PlayerId::new(2)], &mut c)
                .expect("placed");
            let mut names: Vec<_> = w
                .play
                .stack
                .iter()
                .map(|e| match &e.kind {
                    crate::resolve::EntryKind::Triggered(t) => t.ability_id.clone(),
                    other => panic!("{other:?}"),
                })
                .collect();
            names.sort();
            assert_eq!(names, ["cycled", "discarded", "self"], "{granted}");
        }
    }
}
