// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Live nested instruction execution and duration tracking (REQ-DSL-010, REQ-EVENT-002).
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
use fineprint_dsl::expr::{PlayerSelectorAST, ReferenceAST};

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
    pub(super) unlocked: BTreeMap<EffectId, (PlayerSelectorAST, EvalContext)>,
    expiry: BTreeMap<EffectId, (ExpiryHook, EvalContext)>,
    pub(super) links: BTreeMap<ObjectId, BTreeMap<String, LinkId>>,
}

impl Flow {
    // A pending choice restarts the resolution from its original snapshot.
    // Changes of request ID within that replay do not open fresh budgets: `World::work_scope`
    // around the resolution starts the budget.
    pub(super) fn begin_resolution(&mut self, log: usize) {
        self.effect_start = Some(log);
        self.life_lost = 0;
    }

    /// CR 611.2b. The conditions that end a resolved effect ("for as long as ...").
    pub(super) fn conditions(&self) -> impl Iterator<Item = &ExpiryHook> {
        self.expiry.values().map(|(hook, _)| hook)
    }

    /// REQ-CORE-006, REQ-NFR-006. When resolved effects end (CR 611.2a), the delayed triggers
    /// (CR 603.7), the resolved effects on players and rules (CR 611.2c, 613.10, 613.11), the
    /// controllers behind changes of control and the names of links (CR 607.1) change how the
    /// match goes on. Each part is written only when there are any.
    pub(super) fn encode_pending(&self, out: &mut Vec<u8>) {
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
    }
}

fn err(e: impl std::fmt::Debug) -> ChoiceError {
    ChoiceError::Procedure(format!("flow: {e:?}"))
}

/// Part of a definition can't be carried out.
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
    }

    fn install_links_of(&self, ctx: &mut EvalContext, source: ObjectId) {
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

    // CR 611.2a–b. Remember the resolving context, including its controller and targets.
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
            self.play.hooks.flow.expiry.insert(id, (hook.clone(), ctx));
        }
        Ok(true)
    }
    pub(super) fn expire_flow(&mut self, event: Option<&TurnEvent>) -> Result<(), Interrupt> {
        let mut changed = std::collections::BTreeSet::new();
        loop {
            let mut remove = Vec::new();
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
                    ExpiryHook::SourceLeavesBattlefield(source) => {
                        self.permanents.get(*source).is_none()
                    }
                    ExpiryHook::PlayerStopsControlling { object, player } => {
                        self.combat_object(*object).and_then(|e| e.controller) != Some(*player)
                    }
                    ExpiryHook::BeginningOfStep { player, .. } if self.has_lost(*player) => {
                        matches!(event,Some(TurnEvent::TurnBegins{player:p,..}) if p==player)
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
                self.play.hooks.flow.unlocked.remove(&id);
                self.play.hooks.flow.post.remove(id);
                self.game.remove_effect(id);
            }
            self.expire_pairs();
        }
        let mut events = vec![];
        for object in changed {
            if let Some(permanent) = self.permanents.get(object)
                && let Some(player) = self.combat_object(object).and_then(|e| e.controller)
                && player != permanent.controller()
            {
                // CR 800.4c. Do not briefly give control to a departed seat
                // when the last temporary control effect expires.
                if self.has_lost(player) {
                    self.play.hooks.flow.base_controllers.remove(&object);
                    self.move_card(object, ZoneKind::Exile, None, ZoneChangeCause::Exile)?;
                    continue;
                }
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
            if !self
                .play
                .hooks
                .flow
                .control_effects
                .values()
                .any(|&id| id == object)
            {
                self.play.hooks.flow.base_controllers.remove(&object);
            }
        }
        if !events.is_empty() {
            self.check_ascend()?;
            self.detect_events(&events)?;
        }
        Ok(())
    }

    // CR 611.2c, 613.7b. An exchange creates both changes at one timestamp.
    pub(super) fn change_controllers(
        &mut self,
        changes: &[(ObjectId, PlayerId)],
        duration: &DurationAST,
        source: Option<ObjectId>,
    ) -> Result<(), ChoiceError> {
        let mut ctx = self.flow_context()?.clone();
        ctx.source = source;
        let hook = effects::expiry_hook(self, &ctx, duration).map_err(unasked)?;
        let timestamp = self.game.stamp_resolved_effect().map_err(err)?;
        for &(object, player) in changes {
            if !self.influence(ctx.controller, player) {
                continue;
            }
            let Some(permanent) = self.permanents.get(object) else {
                continue;
            };
            let base = permanent.controller();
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
        }
        // CR 611.3a, 613.5. Counts of "creatures you control" change at once.
        self.refresh_statics(&[]).map_err(unasked)
    }
}

impl FlowHost for World {
    fn execute_nested(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        instruction: &Instruction,
    ) -> Result<(), Interrupt> {
        self.instruction(choices, ctx, instruction)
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
        let mut entries = Vec::new();
        let memory = self.memories.get_mut_or_default(source);
        match value {
            Remembered::Value(n) if into == MemoryStore::Memory => {
                memory.set_choice(key, ChoiceValue::Number(n));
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
                for (index, (player, vote)) in votes.into_iter().enumerate() {
                    memory.set_choice(&format!("{key}.{index}.voter"), ChoiceValue::Player(player));
                    let chosen = match vote {
                        VoteChoice::Player(p) => ChoiceValue::Player(p),
                        VoteChoice::Object(id) => {
                            ChoiceValue::Number(i64::try_from(id.get()).map_err(err)?)
                        }
                        VoteChoice::Mode(name) => ChoiceValue::Anchor(name),
                        VoteChoice::YesNo(b) => ChoiceValue::Number(i64::from(b)),
                    };
                    memory.set_choice(&format!("{key}.{index}"), chosen);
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
        self.fix_references(ctx, &mut effect.modification);
        for (key, value) in effect.modification.params.clone() {
            let Ok(ObjectSelectorAST::Ref(reference)) = serde_json::from_value(value) else {
                continue;
            };
            // CR 611.2. What the resolving effect refers to is known only now.
            let bound = match &reference {
                ReferenceAST::Target { slot } => match ctx.targets.get(*slot as usize) {
                    Some(Some(Referent::Object(id))) => id.get().into(),
                    _ => continue,
                },
                ReferenceAST::Bound { .. }
                | ReferenceAST::Remembered { .. }
                | ReferenceAST::Linked { .. }
                | ReferenceAST::Chosen { .. }
                | ReferenceAST::Enchanted
                | ReferenceAST::Equipped
                | ReferenceAST::AttachedTo => {
                    let Ok(found) = interp::resolve_reference(self, ctx, &reference) else {
                        continue;
                    };
                    let players: Vec<u64> = found
                        .items
                        .iter()
                        .filter_map(|r| match r {
                            Referent::Player(p) => Some(p.get()),
                            Referent::Object(_) => None,
                        })
                        .collect();
                    if !players.is_empty() {
                        effect
                            .modification
                            .params
                            .insert(format!("boundPlayers:{key}"), players.into());
                    }
                    let ids: Vec<u64> = found
                        .items
                        .iter()
                        .filter_map(|r| match r {
                            Referent::Object(id) => Some(id.get()),
                            Referent::Player(_) => None,
                        })
                        .collect();
                    // CR 608.2h. A source attached to nothing names nothing, now or later.
                    let unattached = found.items.is_empty()
                        && matches!(
                            reference,
                            ReferenceAST::Enchanted
                                | ReferenceAST::Equipped
                                | ReferenceAST::AttachedTo
                        );
                    if ids.is_empty() && !unattached {
                        continue;
                    }
                    ids.into()
                }
                _ => continue,
            };
            effect
                .modification
                .params
                .insert(format!("bound:{key}"), bound);
        }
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
        for v in [&mut modification.power, &mut modification.toughness] {
            if let Some(PtValue::Expr(expr)) = v {
                *v = Some(PtValue::Int(
                    interp::eval_value(self, ctx, expr).map_err(undone)?,
                ));
            }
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
        let Some(raw) = rule.params.get("players") else {
            return Ok(self.unnamed_rule_players(rule.kind, ctx.controller));
        };
        // R12: a malformed selector names nobody.
        let Ok(selector) = serde_json::from_value::<PlayerSelectorAST>(raw.clone()) else {
            return Ok(PlayerAffected::Fixed(Default::default()));
        };
        Ok(match selector {
            // CR 611.2c. A group stays open.
            PlayerSelectorAST::Players(_) | PlayerSelectorAST::Ref(ReferenceAST::EachOpponent) => {
                PlayerAffected::Selector(selector)
            }
            // CR 608.2h. Who any other reference names is known only now.
            PlayerSelectorAST::Ref(_) => PlayerAffected::Fixed(
                interp::resolve_players(self, ctx, &selector)
                    .map_err(undone)?
                    .items
                    .into_iter()
                    .collect(),
            ),
        })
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
        ability: TriggeredAbilityAST,
        mut captured: BTreeMap<String, EventField>,
        one_shot: bool,
    ) -> Result<DelayedTriggerId, ChoiceError> {
        self.pass_on_x(&ability, &mut captured);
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
    fn action_occurrences_since(&self, mark: u64, instructions: &[Instruction]) -> u32 {
        // CR 603.12. Count only the described events, after replacements.
        let mut count = 0u32;
        for batch in self.events.log().batches_since(mark) {
            for entry in &batch.events {
                let event = entry.instance.event();
                if describes_event(instructions, event) {
                    count = count.saturating_add(1);
                }
            }
        }
        count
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

// A nested optional action may emit incidental events, for example a
// payment. Match the described action against the final event log.
fn describes_event(body: &[Instruction], event: &GameEvent) -> bool {
    use Instruction::*;
    let movement = |why| matches!(event, GameEvent::ZoneChange {cause,..} if *cause==why);
    body.iter().any(|i| match i {
        If {
            then, otherwise, ..
        } => {
            describes_event(then, event)
                || otherwise
                    .as_ref()
                    .is_some_and(|branch| describes_event(branch, event))
        }
        ForEach { body, .. }
        | Repeat { body, .. }
        | RepeatWhile { body, .. }
        | May { body, .. }
        | Unless { body, .. } => describes_event(body, event),
        ChooseMode { modes, .. } => modes.iter().any(|m| describes_event(&m.effect, event)),
        ReflexiveTrigger {
            if_action_taken, ..
        } => describes_event(if_action_taken, event),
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
        PutCounters { .. } | Proliferate { .. } | MoveCounters { .. } => {
            matches!(event, GameEvent::AddCounters { .. })
        }
        RemoveCounters { .. } => matches!(event, GameEvent::RemoveCounters { .. }),
        GainLife { .. } => matches!(event,GameEvent::LifeChange{delta,..} if *delta>0),
        LoseLife { .. } => matches!(event,GameEvent::LifeChange{delta,..} if *delta<0),
        SetLife { .. } => matches!(event, GameEvent::LifeChange { .. }),
        DealDamage { .. } | Bite { .. } | Fight { .. } => matches!(event, GameEvent::Damage { .. }),
        CreateToken { .. } | CreatePredefinedToken { .. } | CreateCopyToken { .. } | Populate => {
            matches!(event, GameEvent::CreateToken { .. })
        }
        Attach { .. } => matches!(event, GameEvent::Attach { .. }),
        TurnFaceUp { .. } => matches!(event, GameEvent::TurnFaceUp { .. }),
        TurnFaceDown { .. } => matches!(event, GameEvent::TurnFaceDown { .. }),
        _ => false,
    })
}
