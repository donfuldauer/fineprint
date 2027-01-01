// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Live nested instruction execution and duration tracking (REQ-DSL-010, REQ-EVENT-002).
use super::fixed_refs::RulePlayersError;
use super::*;
use crate::effects::{
    self, ContinuousHost, ExpiryHook, FlowHost, Remembered, TurnEvent, VoteChoice,
};
use crate::interp::{self, ChosenValue, EvalContext, Referent};
use crate::layers::{
    Affected, ContinuousEffect, EffectOrigin, ForAsLongAsWindow, LayerModification, PlayerAffected,
    PlayerPassEffect, PostLayerEffects, RuleEffect,
};
use crate::memory::{ChoiceValue, DurableRef, LinkEntry};
use crate::state::StateError;
use crate::triggers::{DelayedTriggerId, DelayedTriggers, EventField, PendingTrigger};
use fineprint_base::ids::{EffectId, LinkId, Timestamp};
use fineprint_dsl::ability::{
    CharacteristicEffect, Layer, Modification, PtValue, RuleModification, TriggeredAbilityAST,
};
use fineprint_dsl::effect::{DurationAST, Instruction, MemoryStore};
use fineprint_dsl::expr::PlayerSelectorAST;

#[derive(Clone, Debug, Default)]
pub(super) struct Flow {
    pub(super) post: PostLayerEffects,
    pub(super) delayed: DelayedTriggers,
    // Layer two still starts with the original controller after we update
    // the permanent's combat and continuous-control tracking.
    pub(super) base_controllers: BTreeMap<ObjectId, PlayerId>,
    pub(super) control_effects: BTreeMap<EffectId, ObjectId>,
    // The work of the running scope; see `Work` for why it is not part of the state hash.
    pub(super) work: super::work_limits::Work,
    // Life lost to the latest LOSE_LIFE of this resolution. Each resolution starts at 0, so
    // it never outlives one and is not part of the state hash.
    pub(super) life_lost: i64,
    // Where in the event log the effect being carried out began. A choice restarts the
    // resolution, which finds the same position again: never encoded or hashed.
    pub(super) effect_start: Option<usize>,
    // The controllers of the abilities countered by this resolution, for the same time.
    pub(super) countered: BTreeMap<ObjectId, PlayerId>,
    // How often each action of the running REFLEXIVE_TRIGGER was performed (CR 603.12a), and
    // whether the running action did something that is no logged event. Both only live during
    // one instruction: never encoded or hashed.
    pub(super) performed: Option<Vec<(Instruction, u32)>>,
    pub(super) noted: bool,
    pub(super) unlocked: BTreeMap<EffectId, (PlayerSelectorAST, EvalContext)>,
    expiry: BTreeMap<EffectId, (ExpiryHook, EvalContext)>,
    cast_expiry: BTreeMap<EffectId, ObjectId>,
    pub(super) links: BTreeMap<ObjectId, BTreeMap<String, LinkId>>,
}

crate::rename::rename_ids!(Flow { post, delayed, base_controllers, control_effects, unlocked, expiry, cast_expiry, links, countered } keep { work, life_lost, effect_start, performed, noted });

/// Where the records of a match stood before an action.
struct ActionMark {
    events: u64,
    told: usize,
    cast: usize,
    stack: usize,
}

impl World {
    /// Whether `action`, which has just been carried out, did anything (CR 603.12).
    fn was_performed(&self, mark: &ActionMark, action: &Instruction) -> bool {
        use Instruction::*;
        match action {
            Transform { .. }
            | Convert { .. }
            | PhaseOut { .. }
            | GainControl { .. }
            | ExchangeControl { .. }
            | Goad { .. }
            | Meld { .. }
            | MutateMerge { .. }
            | Manifest { .. }
            | Cloak { .. }
            | Explore { .. }
            | Connive { .. }
            | Discover { .. }
            | Blight { .. }
            | Waterbend { .. } => self.play.hooks.flow.noted,
            Reveal { .. } => self.play.domain.iter().skip(mark.told).any(|(_, event)| {
                matches!(event, crate::view::OmniscientEvent::CardRevealed { .. })
            }),
            CastFrom { .. } => self.play.cast.len() > mark.cast,
            CopySpellOrAbility { .. } => self.play.stack.len() > mark.stack,
            // These always do what they say, and leave no event.
            Shuffle { .. }
            | CreateEmblem { .. }
            | SetDesignation { .. }
            | Venture
            | RingTempts
            | ChaosEnsues
            | EmpowerAlly { .. }
            | CreateContinuousEffect { .. }
            | CreateDelayedTrigger { .. }
            | PlayPermissionGrant { .. }
            | Prevent { .. }
            | RedirectDamage { .. }
            | Regenerate { .. }
            | LookAt { .. } => true,
            _ => {
                let log = self.events.log().batches_since(mark.events);
                log.iter()
                    .flat_map(|batch| &batch.events)
                    .any(|entry| describes_event(action, entry.instance.event()))
            }
        }
    }
}

impl Flow {
    /// Counts `n` more performances of `action`, if a REFLEXIVE_TRIGGER asks for them.
    pub(super) fn count_action(&mut self, action: &Instruction, n: u32) {
        let Some(performed) = &mut self.performed else {
            return;
        };
        match performed.iter_mut().find(|(a, _)| a == action) {
            Some((_, count)) => *count = count.saturating_add(n),
            None => performed.push((action.clone(), n)),
        }
    }

    // A pending choice restarts the resolution from its original snapshot.
    // Changes of request ID within that replay do not open fresh budgets: `World::work_scope`
    // around the resolution starts the budget.
    pub(super) fn begin_resolution(&mut self, log: usize) {
        self.effect_start = Some(log);
        self.life_lost = 0;
        self.countered.clear();
    }

    /// CR 611.2b. The conditions that end a resolved effect ("for as long as ...").
    pub(super) fn conditions(&self) -> impl Iterator<Item = &ExpiryHook> {
        self.expiry.values().map(|(hook, _)| hook)
    }

    /// What the resolved effect `id` knew as it was made, if it ends at some time.
    pub(super) fn context_of(&self, id: EffectId) -> Option<&EvalContext> {
        self.expiry.get(&id).map(|(_, ctx)| ctx)
    }

    /// The effects that last until an event, with that event and the context they came from.
    pub(super) fn until_events(
        &self,
    ) -> impl Iterator<
        Item = (
            EffectId,
            &fineprint_dsl::ability::EventMatcher,
            &EvalContext,
        ),
    > {
        self.expiry
            .iter()
            .filter_map(|(id, (hook, ctx))| match hook {
                ExpiryHook::EventHappens { event, .. } => Some((*id, event.as_ref(), ctx)),
                _ => None,
            })
    }

    /// REQ-CORE-006, REQ-NFR-006. When resolved effects end (CR 611.2a), the delayed triggers
    /// (CR 603.7), the resolved effects on players and rules (CR 611.2c, 613.10, 613.11), the
    /// controllers behind changes of control and the names of links (CR 607.1) change how the
    /// match goes on. Each part is written only when there are any.
    pub(super) fn encode_pending(&self, out: &mut Vec<u8>) {
        if !self.cast_expiry.is_empty() {
            out.extend_from_slice(b"cast-expiry");
            self.cast_expiry.encode_canonical(out);
        }
        if !self.expiry.is_empty() {
            out.extend_from_slice(b"effect-expiry");
            (self.expiry.len() as u64).encode_canonical(out);
            for (effect, (hook, ctx)) in &self.expiry {
                effect.encode_canonical(out);
                super::play::encode_expiry(hook, out);
                // Only a condition reads the context the effect resolved in.
                if matches!(hook, ExpiryHook::WhilePredicateHolds(_)) {
                    ctx.encode_canonical(out);
                }
            }
        }
        if !self.delayed.is_empty() {
            out.extend_from_slice(b"delayed-triggers");
            self.delayed.encode_canonical(out);
        }
        let count = |tag: &[u8], len: usize, out: &mut Vec<u8>| {
            if len > 0 {
                out.extend_from_slice(tag);
                (len as u64).encode_canonical(out);
            }
        };
        count(b"player-effects", self.post.player_effects().count(), out);
        for entry in self.post.player_effects() {
            entry.encode_canonical(out);
        }
        count(b"rule-effects", self.post.rule_effects().count(), out);
        for entry in self.post.rule_effects() {
            entry.encode_canonical(out);
        }
        count(b"live-player-selectors", self.unlocked.len(), out);
        for (effect, (selector, ctx)) in &self.unlocked {
            effect.encode_canonical(out);
            crate::layers::put_typed(out, selector);
            ctx.encode_canonical(out);
        }
        count(b"base-controllers", self.base_controllers.len(), out);
        for (object, controller) in &self.base_controllers {
            object.encode_canonical(out);
            controller.encode_canonical(out);
        }
        count(b"control-effects", self.control_effects.len(), out);
        for (effect, object) in &self.control_effects {
            effect.encode_canonical(out);
            object.encode_canonical(out);
        }
        let named = self.links.values().map(BTreeMap::len).sum();
        count(b"linked-names", named, out);
        for (object, names) in &self.links {
            for (name, link) in names {
                object.encode_canonical(out);
                name.encode_canonical(out);
                link.encode_canonical(out);
            }
        }
    }

    pub(super) fn end_resolution(&mut self) {
        self.effect_start = None;
        self.life_lost = 0;
        self.countered.clear();
    }
}

fn err(e: impl std::fmt::Debug) -> ChoiceError {
    ChoiceError::Procedure(format!("flow: {e:?}"))
}

/// Part of a definition can't be carried out.
/// CR 601.2a, 707.12. Whether `action` casts a card or a copy of a card.
fn casts_card(action: &Instruction) -> bool {
    match action {
        Instruction::CastFrom { .. } => true,
        Instruction::NativeEffect(n) => n.id == "native.copy.cast_copy_of_card",
        _ => false,
    }
}

fn undone(e: impl std::fmt::Debug) -> ChoiceError {
    crate::choice::DefinitionError::new(format!("flow: {e:?}")).into()
}

/// The error in `e`, unchanged, where nobody can be asked.
pub(super) fn unasked(e: Interrupt) -> ChoiceError {
    match e {
        Interrupt::Error(e) => e,
        Interrupt::Pending(_) => err("a question where nobody can be asked"),
    }
}

impl World {
    // A registry receives only fixed player sets. An unlocked PLAYER part
    // keeps its resolving bindings while observing the current game.
    pub(super) fn live_player_effects(&self) -> Result<PostLayerEffects, Interrupt> {
        let mut effects = self.play.injected_layers.clone();
        for (id, player) in self.play.hooks.flow.post.player_effects() {
            let mut player = player.clone();
            if let Some((selector, ctx)) = self.play.hooks.flow.unlocked.get(&id) {
                // Installing it resolved the selector. If that fails later, it names nobody.
                player.affected = PlayerAffected::Fixed(
                    interp::resolve_players(self, ctx, selector)
                        .map(|found| found.items.into_iter().collect())
                        .unwrap_or_default(),
                );
            }
            effects
                .register_player(EffectId::new(effects.len() as u64), player)
                .map_err(|e| failure(format!("resolved player: {e:?}")))?;
        }
        Ok(effects)
    }
    fn flow_context(&self) -> Result<&EvalContext, ChoiceError> {
        self.play
            .hooks
            .current
            .as_ref()
            .ok_or_else(|| err("missing instruction context"))
    }

    // CR 607.1. A linked object is named by its generation (CR 400.7), so the interpreter sees
    // that it has gone: it is then read for information only (CR 608.2h).
    pub(super) fn install_links(&self, ctx: &mut EvalContext) {
        let Some(source) = ctx.source else { return };
        // CR 702.95b. LINKED PAIRED follows the current partner, never LKI.
        ctx.linked.remove(super::designation::PAIRED);
        if let Some(other) = self.paired_with(source) {
            ctx.linked.insert(
                super::designation::PAIRED.into(),
                vec![Referent::Object(other)],
            );
        }
        // CR 113.7a, 607.2a. The links of the source as the ability had it, then those of the
        // object that the ability follows.
        if let Some(Referent::Object(old)) = ctx
            .bindings
            .get(interp::SOURCE_OBJECTS)
            .and_then(|b| b.first())
            .copied()
            && old != source
        {
            self.install_links_of(ctx, old);
            self.install_keyword_links(ctx, old);
        }
        self.install_links_of(ctx, source);
        self.install_keyword_links(ctx, source);
        // CR 607.2a. An emblem reads the cards exiled with what made it.
        let maker = self.memories.get(source);
        if let Some(crate::memory::ChoiceValue::Object(maker)) =
            maker.and_then(|m| m.choice(super::tokens::EMBLEM_MAKER))
        {
            self.install_links_of(ctx, *maker);
            self.install_keyword_links(ctx, *maker);
        }
    }

    pub(super) fn install_links_of(&self, ctx: &mut EvalContext, source: ObjectId) {
        let Some(names) = self.play.hooks.flow.links.get(&source) else {
            return;
        };
        let Some(memory) = self
            .memories
            .get(source)
            .or_else(|| self.lki.get(source).map(|l| l.memory()))
        else {
            return;
        };
        for (name, id) in names {
            let objects = memory
                .linked()
                .entries(*id)
                .into_iter()
                .flatten()
                .filter_map(|item| match item {
                    LinkEntry::Object(r) => Some(Referent::Object(r.generation())),
                    LinkEntry::Player(p) => Some(Referent::Player(*p)),
                    _ => None,
                })
                .collect::<Vec<_>>();
            // The choice is the first that is still there, if any is.
            let there = |r: &&Referent| match r {
                Referent::Object(id) => self.zones.object(*id).is_some(),
                Referent::Player(_) => true,
            };
            if let Some(first) = objects.iter().find(there).or(objects.first()) {
                ctx.chosen.insert(
                    name.clone(),
                    match first {
                        Referent::Object(id) => ChosenValue::Object(*id),
                        Referent::Player(p) => ChosenValue::Player(*p),
                    },
                );
            }
            ctx.linked.insert(name.clone(), objects);
        }
    }

    pub(super) fn queue_snapshots(&mut self, pending: Vec<PendingTrigger>) {
        for mut t in pending {
            if let Some(snapshot) = t.snapshot.as_deref().cloned() {
                // A reflexive trigger can follow the instruction that removed the host.
                let noted = |ctx: &EvalContext| {
                    let host = ctx.bindings.get(interp::FORMER_HOST)?.first().copied();
                    host.filter(|_| ctx.source == t.source)
                };
                let host = t
                    .source
                    .and_then(|id| interp::InterpEnv::attached_to(self, id))
                    .or_else(|| self.play.hooks.current.as_ref().and_then(noted));
                super::triggers::bind_host(&mut t.bindings, &snapshot, host);
                self.play.waiting.push((t, snapshot));
            }
        }
    }

    // CR 106.6, 514.2. Mana riders create layer effects during
    // payment, outside the resolution context of an instruction.
    pub(super) fn expire_mana_benefit(&mut self, id: EffectId, payer: PlayerId, at: ExpiryHook) {
        let expiry = &mut self.play.hooks.flow.expiry;
        expiry.insert(id, (at, EvalContext::new(payer)));
    }

    /// The effect `id` ends at `at`, read with `ctx`.
    pub(super) fn expire_in_context(&mut self, id: EffectId, at: ExpiryHook, ctx: EvalContext) {
        self.play.hooks.flow.expiry.insert(id, (at, ctx));
    }

    // CR 611.2a–b. Remember the resolving context, including its controller and targets.
    /// Whether `id` is a resolved effect on characteristics, players or rules.
    pub(super) fn is_flow_effect(&self, id: EffectId) -> bool {
        let post = &self.play.hooks.flow.post;
        self.game.effects().get(id).is_some()
            || post.player_effect(id).is_some()
            || post.rule_effect(id).is_some()
    }

    pub(super) fn expire_flow_effect(
        &mut self,
        id: EffectId,
        hook: &ExpiryHook,
    ) -> Result<bool, ChoiceError> {
        let post = &self.play.hooks.flow.post;
        if self.game.effects().get(id).is_none()
            && post.player_effect(id).is_none()
            && post.rule_effect(id).is_none()
        {
            return Ok(false);
        }
        if !matches!(hook, ExpiryHook::Never) {
            let mut ctx = self.flow_context()?.clone();
            // The duration is read after the effect was carried out.
            ctx.bindings.remove(interp::CARRYING_OUT);
            ctx.bindings.remove(interp::SOURCE_OBJECTS);
            ctx.bindings
                .remove(super::activated_keywords::FOLLOWS_SOURCE);
            self.play.hooks.flow.expiry.insert(id, (hook.clone(), ctx));
        }
        Ok(true)
    }
    // CR 601.2f, 601.2i. All applicable next-spell changes apply
    // together, including reductions that took an already zero cost
    // no lower. Retire them only once this spell has been paid for.
    pub(super) fn consume_spell_prices(
        &mut self,
        payer: PlayerId,
        spell: ObjectId,
    ) -> Result<(), Interrupt> {
        let prices = &self.play.costs;
        let mut forced: Vec<_> = prices
            .reductions
            .iter()
            .chain(&prices.increases)
            .filter_map(|entry| {
                let id = EffectId::new(entry.modification.params.get("resolvedPriceId")?.as_u64()?);
                let price = self.play.hooks.flow.post.rule_effect(id)?;
                (price.source == entry.source
                    && price.controller == entry.controller
                    && price.timestamp == entry.timestamp
                    && price.modification.kind == entry.modification.kind
                    && price.modification.params.get("nextCast")?.as_bool()?)
                .then_some(id)
            })
            .collect();
        // CR 601.2i. Protect the paid spell, even if control changes.
        // A copy does not consume a pending cast or inherit its protection.
        for entry in self
            .play
            .rules
            .applying(fineprint_dsl::ability::RuleKind::Prohibition, payer)
        {
            if entry.action() == Some("COUNTER")
                && entry
                    .modification
                    .params
                    .get("nextCast")
                    .and_then(serde_json::Value::as_bool)
                    == Some(true)
                && let Some(raw) = entry
                    .modification
                    .params
                    .get("resolvedPriceId")
                    .and_then(serde_json::Value::as_u64)
                && let Some(rule) = self.play.hooks.flow.post.rule_effect(EffectId::new(raw))
                && rule.source == entry.source
                && rule.controller == entry.controller
                && rule.timestamp == entry.timestamp
                && self.combat_selects(entry, "objects", spell)
            {
                self.play.protected_spells.insert(spell);
                forced.push(EffectId::new(raw));
            }
        }
        // CR 601.2h-i. The ways to pay that the next spell was given were there for this one.
        forced.extend(self.next_cast_grants(
            &self.play.rules,
            (
                fineprint_dsl::ability::RuleKind::PaymentMethod,
                "GRANT_SPELL_METHOD",
            ),
            payer,
            spell,
        ));
        // CR 118.9, 601.2i. An alternative cost for the next spell was there for this one.
        if let Some(view) = interp::InterpEnv::object(self, spell) {
            let costs = self
                .play
                .rules
                .applying(fineprint_dsl::ability::RuleKind::AltCostGrant, payer);
            forced.extend(costs.filter_map(|entry| {
                let params = &entry.modification.params;
                (params.get("nextCast").is_some_and(|v| *v == true)
                    && self.matches_spell_view(entry, payer, view.clone()))
                .then(|| params.get("resolvedPriceId")?.as_u64().map(EffectId::new))?
            }));
        }
        // CR 601.3b. The next spell uses the timing up, whenever it is cast.
        for entry in self
            .play
            .rules
            .applying(fineprint_dsl::ability::RuleKind::TimingPermission, payer)
        {
            let params = &entry.modification.params;
            if entry.action() == Some("CAST")
                && params.get("nextCast").is_some_and(|v| *v == true)
                && let Some(raw) = params
                    .get("resolvedPriceId")
                    .and_then(serde_json::Value::as_u64)
                && (!params.contains_key("objects")
                    || interp::InterpEnv::object(self, spell)
                        .is_some_and(|view| self.covers(entry, &view)))
            {
                forced.push(EffectId::new(raw));
            }
        }
        // CR 601.2i, 614.1c. The next spell becomes a permanent with these counters.
        let counters = self.next_spell_counters(payer, spell);
        if !counters.is_empty() {
            forced.extend(counters.iter().map(|(id, ..)| *id));
            let counters = counters.into_iter().map(|(_, kind, n)| (kind, n));
            self.enter_with(spell, payer, counters.collect())?;
        }
        if !forced.is_empty() {
            self.expire_flow_with(None, forced)?;
            self.play.rules = self.live_rules()?;
        }
        Ok(())
    }
    pub(super) fn expire_cast_grants(&mut self, source: ObjectId) -> Result<(), Interrupt> {
        let forced: Vec<_> = self
            .play
            .hooks
            .flow
            .cast_expiry
            .iter()
            .filter_map(|(&id, &object)| (object == source).then_some(id))
            .collect();
        if forced.is_empty() {
            return Ok(());
        }
        self.expire_flow_with(None, forced)
    }
    pub(super) fn end_resolved_group(
        &mut self,
        source: ObjectId,
        controller: PlayerId,
        timestamp: Timestamp,
    ) -> Result<(), Interrupt> {
        let forced = self
            .game
            .effects()
            .iter()
            .filter_map(|(id, effect)| {
                (effect.origin == EffectOrigin::Resolved
                    && effect.timestamp == timestamp
                    && effect.source == Some(source)
                    && effect.controller == controller)
                    .then_some(id)
            })
            .collect();
        self.expire_flow_with(None, forced)
    }
    pub(super) fn expire_flow(&mut self, event: Option<&TurnEvent>) -> Result<(), Interrupt> {
        self.expire_flow_with(event, vec![])
    }
    pub(super) fn expire_flow_with(
        &mut self,
        event: Option<&TurnEvent>,
        mut forced: Vec<EffectId>,
    ) -> Result<(), Interrupt> {
        let mut changed = std::collections::BTreeSet::new();
        let mut copies = std::collections::BTreeSet::new();
        loop {
            let mut remove = std::mem::take(&mut forced);
            let mut broken = Vec::new();
            // CR 800.4a. Expire control even when the original effect had no duration.
            remove.extend(
                self.game
                    .effects()
                    .iter()
                    .filter_map(|(id, e)| match e.modification {
                        LayerModification::SetController(p) if self.has_lost(p) => Some(id),
                        _ => None,
                    }),
            );
            for (&id, (hook, ctx)) in &self.play.hooks.flow.expiry {
                let expired = match hook {
                    // A condition that can't be evaluated doesn't hold.
                    ExpiryHook::WhilePredicateHolds(pred) => {
                        match interp::eval_predicate_player(self, ctx, pred, ctx.controller) {
                            Ok(holds) => !holds,
                            Err(e) => {
                                broken.push((id, e.to_string()));
                                true
                            }
                        }
                    }
                    // CR 611.2b, 702.26f. An effect on the source alone ends only with the source.
                    ExpiryHook::SourceLeavesBattlefield(source) => {
                        self.permanents.get(*source).is_none_or(|p| {
                            p.status().phased_out
                                && !self.game.effects().get(id).is_some_and(|e| {
                                    matches!(&e.affected, Affected::Objects(ids)
                                        if ids.iter().eq([source]))
                                })
                        })
                    }
                    ExpiryHook::PlayerStopsControlling { object, player } => {
                        self.combat_object(*object).and_then(|e| e.controller) != Some(*player)
                    }
                    ExpiryHook::BeginningOfStep { player, .. }
                    | ExpiryHook::BeginningOfLaterStep { player, .. }
                        if self.has_lost(*player) =>
                    {
                        matches!(event,Some(TurnEvent::TurnBegins{player:p,..}) if p==player)
                    }
                    // CR 800.4k. The next turn of a player who left doesn't begin.
                    ExpiryHook::CleanupOfNextTurnOf { player, .. } if self.has_lost(*player) => {
                        event.is_some_and(|e| {
                            matches!(e, TurnEvent::TurnBegins { player: p, .. } if p == player)
                                || effects::hook_expires(hook, e)
                        })
                    }
                    _ => event.is_some_and(|e| effects::hook_expires(hook, e)),
                };
                if expired {
                    remove.push(id);
                }
            }
            if remove.is_empty() {
                break;
            }
            for (id, why) in broken {
                self.report_definition(
                    &crate::choice::DefinitionError::new(why).of_effect(Some(id)),
                );
            }
            for id in remove {
                if let Some(object) = self.play.hooks.flow.control_effects.remove(&id) {
                    changed.insert(object);
                }
                self.play.hooks.flow.expiry.remove(&id);
                self.play.hooks.flow.cast_expiry.remove(&id);
                self.play.hooks.flow.unlocked.remove(&id);
                self.play.hooks.flow.post.remove(id);
                if let Some(effect) = self.game.effects().get(id)
                    && effect.layer == Layer::L1a
                    && let Affected::Objects(ids) = &effect.affected
                {
                    copies.extend(ids.iter().copied());
                }
                self.game.remove_effect(id);
            }
            self.expire_pairs();
        }
        // CR 611.3a, 707.2. A permanent that stops being a copy has its own static abilities.
        if !copies.is_empty() {
            let copies: Vec<_> = copies.into_iter().collect();
            self.refresh_statics(&copies)?;
        }
        // CR 611.2b. A permission ends at the first loss of control,
        // even if the original player later regains that permanent.
        if self.play.hooks.grants.iter().any(|(_, hook)| {
            matches!(
                hook,
                ExpiryHook::PlayerStopsControlling { .. } | ExpiryHook::SourceLeavesBattlefield(_)
            )
        }) {
            self.play.hooks.grants = std::mem::take(&mut self.play.hooks.grants)
                .into_iter()
                .filter(|(_, hook)| match hook {
                    ExpiryHook::PlayerStopsControlling { object, player } => {
                        self.combat_object(*object).and_then(|o| o.controller) == Some(*player)
                    }
                    // CR 702.26f.
                    ExpiryHook::SourceLeavesBattlefield(id) => self
                        .permanents
                        .get(*id)
                        .is_some_and(|p| !p.status().phased_out),
                    _ => true,
                })
                .collect();
        }
        let held = |&id: &ObjectId| Some((id, self.permanents.get(id)?.controller()));
        let former = changed.iter().filter_map(held).collect();
        let events = self.sync_controllers(Some(&changed))?;
        if !events.is_empty() {
            self.check_ascend()?;
            self.detect_control(&events, former)?;
        }
        Ok(())
    }

    /// CR 302.6, 506.4, 613.1b. Makes the controller that each permanent keeps the one that
    /// layer 2 gives it, and returns the changes. Its base controller is kept for as long as
    /// the two differ or a control effect lasts. Looks at `only`, or at every permanent that a
    /// static ability can have given to another player. CR 702.26b: a phased-out permanent
    /// changes once it has phased in.
    pub(super) fn sync_controllers(
        &mut self,
        only: Option<&std::collections::BTreeSet<ObjectId>>,
    ) -> Result<Vec<crate::triggers::TriggerEvent>, Interrupt> {
        let mut ids: std::collections::BTreeSet<ObjectId> = match only {
            Some(ids) => ids.clone(),
            None => {
                let base = &self.play.hooks.flow.base_controllers;
                base.keys().copied().collect()
            }
        };
        if only.is_none()
            && self.game.effects().iter().any(|(_, e)| {
                e.layer == Layer::L2 && matches!(e.origin, EffectOrigin::Static { .. })
            })
        {
            ids.extend(self.permanents.ids());
        }
        let mut events = vec![];
        if ids.is_empty() {
            return Ok(events);
        }
        let ids: Vec<_> = ids.into_iter().collect();
        let values = self.evaluated_permanents(&ids);
        for object in ids {
            let held = self.permanents.get(object).map(|p| p.controller());
            let player = values.get(&object).and_then(|e| e.controller);
            if let Some(held) = held {
                let Some(player) = player else {
                    continue;
                };
                if player != held {
                    // CR 800.4c. Do not briefly give control to a departed seat
                    // when the last temporary control effect expires.
                    if self.has_lost(player) {
                        self.play.hooks.flow.base_controllers.remove(&object);
                        self.move_card(object, ZoneKind::Exile, None, ZoneChangeCause::Exile)?;
                        continue;
                    }
                    let base = &mut self.play.hooks.flow.base_controllers;
                    base.entry(object).or_insert(held);
                    self.permanents
                        .set_controller(object, player, self.game.turn().turn_number())
                        .map_err(|e| failure(format!("control: {e:?}")))?;
                    events.push(
                        crate::triggers::TriggerEvent::new(vec![
                            fineprint_dsl::ability::EventKind::ControlChanged,
                        ])
                        .with_object(Some(object), Some(object))
                        .with_player(player),
                    );
                }
            }
            let flow = &mut self.play.hooks.flow;
            if (held.is_none() || flow.base_controllers.get(&object) == player.as_ref())
                && !flow.control_effects.values().any(|&id| id == object)
            {
                flow.base_controllers.remove(&object);
            }
        }
        Ok(events)
    }

    // CR 611.2c, 613.7b. An exchange creates both changes at one timestamp.
    pub(super) fn change_controllers(
        &mut self,
        changes: &[(ObjectId, PlayerId)],
        duration: &DurationAST,
        source: Option<ObjectId>,
    ) -> Result<bool, ChoiceError> {
        let mut ctx = self.flow_context()?.clone();
        ctx.source = source;
        let hook = effects::expiry_hook(self, &ctx, duration).map_err(unasked)?;
        // CR 611.2b. A duration false at resolution never starts. In
        // particular it must not generate a transient control-change event.
        if effects::for_as_long_as_window(self, &ctx, &hook)
            .map_err(unasked)?
            .is_some_and(|w| !w.starts)
        {
            return Ok(false);
        }
        let mut began = false;
        let timestamp = self.game.stamp_resolved_effect().map_err(err)?;
        for &(object, player) in changes {
            if !self.influence(ctx.controller, player) {
                continue;
            }
            let Some(permanent) = self.permanents.get(object) else {
                continue;
            };
            let base = permanent.controller();
            if base != player && self.control_banned(object, player) {
                continue;
            }
            let id = self
                .game
                .register_effect(
                    ContinuousEffect {
                        source,
                        controller: ctx.controller,
                        timestamp,
                        origin: EffectOrigin::Resolved,
                        layer: Layer::L2,
                        is_cda: false,
                        affected: Affected::Objects([object].into_iter().collect()),
                        modification: LayerModification::SetController(player),
                    },
                    None,
                )
                .map_err(err)?;
            self.play
                .hooks
                .flow
                .base_controllers
                .entry(object)
                .or_insert(base);
            self.play.hooks.flow.control_effects.insert(id, object);
            self.permanents
                .set_controller(object, player, self.game.turn().turn_number())
                .map_err(err)?;
            self.play
                .hooks
                .flow
                .expiry
                .insert(id, (hook.clone(), ctx.clone()));
            began = true;
        }
        // CR 611.3a, 613.5. Counts of "creatures you control" change at once.
        self.refresh_statics(&[]).map_err(unasked)?;
        Ok(began)
    }
}

impl World {
    fn matches_result_noun(&self, id: ObjectId, noun: &str) -> Option<bool> {
        use crate::interp::InterpEnv;
        if matches!(noun, "card" | "permanent") {
            return Some(true);
        }
        let view = self.object(id).or_else(|| self.lki(id))?;
        let types = &view.characteristics.card_types;
        Some(match noun {
            "land" | "land_card" => types.contains("Land"),
            "creature" | "creature_card" => types.contains("Creature"),
            "nonland_card" => !types.contains("Land"),
            "artifact" => types.contains("Artifact"),
            _ => return None,
        })
    }
}

/// The variable that stands for `player` in the condition of an ability that an effect gave.
pub(super) fn granter_variable(player: PlayerId) -> String {
    crate::interp::fixed_player_variable(player)
}

/// CR 608.2h. Puts the player that a variable of `ctx` names in its place in `given`, an ability
/// that an effect gives. A variable that the ability binds itself stays.
fn fix_players(given: &mut serde_json::Value, ctx: &EvalContext) {
    use crate::interp::Referent;
    use serde_json::Value;
    fn reads(v: &Value) -> bool {
        v.get("ref").is_some_and(|r| r == "BOUND")
    }
    // The strings of `v` beside the references to variables: the names it binds are among them.
    fn words(v: &Value, out: &mut std::collections::BTreeSet<String>) {
        match v {
            Value::String(s) => {
                out.insert(s.clone());
            }
            Value::Array(list) => list.iter().for_each(|x| words(x, out)),
            Value::Object(map) => {
                for (key, x) in map {
                    out.insert(key.clone());
                    if key != "var" || !reads(v) {
                        words(x, out);
                    }
                }
            }
            _ => {}
        }
    }
    fn put(v: &mut Value, ctx: &EvalContext, own: &std::collections::BTreeSet<String>) {
        let read = reads(v);
        match v {
            Value::Array(list) => list.iter_mut().for_each(|x| put(x, ctx, own)),
            Value::Object(map) => {
                if read
                    && let Some(Value::String(var)) = map.get_mut("var")
                    && !own.contains(var)
                    && let Some([Referent::Player(p)]) = ctx.bindings.get(var).map(Vec::as_slice)
                {
                    *var = granter_variable(*p);
                }
                map.values_mut().for_each(|x| put(x, ctx, own));
            }
            _ => {}
        }
    }
    let mut own = std::collections::BTreeSet::new();
    words(given, &mut own);
    put(given, ctx, &own);
}

/// Puts `player` in the place of the activators `GRANTER` of the activated ability `given`.
fn fix_granter(given: &mut serde_json::Value, player: PlayerId) {
    let Some(ability) = given.as_object_mut() else {
        return;
    };
    if ability.get("activators").is_none_or(|who| who != "GRANTER") {
        return;
    }
    ability.remove("activators");
    let own = serde_json::json!({"pred":"CONTROLLED_BY",
        "player":{"ref":"BOUND","var":granter_variable(player)}});
    let whole = match ability.remove("activateOnlyIf") {
        Some(other) => serde_json::json!({"op":"AND","conditions":[own, other]}),
        None => own,
    };
    ability.insert("activateOnlyIf".into(), whole);
}

impl FlowHost for World {
    fn note_piles(&mut self) {
        self.note_division();
    }

    fn card_names_of_type(&self, filter: &fineprint_dsl::expr::PredicateAST) -> Vec<String> {
        self.registered_face_names(Some(filter))
            .into_iter()
            .collect()
    }

    fn resolution_words(&self, kind: fineprint_dsl::choice::ChoiceKind) -> Vec<String> {
        use fineprint_dsl::choice::ChoiceKind;
        match kind {
            ChoiceKind::CreatureType => self
                .vocabulary
                .subtypes_of("Creature")
                .map(str::to_owned)
                .collect(),
            ChoiceKind::CardName => self.agenda_names().into_iter().collect(),
            _ => Vec::new(),
        }
    }

    fn printed_mana_cost(&self, id: ObjectId) -> Option<(fineprint_dsl::mana::ManaCostDSL, i64)> {
        let object = crate::interp::InterpEnv::object(self, id)
            .or_else(|| crate::interp::InterpEnv::lki(self, id))?;
        let on_stack = self
            .zones
            .object(id)
            .is_some_and(|o| o.zone == ZoneId::Stack);
        let x = crate::interp::InterpEnv::memory(self, id)
            .filter(|_| on_stack)
            .and_then(|m| m.spell_history())
            .and_then(|h| h.x_value);
        Some((object.characteristics.mana_cost?, x.unwrap_or(0)))
    }

    fn offer_bound_cast(&self, ctx: &EvalContext, cast: &Instruction) -> Result<bool, Interrupt> {
        self.nested_cast_offered(ctx, cast)
    }

    fn record_trial(
        &mut self,
        mut occurrence: crate::triggers::TriggerEvent,
    ) -> Result<(), Interrupt> {
        self.count_die(&mut occurrence);
        self.publish_chance(&occurrence);
        self.detect_events(&[occurrence])
    }

    fn extra_votes(&self, voter: PlayerId) -> Result<Vec<(Option<ObjectId>, bool)>, Interrupt> {
        let rules = self.live_rules()?;
        Ok(rules
            .applying(fineprint_dsl::ability::RuleKind::ZoneRule, voter)
            .filter(|rule| rule.action() == Some("EXTRA_VOTE"))
            .map(|rule| {
                let optional = rule.modification.params.get("optional");
                (rule.source, optional.is_some_and(|v| v == true))
            })
            .collect())
    }

    fn vote_chooser(&self, voter: PlayerId) -> PlayerId {
        // The latest of several such effects counts.
        (self.play.rules)
            .applying(fineprint_dsl::ability::RuleKind::ZoneRule, voter)
            .filter(|rule| rule.action() == Some(super::rules::CHOOSE_VOTES))
            .last()
            .map_or(voter, |rule| rule.controller)
    }

    fn vote_finished(&mut self, votes: &[(PlayerId, VoteChoice)]) -> Result<(), Interrupt> {
        self.detect_vote(votes)
    }

    fn record_vote(
        &mut self,
        voter: PlayerId,
        vote: &VoteChoice,
        known_to: Option<std::collections::BTreeSet<PlayerId>>,
    ) {
        use crate::view::Holder;
        // What every player may know is public, for a spectator too.
        let seats = self.game.turn_order();
        let known_to = known_to.filter(|known| {
            seats
                .iter()
                .any(|&p| !self.eliminated(p) && !known.contains(&p))
        });
        let (target, label) = match vote {
            VoteChoice::Player(p) => (Some(Holder::Player(*p)), None),
            VoteChoice::Object(id) => (Some(Holder::Object(*id)), None),
            VoteChoice::Mode(name) => (None, Some(name.clone())),
            VoteChoice::YesNo(b) => (None, Some(if *b { "yes" } else { "no" }.to_owned())),
        };
        self.publish(crate::view::OmniscientEvent::VoteCast {
            player: voter,
            target,
            label,
            known_to,
        });
    }

    fn extra_dice(&self, player: PlayerId) -> usize {
        self.dice_added(player)
    }

    fn reroll(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        player: PlayerId,
        faces: u32,
        results: &mut [i64],
    ) -> Result<(), Interrupt> {
        self.offer_rerolls(choices, player, faces, results)
    }

    fn change_results(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        player: PlayerId,
        results: &mut [i64],
    ) -> Result<(), Interrupt> {
        self.offer_changed_rolls(choices, player, results)
    }

    fn exchange_results(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        player: PlayerId,
        faces: u32,
        results: &mut [i64],
    ) -> Result<(), Interrupt> {
        self.exchange_die(choices, player, faces, results)
    }

    fn take_ignoring(&mut self, player: PlayerId) -> Result<Vec<(PlayerId, ObjectId)>, Interrupt> {
        self.next_roll_choosers(player)
    }

    fn hold_more_copies(&mut self, held: bool) {
        self.play.hooks.copies_held = held;
    }

    fn ignored_die(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        chooser: (PlayerId, ObjectId),
        results: &[i64],
    ) -> Result<usize, Interrupt> {
        super::offers::ignored_die(choices, chooser, results)
    }

    fn extra_coins(&self, player: PlayerId) -> usize {
        self.coins_added(player)
    }

    fn coins_are_heads(&mut self, player: PlayerId) -> bool {
        self.first_flip_is_heads(player)
    }

    fn departures(
        &self,
        mark: u64,
        action: &Instruction,
        hidden: bool,
    ) -> Option<Vec<(ObjectId, Option<ObjectId>)>> {
        use crate::events::Outcome;
        use crate::interp::InterpEnv;
        // A choice or a permission around the movement doesn't change what moves.
        let mut action = action;
        while let Instruction::ChooseFrom { body, .. }
        | Instruction::May { body, .. }
        | Instruction::If {
            then: body,
            otherwise: None,
            ..
        } = action
            && let [only] = body.as_slice()
        {
            action = only;
        }
        let expected = match action {
            Instruction::Draw { .. } => return Some(self.drawn_since(mark)),
            // CR 601.2a, 601.2i. The spells that were cast and are still on the stack.
            action if casts_card(action) => {
                let batches = self.events.log().batches_since(mark);
                let moves = batches.iter().flat_map(|b| &b.events);
                let cast = moves.filter_map(|e| match e.outcome {
                    Outcome::ZoneChange(m)
                        if m.to == ZoneId::Stack
                            && m.old != m.new
                            && (self.zones.object(m.new)).is_some_and(|o| o.zone == m.to) =>
                    {
                        Some((m.old, Some(m.new)))
                    }
                    _ => None,
                });
                return Some(cast.collect());
            }
            Instruction::Mill { .. } => ZoneChangeCause::Mill,
            Instruction::Discard { .. } => ZoneChangeCause::Discard,
            Instruction::Destroy { .. } => ZoneChangeCause::Destroy,
            Instruction::Sacrifice { .. } => ZoneChangeCause::Sacrifice,
            Instruction::Move {
                to_zone: fineprint_dsl::expr::Zone::Exile,
                ..
            }
            | Instruction::ExileUntil { .. } => ZoneChangeCause::Exile,
            Instruction::Move { .. } | Instruction::Manifest { .. } | Instruction::Cloak { .. } => {
                ZoneChangeCause::Other
            }
            Instruction::CounterSpell { .. } => ZoneChangeCause::CounterSpell,
            Instruction::SearchLibrary {
                to_zone: fineprint_dsl::expr::Zone::Exile,
                ..
            } => ZoneChangeCause::Exile,
            Instruction::SearchLibrary { .. } => ZoneChangeCause::Other,
            // docs/EXT-DIGITAL.md. The action itself noted what it found or made.
            Instruction::NativeEffect(n) if n.id == "native.digital" => {
                return Some(self.digital_results());
            }
            _ => return None,
        };
        // CR 701.23. A found card that stays in a library keeps its identity there.
        let stays = matches!(
            action,
            Instruction::SearchLibrary {
                to_zone: fineprint_dsl::expr::Zone::Library,
                ..
            }
        );
        let arrival = |to: ZoneId| match action {
            // CR 614.6, 701.6a. "Exile it instead" follows it only into exile.
            Instruction::CounterSpell {
                destination: Some(fineprint_dsl::effect::CounterDestination::Exile),
                ..
            } => to == ZoneId::Exile,
            Instruction::ExileUntil { .. } => to == ZoneId::Exile,
            Instruction::Manifest { .. } | Instruction::Cloak { .. } => to == ZoneId::Battlefield,
            Instruction::Move { to_zone, .. } | Instruction::SearchLibrary { to_zone, .. } => {
                use fineprint_dsl::expr::Zone;
                match to_zone {
                    Zone::Battlefield => to == ZoneId::Battlefield,
                    Zone::Exile => to == ZoneId::Exile,
                    Zone::Graveyard => matches!(to, ZoneId::Graveyard(_)),
                    Zone::Hand => matches!(to, ZoneId::Hand(_)),
                    Zone::Library => matches!(to, ZoneId::Library(_)),
                    _ => false,
                }
            }
            _ => true,
        };
        let mut ids = std::collections::BTreeMap::new();
        for batch in self.events.log().batches_since(mark) {
            for event in &batch.events {
                let GameEvent::ZoneChange { cause, .. } = event.instance.event() else {
                    continue;
                };
                let Outcome::ZoneChange(m) = &event.outcome else {
                    continue;
                };
                // CR 400.7j, 701.17c. Milling tracks a card even if
                // a replacement sent it to another public zone. Exiling
                // requires actual arrival in exile. Only this incarnation
                // can be seen, even if the card has already moved again.
                if *cause != expected || (m.old == m.new && !stays) {
                    continue;
                }
                let public = |id: ObjectId| {
                    // CR 708.2. A face-down permanent is an object that everyone sees.
                    let seen =
                        m.to == ZoneId::Battlefield || self.zones.is_public_info(id) == Some(true);
                    (stays || hidden || seen) && self.object(id).is_some_and(|o| !o.is_token)
                };
                let mut found = Vec::new();
                if arrival(m.to) {
                    found.push(public(m.new).then_some(m.new));
                }
                // CR 731.3a. The other cards of a melded or merged permanent, one entry each.
                for &id in self.events.other_cards(m.new) {
                    if self.zones.object(id).is_some_and(|o| arrival(o.zone)) && public(id) {
                        found.push(Some(id));
                    }
                }
                if !found.is_empty() {
                    ids.insert(m.old, found);
                }
            }
        }
        let each = |(old, found): (ObjectId, Vec<_>)| found.into_iter().map(move |new| (old, new));
        Some(ids.into_iter().flat_map(each).collect())
    }
    fn arrivals(&self, mark: u64, zone: ZoneKind) -> std::collections::BTreeSet<ObjectId> {
        let batches = self.events.log().batches_since(mark).into_iter();
        batches
            .flat_map(|batch| &batch.events)
            .filter_map(|event| match &event.outcome {
                crate::events::Outcome::ZoneChange(m) if m.to.kind() == zone => Some(m.old),
                _ => None,
            })
            .collect()
    }
    fn damaged_players(&self, mark: u64) -> Vec<PlayerId> {
        use crate::events::DamageTarget;
        let events = self.events.log().batches_since(mark).iter();
        let events = events.flat_map(|batch| &batch.events);
        let hit: std::collections::BTreeSet<_> = events
            .filter_map(|incident| match incident.instance.event() {
                GameEvent::Damage {
                    target: DamageTarget::Player(p),
                    amount,
                    ..
                } if *amount > 0 => Some(*p),
                _ => None,
            })
            .collect();
        hit.into_iter().collect()
    }
    fn damage_recipients(&self, mark: u64) -> Option<Vec<ObjectId>> {
        use crate::events::DamageTarget;
        // CR 120.4, 120.8, 614.6. The journal contains final recipients,
        // including redirected damage. No old damage markers are consulted.
        let mut recipients = std::collections::BTreeSet::new();
        for batch in self.events.log().batches_since(mark) {
            for incident in &batch.events {
                if let GameEvent::Damage {
                    target: DamageTarget::Object(id),
                    amount,
                    ..
                } = incident.instance.event()
                    && *amount > 0
                {
                    recipients.insert(*id);
                }
            }
        }
        Some(recipients.into_iter().collect())
    }
    fn measured_result(&self, mark: u64, action: &Instruction, key: &str) -> Option<i64> {
        use crate::events::Outcome;
        use crate::interp::InterpEnv;
        use Instruction::*;
        let action = if let ChooseFrom { body, .. } = action {
            let [only] = body.as_slice() else {
                return None;
            };
            only
        } else {
            action
        };
        let suffix = key.strip_prefix("resolution.action.")?;
        let (verb, noun) = suffix.split_once('.').unwrap_or((suffix, ""));
        match (verb, action) {
            ("damage", DealDamage { .. } | DealDamageGroup { .. } | Bite { .. } | Fight { .. })
            | ("discarded", Discard { .. })
            | ("sacrificed", Sacrifice { .. })
            | ("destroyed", Destroy { .. })
            | ("milled", Mill { .. })
            | (
                "exiled",
                Move {
                    to_zone: fineprint_dsl::expr::Zone::Exile,
                    ..
                },
            )
            | ("removed", RemoveCounters { .. } | RemoveSelectedCounters { .. })
            | (
                "created",
                CreateToken { .. } | CreateCopyToken { .. } | CreatePredefinedToken { .. },
            )
            | ("tapped" | "untapped", TapOrUntap { .. }) => (),
            _ => return None,
        }
        let mut total = 0_i64;
        for batch in self.events.log().batches_since(mark) {
            for entry in &batch.events {
                let event = entry.instance.event();
                if !describes_event(action, event) {
                    continue;
                }
                let n = match (event, &entry.outcome) {
                    (GameEvent::Damage { amount, .. }, _) if noun.is_empty() => *amount,
                    (_, Outcome::CountersRemoved { removed }) if noun == "counter" => *removed,
                    (_, Outcome::TokenCreated { .. }) if noun == "token" => 1,
                    (GameEvent::Tap { object }, _) if verb == "tapped" => {
                        i64::from(self.matches_result_noun(*object, noun)?)
                    }
                    (GameEvent::Untap { object }, _) if verb == "untapped" => {
                        i64::from(self.matches_result_noun(*object, noun)?)
                    }
                    (GameEvent::ZoneChange { cause, .. }, Outcome::ZoneChange(m))
                        if m.old != m.new =>
                    {
                        if verb == "exiled"
                            && (*cause != ZoneChangeCause::Exile || m.to != ZoneId::Exile)
                        {
                            continue;
                        }
                        // CR 608.2h, 400.7. A permanent is checked as it
                        // left. A milled or exiled card is checked after
                        // arrival. A token is never a card.
                        if noun.ends_with("card") {
                            let view = self.object(m.new).or_else(|| self.lki(m.new))?;
                            i64::from(!view.is_token && self.matches_result_noun(m.new, noun)?)
                        } else {
                            i64::from(
                                m.from == ZoneId::Battlefield
                                    && self.matches_result_noun(m.old, noun)?,
                            )
                        }
                    }
                    _ => 0,
                };
                total = total.saturating_add(n);
            }
        }
        Some(total)
    }

    fn execute_nested(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        instruction: &Instruction,
    ) -> Result<(), Interrupt> {
        if runs_others(instruction) || self.play.hooks.flow.performed.is_none() {
            return self.instruction(choices, ctx, instruction);
        }
        // What happens inside this action, such as the payment of a cost, is no action of its own.
        let outer = self.play.hooks.flow.performed.take();
        self.play.hooks.flow.noted = false;
        let mark = ActionMark {
            events: self.event_mark(),
            told: self.play.domain.len(),
            cast: self.play.cast.len(),
            stack: self.play.stack.len(),
        };
        let result = self.instruction(choices, ctx, instruction);
        let done = result.is_ok() && self.was_performed(&mark, instruction);
        self.play.hooks.flow.performed = outer;
        if done {
            self.play.hooks.flow.count_action(instruction, 1);
        }
        result
    }
    fn work_exhausted(&self) -> bool {
        self.work_spent()
    }
    fn remember(
        &mut self,
        source: Option<ObjectId>,
        key: &str,
        into: MemoryStore,
        value: Remembered,
    ) -> Result<(), ChoiceError> {
        let source = source.ok_or_else(|| undone("missing memory source"))?;
        if key.starts_with("turn.accepted.") && into == MemoryStore::Memory {
            let current = self
                .play
                .hooks
                .current
                .as_ref()
                .ok_or_else(|| undone("missing action context"))?;
            if !matches!(value, Remembered::Value(1)) {
                return Err(undone("expected a single accepted action"));
            }
            let name = super::triggers::accepted_key(key, current.controller);
            self.play.used_turn.insert((source, name), 1);
            return Ok(());
        }
        // The greatest number that this object noted under the key this turn.
        if key.starts_with(crate::interp::GREATEST_THIS_TURN) && into == MemoryStore::Memory {
            let Remembered::Value(n) = value else {
                return Err(undone("expected a number to note"));
            };
            let n = u32::try_from(n.max(0)).unwrap_or(u32::MAX);
            let noted = &mut self.play.used_turn;
            let noted = noted.entry((source, key.to_owned())).or_default();
            *noted = n.max(*noted);
            // A size can be such a number.
            return self.refresh_counts().map_err(unasked);
        }
        let mut entries = Vec::new();
        // CR 113.7a, 607.2a. A source that has left still has what it noted before.
        if self.memories.get(source).is_none()
            && let Some(last) = self.lki.get(source)
        {
            *self.memories.get_mut_or_default(source) = last.memory().clone();
        }
        let memory = self.memories.get_mut_or_default(source);
        match value {
            Remembered::Value(n) if into == MemoryStore::Memory => {
                memory.set_choice(key, ChoiceValue::Number(n));
                // A static ability can count what is stored on its permanent.
                if key.starts_with("stored.") {
                    self.refresh_statics(&[source]).map_err(err)?;
                }
                return Ok(());
            }
            Remembered::Value(n) => entries.push(LinkEntry::Int(n)),
            Remembered::Objects(objects) => {
                for id in objects {
                    entries.push(LinkEntry::Object(
                        DurableRef::new(&self.zones, id).map_err(err)?,
                    ));
                }
            }
            Remembered::Votes(votes) => {
                memory.set_choice(
                    key,
                    ChoiceValue::Number(i64::try_from(votes.len()).map_err(err)?),
                );
                let mut tally: BTreeMap<ObjectId, usize> = BTreeMap::new();
                for (index, (player, vote)) in votes.into_iter().enumerate() {
                    memory.set_choice(&format!("{key}.{index}.voter"), ChoiceValue::Player(player));
                    let chosen = match vote {
                        VoteChoice::Player(p) => ChoiceValue::Player(p),
                        VoteChoice::Object(id) => {
                            *tally.entry(id).or_default() += 1;
                            ChoiceValue::Number(i64::try_from(id.get()).map_err(err)?)
                        }
                        VoteChoice::Mode(name) => ChoiceValue::Anchor(name),
                        VoteChoice::YesNo(b) => ChoiceValue::Number(i64::from(b)),
                    };
                    memory.set_choice(&format!("{key}.{index}"), chosen);
                }
                // CR 701.38a. The objects with the most votes, or tied for them.
                let winners = format!("{key}.winners");
                if self.uses_turn_fact(&winners) {
                    let most = tally.values().copied().max().unwrap_or(0);
                    let first = tally.into_iter().filter(|(_, n)| *n == most);
                    let first = Remembered::Objects(first.map(|(id, _)| id).collect());
                    return self.remember(Some(source), &winners, MemoryStore::Memory, first);
                }
                return Ok(());
            }
        }
        if into == MemoryStore::Memory {
            memory.set_choice(
                key,
                ChoiceValue::Number(i64::try_from(entries.len()).map_err(err)?),
            );
        }
        let links = self.play.hooks.flow.links.entry(source).or_default();
        let id = if let Some(&id) = links.get(key) {
            id
        } else {
            let id = self.game.issue_link_id().map_err(err)?;
            links.insert(key.to_owned(), id);
            id
        };
        let store = memory.linked_mut();
        if into == MemoryStore::Memory {
            store.clear_link(id);
        }
        store.define(id);
        for entry in entries {
            store.push(id, entry);
        }
        Ok(())
    }
}

impl ContinuousHost for World {
    fn expire_on_source_cast(
        &mut self,
        effect: EffectId,
        source: ObjectId,
    ) -> Result<(), ChoiceError> {
        if self
            .zones
            .object(source)
            .is_some_and(|o| o.zone == ZoneId::Exile)
        {
            self.play.hooks.flow.cast_expiry.insert(effect, source);
        }
        Ok(())
    }
    fn register_layer_group(
        &mut self,
        mut parts: Vec<(EffectId, ContinuousEffect)>,
        window: Option<ForAsLongAsWindow>,
    ) -> Result<bool, ChoiceError> {
        // REQ-LAYER-001. As `GameState::register_effect`: a state that has one can't be saved.
        if parts
            .iter()
            .any(|(_, e)| e.layer == Layer::L7a && !e.is_cda)
        {
            return Err(undone(StateError::NonCdaInLayer7a));
        }
        let ctx = self.flow_context()?;
        for (_, e) in &mut parts {
            if let Affected::Selector(sel) = &e.affected {
                e.affected = Affected::Objects(
                    interp::select_objects(self, ctx, sel)
                        .map_err(undone)?
                        .items
                        .into_iter()
                        .collect(),
                );
            }
        }
        let mut registry = self.game.effects().clone();
        let board = Board::of(self);
        let env = GameEnvironment::new(&self.game, &board);
        if let Some(w) = window {
            if !registry
                .register_group_for_as_long_as(&env, w, parts)
                .map_err(undone)?
            {
                return Ok(false);
            }
        } else {
            registry.register_group(&env, parts).map_err(undone)?;
        }
        *self.game.effects_mut() = registry;
        self.expire_pairs();
        Ok(true)
    }
    fn register_player_effect(
        &mut self,
        id: EffectId,
        mut effect: PlayerPassEffect,
    ) -> Result<(), ChoiceError> {
        if let PlayerAffected::Selector(selector) = &effect.affected {
            let ctx = self.flow_context()?.clone();
            let initial = interp::resolve_players(self, &ctx, selector).map_err(undone)?;
            self.play
                .hooks
                .flow
                .unlocked
                .insert(id, (selector.clone(), ctx));
            effect.affected = PlayerAffected::Fixed(initial.items.into_iter().collect());
        }
        self.play
            .hooks
            .flow
            .post
            .register_player(id, effect)
            .map_err(undone)
    }
    fn register_rule_effect(
        &mut self,
        id: EffectId,
        mut effect: RuleEffect,
    ) -> Result<(), ChoiceError> {
        let ctx = self.flow_context()?;
        self.fix_generic_amount(ctx, &mut effect.modification)
            .map_err(|why| crate::choice::DefinitionError::new(format!("flow: {why}")))?;
        // CR 611.2c, 702.11b. "You gain hexproof" protects the player who controlled the
        // resolving effect, whoever controls anything later.
        if effect.modification.kind == fineprint_dsl::ability::RuleKind::TargetingRule
            && effect
                .modification
                .params
                .get("target_player")
                .is_some_and(|raw| raw.get("ref").is_some_and(|r| r == "CONTROLLER"))
        {
            let player = ctx.controller.get();
            effect
                .modification
                .params
                .insert("target_player".into(), player.into());
        }
        self.bind_rule_references(ctx, &mut effect.modification);
        self.fix_further_spells(effect.controller, &mut effect.modification);
        self.play
            .hooks
            .flow
            .post
            .register_rule(id, effect)
            .map_err(undone)
    }
    fn compile_modification(
        &self,
        layer: Layer,
        m: &Modification,
        ctx: &EvalContext,
    ) -> Result<LayerModification, ChoiceError> {
        let mut modification = m.clone();
        // CR 602.5. "Only you may activate this ability": the player is fixed now.
        if let Some(given) = modification.params.get_mut("ability") {
            fix_granter(given, ctx.controller);
            fix_players(given, ctx);
        }
        for v in [&mut modification.power, &mut modification.toughness] {
            if let Some(PtValue::Expr(expr)) = v {
                *v = Some(PtValue::Int(
                    interp::eval_value(self, ctx, expr).map_err(undone)?,
                ));
            }
        }
        // CR 608.2h. The one number of SET_BASE_POWER or SET_BASE_TOUGHNESS is fixed too.
        if let Some(PtValue::Expr(expr)) = crate::layers::statics::independent_stat(m) {
            let n = interp::eval_value(self, ctx, &expr).map_err(undone)?;
            modification.params.insert("value".into(), n.into());
        }
        let frozen = CharacteristicEffect {
            layer,
            modification,
            is_cda: None,
            affected: fineprint_dsl::ability::Affected::SameAsLayer(layer),
        };
        crate::layers::statics::compile(
            &Board::of(self).static_inputs(),
            ctx,
            &Default::default(),
            None,
            &frozen,
        )
        .map_err(|e| crate::choice::DefinitionError::new(e).into())
    }
    fn rule_effect_players(
        &self,
        ctx: &EvalContext,
        rule: &RuleModification,
    ) -> Result<PlayerAffected, ChoiceError> {
        match self.rule_players(ctx, rule) {
            Ok(players) => Ok(players),
            // R12: a malformed selector names nobody.
            Err(RulePlayersError::Malformed) => Ok(PlayerAffected::Fixed(Default::default())),
            Err(RulePlayersError::Unevaluated(e)) => Err(undone(e)),
        }
    }
    fn new_timestamp(&mut self) -> Timestamp {
        self.game.stamp_resolved_effect().unwrap_or_else(|e| {
            self.play.error = Some(failure(e.to_string()));
            Timestamp::new(0)
        })
    }
    fn register_delayed_trigger(
        &mut self,
        source: ObjectId,
        controller: PlayerId,
        mut ability: TriggeredAbilityAST,
        mut captured: BTreeMap<String, EventField>,
        one_shot: bool,
    ) -> Result<DelayedTriggerId, ChoiceError> {
        self.pass_on_x(&ability, &mut captured);
        // CR 605.1b. One that watches mana abilities and adds mana is a mana ability too.
        if !one_shot {
            ability.base.is_mana_ability = Some(true);
            if !Self::supports_mana_trigger(&ability) {
                ability.base.is_mana_ability = None;
            }
        }
        Ok(self
            .play
            .hooks
            .flow
            .delayed
            .register(source, controller, ability, captured, one_shot))
    }
    fn event_mark(&self) -> u64 {
        self.events.log().len() as u64
    }
    fn action_occurrences_since(&self, _mark: u64, instructions: &[Instruction]) -> u32 {
        // CR 603.12, 603.12a. `execute_nested` counted what was done, after replacements.
        // A record of what the instructions before it did is no event of its own: the condition
        // around the trigger has already found that it happened, once.
        if matches!(instructions, [Instruction::Remember { .. }]) {
            return 1;
        }
        // An action done again and again is several occurrences, but the parts of one action
        // ("sacrifice a creature and draw a card") are not.
        let done = self.play.hooks.flow.performed.iter().flatten();
        done.map(|(_, n)| *n).max().unwrap_or(0)
    }
    fn queue_triggers(&mut self, mut pending: Vec<PendingTrigger>) -> Result<(), ChoiceError> {
        for p in &mut pending {
            let Some(ability) = &p.snapshot else {
                return Err(err("missing reflexive snapshot"));
            };
            self.pass_on_x(ability, &mut p.bindings);
        }
        self.queue_snapshots(pending);
        Ok(())
    }
}

/// Whether `i` only runs other instructions, which are actions of their own.
fn runs_others(i: &Instruction) -> bool {
    use Instruction::*;
    matches!(
        i,
        If { .. }
            | FollowDamage { .. }
            | FollowMove { .. }
            | ForEach { .. }
            | Repeat { .. }
            | RepeatWhile { .. }
            | May { .. }
            | Unless { .. }
            | ChooseMode { .. }
            | ChooseFrom { .. }
            | LibraryUntil { .. }
            | RandomTrial { .. }
            | ReflexiveTrigger { .. }
    )
}

// An action may emit incidental events, for example a
// payment. Match the described action against the final event log.
fn describes_event(action: &Instruction, event: &GameEvent) -> bool {
    use Instruction::*;
    let movement = |why| matches!(event, GameEvent::ZoneChange {cause,..} if *cause==why);
    match action {
        Sacrifice { .. } => movement(ZoneChangeCause::Sacrifice),
        Discard { .. } => movement(ZoneChangeCause::Discard),
        Destroy { .. } => movement(ZoneChangeCause::Destroy),
        Mill { .. } => movement(ZoneChangeCause::Mill),
        ExileUntil { .. } => movement(ZoneChangeCause::Exile),
        CounterSpell { .. } => movement(ZoneChangeCause::CounterSpell),
        Move { .. } | SearchLibrary { .. } | PutOnTopOrBottom { .. } => {
            matches!(event, GameEvent::ZoneChange { .. })
        }
        Draw { .. } => matches!(event, GameEvent::Draw { .. }),
        TapOrUntap { .. } => matches!(event, GameEvent::Tap { .. } | GameEvent::Untap { .. }),
        PutCounters { .. } | Proliferate { .. } | CopyCounters { .. } | MoveCounters { .. } => {
            matches!(event, GameEvent::AddCounters { .. })
        }
        RemoveCounters { .. } | RemoveSelectedCounters { .. } => {
            matches!(event, GameEvent::RemoveCounters { .. })
        }
        GainLife { .. } => matches!(event,GameEvent::LifeChange{delta,..} if *delta>0),
        LoseLife { .. } => matches!(event,GameEvent::LifeChange{delta,..} if *delta<0),
        SetLife { .. } | ExchangeLife { .. } => matches!(event, GameEvent::LifeChange { .. }),
        DealDamageGroup { .. } | DealDamage { .. } | Bite { .. } | Fight { .. } => {
            matches!(event, GameEvent::Damage { .. })
        }
        CreateToken { .. } | CreatePredefinedToken { .. } | CreateCopyToken { .. } | Populate => {
            matches!(event, GameEvent::CreateToken { .. })
        }
        Attach { .. } => matches!(event, GameEvent::Attach { .. }),
        TurnFaceUp { .. } => matches!(event, GameEvent::TurnFaceUp { .. }),
        TurnFaceDown { .. } => matches!(event, GameEvent::TurnFaceDown { .. }),
        Amass { .. } | Incubate { .. } => matches!(
            event,
            GameEvent::CreateToken { .. } | GameEvent::AddCounters { .. }
        ),
        _ => false,
    }
}

impl World {
    /// CR 121.1. The cards drawn since `mark` that are still in the hand that they were drawn into,
    /// each with the object that it is now. The instructions after the draw refer to them, which
    /// shows them to nobody.
    fn drawn_since(&self, mark: u64) -> Vec<(ObjectId, Option<ObjectId>)> {
        use crate::events::Outcome;
        let batches = self.events.log().batches_since(mark);
        let drawn = batches.iter().flat_map(|b| &b.events).filter_map(|event| {
            let (GameEvent::Draw { .. }, Outcome::ZoneChange(m)) =
                (event.instance.event(), &event.outcome)
            else {
                return None;
            };
            let there = self.zones.object(m.new).is_some_and(|o| o.zone == m.to);
            Some((m.old, there.then_some(m.new)))
        });
        drawn.collect()
    }
}
