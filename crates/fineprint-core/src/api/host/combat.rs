// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Turn-based combat actions through the API (REQ-API-001, REQ-API-002, REQ-TURN-002).
//! The choice session replays from the turn boundary. Declarations use the same transactions
//! as casting so a suspended cost payment cannot publish a partially declared attack.

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::ids::{EffectId, ObjectId, PlayerId, Timestamp};
use fineprint_dsl::ability::{CostAST, EventKind, RuleKind, StaticEffect};
use fineprint_dsl::card::AbilityAST;
use fineprint_dsl::expr::{ObjectSelectorAST, PlayerSelectorAST, ValueExpressionAST, Zone};

use super::{Board, Domain, World, failure};
use crate::casting::{CostAction, CostHost, PayError};
use crate::choice::{
    ChoiceContext, ChoiceError, ChoiceOptions, ChoicePayload, ChoiceReason, ChoiceResponse,
    ChoiceTarget, ChoiceType, DefinitionError, Interrupt, PendingChoiceRequest, TargetSlot,
    ValidatorContract, ValidatorRule,
};
use crate::combat::{
    self, AttackCandidate, AttackHost, AttackOutcome, AttackState, Attacked, BlockCandidate,
    BlockEvents, BlockHost, BlockOutcome, BlockState, CombatDamage, CombatantFacts, DamageHost,
    DamageStart, DamageState, DamageStep, Declaration,
};
use crate::effects::EffectHost;
use crate::events::{CounterTarget, DamageTarget, EventBatch, GameEvent, Step};
use crate::interp::{EvalContext, PlayerStat, resolve_players, select_filtered, select_objects};
use crate::keywords::{KeywordFacts, KeywordRegistry};
use crate::layers::{
    EffectOrigin, Evaluated, PlayerAffected, PostLayerEffects, PostLayerEnvironment, RuleEffect,
    RuleEntry, RuleSet, build_rule_set, literal_of,
};
use crate::permanent::{AttackState as Attacking, AttackTarget};
use crate::sba::SbaEnvironment;
use crate::triggers::{EventField, TriggerEvent};
use crate::txn::Transactions;

/// Facts which must survive priority windows or are shared by the declaration callbacks.
#[derive(Clone, Debug, Default)]
pub(super) struct Combat {
    active: Option<PlayerId>,
    defender: Option<PlayerId>,
    single_defender: Option<PlayerId>,
    declared: bool,
    seen_blocked: BTreeSet<ObjectId>,
    luminaries: BTreeSet<ObjectId>,
    /// Whether each attacked permanent was a luminary and a battle at the last check of its
    /// types ([`World::leave_combat_by_type`]). Never encoded or hashed: every decision follows a
    /// check, so there it equals the types that the permanent has.
    attacked_types: BTreeMap<ObjectId, (bool, bool)>,
    bands: Vec<BTreeSet<ObjectId>>,
    first: Option<DamageStart>,
    rules: RuleSet,
    triggers: Vec<TriggerEvent>,
    damage: Vec<CombatDamage>,
    /// The link id of the optional attack cost being paid by tapping and its attacker, set only
    /// during that payment: never encoded or hashed.
    pub(super) paying: Option<(String, ObjectId)>,
}

fn keywords(card: &Evaluated) -> impl Iterator<Item = &fineprint_dsl::ability::KeywordInstanceAST> {
    card.characteristics
        .abilities
        .iter()
        .filter_map(|a| match a {
            AbilityAST::Keyword(k) => Some(k),
            _ => None,
        })
}

fn has(card: &Evaluated, keyword: &str) -> bool {
    keywords(card).any(|k| k.keyword == keyword)
}

// The built-in macro definitions are immutable. Expansions still belong to
// the individual ability, and custom registries remain independent.
pub(super) static ALL_KEYWORDS: std::sync::LazyLock<KeywordRegistry> =
    std::sync::LazyLock::new(KeywordRegistry::with_all);

fn facts(card: &Evaluated) -> KeywordFacts {
    let mut facts = KeywordFacts::default();
    for k in keywords(card) {
        if let Ok(expansion) = ALL_KEYWORDS.expand(k) {
            facts.merge(&expansion.facts);
        }
    }
    facts
}

impl PostLayerEnvironment for World {
    fn players(&self) -> Vec<PlayerId> {
        self.game.turn_order().to_vec()
    }

    fn matches_player(
        &self,
        selector: &PlayerSelectorAST,
        controller: PlayerId,
        source: Option<ObjectId>,
        candidate: PlayerId,
    ) -> bool {
        let mut ctx = EvalContext::new(controller);
        ctx.source = source;
        resolve_players(self, &ctx, selector).is_ok_and(|r| r.items.contains(&candidate))
    }
}

impl World {
    pub(super) fn combat_object(&self, id: ObjectId) -> Option<Evaluated> {
        if self.permanents.get(id)?.status().phased_out {
            return None;
        }
        Board::of(self).live_value(id)
    }

    /// Share a layer pass within one immutable inspection. Missing and unlisted
    /// permanents are left for callers' individual lookups.
    pub(super) fn evaluated_permanents(
        &self,
        ids: &[ObjectId],
    ) -> std::collections::BTreeMap<ObjectId, Evaluated> {
        let board = Board::of(self);
        let mut values = crate::layers::evaluate_live(&board.static_inputs(), ids, None);
        ids.iter()
            .filter_map(|&id| {
                if self.permanents.get(id)?.status().phased_out {
                    return None;
                }
                values.remove(&id).map(|(v, _)| (id, v))
            })
            .collect()
    }

    fn combat_creatures(
        &self,
        owner: PlayerId,
    ) -> impl Iterator<Item = (ObjectId, Evaluated)> + '_ {
        self.permanents.ids().into_iter().filter_map(move |id| {
            let card = self.combat_object(id)?;
            (card
                .controller
                .is_some_and(|p| crate::format::paired::members(&self.game, owner).any(|q| p == q))
                && card.characteristics.card_types.contains("Creature"))
            .then_some((id, card))
        })
    }

    /// The rules that `ability` of `id` states and that function in `zone` with their conditions
    /// met. A keyword stands for the abilities it expands to, each with its own zones and
    /// condition (CR 113.6b, 702.41a, 702.61a).
    fn functioning_rules(
        &self,
        ability: &AbilityAST,
        id: ObjectId,
        controller: PlayerId,
        zone: Zone,
    ) -> Vec<fineprint_dsl::ability::RuleModification> {
        let holds = |base: &fineprint_dsl::ability::AbilityBase| {
            base.condition.as_ref().is_none_or(|predicate| {
                let ctx = self.linked_context(controller, id);
                crate::interp::InterpEnv::object(self, id).is_some_and(|subject| {
                    crate::interp::eval_predicate_object(self, &ctx, predicate, &subject)
                        .unwrap_or(false)
                })
            })
        };
        // Some keyword rules (affinity) carry their zones themselves.
        let here = |rule: &fineprint_dsl::ability::RuleModification| {
            rule.params.get("functionsIn").is_none_or(|zones| {
                serde_json::from_value::<Vec<Zone>>(zones.clone())
                    .is_ok_and(|zones| zones.contains(&zone))
            })
        };
        let mut rules = Vec::new();
        let mut read = |ability: &AbilityAST| {
            if let AbilityAST::Static(s) = ability
                && s.base
                    .functions_in
                    .as_deref()
                    .unwrap_or(&[Zone::Battlefield])
                    .contains(&zone)
                && holds(&s.base)
            {
                rules.extend(s.effects.iter().filter_map(|e| match e {
                    StaticEffect::Rule(rule) if here(rule) => {
                        let mut rule = rule.clone();
                        super::fixed_refs::strip_engine_keys(&mut rule);
                        Some(rule)
                    }
                    _ => None,
                }));
            }
        };
        match ability {
            AbilityAST::Keyword(k) => {
                if k.base
                    .functions_in
                    .as_ref()
                    .is_none_or(|zones| zones.contains(&zone))
                    && holds(&k.base)
                    && let Ok(expansion) = ALL_KEYWORDS.expand(k)
                {
                    expansion.abilities.iter().for_each(read);
                }
            }
            _ => read(ability),
        }
        rules
    }

    /// CR 113.6b, 702.61a. What a spell prohibits while it is on the stack. Its other rules that
    /// function there are about casting the spell itself and are read then (`cost_rules`).
    fn register_stack_prohibitions(&self, effects: &mut PostLayerEffects) -> Result<(), Interrupt> {
        let board = Board::of(self);
        for entry in &self.play.stack {
            if !matches!(entry.kind, crate::resolve::EntryKind::Spell(_)) {
                continue;
            }
            let Some(spell) = board.live_value(entry.id) else {
                continue;
            };
            for ability in &spell.characteristics.abilities {
                for modification in
                    self.functioning_rules(ability, entry.id, entry.controller, Zone::Stack)
                {
                    if modification.kind != RuleKind::Prohibition {
                        continue;
                    }
                    let players = match modification.params.get("players") {
                        None => {
                            PlayerAffected::Fixed(self.game.turn_order().iter().copied().collect())
                        }
                        Some(raw) => match serde_json::from_value(raw.clone()) {
                            Ok(selector) => PlayerAffected::Selector(selector),
                            Err(_) => continue,
                        },
                    };
                    let effect = RuleEffect {
                        source: Some(entry.id),
                        controller: entry.controller,
                        timestamp: self
                            .game
                            .timestamps()
                            .object_timestamp(entry.id)
                            .unwrap_or_else(|| Timestamp::new(entry.id.get())),
                        origin: EffectOrigin::Static { granted_at: None },
                        players,
                        modification,
                    };
                    effects
                        .register_rule(EffectId::new(effects.len() as u64), effect)
                        .map_err(|e| failure(format!("stack rule: {e:?}")))?;
                }
            }
        }
        Ok(())
    }

    /// The players a rule without `players` applies to: a permission is its controller's, any
    /// other rule everyone's.
    pub(super) fn unnamed_rule_players(
        &self,
        kind: RuleKind,
        controller: PlayerId,
    ) -> PlayerAffected {
        PlayerAffected::Fixed(match kind {
            RuleKind::CastPermission
            | RuleKind::PlayPermission
            | RuleKind::TimingPermission
            | RuleKind::AdditionalLandPlay
            | RuleKind::MaxHandSize
            | RuleKind::AltCostGrant
            | RuleKind::PaymentMethod
            | RuleKind::CostReduction => BTreeSet::from([controller]),
            _ => self.game.turn_order().iter().copied().collect(),
        })
    }

    /// Rebuild from the layer-evaluated board at every declaration and priority window.
    pub(super) fn live_rules(&self) -> Result<RuleSet, Interrupt> {
        let mut effects = self.live_player_effects()?;
        for (_, rule) in self.play.hooks.flow.post.rule_effects() {
            effects
                .register_rule(EffectId::new(effects.len() as u64), rule.clone())
                .map_err(|e| failure(format!("resolved rule: {e:?}")))?;
        }
        let board = Board::of(self);
        let layers = self.game.effects();
        // Share the immutable scan, retaining per-object fallback for unlisted IDs.
        let ids = self.permanents.ids();
        let mut evaluated = (!layers.is_empty()).then(|| self.evaluated_permanents(&ids));
        for id in ids {
            if self
                .permanents
                .get(id)
                .is_none_or(|p| p.status().phased_out)
            {
                continue;
            }
            let Some(card) = evaluated
                .as_mut()
                .and_then(|m| m.remove(&id))
                .or_else(|| board.live_value(id))
            else {
                continue;
            };
            let Some(controller) = card.controller else {
                continue;
            };
            if self
                .permanents
                .get(id)
                .is_some_and(|p| p.designation("Suspected").is_some())
            {
                for (kind, key) in [
                    (RuleKind::Evasion, "attackers"),
                    (RuleKind::BlockRestriction, "blockers"),
                ] {
                    let mut modification = fineprint_dsl::ability::RuleModification::new(kind);
                    modification
                        .params
                        .insert(key.into(), serde_json::json!({"ref":"SELF"}));
                    if kind == RuleKind::Evasion {
                        modification.params.insert("minBlockers".into(), 2.into());
                    }
                    let effect = RuleEffect {
                        source: Some(id),
                        controller,
                        timestamp: self
                            .game
                            .timestamps()
                            .object_timestamp(id)
                            .unwrap_or_else(|| Timestamp::new(id.get())),
                        origin: EffectOrigin::Static { granted_at: None },
                        players: PlayerAffected::Fixed(
                            self.game.turn_order().iter().copied().collect(),
                        ),
                        modification,
                    };
                    effects
                        .register_rule(EffectId::new(effects.len() as u64), effect)
                        .map_err(|e| failure(format!("{e:?}")))?;
                }
            }
            for ability in &card.characteristics.abilities {
                let rules = self.functioning_rules(ability, id, controller, Zone::Battlefield);
                // CR 702.11, 702.16, 702.18: bind the protected object
                // and expand the current player set into concrete caster ids.
                let mut bound = Vec::new();
                for mut m in rules {
                    if m.kind == RuleKind::TargetingRule {
                        if !m.params.contains_key("target_player")
                            && !m.params.contains_key("target_object")
                        {
                            m.params.insert("target_object".into(), id.get().into());
                        }
                        if let Some(raw) = m.params.get("source_player")
                            && !raw.is_u64()
                        {
                            if let Ok(selector) =
                                serde_json::from_value::<PlayerSelectorAST>(raw.clone())
                            {
                                for &p in self.game.turn_order() {
                                    if self.matches_player(&selector, controller, Some(id), p) {
                                        let mut single = m.clone();
                                        single
                                            .params
                                            .insert("source_player".into(), p.get().into());
                                        bound.push(single);
                                    }
                                }
                            }
                            continue;
                        }
                    }
                    bound.push(m);
                }
                for modification in bound {
                    let players = if let Some(raw) = modification.params.get("players") {
                        let Ok(selector) = serde_json::from_value::<PlayerSelectorAST>(raw.clone())
                        else {
                            continue;
                        };
                        PlayerAffected::Selector(selector)
                    } else {
                        self.unnamed_rule_players(modification.kind, controller)
                    };
                    let effect = RuleEffect {
                        source: Some(id),
                        controller,
                        timestamp: self
                            .game
                            .timestamps()
                            .object_timestamp(id)
                            .unwrap_or_else(|| Timestamp::new(id.get())),
                        origin: EffectOrigin::Static { granted_at: None },
                        players,
                        modification,
                    };
                    let key = EffectId::new(effects.len() as u64);
                    effects
                        .register_rule(key, effect)
                        .map_err(|e| failure(format!("live rule: {e:?}")))?;
                }
            }
        }
        self.register_stack_prohibitions(&mut effects)?;
        Ok(build_rule_set(&effects, self))
    }

    /// The objects that a resolved effect's `key` reference named when the effect began, if it
    /// was captured then (`register_rule_effect`).
    pub(super) fn names_bound(entry: &RuleEntry, key: &str, id: ObjectId) -> Option<bool> {
        let bound = entry.modification.params.get(&format!("bound:{key}"))?;
        Some(match bound {
            serde_json::Value::Array(ids) => ids.iter().any(|v| v.as_u64() == Some(id.get())),
            one => one.as_u64()? == id.get(),
        })
    }

    pub(super) fn combat_selects(&self, entry: &RuleEntry, key: &str, id: ObjectId) -> bool {
        if let Some(named) = Self::names_bound(entry, key, id) {
            return named;
        }
        let Some(raw) = entry.modification.params.get(key) else {
            return false;
        };
        let Ok(selector) = serde_json::from_value::<ObjectSelectorAST>(raw.clone()) else {
            return false;
        };
        select_objects(self, &Self::rule_context(entry), &selector)
            .is_ok_and(|r| r.items.contains(&id))
    }

    /// Whether `sel` selects damage source `id` where it is, or where it last was (CR 608.2h).
    /// The event binds the source, so a selector without zones does not mean the battlefield.
    fn protected_from_source(
        &self,
        ctx: &EvalContext,
        sel: &ObjectSelectorAST,
        id: ObjectId,
    ) -> bool {
        let ObjectSelectorAST::Filter(filter) = sel else {
            return false;
        };
        let live = crate::interp::InterpEnv::object(self, id);
        let departed = if live.is_none() {
            crate::interp::InterpEnv::lki(self, id)
        } else {
            None
        };
        let Some(view) = live.as_ref().or(departed.as_ref()) else {
            return false;
        };
        let mut filter = filter.clone();
        filter.zones.get_or_insert_with(|| vec![view.zone]);
        select_filtered(self, ctx, &filter, departed.as_ref()).is_ok_and(|r| r.items.contains(&id))
    }

    // CR 702.16e, 615.1: compile prevention only for this batch. Register it
    // on the replacement bus so other applicable effects still compete.
    /// A prevention whose amount can't be evaluated is left out alone and noted in `faults`.
    pub(super) fn protection_effects(
        &self,
        batch: &EventBatch,
        registry: &mut crate::replacement::ReplacementRegistry,
        faults: &mut Vec<DefinitionError>,
    ) -> Result<Vec<EffectId>, Interrupt> {
        use crate::replacement::{Action, BusEventKind, EventMatcher, ReplacementEffect};
        use fineprint_dsl::ability::{EventSubject, ReplacementOp};
        let mut ids = Vec::new();
        if !batch
            .events()
            .iter()
            .any(|e| matches!(e.event(), GameEvent::Damage { .. }))
        {
            return Ok(ids);
        }
        // CR 702.16e covers sources anywhere, such as a spell on the stack.
        let batch_sources: BTreeSet<ObjectId> = batch
            .events()
            .iter()
            .filter_map(|e| match e.event() {
                GameEvent::Damage { source, .. } => *source,
                _ => None,
            })
            .collect();
        let damaging = |target: ObjectId| -> BTreeSet<ObjectId> {
            batch
                .events()
                .iter()
                .filter_map(|e| match e.event() {
                    GameEvent::Damage {
                        source,
                        target: DamageTarget::Object(o),
                        ..
                    } if *o == target => *source,
                    _ => None,
                })
                .collect()
        };
        let mut next = u64::MAX;
        for id in self.permanents.ids() {
            let Some(card) = self.combat_object(id) else {
                continue;
            };
            let Some(controller) = card.controller else {
                continue;
            };
            let ctx = super::environment::context(controller, id);
            for keyword in keywords(&card) {
                let Ok(exp) = ALL_KEYWORDS.expand(keyword) else {
                    continue;
                };
                for r in exp.replacements() {
                    if r.matcher.event != EventKind::DamageDealt {
                        continue;
                    }
                    let [ReplacementOp::Prevent { amount }] = r.replace_with.as_slice() else {
                        continue;
                    };
                    let EventSubject::Object(sel) = &r.matcher.affected else {
                        continue;
                    };
                    let Ok(mut sources) = select_objects(self, &ctx, sel) else {
                        continue;
                    };
                    sources.items.extend(
                        batch_sources
                            .iter()
                            .copied()
                            .filter(|&s| self.protected_from_source(&ctx, sel, s)),
                    );
                    let sources: BTreeSet<ObjectId> = sources
                        .items
                        .into_iter()
                        .filter(|&o| {
                            self.live_controller(o)
                                .is_none_or(|p| self.influence(controller, p))
                        })
                        .collect();
                    // CR 702.64b, 615.7. "Prevent N of that damage" is a separate allowance for
                    // each source that deals damage to the permanent in this event.
                    let shields: Vec<(BTreeSet<ObjectId>, Option<i64>)> = match amount {
                        None => vec![(sources, None)],
                        Some(n) => {
                            let n = match crate::interp::eval_value(self, &ctx, n) {
                                Ok(n) => n,
                                Err(e) => {
                                    faults.push(
                                        DefinitionError::new(format!("prevention amount: {e:?}"))
                                            .of_ability(&r.base.ability_id)
                                            .of_object(Some(id)),
                                    );
                                    continue;
                                }
                            };
                            if n <= 0 {
                                continue;
                            }
                            damaging(id)
                                .intersection(&sources)
                                .map(|&s| ([s].into(), Some(n)))
                                .collect()
                        }
                    };
                    for (sources, pool) in shields {
                        while registry.get(EffectId::new(next)).is_some() {
                            next = next.saturating_sub(1);
                        }
                        let key = EffectId::new(next);
                        let mut matcher = EventMatcher::new(BusEventKind::Damage);
                        matcher.affected_object = Some(id);
                        let mut effect =
                            ReplacementEffect::new(key, matcher, Action::Prevent { then: vec![] })
                                .with_source(id)
                                .with_description(if pool.is_some() {
                                    r.base.ability_id.as_str()
                                } else {
                                    "protection"
                                });
                        effect.shield = pool.map(crate::replacement::Shield::Pool);
                        registry.add(effect).map_err(|e| failure(e.to_string()))?;
                        registry.damage_sources.insert(key, sources);
                        ids.push(key);
                    }
                }
            }
        }
        Ok(ids)
    }

    fn defending_seats(&self) -> Vec<PlayerId> {
        let order = self.game.turn_order();
        let active = self.attacking_player();
        let start = order.iter().position(|&p| p == active).unwrap_or(0);
        order
            .iter()
            .cycle()
            .skip(start + 1)
            .take(order.len().saturating_sub(1))
            .copied()
            .filter(|&p| {
                !crate::format::paired::allied(&self.game, active, p)
                    && self.influence(active, p)
                    && self
                        .play
                        .combat
                        .single_defender
                        .is_none_or(|selected| p == selected)
            })
            .collect()
    }

    fn defense(&self, target: AttackTarget) -> Option<PlayerId> {
        match target {
            AttackTarget::Player(p) => Some(p),
            AttackTarget::Permanent(id) => {
                let card = self.combat_object(id);
                // CR 310.9g. A permanent that stopped being a battle keeps its protector.
                self.sba_env
                    .battle_protector(id)
                    .filter(|_| {
                        card.as_ref()
                            .is_none_or(|c| c.characteristics.card_types.contains("Battle"))
                    })
                    .or(card?.controller)
            }
        }
    }

    /// CR 506.4, 506.4c-e. Removes from combat what no longer has the card types its place in
    /// combat needs. Call it whenever continuous effects may have changed: a permanent that
    /// regains the type later does not return to combat.
    pub(super) fn leave_combat_by_type(&mut self) -> Result<(), Interrupt> {
        let mut fighting = BTreeSet::new();
        // Each attacked permanent, with the player its attackers were declared against.
        let mut attacked = BTreeMap::new();
        for id in self.permanents.ids() {
            let Some(p) = self.permanents.get(id) else {
                continue;
            };
            let combat = p.combat();
            if combat.attack != Attacking::NotAttacking || !combat.blocking.is_empty() {
                fighting.insert(id);
            }
            if let Attacking::Attacking(Some(AttackTarget::Permanent(target))) = combat.attack
                && self.permanents.get(target).is_some()
            {
                attacked.insert(target, self.permanents.defending_player(id));
            }
        }
        let ids: Vec<ObjectId> = attacked
            .keys()
            .copied()
            .chain(fighting.iter().copied())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let before = std::mem::take(&mut self.play.combat.attacked_types);
        if ids.is_empty() {
            return Ok(());
        }
        let mut cards = self.evaluated_permanents(&ids);
        for id in ids {
            let Some(card) = cards.remove(&id).or_else(|| self.combat_object(id)) else {
                continue;
            };
            let types = &card.characteristics.card_types;
            let battle = types.contains("Battle");
            let fights = fighting.contains(&id);
            let luminary = types.contains("Luminary");
            // CR 506.4e. An attacked battle that is now only a luminary stays attacked if its
            // protector, the recorded defender, controls it.
            let still_attacked = attacked.get(&id).is_some_and(|&defender| {
                let luminary =
                    luminary && (battle || defender.is_none() || defender == card.controller);
                match before.get(&id) {
                    // CR 506.4. It stopped being the only type it was attacked as. Gaining the
                    // other one at the same time doesn't matter: it was not both before.
                    Some((true, false)) => luminary,
                    Some((false, true)) => battle,
                    _ => battle || luminary,
                }
            });
            if still_attacked {
                self.play
                    .combat
                    .attacked_types
                    .insert(id, (luminary, battle));
            }
            let fight_ends = fights && (battle || !types.contains("Creature"));
            let attack_ends = attacked.contains_key(&id) && !still_attacked;
            let result = if fight_ends && still_attacked && !battle {
                // CR 506.4d. It is still a luminary that is being attacked.
                self.permanents.stop_fighting(id)
            } else if attack_ends && fights && !fight_ends {
                // CR 506.4d. It is still a blocking creature.
                self.permanents.stop_being_attacked(id);
                Ok(())
            } else if fight_ends || attack_ends {
                self.permanents.remove_from_combat(id)
            } else {
                Ok(())
            };
            result.map_err(|e| failure(format!("leaving combat: {e:?}")))?;
        }
        Ok(())
    }

    pub(super) fn combat_defender(&self, attacker: ObjectId) -> Option<PlayerId> {
        self.permanents.defending_player(attacker)
    }

    pub(super) fn has_attackers(&self) -> bool {
        self.play.combat.declared || !DamageHost::attackers(self).is_empty()
    }

    pub(super) fn needs_first_strike(&self) -> bool {
        combat::begin_damage(self).two_steps
    }

    pub(super) fn finish_combat(&mut self) {
        combat::end_combat(&mut self.permanents);
        self.play.combat = Combat::default();
    }

    pub(super) fn combat_step(
        &mut self,
        step: Step,
        active: PlayerId,
        choices: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt> {
        self.play.combat.active = Some(active);
        match step {
            Step::BeginningOfCombat if !self.format.players.attack_multiple_players => {
                // CR 802.2. Without the multiple-defender option, choose one opponent.
                self.restore_edit(choices.next_request_id().get());
                if self.has_lost(active) {
                    return Ok(());
                }
                let players = self.defending_seats();
                if players.len() > 1 {
                    let request = PendingChoiceRequest {
                        request_id: choices.next_request_id(),
                        chooser: active,
                        choice_type: ChoiceType::ChoosePlayer,
                        reason: ChoiceReason {
                            cr: "CR 802.2".into(),
                            source: None,
                        },
                        min: 1,
                        max: 1,
                        hidden: false,
                        reveal_to: vec![],
                        default_on_timeout: ChoiceResponse::SubmitPlayer { player: players[0] },
                        options: ChoiceOptions::Validator(ValidatorContract {
                            min: 1,
                            max: 1,
                            rule: ValidatorRule::Payload,
                        }),
                        payload: ChoicePayload::ChoosePlayer { players },
                    };
                    let answer = choices.ask(request.clone())?;
                    request.validate(&answer).map_err(failure)?;
                    if let ChoiceResponse::SubmitPlayer { player } = answer {
                        self.play.combat.single_defender = Some(player);
                    }
                }
            }
            Step::DeclareAttackers => self.attack_step(choices)?,
            Step::DeclareBlockers => {
                self.play.combat.rules = self.live_rules()?;
                // CR 805.10d. Each defending team declares once, including
                // when only a non-primary player was selected for attack.
                let mut declared = BTreeSet::new();
                for opponent in self.defending_seats() {
                    let seat = crate::format::paired::primary(&self.game, opponent);
                    if !declared.insert(seat) {
                        continue;
                    }
                    self.play.combat.defender = Some(seat);
                    if !BlockHost::attackers(self).is_empty() {
                        self.block_step(choices)?;
                    }
                }
                self.play.combat.defender = None;
            }
            Step::FirstStrikeDamage | Step::CombatDamage => {
                let (start, phase) = if step == Step::FirstStrikeDamage {
                    let start = combat::begin_damage(self);
                    self.play.combat.first = Some(start.clone());
                    (start, DamageStep::First)
                } else if let Some(start) = self.play.combat.first.take() {
                    (start, DamageStep::Second)
                } else {
                    (combat::begin_damage(self), DamageStep::Only)
                };
                let mut txn = Transactions::new(self.clone());
                combat::combat_damage_step(&mut txn, choices, &start, phase)?;
                let damage = std::mem::take(&mut txn.state_mut().play.combat.damage);
                self.apply_combat_damage(&damage, choices)?;
            }
            _ => {}
        }
        self.play.combat.rules = RuleSet::default();
        let events = std::mem::take(&mut self.play.combat.triggers);
        if !events.is_empty() {
            self.detect_events(&events)?;
        }
        Ok(())
    }

    fn attack_step(&mut self, choices: &mut ChoiceContext<'_>) -> Result<(), Interrupt> {
        self.play.combat.rules = self.live_rules()?;
        let options = combat::attack_options(self);
        if options.attackers.is_empty() {
            return Ok(());
        }
        let id = choices.next_request_id();
        self.restore_edit(id.get());
        if self.has_lost(self.attacking_player()) {
            return Ok(());
        }
        let options = combat::attack_options(self);
        let answer = ask_declaration(
            choices,
            self.attacking_player(),
            combat::declare_attackers_payload(&options),
        )?;
        let ChoiceResponse::SubmitAttackers { attacks } = answer else {
            return Err(failure("expected attacks".into()));
        };
        let declaration = attacks
            .into_iter()
            .map(|(a, t)| {
                (
                    a,
                    match t {
                        ChoiceTarget::Object(o) => AttackTarget::Permanent(o),
                        ChoiceTarget::Player(p) => AttackTarget::Player(p),
                    },
                )
            })
            .collect();
        let mut txn = Transactions::new(self.clone());
        if combat::check_declaration(self, &declaration).is_ok() {
            txn.state_mut().announce_bands(choices, &declaration)?;
        }
        match combat::declare_attackers(&mut txn, choices, &declaration)? {
            AttackOutcome::Declared { .. } => {
                *self = txn
                    .into_state()
                    .map_err(|e| failure(format!("attack: {e:?}")))?;
                Ok(())
            }
            other => Err(ChoiceError::Invalid {
                request_id: id,
                explanation: format!("attack: {other:?}"),
            }
            .into()),
        }
    }

    /// CR 508.4: `entrants` enter attacking, each attacking what its controller chooses: with
    /// `player`, that player or a planeswalker they control. They aren't declared, so attack
    /// restrictions, requirements, costs and triggers don't apply (CR 508.4c). Without a legal
    /// choice an entrant isn't attacking (CR 506.3a-c, 506.3f, 508.4a). It enters unblocked
    /// (CR 508.4d).
    pub(super) fn put_attacking(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        entrants: &[ObjectId],
        player: Option<PlayerId>,
    ) -> Result<(), Interrupt> {
        if self.events.phase() != Some(crate::events::Phase::Combat) {
            return Ok(());
        }
        for &id in entrants {
            let Some(card) = self.combat_object(id) else {
                continue;
            };
            let types = &card.characteristics.card_types;
            let Some(chooser) = card.controller.filter(|&p| {
                types.contains("Creature")
                    && !types.contains("Battle")
                    && crate::format::paired::members(&self.game, self.attacking_player())
                        .any(|q| p == q)
            }) else {
                continue;
            };
            let defenders = AttackHost::defending_players(self);
            let mut legal: Vec<ChoiceTarget> = match player {
                Some(p) => vec![p],
                None => defenders.iter().copied().collect(),
            }
            .into_iter()
            .filter(|&p| !self.has_lost(p))
            .map(ChoiceTarget::Player)
            .collect();
            let mut permanents = AttackHost::luminaries(self);
            if player.is_none() {
                permanents.extend(self.battles());
            }
            permanents.sort_unstable();
            legal.extend(
                permanents
                    .into_iter()
                    .filter(|(_, p)| defenders.contains(p) && player.is_none_or(|q| q == *p))
                    .map(|(o, _)| ChoiceTarget::Object(o)),
            );
            let Some(&first) = legal.first() else {
                continue;
            };
            let target = if legal.len() == 1 {
                first
            } else {
                let request = PendingChoiceRequest {
                    request_id: choices.next_request_id(),
                    chooser,
                    choice_type: ChoiceType::ChooseTargets,
                    reason: ChoiceReason {
                        cr: "CR 508.4".into(),
                        source: Some(id),
                    },
                    min: 1,
                    max: 1,
                    hidden: false,
                    reveal_to: vec![],
                    default_on_timeout: ChoiceResponse::SelectTargets {
                        targets: vec![vec![first]],
                    },
                    options: ChoiceOptions::Validator(ValidatorContract {
                        min: 1,
                        max: 1,
                        rule: ValidatorRule::Payload,
                    }),
                    payload: ChoicePayload::ChooseTargets {
                        slots: vec![TargetSlot {
                            min: 1,
                            max: 1,
                            legal,
                            current: vec![],
                        }],
                        may_keep_illegal: false,
                    },
                };
                let answer = choices.ask(request.clone())?;
                request.validate(&answer).map_err(failure)?;
                let ChoiceResponse::SelectTargets { targets } = answer else {
                    return Err(failure("expected what the creature attacks".into()));
                };
                targets[0][0]
            };
            self.set_attacking(
                id,
                match target {
                    ChoiceTarget::Player(p) => AttackTarget::Player(p),
                    ChoiceTarget::Object(o) => AttackTarget::Permanent(o),
                },
            );
        }
        Ok(())
    }

    // CR 702.22c-k. The same "bands with other" quality selector is
    // applied to the holder and to each other creature in the group.
    fn banding_right(&self, group: &BTreeSet<ObjectId>, declaration: bool) -> bool {
        let Ok(rules) = self.live_rules() else {
            return false;
        };
        let mut ordinary = BTreeSet::new();
        for entry in rules.entries(RuleKind::DamageAssignment) {
            let params = &entry.modification.params;
            for &id in group {
                if !self.combat_selects(entry, "objects", id) {
                    continue;
                }
                match params.get("assignment").and_then(serde_json::Value::as_str) {
                    Some("BANDING") => {
                        ordinary.insert(id);
                    }
                    Some("BANDS_WITH_OTHER") => {
                        let Some(q) = params
                            .get("quality")
                            .and_then(serde_json::Value::as_str)
                            .and_then(|v| serde_json::from_str::<ObjectSelectorAST>(v).ok())
                        else {
                            continue;
                        };
                        let mut ctx = EvalContext::new(entry.controller);
                        ctx.source = entry.source;
                        if let Ok(selection) = select_objects(self, &ctx, &q) {
                            let matches =
                                group.iter().filter(|o| selection.items.contains(o)).count();
                            if selection.items.contains(&id)
                                && if declaration {
                                    matches == group.len()
                                } else {
                                    matches >= 2
                                }
                            {
                                return true;
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        !ordinary.is_empty() && (!declaration || ordinary.len() + 1 >= group.len())
    }

    // CR 508.1e and 702.22c-f. No card can be selected twice, bounding
    // the number of optional prompts by the original attack count.
    fn announce_bands(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        declaration: &Declaration,
    ) -> Result<(), Interrupt> {
        let mut remaining: BTreeSet<_> = declaration.keys().copied().collect();
        while !remaining.is_empty()
            && self
                .play
                .combat
                .rules
                .entries(RuleKind::DamageAssignment)
                .iter()
                .any(|e| {
                    matches!(
                        e.modification
                            .params
                            .get("assignment")
                            .and_then(serde_json::Value::as_str),
                        Some("BANDING" | "BANDS_WITH_OTHER")
                    ) && remaining
                        .iter()
                        .any(|&id| self.combat_selects(e, "objects", id))
                })
        {
            let candidates: Vec<_> = remaining.iter().copied().collect();
            let max = candidates.len() as u64;
            let request_id = choices.next_request_id();
            let answer = choices.ask(PendingChoiceRequest {
                request_id,
                chooser: self.attacking_player(),
                choice_type: ChoiceType::SelectObjectsFromZone,
                reason: ChoiceReason {
                    cr: "CR 508.1e".into(),
                    source: None,
                },
                min: 0,
                max,
                hidden: false,
                reveal_to: vec![],
                default_on_timeout: ChoiceResponse::SubmitObjectSelection { objects: vec![] },
                options: ChoiceOptions::Validator(ValidatorContract {
                    min: 0,
                    max,
                    rule: ValidatorRule::Subset {
                        candidates: candidates.clone(),
                    },
                }),
                payload: ChoicePayload::SelectObjectsFromZone { candidates },
            })?;
            let ChoiceResponse::SubmitObjectSelection { objects } = answer else {
                return Err(failure("expected a band".into()));
            };
            let Some(first) = objects.first() else { break };
            let target = declaration.get(first);
            let band: BTreeSet<_> = objects.iter().copied().collect();
            if !band.is_subset(&remaining)
                || band.len() != objects.len()
                || band.iter().any(|id| declaration.get(id) != target)
                || !self.banding_right(&band, true)
            {
                return Err(ChoiceError::Invalid {
                    request_id,
                    explanation: "illegal attacking band".into(),
                }
                .into());
            }
            remaining.retain(|id| !band.contains(id));
            self.play.combat.bands.push(band);
        }
        Ok(())
    }

    fn block_step(&mut self, choices: &mut ChoiceContext<'_>) -> Result<(), Interrupt> {
        let options = combat::block_options(self);
        let id = choices.next_request_id();
        let blocks = if options.blockers.is_empty() {
            Vec::new()
        } else {
            self.restore_edit(id.get());
            if self.has_lost(self.defending_player()) {
                return Ok(());
            }
            let options = combat::block_options(self);
            let answer = ask_declaration(
                choices,
                self.defending_player(),
                combat::declare_blockers_payload(&options),
            )?;
            let ChoiceResponse::SubmitBlockers { blocks } = answer else {
                return Err(failure("expected blocks".into()));
            };
            blocks
        };
        let declaration = blocks
            .into_iter()
            .map(|(b, attackers)| (b, attackers.into_iter().collect()))
            .collect();
        let mut txn = Transactions::new(self.clone());
        match combat::declare_blockers(&mut txn, choices, &declaration)? {
            BlockOutcome::Declared { unblocked, .. } => {
                *self = txn
                    .into_state()
                    .map_err(|e| failure(format!("block: {e:?}")))?;
                self.play.combat.triggers.extend(
                    unblocked
                        .into_iter()
                        .map(|id| combat_event(EventKind::AttackerUnblocked, id)),
                );
                Ok(())
            }
            other => Err(ChoiceError::Invalid {
                request_id: id,
                explanation: format!("block: {other:?}"),
            }
            .into()),
        }
    }
}

fn ask_declaration(
    choices: &mut ChoiceContext<'_>,
    chooser: PlayerId,
    payload: ChoicePayload,
) -> Result<ChoiceResponse, Interrupt> {
    let (choice_type, cr, max, default_on_timeout) = match &payload {
        ChoicePayload::DeclareAttackers { attackers, .. } => (
            ChoiceType::DeclareAttackers,
            "CR 508.1",
            attackers.len(),
            ChoiceResponse::SubmitAttackers {
                attacks: Vec::new(),
            },
        ),
        ChoicePayload::DeclareBlockers { blockers } => (
            ChoiceType::DeclareBlockers,
            "CR 509.1",
            blockers.len(),
            ChoiceResponse::SubmitBlockers { blocks: Vec::new() },
        ),
        _ => return Err(failure("unexpected combat payload".into())),
    };
    let max = max as u64;
    choices.ask(PendingChoiceRequest {
        request_id: choices.next_request_id(),
        chooser,
        choice_type,
        reason: ChoiceReason {
            cr: cr.to_owned(),
            source: None,
        },
        min: 0,
        max,
        hidden: false,
        reveal_to: Vec::new(),
        default_on_timeout,
        options: ChoiceOptions::Validator(ValidatorContract {
            min: 0,
            max,
            rule: ValidatorRule::Payload,
        }),
        payload,
    })
}

fn combat_event(kind: EventKind, id: ObjectId) -> TriggerEvent {
    TriggerEvent::new(vec![kind]).with_object(Some(id), Some(id))
}

impl Combat {
    /// Whether the first of two combat damage steps has begun and the second has not (CR 510.4).
    /// In every other case the current step tells whether damage was dealt.
    pub(super) fn damage_begun(&self) -> bool {
        self.first.is_some()
    }

    /// Sets or clears the damage steps marker for a test (CR 510.4).
    #[cfg(test)]
    pub(super) fn set_damage_begun(&mut self, begun: bool) {
        self.first = begun.then(|| DamageStart {
            two_steps: true,
            first_or_double_at_start: BTreeSet::new(),
        });
    }

    pub(super) fn encode(&self, permanents: &crate::permanent::Permanents, out: &mut Vec<u8>) {
        use fineprint_base::encode::CanonicalEncode;
        self.active.encode_canonical(out);
        self.defender.encode_canonical(out);
        if let Some(player) = self.single_defender {
            out.extend_from_slice(b"SINGLE-DEFENDER");
            player.encode_canonical(out);
        }
        self.declared.encode_canonical(out);
        permanents.encode_defenders(out);
        self.luminaries.encode_canonical(out);
        if !self.bands.is_empty() {
            out.extend_from_slice(b"BANDS");
            self.bands.encode_canonical(out);
        }
        self.first.is_some().encode_canonical(out);
        if let Some(start) = &self.first {
            start.two_steps.encode_canonical(out);
            start.first_or_double_at_start.encode_canonical(out);
        }
    }
}

impl AttackHost for World {
    fn rule_set(&self) -> &RuleSet {
        &self.play.combat.rules
    }

    fn attacking_player(&self) -> PlayerId {
        self.play
            .combat
            .active
            .or_else(|| self.game.turn().active_player())
            .unwrap_or_else(|| PlayerId::new(0))
    }

    fn candidates(&self) -> Vec<AttackCandidate> {
        let active = self.attacking_player();
        let turn = self.play.turns.get(&active).copied().unwrap_or_default();
        self.combat_creatures(active)
            .filter_map(|(id, card)| {
                let p = self.permanents.get(id)?;
                let key = facts(&card);
                Some(AttackCandidate {
                    id,
                    tapped: p.status().tapped,
                    is_battle: card.characteristics.card_types.contains("Battle"),
                    has_haste: has(&card, "HASTE")
                        || self
                            .play
                            .combat
                            .rules
                            .applying(RuleKind::HasteAsThough, card.controller.unwrap_or(active))
                            .any(|e| self.combat_selects(e, "objects", id)),
                    controlled_since_turn_began: p.controlled_continuously_since_start_of(turn),
                    has_defender: key.defender,
                    has_vigilance: key.vigilance,
                })
            })
            .collect()
    }

    fn defending_players(&self) -> BTreeSet<PlayerId> {
        self.defending_seats().into_iter().collect()
    }

    fn luminaries(&self) -> Vec<(ObjectId, PlayerId)> {
        self.permanents
            .ids()
            .into_iter()
            .filter_map(|id| {
                let card = self.combat_object(id)?;
                card.characteristics
                    .card_types
                    .contains("Luminary")
                    .then_some((id, card.controller?))
            })
            .collect()
    }

    fn battles(&self) -> Vec<(ObjectId, PlayerId)> {
        self.permanents
            .ids()
            .into_iter()
            .filter_map(|id| {
                let protector = self.sba_env.battle_protector(id)?;
                self.combat_object(id)?
                    .characteristics
                    .card_types
                    .contains("Battle")
                    .then_some((id, protector))
            })
            .collect()
    }

    fn goaded_by(&self, creature: ObjectId) -> BTreeSet<PlayerId> {
        use crate::state::DesignationValue;
        let Some(p) = self.permanents.get(creature) else {
            return BTreeSet::new();
        };
        self.game
            .turn_order()
            .iter()
            .copied()
            .filter(|player| {
                p.designation(&format!("goadedBy:{}", player.get()))
                    .is_some()
                    || match p.designation("goadedBy") {
                        Some(DesignationValue::Text(name)) => {
                            name == &format!("p{}", player.get())
                                || name == &format!("PLAYER_{}", player.get())
                        }
                        Some(DesignationValue::Int(i)) => {
                            u64::try_from(*i).ok() == Some(player.get())
                        }
                        _ => false,
                    }
            })
            .collect()
    }

    fn attacker_matches(&self, entry: &RuleEntry, creature: ObjectId) -> bool {
        self.combat_selects(entry, "attackers", creature)
    }

    fn target_matches(&self, entry: &RuleEntry, _creature: ObjectId, target: AttackTarget) -> bool {
        match target {
            AttackTarget::Permanent(id) => self.combat_selects(entry, "attackTarget", id),
            // CR 608.2h. A player named by a resolved effect was fixed then.
            AttackTarget::Player(p)
                if let Some(bound) = entry.modification.params.get("boundPlayers:attackTarget") =>
            {
                bound
                    .as_array()
                    .is_some_and(|ids| ids.iter().any(|v| v.as_u64() == Some(p.get())))
            }
            AttackTarget::Player(p) => entry
                .modification
                .params
                .get("attackTarget")
                .and_then(|v| serde_json::from_value::<PlayerSelectorAST>(v.clone()).ok())
                .is_some_and(|s| self.matches_player(&s, entry.controller, entry.source, p)),
        }
    }
}

impl AttackState for World {
    fn tap_creature(&mut self, id: ObjectId) -> Result<(), PayError> {
        self.execute_one(GameEvent::Tap { object: id })
            .map_err(|e| PayError::Illegal(format!("tap: {e:?}")))
    }

    fn offer_optional_cost(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        entry: &RuleEntry,
        attacker: ObjectId,
        declaration: &Declaration,
    ) -> Result<Vec<CostAST>, Interrupt> {
        let items = entry.modification.cost.clone().unwrap_or_default();
        let player = entry.controller;
        let param = |key| {
            let value = entry.modification.params.get(key);
            value.and_then(serde_json::Value::as_str)
        };
        let reason = |cr: &str| ChoiceReason {
            cr: cr.into(),
            source: Some(attacker),
        };
        let [
            CostAST::TapObjects {
                selector,
                count: ValueExpressionAST::Literal(1),
            },
        ] = items.as_slice()
        else {
            let request = PendingChoiceRequest {
                request_id: choices.next_request_id(),
                chooser: player,
                choice_type: ChoiceType::ChooseOptionalTrigger,
                reason: reason("CR 508.1g"),
                min: 1,
                max: 1,
                hidden: false,
                reveal_to: vec![],
                default_on_timeout: ChoiceResponse::No,
                options: ChoiceOptions::Validator(ValidatorContract {
                    min: 1,
                    max: 1,
                    rule: ValidatorRule::Payload,
                }),
                payload: ChoicePayload::ChooseOptionalTrigger {
                    description: "pay the optional cost to attack".into(),
                },
            };
            let paid = choices.ask(request)? == ChoiceResponse::Yes;
            return Ok(if paid { items } else { Vec::new() });
        };
        // Choosing the permanent to tap is choosing to pay, so it is tapped at once.
        let mut candidates = self.eligible(player, attacker, &CostAction::Tap, Some(selector));
        if param("keyword") == Some("ENLIST") {
            // CR 702.154a: a creature not chosen to attack that has haste or has been under
            // the player's control continuously since the turn began.
            let ready: BTreeSet<ObjectId> = AttackHost::candidates(self)
                .into_iter()
                .filter(|c| c.has_haste || c.controlled_since_turn_began)
                .map(|c| c.id)
                .collect();
            candidates.retain(|id| ready.contains(id) && !declaration.contains_key(id));
        }
        candidates.sort_unstable();
        candidates.dedup();
        if candidates.is_empty() {
            return Ok(Vec::new());
        }
        let request = PendingChoiceRequest {
            request_id: choices.next_request_id(),
            chooser: player,
            choice_type: ChoiceType::SelectObjectsFromZone,
            reason: reason("CR 508.1g"),
            min: 0,
            max: 1,
            hidden: false,
            reveal_to: vec![],
            default_on_timeout: ChoiceResponse::SubmitObjectSelection { objects: vec![] },
            options: ChoiceOptions::Validator(ValidatorContract {
                min: 0,
                max: 1,
                rule: ValidatorRule::Subset {
                    candidates: candidates.clone(),
                },
            }),
            payload: ChoicePayload::SelectObjectsFromZone { candidates },
        };
        let ChoiceResponse::SubmitObjectSelection { objects } = choices.ask(request)? else {
            return Err(failure("expected a creature to tap".into()));
        };
        if objects.is_empty() {
            return Ok(Vec::new());
        }
        self.play.combat.paying = param("linkId").map(|link| (link.to_owned(), attacker));
        let paid = self.apply_with_replacements(
            player,
            attacker,
            &CostAction::Tap,
            &objects,
            Some(choices),
        );
        self.play.combat.paying = None;
        paid?.map_err(|e| failure(format!("optional attack cost: {e:?}")))?;
        Ok(Vec::new())
    }

    fn set_attacking(&mut self, id: ObjectId, target: AttackTarget) {
        if let AttackTarget::Permanent(o) = target
            && let Some(player) = self.defense(target)
        {
            // CR 506.4. The types it is attacked as, before any later change. One that is already
            // attacked keeps those of the last check.
            if let Some(card) = self.combat_object(o) {
                let types = &card.characteristics.card_types;
                let now = (types.contains("Luminary"), types.contains("Battle"));
                self.play.combat.attacked_types.entry(o).or_insert(now);
            }
            if self.permanents.attack_permanent(id, o, player).is_ok()
                && self.sba_env.battle_protector(o).is_none()
            {
                self.play.combat.luminaries.insert(id);
            }
        } else {
            let _ = self
                .permanents
                .set_attack(id, Attacking::Attacking(Some(target)));
        }
    }

    fn queue_attack_triggers(&mut self, declaration: &Declaration) {
        self.play.combat.declared |= !declaration.is_empty();
        self.record_attacked(declaration);
        // CR 702.105a: the most life, or tied for it, among the players still in the game.
        let life = |p| crate::interp::InterpEnv::player_stat(self, p, &PlayerStat::Life);
        let players = crate::interp::InterpEnv::players(self);
        let most = players.iter().copied().filter_map(life).max();
        let leading: BTreeSet<PlayerId> =
            players.into_iter().filter(|&p| life(p) == most).collect();
        // CR 702.121a, 508.6: the opponents each player attacked with a creature.
        let mut attacked: BTreeMap<PlayerId, BTreeSet<PlayerId>> = BTreeMap::new();
        for (&id, &target) in declaration {
            if let (Some(p), AttackTarget::Player(opponent)) = (self.live_controller(id), target) {
                attacked.entry(p).or_default().insert(opponent);
            }
        }
        for (&id, &target) in declaration {
            self.publish(Domain::AttackDeclared {
                attacker: id,
                target: match target {
                    AttackTarget::Permanent(o) => crate::view::Holder::Object(o),
                    AttackTarget::Player(p) => crate::view::Holder::Player(p),
                },
            });
            let opponents = self
                .live_controller(id)
                .and_then(|p| attacked.get(&p))
                .map_or(0, BTreeSet::len);
            let mut event = combat_event(EventKind::Attacks, id).with_field(
                "opponentsAttacked",
                EventField::Value(fineprint_dsl::ability::FilterValue::Int(
                    i64::try_from(opponents).unwrap_or(i64::MAX),
                )),
            );
            if declaration.len() == 1 {
                event.kinds.push(EventKind::AttacksAlone);
            }
            if let Some(player) = self.defense(target) {
                event = event.with_field("defendingPlayer", EventField::Player(player));
            }
            let field = match target {
                AttackTarget::Permanent(o) => EventField::Object(o),
                AttackTarget::Player(p) => {
                    // Only an attacked player is a `defender`, not one whose permanent is.
                    event = event
                        .with_field("defender", EventField::Player(p))
                        .with_field(
                            "defenderHasMostLife",
                            EventField::Value(fineprint_dsl::ability::FilterValue::Bool(
                                leading.contains(&p),
                            )),
                        );
                    EventField::Player(p)
                }
            };
            self.play
                .combat
                .triggers
                .push(event.with_field("attackTarget", field));
        }
    }
}

impl BlockHost for World {
    fn rule_set(&self) -> &RuleSet {
        &self.play.combat.rules
    }
    fn defending_player(&self) -> PlayerId {
        self.play
            .combat
            .defender
            .unwrap_or_else(|| PlayerId::new(0))
    }
    fn candidates(&self) -> Vec<BlockCandidate> {
        self.combat_creatures(self.defending_player())
            .filter_map(|(id, card)| {
                Some(BlockCandidate {
                    id,
                    tapped: self.permanents.get(id)?.status().tapped,
                    is_battle: card.characteristics.card_types.contains("Battle"),
                })
            })
            .collect()
    }
    fn attackers(&self) -> Vec<ObjectId> {
        DamageHost::attackers(self)
            .into_iter()
            .filter(|id| {
                self.combat_defender(*id).is_some_and(|p| {
                    crate::format::paired::primary(&self.game, p) == self.defending_player()
                })
            })
            .collect()
    }
    fn blocker_matches(&self, entry: &RuleEntry, blocker: ObjectId) -> bool {
        self.combat_selects(entry, "blockers", blocker)
    }
    fn attacker_matches(&self, entry: &RuleEntry, attacker: ObjectId) -> bool {
        self.combat_selects(entry, "attackers", attacker)
    }
    fn pair_matches(&self, entry: &RuleEntry, blocker: ObjectId, _attacker: ObjectId) -> bool {
        self.combat_selects(entry, "blockedOnlyBy", blocker)
    }
}

impl BlockState for World {
    fn attacking_band(&self, attacker: ObjectId) -> BTreeSet<ObjectId> {
        self.play
            .combat
            .bands
            .iter()
            .find(|band| band.contains(&attacker))
            .map_or_else(
                || BTreeSet::from([attacker]),
                |band| {
                    let live = DamageHost::attackers(self);
                    band.iter()
                        .copied()
                        .filter(|id| live.contains(id))
                        .collect()
                },
            )
    }
    fn set_blocking(&mut self, blocker: ObjectId, attackers: &BTreeSet<ObjectId>) {
        let ids: Vec<_> = attackers
            .iter()
            .copied()
            .filter(|&id| self.permanents.get(id).is_some())
            .collect();
        let _ = self.permanents.set_blocking(blocker, &ids);
    }
    fn set_blocked(&mut self, attacker: ObjectId, blocked: bool) {
        // CR 702.22i applies even when an effect marks a creature blocked
        // without declaring any blocking creature (outside the declaration).
        if blocked {
            for member in self.attacking_band(attacker) {
                let _ = self.permanents.set_blocked(member, true);
            }
        } else {
            let _ = self.permanents.set_blocked(attacker, false);
        }
    }
    fn queue_block_triggers(&mut self, events: &BlockEvents) {
        for &id in &events.blocks {
            let mut event = combat_event(EventKind::Blocks, id);
            if let Some((_, attacker)) = events.blocks_creature.iter().find(|(b, _)| *b == id) {
                event = event.with_field("attacker", EventField::Object(*attacker));
            }
            self.play.combat.triggers.push(event);
        }
        // Each pair has its own "by" binding. The detector groups ONE_OR_MORE
        // registrations across the simultaneous declaration, including multiple blockers.
        let previous = self.play.combat.seen_blocked.clone();
        for &(attacker, blocker) in &events.blocked_by {
            self.play.combat.seen_blocked.insert(attacker);
            self.publish(Domain::BlockDeclared { attacker, blocker });
            self.play.combat.triggers.push(
                combat_event(EventKind::BecomesBlocked, attacker)
                    .with_field(
                        "alreadyBlocked",
                        EventField::Value(fineprint_dsl::ability::FilterValue::Bool(
                            previous.contains(&attacker),
                        )),
                    )
                    .with_field("by", EventField::Object(blocker)),
            );
        }
    }
}

impl DamageHost for World {
    fn active_player(&self) -> PlayerId {
        self.attacking_player()
    }
    fn defending_players(&self) -> Vec<PlayerId> {
        self.defending_seats()
    }
    fn attackers(&self) -> Vec<ObjectId> {
        self.permanents
            .ids()
            .into_iter()
            .filter(|&id| {
                self.permanents
                    .get(id)
                    .is_some_and(|p| matches!(p.combat().attack, Attacking::Attacking(_)))
            })
            .collect()
    }
    fn blockers(&self) -> Vec<ObjectId> {
        self.permanents
            .ids()
            .into_iter()
            .filter(|&id| {
                self.permanents
                    .get(id)
                    .is_some_and(|p| !p.combat().blocking.is_empty())
            })
            .collect()
    }
    fn facts(&self, creature: ObjectId) -> Option<CombatantFacts> {
        let card = self.combat_object(creature)?;
        if !card.characteristics.card_types.contains("Creature") {
            return None;
        }
        let key = facts(&card);
        Some(CombatantFacts {
            controller: card.controller?,
            power: card
                .characteristics
                .power
                .as_ref()
                .and_then(literal_of)
                .unwrap_or(0),
            toughness: card
                .characteristics
                .toughness
                .as_ref()
                .and_then(literal_of)
                .unwrap_or(0),
            marked_damage: u64::try_from(self.events.markers().damage(creature)).unwrap_or(0),
            first_strike: key.first_strike,
            double_strike: key.double_strike,
            deathtouch: key.deathtouch,
            trample: key.trample,
        })
    }
    fn attacked(&self, attacker: ObjectId) -> Attacked {
        match self.permanents.get(attacker).map(|p| p.combat().attack) {
            Some(Attacking::Attacking(Some(AttackTarget::Player(player)))) => {
                // CR 800.4e. The attacker remains attacking but assigns no player damage.
                if self.has_lost(player) {
                    Attacked::Nothing
                } else {
                    Attacked::Player(player)
                }
            }
            Some(Attacking::Attacking(Some(AttackTarget::Permanent(id)))) => {
                if self.play.combat.luminaries.contains(&attacker) {
                    let Some(controller) = self.combat_object(id).and_then(|e| e.controller) else {
                        return Attacked::Nothing;
                    };
                    Attacked::Luminary {
                        id,
                        loyalty: u64::try_from(self.events.markers().counter(id, "loyalty"))
                            .unwrap_or(0),
                        controller,
                    }
                } else {
                    Attacked::Battle { id }
                }
            }
            Some(Attacking::Attacking(None)) if self.play.combat.luminaries.contains(&attacker) => {
                self.combat_defender(attacker)
                    .filter(|&p| !self.has_lost(p))
                    .map_or(Attacked::Nothing, |defending_player| {
                        Attacked::RemovedLuminary { defending_player }
                    })
            }
            _ => Attacked::Nothing,
        }
    }
    fn is_blocked(&self, attacker: ObjectId) -> bool {
        self.permanents
            .get(attacker)
            .is_some_and(|p| p.combat().blocked)
    }
    fn blockers_of(&self, attacker: ObjectId) -> BTreeSet<ObjectId> {
        self.blockers()
            .into_iter()
            .filter(|&b| self.blocking(b).contains(&attacker))
            .collect()
    }
    fn blocking(&self, blocker: ObjectId) -> BTreeSet<ObjectId> {
        self.permanents
            .get(blocker)
            .map(|p| p.combat().blocking.clone())
            .unwrap_or_default()
    }
    fn banding_chooser(&self, attacker: ObjectId) -> Option<PlayerId> {
        let blockers = self.blockers_of(attacker);
        if blockers.is_empty() || !self.banding_right(&blockers, false) {
            return None;
        }
        self.combat_defender(attacker)
    }
    fn blocks_banding(&self, blocker: ObjectId) -> bool {
        let attackers = self.blocking(blocker);
        !attackers.is_empty() && self.banding_right(&attackers, false)
    }
}

impl DamageState for World {
    fn deal_combat_damage(&mut self, damage: &[CombatDamage]) {
        // The callback has no choice context. Flush the simultaneous batch immediately after
        // the solver returns so replacement choices suspend the enclosing turn normally.
        self.play.combat.damage.extend_from_slice(damage);
    }
}

impl World {
    pub(super) fn apply_combat_damage(
        &mut self,
        damage: &[CombatDamage],
        choices: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt> {
        if damage.is_empty() {
            return Ok(());
        }
        let events = damage
            .iter()
            .filter(|d| !matches!(d.target,DamageTarget::Player(p) if self.has_lost(p)))
            .map(|d| GameEvent::Damage {
                source: Some(d.source),
                source_controller: self.combat_object(d.source).and_then(|c| c.controller),
                target: d.target,
                // An amount comes from a signed number, so it always fits.
                amount: i64::try_from(d.amount).unwrap_or(i64::MAX),
                combat: true,
            })
            .collect();
        self.emit(choices, EventBatch::from_events(events))?;
        Ok(())
    }

    /// CR 120.3b-d and 120.3f-h. Resolve the results of the damage actually dealt
    /// (after prevention and redirection), once for the whole newly executed batch.
    /// The shared event executor clamps counter removal to the number held (CR 609.3).
    pub(super) fn apply_damage_results(
        &mut self,
        before: &World,
        choices: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt> {
        use crate::memory::CharacteristicsProvider;
        let mut results = Vec::new();
        let mut counters = Vec::new();
        // The view the executor used to decide between marked damage, life loss and counters.
        let board = Board::of(before);
        let env = crate::state::GameEnvironment::new(&before.game, &board);
        let provider = crate::layers::CachedProvider::new(before.game.effects(), &env);
        // CR 702.15b, 702.15e. The life gain of each source in each batch, by index in `results`.
        let mut gains = BTreeMap::new();
        let mut saturated = false;
        for (batch, event) in self
            .events
            .log()
            .batches()
            .iter()
            .enumerate()
            .skip(before.events.log().len())
            .flat_map(|(i, b)| b.events.iter().map(move |e| (i, e)))
        {
            let GameEvent::Damage {
                source,
                source_controller,
                target,
                amount,
                combat,
            } = *event.instance.event()
            else {
                continue;
            };
            if combat
                && amount > 0
                && let (Some(id), DamageTarget::Player(p)) = (source, target)
                && before.is_leader(id)
            {
                for card in before.parts(id) {
                    if before.play.command.leaders.contains_key(&card) {
                        let dealt = self
                            .play
                            .command
                            .damage
                            .entry(p)
                            .or_default()
                            .entry(card)
                            .or_default();
                        *dealt = dealt.saturating_add(amount);
                    }
                }
            }
            // CR 120.3b, 120.3d, 120.3g, 608.2h, 702.80b, 702.90d. Wither and infect on one
            // source are a single result.
            if amount > 0 {
                let dealt = source
                    .and_then(|id| {
                        provider
                            .characteristics(id)
                            .or_else(|| self.lki.get(id).map(|r| r.characteristics().clone()))
                    })
                    .map_or_else(KeywordFacts::default, |c| {
                        crate::events::damage_keywords(&c)
                    });
                let (target, kind, count) = match target {
                    DamageTarget::Player(p) => {
                        let toxic = if combat {
                            i64::try_from(dealt.toxic).unwrap_or(i64::MAX)
                        } else {
                            0
                        };
                        let poison = if dealt.infect {
                            let sum = amount.checked_add(toxic);
                            saturated |= sum.is_none();
                            sum.unwrap_or(i64::MAX)
                        } else {
                            toxic
                        };
                        (CounterTarget::Player(p), "poison", poison)
                    }
                    DamageTarget::Object(o) => {
                        let withered = (dealt.infect || dealt.wither)
                            && self.permanents.get(o).is_some()
                            && provider
                                .characteristics(o)
                                .is_none_or(|c| c.card_types.contains("Creature"));
                        let count = if withered { amount } else { 0 };
                        (CounterTarget::Object(o), "-1/-1", count)
                    }
                };
                if count > 0 {
                    counters.push(GameEvent::AddCounters {
                        target,
                        kind: kind.to_owned(),
                        amount: count,
                    });
                }
            }
            let key = source
                .and_then(|id| {
                    before
                        .combat_object(id)
                        .map(|c| facts(&c))
                        .or_else(|| {
                            before
                                .lki
                                .get(id)
                                .map(|r| crate::events::damage_keywords(r.characteristics()))
                        })
                        .or_else(|| {
                            before.face(id).map(|f| {
                                let mut key = KeywordFacts::default();
                                for a in &f.abilities {
                                    if let AbilityAST::Keyword(k) = a
                                        && let Ok(e) = ALL_KEYWORDS.expand(k)
                                    {
                                        key.merge(&e.facts);
                                    }
                                }
                                key
                            })
                        })
                })
                .unwrap_or_default();
            if let DamageTarget::Object(target) = target
                && let Some(card) = before.combat_object(target)
                && self.permanents.get(target).is_some()
            {
                let types = &card.characteristics.card_types;
                if key.deathtouch && types.contains("Creature") {
                    self.sba_env.deathtouch.insert(target);
                }
                for (ty, kind) in [("Luminary", "loyalty"), ("Battle", "defense")] {
                    if types.contains(ty) {
                        results.push(GameEvent::RemoveCounters {
                            target: CounterTarget::Object(target),
                            kind: kind.to_owned(),
                            amount,
                        });
                    }
                }
            }
            // CR 101.2, 120.3f. A prohibited gain never enters the bus.
            if key.lifelink
                && let Some(player) = source_controller
                && !before.life_prohibited(player, amount)
            {
                let gain = *gains
                    .entry((batch, source, player))
                    .or_insert(results.len());
                if let Some(GameEvent::LifeChange { delta, .. }) = results.get_mut(gain) {
                    let sum = delta.checked_add(amount);
                    saturated |= sum.is_none();
                    *delta = sum.unwrap_or(i64::MAX);
                } else {
                    results.push(GameEvent::LifeChange {
                        player,
                        delta: amount,
                    });
                }
            }
        }
        if saturated {
            self.report_number();
        }
        if !counters.is_empty() {
            // CR 120.4c. No counter event enters a zone or returns a leader.
            let batch = self.apply_live_replacements(
                choices,
                EventBatch::from_events(counters),
                &mut Vec::new(),
                &mut std::collections::BTreeMap::new(),
            )?;
            results.splice(0..0, batch.events().iter().map(|e| e.event().clone()));
        }
        if !results.is_empty() {
            // Leave the event cursor untouched. The caller observes both the original
            // damage and these results using its pre-damage snapshot.
            let batch = EventBatch::from_events(results);
            // CR 120.4c. Resolve replacements on results in this same damage
            // resolution without recursively observing damage triggers.
            use crate::replacement::{BusError, BusInterrupt, process_batch_leaving_out};
            let mut registry = self.replacements.clone();
            let report = self
                .with_context(|ctx| {
                    process_batch_leaving_out(ctx, &mut registry, &batch, false, choices, None)
                })
                .map_err(|e| match e {
                    BusInterrupt::Error(e)
                        if e.work_limit().is_none() && !matches!(e, BusError::Choice(_)) =>
                    {
                        failure(format!("damage result: {e}"))
                    }
                    e => e.into(),
                })?;
            self.replacements = registry;
            for limit in &report.left_out {
                self.report_limit(limit);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::host::host_tests::{with_choices, world};
    use crate::api::test_support::{P1, P2, defs};
    use crate::choice::{ChoiceSession, Status};
    use crate::layers::keyword_counter_ability;
    use crate::zones::{MoveRequest, ZoneKind};
    use std::sync::Arc;

    fn board(attacker_keywords: &[&str], blocker_keywords: &[&str]) -> (World, ObjectId, ObjectId) {
        let (mut w, a) = world(0, 0);
        w.game.set_active_player(Some(P1)).expect("active");
        w.game.set_turn_number(2);
        w.play.turns.insert(P1, 2);
        w.permanents.set_tapped(a, false).expect("untap");
        let card = w.game.issue_card_id().expect("card");
        let b = w
            .zones
            .create_object(
                &mut w.ids,
                card,
                P2,
                MoveRequest::new(ZoneKind::Battlefield),
            )
            .expect("blocker");
        w.permanents.enter(b, P2, 2).expect("enters");
        let original = w.zones.object(a).expect("attacker").card;
        let map = Arc::make_mut(&mut w.defs);
        map.insert(card, defs().remove(0));
        for (id, ks) in [(original, attacker_keywords), (card, blocker_keywords)] {
            let def = map.get_mut(&id).expect("fixture");
            def.faces[0]
                .abilities
                .extend(ks.iter().map(|s| keyword_counter_ability(s)));
        }
        (w, a, b)
    }

    /// REQ-LAYER-001, REQ-LAYER-002, REQ-LAYER-005: compare competing
    /// live applications with the opaque adapter's whole-universe order.
    #[test]
    fn req_layer_005_competing_live_selectors_match_full_order() {
        use crate::layers::{
            Affected, ContinuousEffect, LayerModification, evaluate_live, evaluate_with_order,
        };
        use crate::permanent::AttachTarget;
        use crate::state::{GameEnvironment, GeneratingAbility};
        use fineprint_dsl::ability::Layer;
        use fineprint_dsl::expr::{ReferenceAST, SelectorFilter};
        let (mut w, a, b) = board(&[], &[]);
        let add = |w: &mut World, kind| {
            let card = w.game.issue_card_id().unwrap();
            Arc::make_mut(&mut w.defs).insert(card, defs().remove(0));
            let id = w
                .zones
                .create_object(&mut w.ids, card, P1, MoveRequest::new(kind))
                .unwrap();
            if kind == ZoneKind::Battlefield {
                w.permanents.enter(id, P1, 1).unwrap();
            }
            id
        };
        let source = add(&mut w, ZoneKind::Battlefield);
        let other = add(&mut w, ZoneKind::Battlefield);
        let grave = add(&mut w, ZoneKind::Graveyard);
        let hidden = add(&mut w, ZoneKind::Hand);
        let grant = keyword_counter_ability("flying");
        for id in [source, other] {
            let card = w.zones.object(id).unwrap().card;
            Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0]
                .abilities
                .push(grant.clone());
            w.permanents.attach(id, AttachTarget::Permanent(a)).unwrap();
        }
        let register = |w: &mut World, id, affected| {
            let timestamp = w.game.stamp_resolved_effect().unwrap();
            w.game
                .register_effect(
                    ContinuousEffect {
                        source: Some(id),
                        controller: P1,
                        origin: EffectOrigin::Static { granted_at: None },
                        timestamp,
                        layer: Layer::L7c,
                        is_cda: false,
                        affected,
                        modification: LayerModification::ModifyPt {
                            power: 1,
                            toughness: 2,
                        },
                    },
                    Some(GeneratingAbility {
                        source: id,
                        ability: grant.clone(),
                    }),
                )
                .unwrap()
        };
        let check = |w: &World, ids: &[ObjectId]| {
            let adapter = Board::of(w);
            let full = GameEnvironment::new(&w.game, &adapter);
            let scoped = evaluate_live(&adapter.static_inputs(), ids, None);
            assert!(!scoped.contains_key(&hidden));
            for &id in ids {
                let (value, order) = evaluate_with_order(w.game.effects(), &full, id).unwrap();
                assert_eq!(scoped[&id].0, value);
                assert_eq!(scoped[&id].1, order.steps);
                assert_eq!(adapter.live_value(id).unwrap(), value);
            }
            scoped
        };
        for (id, r) in [
            (source, ReferenceAST::Enchanted),
            (other, ReferenceAST::Equipped),
        ] {
            register(&mut w, id, Affected::Selector(ObjectSelectorAST::Ref(r)));
        }
        assert_eq!(check(&w, &[a]).len(), 3);
        w.permanents
            .attach(other, AttachTarget::Permanent(b))
            .unwrap();
        assert!(check(&w, &[a]).contains_key(&b));
        register(&mut w, source, Affected::Objects(BTreeSet::from([b])));
        w.permanents.detach(other).unwrap();
        check(&w, &[a, b]);
        for zone in [Zone::Battlefield, Zone::Graveyard] {
            register(
                &mut w,
                source,
                Affected::Selector(ObjectSelectorAST::Filter(SelectorFilter {
                    zones: Some(vec![zone]),
                    count: None,
                    ordering: None,
                    predicate: None,
                })),
            );
        }
        assert!(check(&w, &[a]).contains_key(&grave));
        let timestamp = w.game.stamp_resolved_effect().unwrap();
        w.game
            .register_effect(
                ContinuousEffect {
                    source: None,
                    controller: P2,
                    origin: EffectOrigin::Resolved,
                    timestamp,
                    layer: Layer::L6,
                    is_cda: false,
                    affected: Affected::Objects(BTreeSet::from([source])),
                    modification: LayerModification::RemoveAllAbilities,
                },
                None,
            )
            .unwrap();
        check(&w, &[a, b, grave]);
    }

    fn run(w: &mut World, c: &mut ChoiceContext<'_>) -> Result<(), Interrupt> {
        w.combat_step(Step::DeclareAttackers, P1, c)?;
        if w.has_attackers() {
            w.combat_step(Step::DeclareBlockers, P1, c)?;
            if w.needs_first_strike() {
                w.combat_step(Step::FirstStrikeDamage, P1, c)?;
            }
            w.combat_step(Step::CombatDamage, P1, c)?;
        }
        Ok(())
    }

    fn attack(id: ObjectId) -> ChoiceResponse {
        ChoiceResponse::SubmitAttackers {
            attacks: vec![(id, ChoiceTarget::Player(P2))],
        }
    }

    #[test]
    fn req_turn_002_dsl_014_band_is_blocked_together() {
        let (mut w, a, b) = board(&["BANDING"], &[]);
        let card = w.game.issue_card_id().expect("card");
        Arc::make_mut(&mut w.defs).insert(card, defs().remove(0));
        let c = w
            .zones
            .create_object(
                &mut w.ids,
                card,
                P1,
                MoveRequest::new(ZoneKind::Battlefield),
            )
            .expect("create");
        w.permanents.enter(c, P1, 1).expect("enter");
        let mut s = ChoiceSession::start(w, run).expect("start");
        s.submit(
            s.pending().expect("attack").request_id,
            ChoiceResponse::SubmitAttackers {
                attacks: vec![(a, ChoiceTarget::Player(P2)), (c, ChoiceTarget::Player(P2))],
            },
        )
        .expect("attack");
        let id = s.pending().expect("band").request_id;
        assert!(
            s.submit(
                id,
                ChoiceResponse::SubmitObjectSelection { objects: vec![c] }
            )
            .is_err()
        );
        s.submit(
            id,
            ChoiceResponse::SubmitObjectSelection {
                objects: vec![a, c],
            },
        )
        .expect("band");
        s.submit(
            s.pending().expect("block").request_id,
            ChoiceResponse::SubmitBlockers {
                blocks: vec![(b, vec![c])],
            },
        )
        .expect("block");
        let req = s.pending().expect("assign");
        assert_eq!(req.chooser, P1);
        s.submit_default(req.request_id).expect("assign damage");
        let Status::Done { state, .. } = s.status() else {
            panic!("incomplete")
        };
        assert_eq!(state.blocking(b), BTreeSet::from([a, c]));
        assert!(state.is_blocked(a) && state.is_blocked(c));
        let mut later = state.clone();
        later.set_blocked(a, false);
        later.set_blocked(c, false);
        later.set_blocked(a, true);
        assert!(later.is_blocked(c));
        later
            .permanents
            .remove_from_combat(c)
            .expect("leave combat");
        later.set_blocked(a, true);
        assert!(!later.is_blocked(c));
        assert_eq!(later.attacking_band(a), BTreeSet::from([a]));
    }

    // CR 506.4d, 506.4e. REQ-TURN-002. A permanent with two places in combat, or attacked as
    // both a luminary and a battle, leaves only the place whose card type it lost.
    #[test]
    fn req_turn_002_losing_one_of_two_card_types() {
        let set = |w: &mut World, id: ObjectId, types: &[&str]| {
            let card = w.zones.object(id).expect("object").card;
            let face = &mut Arc::make_mut(&mut w.defs)
                .get_mut(&card)
                .expect("card")
                .faces[0];
            face.card_types = types.iter().map(|t| (*t).to_owned()).collect();
        };
        // What `a` attacks and `b` blocks after `b`, attacked by and blocking `a` at once,
        // changes from `before` to `after`.
        let run = |protector: Option<PlayerId>, before: &[&str], after: &[&str]| {
            let (mut w, a, b) = board(&[], &[]);
            set(&mut w, b, before);
            if let Some(p) = protector {
                w.sba_env.set_battle_protector(b, p);
            }
            w.set_attacking(a, AttackTarget::Permanent(b));
            if before.contains(&"Creature") {
                w.permanents.set_blocking(b, &[a]).expect("block");
            }
            w.leave_combat_by_type().expect("unchanged");
            let attack = |w: &World| w.permanents.get(a).expect("attacker").combat().attack;
            assert_eq!(
                attack(&w),
                Attacking::Attacking(Some(AttackTarget::Permanent(b)))
            );
            set(&mut w, b, after);
            w.leave_combat_by_type().expect("changed");
            let blocks = !w
                .permanents
                .get(b)
                .expect("blocker")
                .combat()
                .blocking
                .is_empty();
            (attack(&w) != Attacking::Attacking(None), blocks)
        };
        let both = ["Creature", "Luminary"];
        assert_eq!(run(None, &both, &["Luminary"]), (true, false));
        assert_eq!(run(None, &both, &["Creature"]), (false, true));
        assert_eq!(run(None, &both, &["Artifact"]), (false, false));
        assert_eq!(run(None, &both, &["Battle", "Creature"]), (false, false));
        let both = ["Battle", "Luminary"];
        assert_eq!(run(Some(P1), &both, &["Battle"]), (true, false));
        assert_eq!(run(Some(P1), &both, &["Luminary"]), (false, false));
        assert_eq!(run(Some(P2), &both, &["Luminary"]), (true, false));
        assert_eq!(run(Some(P2), &both, &["Artifact"]), (false, false));
    }

    // CR 506.4, 506.4c, 506.4e. REQ-TURN-002. A luminary that becomes a battle, or a battle that
    // becomes a luminary, in one change stops being attacked for good. One that was both at an
    // earlier check stays attacked as what it still is.
    #[test]
    fn req_turn_002_attacked_type_swapped_in_one_change() {
        let set = |w: &mut World, id: ObjectId, types: &[&str]| {
            let card = w.zones.object(id).expect("object").card;
            let face = &mut Arc::make_mut(&mut w.defs)
                .get_mut(&card)
                .expect("card")
                .faces[0];
            face.card_types = types.iter().map(|t| (*t).to_owned()).collect();
        };
        let run = |steps: &[&[&str]], check_first: bool| {
            let (mut w, a, b) = board(&[], &[]);
            set(&mut w, b, steps[0]);
            if steps[0].contains(&"Battle") {
                w.sba_env.set_battle_protector(b, P2);
            }
            w.set_attacking(a, AttackTarget::Permanent(b));
            if check_first {
                w.leave_combat_by_type().expect("unchanged");
            }
            for types in &steps[1..] {
                set(&mut w, b, types);
                w.leave_combat_by_type().expect("changed");
            }
            let attack = w.permanents.get(a).expect("attacker").combat().attack;
            assert_ne!(attack, Attacking::NotAttacking);
            let attacked = attack == Attacking::Attacking(Some(AttackTarget::Permanent(b)));
            if !attacked {
                // It attacks nothing and deals no damage.
                assert!(matches!(
                    DamageHost::attacked(&w, a),
                    Attacked::Nothing | Attacked::RemovedLuminary { .. }
                ));
                with_choices(w, |w, c| {
                    w.combat_step(Step::CombatDamage, P1, c).expect("damage");
                    assert_eq!(w.game.player(P2).expect("player").life(), 20);
                    assert_eq!(w.events.markers().damage(b), 0);
                });
            }
            attacked
        };
        let luminary: &[&str] = &["Luminary"];
        let battle: &[&str] = &["Battle"];
        let both: &[&str] = &["Battle", "Luminary"];
        for check_first in [true, false] {
            assert!(!run(&[luminary, battle], check_first));
            assert!(!run(&[battle, luminary], check_first));
            // It does not return to combat.
            assert!(!run(&[luminary, battle, luminary], check_first));
            assert!(!run(&[battle, luminary, both], check_first));
            // It was both at an earlier check.
            assert!(run(&[luminary, both, battle], check_first));
            assert!(run(&[battle, both, luminary], check_first));
            assert!(run(&[both, luminary], check_first));
            // The later change is again in one step.
            assert!(!run(&[both, luminary, battle], check_first));
            assert!(!run(&[luminary, both, battle, luminary], check_first));
        }
    }

    // CR 510.2. Combat damage is simultaneous.
    #[test]
    fn req_api_001_002_defender_decides_and_damage_is_simultaneous() {
        let (w, a, b) = board(&[], &[]);
        let mut session = ChoiceSession::start(w, run).expect("start");
        let request = session.pending().expect("declare attackers");
        assert_eq!(request.chooser, P1);
        assert_eq!(request.choice_type, ChoiceType::DeclareAttackers);
        let id = request.request_id;
        assert!(session.submit(id, attack(b)).is_err());
        session.submit(id, attack(a)).expect("attack");
        let request = session.pending().expect("declare blockers");
        assert_eq!(request.chooser, P2);
        assert_eq!(request.choice_type, ChoiceType::DeclareBlockers);
        let id = request.request_id;
        session
            .submit(
                id,
                ChoiceResponse::SubmitBlockers {
                    blocks: vec![(b, vec![a])],
                },
            )
            .expect("block");
        let Status::Done { state, .. } = session.status() else {
            panic!("damage pending")
        };
        let events = crate::api::domain::collect(state, 0, state.play.domain.clone(), Vec::new());
        let attack = events
            .iter()
            .position(|e| matches!(e, Domain::AttackDeclared { .. }))
            .expect("attack");
        let block = events
            .iter()
            .position(|e| matches!(e, Domain::BlockDeclared { .. }))
            .expect("block");
        let damage = events
            .iter()
            .position(|e| matches!(e, Domain::DamageDealt { combat: true, .. }))
            .expect("damage");
        assert!(attack < block && block < damage);
        assert_eq!(state.events.markers().damage(a), 2);
        assert_eq!(state.events.markers().damage(b), 2);
        assert_eq!(state.game.player(P2).expect("P2").life(), 20);
        assert!(state.permanents.get(a).expect("attacker").status().tapped);
        assert!(state.is_blocked(a));
        let mut after = state.clone();
        after.finish_combat();
        assert!(after.blockers().is_empty());
        assert!(!after.has_attackers());
        assert!(!after.is_blocked(a));
    }

    // REQ-TURN-002, REQ-CORE-005. CR 120.3f, 120.4c, 101.2.
    #[test]
    fn req_turn_002_lifelink_respects_rules_and_replacements() {
        use crate::replacement::{
            Action, AmountOp, BusEventKind, EventMatcher, Modification, ReplacementEffect,
        };
        for (prohibit, increase, life) in [
            (false, false, 22),
            (false, true, 23),
            (true, false, 20),
            (true, true, 20),
        ] {
            let (mut w, a, _) = board(&["flying", "lifelink"], &[]);
            if prohibit {
                let card = w.zones.object(a).unwrap().card;
                let effect = serde_json::from_value(serde_json::json!({
                    "abilityId":"gain.limit", "kind":"STATIC",
                    "effects":[{"type":"RULE","players":{"ref":"CONTROLLER"},"kind":"LIFE_RULE","action":"CANT_GAIN_LIFE"}]
                })).unwrap();
                Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0]
                    .abilities
                    .push(effect);
            }
            if increase {
                w.replacements
                    .add(ReplacementEffect::new(
                        EffectId::new(555),
                        EventMatcher::new(BusEventKind::LifeChange),
                        Action::Modify(Modification::Amount(AmountOp::Add(1))),
                    ))
                    .unwrap();
            }
            let session = ChoiceSession::replay(w, run, &[attack(a)]).unwrap();
            let Status::Done { state, .. } = session.status() else {
                panic!("unexpected decision")
            };
            assert_eq!(state.game.player(P1).unwrap().life(), life);
            assert_eq!(state.game.player(P2).unwrap().life(), 18);
        }
    }

    #[test]
    fn req_api_001_002_evasion_vigilance_double_strike_and_lifelink() {
        let (w, a, _) = board(&["flying", "vigilance", "double strike", "lifelink"], &[]);
        let session = ChoiceSession::replay(w, run, &[attack(a)]).expect("attack");
        let Status::Done { state, .. } = session.status() else {
            panic!("illegal block offered")
        };
        assert_eq!(state.game.player(P2).expect("P2").life(), 16);
        assert_eq!(state.game.player(P1).expect("P1").life(), 24);
        assert!(!state.permanents.get(a).expect("attacker").status().tapped);
    }

    #[test]
    fn req_api_002_reach_and_deathtouch() {
        let (w, a, b) = board(&["flying", "deathtouch"], &["reach"]);
        let answers = [
            attack(a),
            ChoiceResponse::SubmitBlockers {
                blocks: vec![(b, vec![a])],
            },
        ];
        let session = ChoiceSession::replay(w, run, &answers).expect("block");
        let Status::Done { state, .. } = session.status() else {
            panic!("damage pending")
        };
        assert!(state.sba_env.deathtouch.contains(&b));
        assert!(!state.sba_env.deathtouch.contains(&a));
    }

    /// REQ-TURN-002, CR 302.6. A creature entering during the previous
    /// player's turn can attack, one entering this turn must wait.
    #[test]
    fn req_turn_002_control_cutoff_uses_current_turn() {
        use crate::turn::TurnHost;
        let (mut w, _, b) = board(&[], &[]);
        w.begin_turn(P2).expect("next turn");
        let card = w.game.issue_card_id().expect("card");
        Arc::make_mut(&mut w.defs).insert(card, defs().remove(0));
        let id = w
            .zones
            .create_object(
                &mut w.ids,
                card,
                P2,
                MoveRequest::new(ZoneKind::Battlefield),
            )
            .expect("own turn");
        w.permanents
            .enter(id, P2, w.game.turn().turn_number())
            .expect("new creature");
        let eligible = combat::attack_options(&w)
            .attackers
            .into_iter()
            .map(|(object, _)| object)
            .collect::<Vec<_>>();
        assert_eq!(eligible, vec![b]);
    }

    #[test]
    fn req_api_002_default_pass_sickness_defender_and_haste() {
        for (keys, ready) in [
            (&[][..], false),
            (&["haste"][..], true),
            (&["haste", "defender"][..], false),
        ] {
            let (mut w, _, _) = board(keys, &[]);
            w.play.turns.clear();
            let mut session = ChoiceSession::start(w, run).expect("start");
            assert_eq!(session.pending().is_some(), ready);
            if let Some(request) = session.pending() {
                session.submit_default(request.request_id).expect("pass");
            }
            let Status::Done { state, .. } = session.status() else {
                panic!("blocking without attacks")
            };
            assert!(!state.has_attackers());
        }
    }

    #[test]
    fn req_turn_002_paired_combined_attack_and_block() {
        use crate::zones::{Zones, ZonesConfig};
        let (mut w, _) = world(0, 0);
        let third = w.game.add_player(20).expect("third player");
        let fourth = w.game.add_player(20).unwrap();
        crate::format::paired::install(&mut w.game);
        w.zones = Zones::new(w.game.turn_order(), ZonesConfig::default());
        w.permanents = crate::permanent::Permanents::new();
        w.game.set_active_player(Some(P1)).expect("active");
        w.game.set_turn_number(3);
        w.play.turns.insert(P1, 3);
        let mut create = |controller| {
            let card = w.game.issue_card_id().expect("card");
            Arc::make_mut(&mut w.defs).insert(card, defs().remove(0));
            let id = w
                .zones
                .create_object(
                    &mut w.ids,
                    card,
                    controller,
                    MoveRequest::new(ZoneKind::Battlefield),
                )
                .expect("permanent");
            w.permanents.enter(id, controller, 1).expect("enter");
            id
        };
        let a = create(P1);

        let b = create(P2);
        let blocker = create(fourth);
        // REQ-CORE-005. CR 805.10d, 810.7. A sole nonprimary
        // defender still gets the joint declaration via the primary seat.
        {
            use crate::txn::Transactional;
            let mut single = w.clone();
            single.play.combat.active = Some(P1);
            single.play.combat.single_defender = Some(third);
            let primary_hash = single.state_hash();
            single.play.combat.single_defender = Some(fourth);
            assert_ne!(single.state_hash(), primary_hash);
            assert_eq!(single.defending_seats(), [fourth]);
            let mut one = ChoiceSession::replay(
                single,
                run,
                &[ChoiceResponse::SubmitAttackers {
                    attacks: vec![(a, ChoiceTarget::Player(fourth))],
                }],
            )
            .unwrap();
            let q = one.pending().unwrap();
            assert_eq!(q.chooser, third);
            one.submit(
                q.request_id,
                ChoiceResponse::SubmitBlockers {
                    blocks: vec![(blocker, vec![a])],
                },
            )
            .unwrap();
            let Status::Done { state, .. } = one.status() else {
                panic!("pending combat")
            };
            assert_eq!(state.events.markers().damage(blocker), 2);
        }
        let mut session = ChoiceSession::start(w, run).unwrap();
        let id = session.pending().unwrap().request_id;
        session
            .submit(
                id,
                ChoiceResponse::SubmitAttackers {
                    attacks: vec![
                        (a, ChoiceTarget::Player(third)),
                        (b, ChoiceTarget::Player(fourth)),
                    ],
                },
            )
            .unwrap();
        let q = session.pending().unwrap();
        assert_eq!(q.chooser, third);
        session
            .submit(
                q.request_id,
                ChoiceResponse::SubmitBlockers {
                    blocks: vec![(blocker, vec![a])],
                },
            )
            .unwrap();
        let Status::Done { state, .. } = session.status() else {
            panic!("combat incomplete")
        };
        assert_eq!(state.events.markers().damage(blocker), 2);
        assert_eq!(state.game.player(third).unwrap().life(), 18);
        assert_eq!(state.game.player(fourth).unwrap().life(), 18);
    }
    #[test]
    fn req_api_001_002_each_defender_controls_only_its_own_blocks() {
        use crate::zones::{Zones, ZonesConfig};
        let (mut w, _) = world(0, 0);
        let third = w.game.add_player(20).expect("third player");
        w.zones = Zones::new(w.game.turn_order(), ZonesConfig::default());
        w.permanents = crate::permanent::Permanents::new();
        w.game.set_active_player(Some(P1)).expect("active");
        w.game.set_turn_number(3);
        w.play.turns.insert(P1, 3);
        let mut create = |controller| {
            let card = w.game.issue_card_id().expect("card");
            Arc::make_mut(&mut w.defs).insert(card, defs().remove(0));
            let id = w
                .zones
                .create_object(
                    &mut w.ids,
                    card,
                    controller,
                    MoveRequest::new(ZoneKind::Battlefield),
                )
                .expect("permanent");
            w.permanents.enter(id, controller, 1).expect("enter");
            id
        };
        let a = create(P1);
        let b = create(P1);
        let second_blocker = create(P2);
        let third_blocker = create(third);
        let mut session = ChoiceSession::start(w, run).expect("start");
        let id = session.pending().expect("declare").request_id;
        session
            .submit(
                id,
                ChoiceResponse::SubmitAttackers {
                    attacks: vec![
                        (a, ChoiceTarget::Player(third)),
                        (b, ChoiceTarget::Player(P2)),
                    ],
                },
            )
            .expect("attack");
        for (p, defender, attacker) in [(P2, second_blocker, b), (third, third_blocker, a)] {
            let req = session.pending().expect("block");
            assert_eq!(req.chooser, p);
            assert_eq!(
                req.payload,
                ChoicePayload::DeclareBlockers {
                    blockers: vec![(defender, vec![attacker], 1)]
                }
            );
            let id = req.request_id;
            if p == P2 {
                session
                    .submit(
                        id,
                        ChoiceResponse::SubmitBlockers {
                            blocks: vec![(defender, vec![attacker])],
                        },
                    )
                    .expect("block");
            } else {
                session.submit_default(id).expect("decline");
            }
        }
        let Status::Done { state, .. } = session.status() else {
            panic!("damage pending")
        };
        assert_eq!(state.game.player(third).expect("third").life(), 18);
        assert_eq!(state.game.player(P2).expect("second").life(), 20);
        assert_eq!(state.events.markers().damage(second_blocker), 2);
        assert_eq!(state.events.markers().damage(third_blocker), 0);
    }

    #[test]
    fn req_api_002_luminary_or_protected_battle_is_a_target() {
        for (ty, counter) in [("Luminary", "loyalty"), ("Battle", "defense")] {
            let (mut w, a, target) = board(&[], &[]);
            let card = w.zones.object(target).expect("target").card;
            let face = &mut Arc::make_mut(&mut w.defs)
                .get_mut(&card)
                .expect("definition")
                .faces[0];
            face.card_types = vec![ty.to_owned()];
            face.subtypes.clear();
            face.power = None;
            face.toughness = None;
            if ty == "Battle" {
                w.sba_env.set_battle_protector(target, P2);
            }
            w.execute_one(GameEvent::AddCounters {
                target: crate::events::CounterTarget::Object(target),
                kind: counter.to_owned(),
                amount: 4,
            })
            .expect("initial counters");
            let answers = [ChoiceResponse::SubmitAttackers {
                attacks: vec![(a, ChoiceTarget::Object(target))],
            }];
            let session = ChoiceSession::replay(
                w,
                |w: &mut World, c: &mut ChoiceContext<'_>| {
                    w.combat_step(Step::DeclareAttackers, P1, c)
                },
                &answers,
            )
            .expect("target permanent");
            let Status::Done { state, .. } = session.status() else {
                panic!("declaration pending")
            };
            assert_eq!(state.combat_defender(a), Some(P2));
            assert_eq!(
                state.attacked(a),
                if ty == "Battle" {
                    Attacked::Battle { id: target }
                } else {
                    Attacked::Luminary {
                        id: target,
                        loyalty: 4,
                        controller: P2,
                    }
                }
            );
            let dealt =
                ChoiceSession::start(state.clone(), |w: &mut World, c: &mut ChoiceContext<'_>| {
                    w.combat_step(Step::CombatDamage, P1, c)
                })
                .expect("deal");
            let Status::Done { state: after, .. } = dealt.status() else {
                panic!("unexpected choice")
            };
            assert_eq!(after.events.markers().counter(target, counter), 2);
            assert_eq!(after.events.markers().damage(target), 0);
            assert_eq!(after.game.player(P2).expect("defender").life(), 20);
            let mut removed = state.clone();
            removed
                .permanents
                .leave(target)
                .expect("removed before damage");
            assert_eq!(removed.combat_defender(a), Some(P2));
            assert_eq!(
                removed.attacked(a),
                if ty == "Battle" {
                    Attacked::Nothing
                } else {
                    Attacked::RemovedLuminary {
                        defending_player: P2,
                    }
                }
            );
        }
    }

    #[test]
    fn req_api_002_illegal_group_can_be_retried_without_committing_blocks() {
        let (w, a, b) = board(&["menace"], &[]);
        let mut session = ChoiceSession::replay(w, run, &[attack(a)]).expect("attack");
        let id = session.pending().expect("blockers").request_id;
        assert!(
            session
                .submit(
                    id,
                    ChoiceResponse::SubmitBlockers {
                        blocks: vec![(b, vec![a])]
                    }
                )
                .is_err()
        );
        session.submit_default(id).expect("retry");
        let Status::Done { state, .. } = session.status() else {
            panic!("damage pending")
        };
        assert!(!state.is_blocked(a));
        assert_eq!(state.game.player(P2).expect("P2").life(), 18);
    }

    /// REQ-LAYER-005, REQ-NFR-003: rebuilding a scan after a control
    /// change or rollback must also rebuild both seats' legal mana offers.
    #[test]
    fn req_layer_005_mana_scan_tracks_control_and_phasing() {
        use crate::layers::{Affected, ContinuousEffect, LayerModification};
        use fineprint_dsl::ability::Layer;
        let (mut w, id, other) = board(&[], &[]);
        let card = w.zones.object(id).unwrap().card;
        let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
        face.card_types = vec!["Land".into()];
        face.subtypes = vec!["Forest".into()];
        let check = |w: &World, controller: Option<PlayerId>| {
            assert_eq!(w.live_controller(id), controller);
            for p in [P1, P2] {
                let ability_id = "intrinsic:Forest".to_string();
                let offered = w.mana_abilities(p).contains(&(id, ability_id.clone()));
                assert_eq!(offered, Some(p) == controller);
                assert_eq!(
                    crate::actions::priority_actions(w, p).contains(&ChoiceResponse::Activate {
                        object: id,
                        ability_id
                    }),
                    offered
                );
            }
        };
        let timestamp = w.game.stamp_resolved_effect().unwrap();
        w.game
            .register_effect(
                ContinuousEffect {
                    controller: P1,
                    source: None,
                    timestamp,
                    layer: Layer::L7c,
                    is_cda: false,
                    origin: EffectOrigin::Resolved,
                    affected: Affected::Objects(BTreeSet::from([other])),
                    modification: LayerModification::ModifyPt {
                        power: 1,
                        toughness: 1,
                    },
                },
                None,
            )
            .unwrap();
        let saved = w.clone();
        check(&w, Some(P1));
        let timestamp = w.game.stamp_resolved_effect().unwrap();
        let control = w
            .game
            .register_effect(
                ContinuousEffect {
                    controller: P2,
                    source: None,
                    timestamp,
                    layer: Layer::L2,
                    is_cda: false,
                    origin: EffectOrigin::Resolved,
                    affected: Affected::Objects(BTreeSet::from([id])),
                    modification: LayerModification::SetController(P2),
                },
                None,
            )
            .unwrap();
        check(&w, Some(P2));
        w.permanents.set_phased_out(id, true).unwrap();
        check(&w, None);
        w.permanents.set_phased_out(id, false).unwrap();
        assert!(w.game.remove_effect(control));
        check(&w, Some(P1));
        check(&saved, Some(P1));
    }

    #[test]
    fn req_api_002_live_rules_honor_controller_player_selector_zone_and_condition() {
        use fineprint_dsl::ability::{AbilityBase, RuleModification, StaticAbilityAST};
        use fineprint_dsl::expr::PredicateAST;
        let (mut w, a, _) = board(&[], &[]);
        let card = w.zones.object(a).expect("source").card;
        let face = &mut Arc::make_mut(&mut w.defs)
            .get_mut(&card)
            .expect("definition")
            .faces[0];
        for (key, condition, zone, players) in [
            ("self", PredicateAST::IsCreature, Zone::Battlefield, None),
            ("wrongZone", PredicateAST::IsCreature, Zone::Graveyard, None),
            ("inactive", PredicateAST::IsLand, Zone::Battlefield, None),
            (
                "all",
                PredicateAST::IsCreature,
                Zone::Battlefield,
                Some(serde_json::json!({"players":"ALL_PLAYERS"})),
            ),
            (
                "invalid",
                PredicateAST::IsCreature,
                Zone::Battlefield,
                Some(serde_json::json!(false)),
            ),
        ] {
            let mut base = AbilityBase::new(key);
            base.functions_in = Some(vec![zone]);
            base.condition = Some(condition);
            let mut rule = RuleModification::new(RuleKind::AdditionalLandPlay);
            if let Some(value) = players {
                rule.params.insert("players".into(), value);
            }
            face.abilities.push(AbilityAST::Static(StaticAbilityAST {
                base,
                effects: vec![StaticEffect::Rule(rule)],
            }));
        }
        let rules = w.live_rules().expect("pass B");
        assert_eq!(rules.land_plays_allowed(P1), 3);
        assert_eq!(rules.land_plays_allowed(P2), 2);
        // REQ-LAYER-005: with a live layer-2 controller change, read the
        // shared board and rebuild from scratch when the source phases out.
        let timestamp = w.game.stamp_resolved_effect().unwrap();
        w.game
            .register_effect(
                crate::layers::ContinuousEffect {
                    source: None,
                    controller: P2,
                    timestamp,
                    layer: fineprint_dsl::ability::Layer::L2,
                    is_cda: false,
                    origin: EffectOrigin::Resolved,
                    affected: crate::layers::Affected::Objects(BTreeSet::from([a])),
                    modification: crate::layers::LayerModification::SetController(P2),
                },
                None,
            )
            .unwrap();
        let rules = w.live_rules().expect("changed controller");
        assert_eq!(rules.land_plays_allowed(P1), 2);
        assert_eq!(rules.land_plays_allowed(P2), 3);
        w.permanents.set_phased_out(a, true).unwrap();
        let rules = w.live_rules().expect("phase out");
        assert_eq!(rules.land_plays_allowed(P1), 1);
        assert_eq!(rules.land_plays_allowed(P2), 1);
    }

    /// REQ-DSL-014; CR 702.62a, 113.6b: a keyword's rules keep the zones and the condition of
    /// the ability that states them. Suspend gives haste only to a creature cast with it.
    #[test]
    fn req_dsl_014_expanded_rules_keep_their_zone_and_condition() {
        let (mut w, a, _) = board(&[], &[]);
        let card = w.zones.object(a).expect("source").card;
        let mut add = |keyword: &str, params: serde_json::Value| {
            Arc::make_mut(&mut w.defs)
                .get_mut(&card)
                .expect("definition")
                .faces[0]
                .abilities
                .push(
                    serde_json::from_value(serde_json::json!({"kind":"KEYWORD",
                        "abilityId":keyword,"keyword":keyword,"params":params}))
                    .expect("keyword"),
                );
        };
        let cost = serde_json::json!({"cost":"PAY_MANA","mana":"{R}"});
        add("SUSPEND", serde_json::json!({"n":3,"cost":cost}));
        add(
            "AFFINITY",
            serde_json::json!({"quality":{"pred":"IS_CREATURE"}}),
        );
        add("SPLIT_SECOND", serde_json::json!({}));
        let rules = w.live_rules().expect("rules");
        for kind in [
            RuleKind::HasteAsThough,
            RuleKind::CostReduction,
            RuleKind::Prohibition,
        ] {
            assert!(rules.entries(kind).is_empty(), "{kind:?}");
        }
    }

    #[test]
    fn req_dsl_014_targeting_consumes_live_static_rules() {
        use crate::casting::{CastKind, CastRequest, targeting_allows};
        for (kw, own) in [("SHROUD", false), ("HEXPROOF", true)] {
            let (mut w, a, b) = board(&[], &[kw]);
            w.play.rules = w.live_rules().expect("rules");
            let mut req = CastRequest {
                object: a,
                caster: P1,
                kind: CastKind::Ability {
                    ability_id: "test".into(),
                },
            };
            assert!(!targeting_allows(&w, &req, a, ChoiceTarget::Object(b)));
            req.caster = P2;
            assert_eq!(targeting_allows(&w, &req, a, ChoiceTarget::Object(b)), own);
        }
    }

    #[test]
    fn req_dsl_014_protection_prevents_only_matching_damage() {
        let (mut w, a, b) = board(&[], &[]);
        let card = w.zones.object(b).expect("target").card;
        let face = &mut Arc::make_mut(&mut w.defs)
            .get_mut(&card)
            .expect("target")
            .faces[0];
        face.abilities.push(serde_json::from_value(serde_json::json!({
          "kind":"KEYWORD","abilityId":"protect","keyword":"PROTECTION","params":{"from":"EVERYTHING"}
        })).expect("keyword"));
        assert!(!w.attachment_rules_allow(a, crate::permanent::AttachTarget::Permanent(b)));
        let session = ChoiceSession::start(
            w,
            move |world: &mut World, choices: &mut ChoiceContext<'_>| {
                world.apply_combat_damage(
                    &[CombatDamage {
                        source: a,
                        target: DamageTarget::Object(b),
                        amount: 1,
                    }],
                    choices,
                )
            },
        )
        .expect("damage");
        let Status::Done { state, .. } = session.status() else {
            panic!("expected mandatory prevention")
        };
        assert_eq!(state.events.markers().damage(b), 0);
    }

    // REQ-DSL-014, REQ-EVENT-001. CR 702.64b, 615.7.
    #[test]
    fn req_dsl_014_absorb_prevents_n_from_each_simultaneous_source() {
        let (mut w, a, b) = board(&[], &[]);
        let card = w.zones.object(b).expect("target").card;
        Arc::make_mut(&mut w.defs)
            .get_mut(&card)
            .expect("target")
            .faces[0]
            .abilities
            .push(
                serde_json::from_value(serde_json::json!({
                    "kind":"KEYWORD","abilityId":"absorb","keyword":"ABSORB","params":{"n":2}
                }))
                .expect("keyword"),
            );
        let hit = move |source, amount| CombatDamage {
            source,
            target: DamageTarget::Object(b),
            amount,
        };
        for (batch, marked) in [
            (vec![hit(a, 3), hit(b, 5)], 4),
            // Less than N is prevented whole and leaves nothing over for the other source.
            (vec![hit(a, 1), hit(b, 5)], 3),
        ] {
            let session = ChoiceSession::start(
                w.clone(),
                move |world: &mut World, choices: &mut ChoiceContext<'_>| {
                    world.apply_combat_damage(&batch, choices)
                },
            )
            .expect("damage");
            let Status::Done { state, .. } = session.status() else {
                panic!("expected no choice")
            };
            assert_eq!(state.events.markers().damage(b), marked);
        }
    }

    #[test]
    fn req_dsl_014_turn_002_rampage_groups_all_blockers_once() {
        let (mut w, a, b) = board(&[], &[]);
        let card = w.zones.object(a).expect("attacker").card;
        let face = &mut Arc::make_mut(&mut w.defs)
            .get_mut(&card)
            .expect("attacker")
            .faces[0];
        face.abilities.push(
            serde_json::from_value(serde_json::json!({
              "kind":"KEYWORD","abilityId":"ramp","keyword":"RAMPAGE","params":{"n":1}
            }))
            .expect("keyword"),
        );
        let pair = |id| {
            combat_event(EventKind::BecomesBlocked, a).with_field("by", EventField::Object(id))
        };
        let c = ObjectId::new(999);
        w.detect_events(&[pair(b), pair(c)]).expect("detection");
        assert_eq!(w.play.waiting.len(), 1);
        assert_eq!(
            w.play.waiting[0].0.bindings.get("$rampageBlockers"),
            Some(&EventField::Objects(vec![b, c]))
        );
    }
}
