// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Facts the state-based actions read from the match (REQ-SBA-001): brought up to date in the
//! [`StoredSbaEnvironment`](crate::sba::StoredSbaEnvironment) before every pass.
use super::*;
use crate::interp::InterpEnv;
use crate::layers::LayerModification;
use crate::resolve::EntryKind;
use fineprint_dsl::ability::Layer;
use std::collections::BTreeSet;

const WORLD: &str = "World";

impl World {
    /// CR 704.5z, 613.7e: the current timestamp of every attached permanent.
    pub(super) fn refresh_attachments(&mut self) {
        let stamps = self.game.timestamps();
        self.sba_env.attachment_since = self
            .permanents
            .ids()
            .into_iter()
            .filter(|&id| self.permanents.attached_to(id).is_some())
            .filter_map(|id| Some((id, stamps.object_timestamp(id)?.get())))
            .collect();
    }

    /// CR 704.5v, 310.7: the battles that are the source of an ability that has triggered but
    /// not yet left the stack.
    pub(super) fn refresh_battles(&mut self) {
        let on_stack = self.play.stack.iter().filter_map(|e| match &e.kind {
            EntryKind::Triggered(t) => t.source,
            _ => None,
        });
        let waiting = self.play.waiting.iter().map(|(t, _)| t);
        let sources: BTreeSet<ObjectId> = waiting
            .chain(&self.play.inherent)
            .filter_map(|t| t.source)
            .chain(on_stack)
            .collect();
        self.sba_env.battle_pending = sources
            .into_iter()
            .filter(|&id| self.permanents.get(id).is_some())
            .collect();
    }

    /// CR 704.5k: when each permanent last gained the world supertype. Permanents found with it
    /// for the first time together share a stamp later than every other; one that lost it is
    /// forgotten. A phased-out permanent keeps its stamp (CR 702.26d).
    pub(super) fn refresh_worlds(&mut self) {
        // Only these can give the supertype to a permanent that is not printed with it.
        let granted = self
            .game
            .effects()
            .iter()
            .any(|(_, e)| match &e.modification {
                LayerModification::AddTypes { supertypes, .. }
                | LayerModification::SetTypes {
                    supertypes: Some(supertypes),
                    ..
                } => supertypes.contains(WORLD),
                _ => e.layer == Layer::L1a,
            });
        let old = std::mem::take(&mut self.sba_env.world_since);
        let next = old.values().max().map_or(1, |n| n.saturating_add(1));
        let mut since = BTreeMap::new();
        for id in self.permanents.ids() {
            let Some(p) = self.permanents.get(id) else {
                continue;
            };
            let has = if p.status().phased_out {
                old.contains_key(&id)
            } else {
                (granted || self.printed_world(id, &p.components))
                    && self
                        .object(id)
                        .is_some_and(|o| o.characteristics.supertypes.contains(WORLD))
            };
            if has {
                since.insert(id, old.get(&id).copied().unwrap_or(next));
            }
        }
        self.sba_env.world_since = since;
    }

    /// Whether any face of the permanent's cards is printed with the world supertype. A cheap
    /// test that spares almost every board a layer evaluation.
    fn printed_world(&self, id: ObjectId, components: &[CardId]) -> bool {
        self.zones
            .object(id)
            .map(|o| o.card)
            .iter()
            .chain(components)
            .filter_map(|card| self.defs.get(card))
            .flat_map(|d| &d.faces)
            .any(|f| f.supertypes.iter().any(|s| s == WORLD))
    }
}

/// The SBA_RULE `rule` by which lethal damage is measured by a creature's power.
pub(super) const LETHAL_BY_POWER: &str = "LETHAL_BY_POWER";
/// The SBA_RULE `rule` by which only the damage of a single source is lethal damage.
pub(super) const LETHAL_SINGLE_SOURCE: &str = "LETHAL_SINGLE_SOURCE";

impl World {
    /// CR 120.6, 208.1. The present power of `id`.
    pub(super) fn lethal_power(&self, id: ObjectId) -> Option<i64> {
        use crate::interp::InterpEnv;
        self.object(id)?.power
    }

    /// CR 120.6. The most damage that a single source has dealt to `id` this turn, never more than
    /// what is marked on it.
    pub(super) fn damage_of_one_source(&self, id: ObjectId) -> i64 {
        use crate::events::DamageTarget;
        let turn = self.game.turn().turn_number();
        let mut by_source = std::collections::BTreeMap::<Option<ObjectId>, i64>::new();
        let batches = self.events.log().batches().iter().rev();
        for record in batches
            .take_while(|batch| batch.turn == turn)
            .flat_map(|batch| &batch.events)
        {
            if let GameEvent::Damage {
                source,
                target: DamageTarget::Object(to),
                amount,
                ..
            } = *record.instance.event()
                && to == id
            {
                let n = by_source.entry(source).or_default();
                *n = n.saturating_add(i64::try_from(amount).unwrap_or(i64::MAX));
            }
        }
        let most = by_source.into_values().max().unwrap_or(0);
        most.min(self.events.markers().damage(id))
    }
}
