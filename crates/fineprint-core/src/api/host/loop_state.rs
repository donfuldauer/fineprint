// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
//! REQ-LOOP-001. Addresses are ranks in zone order, never allocation offsets.
use super::*;
use crate::choice::ChoiceTarget;
use crate::events::{HistoryQuery, HistoryScope, HistoryStat};
use crate::loops::LoopComponents;
use crate::triggers::{EventField, PendingTrigger};

impl World {
    pub(super) fn position_order(&self) -> Vec<ZoneId> {
        let mut zones = vec![
            ZoneId::Battlefield,
            ZoneId::Stack,
            ZoneId::Command,
            ZoneId::Exile,
        ];
        for &player in self.game.turn_order() {
            zones.extend([
                ZoneId::Hand(player),
                ZoneId::Graveyard(player),
                ZoneId::Library(player),
            ]);
        }
        zones
    }
    pub(super) fn loop_position(&self) -> LoopComponents {
        let mut out = LoopComponents::new();
        let mut data = Vec::new();
        self.events.phase().encode_canonical(&mut data);
        self.events.step().encode_canonical(&mut data);
        self.events
            .empty_library_draws()
            .encode_canonical(&mut data);
        self.play.pools.encode_canonical(&mut data);
        self.play.lands.encode_canonical(&mut data);
        // Project the ledger onto occurrence flags for this turn, never the
        // ever-growing number of events or the sequence of past turns.
        for player in self.game.turn_order() {
            for stat in [
                HistoryStat::LifeGained,
                HistoryStat::LifeLost,
                HistoryStat::SpellsCast,
                HistoryStat::DamageDealtBy,
                HistoryStat::DamageDealtToPlayer,
                HistoryStat::CardsDrawn,
                HistoryStat::TokensCreated,
            ] {
                let count = self.events.history().query(&HistoryQuery {
                    player: Some(*player),
                    stat,
                    scope: HistoryScope::Turn(self.game.turn().turn_number()),
                });
                (count != 0).encode_canonical(&mut data);
            }
        }
        out.insert("turn".into(), data);
        let zones = self.position_order();
        let mut ordered = Vec::new();
        let mut data = Vec::new();
        for zone in zones {
            let objects = self.zones.contents(zone);
            (objects.len() as u64).encode_canonical(&mut data);
            ordered.extend(objects);
        }
        let mut ranks = BTreeMap::new();
        for &id in ordered.iter().chain(self.play.stack.iter().map(|e| &e.id)) {
            let next = ranks.len() as u64 + 1;
            ranks.entry(id).or_insert(next);
        }
        let rank = |id: &ObjectId| ranks.get(id).copied().unwrap_or(0);
        let markers = self.events.markers();
        let board = Board::of(self);
        let env = GameEnvironment::new(&self.game, &board);
        for id in ordered {
            let Some(o) = self.zones.object(id) else {
                continue;
            };
            o.owner.encode_canonical(&mut data);
            o.controller.encode_canonical(&mut data);
            o.face_down.encode_canonical(&mut data);
            self.defs
                .get(&o.card)
                .map(|d| d.card_def_id.clone())
                .encode_canonical(&mut data);
            markers.is_token(o.card).encode_canonical(&mut data);
            markers.is_card_copy(o.card).encode_canonical(&mut data);
            markers.is_spell_copy(o.card).encode_canonical(&mut data);
            markers.counters(id).encode_canonical(&mut data);
            markers.damage(id).encode_canonical(&mut data);
            self.play
                .back_faces
                .contains(&id)
                .encode_canonical(&mut data);
            if let Some(p) = self.permanents.get(id) {
                p.status().encode_canonical(&mut data);
                p.designations().encode_canonical(&mut data);
                p.controlled_since_turn().encode_canonical(&mut data);
                match p.attached_to() {
                    None => data.push(0),
                    Some(AttachTarget::Permanent(target)) => {
                        data.push(1);
                        rank(&target).encode_canonical(&mut data);
                    }
                    Some(AttachTarget::Player(target)) => {
                        data.push(2);
                        target.encode_canonical(&mut data);
                    }
                }
            }
            if matches!(o.zone, ZoneId::Stack | ZoneId::Battlefield) {
                match crate::layers::evaluate(self.game.effects(), &env, id) {
                    Ok(e) => {
                        data.push(1);
                        e.controller.encode_canonical(&mut data);
                        crate::layers::LayerModification::CopyValues(Box::new(e.characteristics))
                            .encode_canonical(&mut data);
                    }
                    Err(_) => data.push(0),
                }
            }
        }
        out.insert("zones".into(), data);
        let trigger = |p: &PendingTrigger, bytes: &mut Vec<u8>| {
            p.source.as_ref().map(rank).encode_canonical(bytes);
            p.controller.encode_canonical(bytes);
            p.ability_id.encode_canonical(bytes);
            p.optional.encode_canonical(bytes);
            (p.bindings.len() as u64).encode_canonical(bytes);
            for (k, b) in &p.bindings {
                k.encode_canonical(bytes);
                match b {
                    EventField::Object(id) => {
                        bytes.push(0);
                        rank(id).encode_canonical(bytes);
                    }
                    EventField::Objects(ids) => {
                        bytes.push(3);
                        ids.iter()
                            .map(rank)
                            .collect::<Vec<_>>()
                            .encode_canonical(bytes);
                    }
                    EventField::Player(id) => {
                        bytes.push(1);
                        id.encode_canonical(bytes);
                    }
                    EventField::Value(value) => {
                        bytes.push(2);
                        crate::layers::put_typed(bytes, value);
                    }
                }
            }
        };
        let mut data = Vec::new();
        for (pending, _) in &self.play.waiting {
            trigger(pending, &mut data);
        }
        out.insert("waiting".into(), data);
        let mut data = Vec::new();
        for entry in &self.play.stack {
            rank(&entry.id).encode_canonical(&mut data);
            entry.source.as_ref().map(rank).encode_canonical(&mut data);
            entry.controller.encode_canonical(&mut data);
            match &entry.kind {
                crate::resolve::EntryKind::Triggered(p) => {
                    data.push(0);
                    trigger(p, &mut data);
                }
                crate::resolve::EntryKind::Activated => data.push(1),
                crate::resolve::EntryKind::Spell(facts) => {
                    data.push(2);
                    use crate::resolve::{ExileInstead, PermanentSpellKind};
                    data.push(match facts.permanent {
                        None => 0,
                        Some(PermanentSpellKind::Plain) => 1,
                        Some(PermanentSpellKind::Aura) => 2,
                        Some(PermanentSpellKind::BestowedAura) => 3,
                        Some(PermanentSpellKind::Mutating) => 4,
                    });
                    data.push(match facts.exile_instead {
                        None => 0,
                        Some(ExileInstead::Flashback) => 1,
                        Some(ExileInstead::Harmonize) => 2,
                    });
                    facts.is_copy.encode_canonical(&mut data);
                    facts.adventure.encode_canonical(&mut data);
                    facts.omen.encode_canonical(&mut data);
                    facts.paradigm.encode_canonical(&mut data);
                    facts.buyback_paid.encode_canonical(&mut data);
                }
            }
            crate::layers::put_typed(&mut data, &entry.instructions);
            (entry.targets.len() as u64).encode_canonical(&mut data);
            for t in &entry.targets {
                t.slot.encode_canonical(&mut data);
                match t.target {
                    ChoiceTarget::Object(id) => {
                        data.push(0);
                        rank(&id).encode_canonical(&mut data);
                    }
                    ChoiceTarget::Player(p) => {
                        data.push(1);
                        p.encode_canonical(&mut data);
                    }
                }
            }
        }
        out.insert("stack".into(), data);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::loops::{LoopConfig, LoopDetector, LoopVerdict, STEP_BUDGET_EXCEEDED};

    #[test]
    fn req_loop_001_budget_pause_preserves_position_and_publishes_fault() {
        let (mut w, land) = super::super::host_tests::world(3, 1);
        let mut d = LoopDetector::new(LoopConfig::new(1).unwrap());
        assert_eq!(
            d.observe(&w.game, &w.loop_position()).unwrap(),
            LoopVerdict::Continue
        );
        w.permanents.set_tapped(land, false).unwrap();
        let before = w.loop_position();
        let verdict = d.observe(&w.game, &before).unwrap();
        w.loop_halt(verdict);
        assert_eq!(w.loop_position(), before);
        assert!(w.game_over.is_none() && w.play.loop_paused);
        assert!(
            matches!(w.play.domain.last(),Some((_,Domain::EngineFault {kind,..})) if kind == STEP_BUDGET_EXCEEDED)
        );
    }

    #[test]
    fn req_loop_001_repeat_draw_has_neither_winners_nor_losers() {
        let (mut w, _) = super::super::host_tests::world(2, 0);
        let mut d = LoopDetector::default();
        let position = w.loop_position();
        d.observe(&w.game, &position).unwrap();
        w.loop_halt(d.observe(&w.game, &position).unwrap());
        let end = w.game_over.unwrap();
        assert_eq!(end.reason, GameOverReason::Draw);
        assert!(end.winners.is_empty() && end.losers.is_empty());
        assert!(!w.play.loop_paused);
    }
}
