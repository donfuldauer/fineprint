// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Real-state interpreter adapter (REQ-DSL-003). This borrowed, omniscient view is for
//! rules evaluation only. Use the redacted view for player-facing information.
//!
//! The host supplies its object layout/selector adapter and the two turn-local snapshot
//! lists. Live reads use the layer pipeline; LKI always reads the immutable captured record.

use crate::events::{EventState, History};
use crate::interp::{InterpEnv, ObjectView, PlayerStat, Referent};
use crate::memory::{LkiStore, Memory, MemoryTable};
use crate::objects::{ManaValueContext, VariableValues};
use crate::permanent::{AttachTarget, AttackState, Permanents};
use crate::state::{GameEnvironment, GameState, ObjectWorld};
use crate::zones::{ZoneId, ZoneKind, Zones};
use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_dsl::ability::AbilityAST;
use fineprint_dsl::expr::{ValueExpressionAST, Zone};
use fineprint_dsl::text::TextToken;

/// A read-only interpreter view over one consistent snapshot of the game (REQ-DSL-003).
pub struct StateInterpEnv<'a, W> {
    /// Players, turn order, timestamps and continuous effects.
    pub game: &'a GameState,
    /// Layout and selector semantics for this game's objects.
    pub world: W,
    /// Current object locations and owners.
    pub zones: &'a Zones,
    /// Battlefield status, attachments and retained combat defenders.
    pub permanents: &'a Permanents,
    /// Object counters, tokens and the history ledger.
    pub events: &'a EventState,
    /// Per-object choices and spell histories.
    pub memories: &'a MemoryTable,
    /// Captured last known information.
    pub lki: &'a LkiStore,
    /// Caster and spell snapshots from this turn.
    pub cast: &'a [(PlayerId, ObjectView)],
    /// Creatures that died this turn, as they last existed.
    pub died: &'a [ObjectView],
}

pub(crate) fn zone(kind: ZoneKind) -> Zone {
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

fn mana_context(kind: ZoneKind, memory: Option<&Memory>) -> ManaValueContext {
    if kind == ZoneKind::Stack {
        let x = memory
            .and_then(Memory::spell_history)
            .and_then(|h| h.x_value)
            .and_then(|x| u32::try_from(x).ok())
            .unwrap_or_default();
        ManaValueContext::OnStack(VariableValues {
            x,
            ..VariableValues::default()
        })
    } else {
        ManaValueContext::OffStack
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
    if v.zone == Zone::Battlefield {
        if v.loyalty.is_some() {
            v.loyalty = Some(v.counters.get("loyalty").copied().unwrap_or(0));
        }
        if v.defense.is_some() {
            v.defense = Some(v.counters.get("defense").copied().unwrap_or(0));
        }
    }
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

impl<W: ObjectWorld> StateInterpEnv<'_, W> {
    pub(crate) fn object_with(
        &self,
        id: ObjectId,
        read: impl FnOnce(&W) -> Option<crate::layers::Evaluated>,
    ) -> Option<ObjectView> {
        let record = self.zones.object(id)?;
        let perm = self.permanents.get(id);
        if perm.is_some_and(|p| p.status().phased_out) {
            return None;
        }
        let ev = read(&self.world)?;
        let mv = ev.mana_value(mana_context(record.zone.kind(), self.memory(id)));
        let mut v = ObjectView::new(
            id,
            zone(record.zone.kind()),
            record.owner,
            ev.characteristics,
        );
        v.controller = ev.controller;
        v.mana_value = mv;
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
            v.entered_this_turn = p.entered_turn() == self.turn_number();
            v.designations = p.designations().keys().cloned().collect();
            // CR 701.27h: a double-faced permanent with its back face up.
            if p.transformed {
                v.designations.insert("TRANSFORMED".into());
            }
        }
        v.was_cast = self.memory(id).is_some_and(Memory::was_cast);
        v.counters = self.events.markers().counters(id);
        Some(complete(v))
    }
}

fn referent(target: AttachTarget) -> Referent {
    match target {
        AttachTarget::Permanent(o) | AttachTarget::Card(o) => Referent::Object(o),
        AttachTarget::Player(p) => Referent::Player(p),
    }
}

impl<W: ObjectWorld> InterpEnv for StateInterpEnv<'_, W> {
    fn opponents(&self, first: PlayerId, second: PlayerId) -> bool {
        !crate::format::paired::allied(self.game, first, second)
    }
    fn players(&self) -> Vec<PlayerId> {
        self.game.turn_order().to_vec()
    }
    fn active_player(&self) -> Option<PlayerId> {
        self.game.turn().active_player()
    }
    fn is_active(&self, id: PlayerId) -> bool {
        self.active_player().is_some_and(|active| {
            crate::format::paired::members(self.game, active).any(|p| p == id)
        })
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
        self.object_with(id, |world| {
            let env = GameEnvironment::new(self.game, world);
            crate::layers::evaluate(self.game.effects(), &env, id).ok()
        })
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
        // CR 111.6. Token marks are per card and outlive the object. A spell copy only
        // became a token after it left the stack.
        v.is_token = r.zone().kind() != ZoneKind::Stack && self.events.markers().is_token(r.card());
        v.mana_value = r.fixed_mana_value().unwrap_or_else(|| {
            r.characteristics()
                .mana_value(mana_context(r.zone().kind(), Some(r.memory())))
        });
        if let Some(p) = r.permanent() {
            v.tapped = p.status().tapped;
            v.attacking = matches!(p.combat().attack, AttackState::Attacking(_));
            v.blocking = !p.combat().blocking.is_empty();
            v.entered_this_turn = p.entered_turn() == self.turn_number();
            v.last_attached = Some(r.attached_as());
            v.designations = p.designations().keys().cloned().collect();
            // CR 701.27h: a double-faced permanent with its back face up.
            if p.transformed {
                v.designations.insert("TRANSFORMED".into());
            }
        }
        v.was_cast = r.memory().was_cast();
        Some(complete(v))
    }
    fn player_stat(&self, p: PlayerId, stat: &PlayerStat) -> Option<i64> {
        let player = self.game.player(p)?;
        Some(match stat {
            PlayerStat::Life => player.life(),
            PlayerStat::Speed => match player.designation("speed") {
                Some(crate::state::DesignationValue::Int(n)) => *n,
                _ => player.counter("speed"),
            },
            PlayerStat::Counters(k) => player.counter(k),
            // Only the match keeps the mana pools and these records.
            PlayerStat::UnspentMana(_) | PlayerStat::CommandCasts | PlayerStat::LifeAtTurnStart => {
                return None;
            }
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
            .map(|v| {
                let symbols = v.characteristics.mana_cost.as_ref().map_or(0, |mana| {
                    mana.symbols()
                        .iter()
                        .filter(|s| {
                            colors
                                .iter()
                                .any(|c| crate::interp::symbol_has_color(&s.to_string(), c))
                        })
                        .count() as i64
                });
                symbols.saturating_add(crate::interp::devotion_plus(&v))
            })
            .sum()
    }
    fn has_max_speed(&self, p: PlayerId) -> bool {
        self.player_stat(p, &PlayerStat::Speed)
            .is_some_and(|n| n >= 4)
    }
    fn event_log(&self) -> Option<&crate::events::EventLog> {
        Some(self.events.log())
    }
    fn history(&self) -> &History {
        self.events.history()
    }
    fn cards_moved_with(&self, id: ObjectId) -> &[ObjectId] {
        self.events.other_cards(id)
    }
    fn attached_to(&self, id: ObjectId) -> Option<Referent> {
        Some(referent(self.permanents.get(id)?.attached_to()?))
    }
    fn last_attached_to(&self, id: ObjectId) -> Option<Referent> {
        if self.permanents.get(id).is_some() {
            return None;
        }
        // CR 608.2h, 113.7a.
        Some(referent(self.lki.get(id)?.permanent()?.attached_to()?))
    }
    fn last_attachments(&self, id: ObjectId) -> Vec<ObjectId> {
        let record = self.lki.get(id);
        record.map_or_else(Vec::new, |record| record.attached_here().to_vec())
    }
    fn attack_target(&self, attacker: ObjectId) -> Option<Referent> {
        use crate::permanent::AttackTarget;
        match self.permanents.attack_target(attacker)? {
            AttackTarget::Player(p) => Some(Referent::Player(p)),
            AttackTarget::Permanent(o) => Some(Referent::Object(o)),
        }
    }
    fn blocks(&self, blocker: ObjectId, attacker: ObjectId) -> bool {
        self.permanents.blocks(blocker, attacker)
    }
    fn unblocked(&self, attacker: ObjectId) -> bool {
        self.permanents.unblocked(attacker)
    }
    fn blocked(&self, attacker: ObjectId) -> bool {
        self.permanents.blocked(attacker)
    }
    fn blocker_count(&self, attacker: ObjectId) -> i64 {
        self.permanents.blocker_count(attacker)
    }
    fn defending_player(&self, id: ObjectId) -> Option<PlayerId> {
        self.permanents.defending_player(id)
    }
    fn base_size(&self, id: ObjectId) -> Option<(Option<i64>, Option<i64>)> {
        if self.zones.object(id).is_none() {
            return self.lki.get(id)?.base_size();
        }
        let env = GameEnvironment::new(self.game, &self.world);
        crate::layers::base_size(self.game.effects(), &env, id)
    }
    fn memory(&self, id: ObjectId) -> Option<&Memory> {
        // CR 608.2h. What an object noted before it left is last known information.
        self.memories
            .get(id)
            .or_else(|| self.lki.get(id).map(crate::memory::LkiRecord::memory))
    }
    fn spells_cast_this_turn(&self) -> Vec<(PlayerId, ObjectView)> {
        self.cast.to_vec()
    }
    fn creatures_died_this_turn(&self) -> Vec<ObjectView> {
        self.died.to_vec()
    }
    fn mana_spent_to_cast(&self, id: ObjectId, color: Option<&str>) -> i64 {
        let color = color.map(crate::interp::mana_color_key);
        self.memory(id)
            .and_then(Memory::spell_history)
            .map_or(0, |h| {
                h.mana_spent
                    .iter()
                    .filter(|((c, _), _)| color.as_ref().is_none_or(|t| t == c))
                    .map(|(_, n)| n)
                    .sum()
            })
    }
    fn mana_spent_from(&self, id: ObjectId, source: &str) -> i64 {
        self.memory(id)
            .and_then(Memory::spell_history)
            .map_or(0, |h| h.mana_from(source))
    }
    fn text_token_value(&self, id: ObjectId, key: &str) -> Option<String> {
        // CR 607.2d. A word that was chosen for the source. An object without that choice has a
        // word that nothing matches.
        if crate::memory::CHOSEN_WORDS.contains(&key) {
            // CR 608.2h. A source that has left keeps the word it had.
            return Some(
                self.memory(id)
                    .and_then(|m| m.choice(key))
                    .and_then(crate::memory::ChoiceValue::word)
                    .unwrap_or_default()
                    .to_owned(),
            );
        }
        let view = self.object(id).or_else(|| self.lki(id))?;
        match view.characteristics.rules_text.find(key)? {
            TextToken::Word { value, .. } => Some(value.clone()),
            _ => None,
        }
    }
}
