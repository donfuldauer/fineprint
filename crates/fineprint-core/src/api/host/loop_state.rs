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
use crate::permanent::{AttackState, AttackTarget};
use crate::replacement::{Action, BusEventKind, Modification};
use crate::triggers::{EventField, PendingTrigger, TriggerOrigin};
use fineprint_dsl::ability::{Trigger, TriggeredAbilityAST};
use fineprint_dsl::effect::Instruction;
use fineprint_dsl::expr::{PredicateAST, ValueExpressionAST};
use std::collections::BTreeSet;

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
        // Only whether the first activation has happened can matter to a cost.
        for key in self.play.kind_uses.keys() {
            key.encode_canonical(&mut data);
        }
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
                    Some(AttachTarget::Card(target)) => {
                        data.push(3);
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
        let data = self.used_up_position(&ranks);
        if !data.is_empty() {
            out.insert("used-up-triggers".into(), data);
        }
        let data = self.delayed_position(rank);
        if !data.is_empty() {
            out.insert("delayed".into(), data);
        }
        if !self.play.combat_declarations.is_empty() {
            let mut data = Vec::new();
            for (role, ids) in &self.play.combat_declarations {
                role.encode_canonical(&mut data);
                let mut participants: Vec<_> = ids.iter().map(rank).collect();
                participants.sort_unstable();
                participants.encode_canonical(&mut data);
            }
            out.insert("combat-declarations".into(), data);
        }
        let data = self.combat_position(&ordered, rank);
        if !data.is_empty() {
            out.insert("combat".into(), data);
        }
        let stack = self.play.stack.iter().map(|e| e.id);
        let objects = ordered.iter().copied().chain(stack);
        let data = self.play.links.position(objects, rank);
        if !data.is_empty() {
            out.insert("keyword-links".into(), data);
        }
        let data = self.condition_position(&ordered);
        if !data.is_empty() {
            out.insert("conditions".into(), data);
        }
        let trigger = |p: &PendingTrigger, bytes: &mut Vec<u8>| {
            p.source.as_ref().map(rank).encode_canonical(bytes);
            p.controller.encode_canonical(bytes);
            // A registration number only grows, so the stored ability stands in for it.
            match p.snapshot.as_deref() {
                Some(a)
                    if p.origin == TriggerOrigin::Delayed && a.base.ability_id != p.ability_id =>
                {
                    a.base.ability_id.encode_canonical(bytes);
                    crate::layers::put_typed(bytes, a);
                }
                _ => p.ability_id.encode_canonical(bytes),
            }
            p.optional.encode_canonical(bytes);
            put_bindings(&p.bindings, rank, bytes);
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
                        None if self.play.stack_grave_exile.contains(&entry.id) => 3,
                        None => 0,
                        Some(ExileInstead::Flashback) => 1,
                        Some(ExileInstead::Harmonize) => 2,
                    });
                    if self.play.stack_enters_tapped.contains(&entry.id) {
                        data.push(4);
                    }
                    if self.play.stack_grave_library.contains(&entry.id) {
                        data.push(5);
                    }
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
            // CR 603.2h. Completed choices expire at turn start and never
            // contribute to activation limits for the game.
            let prefix = "turn.accepted.";
            for ((_, key), &count) in self
                .play
                .used_turn
                .range((id, prefix.to_owned())..)
                .take_while(|((source, name), _)| *source == id && name.starts_with(prefix))
            {
                put(2, rank, key, (i64::from(count), 0));
            }
            // The turn's activation uses are a subset of the game's.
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

    /// SRS 12.1 item 1. The state triggers that neither wait nor are on the stack, but can't
    /// trigger again because they were left out for their definition (CR 603.8, docs/DECISIONS.md
    /// "#412" and "#447"). Using one up is progress, so it is not a mandatory loop (CR 104.4b).
    /// Objects are ranks. One whose object or grantor is gone never matters again and is omitted,
    /// so a chain that keeps creating them cannot hide a repeated position. Equal ones all count.
    fn used_up_position(&self, ranks: &BTreeMap<ObjectId, u64>) -> Vec<u8> {
        let play = &self.play;
        let mut used = play.state_triggers.outstanding().peekable();
        if used.peek().is_none() {
            return Vec::new();
        }
        let stacked = play.stack.iter().filter_map(|e| {
            let key = play.state_keys.get(&e.id)?;
            Some((e.source?, key.clone()))
        });
        let waiting = play.waiting.iter().filter_map(|(t, _)| {
            let source = t.source.filter(|_| t.origin == TriggerOrigin::State)?;
            let limit = self.limit_key(source, &t.ability_id);
            Some((source, crate::triggers::state_key(&limit, &t.bindings)))
        });
        let present: BTreeSet<(ObjectId, String)> = stacked.chain(waiting).collect();
        let mut entries: Vec<Vec<u8>> = used
            .filter(|entry| !present.contains(*entry))
            .filter_map(|(source, key)| {
                let mut entry = Vec::new();
                ranks.get(source)?.encode_canonical(&mut entry);
                // The object of a state trigger about each object, if it has one.
                let (key, object) = match key.rsplit_once(crate::triggers::STATE_OBJECT_MARK) {
                    Some((key, id)) => (key, Some(ObjectId::new(id.parse().ok()?))),
                    None => (key.as_str(), None),
                };
                let (name, grantor) = self.ranked_key(*source, key, ranks)?;
                name.encode_canonical(&mut entry);
                grantor.encode_canonical(&mut entry);
                if let Some(object) = object {
                    ranks.get(&object)?.encode_canonical(&mut entry);
                }
                Some(entry)
            })
            .collect();
        // Ids decided the order so far.
        entries.sort_unstable();
        entries.concat()
    }

    /// The ability id in the [`World::limit_key`] `key` of `source`, and what granted the ability:
    /// nothing, an object by its rank, or an effect, whose number only grows, without it. `None` if
    /// the copy can't come back.
    fn ranked_key<'a>(
        &self,
        source: ObjectId,
        key: &'a str,
        ranks: &BTreeMap<ObjectId, u64>,
    ) -> Option<(&'a str, Option<Option<u64>>)> {
        let number = |s: &str| s.parse::<u64>().ok();
        // The id in a definition can look like a key that the engine made.
        let own = || self.triggered(source, key).is_some();
        // A delayed trigger is counted with the others. It is never put on the stack for a state.
        if key.strip_prefix("delayed#").and_then(number).is_some() && !own() {
            return None;
        }
        let granted = key.rsplit_once('@').and_then(|(name, origin)| {
            // What follows `#` only counts the equal copies of one origin.
            let (kind, id) = origin.split('#').next()?.split_once('.')?;
            let id = number(id)?;
            match kind {
                "source" => {
                    let rank = ranks.get(&ObjectId::new(id)).copied().unwrap_or(0);
                    Some((name, Some(rank)))
                }
                "effect" => Some((name, None)),
                _ => None,
            }
        });
        match granted {
            Some((name, grantor)) if !own() => {
                (!self.grantor_gone(key)).then_some((name, Some(grantor)))
            }
            _ => Some((key, None)),
        }
    }

    /// SRS 12.1 item 1. A chain that uses up shields (CR 615.7, 701.19a) or waits for scheduled
    /// returns from exile (CR 610.3) ends by itself, so it is not a mandatory loop (CR 104.4b).
    /// Objects are ranks, and an entry about an object that no longer exists is omitted. Equal
    /// shields count only up to [`MEMORY_WINDOW`] and equal effects without a use limit once, so
    /// a chain that keeps adding them cannot hide a repeated position.
    fn pending_position(&self, ranks: &BTreeMap<ObjectId, u64>) -> Vec<u8> {
        let rank = |id: ObjectId| ranks.get(&id).copied().unwrap_or(0);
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
            put_ranked_expiry(hook, rank, &mut data);
        }
        // Only the order of the events counts, never their growing position in the log.
        let mut last = None;
        for (at, ret) in hooks.due.iter().filter(|(_, ret)| waits(ret)) {
            data.push(1);
            (last.replace(*at) == Some(*at)).encode_canonical(&mut data);
            exiled(ret, &mut data);
        }
        for (key, (count, cap)) in self.counted_shields(rank) {
            data.push(2);
            key.encode_canonical(&mut data);
            count.min(cap).encode_canonical(&mut data);
        }
        data
    }

    /// The live replacement and prevention effects by what they are, with how many of each there
    /// are and up to how many the position counts.
    fn counted_shields(
        &self,
        rank: impl Fn(ObjectId) -> u64 + Copy,
    ) -> BTreeMap<Vec<u8>, (u64, u64)> {
        let hooks = &self.play.hooks;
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
            if let Some(player) = self.replacements.gain_prevented_life.get(&id) {
                key.extend_from_slice(b"gainPreventedLife");
                player.encode_canonical(&mut key);
            }
            if let Some(then) = self.replacements.regeneration_then.get(&id) {
                key.extend_from_slice(b"regenerationThen");
                rank(then.source).encode_canonical(&mut key);
                then.controller.encode_canonical(&mut key);
                then.player.encode_canonical(&mut key);
                crate::layers::put_typed(&mut key, &then.effect);
            }
            if let Some(group) = self.replacements.live_prevention.get(&id) {
                key.extend_from_slice(b"livePrevention");
                group.encode_canonical(&mut key);
            }
            if let Some((source, quality)) = self.replacements.chosen_sources.get(&id) {
                key.extend_from_slice(b"chosenDamageSource");
                rank(*source).encode_canonical(&mut key);
                crate::layers::put_typed(&mut key, quality);
            }
            if let Some(sources) = self.replacements.damage_sources.get(&id) {
                key.extend_from_slice(b"damageSources");
                let mut relative: Vec<_> = sources.iter().copied().map(rank).collect();
                relative.sort_unstable();
                relative.encode_canonical(&mut key);
            }
            if let Some(targets) = self.replacements.damage_targets.get(&id) {
                use crate::events::DamageTarget;
                key.extend_from_slice(b"damageTargets");
                let mut relative: Vec<_> = targets
                    .iter()
                    .map(|target| match target {
                        DamageTarget::Object(id) => DamageTarget::Object(ObjectId::new(rank(*id))),
                        player => *player,
                    })
                    .collect();
                relative.sort_unstable();
                relative.encode_canonical(&mut key);
            }
            effect.contained.encode_canonical(&mut key);
            let children = match &effect.action {
                Action::Modify(change) => {
                    key.push(0);
                    match change {
                        Modification::SetDamageTarget(crate::events::DamageTarget::Object(id)) => {
                            Modification::SetDamageTarget(crate::events::DamageTarget::Object(
                                ObjectId::new(rank(*id)),
                            ))
                        }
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
                put_ranked_expiry(hook, rank, &mut key);
            }
            let limit = if effect.shield.is_some() {
                MEMORY_WINDOW.unsigned_abs()
            } else {
                1
            };
            shields.entry(key).or_insert((0, limit)).0 += 1;
        }
        shields
    }

    /// SRS 12.1 item 1. A delayed triggered ability without a stated duration triggers only once
    /// (CR 603.7b), so a chain that uses them up ends by itself and is not a mandatory loop
    /// (CR 104.4b). Equal ones count only up to [`MEMORY_WINDOW`] and equal ones with a duration
    /// once, so a chain that keeps creating them cannot hide a repeated position. Uses count
    /// only as far as a limit reads them. A departed object has rank 0.
    fn delayed_position(&self, rank: impl Fn(&ObjectId) -> u64 + Copy) -> Vec<u8> {
        let mut data = Vec::new();
        for (key, (count, cap)) in self.counted_delayed(rank) {
            key.encode_canonical(&mut data);
            count.min(cap).encode_canonical(&mut data);
        }
        data
    }

    /// The delayed triggered abilities by what they are, with how many of each there are and up
    /// to how many the position counts.
    fn counted_delayed(
        &self,
        rank: impl Fn(&ObjectId) -> u64 + Copy,
    ) -> BTreeMap<Vec<u8>, (u64, u64)> {
        let mut entries: BTreeMap<Vec<u8>, (u64, u64)> = BTreeMap::new();
        let turn = self.game.turn().turn_number();
        for d in self.play.hooks.flow.delayed.entries(turn) {
            let mut key = Vec::new();
            rank(&d.source).encode_canonical(&mut key);
            d.controller.encode_canonical(&mut key);
            crate::layers::put_typed(&mut key, d.ability);
            put_bindings(d.captured, rank, &mut key);
            d.one_shot.encode_canonical(&mut key);
            let cap = |used: u32, limit: Option<u32>| limit.map_or(0, |n| used.min(n));
            let limit = d.ability.limit;
            cap(d.uses.0, limit.and_then(|l| l.per_turn)).encode_canonical(&mut key);
            cap(d.uses.1, limit.and_then(|l| l.per_game)).encode_canonical(&mut key);
            let most = if d.one_shot {
                MEMORY_WINDOW.unsigned_abs()
            } else {
                1
            };
            entries.entry(key).or_insert((0, most)).0 += 1;
        }
        entries
    }

    /// SRS 12.1 item 1; CR 603.7b, 615.7. The exact numbers of equal shields and one-shot delayed
    /// triggers where the position stops counting them: a chain that uses them up ends by itself.
    /// Usually there are too few for that, and then nothing is ranked or encoded.
    pub(super) fn reserves(&self) -> BTreeMap<Vec<u8>, u64> {
        let many = |n: usize| i64::try_from(n).unwrap_or(i64::MAX) > MEMORY_WINDOW;
        let (shields, delayed) = (
            many(self.replacements.ids().len()),
            many(self.play.hooks.flow.delayed.len()),
        );
        if !shields && !delayed {
            return BTreeMap::new();
        }
        let mut ranks = BTreeMap::new();
        for id in crate::turn::HeartbeatHost::loop_objects(self) {
            let next = ranks.len() as u64 + 1;
            ranks.entry(id).or_insert(next);
        }
        let rank = |id: ObjectId| ranks.get(&id).copied().unwrap_or(0);
        let mut out = BTreeMap::new();
        let mut keep = |tag: u8, counted: BTreeMap<Vec<u8>, (u64, u64)>| {
            for (mut key, (count, cap)) in counted {
                if cap > 1 && count > cap {
                    key.push(tag);
                    out.insert(key, count);
                }
            }
        };
        if shields {
            keep(0, self.counted_shields(rank));
        }
        if delayed {
            keep(1, self.counted_delayed(|id| rank(*id)));
        }
        out
    }

    /// SRS 12.1 item 1. Who attacks what (CR 508.1k), who blocks whom (CR 509.1g), who is
    /// blocked (CR 509.1h) and whether the first of two damage steps has begun (CR 510.4), until
    /// the combat ends (CR 511.3). An attacker that left combat (CR 506.4) has rank 0.
    fn combat_position(
        &self,
        ordered: &[ObjectId],
        rank: impl Fn(&ObjectId) -> u64 + Copy,
    ) -> Vec<u8> {
        let mut data = Vec::new();
        for id in ordered {
            let Some(combat) = self.permanents.get(*id).map(|p| p.combat()) else {
                continue;
            };
            let blocking: BTreeSet<u64> = combat.blocking.iter().map(rank).collect();
            if combat.attack == AttackState::NotAttacking && blocking.is_empty() && !combat.blocked
            {
                continue;
            }
            rank(id).encode_canonical(&mut data);
            match combat.attack {
                AttackState::NotAttacking => data.push(0),
                AttackState::Attacking(None) => data.push(1),
                AttackState::Attacking(Some(AttackTarget::Player(player))) => {
                    data.push(2);
                    player.encode_canonical(&mut data);
                }
                AttackState::Attacking(Some(AttackTarget::Permanent(target))) => {
                    data.push(3);
                    rank(&target).encode_canonical(&mut data);
                }
            }
            blocking.encode_canonical(&mut data);
            combat.blocked.encode_canonical(&mut data);
        }
        if self.play.combat.damage_begun() {
            // No permanent has this rank.
            0u64.encode_canonical(&mut data);
        }
        data
    }

    /// SRS 12.1 item 1. A number an object remembers can end a chain through an intervening "if"
    /// (CR 603.4) or a condition inside the effect of a triggered ability (CR 608.2c), so the chain is not a mandatory loop (CR 104.4b). Each comparison that reads
    /// one is kept as its distance from the threshold, never the number itself: beyond
    /// [`MEMORY_WINDOW`] the distance stops changing, so a total that grows forever cannot hide a
    /// repeated position. A remembered number that no condition reads is omitted. The turn's history
    /// and the count of an ability's resolutions this turn (CR 707.10b) are such numbers too.
    fn condition_position(&self, ordered: &[ObjectId]) -> Vec<u8> {
        let ranks: BTreeMap<ObjectId, u64> = ordered.iter().copied().zip(1..).collect();
        let mut data = Vec::new();
        let read = |source: ObjectId, controller: PlayerId, ability: &TriggeredAbilityAST| {
            let mut ctx = EvalContext::new(controller);
            ctx.source = Some(source);
            let resolutions = &self.play.ability_resolutions;
            for ((_, key), &n) in resolutions
                .range((source, String::new())..)
                .take_while(|((id, _), _)| *id == source)
            {
                ctx.chosen
                    .insert(key.clone(), crate::interp::ChosenValue::Number(n));
            }
            let mut distances = Vec::new();
            for condition in trigger_conditions(ability) {
                self.memory_distances(&ctx, condition, &mut distances);
            }
            distances
        };
        let delayed = &self.play.hooks.flow.delayed;
        for reg in self.trigger_registrations() {
            let id = &reg.ability.base.ability_id;
            let Some(rank) = ranks.get(&reg.source) else {
                continue;
            };
            if delayed.captured(reg.source, id).is_some() {
                continue;
            }
            let distances = read(reg.source, reg.controller, &reg.ability);
            if !distances.is_empty() {
                rank.encode_canonical(&mut data);
                id.encode_canonical(&mut data);
                distances.encode_canonical(&mut data);
            }
        }
        // Delayed abilities have only a growing registration number, so they are
        // listed by what they are, equal ones once: `delayed` holds how many there are.
        let mut conditions = BTreeSet::new();
        for d in delayed.entries(self.game.turn().turn_number()) {
            let Some(rank) = ranks.get(&d.source) else {
                continue;
            };
            let distances = read(d.source, d.controller, d.ability);
            if !distances.is_empty() {
                let mut key = Vec::new();
                rank.encode_canonical(&mut key);
                d.ability.base.ability_id.encode_canonical(&mut key);
                d.controller.encode_canonical(&mut key);
                crate::layers::put_typed(&mut key, d.ability);
                distances.encode_canonical(&mut key);
                conditions.insert(key);
            }
        }
        data.extend(conditions.into_iter().flatten());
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

/// The bound values, objects by `rank`.
fn put_bindings(
    bindings: &BTreeMap<String, EventField>,
    rank: impl Fn(&ObjectId) -> u64 + Copy,
    bytes: &mut Vec<u8>,
) {
    (bindings.len() as u64).encode_canonical(bytes);
    for (k, b) in bindings {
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
            EventField::Players(ids) => {
                bytes.push(4);
                ids.encode_canonical(bytes);
            }
            EventField::Value(value) => {
                bytes.push(2);
                crate::layers::put_typed(bytes, value);
            }
        }
    }
}

/// `hook` with ranks for object ids.
fn put_ranked_expiry(hook: &ExpiryHook, rank: impl Fn(ObjectId) -> u64, out: &mut Vec<u8>) {
    let ranked = |id: ObjectId| ObjectId::new(rank(id));
    let hook = match hook {
        ExpiryHook::SourceLeavesBattlefield(id) => ExpiryHook::SourceLeavesBattlefield(ranked(*id)),
        ExpiryHook::PlayerStopsControlling { object, player } => {
            ExpiryHook::PlayerStopsControlling {
                object: ranked(*object),
                player: *player,
            }
        }
        other => other.clone(),
    };
    super::play::encode_expiry(&hook, out);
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

/// The eventual target choice may depend on a memory threshold.
fn target_conditions<'a>(
    targets: Option<&'a [fineprint_dsl::ability::TargetSlotAST]>,
    out: &mut Vec<&'a PredicateAST>,
) {
    for target in targets.into_iter().flatten() {
        if let fineprint_dsl::expr::ObjectSelectorAST::Filter(filter) = &target.selector
            && let Some(pred) = &filter.predicate
        {
            out.push(pred);
        }
    }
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
            Instruction::DealDamageGroup { body }
            | Instruction::LibraryUntil { body, .. }
            | Instruction::RandomTrial { body, .. }
            | Instruction::FollowDamage { body, .. }
            | Instruction::FollowMove { body, .. }
            | Instruction::ChooseFrom { body, .. }
            | Instruction::ForEach { body, .. }
            | Instruction::Repeat { body, .. }
            | Instruction::May { body, .. } => effect_conditions(body, out),
            Instruction::Unless { body, if_paid, .. } => {
                effect_conditions(body, out);
                effect_conditions(if_paid.as_deref().unwrap_or_default(), out);
            }
            Instruction::ChooseMode { modes, .. } => {
                for mode in modes {
                    effect_conditions(&mode.effect, out);
                }
            }
            Instruction::CreateDelayedTrigger {
                trigger,
                effect,
                targets,
                ..
            } => {
                target_conditions(targets.as_deref(), out);
                if let Trigger::State(condition) = trigger {
                    out.push(condition);
                }
                if let Trigger::StateEach {
                    each: fineprint_dsl::expr::ObjectSelectorAST::Filter(f),
                    ..
                } = trigger
                {
                    out.extend(f.predicate.as_deref());
                }
                effect_conditions(effect, out);
            }
            Instruction::Regenerate {
                then: Some(then), ..
            } => effect_conditions(then, out),
            Instruction::ReflexiveTrigger {
                if_action_taken,
                effect,
                targets,
                modes,
                ..
            } => {
                for mode in modes.iter().flat_map(|set| &set.modes) {
                    target_conditions(mode.targets.as_deref(), out);
                    effect_conditions(&mode.effect, out);
                }
                effect_conditions(if_action_taken, out);
                target_conditions(targets.as_deref(), out);
                effect_conditions(effect, out);
            }
            _ => {}
        }
    }
}

/// Whether `value` reads a number the source remembers or the turn's history. Costs paid for a spell never change and
/// the damage flag of the turn is already in the `turn` component.
fn reads_memory(value: &ValueExpressionAST) -> bool {
    match value {
        ValueExpressionAST::Memory(key) => {
            !key.starts_with("costPaid.") && !key.starts_with("history.")
        }
        ValueExpressionAST::History(_) => true,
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
    use crate::api::test_support::{P1, P2};
    use crate::layers::{Affected, ContinuousEffect, EffectOrigin, LayerModification};
    use crate::loops::{LoopConfig, LoopDetector, LoopVerdict, STEP_BUDGET_EXCEEDED};
    use crate::triggers::{StateView, TriggerRegistration};
    use fineprint_base::ids::EffectId;
    use fineprint_dsl::ability::Layer;
    use fineprint_dsl::card::AbilityAST;

    /// REQ-LOOP-001, REQ-LAYER-005, REQ-CORE-006: compare every canonical
    /// component with the original per-object read across revisions.
    #[test]
    fn req_loop_001_scoped_layers_preserve_position_bytes() {
        use crate::api::test_support::defs;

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

    /// REQ-LOOP-001 item 1, CR 603.4, 104.4b, 707.10b: the turn's history and the number of times
    /// an ability has resolved this turn count like remembered numbers.
    #[test]
    fn req_loop_001_history_and_resolutions_are_bounded_by_the_condition() {
        let key = "ability.resolutionThisTurn.chain";
        let position = |history: bool, n: i64| {
            let (mut w, land) = super::super::host_tests::world(2, 0);
            let value = if history {
                serde_json::json!({"HISTORY":{"SPELLS_CAST_THIS_TURN":{"player":{"ref":"CONTROLLER"}}}})
            } else {
                serde_json::json!({"MEMORY":key})
            };
            let ability = serde_json::json!({"kind":"TRIGGERED","abilityId":"chain",
                "trigger":{"mode":"EVENT","event":{"kind":"LIFE_LOST"}},
                "effect":[{"op":"IF","cond":{"pred":"COMPARE","cmp":"GE","lhs":value,
                    "rhs":{"LITERAL":5}},"then":[{"op":"GAIN_LIFE",
                    "player":{"ref":"CONTROLLER"},"amount":{"LITERAL":1}}]}]});
            print(&mut w, land, serde_json::from_value(ability).unwrap());
            if history {
                let turn = w.game.turn().turn_number();
                for _ in 0..n {
                    let history = w.events.history_mut();
                    history.record_spell_cast(turn, PlayerId::new(1));
                }
            } else {
                w.play.ability_resolutions.insert((land, key.into()), n);
            }
            w.loop_position()
        };
        for history in [true, false] {
            for n in 1..5 {
                assert_ne!(position(history, n), position(history, n + 1));
            }
            // Far past the threshold nothing changes, so a real loop is still found.
            assert_eq!(position(history, 100), position(history, 101));
        }
    }

    /// No events; every intervening "if" holds.
    struct NoEvents;
    impl crate::triggers::TriggerEnv for NoEvents {
        fn registrations(&self, _: StateView) -> Vec<TriggerRegistration> {
            vec![]
        }
        fn object_matches(
            &self,
            _: StateView,
            _: &TriggerRegistration,
            _: ObjectId,
            _: &fineprint_dsl::expr::ObjectSelectorAST,
        ) -> bool {
            false
        }
        fn player_matches(
            &self,
            _: StateView,
            _: &TriggerRegistration,
            _: PlayerId,
            _: &fineprint_dsl::expr::PlayerGroup,
        ) -> bool {
            false
        }
        fn predicate_holds(
            &self,
            _: StateView,
            _: &TriggerRegistration,
            _: &PredicateAST,
            _: Option<&EventField>,
        ) -> bool {
            false
        }
        fn condition_holds(
            &self,
            _: StateView,
            _: &TriggerRegistration,
            _: &PredicateAST,
            _: &BTreeMap<String, EventField>,
        ) -> bool {
            true
        }
        fn is_visible_to_all(&self, _: ObjectId) -> bool {
            true
        }
    }

    /// "At the beginning of the end step, gain `n` life", with the members of `extra`.
    fn at_end_step(n: i64, extra: serde_json::Value) -> TriggeredAbilityAST {
        let mut ability = serde_json::json!({"kind":"TRIGGERED","abilityId":"delayed",
            "trigger":{"mode":"PHASE_STEP","step":"END","whose":{"ref":"CONTROLLER"}},
            "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":n}}]});
        for (key, value) in extra.as_object().into_iter().flatten() {
            ability[key] = value.clone();
        }
        match serde_json::from_value(ability).unwrap() {
            AbilityAST::Triggered(ability) => ability,
            other => panic!("{other:?}"),
        }
    }

    /// Another permanent of P1 with the card of `like`.
    fn add_permanent(w: &mut World, like: ObjectId) -> ObjectId {
        let def = w.defs[&w.zones.object(like).unwrap().card].clone();
        let card = w.game.issue_card_id().unwrap();
        Arc::make_mut(&mut w.defs).insert(card, def);
        let to = MoveRequest::new(ZoneKind::Battlefield);
        let id = w.zones.create_object(&mut w.ids, card, P1, to).unwrap();
        w.permanents.enter(id, P1, 0).unwrap();
        id
    }

    /// A state trigger `id` whose condition always holds. Its only mode has a cost if `costed`.
    fn stateful(id: &str, costed: bool) -> AbilityAST {
        let mut mode = serde_json::json!({"id":"m","effect":[{"op":"GAIN_LIFE",
            "player":{"ref":"CONTROLLER"},"amount":{"LITERAL":1}}]});
        if costed {
            mode["cost"] = serde_json::json!([{"cost":"TAP_SOURCE"}]);
        }
        serde_json::from_value(serde_json::json!({"kind":"TRIGGERED","abilityId":id,
            "trigger":{"mode":"STATE","state":{"pred":"COMPARE","cmp":"EQ",
                "lhs":{"LITERAL":0},"rhs":{"LITERAL":0}}},
            "effect":[],"modes":{"min":1,"max":1,"modes":[mode]}}))
        .unwrap()
    }

    fn print(w: &mut World, id: ObjectId, ability: AbilityAST) {
        let card = w.zones.object(id).unwrap().card;
        Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].abilities = vec![ability];
    }

    /// Grants the costed state trigger `t` to `id` by an effect.
    fn grant(w: &mut World, id: ObjectId) -> EffectId {
        grant_ability(w, id, stateful("t", true))
    }

    /// Grants `ability` to `id` by an effect.
    fn grant_ability(w: &mut World, id: ObjectId, ability: AbilityAST) -> EffectId {
        let timestamp = w.game.stamp_resolved_effect().unwrap();
        let effect = ContinuousEffect {
            source: None,
            controller: P1,
            timestamp,
            layer: Layer::L6,
            is_cda: false,
            origin: EffectOrigin::Resolved,
            affected: Affected::Objects([id].into()),
            modification: LayerModification::AddAbility(ability),
        };
        w.game.register_effect(effect, None).unwrap()
    }

    /// Makes `id` the kind of permanent to which a static ability of `by` grants `t`, `n` times.
    fn grant_by(w: &mut World, id: ObjectId, by: ObjectId, n: usize) {
        let card = w.zones.object(id).unwrap().card;
        Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].card_types =
            vec!["Artifact".into()];
        let effect = serde_json::json!({"type":"CHAR","layer":"6",
            "affected":{"zones":["BATTLEFIELD"],"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}},
            "modification":{"op":"ADD_ABILITY","ability":stateful("t", true)}});
        let ability = serde_json::json!({"kind":"STATIC","abilityId":"grants",
            "effects":vec![effect; n]});
        print(w, by, serde_json::from_value(ability).unwrap());
        let entered = crate::layers::StampReason::EntersZone;
        w.game.stamp_object(by, entered).unwrap();
        w.rebuild_statics().unwrap();
    }

    /// Puts the state triggers on the stack and returns the component of those that are used up.
    fn place(w: &mut World) -> Option<Vec<u8>> {
        w.stack_waiting(&[P1, P2], &mut ChoiceContext::auto_default())
            .unwrap();
        used_up(w)
    }

    fn used_up(w: &World) -> Option<Vec<u8>> {
        w.loop_position().remove("used-up-triggers")
    }

    /// REQ-LOOP-001, REQ-EVENT-002, REQ-CORE-006, CR 603.8, 104.4b: only a state trigger that is used
    /// up without an instance is part of the position. One that waits, is on the stack or has left
    /// it adds nothing.
    #[test]
    fn req_loop_001_req_event_002_only_used_up_state_triggers_are_in_the_position() {
        // A granted one is known by a key that names its grantor, not by its id.
        for granted in [false, true] {
            let (mut w, land) = super::super::host_tests::world(2, 0);
            assert_eq!(used_up(&w), None);
            if granted {
                grant_ability(&mut w, land, stateful("t", false));
            } else {
                print(&mut w, land, stateful("t", false));
            }
            assert_eq!(place(&mut w), None);
            let entry = w.play.stack.last().cloned().expect("on the stack");
            let mut waits = w.clone();
            waits.play.stack.clear();
            waits.play.state_keys.clear();
            // Without its instance the same entry would count.
            assert!(used_up(&waits).is_some());
            let crate::resolve::EntryKind::Triggered(t) = entry.kind else {
                panic!("a trigger")
            };
            let snapshot = t.snapshot.as_deref().cloned().unwrap();
            waits.play.waiting.push((t, snapshot));
            assert_eq!(used_up(&waits), None);
            w.pop_entry(entry.id);
            assert_eq!(used_up(&w), None);
        }

        let (mut w, land) = super::super::host_tests::world(2, 0);
        print(&mut w, land, stateful("t", true));
        let before = w.loop_position();
        assert!(place(&mut w).is_some());
        assert!(w.play.stack.is_empty() && w.play.waiting.is_empty());
        let mut after = w.loop_position();
        assert_ne!(after, before);
        after.remove("used-up-triggers");
        assert_eq!(after, before, "nothing else tells them apart");
    }

    /// REQ-LOOP-001, CR 603.8, 104.4b: what can't come back is no part of the position, so a chain
    /// that creates it again and again is still found.
    #[test]
    fn req_loop_001_used_up_state_triggers_of_what_is_gone_are_omitted() {
        let (mut w, land) = super::super::host_tests::world(2, 0);
        print(&mut w, land, stateful("t", true));
        assert!(place(&mut w).is_some());
        w.move_card(land, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
            .unwrap();
        assert_eq!(used_up(&w), None, "the object is gone");

        let (mut w, land) = super::super::host_tests::world(2, 0);
        let effect = grant(&mut w, land);
        assert!(place(&mut w).is_some());
        assert!(w.game.remove_effect(effect));
        assert_eq!(used_up(&w), None, "the effect is gone");

        let (mut w, land) = super::super::host_tests::world(2, 0);
        let other = add_permanent(&mut w, land);
        grant_by(&mut w, land, other, 1);
        assert!(place(&mut w).is_some());
        print(&mut w, other, stateful("other", false));
        w.rebuild_statics().unwrap();
        assert!(w.game.effects().is_empty());
        assert!(used_up(&w).is_some(), "its source can grant it again");
        w.move_card(other, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
            .unwrap();
        assert_eq!(used_up(&w), None, "the source of the effect is gone");
    }

    /// REQ-LOOP-001, REQ-CORE-006, CR 603.8, 113.2c: numbers that only grow don't tell two
    /// positions apart. Objects by their place, abilities and the number of equal copies do.
    #[test]
    fn req_loop_001_req_core_006_used_up_state_triggers_have_no_raw_ids() {
        #[derive(Clone, Copy)]
        enum By {
            Print,
            Effect,
            /// The id of the granted ability has an `@` itself.
            EffectAt,
            First,
            Second,
        }
        // Three equal permanents, after `skip` ids were used; the grants are for `on`.
        let state = |skip: usize, on: usize, by: &[By]| {
            let (mut w, land) = super::super::host_tests::world(2, 0);
            for _ in 0..skip {
                w.ids.issue().unwrap();
                let effect = grant(&mut w, land);
                assert!(w.game.remove_effect(effect));
            }
            let all = [(); 3].map(|()| add_permanent(&mut w, land));
            let mut statics = [0; 2];
            for by in by {
                match by {
                    By::Print => print(&mut w, all[on], stateful("t", true)),
                    By::Effect => {
                        grant(&mut w, all[on]);
                    }
                    By::EffectAt => {
                        grant_ability(&mut w, all[on], stateful("t@x", true));
                    }
                    By::First => statics[0] += 1,
                    By::Second => statics[1] += 1,
                }
            }
            for (by, n) in all.into_iter().zip(statics).filter(|(_, n)| *n > 0) {
                grant_by(&mut w, all[on], by, n);
            }
            let raw: Vec<_> = w.play.state_triggers.outstanding().cloned().collect();
            assert!(raw.is_empty());
            let used = place(&mut w).expect("used up");
            let raw: Vec<_> = w.play.state_triggers.outstanding().cloned().collect();
            assert_eq!(raw.len(), by.len(), "{raw:?}");
            (used, raw)
        };
        let cases: [(usize, &[By]); 9] = [
            (2, &[By::Print]),
            (1, &[By::Print]),
            (2, &[By::Effect]),
            (2, &[By::EffectAt]),
            (2, &[By::Effect, By::Effect]),
            (2, &[By::First]),
            (2, &[By::Second]),
            (2, &[By::First, By::First]),
            (2, &[By::First, By::Second]),
        ];
        let mut seen = BTreeSet::new();
        for (i, (on, by)) in cases.into_iter().enumerate() {
            let (used, raw) = state(0, on, by);
            // As text, the ids 9 and 10 compare in the other order than most.
            for skip in 1..=10 {
                let (again, other) = state(skip, on, by);
                assert_ne!(raw, other, "{i}");
                assert_eq!(used, again, "{i}: {raw:?} {other:?}");
            }
            assert!(seen.insert(used), "{i} is told apart");
        }
        // The same effect once more, after the first is gone.
        let (mut w, land) = super::super::host_tests::world(2, 0);
        let first = grant(&mut w, land);
        let used = place(&mut w);
        assert!(used.is_some() && w.game.remove_effect(first));
        grant(&mut w, land);
        assert_eq!(place(&mut w), used);
    }

    /// REQ-LOOP-001, REQ-EVENT-002, R12, CR 603.8: the ability id of a definition can look like a key
    /// with an origin or like a delayed trigger. It is still that ability.
    #[test]
    fn req_loop_001_used_up_ability_ids_that_look_like_keys_count() {
        let names = [
            "t",
            "t@source.99999",
            "t@effect.99999",
            "t@effect.99999#1",
            "t@effect.x",
            "t@other.99999",
            "t@",
            "delayed#7",
        ];
        let mut seen = BTreeSet::new();
        for name in names {
            let (mut w, land) = super::super::host_tests::world(2, 0);
            print(&mut w, land, stateful(name, true));
            let used = place(&mut w).unwrap_or_else(|| panic!("{name}"));
            assert!(seen.insert(used), "{name}");
        }
        // While the object doesn't show the ability, an id that names no origin of the engine is
        // still that of the definition, whole.
        for name in ["t", "t@host.1", "t@effect.x", "t@"] {
            let (mut w, land) = super::super::host_tests::world(2, 0);
            print(&mut w, land, stateful(name, true));
            let used = place(&mut w);
            assert!(used.is_some(), "{name}");
            w.permanents.set_face_down(land, true).unwrap();
            assert!(w.triggered(land, name).is_none(), "{name}");
            assert_eq!(used_up(&w), used, "{name}");
        }
    }

    /// REQ-LOOP-001, REQ-EVENT-002, CR 603.7, 603.8, 104.4b: a delayed ability that watches a state is
    /// never put on the stack, and its number only grows. A chain that creates one each time is
    /// still found once the position stops counting them.
    #[test]
    fn req_loop_001_delayed_state_triggers_do_not_hide_a_repeat() {
        let position = |n: usize| {
            let (mut w, land) = super::super::host_tests::world(2, 0);
            let AbilityAST::Triggered(ability) = stateful("t", false) else {
                unreachable!()
            };
            for _ in 0..n {
                let delayed = &mut w.play.hooks.flow.delayed;
                delayed.register(land, P1, ability.clone(), BTreeMap::new(), true);
                assert_eq!(place(&mut w), None);
            }
            assert_eq!(w.play.state_triggers.outstanding().count(), n);
            w.loop_position()
        };
        assert_eq!(position(40), position(41));
    }

    /// The labels of every two states whose positions are equal.
    fn equal_pairs(states: &[(&'static str, LoopComponents)]) -> Vec<(&'static str, &'static str)> {
        let mut out = vec![];
        for (i, (a, x)) in states.iter().enumerate() {
            let same = states[i + 1..].iter().filter(|(_, y)| x == y);
            out.extend(same.map(|(b, _)| (*a, *b)));
        }
        out
    }

    /// REQ-LOOP-001, REQ-CORE-006: without delayed triggers and outside combat the position has
    /// neither component, so it is what it was before they existed.
    #[test]
    fn req_loop_001_req_core_006_delayed_and_combat_are_absent_when_empty() {
        let (mut w, land) = super::super::host_tests::world(2, 0);
        let empty = w.loop_position();
        assert!(!empty.contains_key("delayed") && !empty.contains_key("combat"));
        let attack = AttackState::Attacking(Some(AttackTarget::Player(P2)));
        w.permanents.set_attack(land, attack).unwrap();
        w.finish_combat();
        let delayed = &mut w.play.hooks.flow.delayed;
        let ability = at_end_step(1, serde_json::Value::Null);
        let id = delayed.register(land, P1, ability, BTreeMap::new(), true);
        delayed.fire(&NoEvents, 1, id).unwrap();
        assert_eq!(w.loop_position(), empty);
    }

    /// REQ-LOOP-001, REQ-EVENT-002, CR 104.4b, 603.7a, 603.7c: what a delayed trigger is and
    /// what it captured are part of the position.
    #[test]
    fn req_loop_001_req_event_002_delayed_triggers_are_told_apart() {
        let (w, land) = super::super::host_tests::world(2, 1);
        let hand = w.zones.contents(ZoneId::Hand(P1))[0];
        let gone = ObjectId::new(9_999);
        let none = serde_json::Value::Null;
        let with = |entries: Vec<(ObjectId, PlayerId, i64, Option<EventField>, bool)>| {
            let mut w = w.clone();
            for (source, controller, n, captured, one_shot) in entries {
                let captured = captured.map(|c| ("$it".into(), c)).into_iter().collect();
                let ability = at_end_step(n, none.clone());
                let delayed = &mut w.play.hooks.flow.delayed;
                delayed.register(source, controller, ability, captured, one_shot);
            }
            w.loop_position()
        };
        let object = |id| Some(EventField::Object(id));
        let states = [
            ("none", with(vec![])),
            ("one", with(vec![(land, P1, 1, None, true)])),
            ("duration", with(vec![(land, P1, 1, None, false)])),
            ("controller", with(vec![(land, P2, 1, None, true)])),
            ("ability", with(vec![(land, P1, 2, None, true)])),
            ("source", with(vec![(hand, P1, 1, None, true)])),
            ("source gone", with(vec![(gone, P1, 1, None, true)])),
            ("land", with(vec![(land, P1, 1, object(land), true)])),
            ("hand", with(vec![(land, P1, 1, object(hand), true)])),
            ("object gone", with(vec![(land, P1, 1, object(gone), true)])),
            (
                "objects",
                with(vec![(
                    land,
                    P1,
                    1,
                    Some(EventField::Objects(vec![land, hand])),
                    true,
                )]),
            ),
            (
                "player",
                with(vec![(land, P1, 1, Some(EventField::Player(P2)), true)]),
            ),
            (
                "two",
                with(vec![(land, P1, 1, None, true), (land, P1, 2, None, true)]),
            ),
        ];
        assert_eq!(equal_pairs(&states), []);
        // The order of registration and the id of a departed object say nothing.
        assert_eq!(
            with(vec![(land, P1, 2, None, true), (land, P1, 1, None, true)]),
            states[12].1
        );
        let other = ObjectId::new(8_888);
        assert_eq!(with(vec![(other, P1, 1, None, true)]), states[6].1);
        assert_eq!(with(vec![(land, P1, 1, object(other), true)]), states[9].1);
    }

    /// REQ-LOOP-001, REQ-EVENT-002, CR 104.4b, 603.7b: equal one-shot delayed triggers are used
    /// up one by one, so they count up to 32; one with a stated duration is not used up, so
    /// equal ones count once.
    #[test]
    fn req_loop_001_req_event_002_equal_delayed_triggers_count_up_to_a_cap() {
        let position = |copies: usize, one_shot: bool| {
            let (mut w, land) = super::super::host_tests::world(2, 0);
            for _ in 0..copies {
                let ability = at_end_step(1, serde_json::Value::Null);
                let delayed = &mut w.play.hooks.flow.delayed;
                delayed.register(land, P1, ability, BTreeMap::new(), one_shot);
            }
            w.loop_position()
        };
        assert_ne!(position(1, true), position(2, true));
        assert_ne!(position(31, true), position(32, true));
        assert_eq!(position(32, true), position(33, true));
        assert_eq!(position(32, true), position(70, true));
        assert_ne!(position(0, false), position(1, false));
        assert_eq!(position(1, false), position(2, false));
    }

    /// REQ-LOOP-001, REQ-EVENT-002, CR 104.4b, 603.7b: the uses of a delayed trigger count only
    /// as far as its limit reads them, and those of an earlier turn not at all.
    #[test]
    fn req_loop_001_req_event_002_delayed_uses_are_bounded_by_the_limit() {
        // One event per listed turn, then the component in turn 9.
        let after = |limit: serde_json::Value, turns: &[u64]| {
            let (mut w, land) = super::super::host_tests::world(2, 0);
            w.game.set_turn_number(9);
            let ability = at_end_step(1, limit);
            let delayed = &mut w.play.hooks.flow.delayed;
            let id = delayed.register(land, P1, ability, BTreeMap::new(), false);
            for &turn in turns {
                let _ = delayed.fire(&NoEvents, turn, id);
            }
            w.loop_position()
        };
        let none = serde_json::Value::Null;
        assert_eq!(after(none.clone(), &[]), after(none, &[8, 9, 9]));
        let turn = serde_json::json!({"limit":{"perTurn":2}});
        assert_ne!(after(turn.clone(), &[]), after(turn.clone(), &[9]));
        assert_ne!(after(turn.clone(), &[9]), after(turn.clone(), &[9, 9]));
        assert_eq!(
            after(turn.clone(), &[9, 9]),
            after(turn.clone(), &[7, 8, 9, 9, 9])
        );
        assert_eq!(after(turn.clone(), &[]), after(turn, &[7, 8, 8]));
        let game = serde_json::json!({"limit":{"perGame":2}});
        assert_ne!(after(game.clone(), &[]), after(game.clone(), &[8]));
        assert_ne!(after(game.clone(), &[8]), after(game.clone(), &[8, 9]));
        assert_eq!(after(game.clone(), &[7, 8]), after(game, &[9, 9, 9]));
    }

    /// REQ-LOOP-001, REQ-CORE-006, CR 104.4b, 603.7b: the registration number of a delayed
    /// trigger that waits or is on the stack is not part of the position, but its ability is.
    #[test]
    fn req_loop_001_req_core_006_triggered_delayed_ability_has_no_registration_number() {
        // The trigger registered after `earlier` others that are already used up.
        let fired = |earlier: usize, ability: TriggeredAbilityAST| {
            let (mut w, land) = super::super::host_tests::world(2, 0);
            w.game.set_active_player(Some(P1)).unwrap();
            let delayed = &mut w.play.hooks.flow.delayed;
            let mut pending = None;
            for i in 0..=earlier {
                let ability = if i == earlier {
                    ability.clone()
                } else {
                    at_end_step(7, serde_json::Value::Null)
                };
                let id = delayed.register(land, P1, ability, BTreeMap::new(), true);
                pending = delayed.fire(&NoEvents, 1, id);
            }
            let pending = pending.unwrap();
            assert_eq!(pending.ability_id, format!("delayed#{earlier}"));
            w.queue_snapshots(vec![pending]);
            let waiting = w.loop_position();
            let stack = super::super::host_tests::with_choices(w, |w, c| {
                w.place_triggers(&[P1, P2], c).unwrap();
                assert_eq!(w.play.stack.len(), 1);
                w.loop_position()
            });
            (waiting, stack)
        };
        let plain = || at_end_step(1, serde_json::Value::Null);
        let (waiting, stack) = fired(0, plain());
        assert_eq!(fired(12, plain()).0, waiting);
        assert_eq!(fired(12, plain()).1["stack"], stack["stack"]);
        let condition = serde_json::json!({"interveningIf":{"pred":"COMPARE","cmp":"EQ",
            "lhs":{"LITERAL":1},"rhs":{"LITERAL":1}}});
        for other in [
            at_end_step(2, serde_json::Value::Null),
            at_end_step(1, condition),
        ] {
            let (w, s) = fired(0, other);
            assert_ne!(w["waiting"], waiting["waiting"]);
            assert_ne!(s["stack"], stack["stack"]);
        }
    }

    /// REQ-LOOP-001, REQ-CORE-006: the id of a delayed trigger that comes from an ability of a
    /// card is not a registration number and stays.
    #[test]
    fn req_loop_001_req_core_006_other_delayed_ability_ids_are_kept() {
        let position = |name: &str| {
            let (mut w, land) = super::super::host_tests::world(2, 0);
            let ability = at_end_step(1, serde_json::json!({"abilityId":name}));
            w.play.waiting.push((
                PendingTrigger::from_waiting(
                    crate::triggers::WaitingTrigger {
                        controller: P1,
                        source: land,
                        ability_id: name.into(),
                        look_back: None,
                        event_indices: vec![],
                        bindings: BTreeMap::new(),
                    },
                    &ability,
                    TriggerOrigin::Delayed,
                ),
                ability,
            ));
            w.loop_position()["waiting"].clone()
        };
        assert_ne!(position("cost.1"), position("cost.2"));
        assert_ne!(position("delayed#1"), position("delayed#2"));
    }

    /// REQ-LOOP-001, REQ-CORE-006, CR 104.4b, 603.4: the conditions of delayed triggers do not
    /// depend on registration numbers or order, and equal ones do not pile up.
    #[test]
    fn req_loop_001_req_core_006_delayed_conditions_have_no_registration_number() {
        use crate::memory::ChoiceValue;
        let position = |limits: &[i64], n: i64| {
            let (mut w, land) = super::super::host_tests::world(2, 0);
            let memory = w.memories.get_mut_or_default(land);
            memory.set_choice("n", ChoiceValue::Number(n));
            for limit in limits {
                let below = serde_json::json!({"effect":[{"op":"IF",
                    "cond":{"pred":"COMPARE","cmp":"LT",
                        "lhs":{"MEMORY":"n"},"rhs":{"LITERAL":limit}},
                    "then":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},
                        "amount":{"LITERAL":1}}]}]});
                let delayed = &mut w.play.hooks.flow.delayed;
                delayed.register(land, P1, at_end_step(1, below), BTreeMap::new(), false);
            }
            w.loop_position().remove("conditions")
        };
        let both = position(&[6, 9], 3);
        assert!(both.is_some());
        assert_eq!(both, position(&[9, 6], 3));
        assert_eq!(both, position(&[6, 9, 9, 6, 6], 3));
        assert_ne!(both, position(&[6, 9], 4));
        assert_ne!(both, position(&[6], 3));
        assert_ne!(position(&[6], 3), position(&[9], 3));
        // The same distance, but another ability.
        assert_ne!(position(&[6], 3), position(&[9], 6));
    }

    /// REQ-LOOP-001, CR 104.4b, 506.4, 508.1k, 509.1g, 509.1h, 510.4, 511.3: who attacks what,
    /// who blocks whom, the blocked flag and the start of the damage steps are in the position.
    #[test]
    fn req_loop_001_combat_states_are_told_apart() {
        let (mut w, a) = super::super::host_tests::world(2, 0);
        let b = add_permanent(&mut w, a);
        let c = add_permanent(&mut w, a);
        let state = |change: &dyn Fn(&mut World)| {
            let mut w = w.clone();
            change(&mut w);
            w.loop_position()
        };
        let attack = |w: &mut World, id: ObjectId, target: Option<AttackTarget>| {
            w.permanents
                .set_attack(id, AttackState::Attacking(target))
                .unwrap();
        };
        let player = |p| Some(AttackTarget::Player(p));
        let block = |blocked: &'static [usize]| {
            move |w: &mut World| {
                for id in [a, c] {
                    attack(w, id, player(P2));
                    w.permanents.set_blocked(id, true).unwrap();
                }
                let ids: Vec<_> = blocked.iter().map(|&i| [a, c][i]).collect();
                w.permanents.set_blocking(b, &ids).unwrap();
            }
        };
        let states = [
            ("no combat", state(&|_| {})),
            ("a attacks", state(&|w| attack(w, a, player(P2)))),
            ("c attacks", state(&|w| attack(w, c, player(P2)))),
            ("other player", state(&|w| attack(w, a, player(P1)))),
            ("nothing", state(&|w| attack(w, a, None))),
            (
                "attacks b",
                state(&|w| w.permanents.attack_permanent(a, b, P2).unwrap()),
            ),
            (
                "attacks c",
                state(&|w| w.permanents.attack_permanent(a, c, P2).unwrap()),
            ),
            (
                "a blocked, no blocker",
                state(&|w| {
                    attack(w, a, player(P2));
                    w.permanents.set_blocked(a, true).unwrap();
                }),
            ),
            ("blocked, no blocker", state(&block(&[]))),
            ("b blocks a", state(&block(&[0]))),
            ("b blocks c", state(&block(&[1]))),
            ("b blocks both", state(&block(&[0, 1]))),
            (
                "damage steps begun",
                state(&|w| {
                    attack(w, a, player(P2));
                    w.play.combat.set_damage_begun(true);
                }),
            ),
        ];
        assert_eq!(equal_pairs(&states), []);
    }

    /// REQ-LOOP-001, REQ-CORE-006, CR 104.4b, 506.4: combat names objects by rank, so a loop
    /// that replaces an attacker each round repeats its position.
    #[test]
    fn req_loop_001_req_core_006_combat_names_objects_by_rank() {
        let position = |unused_ids: usize| {
            let (mut w, a) = super::super::host_tests::world(2, 0);
            for _ in 0..unused_ids {
                w.ids.issue().unwrap();
            }
            let b = add_permanent(&mut w, a);
            let c = add_permanent(&mut w, a);
            w.permanents.attack_permanent(b, a, P2).unwrap();
            w.permanents.set_blocking(c, &[b]).unwrap();
            w.loop_position()["combat"].clone()
        };
        assert_eq!(position(0), position(5));
    }

    /// REQ-LOOP-001, CR 104.4b: using up part of a prevention shield is progress.
    #[test]
    fn req_loop_001_remaining_prevention_is_part_of_the_position() {
        use crate::replacement::Shield;
        let (w, land) = super::super::host_tests::world(2, 0);
        let w = super::super::host_tests::with_choices(w, move |w, c| {
            let prevent = serde_json::from_value(serde_json::json!({"op":"PREVENT",
                "duration":{"kind":"UNTIL_END_OF_TURN"},"amount":{"LITERAL":3}}))
            .unwrap();
            let ctx = super::super::environment::context(P1, land);
            w.instruction(c, &ctx, &prevent).unwrap();
            w.clone()
        });
        let id = w.replacements.ids()[0];
        let remaining = |n: i64| {
            let mut w = w.clone();
            let mut effect = w.replacements.remove(id).unwrap();
            assert_eq!(effect.shield, Some(Shield::Pool(3)));
            effect.shield = Some(Shield::Pool(n));
            w.replacements.add(effect).unwrap();
            w.loop_position()
        };
        assert_eq!(remaining(3), w.loop_position());
        assert_ne!(remaining(3), remaining(2));
        assert_ne!(remaining(2), remaining(1));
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
