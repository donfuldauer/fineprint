// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Which copy of a limited ability was used (REQ-CAST-001, REQ-EVENT-002).
//!
//! The ability ids that the host offers for equal copies of one ability depend on the copies
//! present. The uses of a copy are counted under a key that names what granted it instead, so
//! they stay with it when another copy comes or goes (CR 113.2c, 602.5c).
use super::triggers::TriggerScan;
use super::*;
use crate::layers::{Affected, EffectOrigin, LayerModification as M, OrderItem};
use fineprint_dsl::ability::{AbilityAST, ActivatedAbilityAST, TriggeredAbilityAST};

/// Separates the ability id and the origin in a key.
const ORIGIN: char = '@';

impl World {
    /// The abilities of `id` after the layers, in order, each with the origin of the effect that
    /// granted it. `None` for an ability of the object itself or of a keyword counter.
    pub(super) fn ability_origins(&self, id: ObjectId) -> Vec<(AbilityAST, Option<String>)> {
        let board = Board::of(self);
        let mut values = crate::layers::evaluate_live(&board.static_inputs(), &[id], Some(id));
        let Some((value, steps)) = values.remove(&id) else {
            return vec![];
        };
        // Grants append in the order of application and a removal keeps the order, so the grants
        // that are left match the end of the list.
        let mut grants = steps.iter().rev().filter(|s| s.applied).filter_map(|s| {
            let OrderItem::Effect(eid) = &s.item else {
                return None;
            };
            let effect = self.game.effects().get(*eid)?;
            let M::AddAbility(ability) = &effect.modification else {
                return None;
            };
            // Static effects are installed again, with new ids, when the board changes.
            let origin = match (&effect.origin, effect.source) {
                (EffectOrigin::Static { granted_at: None }, Some(source)) => {
                    format!("source.{}", source.get())
                }
                _ => format!("effect.{}", eid.get()),
            };
            Some((ability, origin))
        });
        let mut out: Vec<_> = value
            .characteristics
            .abilities
            .into_iter()
            .rev()
            .map(|a| {
                let origin = grants.find(|(g, _)| **g == a).map(|(_, origin)| origin);
                (a, origin)
            })
            .collect();
        out.reverse();
        out
    }

    /// The key of the copy at `index` of `copies`, the original ids and origins of the abilities
    /// on one object, or `None` for an ability of the object itself. An origin can grant several
    /// equal copies.
    fn copy_key(copies: &[(String, Option<String>)], index: usize) -> Option<String> {
        let copy = copies.get(index)?;
        let (name, Some(origin)) = copy else {
            return None;
        };
        let earlier = copies[..index].iter().filter(|c| *c == copy).count();
        Some(if earlier == 0 {
            format!("{name}{ORIGIN}{origin}")
        } else {
            format!("{name}{ORIGIN}{origin}#{earlier}")
        })
    }

    /// The key under which the uses of the activated ability `a` of `id` are counted: its id,
    /// or, for a limited ability that an effect granted, the id and what granted it.
    pub(super) fn uses_key(&self, id: ObjectId, a: &ActivatedAbilityAST) -> String {
        let name = &a.base.ability_id;
        if let Some((source, pinned, key)) = &self.play.activating
            && *source == id
            && pinned.base.ability_id == *name
        {
            return key.clone();
        }
        if a.limits.is_none() || !self.abilities_modified(id) {
            return name.clone();
        }
        let copies: Vec<_> = self
            .ability_origins(id)
            .iter()
            .flat_map(|(ability, origin)| {
                activated_keywords::activations(std::slice::from_ref(ability))
                    .into_iter()
                    .filter(|a| super::play::intrinsic_type(&a.base.ability_id).is_none())
                    .map(|a| (a.base.ability_id, origin.clone()))
            })
            .collect();
        self.activated_abilities(id, None)
            .iter()
            .position(|a| a.base.ability_id == *name)
            .and_then(|i| Self::copy_key(&copies, i))
            .unwrap_or_else(|| name.clone())
    }

    /// The activated ability offered as `name`, as an activation keeps it (CR 113.7a, 602.2a).
    pub(super) fn activation_with_key(
        &self,
        id: ObjectId,
        name: &str,
    ) -> Option<(ObjectId, ActivatedAbilityAST, String)> {
        let ability = self.activation(id, name)?;
        let key = self.uses_key(id, &ability);
        Some((id, ability, key))
    }

    /// The activated ability of `id` whose uses are counted under `key`, if it has it now, and
    /// the id it is offered under.
    pub(super) fn ability_with_uses(
        &self,
        id: ObjectId,
        key: &str,
    ) -> (String, Option<ActivatedAbilityAST>) {
        let found = self
            .activated_abilities(id, None)
            .into_iter()
            .find(|a| self.uses_key(id, a) == key);
        match found {
            Some(a) => (a.base.ability_id.clone(), Some(a)),
            None => (key.to_owned(), None),
        }
    }

    /// The key under which the triggerings of the limited ability `name` of `id` are counted, as
    /// for [`World::uses_key`].
    /// CR 700.2. The key under which the modes that the ability `name` of `id` has already used are
    /// kept: one for all mode sets of a group.
    pub(super) fn mode_key(
        &self,
        id: ObjectId,
        name: &str,
        set: Option<&fineprint_dsl::ability::ModeSetAST>,
    ) -> String {
        match set.and_then(|set| set.once_group.as_ref()) {
            Some(group) => format!("modes.group.{group}"),
            None => self.limit_key(id, name),
        }
    }

    pub(super) fn limit_key(&self, id: ObjectId, name: &str) -> String {
        let granted = self.permanents.get(id).is_some()
            && self.game.effects().iter().any(|(_, e)| {
                let here = match &e.affected {
                    Affected::Objects(set) => set.contains(&id),
                    _ => true,
                };
                here && matches!(
                    e.modification,
                    M::AddAbility(AbilityAST::Triggered(_) | AbilityAST::Keyword(_))
                )
            });
        let Some(mut one) = granted.then(|| self.combat_object(id)).flatten() else {
            return name.to_owned();
        };
        let mut scan = TriggerScan::default();
        let shown = scan.combat_triggers(self, id, Some(&one));
        let Some(index) = shown.iter().position(|a| a.base.ability_id == name) else {
            return name.to_owned();
        };
        let mut copies = Vec::new();
        for (ability, origin) in self.ability_origins(id) {
            one.characteristics.abilities = vec![ability];
            copies.extend(
                scan.combat_triggers(self, id, Some(&one))
                    .into_iter()
                    .map(|a| (a.base.ability_id, origin.clone())),
            );
        }
        Self::copy_key(&copies, index).unwrap_or_else(|| name.to_owned())
    }

    /// The triggered ability of `id` whose triggerings are counted under `key`, if it has it
    /// now, and its id.
    pub(super) fn trigger_with_uses(
        &self,
        id: ObjectId,
        key: &str,
    ) -> Option<(String, TriggeredAbilityAST)> {
        if let Some(a) = self.triggered(id, key)
            && self.limit_key(id, key) == key
        {
            return Some((key.to_owned(), a));
        }
        TriggerScan::default()
            .combat_triggers(self, id, self.combat_object(id).as_ref())
            .into_iter()
            .filter(|a| a.limit.is_some())
            .map(|a| (a.base.ability_id.clone(), a))
            .find(|(name, _)| self.limit_key(id, name) == key)
    }

    /// Whether `key` names an origin that no longer exists, so that its copy cannot return.
    pub(super) fn grantor_gone(&self, key: &str) -> bool {
        let Some((_, origin)) = key.rsplit_once(ORIGIN) else {
            return false;
        };
        let origin = origin.split_once('#').map_or(origin, |(origin, _)| origin);
        !(self
            .zones
            .all_object_ids()
            .iter()
            .any(|id| origin == format!("source.{}", id.get()))
            || self
                .game
                .effects()
                .iter()
                .any(|(id, _)| origin == format!("effect.{}", id.get())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layers::ContinuousEffect;
    use fineprint_dsl::ability::Layer;

    /// REQ-EVENT-002, REQ-LOOP-001, CR 113.2c: each resolved grant has its own key, which finds
    /// the copy again under its present id, and is dropped with its effect.
    #[test]
    fn req_event_002_limit_keys_follow_the_granting_effect() {
        let (mut w, land) = super::super::host_tests::world(2, 0);
        let ability: AbilityAST = serde_json::from_value(serde_json::json!({
            "kind": "TRIGGERED", "abilityId": "t", "limit": {"perTurn": 1},
            "trigger": {"mode": "EVENT",
                "event": {"kind": "LIFE_GAINED", "subject": {"players": "ALL_PLAYERS"}}},
            "effect": [{"op": "GAIN_LIFE", "player": {"ref": "CONTROLLER"},
                "amount": {"LITERAL": 1}}]}))
        .unwrap();
        let ids = [(); 2].map(|()| {
            let timestamp = w.game.stamp_resolved_effect().unwrap();
            w.game
                .register_effect(
                    ContinuousEffect {
                        source: Some(land),
                        controller: PlayerId::new(1),
                        origin: EffectOrigin::Resolved,
                        timestamp,
                        layer: Layer::L6,
                        is_cda: false,
                        affected: Affected::Objects([land].into()),
                        modification: M::AddAbility(ability.clone()),
                    },
                    None,
                )
                .unwrap()
        });
        let shown = |w: &World, key: &str| w.trigger_with_uses(land, key).map(|(name, _)| name);
        let keys = ids.map(|id| format!("t@effect.{}", id.get()));
        assert_eq!(w.limit_key(land, "t"), keys[0]);
        assert_eq!(w.limit_key(land, "t.instance.1"), keys[1]);
        assert_eq!(shown(&w, &keys[1]).as_deref(), Some("t.instance.1"));
        assert!(w.game.remove_effect(ids[0]));
        assert_eq!(w.limit_key(land, "t"), keys[1]);
        assert_eq!(shown(&w, &keys[1]).as_deref(), Some("t"));
        assert_eq!(shown(&w, &keys[0]), None);
        assert!(w.grantor_gone(&keys[0]) && !w.grantor_gone(&keys[1]));
        assert!(!w.grantor_gone("t"));
    }
}
