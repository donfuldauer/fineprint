// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Interpreter data for selectors in casts, activations, triggers and instructions.
use super::*;
use crate::events::History;
use crate::interp::{EvalContext, InterpEnv, ObjectView, PlayerStat, Referent};
use crate::memory::Memory;
use crate::objects::ManaValueContext;
use crate::permanent::{AttackState, AttackTarget};
use fineprint_dsl::ability::AbilityAST;
use fineprint_dsl::expr::{ValueExpressionAST, Zone};
use fineprint_dsl::text::TextToken;

pub(super) fn context(controller: PlayerId, object: ObjectId) -> EvalContext {
    let mut ctx = EvalContext::new(controller);
    ctx.source = Some(object);
    ctx
}
pub(super) fn zone(kind: ZoneKind) -> Zone {
    match kind {
        ZoneKind::Library => Zone::Library,
        ZoneKind::Hand => Zone::Hand,
        ZoneKind::Battlefield => Zone::Battlefield,
        ZoneKind::Graveyard => Zone::Graveyard,
        ZoneKind::Stack => Zone::Stack,
        ZoneKind::Exile => Zone::Exile,
        ZoneKind::Command => Zone::Command,
    }
}

fn number(n: Option<&ValueExpressionAST>) -> Option<i64> {
    match n? {
        ValueExpressionAST::Literal(v) => Some(*v),
        _ => None,
    }
}

fn complete(mut v: ObjectView) -> ObjectView {
    let c = &v.characteristics;
    v.power = number(c.power.as_ref());
    v.toughness = number(c.toughness.as_ref());
    v.loyalty = c.loyalty;
    v.defense = c.defense;
    v.mana_value = c.mana_value(ManaValueContext::OffStack);
    v.keywords = c
        .abilities
        .iter()
        .filter_map(|a| match a {
            AbilityAST::Keyword(k) => Some(k.keyword.clone()),
            _ => None,
        })
        .collect();
    v
}

impl InterpEnv for World {
    fn players(&self) -> Vec<PlayerId> {
        self.game.turn_order().to_vec()
    }
    fn active_player(&self) -> Option<PlayerId> {
        self.game.turn().active_player()
    }
    fn turn_number(&self) -> u64 {
        self.game.turn().turn_number()
    }
    fn objects_in(&self, z: Zone) -> Vec<ObjectId> {
        self.zones
            .all_object_ids()
            .into_iter()
            .filter(|id| {
                self.zones
                    .object(*id)
                    .is_some_and(|o| zone(o.zone.kind()) == z)
                    && !self
                        .permanents
                        .get(*id)
                        .is_some_and(|p| p.status().phased_out)
            })
            .collect()
    }
    fn object(&self, id: ObjectId) -> Option<ObjectView> {
        let record = self.zones.object(id)?;
        let perm = self.permanents.get(id);
        if perm.is_some_and(|p| p.status().phased_out) {
            return None;
        }
        let board = Board::of(self);
        let env = GameEnvironment::new(&self.game, &board);
        let ev = crate::layers::evaluate(self.game.effects(), &env, id).ok()?;
        let mut v = ObjectView::new(
            id,
            zone(record.zone.kind()),
            record.owner,
            ev.characteristics,
        );
        v.controller = ev.controller;
        if let Some(ts) = self.game.timestamps().object_timestamp(id) {
            v.timestamp = ts;
        }
        v.zone_position = self
            .zones
            .contents(record.zone)
            .iter()
            .position(|&o| o == id)
            .and_then(|i| u32::try_from(i).ok())
            .unwrap_or_default();
        v.is_token = self.events.markers().is_token(record.card);
        v.face_down = record.face_down;
        if let Some(p) = perm {
            v.tapped = p.status().tapped;
            v.face_down = p.status().face_down;
            v.attacking = matches!(p.combat().attack, AttackState::Attacking(_));
            v.blocking = !p.combat().blocking.is_empty();
            v.entered_this_turn = p.controlled_since_turn() == self.turn_number();
            v.designations = p.designations().keys().cloned().collect();
        }
        v.was_cast = self.memory(id).and_then(Memory::spell_history).is_some();
        v.counters = self.events.markers().counters(id);
        Some(complete(v))
    }
    fn lki(&self, id: ObjectId) -> Option<ObjectView> {
        let r = self.lki.get(id)?;
        let mut v = ObjectView::new(
            id,
            zone(r.zone().kind()),
            r.owner(),
            r.characteristics().clone(),
        );
        v.controller = r.controller();
        v.counters = r.counters().clone();
        v.face_down = r.face_down();
        v.tapped = r.permanent().is_some_and(|p| p.status().tapped);
        v.was_cast = r.memory().spell_history().is_some();
        Some(complete(v))
    }
    fn player_stat(&self, p: PlayerId, stat: &PlayerStat) -> Option<i64> {
        let player = self.game.player(p)?;
        Some(match stat {
            PlayerStat::Life => player.life(),
            PlayerStat::Speed => player.counter("speed"),
            PlayerStat::Counters(k) => player.counter(k),
            PlayerStat::HandSize => i64::try_from(self.zones.len(ZoneId::Hand(p))).ok()?,
            PlayerStat::LibrarySize => i64::try_from(self.zones.len(ZoneId::Library(p))).ok()?,
            PlayerStat::GraveyardSize => {
                i64::try_from(self.zones.len(ZoneId::Graveyard(p))).ok()?
            }
        })
    }
    fn devotion(&self, p: PlayerId, colors: &[String]) -> i64 {
        self.permanents
            .ids()
            .into_iter()
            .filter_map(|id| self.object(id))
            .filter(|v| v.controller == Some(p))
            .filter_map(|v| v.characteristics.mana_cost)
            .map(|mana| {
                mana.symbols()
                    .iter()
                    .filter(|s| colors.iter().any(|c| s.to_string().contains(c)))
                    .count() as i64
            })
            .sum()
    }
    fn has_max_speed(&self, p: PlayerId) -> bool {
        self.game.player(p).is_some_and(|s| s.counter("speed") >= 4)
    }
    fn history(&self) -> &History {
        self.events.history()
    }
    fn attached_to(&self, id: ObjectId) -> Option<Referent> {
        Some(match self.permanents.get(id)?.attached_to()? {
            AttachTarget::Permanent(o) => Referent::Object(o),
            AttachTarget::Player(p) => Referent::Player(p),
        })
    }
    fn defending_player(&self, id: ObjectId) -> Option<PlayerId> {
        if let Some(p) = self.combat_defender(id) {
            return Some(p);
        }
        match self.permanents.get(id)?.combat().attack {
            AttackState::Attacking(Some(AttackTarget::Player(p))) => Some(p),
            AttackState::Attacking(Some(AttackTarget::Permanent(o))) => {
                self.permanents.get(o).map(|p| p.controller())
            }
            _ => None,
        }
    }
    fn memory(&self, id: ObjectId) -> Option<&Memory> {
        self.memories.get(id)
    }
    fn spells_cast_this_turn(&self) -> Vec<(PlayerId, ObjectView)> {
        self.play.cast.clone()
    }
    fn creatures_died_this_turn(&self) -> Vec<ObjectView> {
        self.play.died.clone()
    }
    fn mana_spent_to_cast(&self, id: ObjectId, color: Option<&str>) -> i64 {
        self.memory(id)
            .and_then(Memory::spell_history)
            .map_or(0, |h| {
                h.mana_spent
                    .iter()
                    .filter(|((c, _), _)| color.is_none_or(|t| t == c))
                    .map(|(_, n)| n)
                    .sum()
            })
    }
    fn text_token_value(&self, id: ObjectId, key: &str) -> Option<String> {
        let view = self.object(id).or_else(|| self.lki(id))?;
        match view.characteristics.rules_text.find(key)? {
            TextToken::Word { value, .. } => Some(value.clone()),
            _ => None,
        }
    }
}
