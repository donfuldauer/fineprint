// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Sandbox actions use the same event bus and SBA loop as normal play.
use super::*;
use crate::effects::EffectHost;
use crate::sandbox::{
    SandboxApplied, SandboxCommand, SandboxComponents, SandboxError, SandboxHost, StateSandboxHost,
};

fn reject(message: impl std::fmt::Debug) -> SandboxError {
    SandboxError::Rejected(format!("{message:?}"))
}

/// The refusal for an error of a procedure. The text of a definition error names nothing of the
/// definition (REQ-CORE-004).
fn refuse(e: Interrupt) -> SandboxError {
    SandboxError::Rejected(e.to_string())
}

impl World {
    /// Whether two suspended worlds remember the same choices, links and last known
    /// information (CR 607.2, 608.2h), including those of an unfinished resolution.
    /// Of these, `state_hash` covers only the names of links.
    pub(in crate::api) fn remembers_like(&self, other: &World) -> bool {
        let unfinished = |w: &World| {
            let cell = w.play.unfinished.as_ref()?;
            let cell = cell.lock().unwrap_or_else(PoisonError::into_inner);
            cell.as_ref().map(|u| (u.memories.clone(), u.lki.clone()))
        };
        self.memories == other.memories
            && self.lki == other.lki
            && unfinished(self) == unfinished(other)
    }

    /// The world of the unfinished resolution that asks `request`, if one does.
    pub(in crate::api) fn unfinished(
        &self,
        request: &crate::choice::PendingChoiceRequest,
    ) -> Option<super::play::Unfinished> {
        let cell = self.play.unfinished.as_ref()?;
        let cell = cell.lock().unwrap_or_else(PoisonError::into_inner);
        cell.as_ref().filter(|u| u.request == *request).cloned()
    }

    /// Starts the ordinary decision `index`: the match can continue from the world as it is now,
    /// or as an edit or a departure at this decision left it (REQ-API-003, REQ-API-004).
    pub(super) fn restore_edit(&mut self, index: u64) {
        if let Some(snapshot) = self.play.checkpoints.remove(&index) {
            let later = std::mem::take(&mut self.play.checkpoints);
            let unfinished = self.play.unfinished.take();
            let child_checkpoint = self.play.child_checkpoint.take();
            let returned_children = std::mem::take(&mut self.play.returned_children);
            let child_losers = std::mem::take(&mut self.play.child_losers);
            *self = snapshot.as_ref().clone();
            self.play.child_losers = child_losers;
            // CR 730.1a, 730.5. These belong to the run, not to the snapshot: a later child game
            // starts from the checkpoint and resumes with the children still to be returned.
            self.play.unfinished = unfinished;
            self.play.child_checkpoint = child_checkpoint;
            self.play.returned_children = returned_children;
            self.play.checkpoints = later;
            // These are owned by the surrounding procedure until it suspends.
            self.scheduler = None;
            self.turn_state = TurnState::new();
            self.play.opening = None;
        }
        self.play.decision = Some(index);
        self.play.last_decision = Some(index);
    }

    // CR 400.5, 608.2c. A sandbox insertion has no cast or cast-trigger
    // event. Keep the top-first zone and bottom-first resolution stack aligned.
    fn register_sandbox_spell(
        &mut self,
        id: ObjectId,
        position: Position,
    ) -> Result<(), SandboxError> {
        use crate::casting::{CastKind, CastRequest};
        use crate::resolve::{EntryKind, PermanentSpellKind, SpellFacts, StackEntry};
        let obj = self
            .zones
            .object(id)
            .ok_or_else(|| reject("missing stack object"))?;
        let (controller, owner) = (obj.controller, obj.owner);
        let (facts, script) = if obj.face_down {
            (
                SpellFacts::permanent(PermanentSpellKind::Plain),
                super::resolve::Script::default(),
            )
        } else {
            let face = self.face(id).ok_or_else(|| reject("missing stack face"))?;
            let script = self.script(&CastRequest {
                object: id,
                caster: controller,
                kind: CastKind::Spell {
                    face_index: 0,
                    cast_mode: "NORMAL".into(),
                },
            });
            if script.modes.is_some() || script.slots.iter().any(|s| s.min > 0) {
                return Err(reject("stack edit requires explicit targets or modes"));
            }
            (super::resolve::spell_facts(face), script)
        };
        let len = self.play.stack.len();
        let index = match position {
            Position::Top => len,
            Position::Bottom => 0,
            Position::Index(n) => len.saturating_sub(n),
        };
        self.play.stack.insert(
            index,
            StackEntry {
                id,
                source: Some(id),
                controller,
                owner,
                kind: EntryKind::Spell(facts),
                targets: vec![],
                instructions: vec![],
                has_intervening_if: false,
            },
        );
        self.bind(id, script, &[]).map_err(refuse)
    }

    pub(super) fn edit_components(
        &mut self,
        command: &SandboxCommand,
    ) -> Result<SandboxApplied, SandboxError> {
        let mut host = StateSandboxHost::new(SandboxComponents {
            game: self.game.clone(),
            zones: self.zones.clone(),
            ids: self.ids.clone(),
            permanents: self.permanents.clone(),
            memories: self.memories.clone(),
            lki: self.lki.clone(),
            events: self.events.clone(),
            knowledge: self.play.knowledge.clone(),
            mana_pools: self.play.pools.clone(),
            lands_played: self
                .play
                .lands
                .iter()
                .map(|(&p, &v)| (p, u32::try_from(v).unwrap_or_default()))
                .collect(),
        });
        let spawn = if let SandboxCommand::SpawnCard { card_def_id, .. } = command {
            let def = self
                .catalog
                .get(card_def_id)
                .ok_or_else(|| reject("unknown definition"))?;
            host = host.with_cards([def], self.format.card_policy.clone());
            Some(def.clone())
        } else {
            None
        };
        if let SandboxCommand::MutatePermanent { object, mutations } = command {
            use crate::sandbox::PermanentMutation;
            let definition = |id| {
                self.zones
                    .object(id)
                    .and_then(|o| self.defs.get(&o.card))
                    .ok_or_else(|| reject("missing component"))
            };
            for mutation in mutations {
                match mutation {
                    PermanentMutation::Meld { partner } => {
                        crate::layouts::MeldedPair::new(
                            definition(*object)?,
                            definition(*partner)?,
                        )
                        .map_err(reject)?;
                    }
                    PermanentMutation::SetTransformed(true)
                        if definition(*object)?.layout
                            != fineprint_dsl::card::LayoutBehavior::DfcNonmodal =>
                    {
                        return Err(reject(
                            "transformation requires a nonmodal double-faced permanent",
                        ));
                    }
                    _ => {}
                }
            }
        }
        let applied = host.apply(command)?;
        let c = host.components().clone();
        self.game = c.game;
        self.zones = c.zones;
        self.ids = c.ids;
        self.permanents = c.permanents;
        if let SandboxCommand::MutatePermanent { object, mutations } = command
            && mutations
                .iter()
                .any(|m| matches!(m, crate::sandbox::PermanentMutation::SetController(_)))
            && let Some(base) = self.play.hooks.flow.base_controllers.get_mut(object)
            && let Some(edited) = self.permanents.get(*object)
        {
            *base = edited.controller();
        }
        self.memories = c.memories;
        self.lki = c.lki;
        self.events = c.events;
        self.play.cursor = self.events.log().len();
        self.play.knowledge = c.knowledge;
        self.play.pools = c.mana_pools;
        self.play.lands = c
            .lands_played
            .into_iter()
            .map(|(p, v)| (p, i64::from(v)))
            .collect();
        // CR 122.1c, 122.1d, 122.1h. These counters work however they were put on. The edit triggers
        // nothing, so its events aren't walked.
        if let SandboxCommand::MutatePermanent { object, mutations } = command {
            for mutation in mutations {
                if let crate::sandbox::PermanentMutation::SetCounter { kind, amount } = mutation
                    && *amount > 0
                {
                    crate::effects::ensure_counter_rules(self, *object, kind).map_err(refuse)?;
                }
            }
        }
        if let (Some(id), Some(def)) = (applied.spawned, spawn) {
            let card = self.zones.object(id).ok_or_else(|| reject(id))?.card;
            Arc::make_mut(&mut self.defs).insert(card, def);
            if let SandboxCommand::SpawnCard {
                zone: ZoneId::Stack,
                position,
                ..
            } = command
            {
                self.register_sandbox_spell(id, *position)?;
            }
            self.game
                .stamp_object(id, crate::layers::StampReason::EntersZone)
                .map_err(reject)?;
        }
        if matches!(command, SandboxCommand::MutatePermanent { .. }) {
            self.expire_face_down().map_err(refuse)?;
        }
        let edited = match command {
            SandboxCommand::MutatePermanent { object, .. } => Some(*object),
            _ => applied.spawned,
        };
        // CR 708.2a. A permanent made face down shows nothing of its card.
        if let Some(id) = edited.filter(|id| !self.play.face_down_effects.contains_key(id))
            && self
                .permanents
                .get(id)
                .is_some_and(|p| p.status().face_down)
        {
            crate::effects::StateHost::set_face_down_profile(self, id, "DEFAULT")
                .map_err(reject)?;
        }
        if matches!(
            command,
            SandboxCommand::MutatePermanent { .. } | SandboxCommand::SpawnCard { .. }
        ) {
            self.rebuild_statics().map_err(refuse)?;
            // An edit triggers nothing.
            self.sync_controllers(None).map_err(refuse)?;
        }
        if let SandboxCommand::JumpToPhaseStep {
            step,
            clear_stack,
            clear_combat,
            ..
        } = command
        {
            self.end_upkeep_reveals(*step);
            if *clear_stack {
                self.play.stack.clear();
                self.play.awaken.clear();
                self.play.links.stack_cleared();
                self.end_stack_reveals();
            }
            if *clear_combat {
                self.finish_combat();
            }
        }
        if let Some(injection) = host.injected().first() {
            let before = self.play.injected_layers.len() as u64;
            self.inject(injection)?;
            // Distinguish engine-local roots with different ad hoc rule scripts.
            let mut command = serde_json::to_vec(command).map_err(reject)?;
            let chain = |last: Option<Digest>, added: &[u8]| {
                let mut bytes = Vec::new();
                last.encode_canonical(&mut bytes);
                bytes.extend_from_slice(added);
                Some(sha256(&bytes))
            };
            self.play.injections = chain(self.play.injections, &command);
            // CR-098, CR 608.2h. The command doesn't say whom its references named. The layers
            // and the replacement effects have their own parts in the state hash.
            let layers = &self.play.injected_layers;
            for entry in layers.rule_effects().filter(|(id, _)| id.get() >= before) {
                entry.encode_canonical(&mut command);
            }
            for entry in layers.player_effects().filter(|(id, _)| id.get() >= before) {
                entry.encode_canonical(&mut command);
            }
            self.play.told_injections = chain(self.play.told_injections, &command);
        }
        Ok(applied)
    }
}

impl SandboxHost for World {
    type Snapshot = Arc<World>;
    fn snapshot(&self) -> Self::Snapshot {
        Arc::new(self.clone())
    }
    fn restore(&mut self, snapshot: Self::Snapshot) {
        *self = Arc::unwrap_or_clone(snapshot);
    }
    fn apply(&mut self, command: &SandboxCommand) -> Result<SandboxApplied, SandboxError> {
        let applied = self
            .apply_with_choices(command, &mut ChoiceContext::interactive())
            .map_err(refuse)?;
        self.follow_edit();
        Ok(applied)
    }
    fn run_sba_and_triggers(&mut self) -> Result<(), SandboxError> {
        self.settle_edit(&mut ChoiceContext::interactive())
            .map_err(refuse)
    }
}

impl World {
    pub(super) fn intervene(
        &mut self,
        request: &Intervention,
        choices: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt> {
        if let Some(command) = &request.movement {
            self.apply_with_choices(command, choices)?;
            self.follow_edit();
        }
        if request.settle {
            self.settle_edit(choices)?;
        }
        Ok(())
    }

    /// CR 611.3b. The static abilities of the edited position count at once, not only from the next
    /// time that a player receives priority. A fault in them is reported there, as in play.
    fn follow_edit(&mut self) {
        if let Ok(rules) = self.live_rules() {
            self.play.rules = rules;
        }
    }

    fn settle_edit(&mut self, choices: &mut ChoiceContext<'_>) -> Result<(), Interrupt> {
        // CR 104.4b, 733.4. The match didn't come to this position by itself. That an edit settles
        // where another edit did, or where the resumed action goes on, repeats no loop.
        choices.loops = None;
        crate::turn::settle_before_priority(self, choices)?;
        choices.loops = None;
        self.check_game_over();
        Ok(())
    }

    fn apply_with_choices(
        &mut self,
        command: &SandboxCommand,
        choices: &mut ChoiceContext<'_>,
    ) -> Result<SandboxApplied, Interrupt> {
        let SandboxCommand::MoveObject {
            object,
            to,
            position,
            bypass_replacements,
            bypass_triggers,
        } = command
        else {
            return self
                .edit_components(command)
                .map_err(|e| failure(e.to_string()));
        };
        let before = self
            .zones
            .object(*object)
            .ok_or_else(|| failure("unknown object".into()))?;
        if to.owner().is_some_and(|p| p != before.owner) {
            return Err(failure("wrong destination owner".into()));
        }
        let card = before.card;
        // CR 613.1b. A live control change does not touch the zone record.
        let controller = self.live_controller(*object).unwrap_or(before.controller);
        let controlled = |z| matches!(z, ZoneKind::Battlefield | ZoneKind::Stack);
        let event = GameEvent::ZoneChange {
            object: *object,
            request: MoveRequest {
                to: to.kind(),
                position: *position,
                face_down: before.zone == *to && before.face_down,
                controller: (controlled(before.zone.kind()) && controlled(to.kind()))
                    .then_some(controller),
            },
            cause: ZoneChangeCause::Other,
        };
        self.play.suppress_triggers = *bypass_triggers;
        let result = if *bypass_replacements {
            self.execute_one(event)
                .and_then(|()| self.return_exiled(choices))
        } else {
            self.emit(choices, EventBatch::from_events(vec![event]))
                .map(|_| ())
        };
        self.play.suppress_triggers = false;
        result?;
        if self.zones.object(*object).is_none() {
            self.pop_entry(*object);
        }
        if let Some(id) = self.zones.object_of_card(card)
            && id != *object
            && self
                .zones
                .object(id)
                .is_some_and(|o| o.zone == ZoneId::Stack)
        {
            self.register_sandbox_spell(id, *position)
                .map_err(|e| failure(e.to_string()))?;
        }
        Ok(SandboxApplied::default())
    }

    fn inject(&mut self, node: &crate::sandbox::InjectedNode) -> Result<(), SandboxError> {
        use crate::sandbox::InjectedKind;
        use fineprint_dsl::ability::{Affected, StaticEffect};
        use serde::Deserialize;
        let source = node.source;
        let controller = node.controller;
        let mut ctx = crate::interp::EvalContext::new(controller);
        ctx.source = source;
        match node.kind {
            InjectedKind::Trigger => {
                let ability = fineprint_dsl::ability::TriggeredAbilityAST::deserialize(&node.node)
                    .map_err(reject)?;
                if !ability.effect.iter().all(super::instructions::supported) {
                    return Err(reject("unavailable trigger instruction"));
                }
                let source = source.unwrap_or(ObjectId::new(0));
                if self.play.injected.iter().any(|r| {
                    r.source == source && r.ability.base.ability_id == ability.base.ability_id
                }) {
                    return Err(reject("duplicate trigger id"));
                }
                self.play
                    .injected
                    .push(crate::triggers::TriggerRegistration {
                        source,
                        controller,
                        ability,
                    });
            }
            InjectedKind::ContinuousEffect => match StaticEffect::deserialize(&node.node)
                .map_err(reject)?
            {
                StaticEffect::Rule(mut modification) => {
                    // R12. Only the engine writes what a reference was found to name.
                    super::fixed_refs::strip_engine_keys(&mut modification);
                    // Evaluated as while the instruction of a printed effect is carried out, which
                    // limits the players and objects by the range of influence of `controller`.
                    let outer = self.play.hooks.current.replace(ctx.clone());
                    let players = self.injected_rule_players(&ctx, &modification);
                    let amount = self.fix_generic_amount(&ctx, &mut modification);
                    self.bind_rule_references(&ctx, &mut modification);
                    self.play.hooks.current = outer;
                    // A refusal comes before the timestamp, so it changes nothing.
                    let players = players?;
                    amount.map_err(reject)?;
                    let timestamp = self.game.issue_timestamp().map_err(reject)?;
                    let id =
                        fineprint_base::ids::EffectId::new(self.play.injected_layers.len() as u64);
                    self.play
                        .injected_layers
                        .register_rule(
                            id,
                            crate::layers::RuleEffect {
                                timestamp,
                                controller,
                                source,
                                origin: crate::layers::EffectOrigin::Resolved,
                                players,
                                modification,
                            },
                        )
                        .map_err(reject)?;
                    self.refresh_rules().map_err(refuse)?;
                }
                StaticEffect::Char(c) => {
                    let Affected::Selector(selector) = &c.affected else {
                        return Err(reject("sameAsLayer requires a group"));
                    };
                    let affected = crate::interp::select_objects(self, &ctx, selector)
                        .map_err(reject)?
                        .items
                        .into_iter()
                        .collect();
                    let modification = crate::layers::statics::compile(
                        &Board::of(self).static_inputs(),
                        &ctx,
                        &Default::default(),
                        Some(&crate::layers::statics::count_values(
                            &Board::of(self).static_inputs(),
                        )),
                        &c,
                    )
                    .map_err(reject)?;
                    let timestamp = self.game.stamp_resolved_effect().map_err(reject)?;
                    self.game
                        .register_effect(
                            crate::layers::ContinuousEffect {
                                source,
                                controller,
                                timestamp,
                                layer: c.layer,
                                is_cda: c.is_cda.unwrap_or(false),
                                origin: crate::layers::EffectOrigin::Resolved,
                                affected: crate::layers::Affected::Objects(affected),
                                modification,
                            },
                            None,
                        )
                        .map_err(reject)?;
                }
                StaticEffect::Player(p) => {
                    let players = crate::interp::resolve_players(self, &ctx, &p.affected)
                        .map_err(reject)?
                        .items;
                    let timestamp = self.game.issue_timestamp().map_err(reject)?;
                    let id =
                        fineprint_base::ids::EffectId::new(self.play.injected_layers.len() as u64);
                    self.play
                        .injected_layers
                        .register_player(
                            id,
                            crate::layers::PlayerPassEffect {
                                source,
                                controller,
                                timestamp,
                                origin: crate::layers::EffectOrigin::Resolved,
                                affected: crate::layers::PlayerAffected::Fixed(
                                    players.into_iter().collect(),
                                ),
                                modification: p.modification,
                            },
                        )
                        .map_err(reject)?;
                }
            },
            InjectedKind::ReplacementEffect => self.inject_replacement(&ctx, &node.node)?,
        }
        Ok(())
    }

    /// The players of an injected rule effect: those of the same words in a resolved printed
    /// effect ([`World::rule_players`], CR 608.2h, 611.2c). Where the printed effect would apply
    /// to nobody or be left out, the command is refused (REQ-API-003). The text repeats nothing
    /// of the node (R12).
    fn injected_rule_players(
        &self,
        ctx: &crate::interp::EvalContext,
        rule: &fineprint_dsl::ability::RuleModification,
    ) -> Result<crate::layers::PlayerAffected, SandboxError> {
        use super::fixed_refs::RulePlayersError;
        use crate::layers::PlayerAffected;
        let refused = |why: &str| {
            SandboxError::Rejected(format!("the `players` selector of the rule effect {why}"))
        };
        match self.rule_players(ctx, rule) {
            Err(RulePlayersError::Malformed) => Err(refused("is malformed")),
            Err(RulePlayersError::Unevaluated(_)) => Err(refused("names no player")),
            // Without `players` the set always holds the controller.
            Ok(PlayerAffected::Fixed(named)) if named.is_empty() => Err(refused("names no player")),
            Ok(players) => Ok(players),
        }
    }

    fn inject_replacement(
        &mut self,
        ctx: &crate::interp::EvalContext,
        node: &serde_json::Value,
    ) -> Result<(), SandboxError> {
        use crate::replacement::{
            Action, BusEventKind as K, EventMatcher, ReplacementEffect, tier_from_ability,
        };
        use fineprint_dsl::ability::{
            EventKind, EventSubject, ReplacementAbilityAST, ReplacementOp,
        };
        use serde::Deserialize;
        let a = ReplacementAbilityAST::deserialize(node).map_err(reject)?;
        use fineprint_dsl::ability::{FilterValue, ShieldUses};
        let counter_modes = super::replacement::counter_modes(&a).is_some();
        if a.matcher.event == EventKind::Enters && !counter_modes {
            for op in &a.replace_with {
                if let ReplacementOp::ModifyEvent { set } = op {
                    let counter = matches!(set.get("counterKind"),Some(FilterValue::Name(k)) if !k.trim().is_empty());
                    let amount = set.contains_key("amount") || set.contains_key("counterCount");
                    let from = set.contains_key("counterCountFrom");
                    let filtered = matches!(set.get("counterMultiplier"),Some(FilterValue::Name(n)) if matches!(n.as_str(), "MATCHING_PERMANENTS"|"MATCHING_GRAVEYARD"|"MATCHING_HAND"));
                    let named = |n: &str| matches!(set.get("counterMultiplier"),Some(FilterValue::Name(m)) if m == n);
                    let valid = !set.is_empty()
                        && (filtered == set.contains_key("counterFilter")
                            || named("CREATURES_DIED"))
                        && named("VALUE") == set.contains_key("counterValue")
                        && set.contains_key("counterAggregate")
                            == set.contains_key("counterAttribute")
                        && counter == (amount || from)
                        && !(from && amount)
                        && !(set.contains_key("amount") && set.contains_key("counterCount"))
                        && set.iter().all(|(key, v)| match (key.as_str(), v) {
                            ("controller", FilterValue::Name(n)) => n == "CONTROLLER",
                            ("copyFrom", FilterValue::Name(n)) => {
                                n == "SOURCE" && ctx.source.is_some()
                            }
                            ("grantKeyword", FilterValue::Name(n)) => matches!(
                                n.as_str(),
                                "flying"
                                    | "haste"
                                    | "fear"
                                    | "first strike"
                                    | "double strike"
                                    | "trample"
                                    | "reach"
                                    | "vigilance"
                                    | "menace"
                                    | "deathtouch"
                                    | "lifelink"
                                    | "hexproof"
                                    | "indestructible"
                            ),
                            ("beginDayIfNeither", FilterValue::Bool(true)) => {
                                set.len() == 1
                                    && matches!(
                                        &a.matcher.affected,
                                        EventSubject::Object(
                                            fineprint_dsl::expr::ObjectSelectorAST::Ref(
                                                fineprint_dsl::expr::ReferenceAST::SelfRef
                                            )
                                        )
                                    )
                            }
                            ("tapped", FilterValue::Bool(_)) => true,
                            ("prepared" | "attacking", FilterValue::Bool(flag)) => *flag,
                            (super::event_clauses::LOOK_AT_HAND, FilterValue::Name(whose)) => {
                                whose == "AN_OPPONENT" && set.len() == 1
                            }
                            ("tapUnlessReveal" | "tapUnlessBehold", FilterValue::Predicate(_)) => {
                                set.len() == 1
                            }
                            (
                                super::replacement::COUNTER_IF_REVEAL,
                                FilterValue::Predicate(_),
                            ) => amount && !set.contains_key("counterMultiplier"),
                            ("counterFilter", FilterValue::Predicate(_)) => {
                                filtered || named("CREATURES_DIED")
                            }
                            ("counterValue", FilterValue::Value(_)) => true,
                            ("counterAggregate", FilterValue::Name(s)) => {
                                filtered && fineprint_dsl::expr::AggregateOp::from_wire(s).is_some()
                            }
                            ("counterSourceKind",FilterValue::Name(s)) => filtered && !s.trim().is_empty()
                                && matches!(set.get("counterAttribute"),Some(FilterValue::Name(attr)) if attr=="COUNTERS"),
                            ("counterAttribute", FilterValue::Name(s)) => {
                                filtered
                                    && s != "MANA_SYMBOLS"
                                    && fineprint_dsl::expr::AggregateAttr::from_wire(s).is_some()
                            }
                            ("tapUnlessPayLife", FilterValue::Int(n)) => *n > 0 && set.len() == 1,
                            ("counterKind", _) => counter,
                            (super::replacement::MANA_SOURCE, FilterValue::Name(s)) => {
                                fineprint_dsl::expr::MANA_SOURCES.contains(&s.as_str())
                                    && matches!(set.get("counterMultiplier"),
                                        Some(FilterValue::Name(n)) if n == "MANA_SPENT_TO_CAST")
                            }
                            ("amount" | "counterCount", FilterValue::Int(n)) => *n > 0,
                            ("counterCountFrom", FilterValue::Name(n)) => {
                                matches!(n.as_str(), "X" | "CHOSEN_CHAPTER")
                            }
                            ("counterMultiplier", FilterValue::Name(n)) => {
                                amount
                                    && (filtered
                                        || matches!(
                                            n.as_str(),
                                            "COLORS_SPENT_TO_CAST"
                                                | "LIFE_GAINED_THIS_TURN"
                                                | "LIFE_LOST_THIS_TURN"
                                                | "KICKER_PAID"
                                                | "CREATURES_CONVOKED"
                                                | "CREATURES_DIED"
                                                | "VALUE"
                                                | "MANA_SPENT_TO_CAST"
                                                | "SOURCE_POWER"
                                                | "SOURCE_TOUGHNESS"
                                                | "SOURCE_SAME_COUNTERS"
                                                | "TOTAL_HAND_SIZE"
                                                | "MAX_OPPONENT_DRAW"
                                                | "OPPONENT_LIFE_LOST"
                                        ))
                            }
                            _ => false,
                        });
                    if !valid {
                        return Err(reject("invalid entry modification"));
                    }
                }
            }
        }
        // Use the same continuous DSL rules as printed abilities for replacements
        // that decide at event time, rather than freezing their object selector.
        let live = match a.matcher.event {
            EventKind::ZoneChange => {
                matches!(a.replace_with.as_slice(), [ReplacementOp::Skip])
                    || matches!(a.replace_with.as_slice(), [ReplacementOp::Instead{instructions}] if instructions.iter().all(super::instructions::supported))
                    || matches!(a.replace_with.as_slice(), [ReplacementOp::ModifyEvent{set}] if set.len()==1 && matches!(set.get("to"),Some(FilterValue::Zone(_))))
            }
            EventKind::Drawn => {
                matches!(a.replace_with.as_slice(),[ReplacementOp::ModifyEvent{set}] if matches!(set.get("dredge"),Some(FilterValue::Int(n)) if *n>0) || matches!(set.get("drawSelection"),Some(FilterValue::Name(n)) if n=="LAND_OR_NONLAND"))
            }
            EventKind::Enters => {
                counter_modes
                    || a.replace_with.iter().all(|op| match op {
                        ReplacementOp::Choose { choice, .. } => {
                            choice.kind == fineprint_dsl::choice::ChoiceKind::CreatureType
                        }
                        ReplacementOp::ModifyEvent { set } => {
                            set.contains_key("counterKind")
                                || set.contains_key("copyFrom")
                                || set.contains_key("controller")
                                || set.contains_key("tapped")
                        }
                        _ => false,
                    })
            }
            _ => false,
        };
        if live && a.shield.is_none() {
            for (key, value) in a.matcher.filters.iter().flatten() {
                let valid = match (a.matcher.event, key.as_str(), value) {
                    (_, _, FilterValue::Any)
                    | (EventKind::ZoneChange, "from" | "to", FilterValue::Zone(_)) => true,
                    (EventKind::ZoneChange, "to", FilterValue::Name(n)) => n == "HAND_OR_LIBRARY",
                    (EventKind::Drawn, "player", FilterValue::Name(n)) => n == "CONTROLLER",
                    (EventKind::Enters, "caster", FilterValue::Name(n)) => n == "CONTROLLER",
                    (EventKind::Enters, "fromCasterHand", FilterValue::Bool(_)) => {
                        matches!(a.matcher.filters.as_ref().and_then(|m|m.get("caster")),Some(FilterValue::Name(n)) if n=="CONTROLLER")
                    }
                    (EventKind::Enters, "controller", FilterValue::Name(n)) => {
                        matches!(n.as_str(), "CONTROLLER" | "OPPONENT")
                    }
                    _ => false,
                };
                if !valid {
                    return Err(reject("incompatible replacement filter"));
                }
            }
            if a.matcher.event == EventKind::ZoneChange
                && !matches!(a.matcher.affected, EventSubject::Object(_))
            {
                return Err(reject("zone changes require an object subject"));
            }
            let source = ctx.source.unwrap_or(ObjectId::new(0));
            if self
                .play
                .injected_replacements
                .iter()
                .any(|(s, _, r)| *s == source && r.base.ability_id == a.base.ability_id)
            {
                return Err(reject("duplicate replacement id"));
            }
            self.play
                .injected_replacements
                .push((source, ctx.controller, a));
            return Ok(());
        }
        let mut m = EventMatcher::new(K::ZoneChange);
        match a.matcher.event {
            EventKind::ZoneChange => {}
            EventKind::Dies => {
                m.from = Some(ZoneKind::Battlefield);
                m.to = Some(ZoneKind::Graveyard);
            }
            EventKind::Enters => m.to = Some(ZoneKind::Battlefield),
            EventKind::LeavesBattlefield => m.from = Some(ZoneKind::Battlefield),
            EventKind::LeavesGraveyard => m.from = Some(ZoneKind::Graveyard),
            EventKind::PutIntoGraveyard => m.to = Some(ZoneKind::Graveyard),
            EventKind::Exiled => m.to = Some(ZoneKind::Exile),
            EventKind::ReturnedToHand => m.to = Some(ZoneKind::Hand),
            EventKind::Discarded => m.cause = Some(ZoneChangeCause::Discard),
            EventKind::Milled => m.cause = Some(ZoneChangeCause::Mill),
            EventKind::Sacrificed => m.cause = Some(ZoneChangeCause::Sacrifice),
            EventKind::Destroyed => m.cause = Some(ZoneChangeCause::Destroy),
            EventKind::Countered => m.cause = Some(ZoneChangeCause::CounterSpell),
            EventKind::TokenCreated => m.kind = Some(K::CreateToken),
            EventKind::Attached => m.kind = Some(K::Attach),
            EventKind::Unattached => m.kind = Some(K::Unattach),
            EventKind::TurnedFaceUp => m.kind = Some(K::TurnFaceUp),
            EventKind::Drawn => m.kind = Some(K::Draw),
            EventKind::DamageDealt => m.kind = Some(K::Damage),
            EventKind::Tapped => m.kind = Some(K::Tap),
            EventKind::Untapped => m.kind = Some(K::Untap),
            EventKind::CountersPut => m.kind = Some(K::AddCounters),
            EventKind::CountersRemoved => m.kind = Some(K::RemoveCounters),
            _ => return Err(reject("unavailable replacement event")),
        }
        for (key, value) in a.matcher.filters.iter().flatten() {
            match (key.as_str(), value) {
                (_, FilterValue::Any) => {}
                ("from", FilterValue::Zone(z)) => {
                    m.from = Some(crate::effects::zone_kind(*z).ok_or_else(|| reject(z))?)
                }
                ("to", FilterValue::Zone(z)) => {
                    m.to = Some(crate::effects::zone_kind(*z).ok_or_else(|| reject(z))?)
                }
                ("combat", FilterValue::Bool(b)) => m.combat = Some(*b),
                ("amountBelow", FilterValue::Int(n)) => m.amount_below = Some(*n),
                ("amountAtLeast", FilterValue::Int(n)) => m.amount_at_least = Some(*n),
                ("kind", FilterValue::Name(k)) => m.counter_kind = Some(k.clone()),
                _ => return Err(reject("unavailable replacement filter")),
            }
        }
        let removal = super::replacement::prevention_counter(&a).map(str::to_owned);
        let mut consume = Vec::new();
        let mut shield = match a.shield.as_ref().map(|v| v.uses) {
            None => None,
            Some(ShieldUses::Count(n)) => Some(crate::replacement::Shield::Uses(n)),
            Some(ShieldUses::CounterBacked) => {
                let source = ctx.source.ok_or_else(|| reject("missing counter source"))?;
                let kind = a
                    .shield
                    .and_then(|s| s.counter_kind)
                    .ok_or_else(|| reject("missing shield counter"))?;
                m.requires_counter = Some((source, kind.clone()));
                consume.push(GameEvent::RemoveCounters {
                    target: crate::events::CounterTarget::Object(source),
                    kind,
                    amount: 1,
                });
                None
            }
        };
        if a.optional == Some(true) {
            return Err(reject("optional replacement requires a choice"));
        }
        let action = match a.replace_with.as_slice() {
            [ReplacementOp::Skip] if !consume.is_empty() => Action::Instead(consume),
            [ReplacementOp::Skip] => Action::Skip,
            [ReplacementOp::ModifyEvent { .. }] if !consume.is_empty() => {
                return Err(reject(
                    "counter-backed modification cannot spend its counter",
                ));
            }
            [ReplacementOp::ModifyEvent { set }] if set.len() == 1 => {
                use crate::replacement::{AmountOp, Modification};
                Action::Modify(match set.first_key_value().map(|(k, v)| (k.as_str(), v)) {
                    Some(("to", FilterValue::Zone(z))) => Modification::SetDestination(
                        crate::effects::destination("MODIFY_EVENT", *z).map_err(reject)?,
                    ),
                    Some(("add", FilterValue::Int(n)))
                        if matches!(
                            a.matcher.event,
                            EventKind::CountersPut | EventKind::DamageDealt
                        ) =>
                    {
                        Modification::Amount(AmountOp::Add(*n))
                    }
                    Some(("multiply", FilterValue::Int(n))) if *n >= 0 => {
                        Modification::Amount(AmountOp::Mul(*n))
                    }
                    Some(("amount", FilterValue::Int(n))) if *n >= 0 => {
                        Modification::Amount(AmountOp::Set(*n))
                    }
                    Some(("controller", FilterValue::Name(n))) if n == "CONTROLLER" => {
                        Modification::SetController(ctx.controller)
                    }
                    Some(("copyFrom", FilterValue::Name(n))) if n == "SOURCE" => {
                        Modification::EntersAsCopyOf(
                            ctx.source.ok_or_else(|| reject("missing copy source"))?,
                        )
                    }
                    Some(("faceDown", FilterValue::Bool(b))) => Modification::SetFaceDown(*b),
                    _ => return Err(reject("unavailable replacement modification")),
                })
            }
            [
                ReplacementOp::Prevent { amount: None },
                ReplacementOp::ModifyEvent { .. },
            ] => {
                let source = ctx
                    .source
                    .ok_or_else(|| reject("missing prevention source"))?;
                let kind = removal.ok_or_else(|| reject("invalid prevention follow-up"))?;
                Action::Prevent {
                    then: vec![GameEvent::RemoveCounters {
                        target: crate::events::CounterTarget::Object(source),
                        kind,
                        amount: 1,
                    }],
                }
            }
            [ReplacementOp::Prevent { amount }] => {
                if let Some(expr) = amount {
                    if shield.is_some() || !consume.is_empty() {
                        return Err(reject("multiple shield limits"));
                    }
                    shield = Some(crate::replacement::Shield::Pool(
                        crate::interp::eval_value(self, ctx, expr).map_err(reject)?,
                    ));
                }
                Action::Prevent { then: consume }
            }
            _ => return Err(reject("unavailable replacement operation")),
        };
        let mut matches = Vec::new();
        match &a.matcher.affected {
            EventSubject::Object(sel) => {
                for id in crate::interp::select_objects(self, ctx, sel)
                    .map_err(reject)?
                    .items
                {
                    matches.push(EventMatcher {
                        affected_object: Some(id),
                        ..m.clone()
                    });
                }
            }
            EventSubject::Players(group) => {
                for id in crate::interp::resolve_players(
                    self,
                    ctx,
                    &fineprint_dsl::expr::PlayerSelectorAST::Players(*group),
                )
                .map_err(reject)?
                .items
                {
                    matches.push(EventMatcher {
                        affected_player: Some(id),
                        ..m.clone()
                    });
                }
            }
        }
        if matches.is_empty() {
            return Err(reject("replacement affects no objects or players"));
        }
        for matcher in matches {
            let mut effect = ReplacementEffect::new(
                self.game.issue_effect_id().map_err(reject)?,
                matcher,
                action.clone(),
            );
            effect.description.clone_from(&a.base.ability_id);
            effect.shield = shield;
            effect.source = ctx.source;
            effect.tier = tier_from_ability(a.is_self_replacement, a.tier_hint);
            effect.overrides_614_5 = a.overrides_614_5.unwrap_or(false);
            self.replacements.add(effect).map_err(reject)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::host_tests::world;
    use super::*;
    use crate::api::test_support::{P1, P2};
    use fineprint_dsl::effect::DurationAST;
    use serde_json::json;

    // REQ-API-003. CR 611.2c. Control expiry exposes the edited base.
    #[test]
    fn req_api_003_sandbox_controller_survives_expiry() {
        let (mut w, id) = world(3, 0);
        w.play.hooks.current = Some(super::super::environment::context(P1, id));
        w.change_controllers(&[(id, P2)], &DurationAST::UntilEndOfTurn, Some(id))
            .unwrap();
        w.edit_components(&SandboxCommand::MutatePermanent {
            object: id,
            mutations: vec![crate::sandbox::PermanentMutation::SetController(P2)],
        })
        .unwrap();
        w.end_of_turn_cleanup().unwrap();
        assert_eq!(w.permanents.get(id).unwrap().controller(), P2);
    }

    // REQ-API-003. CR 613.1b. An edit keeps the current controller, not the stored one.
    #[test]
    fn req_api_003_sandbox_move_to_stack_keeps_live_controller() {
        let (mut w, id) = world(3, 0);
        let card = w.zones.object(id).unwrap().card;
        w.play.hooks.current = Some(super::super::environment::context(P1, id));
        w.change_controllers(&[(id, P2)], &DurationAST::UntilEndOfTurn, Some(id))
            .unwrap();
        w.apply(&SandboxCommand::MoveObject {
            object: id,
            to: ZoneId::Stack,
            position: Position::Top,
            bypass_replacements: true,
            bypass_triggers: true,
        })
        .unwrap();
        let spell = w.zones.object_of_card(card).unwrap();
        let record = w.zones.object(spell).unwrap();
        assert_eq!(record.zone, ZoneId::Stack);
        assert_eq!(record.controller, P2);
    }

    // REQ-API-003, REQ-EVENT-001. CR 614.12. Reject before installing the rule.
    #[test]
    fn req_api_003_sandbox_rejects_incomplete_modifications() {
        let (mut w, id) = world(3, 0);
        let ctx = super::super::environment::context(P1, id);
        let entry = |set: serde_json::Value| {
            json!({
                "kind":"REPLACEMENT","abilityId":"charge",
                "match":{"event":"ENTERS","affected":{"ref":"SELF"}},
                "replaceWith":[{"op":"MODIFY_EVENT","set":set}]
            })
        };
        for set in [
            json!({"counterKind":"charge","counterCountFrom":"unknown"}),
            json!({"counterKind":"charge","counterCount":1,"counterAggregate":"MAX"}),
            json!({"counterKind":"charge","counterCount":1,"counterMultiplier":"MATCHING_PERMANENTS",
                "counterFilter":{"pred":"IS_CREATURE"},"counterAggregate":"MAX","counterAttribute":"unknown"}),
            json!({"controller":"unknown"}),
            json!({"copyFrom":"unknown"}),
            json!({"counterKind":"charge","amount":-1}),
            json!({"tapped":null}),
            json!({"tapped":"unknown"}),
        ] {
            assert!(w.inject_replacement(&ctx, &entry(set)).is_err());
            assert!(w.play.injected_replacements.is_empty());
        }
        w.inject_replacement(&ctx, &entry(json!({"counterKind":"charge","amount":2})))
            .unwrap();
        // CR 614.1d. Entering tapped is one of the modifications a live entry carries out.
        let mut tapped = entry(json!({"tapped":true}));
        tapped["abilityId"] = json!("slow");
        w.inject_replacement(&ctx, &tapped).unwrap();
        // A later replacement can override the orientation to untapped.
        let mut untapped = entry(json!({"tapped":false}));
        untapped["abilityId"] = json!("ready");
        w.inject_replacement(&ctx, &untapped).unwrap();
        assert_eq!(w.play.injected_replacements.len(), 3);
        let mut shield = json!({
            "kind":"REPLACEMENT","abilityId":"shield",
            "shield":{"uses":"COUNTER_BACKED","counterKind":"shield"},
            "match":{"event":"DIES","affected":{"ref":"SELF"}},
            "replaceWith":[{"op":"MODIFY_EVENT","set":{"amount":1}}]
        });
        assert!(
            w.inject_replacement(&ctx, &shield)
                .unwrap_err()
                .to_string()
                .contains("counter-backed")
        );
        shield["replaceWith"] = json!([{"op":"SKIP"}]);
        w.inject_replacement(&ctx, &shield).unwrap();
    }

    // REQ-API-003, REQ-DSL-009. CR 112.1. A frozen replacement can't send an object to the stack either,
    // and its matcher may name it.
    #[test]
    fn req_dsl_009_sandbox_rejects_what_is_no_destination() {
        let (mut w, id) = world(3, 0);
        let ctx = super::super::environment::context(P1, id);
        let to = |zone: &str| {
            json!({
                "kind":"REPLACEMENT","abilityId":"away",
                "match":{"event":"LEAVES_BATTLEFIELD","filters":{"to":"STACK"},
                    "affected":{"ref":"SELF"}},
                "replaceWith":[{"op":"MODIFY_EVENT","set":{"to":zone}}]
            })
        };
        let before = w.replacements.ids().len();
        for zone in ["STACK", "ANTE", "OUTSIDE_GAME"] {
            let why = w.inject_replacement(&ctx, &to(zone)).unwrap_err();
            let part = format!("MODIFY_EVENT to {zone}");
            assert!(why.to_string().contains(&part), "{why}");
            assert_eq!(w.replacements.ids().len(), before);
        }
        w.inject_replacement(&ctx, &to("EXILE")).unwrap();
        assert_eq!(w.replacements.ids().len(), before + 1);
        // One that is read at each event is left out there, with a fault.
        let mut live = to("STACK");
        live["match"] = json!({"event":"ZONE_CHANGE","filters":{"to":"GRAVEYARD"},
            "affected":{"ref":"SELF"}});
        w.inject_replacement(&ctx, &live).unwrap();
        let card = w.zones.object(id).unwrap().card;
        let destroy = serde_json::from_value(json!({"op":"DESTROY","objects":{"ref":"SELF"}}));
        w.instruction(
            &mut crate::choice::ChoiceContext::auto_default(),
            &ctx,
            &destroy.unwrap(),
        )
        .unwrap();
        let moved = w.zones.object_of_card(card).unwrap();
        assert_eq!(w.zones.object(moved).unwrap().zone, ZoneId::Graveyard(P1));
        assert_eq!(super::super::host_tests::faults(&w).len(), 1);
    }
}
