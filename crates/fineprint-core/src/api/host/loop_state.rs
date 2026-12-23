// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
//! REQ-LOOP-001. Addresses are ranks in zone order, never allocation offsets.
use super::*;
use crate::choice::ChoiceTarget;
use crate::effects::{ExileReturn, ExpiryHook};
use crate::events::{HistoryQuery, HistoryScope, HistoryStat};
use crate::interp::{EvalContext, eval_value};
use crate::loops::LoopComponents;
use crate::replacement::{Action, BusEventKind, Modification};
use crate::triggers::{EventField, PendingTrigger};
use fineprint_dsl::ability::{Trigger, TriggeredAbilityAST};
use fineprint_dsl::effect::Instruction;
use fineprint_dsl::expr::{PredicateAST, ValueExpressionAST};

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
        // REQ-LAYER-005: one immutable layer snapshot per fingerprint. Loop
        // identity includes every battlefield and stack object, including
        // phased-out ones, so a combat-only view would drop information.
        let board = Board::of(self);
        let env = GameEnvironment::new(&self.game, &board);
        let effects = self.game.effects();
        // Without continuous effects a literal object uses the singleton path
        // and need not enumerate hidden zones.
        let mut snapshot = (!effects.is_empty()).then(|| {
            let mut ids = self.zones.contents(ZoneId::Battlefield);
            ids.extend(self.zones.contents(ZoneId::Stack));
            crate::layers::evaluate_live(&board.static_inputs(), &ids, None)
        });
        self.encode_loop_position(|id| {
            snapshot
                .as_mut()
                .and_then(|batch| batch.remove(&id))
                .map(|(value, _)| value)
                .or_else(|| crate::layers::evaluate(effects, &env, id).ok())
        })
    }

    fn encode_loop_position(
        &self,
        mut read: impl FnMut(ObjectId) -> Option<crate::layers::Evaluated>,
    ) -> LoopComponents {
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
        for &id in &ordered {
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
                p.encode_entered(&mut data);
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
                match read(id) {
                    Some(e) => {
                        data.push(1);
                        e.controller.encode_canonical(&mut data);
                        crate::layers::LayerModification::CopyValues(Box::new(e.characteristics))
                            .encode_canonical(&mut data);
                    }
                    None => data.push(0),
                }
            }
        }
        out.insert("zones".into(), data);
        // CR 202.3b. Whether a double-faced token is a copy decides its mana value.
        let copies: Vec<u64> = ordered
            .iter()
            .filter(|&&id| {
                let card = self.zones.object(id).map(|o| o.card);
                card.is_some_and(|c| markers.is_double_faced_copy(c))
            })
            .map(rank)
            .collect();
        if !copies.is_empty() {
            let mut data = Vec::new();
            copies.encode_canonical(&mut data);
            out.insert("double-faced-copies".into(), data);
        }
        // CR 704.5x, 704.5y. Choosing a protector is progress even if nothing else changes.
        let mut data = Vec::new();
        for (id, rank) in &ranks {
            if let Some(player) = self.sba_env.battle_protector(*id) {
                rank.encode_canonical(&mut data);
                player.encode_canonical(&mut data);
            }
        }
        if !data.is_empty() {
            out.insert("protectors".into(), data);
        }
        let data = self.limit_position(&ordered);
        if !data.is_empty() {
            out.insert("limits".into(), data);
        }
        let data = self.pending_position(&ranks);
        if !data.is_empty() {
            out.insert("pending".into(), data);
        }
        let data = self.condition_position(&ordered);
        if !data.is_empty() {
            out.insert("conditions".into(), data);
        }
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

    /// SRS 12.1 item 1. The spent uses of limited abilities decide whether they can trigger or
    /// be activated again. Only the counts a limit reads are kept, and never beyond the limit:
    /// a total that grows forever would hide every repeated position (CR 104.4b).
    fn limit_position(&self, ordered: &[ObjectId]) -> Vec<u8> {
        let mut data = Vec::new();
        let mut put = |tag: u8, rank: u64, name: &str, (turn, game): (i64, i64)| {
            if (turn, game) != (0, 0) {
                data.push(tag);
                rank.encode_canonical(&mut data);
                name.encode_canonical(&mut data);
                turn.encode_canonical(&mut data);
                game.encode_canonical(&mut data);
            }
        };
        let cap = |used: i64, limit: Option<u32>| limit.map_or(0, |n| used.min(i64::from(n)));
        let mut rank = 0;
        for &id in ordered {
            rank += 1;
            for (name, (turn, game)) in
                crate::triggers::limited_counts(&self.memories, id, self.game.turn().turn_number())
            {
                // Only a limited ability is ever counted. If it is absent now it may return,
                // unless what granted it is gone.
                let (name, used) = match self.trigger_with_uses(id, &name) {
                    Some((shown, a)) => (
                        shown,
                        a.limit
                            .map_or((0, 0), |l| (cap(turn, l.per_turn), cap(game, l.per_game))),
                    ),
                    None if self.grantor_gone(&name) => continue,
                    None => (name, (turn, game)),
                };
                put(0, rank, &name, used);
            }
            // The turn's uses are a subset of the game's.
            let first = (id, String::new());
            for ((_, key), &game) in self
                .play
                .used_game
                .range(first..)
                .take_while(|((source, _), _)| *source == id)
            {
                let (name, ability) = self.ability_with_uses(id, key);
                let Some(limits) = ability.and_then(|a| a.limits) else {
                    continue;
                };
                let turn = self
                    .play
                    .used_turn
                    .get(&(id, key.clone()))
                    .copied()
                    .unwrap_or_default();
                let used = (
                    cap(
                        i64::from(turn),
                        limits.iter().filter_map(|l| l.per_turn).min(),
                    ),
                    cap(
                        i64::from(game),
                        limits.iter().filter_map(|l| l.per_game).min(),
                    ),
                );
                put(1, rank, &name, used);
            }
        }
        data
    }

    /// SRS 12.1 item 1. A chain that uses up shields (CR 615.7, 701.19a) or waits for scheduled
    /// returns from exile (CR 610.3) ends by itself, so it is not a mandatory loop (CR 104.4b).
    /// Objects are ranks, and an entry about an object that no longer exists is omitted. Equal
    /// shields count only up to [`MEMORY_WINDOW`] and equal effects without a use limit once, so
    /// a chain that keeps adding them cannot hide a repeated position.
    fn pending_position(&self, ranks: &BTreeMap<ObjectId, u64>) -> Vec<u8> {
        let rank = |id: ObjectId| ranks.get(&id).copied().unwrap_or(0);
        let ends = |hook: &ExpiryHook, out: &mut Vec<u8>| {
            let ranked = |id: ObjectId| ObjectId::new(rank(id));
            let hook = match hook {
                ExpiryHook::SourceLeavesBattlefield(id) => {
                    ExpiryHook::SourceLeavesBattlefield(ranked(*id))
                }
                ExpiryHook::PlayerStopsControlling { object, player } => {
                    ExpiryHook::PlayerStopsControlling {
                        object: ranked(*object),
                        player: *player,
                    }
                }
                other => other.clone(),
            };
            super::play::encode_expiry(&hook, out);
        };
        let exiled = |ret: &ExileReturn, out: &mut Vec<u8>| {
            rank(ret.object).encode_canonical(out);
            ret.owner.encode_canonical(out);
            out.push(ret.return_to.tag());
            ret.source.map(rank).encode_canonical(out);
            ret.face_down.encode_canonical(out);
        };
        let waits = |ret: &ExileReturn| {
            self.zones
                .object(ret.object)
                .is_some_and(|o| o.zone == ZoneId::Exile)
        };
        let hooks = &self.play.hooks;
        let mut data = Vec::new();
        for (ret, hook) in hooks.returns.iter().filter(|(ret, _)| waits(ret)) {
            data.push(0);
            exiled(ret, &mut data);
            ends(hook, &mut data);
        }
        // Only the order of the events counts, never their growing position in the log.
        let mut last = None;
        for (at, ret) in hooks.due.iter().filter(|(_, ret)| waits(ret)) {
            data.push(1);
            (last.replace(*at) == Some(*at)).encode_canonical(&mut data);
            exiled(ret, &mut data);
        }
        let mut shields: BTreeMap<Vec<u8>, (u64, u64)> = BTreeMap::new();
        for id in self.replacements.ids() {
            let Some(effect) = self.replacements.get(id) else {
                continue;
            };
            let matcher = &effect.matcher;
            if matcher.affected_object.is_some_and(|o| rank(o) == 0) {
                continue;
            }
            let mut key = Vec::new();
            effect.source.map(rank).encode_canonical(&mut key);
            // The default description holds the ever-growing effect id.
            if effect.description != format!("effect {}", id.get()) {
                effect.description.encode_canonical(&mut key);
            }
            effect.tier.encode_canonical(&mut key);
            let mut ranked = matcher.clone();
            let place = |o: &mut ObjectId| *o = ObjectId::new(rank(*o));
            ranked.affected_object.iter_mut().for_each(place);
            ranked
                .requires_counter
                .iter_mut()
                .for_each(|(o, _)| place(o));
            ranked.encode_canonical(&mut key);
            effect.contained.encode_canonical(&mut key);
            let children = match &effect.action {
                Action::Modify(change) => {
                    key.push(0);
                    match change {
                        Modification::EntersAsCopyOf(id) => {
                            Modification::EntersAsCopyOf(ObjectId::new(rank(*id)))
                        }
                        other => *other,
                    }
                    .encode_canonical(&mut key);
                    &[][..]
                }
                Action::Skip => {
                    key.push(1);
                    &[][..]
                }
                Action::Instead(events) => {
                    key.push(2);
                    events
                }
                Action::Prevent { then } => {
                    key.push(3);
                    then
                }
            };
            // The events name objects by id; their kinds tell the effects of one source apart.
            children
                .iter()
                .map(BusEventKind::of)
                .collect::<Vec<_>>()
                .encode_canonical(&mut key);
            effect.shield.encode_canonical(&mut key);
            for (_, hook) in hooks.shields.iter().filter(|(shield, _)| *shield == id) {
                ends(hook, &mut key);
            }
            let limit = if effect.shield.is_some() {
                MEMORY_WINDOW.unsigned_abs()
            } else {
                1
            };
            let (count, cap) = shields.entry(key).or_insert((0, limit));
            *count = (*count + 1).min(*cap);
        }
        for (key, (count, _)) in shields {
            data.push(2);
            key.encode_canonical(&mut data);
            count.encode_canonical(&mut data);
        }
        data
    }

    /// SRS 12.1 item 1. A number an object remembers can end a chain through an intervening "if"
    /// (CR 603.4) or a condition inside the effect of a triggered ability (CR 608.2c), so the chain is not a mandatory loop (CR 104.4b). Each comparison that reads
    /// one is kept as its distance from the threshold, never the number itself: beyond
    /// [`MEMORY_WINDOW`] the distance stops changing, so a total that grows forever cannot hide a
    /// repeated position. A remembered number that no condition reads is omitted.
    fn condition_position(&self, ordered: &[ObjectId]) -> Vec<u8> {
        let ranks: BTreeMap<ObjectId, u64> = ordered
            .iter()
            .zip(1..)
            .filter(|(id, _)| {
                self.memories
                    .get(**id)
                    .is_some_and(|m| m.choices().next().is_some())
            })
            .map(|(&id, rank)| (id, rank))
            .collect();
        let mut data = Vec::new();
        if ranks.is_empty() {
            return data;
        }
        for reg in self.trigger_registrations() {
            let Some(rank) = ranks.get(&reg.source) else {
                continue;
            };
            let mut ctx = EvalContext::new(reg.controller);
            ctx.source = Some(reg.source);
            let mut distances = Vec::new();
            for condition in trigger_conditions(&reg.ability) {
                self.memory_distances(&ctx, condition, &mut distances);
            }
            if !distances.is_empty() {
                rank.encode_canonical(&mut data);
                reg.ability.base.ability_id.encode_canonical(&mut data);
                distances.encode_canonical(&mut data);
            }
        }
        data
    }

    /// The bounded distance of every comparison in `condition` that reads a remembered number.
    /// One that needs the event's bindings has no value between events and is left out.
    fn memory_distances(&self, ctx: &EvalContext, condition: &PredicateAST, out: &mut Vec<i64>) {
        match condition {
            PredicateAST::And(parts) | PredicateAST::Or(parts) => {
                for part in parts {
                    self.memory_distances(ctx, part, out);
                }
            }
            PredicateAST::Not(part) => self.memory_distances(ctx, part, out),
            PredicateAST::Compare { lhs, rhs, .. } => {
                let (reads, far) = match (reads_memory(lhs), reads_memory(rhs)) {
                    (false, false) => return,
                    (true, false) => ((lhs, rhs), false),
                    (false, true) => ((rhs, lhs), false),
                    (true, true) => ((lhs, rhs), true),
                };
                let value = |v| eval_value(self, ctx, v);
                if let (Ok(a), Ok(b)) = (value(reads.0), value(reads.1)) {
                    // Counting up from zero reaches a literal threshold however far it is.
                    let below = MEMORY_WINDOW
                        .saturating_add(literals(lhs))
                        .saturating_add(literals(rhs));
                    let above = if far { below } else { MEMORY_WINDOW };
                    out.push(a.saturating_sub(b).clamp(-below, above));
                }
            }
            _ => {}
        }
    }
}

/// How far past the threshold of a condition a remembered number still tells two positions
/// apart. A counter that runs down to its threshold from within the window ends its chain; one
/// that keeps moving away repeats its position after this many steps.
const MEMORY_WINDOW: i64 = 32;

/// Every condition of `ability` that decides what it does: its gate, its intervening "if" and
/// those of its instructions.
fn trigger_conditions(ability: &TriggeredAbilityAST) -> Vec<&PredicateAST> {
    let mut out: Vec<_> = ability
        .base
        .condition
        .iter()
        .chain(&ability.intervening_if)
        .collect();
    effect_conditions(&ability.effect, &mut out);
    for mode in ability.modes.iter().flat_map(|m| &m.modes) {
        effect_conditions(&mode.effect, &mut out);
    }
    out
}

/// Every condition of `effect` and its nested bodies, in instruction order.
fn effect_conditions<'a>(effect: &'a [Instruction], out: &mut Vec<&'a PredicateAST>) {
    for instruction in effect {
        match instruction {
            Instruction::If {
                cond,
                then,
                otherwise,
            } => {
                out.push(cond);
                effect_conditions(then, out);
                effect_conditions(otherwise.as_deref().unwrap_or_default(), out);
            }
            Instruction::RepeatWhile { cond, body, .. } => {
                out.push(cond);
                effect_conditions(body, out);
            }
            Instruction::ForEach { body, .. }
            | Instruction::Repeat { body, .. }
            | Instruction::May { body, .. }
            | Instruction::Unless { body, .. } => effect_conditions(body, out),
            Instruction::ChooseMode { modes, .. } => {
                for mode in modes {
                    effect_conditions(&mode.effect, out);
                }
            }
            Instruction::CreateDelayedTrigger {
                trigger, effect, ..
            } => {
                if let Trigger::State(condition) = trigger {
                    out.push(condition);
                }
                effect_conditions(effect, out);
            }
            Instruction::ReflexiveTrigger {
                if_action_taken,
                effect,
            } => {
                effect_conditions(if_action_taken, out);
                effect_conditions(effect, out);
            }
            _ => {}
        }
    }
}

/// Whether `value` reads a number the source remembers. Costs paid for a spell never change and
/// the damage flag of the turn is already in the `turn` component.
fn reads_memory(value: &ValueExpressionAST) -> bool {
    match value {
        ValueExpressionAST::Memory(key) => {
            !key.starts_with("costPaid.") && !key.starts_with("history.")
        }
        ValueExpressionAST::Math { lhs, rhs, .. } => reads_memory(lhs) || reads_memory(rhs),
        _ => false,
    }
}

/// The sum of the sizes of the literals in `value`.
fn literals(value: &ValueExpressionAST) -> i64 {
    match value {
        ValueExpressionAST::Literal(n) => n.saturating_abs(),
        ValueExpressionAST::Math { lhs, rhs, .. } => literals(lhs).saturating_add(literals(rhs)),
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::loops::{LoopConfig, LoopDetector, LoopVerdict, STEP_BUDGET_EXCEEDED};

    /// REQ-LOOP-001, REQ-LAYER-005, REQ-CORE-006: compare every canonical
    /// component with the original per-object read across revisions.
    #[test]
    fn req_loop_001_scoped_layers_preserve_position_bytes() {
        use crate::api::test_support::{P1, P2, defs};
        use crate::layers::{Affected, ContinuousEffect, EffectOrigin, LayerModification};
        use fineprint_dsl::ability::Layer;

        fn check(w: &World) -> LoopComponents {
            let board = Board::of(w);
            let env = GameEnvironment::new(&w.game, &board);
            let expected = w.encode_loop_position(|id| {
                crate::layers::evaluate(w.game.effects(), &env, id).ok()
            });
            assert_eq!(w.loop_position(), expected);
            expected
        }

        let (mut w, permanent) = super::super::host_tests::world(3, 1);
        w.permanents.set_phased_out(permanent, true).unwrap();
        let spell = w.game.issue_card_id().unwrap();
        Arc::make_mut(&mut w.defs).insert(spell, defs().remove(1));
        let stack = w
            .zones
            .create_object(&mut w.ids, spell, P2, MoveRequest::new(ZoneKind::Stack))
            .unwrap();
        w.events.markers_mut().mark_spell_copy(spell);
        let original = check(&w);
        for power in [1, 2] {
            let timestamp = w.game.stamp_resolved_effect().unwrap();
            w.game
                .register_effect(
                    ContinuousEffect {
                        source: None,
                        controller: P1,
                        timestamp,
                        layer: Layer::L7c,
                        is_cda: false,
                        origin: EffectOrigin::Resolved,
                        affected: Affected::Objects([permanent, stack].into_iter().collect()),
                        modification: LayerModification::ModifyPt {
                            power,
                            toughness: 1,
                        },
                    },
                    None,
                )
                .unwrap();
        }
        let boosted = check(&w);
        assert_ne!(boosted["zones"], original["zones"]);
        let restored = w.clone();
        let timestamp = w.game.stamp_resolved_effect().unwrap();
        w.game
            .register_effect(
                ContinuousEffect {
                    source: None,
                    controller: P2,
                    timestamp,
                    layer: Layer::L2,
                    is_cda: false,
                    origin: EffectOrigin::Resolved,
                    affected: Affected::Objects([permanent].into_iter().collect()),
                    modification: LayerModification::SetController(P2),
                },
                None,
            )
            .unwrap();
        let controlled = check(&w);
        assert_ne!(controlled["zones"], boosted["zones"]);
        // Unknown base: preserve the absent-result tag, still evaluate peers.
        Arc::make_mut(&mut w.defs).remove(&spell);
        assert_ne!(check(&w)["zones"], controlled["zones"]);
        assert_eq!(check(&restored), boosted);
    }

    /// REQ-LOOP-001 item 1, CR 602.5b: spent uses count only for a limited ability, never
    /// beyond its limit, so an unlimited ability cannot hide a repeated position.
    #[test]
    fn req_loop_001_activation_uses_are_bounded_by_the_limit() {
        let position = |limits: serde_json::Value, turn: u32, game: u32| {
            let (mut w, land) = super::super::host_tests::world(2, 0);
            let card = w.zones.object(land).unwrap().card;
            let mut ability = serde_json::json!({"kind":"ACTIVATED","abilityId":"act",
                "cost":[{"cost":"TAP_SOURCE"}],
                "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":1}}]});
            if !limits.is_null() {
                ability["limits"] = limits;
            }
            Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].abilities =
                vec![serde_json::from_value(ability).unwrap()];
            for (uses, n) in [(&mut w.play.used_turn, turn), (&mut w.play.used_game, game)] {
                if n > 0 {
                    uses.insert((land, "act".into()), n);
                }
            }
            w.loop_position()
        };
        let none = serde_json::Value::Null;
        assert_eq!(position(none.clone(), 0, 0), position(none, 5, 9));
        let turn = serde_json::json!([{"perTurn":2}]);
        assert_ne!(position(turn.clone(), 0, 0), position(turn.clone(), 1, 1));
        assert_ne!(position(turn.clone(), 1, 1), position(turn.clone(), 2, 2));
        assert_eq!(position(turn.clone(), 2, 2), position(turn.clone(), 2, 7));
        assert_eq!(position(turn.clone(), 0, 0), position(turn, 0, 7));
        let game = serde_json::json!([{"perGame":2}]);
        assert_ne!(position(game.clone(), 0, 0), position(game.clone(), 0, 1));
        assert_eq!(position(game.clone(), 0, 2), position(game, 2, 3));
    }

    /// REQ-LOOP-001 item 1, CR 603.4, 104.4b: a remembered number counts only as far as an
    /// intervening "if" reads it, and stops counting far beyond the threshold.
    #[test]
    fn req_loop_001_remembered_numbers_are_bounded_by_the_condition() {
        use crate::memory::ChoiceValue;
        let position = |condition: serde_json::Value, n: i64| {
            let (mut w, land) = super::super::host_tests::world(2, 0);
            let card = w.zones.object(land).unwrap().card;
            let mut ability = serde_json::json!({"kind":"TRIGGERED","abilityId":"chain",
                "trigger":{"mode":"EVENT","event":{"kind":"LIFE_LOST"}},
                "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":1}}]});
            if !condition.is_null() {
                ability["interveningIf"] = condition;
            }
            Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].abilities =
                vec![serde_json::from_value(ability).unwrap()];
            let memory = w.memories.get_mut_or_default(land);
            memory.set_choice("n", ChoiceValue::Number(n));
            w.loop_position()
        };
        let below = |limit: i64| {
            serde_json::json!({"pred":"COMPARE","cmp":"LT",
                "lhs":{"MEMORY":"n"},"rhs":{"LITERAL":limit}})
        };
        let none = serde_json::Value::Null;
        assert!(!position(none.clone(), 1).contains_key("conditions"));
        assert_eq!(position(none.clone(), 1), position(none, 2));
        // A threshold far away is still counted up to, one step at a time.
        assert_ne!(position(below(1000), 0), position(below(1000), 1));
        assert_ne!(position(below(6), 5), position(below(6), 6));
        // Counting down to it is seen from within the window; beyond it nothing changes.
        assert_ne!(position(below(6), 7), position(below(6), 8));
        assert_eq!(position(below(6), 100), position(below(6), 101));
        assert_eq!(position(below(6), -100), position(below(6), -101));
    }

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
