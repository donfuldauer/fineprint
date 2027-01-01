// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Turn-based combat actions through the API (REQ-API-001, REQ-API-002, REQ-TURN-002).
//! The choice session replays from the turn boundary. Declarations use the same transactions
//! as casting so a suspended cost payment cannot publish a partially declared attack.

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::ids::{EffectId, ObjectId, PlayerId, Timestamp};
use fineprint_dsl::ability::{CostAST, EventKind, RuleKind, RuleModification, StaticEffect};
use fineprint_dsl::card::AbilityAST;
use fineprint_dsl::expr::{
    ObjectSelectorAST, PlayerSelectorAST, PredicateAST, ValueExpressionAST, Zone,
};

use super::{Board, Domain, World, failure};
use crate::casting::{CostAction, CostHost, PayError};
use crate::choice::{
    ChoiceContext, ChoiceError, ChoiceOptions, ChoicePayload, ChoiceReason, ChoiceResponse,
    ChoiceTarget, ChoiceType, Interrupt, PendingChoiceRequest, TargetSlot, ValidatorContract,
    ValidatorRule,
};
use crate::combat::{
    self, AttackCandidate, AttackHost, AttackOutcome, AttackState, Attacked, BlockCandidate,
    BlockEvents, BlockHost, BlockOutcome, BlockState, CombatDamage, CombatantFacts, DamageHost,
    DamageStart, DamageState, DamageStep, Declaration,
};
use crate::effects::EffectHost;
use crate::events::{CounterTarget, DamageTarget, EventBatch, GameEvent, Step};
use crate::interp::{EvalContext, PlayerStat, resolve_players, select_filtered, select_objects};
use crate::keywords::KeywordFacts;
use crate::layers::{
    EffectOrigin, Evaluated, PlayerAffected, PostLayerEffects, PostLayerEnvironment, RuleEffect,
    RuleEntry, RuleSet, build_rule_set, literal_of,
};
use crate::permanent::{AttackState as Attacking, AttackTarget};
use crate::sba::SbaEnvironment;
use crate::triggers::{EventField, TriggerEvent};
use crate::txn::Transactions;

/// The designation of an attacking creature that enlisted another one this combat.
const ENLISTED: &str = "enlistedThisCombat";

/// Facts which must survive priority windows or are shared by the declaration callbacks.
#[derive(Clone, Debug, Default)]
pub(super) struct Combat {
    pub(super) active: Option<PlayerId>,
    pub(super) defender: Option<PlayerId>,
    single_defender: Option<PlayerId>,
    declared: bool,
    // CR 508.1b. Players attacked by declarations this step, not
    // controllers of attacked permanents or later redirected attacks.
    pub(super) attacked_this_step: BTreeSet<PlayerId>,
    // CR 506.8f. An end of combat step does not necessarily follow
    // a declare blockers step.
    pub(super) blockers_step_begun: bool,
    seen_blocked: BTreeSet<ObjectId>,
    /// Which creatures blocked each attacker this combat, itself for an effect that made it
    /// blocked. Kept only for a card that can make attackers unblocked.
    blocked_by: BTreeMap<ObjectId, BTreeSet<ObjectId>>,
    luminaries: BTreeSet<ObjectId>,
    /// Whether each attacked permanent was a luminary and a battle at the last check of its
    /// types ([`World::leave_combat_by_type`]). Never encoded or hashed: every decision follows a
    /// check, so there it equals the types that the permanent has.
    attacked_types: BTreeMap<ObjectId, (bool, bool)>,
    pub(super) bands: Vec<BTreeSet<ObjectId>>,
    first: Option<DamageStart>,
    pub(super) rules: RuleSet,
    triggers: Vec<TriggerEvent>,
    damage: Vec<CombatDamage>,
    // Only on the private damage-assignment transaction. No permanent,
    // trigger, checkpoint or subsequent damage step sees these choices.
    as_unblocked: BTreeSet<ObjectId>,
    /// Those whose damage is divided among the defending player and their creatures.
    divided: BTreeSet<ObjectId>,
    assign_toughness: BTreeSet<ObjectId>,
    assign_none: BTreeSet<ObjectId>,
    /// Those that assign damage as though their power were positive.
    assign_positive: BTreeSet<ObjectId>,
    /// The creature to which each of these unblocked attackers assigns its damage.
    assign_to: BTreeMap<ObjectId, ObjectId>,
    /// The link id of the optional attack cost being paid by tapping and its attacker, set only
    /// during that payment: never encoded or hashed.
    pub(super) paying: Option<(String, ObjectId)>,
    /// The creatures of the declaration that is being made, set only while its cost is paid: never
    /// encoded or hashed.
    pub(super) declaring: BTreeSet<ObjectId>,
}

crate::rename::rename_ids!(Combat { seen_blocked, blocked_by, luminaries, attacked_types, bands, first, rules, triggers, damage, as_unblocked, divided, assign_toughness, assign_none, assign_positive, paying, declaring, assign_to } keep { active, defender, single_defender, declared, attacked_this_step, blockers_step_begun });

fn keywords(card: &Evaluated) -> impl Iterator<Item = &fineprint_dsl::ability::KeywordInstanceAST> {
    card.characteristics
        .abilities
        .iter()
        .filter_map(|a| match a {
            AbilityAST::Keyword(k) => Some(k),
            _ => None,
        })
}

pub(super) fn has(card: &Evaluated, keyword: &str) -> bool {
    keywords(card).any(|k| k.keyword == keyword)
}

// Expansions still belong to the individual ability.
pub(super) use crate::keywords::ALL_KEYWORDS;

fn facts(card: &Evaluated) -> KeywordFacts {
    let mut facts = KeywordFacts::default();
    for k in keywords(card) {
        if let Ok(expansion) = ALL_KEYWORDS.expand(k) {
            facts.merge(&expansion.facts);
        }
    }
    facts
}

/// Whether the JSON text of a rule's member names the player whom the rule is applied to.
pub(super) fn names_affected(raw: &serde_json::Value) -> bool {
    match raw {
        serde_json::Value::Object(map) => {
            // In `ATTR` it is the object that the rule judges, not its player.
            map.get("ref").is_some_and(|r| r == "AFFECTED")
                || map
                    .get("MEMORY")
                    .and_then(|key| key.as_str())
                    .is_some_and(|key| key.starts_with("affected."))
                || map
                    .iter()
                    .any(|(key, v)| key != "ATTR" && names_affected(v))
        }
        serde_json::Value::Array(all) => all.iter().any(names_affected),
        _ => false,
    }
}

/// Whether `raw` has a reference to `AFFECTED` anywhere.
fn asks_affected(raw: &serde_json::Value) -> bool {
    match raw {
        serde_json::Value::Object(map) => {
            map.get("ref").is_some_and(|r| r == "AFFECTED") || map.values().any(asks_affected)
        }
        serde_json::Value::Array(all) => all.iter().any(asks_affected),
        _ => false,
    }
}

/// Makes each reference to `AFFECTED` in `raw` one to the variable `$affected`.
fn bind_affected(raw: &mut serde_json::Value) {
    match raw {
        serde_json::Value::Object(map) => {
            if map.get("ref").is_some_and(|r| r == "AFFECTED") {
                map.insert("ref".into(), "BOUND".into());
                map.insert("var".into(), "$affected".into());
            }
            map.values_mut().for_each(bind_affected);
        }
        serde_json::Value::Array(all) => all.iter_mut().for_each(bind_affected),
        _ => (),
    }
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

/// The variable that `blockedOnlyBy` of an EVASION rule can name the attacker by.
pub(super) const ATTACKER: &str = "$attacker";

/// The card types of which each player chooses one in the untap step (`chosenCardType` of an
/// UNTAP_RULE); only permanents of that type untap in it.
pub(super) fn chosen_card_types(rule: &RuleModification) -> Option<Vec<String>> {
    let types: Vec<String> =
        serde_json::from_value(rule.params.get("chosenCardType")?.clone()).ok()?;
    let vocab = fineprint_dsl::vocab::RulesVocabulary::bundled().ok()?;
    (types.len() > 1 && types.iter().all(|t| vocab.card_types.contains(t))).then_some(types)
}
/// The damage filter that tests the source while `$damageRecipient` names what it would damage.
pub(super) const SOURCE_OF_RECIPIENT: &str = "sourceOfRecipient";
/// The damage filter of what a spell or ability causes that targets the recipient.
pub(super) const CAUSE_TARGETS_RECIPIENT: &str = "causeTargetsRecipient";

impl World {
    // CR 508.1, 508.4, 608.2i. A declaration counts, putting a creature
    // into combat already attacking does not. Capture before attack triggers.
    fn remember_declaration(&mut self, declaration: &Declaration) {
        if declaration.is_empty() {
            return;
        }
        if self.uses_turn_fact("ATTACKED_THIS_STEP")
            || self.uses_turn_fact("controller.attackedThisStep")
        {
            self.play
                .combat
                .attacked_this_step
                .extend(declaration.values().filter_map(|target| match target {
                    AttackTarget::Player(p) => Some(*p),
                    AttackTarget::Permanent(_) => None,
                }));
        }
        if ["attackedThisCombat", "combat.attackers"]
            .iter()
            .any(|key| self.uses_turn_fact(key))
        {
            self.play
                .combat_declarations
                .entry("attackedThisCombat".into())
                .or_default()
                .extend(declaration.keys().copied());
        }
        let track = [
            "firstAttack",
            "turn.attackers",
            "controller.declaredAttackers",
            "affected.declaredAttackers",
            "controller.attackedOpponents",
            "controller.attackedWith.",
            "attackedLastTurn",
            "ATTACKED_LAST_TURN",
        ]
        .iter()
        .any(|key| self.uses_turn_fact(key));
        let power = self.uses_turn_fact("combat.attackedPower");
        if !track && !power {
            return;
        }
        for (&id, &target) in declaration {
            let Some(card) = self.combat_object(id) else {
                continue;
            };
            let Some(controller) = card.controller else {
                continue;
            };
            if track {
                let player = match target {
                    AttackTarget::Player(p) => Some(p),
                    AttackTarget::Permanent(_) => None,
                };
                self.play.attack_history.insert((id, controller, player));
            }
            if power {
                let strength = card.characteristics.power.as_ref().and_then(literal_of);
                let total = self.play.combat_power.entry(controller).or_insert(Some(0));
                *total = total.zip(strength).map(|(a, b)| a.saturating_add(b));
            }
        }
    }
    pub(super) fn attack_fact(&self, player: PlayerId, key: &str) -> Option<i64> {
        let history = &self.play.attack_history;
        // CR 508.1. Attackers with a creature type, as they are now or were last.
        if let Some(name) = key.strip_prefix("controller.attackedWith.") {
            use crate::interp::InterpEnv;
            let found: BTreeSet<_> = history
                .iter()
                .filter(|(_, p, _)| *p == player)
                .map(|(id, _, _)| *id)
                .filter(|&id| {
                    let view = self.object(id).or_else(|| self.lki(id));
                    view.is_some_and(|v| {
                        let of_tokens = name == "token"; // guard-allow: card-branch (a key of the DSL)
                        if of_tokens {
                            return v.is_token;
                        }
                        let types = &v.characteristics.subtypes;
                        types.iter().any(|t| t.eq_ignore_ascii_case(name))
                    })
                })
                .collect();
            return i64::try_from(found.len()).ok();
        }
        let count=match key{
            "turn.attackers"|"controller.declaredAttackers"=>history.iter().filter(|(_,p,_)|key=="turn.attackers" || *p==player).map(|(id,_,_)|id).collect::<BTreeSet<_>>().len(),
            "controller.attackedOpponents"=>history.iter().filter(|(_,p,_)|*p==player).filter_map(|(_,_,other)|*other).collect::<BTreeSet<_>>().len(),
            "controller.attackedWithLeader"=>usize::from(self.play.chronicle.led.contains(&player)),
            "combat.attackers"=>self.play.combat_declarations.get("attackedThisCombat").map_or(0,BTreeSet::len),
            "controller.attackingOpponents"=>self.permanents.ids().into_iter().filter(|&id| self.live_controller(id)==Some(player)).filter_map(|id| match self.permanents.get(id)?.combat().attack {Attacking::Attacking(Some(AttackTarget::Player(p)))=>Some(p),_=>None}).collect::<BTreeSet<_>>().len(),
            "combat.attackedPower"=>return self.play.combat_power.get(&player).copied().unwrap_or(Some(0)),
            "controller.attackedBy"=>self.permanents.ids().into_iter().filter(|&id|self.permanents.get(id).is_some_and(|p| matches!(p.combat().attack,Attacking::Attacking(Some(AttackTarget::Player(defender))) if defender==player))).count(),
            _=>return None,
        };
        i64::try_from(count).ok()
    }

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
        if self.is_remembering() && !self.game.effects().is_empty() {
            let standing = |id: &ObjectId| {
                let permanent = self.permanents.get(*id);
                permanent.is_some_and(|p| !p.status().phased_out)
            };
            let ids = ids.iter().copied().filter(standing);
            return ids
                .filter_map(|id| Some((id, board.live_value(id)?)))
                .collect();
        }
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

    /// Whether an SBA_RULE measures lethal damage to `id` by its power.
    fn lethal_by_power(&self, id: ObjectId) -> bool {
        let rules = self.play.combat.rules.entries(RuleKind::SbaRule);
        rules.iter().any(|e| {
            let named = e.modification.params.get("rule");
            named.is_some_and(|r| r == super::sba_facts::LETHAL_BY_POWER)
                && self.combat_selects(e, "objects", id)
        })
    }

    /// CR 101.1, 508.1f. Whether an effect says that attacking doesn't cause `id` to tap.
    fn attacks_untapped(&self, id: ObjectId) -> bool {
        let rules = self.play.combat.rules.entries(RuleKind::AttackAsThough);
        rules.iter().any(|e| {
            let params = &e.modification.params;
            params.get("ignore").is_some_and(|v| v == "TAPPING")
                && self.combat_selects(e, "attackers", id)
        })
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
    pub(super) fn functioning_rules(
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
                    if modification.kind != RuleKind::Prohibition
                        && !super::cost_laws::prices_targeting_itself(&modification)
                    {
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

    /// The predicate that describes the `players` of `rule`, instead of a reference or a group.
    pub(super) fn described_players(rule: &RuleModification) -> Option<PredicateAST> {
        let raw = rule.params.get("players")?;
        if serde_json::from_value::<PlayerSelectorAST>(raw.clone()).is_ok() {
            return None;
        }
        serde_json::from_value(raw.clone()).ok()
    }

    /// Puts in `raw` the present number for each `value` that names the affected player of `ctx`.
    /// `false` if one can't be worked out.
    fn fix_affected(&self, ctx: &EvalContext, raw: &mut serde_json::Value) -> bool {
        match raw {
            serde_json::Value::Object(map) => map.iter_mut().all(|(key, value)| {
                if key != "value" || !names_affected(value) {
                    return self.fix_affected(ctx, value);
                }
                let number = serde_json::from_value(value.clone())
                    .ok()
                    .and_then(|v| crate::interp::eval_value(self, ctx, &v).ok());
                number.is_some_and(|n| {
                    *value = serde_json::json!({ "LITERAL": n });
                    true
                })
            }),
            serde_json::Value::Array(all) => all.iter_mut().all(|v| self.fix_affected(ctx, v)),
            _ => true,
        }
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

    /// CR 115.1. A resolved TARGETING_RULE about a group stands for one rule about each member of
    /// the group as it is now. Any other effect stays as it is.
    fn targeting_parts(&self, origin: EffectId, effect: RuleEffect) -> Vec<RuleEffect> {
        let params = &effect.modification.params;
        if effect.modification.kind != RuleKind::TargetingRule {
            return vec![effect];
        }
        // CR 702.16k. Protection from several players is one rule about each of them.
        if let Some(raw) = params.get("source_player").filter(|v| !v.is_u64()) {
            let named = match params.get("boundPlayers:source_player") {
                Some(serde_json::Value::Array(ids)) => {
                    ids.iter().filter_map(serde_json::Value::as_u64).collect()
                }
                _ => self.targeted_seats(raw, effect.controller, effect.source),
            };
            let from_each = named.into_iter().flat_map(|id| {
                let mut one = effect.clone();
                one.modification
                    .params
                    .insert("source_player".into(), id.into());
                self.targeting_parts(origin, one)
            });
            return from_each.collect();
        }
        let entry = crate::layers::RuleEntry {
            id: origin,
            players: BTreeSet::new(),
            controller: effect.controller,
            source: effect.source,
            timestamp: effect.timestamp,
            modification: effect.modification.clone(),
        };
        let (key, members): (_, Vec<u64>) = if let Some(raw) = params.get("objects") {
            let named = match params.get("bound:objects") {
                Some(serde_json::Value::Array(ids)) => {
                    ids.iter().filter_map(serde_json::Value::as_u64).collect()
                }
                Some(one) => one.as_u64().into_iter().collect(),
                None => serde_json::from_value::<ObjectSelectorAST>(raw.clone())
                    .ok()
                    .and_then(|s| select_objects(self, &Self::rule_context(&entry), &s).ok())
                    .map_or(vec![], |set| set.items.iter().map(|id| id.get()).collect()),
            };
            ("target_object", named)
        } else if let Some(raw) = params.get("target_player").filter(|v| !v.is_u64()) {
            let named = match params.get("boundPlayers:target_player") {
                Some(serde_json::Value::Array(ids)) => {
                    ids.iter().filter_map(serde_json::Value::as_u64).collect()
                }
                _ => self.targeted_seats(raw, effect.controller, effect.source),
            };
            ("target_player", named)
        } else {
            return vec![effect];
        };
        let parts = members.into_iter().map(|id| {
            let mut one = effect.clone();
            one.modification.params.remove("objects");
            one.modification.params.insert(key.into(), id.into());
            one
        });
        parts.collect()
    }

    /// The players that the selector `raw` of a TARGETING_RULE names now.
    fn targeted_seats(
        &self,
        raw: &serde_json::Value,
        controller: PlayerId,
        source: Option<ObjectId>,
    ) -> Vec<u64> {
        let Ok(selector) = serde_json::from_value::<PlayerSelectorAST>(raw.clone()) else {
            return vec![];
        };
        let seats = self.game.turn_order().iter();
        seats
            .filter(|&&p| self.matches_player(&selector, controller, source, p))
            .map(|p| p.get())
            .collect()
    }

    /// Rebuild from the layer-evaluated board at every declaration and priority window.
    /// Whether it is the turn that a resolved rule waits for: the `[player, turn]` of
    /// [`crate::effects::FROM_TURN`] name who takes it and the turn that it has to follow.
    fn turn_has_come(&self, start: &serde_json::Value) -> bool {
        let part = |i: usize| start.get(i).and_then(serde_json::Value::as_u64);
        let (Some(player), Some(after)) = (part(0), part(1)) else {
            return false;
        };
        let turn = self.game.turn();
        turn.turn_number() > after
            && turn.active_player().is_some_and(|active| {
                self.zones.players().into_iter().any(|p| {
                    p.get() == player && crate::format::paired::allied(&self.game, active, p)
                })
            })
    }
    /// The effect that counts the use of the resolved permission `entry` for one land: that of the
    /// permission to cast which the same instruction made.
    fn shared_permission(&self, entry: &crate::layers::RuleEffect) -> Option<EffectId> {
        if entry.modification.kind != RuleKind::PlayPermission {
            return None;
        }
        let mut rules = self.play.hooks.flow.post.rule_effects();
        rules.find_map(|(id, rule)| {
            let same = rule.modification.kind == RuleKind::CastPermission
                && rule.modification.params.contains_key("limit")
                && rule.source == entry.source
                && rule.timestamp == entry.timestamp
                && rule.controller == entry.controller;
            same.then_some(id)
        })
    }
    pub(super) fn live_rules(&self) -> Result<RuleSet, Interrupt> {
        self.remembering(|| self.remembered_rules(|| self.read_live_rules()))
    }

    fn read_live_rules(&self) -> Result<RuleSet, Interrupt> {
        let mut effects = self.live_player_effects()?;
        for (origin, rule) in self.play.hooks.flow.post.rule_effects() {
            // CR 601.2f. The live rule set is renumbered on every rebuild.
            // Keep the issuing effect's ID through cost lock so a one-use
            // price expires only its own registration after payment.
            let mut entry = rule.clone();
            if let Some(start) = entry.modification.params.remove(crate::effects::FROM_TURN)
                && !self.turn_has_come(&start)
            {
                continue;
            }
            // CR 101.2. The ban starts once the last allowed spell was cast.
            if let Some(fixed) = (entry.modification.params).remove(super::rules::MORE_SPELLS)
                && !self.further_spells_cast(entry.controller, &fixed)
            {
                continue;
            }
            if entry
                .modification
                .params
                .get("nextCast")
                .and_then(serde_json::Value::as_bool)
                == Some(true)
                || entry
                    .modification
                    .params
                    .contains_key(super::cost_laws::ONE_SPELL)
            {
                entry
                    .modification
                    .params
                    .insert("resolvedPriceId".into(), origin.get().into());
            }
            // CR 601.3. One cast in all: the use belongs to this effect.
            // A permission to play lands that the same instruction gave shares it.
            if matches!(
                entry.modification.kind,
                RuleKind::CastPermission | RuleKind::PlayPermission
            ) && let Some(limit) = entry.modification.params.remove("limit")
                && let Some(source) = entry.source
            {
                let origin = self.shared_permission(&entry).unwrap_or(origin);
                let key = format!("{}{}", super::play::ONE_CAST_IN_ALL, origin.get());
                if limit != 1 || self.play.used_game.contains_key(&(source, key.clone())) {
                    continue;
                }
                entry
                    .modification
                    .params
                    .insert("usageKey".into(), key.into());
            }
            for entry in self.targeting_parts(origin, entry) {
                effects
                    .register_rule(EffectId::new(effects.len() as u64), entry)
                    .map_err(|e| failure(format!("resolved rule: {e:?}")))?;
            }
        }
        let board = Board::of(self);
        let layers = self.game.effects();
        // Share the immutable scan, retaining per-object fallback for unlisted IDs.
        let ids = self.permanents.ids();
        let mut evaluated = (!layers.is_empty()).then(|| self.evaluated_permanents(&ids));
        // CR 113.6p, 114.4. Emblems and face-up supplementary cards have rules too.
        let commands: Vec<_> = self
            .zones
            .contents(crate::zones::ZoneId::Command)
            .into_iter()
            .filter(|&id| self.zones.object(id).is_some_and(|o| !o.face_down))
            .filter(|&id| {
                crate::state::ObjectWorld::base(&board, id).is_some_and(|b| {
                    b.characteristics.emblem_profile()
                        || b.characteristics.card_types.iter().any(|ty| {
                            matches!(
                                ty.as_str(),
                                "Plane" | "Phenomenon" | "Scheme" | "Persona" | "Intrigue"
                            )
                        })
                })
            })
            .collect();
        // CR 113.6b, 401.5. An ability can function while its card is the top card of a library.
        let tops: Vec<ObjectId> = (self.zones.players().into_iter())
            .filter_map(|p| {
                (self.zones.contents(crate::zones::ZoneId::Library(p)))
                    .first()
                    .copied()
            })
            .filter(|&id| {
                crate::state::ObjectWorld::base(&board, id).is_some_and(|b| {
                    super::open_zones::works_in_library(&b.characteristics.abilities)
                })
            })
            .collect();
        for id in ids.into_iter().chain(commands).chain(tops.iter().copied()) {
            let permanent = self.permanents.get(id);
            if permanent.is_some_and(|p| p.status().phased_out) {
                continue;
            }
            let Some(card) = evaluated
                .as_mut()
                .and_then(|m| m.remove(&id))
                .or_else(|| board.live_value(id))
            else {
                continue;
            };
            let on_library = tops.contains(&id);
            let owner = self
                .zones
                .object(id)
                .filter(|_| on_library)
                .map(|o| o.owner);
            let Some(controller) = card.controller.or(owner) else {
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
                // A supplementary card's ability that names no zone functions in this one.
                let zone = if on_library {
                    Zone::Library
                } else if permanent.is_some()
                    || matches!(ability, AbilityAST::Static(s) if s.base.functions_in.is_none())
                {
                    Zone::Battlefield
                } else {
                    Zone::Command
                };
                let rules = self.functioning_rules(ability, id, controller, zone);
                // CR 702.11, 702.16, 702.18: bind the protected object
                // and expand the current player set into concrete caster ids.
                let mut bound = Vec::new();
                let mut described_for: Vec<(PlayerId, RuleModification)> = Vec::new();
                for mut m in rules {
                    // CR 611.3a. Only as long as the top card of the library is such a card.
                    if m.params.contains_key(super::open_zones::TOP_CARD) {
                        if !self.top_card_meets(&m, controller, id) {
                            continue;
                        }
                        m.params.remove(super::open_zones::TOP_CARD);
                    }
                    // CR 118.9a, 400.7. A single-use alternative is a
                    // payment route, independent of zone permissions.
                    if m.kind == RuleKind::AltCostGrant {
                        if m.params.contains_key("usageKey") {
                            continue;
                        }
                        if let Some(limit) = m.params.remove("oncePerTurn") {
                            if !matches!(limit.as_str(), Some("EACH" | "YOURS"))
                                || (limit == "YOURS"
                                    && !crate::interp::InterpEnv::is_active(self, controller))
                            {
                                continue;
                            }
                            let key =
                                format!("turn.accepted.price.{}.grant", ability.base().ability_id);
                            if self.play.used_turn.contains_key(&(id, key.clone())) {
                                continue;
                            }
                            m.params.insert("usageKey".into(), key.into());
                        }
                    }
                    // CR 601.3, 400.7. The same, once each turn for a free cast from exile.
                    if m.kind == RuleKind::CastPermission && m.params.contains_key("oncePerTurn") {
                        if super::play::free_exile_fault(&m).is_some() {
                            continue;
                        }
                        m.params.remove("oncePerTurn");
                        let key = format!("turn.accepted.cast.{}.grant", ability.base().ability_id);
                        if self.play.used_turn.contains_key(&(id, key.clone())) {
                            continue;
                        }
                        m.params.insert("usageKey".into(), key.into());
                    }
                    // CR 305.1, 601.3. One card each turn: a permission to cast in the same ability
                    // has the same key, so either of them uses up both.
                    if m.kind == RuleKind::PlayPermission
                        && (m.params.contains_key("oncePerTurn")
                            || m.params.contains_key("onceOnYourTurn"))
                    {
                        let own = m.params.contains_key("onceOnYourTurn");
                        if super::play::free_exile_fault(&m).is_some()
                            || super::play::follow_up_fault(&m).is_some()
                            || own && !crate::interp::InterpEnv::is_active(self, controller)
                        {
                            continue;
                        }
                        m.params.remove("oncePerTurn");
                        m.params.remove("onceOnYourTurn");
                        let key = format!("turn.accepted.cast.{}.grant", ability.base().ability_id);
                        if self.play.used_turn.contains_key(&(id, key.clone())) {
                            continue;
                        }
                        m.params.insert("usageKey".into(), key.into());
                    }
                    // CR 601.3, 400.7. The grant belongs to this ability
                    // on this permanent, independently of the chosen card.
                    if m.kind == RuleKind::CastPermission && m.params.contains_key("onceOnYourTurn")
                    {
                        if m.params.remove("onceOnYourTurn") != Some(true.into())
                            || !crate::interp::InterpEnv::is_active(self, controller)
                            || !matches!(
                                (
                                    m.params.get("zone").and_then(serde_json::Value::as_str),
                                    m.params.get("onlyMode")
                                ),
                                (Some("GRAVEYARD"), None)
                                    | (
                                        Some("HAND" | "LIBRARY" | "EXILE"),
                                        Some(serde_json::Value::String(_))
                                    )
                            )
                            || m.params
                                .get("onlyMode")
                                .is_some_and(|m| m != "WITHOUT_PAYING")
                        {
                            continue;
                        }
                        let key = format!("turn.accepted.cast.{}.grant", ability.base().ability_id);
                        if self.play.used_turn.contains_key(&(id, key.clone())) {
                            continue;
                        }
                        m.params.insert("usageKey".into(), key.into());
                    }
                    // CR 305.1, 601.3. The same for a land. A land and a spell that one ability
                    // allows count together.
                    if m.kind == RuleKind::PlayPermission && m.params.contains_key("onceOnYourTurn")
                    {
                        let zone = m.params.get("zone").and_then(serde_json::Value::as_str);
                        let counted = matches!(zone, Some("GRAVEYARD" | "EXILE" | "LIBRARY"));
                        if m.params.remove("onceOnYourTurn") != Some(true.into())
                            || !crate::interp::InterpEnv::is_active(self, controller)
                            || !counted
                        {
                            continue;
                        }
                        let key = format!("turn.accepted.cast.{}.grant", ability.base().ability_id);
                        if self.play.used_turn.contains_key(&(id, key.clone())) {
                            continue;
                        }
                        m.params.insert("usageKey".into(), key.into());
                    }
                    // CR 702.9b. Only reach's interaction with the flying keyword
                    // changes. Independent restrictions still apply.
                    if m.kind == RuleKind::Evasion
                        && matches!(ability, AbilityAST::Keyword(k) if k.keyword == "FLYING")
                    {
                        m.params.insert("flying".into(), true.into());
                    }
                    // CR 702.28b. Only the attacker's shadow evasion may
                    // be ignored, never the blocker's separate restriction.
                    if m.kind == RuleKind::Evasion
                        && matches!(ability, AbilityAST::Keyword(k) if k.keyword == "SHADOW")
                    {
                        m.params.insert("shadow".into(), true.into());
                    }
                    // CR 702.14a–d. A single-subtype walk can be ignored
                    // independently of other restrictions on the same attacker.
                    if m.kind == RuleKind::Evasion
                        && let AbilityAST::Keyword(k) = ability
                        && k.keyword == "LANDWALK"
                    {
                        let marker = crate::keywords::single_walk(k).unwrap_or("COMPOUND");
                        m.params.insert("landwalk".into(), marker.into());
                    }
                    // CR 508.1h, 509.1d. Price the mandatory attack or
                    // block when constructing the rules for this declaration.
                    if matches!(m.kind, RuleKind::AttackCost | RuleKind::BlockCost)
                        && m.cost.is_none()
                        // A price about each attacker is worked out for each of them.
                        && !m.params.get("genericAmount").is_some_and(asks_affected)
                        && let Some(raw) = m.params.remove("genericAmount")
                    {
                        let expr = serde_json::from_value(raw)
                            .map_err(|e| failure(format!("combat price: {e}")))?;
                        let n = crate::interp::eval_value(
                            self,
                            &self.linked_context(controller, id),
                            &expr,
                        )
                        .map_err(|e| failure(format!("combat price: {e}")))?;
                        if n <= 0 {
                            continue;
                        }
                        let mana = fineprint_dsl::mana::ManaCostDSL::parse(&format!("{{{n}}}"))
                            .map_err(|e| failure(format!("combat price: {e}")))?;
                        m.cost = Some(vec![CostAST::PayMana { mana }]);
                    }
                    // CR 402.2. The number is worked out again whenever the rules are read.
                    if matches!(m.kind, RuleKind::MaxHandSize | RuleKind::BlockCapacity)
                        && self
                            .fix_hand_size(&self.linked_context(controller, id), &mut m)
                            .is_err()
                    {
                        continue;
                    }
                    // CR 607.2a, 607.3. Only public incarnations still
                    // in exile supply names. Do not store the names.
                    if let Some(link) = m.params.remove("ofLinkedName") {
                        use crate::layers::statics::StaticFacts;
                        use fineprint_dsl::expr::{PredicateAST, WordRef};
                        let Some(link) = link.as_str() else {
                            continue;
                        };
                        if m.kind != RuleKind::Prohibition
                            || !ability
                                .base()
                                .link_ids
                                .as_ref()
                                .is_some_and(|links| links.iter().any(|l| l == link))
                        {
                            continue;
                        }
                        let names = self
                            .linked_exiles(id, link)
                            .into_iter()
                            .filter_map(|object| board.live_value(object))
                            .flat_map(|view| view.characteristics.names)
                            .collect::<std::collections::BTreeSet<_>>();
                        if names.is_empty() {
                            continue;
                        }
                        let test = PredicateAST::Or(
                            names
                                .into_iter()
                                .map(|name| PredicateAST::HasName {
                                    value: WordRef::Name(name),
                                })
                                .collect(),
                        );
                        let Some(raw) = m.params.get_mut("objects") else {
                            continue;
                        };
                        let Ok(ObjectSelectorAST::Filter(mut f)) =
                            serde_json::from_value(raw.clone())
                        else {
                            continue;
                        };
                        f.predicate = Some(Box::new(match f.predicate.take() {
                            Some(base) => PredicateAST::And(vec![*base, test]),
                            None => test,
                        }));
                        *raw = serde_json::json!(ObjectSelectorAST::Filter(f));
                    }
                    // CR 607.2d. Bind the choice to this incarnation.
                    // The proposed action must satisfy every printed filter.
                    if matches!(
                        m.kind,
                        RuleKind::CostIncrease
                            | RuleKind::CostReduction
                            | RuleKind::TriggerRule
                            | RuleKind::Prohibition
                    ) && let Some(key) = m.params.remove("ofChoice")
                    {
                        use crate::memory::ChoiceValue;
                        use fineprint_dsl::expr::{PredicateAST, WordRef};
                        let Some(key) = key.as_str() else {
                            continue;
                        };
                        if self.is_face_down(id) {
                            continue;
                        }
                        let chosen = match (key, self.memories.get(id).and_then(|m| m.choice(key)))
                        {
                            ("chosenType", Some(choice)) => {
                                let Some(of_type) = choice.of_chosen_type() else {
                                    continue;
                                };
                                of_type
                            }
                            ("chosenName" | "chosenName2", Some(ChoiceValue::CardName(name))) => {
                                PredicateAST::HasName {
                                    value: WordRef::Name(name.clone()),
                                }
                            }
                            _ => continue,
                        };
                        let Some(raw) = m.params.get_mut("objects") else {
                            continue;
                        };
                        let Ok(ObjectSelectorAST::Filter(mut f)) =
                            serde_json::from_value(raw.clone())
                        else {
                            continue;
                        };
                        f.predicate = Some(Box::new(match f.predicate.take() {
                            Some(base) => PredicateAST::And(vec![*base, chosen]),
                            None => chosen,
                        }));
                        *raw = serde_json::json!(ObjectSelectorAST::Filter(f));
                    }
                    // CR 702.16n. This affects attachment legality alone.
                    // Verify the instance against the actual live grant.
                    if m.kind == RuleKind::SbaRule
                        && let AbilityAST::Keyword(k) = ability
                        && k.keyword == "PROTECTION"
                        && let Some(origin) = k
                            .base
                            .ability_id
                            .strip_prefix("grant.keepAura.")
                            .and_then(|s| s.parse::<u64>().ok())
                            .map(ObjectId::new)
                        && self.permanents.attached_to(origin)
                            == Some(crate::permanent::AttachTarget::Permanent(id))
                        && self.game.effects().iter().any(|(_, effect)| {
                            effect.source == Some(origin)
                                && matches!(
                                    &effect.modification,
                                    crate::layers::LayerModification::AddAbility(a) if a == ability
                                )
                        })
                    {
                        m.params
                            .insert("keepGrantingAura".into(), origin.get().into());
                    }
                    if m.kind == RuleKind::TargetingRule {
                        // CR 702.16a. "From the chosen card name": the name that the source keeps.
                        let named = serde_json::json!({"pred":"HAS_NAME",
                            "value":{"textToken":"chosenName"}});
                        let quality = m.params.get("quality").and_then(|q| q.as_str());
                        if quality.is_some_and(|q| {
                            serde_json::from_str::<serde_json::Value>(q).is_ok_and(|q| q == named)
                        }) {
                            let kept = self.memories.get(id).and_then(|w| w.choice("chosenName"));
                            let Some(crate::memory::ChoiceValue::CardName(name)) = kept else {
                                continue;
                            };
                            let quality =
                                serde_json::json!({"pred":"HAS_NAME","value":{"name":name}});
                            m.params
                                .insert("quality".into(), quality.to_string().into());
                        }
                        // CR 115.1. Expand the affected group or attachment
                        // on this view, before the target is rechecked.
                        if let Some(raw) = m.params.remove("objects") {
                            if let Ok(selector) = serde_json::from_value::<ObjectSelectorAST>(raw)
                                && let Ok(found) = select_objects(
                                    self,
                                    &self.linked_context(controller, id),
                                    &selector,
                                )
                            {
                                for object in found.items {
                                    let mut single = m.clone();
                                    single
                                        .params
                                        .insert("target_object".into(), object.get().into());
                                    bound.push(single);
                                }
                            }
                            continue;
                        }
                        if m.params
                            .get("target_player")
                            .is_some_and(|raw| raw.get("ref").is_some_and(|r| r == "CONTROLLER"))
                        {
                            m.params
                                .insert("target_player".into(), controller.get().into());
                        }
                        if let Some(raw) = m.params.get("target_player").filter(|v| !v.is_u64()) {
                            for seat in self.targeted_seats(raw, controller, Some(id)) {
                                let mut single = m.clone();
                                single.params.insert("target_player".into(), seat.into());
                                bound.push(single);
                            }
                            continue;
                        }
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
                    if m.kind == RuleKind::Prohibition
                        && m.params.get("objects").is_some_and(names_affected)
                    {
                        // A number about the player that the rule is applied to.
                        let Some(selector) = m.params.get("players").and_then(|raw| {
                            serde_json::from_value::<PlayerSelectorAST>(raw.clone()).ok()
                        }) else {
                            continue;
                        };
                        for &p in self.game.turn_order() {
                            if self.matches_player(&selector, controller, Some(id), p) {
                                let mut ctx = self.linked_context(controller, id);
                                ctx.bindings.insert(
                                    crate::interp::AFFECTED_PLAYER.into(),
                                    vec![crate::interp::Referent::Player(p)],
                                );
                                let mut single = m.clone();
                                let sound = single
                                    .params
                                    .get_mut("objects")
                                    .is_some_and(|raw| self.fix_affected(&ctx, raw));
                                if sound {
                                    described_for.push((p, single));
                                }
                            }
                        }
                        continue;
                    }
                    bound.push(m);
                }
                let own = described_for.drain(..).map(|(p, m)| (Some(p), m));
                let bound: Vec<_> = bound.into_iter().map(|m| (None, m)).chain(own).collect();
                for (only, modification) in bound {
                    // CR 611.3a. Players described by a predicate, tested again on every view.
                    let described = matches!(
                        modification.kind,
                        RuleKind::Prohibition | RuleKind::AttackRestriction
                    )
                    .then(|| Self::described_players(&modification))
                    .flatten();
                    let players = if let Some(test) = described {
                        let ctx = self.linked_context(controller, id);
                        let fits = |p: &PlayerId| {
                            crate::interp::eval_predicate_player(self, &ctx, &test, *p) == Ok(true)
                        };
                        PlayerAffected::Fixed(
                            self.game
                                .turn_order()
                                .iter()
                                .copied()
                                .filter(fits)
                                .collect(),
                        )
                    } else if let Some(raw) = modification.params.get("players") {
                        let Ok(selector) = serde_json::from_value::<PlayerSelectorAST>(raw.clone())
                        else {
                            continue;
                        };
                        if modification.kind == RuleKind::Prohibition
                            && matches!(
                                modification.params.get("action").and_then(|v| v.as_str()),
                                Some("CAST" | "ACTIVATE")
                            )
                            && let Some(phase) = modification.params.get("duringCombat")
                            && (phase != true
                                || self.events.phase() != Some(crate::events::Phase::Combat))
                        {
                            continue;
                        }
                        if modification.kind == RuleKind::Prohibition
                            && modification
                                .params
                                .get("action")
                                .is_some_and(|v| v == "CAST")
                        {
                            use crate::events::{HistoryQuery, HistoryScope, HistoryStat};
                            if let Some(raw) = modification.params.get("maxSpellsPerTurn") {
                                let Some(limit) = raw.as_u64() else { continue };
                                // With `objects` only the spells that match it count.
                                let matching = match modification.params.get("objects") {
                                    None => None,
                                    Some(raw) => match serde_json::from_value(raw.clone()) {
                                        Ok(ObjectSelectorAST::Filter(f)) => Some(f),
                                        _ => continue,
                                    },
                                };
                                let cast = |p: PlayerId| match &matching {
                                    Some(f) => {
                                        let ctx = self.linked_context(controller, id);
                                        self.play
                                            .cast
                                            .iter()
                                            .filter(|(caster, spell)| {
                                                *caster == p
                                                    && f.predicate.as_deref().is_none_or(|test| {
                                                        crate::interp::eval_predicate_object(
                                                            self, &ctx, test, spell,
                                                        ) == Ok(true)
                                                    })
                                            })
                                            .count() as u64
                                    }
                                    None => self.events.history().query(&HistoryQuery {
                                        stat: HistoryStat::SpellsCast,
                                        player: Some(p),
                                        scope: HistoryScope::Turn(self.game.turn().turn_number()),
                                    }) as u64,
                                };
                                let reached = self
                                    .game
                                    .turn_order()
                                    .iter()
                                    .copied()
                                    .filter(|&p| {
                                        self.matches_player(&selector, controller, Some(id), p)
                                            && cast(p) >= limit
                                    })
                                    .collect();
                                PlayerAffected::Fixed(reached)
                            } else {
                                PlayerAffected::Selector(selector)
                            }
                        } else {
                            PlayerAffected::Selector(selector)
                        }
                    } else {
                        self.unnamed_rule_players(modification.kind, controller)
                    };
                    let players = match only {
                        Some(p) => PlayerAffected::Fixed([p].into()),
                        None => players,
                    };
                    // CR 116.2d. A player who paid for it ignores the ability this turn.
                    let (mut players, mut modification) = (players, modification);
                    if modification
                        .params
                        .contains_key(super::specials::IGNORE_COST)
                    {
                        let key = format!("turn.ignored.{}", ability.base().ability_id);
                        let affected = |p: &PlayerId| match &players {
                            PlayerAffected::Fixed(all) => all.contains(p),
                            PlayerAffected::Selector(sel) => {
                                self.matches_player(sel, controller, Some(id), *p)
                            }
                        };
                        let ignores = |p: &PlayerId| {
                            let key = super::specials::ignored_by(&key, *p);
                            self.play.used_turn.contains_key(&(id, key))
                        };
                        players = PlayerAffected::Fixed(
                            self.game
                                .turn_order()
                                .iter()
                                .copied()
                                .filter(|p| affected(p) && !ignores(p))
                                .collect(),
                        );
                        modification
                            .params
                            .insert(super::specials::IGNORED_KEY.into(), key.into());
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

    /// CR 701.15b-d. A second goad by the same player creates no new
    /// designation, including while that player's static effect is live.
    pub(super) fn live_goaders(&self, id: ObjectId) -> BTreeSet<PlayerId> {
        let mut players = crate::combat::AttackHost::goaded_by(self, id);
        if let Ok(rules) = self.live_rules() {
            for entry in rules.entries(RuleKind::AttackRequirement) {
                if entry
                    .modification
                    .params
                    .get("goaded")
                    .and_then(|v| v.as_bool())
                    == Some(true)
                    && self.combat_selects(entry, "attackers", id)
                {
                    players.insert(entry.controller);
                }
            }
        }
        players
    }

    /// CR 502.3, 805.4. A shared untap step is processed once per
    /// active member. Add the other team's objects only to its first
    /// batch so replacement effects cannot apply twice to one untap.
    pub(super) fn untaps_on_other_step(
        &self,
        rules: &RuleSet,
        active: PlayerId,
        controller: PlayerId,
        id: ObjectId,
    ) -> bool {
        use crate::format::paired;
        paired::primary(&self.game, active) == active
            && !paired::allied(&self.game, active, controller)
            && !self.banned_for(rules, "UNTAP", id)
            && rules.entries(RuleKind::UntapRule).iter().any(|entry| {
                let params = &entry.modification.params;
                entry.controller == controller
                    && entry.applies_to(active)
                    && params.get("untaps").and_then(|v| v.as_bool()) == Some(true)
                    && params.get("during").and_then(|v| v.as_str()) == Some("OTHER")
                    && self.combat_selects(entry, "objects", id)
            })
    }

    /// CR 502.3, 614.1a. The counters that leave the permanent `id` in its controller's untap step,
    /// if a rule puts this in the place of its untapping.
    pub(super) fn counters_instead_of_untap(
        &self,
        rules: &RuleSet,
        active: PlayerId,
        id: ObjectId,
    ) -> Vec<GameEvent> {
        if self.live_controller(id) != Some(active) {
            return vec![];
        }
        for entry in rules.applying(RuleKind::UntapRule, active) {
            let kind = (entry.modification.params)
                .get("insteadRemoveCounters")
                .and_then(|v| v.as_str());
            if let Some(kind) = kind
                && self.combat_selects(entry, "objects", id)
                && self.events.markers().counter(id, kind) > 0
            {
                return vec![GameEvent::RemoveCounters {
                    target: crate::events::CounterTarget::Object(id),
                    kind: kind.to_owned(),
                    amount: self.events.markers().counter(id, kind),
                }];
            }
        }
        vec![]
    }

    /// CR 502.3. This restriction is on the turn-based action only. The
    /// selector is live, so it follows the attachment and current controller.
    pub(super) fn can_untap_in_step(&self, rules: &RuleSet, id: ObjectId) -> bool {
        let player = self.live_controller(id);
        !self.banned_for(rules, "UNTAP", id)
            && !rules.entries(RuleKind::UntapRule).iter().any(|entry| {
                player.is_none_or(|p| entry.applies_to(p))
                    && entry
                        .modification
                        .params
                        .get("untaps")
                        .and_then(|v| v.as_bool())
                        == Some(false)
                    && self.combat_selects(entry, "objects", id)
            })
    }

    // CR 502.3. The active player has already declined any optional
    // untaps. Choose among competing permanents before executing any
    // event. An artifact creature can consume both applicable limits.
    pub(super) fn limit_untaps(
        &mut self,
        active: PlayerId,
        permanents: &[ObjectId],
        choices: &mut ChoiceContext<'_>,
    ) -> Result<Vec<ObjectId>, Interrupt> {
        let rules = self.live_rules()?;
        let mut permanents = permanents.to_vec();
        for rule in rules.applying(RuleKind::UntapRule, active) {
            let Some(types) = chosen_card_types(&rule.modification) else {
                continue;
            };
            if let (false, Some(source)) = (permanents.is_empty(), rule.source) {
                let chosen =
                    super::replacement::text(choices, active, source, "ANCHOR_WORD", types)?;
                permanents.retain(|&id| {
                    self.live_controller(id) != Some(active)
                        || self
                            .combat_object(id)
                            .is_some_and(|o| o.characteristics.card_types.contains(&chosen))
                });
            }
        }
        let permanents = permanents.as_slice();
        let mut limits = Vec::new();
        for rule in rules.applying(RuleKind::UntapRule, active) {
            let Some(max) = rule
                .modification
                .params
                .get("maximum")
                .and_then(|n| n.as_u64())
            else {
                continue;
            };
            let group: BTreeSet<_> = permanents
                .iter()
                .copied()
                .filter(|&id| {
                    self.live_controller(id) == Some(active)
                        && self.combat_selects(rule, "objects", id)
                })
                .collect();
            if max < group.len() as u64 {
                limits.push((group, max));
            }
        }
        if limits.is_empty() {
            return Ok(permanents.to_vec());
        }
        let mut remaining: BTreeSet<_> = permanents.iter().copied().collect();
        let mut selected = BTreeSet::new();
        loop {
            for (group, n) in &limits {
                if *n == 0 {
                    remaining.retain(|id| !group.contains(id));
                }
            }
            limits
                .retain(|(group, n)| *n > 0 && group.intersection(&remaining).count() as u64 > *n);
            if limits.is_empty() {
                selected.extend(remaining);
                return Ok(selected.into_iter().collect());
            }
            let candidates: Vec<_> = remaining
                .iter()
                .copied()
                .filter(|id| limits.iter().any(|(g, _)| g.contains(id)))
                .collect();
            let count = if limits.len() == 1 { limits[0].1 } else { 1 };
            let request_id = choices.next_request_id();
            crate::turn::HeartbeatHost::before_decision(self, request_id.get());
            let req = PendingChoiceRequest {
                request_id,
                chooser: active,
                choice_type: ChoiceType::ChooseUntapSet,
                reason: ChoiceReason {
                    cr: "CR 502.3".into(),
                    source: None,
                },
                min: count,
                max: count,
                hidden: false,
                reveal_to: vec![],
                default_on_timeout: ChoiceResponse::SubmitSet {
                    objects: candidates[..count as usize].to_vec(),
                },
                options: ChoiceOptions::Validator(ValidatorContract {
                    min: count,
                    max: count,
                    rule: ValidatorRule::Subset {
                        candidates: candidates.clone(),
                    },
                }),
                payload: ChoicePayload::ChooseUntapSet {
                    permanents: candidates,
                },
            };
            let answer = choices.ask(req.clone())?;
            req.validate(&answer).map_err(failure)?;
            let ChoiceResponse::SubmitSet { objects } = answer else {
                return Err(failure("expected a set to untap".into()));
            };
            for id in objects {
                selected.insert(id);
                remaining.remove(&id);
                for (group, n) in &mut limits {
                    if group.contains(&id) {
                        *n -= 1;
                    }
                }
            }
        }
    }

    // CR 502.3. Determine optional untaps only after removing prohibitions.
    pub(super) fn may_skip_untap(&self, rules: &RuleSet, id: ObjectId) -> bool {
        let player = self.live_controller(id);
        rules.entries(RuleKind::UntapRule).iter().any(|entry| {
            player.is_none_or(|p| entry.applies_to(p))
                && entry
                    .modification
                    .params
                    .get("optional")
                    .is_some_and(|value| value == true)
                && self.combat_selects(entry, "objects", id)
        })
    }

    // CR 508.5. The player is relative to the proposed or declared target.
    // Evaluating on the rule source would bind the wrong player on an Aura.
    fn defender_matches(
        &self,
        entry: &RuleEntry,
        predicate: &serde_json::Value,
        defender: PlayerId,
    ) -> bool {
        serde_json::from_value(predicate.clone()).is_ok_and(|condition| {
            // CR 508.1b, 508.1c. This can run before the attack is
            // declared. Use the proposed target's defender, never a
            // stale defending player from another attack or combat.
            let mut ctx = Self::rule_context(entry);
            ctx.that_player = Some(defender);
            crate::interp::eval_predicate_player(self, &ctx, &condition, defender) == Ok(true)
        })
    }

    pub(super) fn combat_selects(&self, entry: &RuleEntry, key: &str, id: ObjectId) -> bool {
        self.combat_selects_in(&Self::rule_context(entry), entry, key, id)
    }

    fn combat_selects_in(
        &self,
        ctx: &EvalContext,
        entry: &RuleEntry,
        key: &str,
        id: ObjectId,
    ) -> bool {
        if key == "attachments"
            && entry.modification.kind == RuleKind::SbaRule
            && entry
                .modification
                .params
                .get("keepGrantingAura")
                .and_then(serde_json::Value::as_u64)
                == Some(id.get())
        {
            return false;
        }
        // CR 702.16n. The protection doesn't remove what is already attached.
        if key == "attachments"
            && entry.modification.params.contains_key("keepAttached")
            && entry.source.is_some()
            && self.permanents.attached_to(id)
                == entry.source.map(crate::permanent::AttachTarget::Permanent)
            && self.combat_selects(entry, "keepAttached", id)
        {
            return false;
        }
        if let Some(named) = Self::names_bound(entry, key, id) {
            return named;
        }
        let Some(raw) = entry.modification.params.get(key) else {
            return false;
        };
        let Ok(selector) = serde_json::from_value::<ObjectSelectorAST>(raw.clone()) else {
            return false;
        };
        select_objects(self, ctx, &selector).is_ok_and(|r| r.items.contains(&id))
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
        let mut ctx = ctx.clone();
        (ctx.bindings).insert(crate::interp::AS_SOURCE.into(), vec![]);
        select_filtered(self, &ctx, &filter, departed.as_ref()).is_ok_and(|r| r.items.contains(&id))
    }

    /// CR 615.1a, 615.2, 615.10. Recompute printed prevention against
    /// this batch. Its per-event amount is independent of any shield
    /// already created by resolving another spell or ability.
    pub(super) fn printed_damage_replacements(
        &mut self,
        ctx: &EvalContext,
        abilities: &[AbilityAST],
        damage_sources: &BTreeSet<ObjectId>,
        registry: &mut crate::replacement::ReplacementRegistry,
        next: &mut u64,
        registered: &mut Vec<EffectId>,
    ) -> Result<(), Interrupt> {
        use crate::interp::InterpEnv;
        use crate::replacement::{Action, BusEventKind, EventMatcher, ReplacementEffect};
        use fineprint_dsl::ability::{FilterValue, ReplacementOp};
        let Some(id) = ctx.source else { return Ok(()) };
        'ability: for a in abilities {
            let AbilityAST::Replacement(rule) = a else {
                continue;
            };
            use crate::replacement::{AmountOp, Modification};
            let mut change = None;
            let mut raised = None;
            let mut instead = false;
            let mut measured = None;
            let consequence = super::damage_rules::consequence(rule, ctx);
            let (amount, then) = if let Some(consequence) = &consequence {
                use crate::replacement::Consequence;
                let mut amount = None;
                match consequence {
                    Consequence::HealEarlier => {
                        change = Some(Modification::Amount(AmountOp::Add(0)));
                    }
                    Consequence::Perform {
                        ability,
                        instead: takes_place,
                        ..
                    } => {
                        // CR 614.5. What it does itself doesn't meet it again.
                        if self
                            .play
                            .hooks
                            .replacing
                            .iter()
                            .any(|(source, name)| *source == id && name == ability)
                        {
                            continue;
                        }
                        instead = *takes_place;
                        if let Some(ReplacementOp::Prevent { amount: n }) =
                            rule.replace_with.first()
                        {
                            amount = n.as_ref();
                        }
                    }
                }
                (amount, Vec::new())
            } else if let [ReplacementOp::ChangeAmount { add }] = rule.replace_with.as_slice() {
                match crate::interp::eval_value(self, ctx, add) {
                    Ok(n) => change = Some(Modification::Amount(AmountOp::Add(n))),
                    Err(e) => {
                        self.damage_fault(id, &rule.base.ability_id, &format!("amount: {e:?}"));
                        continue;
                    }
                }
                (None, Vec::new())
            } else if let Some((replace, result)) =
                super::prevention::measured_result(rule, ctx.controller)
            {
                instead = replace;
                measured = Some(result);
                (None, Vec::new())
            } else if let [ReplacementOp::ModifyEvent { set }] = rule.replace_with.as_slice()
                && set.len() == 1
            {
                change = Some(match set.first_key_value().map(|(k, v)| (k.as_str(), v)) {
                    Some(("add", FilterValue::Int(n))) => Modification::Amount(AmountOp::Add(*n)),
                    Some(("multiply", FilterValue::Int(n))) if *n >= 0 => {
                        Modification::Amount(AmountOp::Mul(*n))
                    }
                    Some(("amount", FilterValue::Int(n))) if *n >= 0 => {
                        Modification::Amount(AmountOp::Set(*n))
                    }
                    Some(("half", FilterValue::Name(rounded))) => {
                        Modification::Amount(AmountOp::Half(rounded == "UP"))
                    }
                    // CR 614.1a. Less damage than the power of this object becomes that much.
                    Some(("raiseTo", FilterValue::Name(_))) => {
                        let Some(power) = self.object(id).and_then(|o| o.power) else {
                            continue;
                        };
                        raised = Some(power);
                        Modification::Amount(AmountOp::Set(power))
                    }
                    Some(("recipient", FilterValue::Predicate(named))) => {
                        let Some(target) = self.redirected_to(ctx, named) else {
                            continue;
                        };
                        Modification::SetDamageTarget(target)
                    }
                    Some(("recipient", FilterValue::Name(recipient))) => {
                        // CR 614.9. Freeze this batch's destination before
                        // entering the replacement bus. Never consult LKI.
                        let target = match recipient.as_str() {
                            "SELF" => DamageTarget::Object(id),
                            "CONTROLLER" if !self.has_lost(ctx.controller) => {
                                DamageTarget::Player(ctx.controller)
                            }
                            "EQUIPPED" | "ENCHANTED" => {
                                let Some(crate::interp::Referent::Object(host)) =
                                    self.attached_to(id)
                                else {
                                    continue;
                                };
                                if !self
                                    .live_controller(host)
                                    .is_some_and(|p| self.influence(ctx.controller, p))
                                {
                                    continue;
                                }
                                DamageTarget::Object(host)
                            }
                            _ => continue,
                        };
                        Modification::SetDamageTarget(target)
                    }
                    _ => continue,
                });
                (None, Vec::new())
            } else if let [ReplacementOp::Prevent { amount }] = rule.replace_with.as_slice() {
                (amount.as_ref(), Vec::new())
            } else if let Some(kind) = super::replacement::prevention_counter(rule) {
                (
                    None,
                    vec![GameEvent::RemoveCounters {
                        target: CounterTarget::Object(id),
                        kind: kind.to_owned(),
                        amount: 1,
                    }],
                )
            } else {
                continue;
            };
            if rule.matcher.event != EventKind::DamageDealt
                || super::replacement::has_limited_uses(rule)
                || rule.optional == Some(true) && !super::replacement::may_prevent(rule)
                || rule
                    .base
                    .functions_in
                    .as_ref()
                    .is_some_and(|zs| !zs.contains(&Zone::Battlefield))
                || rule.base.condition.as_ref().is_some_and(|predicate| {
                    !self.object(id).is_some_and(|subject| {
                        crate::interp::eval_predicate_object(self, ctx, predicate, &subject)
                            .unwrap_or(false)
                    })
                })
            {
                continue;
            }
            let fault = |why: &str| {
                crate::choice::DefinitionError::new(why)
                    .of_ability(&rule.base.ability_id)
                    .of_object(Some(id))
            };
            let mut matcher = EventMatcher::new(BusEventKind::Damage);
            matcher.amount_below = raised;
            let mut sources = None;
            let mut related = None;
            let mut caused = false;
            let mut leave = None;
            let mut half = None;
            let source_zone = rule
                .matcher
                .filters
                .as_ref()
                .and_then(|filters| filters.get("sourceZone"));

            for (key, value) in rule.matcher.filters.iter().flatten() {
                match (key.as_str(), value) {
                    (_, FilterValue::Any) => (),
                    ("combat", FilterValue::Bool(flag)) => matcher.combat = Some(*flag),
                    ("leaveDamage", FilterValue::Int(n))
                        if *n > 0 && amount.is_none() && change.is_none() =>
                    {
                        leave = Some(*n);
                    }
                    ("leaveHalf", FilterValue::Name(rounded))
                        if amount.is_none() && change.is_none() =>
                    {
                        half = Some(rounded == "UP");
                    }
                    ("amountBelow", FilterValue::Int(n)) if *n > 0 => {
                        matcher.amount_below = Some(*n)
                    }
                    ("amountAtLeast", FilterValue::Int(n)) if *n > 0 => {
                        matcher.amount_at_least = Some(*n)
                    }
                    (SOURCE_OF_RECIPIENT, FilterValue::Predicate(p)) => related = Some(p),
                    (CAUSE_TARGETS_RECIPIENT, FilterValue::Bool(true)) => caused = true,
                    ("sourceZone", FilterValue::Zone(Zone::Stack | Zone::Battlefield))
                        if rule.matcher.filters.as_ref().is_some_and(|f| {
                            matches!(f.get("source"), Some(FilterValue::Predicate(_)))
                        }) => {}
                    ("source", FilterValue::Predicate(_)) | ("ofChoice", FilterValue::Name(_)) => {
                        use crate::memory::ChoiceValue;
                        use fineprint_dsl::expr::{PredicateAST, WordRef};
                        let chosen;
                        let predicate = match value {
                            FilterValue::Predicate(p) => p,
                            FilterValue::Name(key) => {
                                chosen = match (
                                    key.as_str(),
                                    self.memories.get(id).and_then(|m| m.choice(key)),
                                ) {
                                    ("chosenName", Some(ChoiceValue::CardName(name))) => {
                                        PredicateAST::HasName {
                                            value: WordRef::Name(name.clone()),
                                        }
                                    }
                                    ("chosenType", Some(choice)) => {
                                        let Some(of_type) = choice.of_chosen_type() else {
                                            continue 'ability;
                                        };
                                        of_type
                                    }
                                    ("chosenColor", Some(ChoiceValue::Color(color))) => {
                                        PredicateAST::HasColor {
                                            value: WordRef::Name(color.clone()),
                                        }
                                    }
                                    _ => continue 'ability,
                                };
                                &chosen
                            }
                            _ => continue 'ability,
                        };
                        let selected = damage_sources
                            .iter()
                            .copied()
                            .filter(|&source| {
                                self.object(source)
                                    .or_else(|| self.lki(source))
                                    .map(|view| self.as_damage_source(view))
                                    .is_some_and(|view| {
                                        !matches!(source_zone,Some(FilterValue::Zone(zone)) if *zone!=view.zone) &&
                                        crate::interp::eval_predicate_object(
                                            self, ctx, predicate, &view,
                                        )
                                        .unwrap_or(false)
                                    })
                            })
                            .collect::<BTreeSet<_>>();
                        sources = Some(match sources {
                            Some(previous) => selected.intersection(&previous).copied().collect(),
                            None => selected,
                        });
                    }
                    _ => {
                        self.report_definition(&fault(&format!(
                            "unsupported prevention filter {key}"
                        )));
                        continue 'ability;
                    }
                }
            }
            if sources.as_ref().is_some_and(BTreeSet::is_empty) {
                continue;
            }
            let limit = match amount
                .map(|n| crate::interp::eval_value(self, ctx, n))
                .transpose()
            {
                Ok(value) => value,
                Err(e) => {
                    self.report_definition(&fault(&format!("prevention amount: {e:?}")));
                    continue;
                }
            };
            if limit.is_some_and(|n| n <= 0) {
                continue;
            }
            let (players, objects) =
                match crate::effects::subject_parts(self, ctx, &rule.matcher.affected) {
                    Ok(parts) => parts,
                    Err(Interrupt::Error(ChoiceError::Definition(e))) => {
                        self.report_definition(&fault(&format!("prevention affected: {e:?}")));
                        continue;
                    }
                    Err(other) => return Err(other),
                };
            // CR 614.5, 616.1. One ability may match many recipients.
            // A redirection must not let the same ability apply twice.
            let recipients: BTreeSet<_> = players
                .into_iter()
                .filter(|&p| !self.has_lost(p) && self.influence(ctx.controller, p))
                .map(DamageTarget::Player)
                .chain(
                    objects
                        .into_iter()
                        .filter(|&o| {
                            self.live_controller(o)
                                .is_none_or(|p| self.influence(ctx.controller, p))
                        })
                        .map(DamageTarget::Object),
                )
                .collect();
            // CR 115.1. Only what the spell or ability that is resolving targets.
            let recipients: BTreeSet<_> = if caused {
                let named = self.current_targets();
                recipients
                    .into_iter()
                    .filter(|r| named.contains(r))
                    .collect()
            } else {
                recipients
            };
            if recipients.is_empty() {
                continue;
            }
            let pairs = related.map(|p| {
                self.related_damage(
                    ctx,
                    p,
                    sources.as_ref().unwrap_or(damage_sources),
                    &recipients,
                )
            });
            if pairs.as_ref().is_some_and(BTreeSet::is_empty) {
                continue;
            }
            while registry.get(EffectId::new(*next)).is_some() {
                *next = next
                    .checked_sub(1)
                    .ok_or_else(|| failure("prevention ids exhausted".into()))?;
            }
            let key = EffectId::new(*next);
            let action = match change {
                Some(op) => Action::Modify(op),
                None if instead => Action::Skip,
                None => Action::Prevent { then },
            };
            let effect = ReplacementEffect::new(key, matcher, action)
                .with_source(id)
                .with_description(rule.base.ability_id.clone());
            registry.add(effect).map_err(|e| failure(e.to_string()))?;
            // CR 615.1. "You may prevent": the controller of the ability can decline.
            if rule.optional == Some(true) {
                registry.redirects.insert(
                    key,
                    crate::replacement::Redirect {
                        source: id,
                        optional: Some(rule.base.ability_id.clone()),
                        asks: Some(ctx.controller),
                        reoffer: false,
                    },
                );
            }
            if let Some(allowed) = &sources {
                registry.damage_sources.insert(key, allowed.clone());
            }
            if let Some(pairs) = pairs {
                registry.damage_pairs.insert(key, pairs);
            }
            if let Some(n) = limit {
                registry
                    .per_event
                    .insert(key, crate::replacement::DamageAllowance::Prevent(n));
            } else if let Some(n) = leave {
                registry
                    .per_event
                    .insert(key, crate::replacement::DamageAllowance::Leave(n));
            } else if let Some(up) = half {
                registry
                    .per_event
                    .insert(key, crate::replacement::DamageAllowance::LeaveHalf { up });
            }
            if let Some(consequence) = consequence {
                registry.consequences.insert(key, consequence);
            }
            if let Some(result) = measured {
                registry.printed_results.insert(key, result);
            }
            registry.damage_targets.insert(key, recipients);
            registered.push(key);
        }
        Ok(())
    }

    /// What the spell or ability that is resolving targets.
    fn current_targets(&self) -> BTreeSet<DamageTarget> {
        let Some(ctx) = &self.play.hooks.current else {
            return BTreeSet::new();
        };
        let rest = ctx.bindings.iter();
        let rest = rest
            .filter(|(name, _)| name.starts_with("$target.rest."))
            .flat_map(|(_, items)| items);
        (ctx.targets.iter().flatten().chain(rest))
            .map(|target| match *target {
                crate::interp::Referent::Object(id) => DamageTarget::Object(id),
                crate::interp::Referent::Player(p) => DamageTarget::Player(p),
            })
            .collect()
    }

    /// The pairs of a source and an object for which `test` holds for the source while
    /// `$damageRecipient` is the object.
    fn related_damage(
        &self,
        ctx: &EvalContext,
        test: &fineprint_dsl::expr::PredicateAST,
        sources: &BTreeSet<ObjectId>,
        recipients: &BTreeSet<DamageTarget>,
    ) -> BTreeSet<(ObjectId, DamageTarget)> {
        use crate::interp::InterpEnv;
        let mut pairs = BTreeSet::new();
        for &recipient in recipients {
            let mut ctx = ctx.clone();
            let named = match recipient {
                DamageTarget::Object(id) => crate::interp::Referent::Object(id),
                DamageTarget::Player(p) => crate::interp::Referent::Player(p),
            };
            ctx.bindings.insert("$damageRecipient".into(), vec![named]);
            for &source in sources {
                let view = self.object(source).or_else(|| self.lki(source));
                if view.is_some_and(|view| {
                    crate::interp::eval_predicate_object(self, &ctx, test, &view) == Ok(true)
                }) {
                    pairs.insert((source, recipient));
                }
            }
        }
        pairs
    }

    // CR 702.16e, 615.1: compile prevention only for this batch. Register it
    // on the replacement bus so other applicable effects still compete.
    pub(super) fn protection_effects(
        &mut self,
        batch: &EventBatch,
        registry: &mut crate::replacement::ReplacementRegistry,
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
        // CR 615.12. Test the live rule pass for every distinct source
        // and combat status in the proposal. Do not remove prevention
        // effects. Their other instructions still apply.
        let rules = self.live_rules()?;
        let dealers = (batch.events().iter())
            .filter_map(|e| match e.event() {
                GameEvent::Damage { source, .. } => Some(*source),
                _ => None,
            })
            .collect();
        registry.firm_recipients = self.firm_recipients(&rules, &dealers);
        for event in batch.events() {
            let GameEvent::Damage { source, combat, .. } = event.event() else {
                continue;
            };
            if rules.entries(RuleKind::Prohibition).iter().any(|entry| {
                if entry.action() != Some("PREVENT_DAMAGE") {
                    return false;
                }
                let params = &entry.modification.params;
                if params
                    .get("combat")
                    .is_some_and(|v| v.as_bool() != Some(*combat))
                {
                    return false;
                }
                !params.contains_key("objects")
                    || source.is_some_and(|id| {
                        use crate::interp::InterpEnv;
                        let view = self.object(id).or_else(|| self.lki(id));
                        view.map(|v| self.as_damage_source(v)).is_some_and(|v| {
                            self.influence(entry.controller, v.controller.unwrap_or(v.owner))
                                && self.covers(entry, &v)
                        })
                    })
            }) {
                registry.unpreventable.insert((*source, *combat));
            }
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
        // CR 614.9, 616.1. A recipient that was not part of the
        // submitted batch can receive redirected damage. Prepare its
        // applicable source-specific protection too.
        let mut next = u64::MAX;
        self.register_damage_rules(&batch_sources, registry, &mut next, &mut ids)?;
        // CR 113.6p, 114.4. The abilities of an emblem function in the command zone.
        for id in self.zones.contents(crate::zones::ZoneId::Command) {
            let Some(controller) = self.zones.object(id).map(|o| o.controller) else {
                continue;
            };
            let mut abilities = self.face(id).map_or(vec![], |f| f.abilities.clone());
            abilities.retain_mut(|a| match a {
                AbilityAST::Replacement(r) => {
                    (r.base.functions_in.take()).is_some_and(|zones| zones.contains(&Zone::Command))
                }
                _ => false,
            });
            if !abilities.is_empty() {
                let ctx = self.linked_context(controller, id);
                self.printed_damage_replacements(
                    &ctx,
                    &abilities,
                    &batch_sources,
                    registry,
                    &mut next,
                    &mut ids,
                )?;
            }
        }
        for id in self.permanents.ids() {
            let Some(card) = self.combat_object(id) else {
                continue;
            };
            let Some(controller) = card.controller else {
                continue;
            };
            let ctx = super::environment::context(controller, id);
            self.printed_damage_replacements(
                &self.linked_context(controller, id),
                &card.characteristics.abilities,
                &batch_sources,
                registry,
                &mut next,
                &mut ids,
            )?;
            for keyword in keywords(&card) {
                let Ok(exp) = ALL_KEYWORDS.expand(keyword) else {
                    continue;
                };
                // CR 702.169b. SOLVED hands on the ability that it was given, with its condition.
                // Like a printed one it names the recipients of the damage; the macros of the
                // other keywords name its sources.
                if keyword.keyword == "SOLVED" {
                    self.printed_damage_replacements(
                        &self.linked_context(controller, id),
                        &exp.abilities,
                        &batch_sources,
                        registry,
                        &mut next,
                        &mut ids,
                    )?;
                    continue;
                }
                for r in exp.replacements() {
                    if r.matcher.event != EventKind::DamageDealt
                        || super::replacement::has_limited_uses(r)
                    {
                        continue;
                    }
                    // CR 604.2. The ability functions only while its condition holds.
                    if let Some(condition) = &r.base.condition
                        && !crate::interp::InterpEnv::object(self, id).is_some_and(|view| {
                            crate::interp::eval_predicate_object(self, &ctx, condition, &view)
                                == Ok(true)
                        })
                    {
                        continue;
                    }
                    let [ReplacementOp::Prevent { amount }] = r.replace_with.as_slice() else {
                        continue;
                    };
                    let EventSubject::Object(sel) = &r.matcher.affected else {
                        continue;
                    };
                    let mut named = ctx.clone();
                    (named.bindings).insert(crate::interp::AS_SOURCE.into(), vec![]);
                    let Ok(mut sources) = select_objects(self, &named, sel) else {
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
                            let n = crate::interp::eval_value(self, &ctx, n)
                                .map_err(|e| failure(format!("prevention amount: {e:?}")))?;
                            if n <= 0 {
                                continue;
                            }
                            batch_sources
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

    /// CR 506.2, 508.5. Whether `player` is a defending player: one whom a creature attacks, or
    /// whose permanent it attacks, and before attackers are declared the only one that could be.
    pub(super) fn is_defending(&self, player: PlayerId) -> bool {
        if self.events.phase() != Some(crate::events::Phase::Combat) {
            return false;
        }
        let mut attacked = self
            .permanents
            .ids()
            .into_iter()
            .filter_map(|id| self.permanents.attack_target(id))
            .filter_map(|target| self.defense(target))
            .peekable();
        if attacked.peek().is_some() {
            return attacked.any(|p| p == player);
        }
        self.defending_seats() == [player]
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

    /// Whether `target` is the nearest opponent of the attacker's controller in the direction that
    /// the source of `entry` keeps as `store`, or a luminary of that opponent. Without such a
    /// choice nothing is restricted.
    fn nearest_attack(
        &self,
        entry: &RuleEntry,
        store: Option<&str>,
        creature: ObjectId,
        target: AttackTarget,
    ) -> bool {
        use crate::memory::ChoiceValue;
        let Some(direction) = store.zip(entry.source).and_then(|(store, source)| {
            let live = self.memories.get(source).and_then(|m| m.choice(store));
            match live.or_else(|| self.lki.get(source)?.memory().choice(store))? {
                ChoiceValue::Anchor(word) => Some(word.to_ascii_uppercase()),
                _ => None,
            }
        }) else {
            return true;
        };
        let Some(attacker) = self.combat_object(creature).and_then(|o| o.controller) else {
            return true;
        };
        // The turn order goes to the left.
        let mut seats = self.game.turn_order().to_vec();
        match direction.as_str() {
            "LEFT" => {}
            "RIGHT" => seats.reverse(),
            _ => return true,
        }
        let Some(own) = seats.iter().position(|&p| p == attacker) else {
            return true;
        };
        let nearest = seats
            .iter()
            .cycle()
            .skip(own + 1)
            .take(seats.len())
            .find(|&&p| {
                !self.has_lost(p) && crate::interp::InterpEnv::opponents(self, attacker, p)
            });
        match target {
            AttackTarget::Player(p) => nearest == Some(&p),
            AttackTarget::Permanent(id) => self.combat_object(id).is_some_and(|o| {
                o.characteristics.card_types.contains("Luminary")
                    && o.controller.as_ref() == nearest
            }),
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
        self.play.combat_power.clear();
        self.play.combat_declarations.remove("attackedThisCombat");
        self.play.combat_declarations.remove("blockedThisCombat");
        self.play.combat_declarations.remove(ENLISTED);
        self.play.combat_declarations.remove("hadToAttack");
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
                self.unmask(choices, combat::assigning(self, &start, phase))?;
                let mut txn = Transactions::new(self.clone());
                txn.state_mut().prepare_assignment(choices, &start, phase)?;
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

    // CR 510.1a-c, 510.4. Apply assignment instructions to this step's
    // participants only. Blocking creatures still deal damage normally.
    fn prepare_assignment(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        start: &DamageStart,
        phase: DamageStep,
    ) -> Result<(), Interrupt> {
        let rules = self.live_rules()?;
        let entries = rules.entries(RuleKind::DamageAssignment);
        if entries.is_empty() {
            return Ok(());
        }
        let participants = combat::participants(self, start, phase);
        for &id in &participants {
            let Some(f) = DamageHost::facts(self, id) else {
                continue;
            };
            // CR 510.1a. An instruction to assign no damage applies
            // even if another rule substitutes toughness for power. The controller of the
            // creature assigns its damage, so `players` names that player (REQ-DSL-013).
            if entries.iter().any(|entry| {
                entry.applies_to(f.controller)
                    && entry
                        .modification
                        .params
                        .get("assignment")
                        .is_some_and(|s| s == "NONE")
                    && self.combat_selects(entry, "objects", id)
            }) {
                self.play.combat.assign_none.insert(id);
                continue;
            }
            if entries.iter().any(|entry| {
                let params = &entry.modification.params;
                entry.applies_to(f.controller)
                    && params.get("assignment").is_some_and(|s| s == "TOUGHNESS")
                    && params
                        .get("ifGreater")
                        .is_none_or(|v| v == true && f.toughness > f.power)
                    && self.combat_selects(entry, "objects", id)
            }) {
                self.play.combat.assign_toughness.insert(id);
            }
            if entries.iter().any(|entry| {
                entry.applies_to(f.controller)
                    && entry
                        .modification
                        .params
                        .get("assignment")
                        .is_some_and(|s| s == "AS_POSITIVE")
                    && self.combat_selects(entry, "objects", id)
            }) {
                self.play.combat.assign_positive.insert(id);
            }
        }
        for id in DamageHost::attackers(self) {
            if participants.contains(&id) && !self.is_blocked(id) {
                self.aim_unblocked(choices, entries, id)?;
            }
            if !participants.contains(&id) {
                continue;
            }
            let Some(f) = DamageHost::facts(self, id) else {
                continue;
            };
            let applies = |assignment: &str| {
                entries.iter().any(|e| {
                    e.applies_to(f.controller)
                        && e.modification
                            .params
                            .get("assignment")
                            .is_some_and(|s| s == assignment)
                        && self.combat_selects(e, "objects", id)
                })
            };
            if applies("MAY_DIVIDE_AMONG_DEFENDERS")
                && f.power > 0
                && self.combat_defender(id).is_some_and(|p| !self.has_lost(p))
            {
                let mut ctx = EvalContext::new(f.controller);
                ctx.source = Some(id);
                if crate::effects::ask_yes_no(choices, &ctx, f.controller, "CR 510.1c")? {
                    self.play.combat.divided.insert(id);
                    continue;
                }
            }
            if !self.is_blocked(id) {
                continue;
            }
            let mandatory = applies("AS_UNBLOCKED");
            if !mandatory && !applies("MAY_AS_UNBLOCKED") {
                continue;
            }
            if f.power <= 0 || matches!(self.attacked(id), Attacked::Nothing) {
                continue;
            }
            let mut ctx = EvalContext::new(f.controller);
            ctx.source = Some(id);
            if mandatory || crate::effects::ask_yes_no(choices, &ctx, f.controller, "CR 510.1b")? {
                self.play.combat.as_unblocked.insert(id);
            }
        }
        Ok(())
    }

    /// CR 510.1b. The controller of the unblocked attacker `id` may have it assign its damage to a
    /// creature of the defending player, if a rule says so.
    fn aim_unblocked(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        entries: &[RuleEntry],
        id: ObjectId,
    ) -> Result<(), Interrupt> {
        let (Some(f), Some(defender)) = (DamageHost::facts(self, id), self.combat_defender(id))
        else {
            return Ok(());
        };
        let applies = entries.iter().any(|e| {
            let assignment = e.modification.params.get("assignment");
            e.applies_to(f.controller)
                && assignment.is_some_and(|s| s == "MAY_TO_CREATURE")
                && self.combat_selects(e, "objects", id)
        });
        if !applies || f.power <= 0 {
            return Ok(());
        }
        let mut candidates = self.permanents.ids();
        candidates.retain(|&c| {
            self.combat_object(c).is_some_and(|o| {
                o.controller == Some(defender) && o.characteristics.card_types.contains("Creature")
            })
        });
        let mut ctx = EvalContext::new(f.controller);
        ctx.source = Some(id);
        let picked = crate::effects::choose_objects(
            self,
            choices,
            &ctx,
            crate::effects::ObjectChoice {
                spec: None,
                default_chooser: f.controller,
                candidates,
                min: 0,
                max: 1,
                cr: "CR 510.1b",
            },
        )?;
        if let Some(&creature) = picked.first() {
            self.play.combat.assign_to.insert(id, creature);
        }
        Ok(())
    }

    // CR 701.43a-d. Multiple exertions share the next untap of that
    // player but each performed action is an independent occurrence.
    pub(super) fn exert_permanent(
        &mut self,
        id: ObjectId,
        player: PlayerId,
        link: Option<&str>,
    ) -> Result<(), Interrupt> {
        if self
            .permanents
            .get(id)
            .is_none_or(|p| p.status().phased_out)
        {
            return Ok(());
        }
        self.permanents
            .set_designation(
                id,
                &format!("exertedBy:{}", player.get()),
                crate::state::DesignationValue::Flag,
            )
            .map_err(|e| failure(format!("exert: {e:?}")))?;
        let mut event = combat_event(EventKind::Exerted, id)
            .with_player(player)
            .with_field("player", EventField::Player(player));
        if let Some(link) = link {
            let value = fineprint_dsl::ability::FilterValue::name(link).map_err(failure)?;
            event = event.with_field("paidCost", EventField::Value(value));
        }
        self.detect_events(&[event])
    }

    /// CR 508.1, 734.1. Asks for attackers until a declaration is made. A player who cancels the
    /// payment of its cost takes the whole declaration back and declares again.
    fn attack_step(&mut self, choices: &mut ChoiceContext<'_>) -> Result<(), Interrupt> {
        while !self.attack_declared(choices)? {}
        Ok(())
    }

    /// Asks for attackers once. False if the declaration was taken back while its cost was paid.
    fn attack_declared(&mut self, choices: &mut ChoiceContext<'_>) -> Result<bool, Interrupt> {
        self.play.combat.rules = self.live_rules()?;
        let options = combat::attack_options(self);
        if options.attackers.is_empty() {
            return Ok(true);
        }
        let id = choices.next_request_id();
        self.restore_edit(id.get());
        if self.has_lost(self.attacking_player()) {
            return Ok(true);
        }
        let options = combat::attack_options(self);
        self.record_able_attackers(options.attackers.iter().map(|(id, _)| *id));
        let answer = ask_declaration(
            choices,
            self.declaring_player(true),
            combat::declare_attackers_payload(&options),
            // REQ-CHOICE-001. A timeout obeys the requirements too.
            ChoiceResponse::SubmitAttackers {
                attacks: combat::attack_witness(self)
                    .into_iter()
                    .map(|(a, t)| {
                        let t = match t {
                            AttackTarget::Player(p) => ChoiceTarget::Player(p),
                            AttackTarget::Permanent(o) => ChoiceTarget::Object(o),
                        };
                        (a, t)
                    })
                    .collect(),
            },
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
        txn.state_mut().play.combat.declaring = declaration.keys().copied().collect();
        match combat::attack::declare_attackers_with(
            &mut txn,
            choices,
            &declaration,
            lock_combat_cost,
        )? {
            AttackOutcome::Declared { .. } => {
                *self = txn
                    .into_state()
                    .map_err(|e| failure(format!("attack: {e:?}")))?;
                self.play.combat.declaring.clear();
                Ok(true)
            }
            // CR 734.1. The mana abilities that can't be reversed stay; the bands announced for
            // this declaration (CR 508.1e) go with it.
            AttackOutcome::Cancelled(_) => {
                let bands = std::mem::take(&mut self.play.combat.bands);
                *self = txn
                    .into_state()
                    .map_err(|e| failure(format!("attack: {e:?}")))?;
                self.play.combat.bands = bands;
                self.play.combat.declaring.clear();
                Ok(false)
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
            // CR 508.4a. A player named for the entrant has to be an opponent.
            .filter(|&p| !self.has_lost(p) && crate::interp::InterpEnv::opponents(self, chooser, p))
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
                Self::ask_attacked(choices, chooser, id, "CR 508.4", legal)?
            };
            self.set_attacking(
                id,
                match target {
                    ChoiceTarget::Player(p) => AttackTarget::Player(p),
                    ChoiceTarget::Object(o) => AttackTarget::Permanent(o),
                },
            );
            // CR 508.4d. This is an entrant, not a declaration.
            if matches!(
                self.events.step(),
                Some(
                    Step::DeclareBlockers
                        | Step::FirstStrikeDamage
                        | Step::CombatDamage
                        | Step::EndOfCombat
                )
            ) {
                self.permanents
                    .set_blocked(id, false)
                    .map_err(|e| failure(e.to_string()))?;
            }
            let entered = EventKind::EnteredAttacking;
            if self.asks_for(&[entered.as_str()]) {
                let event = crate::triggers::TriggerEvent::new(vec![entered])
                    .with_player(chooser)
                    .with_object(Some(id), Some(id));
                self.detect_events(&[event])?;
            }
        }
        Ok(())
    }

    /// What the attacker `id` attacks, as `chooser` says. `legal` holds at least one answer.
    fn ask_attacked(
        choices: &mut ChoiceContext<'_>,
        chooser: PlayerId,
        id: ObjectId,
        cr: &str,
        legal: Vec<ChoiceTarget>,
    ) -> Result<ChoiceTarget, Interrupt> {
        let request = PendingChoiceRequest {
            request_id: choices.next_request_id(),
            chooser,
            choice_type: ChoiceType::ChooseTargets,
            reason: ChoiceReason {
                cr: cr.into(),
                source: Some(id),
            },
            min: 1,
            max: 1,
            hidden: false,
            reveal_to: vec![],
            default_on_timeout: ChoiceResponse::SelectTargets {
                targets: vec![vec![legal[0]]],
            },
            options: ChoiceOptions::Validator(ValidatorContract {
                min: 1,
                max: 1,
                rule: ValidatorRule::Payload,
            }),
            payload: ChoicePayload::ChooseTargets {
                slots: vec![TargetSlot {
                    distinct_groups: false,
                    constraint: None,
                    previous: None,
                    groups: Vec::new(),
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
        Ok(targets[0][0])
    }

    /// CR 508.7a. `chooser` reselects which player or permanent the attacking creature `id` attacks,
    /// among those that it could attack. It keeps attacking, and nothing triggers (CR 508.7a). What
    /// it attacks now is the default. With `to` it is that player, if the creature could attack it.
    pub(super) fn reselect_attack(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        chooser: PlayerId,
        id: ObjectId,
        to: Option<PlayerId>,
        only_players: bool,
    ) -> Result<(), Interrupt> {
        if !DamageHost::attackers(self).contains(&id) {
            return Ok(());
        }
        let own = self.live_controller(id);
        let defenders = AttackHost::defending_players(self);
        let mut permanents = AttackHost::luminaries(self);
        permanents.extend(self.battles());
        permanents.sort_unstable();
        let mut legal: Vec<ChoiceTarget> = defenders
            .iter()
            .copied()
            .filter(|&p| !self.has_lost(p) && Some(p) != own)
            .map(ChoiceTarget::Player)
            .collect();
        legal.extend(
            permanents
                .into_iter()
                // CR 310.8. A battle counts by its protector, not by its controller.
                .filter(|(_, p)| !only_players && defenders.contains(p) && Some(*p) != own)
                .map(|(o, _)| ChoiceTarget::Object(o)),
        );
        let now = self.permanents.attack_target(id).map(|t| match t {
            AttackTarget::Player(p) => ChoiceTarget::Player(p),
            AttackTarget::Permanent(o) => ChoiceTarget::Object(o),
        });
        if let Some(at) = legal.iter().position(|t| Some(*t) == now) {
            legal.swap(0, at);
        }
        if legal.is_empty() {
            return Ok(());
        }
        let target = match to.map(ChoiceTarget::Player) {
            Some(named) if legal.contains(&named) => named,
            Some(_) => return Ok(()),
            None => Self::ask_attacked(choices, chooser, id, "CR 508.7a", legal)?,
        };
        if Some(target) == now {
            return Ok(());
        }
        self.play.combat.luminaries.remove(&id);
        self.set_attacking(
            id,
            match target {
                ChoiceTarget::Player(p) => AttackTarget::Player(p),
                ChoiceTarget::Object(o) => AttackTarget::Permanent(o),
            },
        );
        Ok(())
    }

    /// CR 508.4. The creature `id` of the attacking player, which neither attacks nor blocks, is
    /// attacking from now on, without having been declared. `chooser` says whom or what it attacks;
    /// with `attacked` only what another creature attacks can be named.
    pub(super) fn become_attacking(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        chooser: PlayerId,
        id: ObjectId,
        attacked: bool,
    ) -> Result<(), Interrupt> {
        let attackers = DamageHost::attackers(self);
        let own = self.live_controller(id);
        let fits = self.combat_object(id).is_some_and(|card| {
            let types = &card.characteristics.card_types;
            types.contains("Creature") && !types.contains("Battle")
        }) && crate::format::paired::members(&self.game, self.attacking_player())
            .any(|p| Some(p) == own)
            && !attackers.contains(&id)
            && self
                .permanents
                .get(id)
                .is_some_and(|p| p.combat().blocking.is_empty());
        if self.events.phase() != Some(crate::events::Phase::Combat) || !fits {
            return Ok(());
        }
        let targets: BTreeSet<_> = attackers
            .iter()
            .filter_map(|&a| self.permanents.attack_target(a))
            .collect();
        let defenders = AttackHost::defending_players(self);
        let mut permanents = AttackHost::luminaries(self);
        permanents.extend(self.battles());
        permanents.sort_unstable();
        let mut legal: Vec<ChoiceTarget> = defenders
            .iter()
            .copied()
            .filter(|&p| !self.has_lost(p) && Some(p) != own)
            .filter(|&p| !attacked || targets.contains(&AttackTarget::Player(p)))
            .map(ChoiceTarget::Player)
            .collect();
        legal.extend(
            permanents
                .into_iter()
                .filter(|(o, p)| defenders.contains(p) && self.live_controller(*o) != own)
                .filter(|(o, _)| !attacked || targets.contains(&AttackTarget::Permanent(*o)))
                .map(|(o, _)| ChoiceTarget::Object(o)),
        );
        let target = match legal.as_slice() {
            [] => return Ok(()),
            &[only] => only,
            _ => Self::ask_attacked(choices, chooser, id, "CR 508.4", legal)?,
        };
        self.set_attacking(
            id,
            match target {
                ChoiceTarget::Player(p) => AttackTarget::Player(p),
                ChoiceTarget::Object(o) => AttackTarget::Permanent(o),
            },
        );
        if matches!(
            self.events.step(),
            Some(
                Step::DeclareBlockers
                    | Step::FirstStrikeDamage
                    | Step::CombatDamage
                    | Step::EndOfCombat
            )
        ) {
            self.permanents
                .set_blocked(id, false)
                .map_err(|e| failure(e.to_string()))?;
        }
        Ok(())
    }

    // CR 509.3c-d, 702.22i. An effect blocks the entire attacking band.
    // It neither declares a blocker nor creates a "by" assignment.
    pub(super) fn make_blocked(&mut self, ids: &[ObjectId]) -> Result<(), Interrupt> {
        let changed: BTreeSet<_> = ids
            .iter()
            .copied()
            .filter(|&id| self.permanents.unblocked(id))
            .flat_map(|id| self.attacking_band(id))
            .filter(|&id| self.permanents.unblocked(id))
            .collect();
        let mut events = Vec::new();
        for attacker in changed {
            self.permanents
                .set_blocked(attacker, true)
                .map_err(|e| failure(e.to_string()))?;
            self.play.combat.seen_blocked.insert(attacker);
            self.note_blocker(attacker, attacker);
            events.push(combat_event(EventKind::BecomesBlocked, attacker));
        }
        if !events.is_empty() {
            self.detect_events(&events)?;
        }
        Ok(())
    }

    /// Remembers that `blocker` blocked `attacker`, if a card of the match can ask.
    fn note_blocker(&mut self, attacker: ObjectId, blocker: ObjectId) {
        if self.uses_text(&["\"unblocks\""]) {
            let blockers = &mut self.play.combat.blocked_by;
            blockers.entry(attacker).or_default().insert(blocker);
        }
    }

    /// The attackers that only `blocker`, which has just left combat, blocked this combat become
    /// unblocked.
    pub(super) fn unblock_from(&mut self, blocker: ObjectId) -> Result<(), Interrupt> {
        let only = BTreeSet::from([blocker]);
        let freed: Vec<_> = self
            .play
            .combat
            .blocked_by
            .iter()
            .filter(|(_, by)| **by == only)
            .map(|(&attacker, _)| attacker)
            .collect();
        for attacker in freed {
            self.play.combat.blocked_by.remove(&attacker);
            if self.permanents.blocked(attacker) {
                self.permanents
                    .set_blocked(attacker, false)
                    .map_err(|e| failure(e.to_string()))?;
            }
        }
        Ok(())
    }

    /// CR 509.4: `entrants` enter blocking `attacker`. They aren't declared, so block restrictions,
    /// requirements, costs and "blocks" triggers don't apply (CR 509.4b). One that isn't a creature
    /// of the player whom `attacker` attacks, or an attacker that has left combat, makes no block
    /// (CR 506.3c). The attacker becomes blocked, and with it its band (CR 509.1h, 702.22i).
    pub(super) fn put_blocking(
        &mut self,
        entrants: &[ObjectId],
        attacker: ObjectId,
    ) -> Result<(), Interrupt> {
        if self.events.phase() != Some(crate::events::Phase::Combat)
            || !DamageHost::attackers(self).contains(&attacker)
        {
            return Ok(());
        }
        let Some(defender) = self.permanents.defending_player(attacker) else {
            return Ok(());
        };
        let blockers: Vec<ObjectId> = entrants
            .iter()
            .copied()
            .filter(|&id| {
                self.combat_object(id).is_some_and(|card| {
                    let types = &card.characteristics.card_types;
                    types.contains("Creature")
                        && !types.contains("Battle")
                        && card.controller.is_some_and(|p| {
                            crate::format::paired::members(&self.game, defender).any(|q| p == q)
                        })
                })
            })
            .collect();
        if blockers.is_empty() {
            return Ok(());
        }
        let mut events = Vec::new();
        // CR 509.3c. Only an attacker that no creature blocked before becomes blocked now.
        let mut before =
            self.permanents.blocked(attacker) || self.play.combat.seen_blocked.contains(&attacker);
        let band = self.attacking_band(attacker);
        for blocker in blockers {
            // One that already blocks blocks this attacker too.
            let mut blocks: BTreeSet<_> = self
                .permanents
                .get(blocker)
                .map(|p| p.combat().blocking.iter().copied().collect())
                .unwrap_or_default();
            if !blocks.insert(attacker) {
                continue;
            }
            for &member in &band {
                self.note_blocker(member, blocker);
            }
            let blocks: Vec<_> = blocks.into_iter().collect();
            self.permanents
                .set_blocking(blocker, &blocks)
                .map_err(|e| failure(e.to_string()))?;
            events.push(
                combat_event(EventKind::BecomesBlocked, attacker)
                    .with_field(
                        "alreadyBlocked",
                        EventField::Value(fineprint_dsl::ability::FilterValue::Bool(before)),
                    )
                    .with_field("by", EventField::Object(blocker)),
            );
            before = true;
        }
        for member in band {
            if member != attacker && self.permanents.unblocked(member) {
                events.push(combat_event(EventKind::BecomesBlocked, member));
            }
            self.permanents
                .set_blocked(member, true)
                .map_err(|e| failure(e.to_string()))?;
            self.play.combat.seen_blocked.insert(member);
        }
        self.detect_events(&events)
    }

    /// CR 510.1c. Whether a rule of `defender` says that they, and not the attacking player, divide
    /// the combat damage of `attacker`, which attacks them directly, among its blockers.
    fn assigned_by_defender(&self, attacker: ObjectId, defender: PlayerId) -> bool {
        self.permanents.attack_target(attacker) == Some(AttackTarget::Player(defender))
            && self.live_rules().is_ok_and(|rules| {
                rules
                    .entries(RuleKind::DamageAssignment)
                    .iter()
                    .any(|entry| {
                        let params = &entry.modification.params;
                        params.get("assignment").is_some_and(|v| v == "BY_DEFENDER")
                            && entry.applies_to(defender)
                            && self.combat_selects(entry, "objects", attacker)
                    })
            })
    }

    /// Whether each of `blockers` could block all of `attackers` (CR 509.1a, 509.1b), by the rules
    /// that hold now.
    fn could_all_block(
        &self,
        blockers: &BTreeSet<ObjectId>,
        attackers: &BTreeSet<ObjectId>,
    ) -> Result<bool, Interrupt> {
        let mut probe = self.clone();
        probe.play.combat.rules = self.live_rules()?;
        Ok(blockers.iter().all(|&blocker| {
            probe.play.combat.defender = self.live_controller(blocker);
            combat::could_block_all(&probe, blocker, attackers)
        }))
    }

    /// CR 509.1, 509.3. Two creatures of one player that block, or two that are blocked, change
    /// places, if that would be a legal block for each creature. Nothing becomes unblocked.
    pub(super) fn exchange_blocks(&mut self, a: ObjectId, b: ObjectId) -> Result<(), Interrupt> {
        let attacking = DamageHost::attackers(self);
        let (one, two) = (DamageHost::blocking(self, a), DamageHost::blocking(self, b));
        let mut changes: Vec<(ObjectId, BTreeSet<ObjectId>)> = Vec::new();
        let mut events = Vec::new();
        if !one.is_empty() && !two.is_empty() {
            let (left, right) = (BTreeSet::from([a]), BTreeSet::from([b]));
            if self.live_controller(a) != self.live_controller(b)
                || !self.could_all_block(&left, &two)?
                || !self.could_all_block(&right, &one)?
            {
                return Ok(());
            }
            // CR 509.3a. Both were removed from combat, so both block anew.
            events.extend([a, b].map(|id| combat_event(EventKind::Blocks, id)));
            changes.extend([(a, two), (b, one)]);
        } else if attacking.contains(&a) && attacking.contains(&b) {
            let (by_a, by_b) = (
                DamageHost::blockers_of(self, a),
                DamageHost::blockers_of(self, b),
            );
            let blocked = self.permanents.blocked(a) && self.permanents.blocked(b);
            if !blocked
                || !self.could_all_block(&by_b, &BTreeSet::from([a]))?
                || !self.could_all_block(&by_a, &BTreeSet::from([b]))?
            {
                return Ok(());
            }
            for (from, to, by) in [(a, b, by_a), (b, a, by_b)] {
                for blocker in by {
                    let mut blocks = DamageHost::blocking(self, blocker);
                    if !blocks.contains(&to) {
                        blocks.remove(&from);
                        blocks.insert(to);
                        changes.push((blocker, blocks));
                    }
                }
            }
        }
        for (blocker, blocks) in changes {
            let before = DamageHost::blocking(self, blocker);
            for &attacker in blocks.difference(&before) {
                self.note_blocker(attacker, blocker);
                // CR 509.3c, 509.3d. The attacker was blocked before.
                events.push(
                    combat_event(EventKind::BecomesBlocked, attacker)
                        .with_field(
                            "alreadyBlocked",
                            EventField::Value(fineprint_dsl::ability::FilterValue::Bool(true)),
                        )
                        .with_field("by", EventField::Object(blocker)),
                );
            }
            let blocks: Vec<_> = blocks.into_iter().collect();
            self.permanents
                .set_blocking(blocker, &blocks)
                .map_err(|e| failure(e.to_string()))?;
        }
        if events.is_empty() {
            return Ok(());
        }
        self.detect_events(&events)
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
                // REQ-DSL-013. `players` names the controller of the creature with the ability.
                if !self.live_controller(id).is_none_or(|p| entry.applies_to(p))
                    || !self.combat_selects(entry, "objects", id)
                {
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
                    ) && e.applies_to(self.attacking_player())
                        && remaining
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

    /// CR 508.1, 509.1. Who chooses the attackers (`attack`) or the blockers: the player whose
    /// creatures they are, unless the newest effect about it names its controller.
    pub(super) fn declaring_player(&self, attack: bool) -> PlayerId {
        let (kind, own, rules) = if attack {
            let rules = combat::AttackHost::rule_set(self);
            (RuleKind::AttackRequirement, self.attacking_player(), rules)
        } else {
            let rules = combat::BlockHost::rule_set(self);
            (RuleKind::BlockRequirement, self.defending_player(), rules)
        };
        rules
            .applying(kind, own)
            .filter(|e| {
                e.modification
                    .params
                    .contains_key(combat::attack::DECLARED_BY)
            })
            .map(|e| {
                // CR 509.1. "The attacking player chooses how each creature blocks."
                match e.modification.params.get(combat::attack::DECLARED_BY) {
                    Some(who) if who["ref"] == "ACTIVE_PLAYER" => self.attacking_player(),
                    _ => e.controller,
                }
            })
            .filter(|&p| !self.has_lost(p))
            .last()
            .unwrap_or(own)
    }

    /// CR 509.1, 734.1. Asks for blockers until a declaration is made, as [`World::attack_step`].
    fn block_step(&mut self, choices: &mut ChoiceContext<'_>) -> Result<(), Interrupt> {
        while !self.block_declared(choices)? {}
        Ok(())
    }

    /// Asks for blockers once. False if the declaration was taken back while its cost was paid.
    fn block_declared(&mut self, choices: &mut ChoiceContext<'_>) -> Result<bool, Interrupt> {
        if combat::block::piles_at_random(self) {
            return self.block_by_piles(choices);
        }
        let options = combat::block_options(self);
        let id = choices.next_request_id();
        let blocks = if options.blockers.is_empty() {
            Vec::new()
        } else {
            self.restore_edit(id.get());
            if self.has_lost(self.defending_player()) {
                return Ok(true);
            }
            let options = combat::block_options(self);
            let answer = ask_declaration(
                choices,
                self.declaring_player(false),
                combat::declare_blockers_payload(&options),
                // REQ-CHOICE-001. A timeout obeys the requirements too.
                ChoiceResponse::SubmitBlockers {
                    blocks: combat::block_witness(self)
                        .into_iter()
                        .map(|(b, set)| (b, set.into_iter().collect()))
                        .collect(),
                },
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
        self.carry_out_blocks(choices, &declaration, id)
    }

    /// CR 509.1a. The defending player divides creatures into one pile for each attacker, chance
    /// gives each attacker a pile, and each creature blocks the attacker of its pile if it can.
    /// One whose block would have a cost doesn't block.
    fn block_by_piles(&mut self, choices: &mut ChoiceContext<'_>) -> Result<bool, Interrupt> {
        let id = choices.next_request_id();
        let options = combat::block_options(self).blockers;
        let mut attackers = BlockHost::attackers(self);
        let player = self.defending_player();
        if self.has_lost(player) {
            return Ok(true);
        }
        let mut room: BTreeMap<ObjectId, u64> =
            options.iter().map(|(b, _, most)| (*b, *most)).collect();
        let mut piles: Vec<Vec<ObjectId>> = Vec::new();
        for _ in &attackers {
            let free = room.iter().filter(|(_, n)| **n > 0).map(|(b, _)| *b);
            let candidates: Vec<ObjectId> = free.collect();
            let ctx = EvalContext::new(player);
            let max = candidates.len();
            let pile = crate::effects::choose_objects(
                self,
                choices,
                &ctx,
                crate::effects::ObjectChoice {
                    spec: None,
                    default_chooser: player,
                    candidates,
                    min: 0,
                    max,
                    cr: "CR 509.1a",
                },
            )?;
            for b in &pile {
                if let Some(n) = room.get_mut(b) {
                    *n = n.saturating_sub(1);
                }
            }
            piles.push(pile);
        }
        self.game.prng_mut().shuffle(&mut attackers);
        let mut declaration = combat::BlockDeclaration::new();
        for (attacker, mut pile) in attackers.into_iter().zip(piles) {
            pile.retain(|b| {
                let able = options
                    .iter()
                    .any(|(o, list, _)| o == b && list.contains(&attacker));
                let alone = BTreeMap::from([(*b, BTreeSet::from([attacker]))]);
                able && combat::block::block_costs(self, &alone).is_empty()
            });
            // CR 509.1b. As many of them as may block it together.
            while !pile.is_empty() {
                let mut with = declaration.clone();
                for b in &pile {
                    with.entry(*b).or_default().insert(attacker);
                }
                if combat::check_block_declaration(self, &with).is_ok() {
                    declaration = with;
                    break;
                }
                pile.pop();
            }
        }
        self.carry_out_blocks(choices, &declaration, id)
    }

    /// Makes `declaration`, the answer to the request `id`. False if it was taken back while its
    /// cost was paid.
    fn carry_out_blocks(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        declaration: &combat::BlockDeclaration,
        id: crate::choice::RequestId,
    ) -> Result<bool, Interrupt> {
        let mut txn = Transactions::new(self.clone());
        txn.state_mut().play.combat.declaring = declaration.keys().copied().collect();
        match combat::block::declare_blockers_with(
            &mut txn,
            choices,
            declaration,
            lock_combat_cost,
        )? {
            BlockOutcome::Declared { unblocked, .. } => {
                *self = txn
                    .into_state()
                    .map_err(|e| failure(format!("block: {e:?}")))?;
                self.play.combat.declaring.clear();
                self.play.combat.triggers.extend(
                    unblocked
                        .into_iter()
                        .map(|id| combat_event(EventKind::AttackerUnblocked, id)),
                );
                Ok(true)
            }
            // CR 734.1. The mana abilities that can't be reversed stay.
            BlockOutcome::Cancelled(_) => {
                *self = txn
                    .into_state()
                    .map_err(|e| failure(format!("block: {e:?}")))?;
                self.play.combat.declaring.clear();
                Ok(false)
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
    default_on_timeout: ChoiceResponse,
) -> Result<ChoiceResponse, Interrupt> {
    let (choice_type, cr, max) = match &payload {
        ChoicePayload::DeclareAttackers { attackers, .. } => {
            (ChoiceType::DeclareAttackers, "CR 508.1", attackers.len())
        }
        ChoicePayload::DeclareBlockers { blockers } => {
            (ChoiceType::DeclareBlockers, "CR 509.1", blockers.len())
        }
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

    /// Uses `rules` for the declarations of a test, with `defender` as the defending player.
    #[cfg(test)]
    pub(super) fn prepare(&mut self, rules: RuleSet, defender: PlayerId) {
        self.rules = rules;
        self.defender = Some(defender);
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
        if self.blockers_step_begun {
            out.extend_from_slice(b"BLOCKERS-STEP-BEGUN");
        }
        if !self.attacked_this_step.is_empty() {
            out.extend_from_slice(b"ATTACKED-THIS-STEP");
            self.attacked_this_step.encode_canonical(out);
        }
        if !self.blocked_by.is_empty() {
            out.extend_from_slice(b"BLOCKED-BY");
            self.blocked_by.encode_canonical(out);
        }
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
                    has_vigilance: key.vigilance || self.attacks_untapped(id),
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
            && !self.combat_selects(entry, "exceptAttackers", creature)
    }

    fn attacker_causes(&self, entry: &RuleEntry, creature: ObjectId) -> bool {
        self.combat_selects(entry, combat::attack::IF_ATTACKING, creature)
    }

    fn attacker_alongside(&self, entry: &RuleEntry, creature: ObjectId) -> bool {
        self.combat_selects(entry, "alongside", creature)
    }

    fn attacker_price(&self, entry: &RuleEntry, creature: ObjectId) -> Option<CostAST> {
        let mut raw = entry.modification.params.get("genericAmount")?.clone();
        bind_affected(&mut raw);
        let amount = serde_json::from_value(raw).ok()?;
        let mut ctx = Self::rule_context(entry);
        ctx.bindings.insert(
            "$affected".into(),
            vec![crate::interp::Referent::Object(creature)],
        );
        let n = crate::interp::eval_value(self, &ctx, &amount).ok()?;
        let mana = fineprint_dsl::mana::ManaCostDSL::parse(&format!("{{{n}}}")).ok()?;
        (n > 0).then_some(CostAST::PayMana { mana })
    }

    fn target_matches(&self, entry: &RuleEntry, creature: ObjectId, target: AttackTarget) -> bool {
        if let Some(store) = entry.modification.params.get(combat::attack::ONLY_NEAREST) {
            return !self.nearest_attack(entry, store.as_str(), creature, target);
        }
        // Only an attack on such a player, not one on a permanent.
        if let Some(predicate) = entry
            .modification
            .params
            .get("attackTarget")
            .and_then(|raw| raw.get("attackedPlayer"))
        {
            return matches!(target, AttackTarget::Player(p)
                if self.defender_matches(entry, predicate, p));
        }
        if let Some(predicate) = entry
            .modification
            .params
            .get("attackTarget")
            .and_then(|raw| raw.get("defendingPlayer"))
        {
            return self
                .defense(target)
                .is_some_and(|p| self.defender_matches(entry, predicate, p));
        }
        match target {
            AttackTarget::Permanent(id)
                if entry
                    .modification
                    .params
                    .get("includeControlledLuminaries")
                    .is_some_and(|v| v == true) =>
            {
                self.combat_object(id).is_some_and(|o| {
                    o.controller == Some(entry.controller)
                        && o.characteristics.card_types.contains("Luminary")
                })
            }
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

// CR 107.4e–f, 508.1h, 509.1d. Announce the alternatives for
// every symbol in declaration order before opening the mana window.
// Combat prices have no spell- or ability-specific cost adjustments.
fn lock_combat_cost(
    ctx: &mut ChoiceContext<'_>,
    payer: PlayerId,
    object: ObjectId,
    items: Vec<CostAST>,
    reason: &str,
) -> Result<Option<crate::casting::LockedCost>, Interrupt> {
    use super::symbols;
    use crate::casting::{CostBasis, determine_total_cost};
    let slots = symbols::labels(&items, false);
    if slots.is_empty() {
        return Ok(combat::total_attack_cost(&items).ok());
    }
    let answers = symbols::ask_symbols(ctx, payer, object, slots, reason)?;
    let additional = symbols::bases(items, None, &mut answers.iter());
    Ok(determine_total_cost(
        &CostBasis::free(vec![]),
        &additional,
        &crate::layers::CostStages::default(),
        &[],
    )
    .ok())
}

impl AttackState for World {
    fn tap_creature(&mut self, id: ObjectId) -> Result<(), PayError> {
        let attacker = self.live_controller(id).map(|p| (p, true));
        let previous = std::mem::replace(&mut self.play.hooks.tap_actor, attacker);
        let result = self.execute_one(GameEvent::Tap { object: id });
        self.play.hooks.tap_actor = previous;
        result.map_err(|e| PayError::Illegal(format!("tap: {e}")))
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
            let exert = param("keyword") == Some("EXERT") && entry.modification.cost.is_none();
            if exert && entry.source != Some(attacker) {
                return Ok(Vec::new());
            }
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
                    description: if exert {
                        "Exert this attacker".into()
                    } else {
                        "pay the optional cost to attack".into()
                    },
                },
            };
            let paid = choices.ask(request)? == ChoiceResponse::Yes;
            if exert && paid {
                self.exert_permanent(attacker, player, param("linkId"))?;
            }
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
        // CR 702.154a. The attacker has enlisted the tapped creature.
        if param("keyword") == Some("ENLIST") && self.uses_turn_fact(ENLISTED) {
            let enlisted = &mut self.play.combat_declarations;
            enlisted
                .entry(ENLISTED.into())
                .or_default()
                .insert(attacker);
        }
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
        self.record_attacks_now(declaration);
        self.record_struggles(declaration.keys().copied());
        let powers = self.attack_powers(declaration);
        // CR 508.3. Compare object identities before recording this batch.
        // A new controller does not grant another first attack.
        let first_attacks = self.uses_turn_fact("firstAttack").then(|| {
            declaration
                .keys()
                .copied()
                .filter(|id| !self.play.attack_history.iter().any(|(old, _, _)| old == id))
                .collect::<BTreeSet<_>>()
        });
        self.remember_declaration(declaration);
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
            if let Some(controller) = self.live_controller(id) {
                event = event.with_field("attackingPlayer", EventField::Player(controller));
                if let Some((before, now)) = powers.get(&controller) {
                    let number =
                        |n: i64| EventField::Value(fineprint_dsl::ability::FilterValue::Int(n));
                    event = event
                        .with_field(crate::triggers::ATTACK_POWER, number(*now))
                        .with_field(crate::triggers::ATTACK_POWER_BEFORE, number(*before));
                }
            }
            if let Some(first) = &first_attacks {
                event = event.with_field(
                    "firstAttack",
                    EventField::Value(fineprint_dsl::ability::FilterValue::Bool(
                        first.contains(&id),
                    )),
                );
            }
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
                    tapped: self.permanents.get(id)?.status().tapped
                        && !self
                            .play
                            .combat
                            .rules
                            .applying(RuleKind::Evasion, self.defending_player())
                            .any(|permission| {
                                permission
                                    .modification
                                    .params
                                    .get("asUntapped")
                                    .is_some_and(|v| v == true)
                                    && self.combat_selects(permission, "blockers", id)
                            }),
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
    fn blocker_alongside(&self, entry: &RuleEntry, blocker: ObjectId) -> bool {
        self.combat_selects(entry, "alongside", blocker)
    }
    fn blocking_already(&self, entry: &RuleEntry) -> u64 {
        let mine: BTreeSet<ObjectId> = self
            .combat_creatures(BlockHost::defending_player(self))
            .map(|(id, _)| id)
            .collect();
        let all = !entry.modification.params.contains_key("blockers");
        let ids = self.permanents.ids().into_iter().filter(|&id| {
            let blocks = self
                .permanents
                .get(id)
                .is_some_and(|p| !p.combat().blocking.is_empty());
            blocks && !mine.contains(&id) && (all || self.combat_selects(entry, "blockers", id))
        });
        ids.count() as u64
    }
    fn blocker_matches(&self, entry: &RuleEntry, blocker: ObjectId) -> bool {
        self.combat_selects(entry, "blockers", blocker)
    }
    fn attacker_matches(&self, entry: &RuleEntry, attacker: ObjectId) -> bool {
        self.combat_selects(entry, "attackers", attacker)
            && entry
                .modification
                .params
                .get("defendingPlayer")
                .is_none_or(|predicate| {
                    self.combat_defender(attacker)
                        .is_some_and(|p| self.defender_matches(entry, predicate, p))
                })
    }
    fn pair_matches(&self, entry: &RuleEntry, blocker: ObjectId, attacker: ObjectId) -> bool {
        let mut ctx = Self::rule_context(entry);
        ctx.bindings.insert(
            ATTACKER.to_owned(),
            vec![crate::interp::Referent::Object(attacker)],
        );
        self.combat_selects_in(&ctx, entry, "blockedOnlyBy", blocker)
            || (entry
                .modification
                .params
                .get("flying")
                .is_some_and(|v| v == true)
                && self
                    .play
                    .combat
                    .rules
                    .applying(RuleKind::Evasion, self.defending_player())
                    .any(|permission| {
                        permission
                            .modification
                            .params
                            .get("asReach")
                            .is_some_and(|v| v == true)
                            && self.combat_selects(permission, "blockers", blocker)
                            && self.combat_selects(permission, "attackers", attacker)
                    }))
            || (entry
                .modification
                .params
                .get("shadow")
                .and_then(|v| v.as_bool())
                == Some(true)
                && self
                    .play
                    .combat
                    .rules
                    .applying(RuleKind::Evasion, self.defending_player())
                    .any(|permission| {
                        permission
                            .modification
                            .params
                            .get("ignoreShadow")
                            .and_then(|v| v.as_bool())
                            == Some(true)
                            && self.combat_selects(permission, "blockers", blocker)
                    }))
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
        self.record_struggles(events.blocks.iter().copied());
        self.record_blocks(events);
        // CR 509.1, 509.4. Becoming blocked and being put onto the
        // battlefield blocking are not declarations of a blocker.
        for key in ["blockedThisTurn", "blockedThisCombat"] {
            if !events.blocks.is_empty() && self.uses_turn_fact(key) {
                self.play
                    .combat_declarations
                    .entry(key.into())
                    .or_default()
                    .extend(events.blocks.iter().copied());
            }
        }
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
        if !events.blocked_by.is_empty()
            && (self.uses_turn_fact("BLOCK_PAIR_THIS_TURN")
                || self.uses_text(&["\"blockedByIt\"", "\"native.combat.destroy_blocked\""]))
        {
            for &(attacker, blocker) in &events.blocked_by {
                let view = |id| crate::interp::InterpEnv::object(self, id);
                if let (Some(attacker), Some(blocker)) = (view(attacker), view(blocker)) {
                    self.play.block_pairs.push((attacker, blocker));
                }
            }
        }
        for &(attacker, blocker) in &events.blocked_by {
            self.play.combat.seen_blocked.insert(attacker);
            for member in self.attacking_band(attacker) {
                self.note_blocker(member, blocker);
            }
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
            power: if self.play.combat.assign_none.contains(&creature) {
                0
            } else {
                let number = (if self.play.combat.assign_toughness.contains(&creature) {
                    &card.characteristics.toughness
                } else {
                    &card.characteristics.power
                })
                .as_ref()
                .and_then(literal_of)
                .unwrap_or(0);
                if self.play.combat.assign_positive.contains(&creature) {
                    number.saturating_abs()
                } else {
                    number
                }
            },
            // CR 120.6, 702.19b. What lethal damage is measured by.
            toughness: if self.lethal_by_power(creature) {
                &card.characteristics.power
            } else {
                &card.characteristics.toughness
            }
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
        if let Some(&id) = self.play.combat.assign_to.get(&attacker) {
            // All of its damage is assigned to that permanent, as to an attacked battle.
            return Attacked::Battle { id };
        }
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
        !self.play.combat.as_unblocked.contains(&attacker)
            && self
                .permanents
                .get(attacker)
                .is_some_and(|p| p.combat().blocked)
    }
    fn blockers_of(&self, attacker: ObjectId) -> BTreeSet<ObjectId> {
        if self.play.combat.as_unblocked.contains(&attacker) {
            return BTreeSet::new();
        }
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
    fn divided(&self, attacker: ObjectId) -> Option<Vec<DamageTarget>> {
        if !self.play.combat.divided.contains(&attacker) {
            return None;
        }
        let player = self.combat_defender(attacker)?;
        let creatures = self.permanents.ids().into_iter().filter(|&id| {
            self.live_controller(id) == Some(player)
                && self
                    .combat_object(id)
                    .is_some_and(|o| o.characteristics.card_types.contains("Creature"))
        });
        let mut all = vec![DamageTarget::Player(player)];
        all.extend(creatures.map(DamageTarget::Object));
        Some(all)
    }
    fn banding_chooser(&self, attacker: ObjectId) -> Option<PlayerId> {
        let blockers = self.blockers_of(attacker);
        if blockers.is_empty() {
            return None;
        }
        let defender = self.combat_defender(attacker)?;
        (self.assigned_by_defender(attacker, defender) || self.banding_right(&blockers, false))
            .then_some(defender)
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
    #[cfg(test)]
    pub(super) fn apply_damage_results(
        &mut self,
        before: &World,
        choices: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt> {
        self.apply_damage_results_with(before, choices, BTreeMap::new())
    }
    pub(super) fn apply_damage_results_with(
        &mut self,
        before: &World,
        choices: &mut ChoiceContext<'_>,
        rewards: crate::replacement::DamageResults,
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
        // CR 120.3c. The loyalty that the damage of this event has left so far.
        let mut loyalty: BTreeMap<ObjectId, i64> = BTreeMap::new();
        let mut saturated = false;
        for (batch, event) in self
            .events
            .log()
            .batches_since(before.events.log().len() as u64)
            .iter()
            .flat_map(|b| b.events.iter().map(move |e| (b.index, e)))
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
                        let poison = if self.events.infects(&dealt, p) {
                            let sum = amount.checked_add(toxic);
                            saturated |= sum.is_none();
                            sum.unwrap_or(i64::MAX)
                        } else {
                            toxic
                        };
                        (CounterTarget::Player(p), "poison", poison)
                    }
                    DamageTarget::Object(o) => {
                        let withered = (dealt.infect || self.events.withers(&dealt))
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
                        .or_else(|| {
                            // CR 113.6. A spell has the keywords that effects give it.
                            let record = before.zones.object(id)?;
                            (record.zone == crate::zones::ZoneId::Stack)
                                .then(|| Board::of(before).live_value(id))
                                .flatten()
                        })
                        .map(|c| facts(&c))
                        .or_else(|| {
                            before
                                .lki
                                .get(id)
                                .map(|r| crate::events::damage_keywords(r.characteristics()))
                        })
                        .or_else(|| {
                            // CR 608.2h. A spell has what it was given on the stack.
                            provider
                                .characteristics(id)
                                .map(|c| crate::events::damage_keywords(&c))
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
                        let mut amount = amount;
                        if kind == "loyalty" {
                            let left = loyalty
                                .entry(target)
                                .or_insert_with(|| before.events.markers().counter(target, kind));
                            amount = before.loyalty_loss(target, *left, amount);
                            *left = left.saturating_sub(amount);
                        }
                        if amount == 0 {
                            continue;
                        }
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
        // CR 614.6, 615.5. Only damage modified by the particular
        // replacement contributes. Replacement grants and prevention
        // consequences participate in ordinary counter and life rules.
        for ((_, target), (result, amount)) in rewards {
            use crate::replacement::DamageResult;
            match result {
                DamageResult::Gain(player) => {
                    if !before.life_prohibited(player, amount) && !self.has_lost(player) {
                        results.push(GameEvent::LifeChange {
                            player,
                            delta: amount,
                        });
                    }
                }
                DamageResult::Counters {
                    actor,
                    kind,
                    remove,
                    ..
                } => {
                    let DamageTarget::Object(object) = target else {
                        continue;
                    };
                    if self.permanents.get(object).is_none() {
                        continue;
                    }
                    let target = CounterTarget::Object(object);
                    if remove {
                        results.push(GameEvent::RemoveCounters {
                            target,
                            kind,
                            amount,
                        });
                    } else {
                        let previous = self.play.hooks.counter_actor.replace(actor);
                        // CR 614.16. No effect puts the counters of combat damage.
                        let cost = self.play.hooks.counter_cost;
                        self.play.hooks.counter_cost |= self.play.hooks.current.is_none();
                        let proposed = self.apply_live_replacements(
                            choices,
                            EventBatch::from_events(vec![GameEvent::AddCounters {
                                target,
                                kind,
                                amount,
                            }]),
                            &mut Vec::new(),
                            &mut BTreeMap::new(),
                            &mut Vec::new(),
                        );
                        self.play.hooks.counter_cost = cost;
                        self.play.hooks.counter_actor = previous;
                        results.extend(proposed?.events().iter().map(|e| e.event().clone()));
                    }
                }
            }
        }
        if !counters.is_empty() {
            // CR 120.4c. No counter event enters a zone or returns a leader.
            let batch = self.apply_live_replacements(
                choices,
                EventBatch::from_events(counters),
                &mut Vec::new(),
                &mut std::collections::BTreeMap::new(),
                &mut Vec::new(),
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
            let gains = before.life_effects(&batch, &mut registry)?;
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
            for id in gains {
                registry.remove(id);
            }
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

    /// REQ-EVENT-001, CR 119.9, 120.3f. Positive gains and negative
    /// changes can share a batch. The gain adjustment ignores a loss.
    #[test]
    fn req_event_001_gain_amount_tracks_lifelink_and_skips_losses() {
        let (mut w, a, _) = board(&["flying", "lifelink"], &[]);
        let card = w.zones.object(a).unwrap().card;
        Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0]
            .abilities
            .push(
                serde_json::from_value(serde_json::json!({
                    "abilityId":"test.gain","kind":"REPLACEMENT",
                    "match":{"event":"LIFE_GAINED","affected":{"ref":"CONTROLLER"}},
                    "replaceWith":[{"op":"MODIFY_EVENT","set":{"multiply":2}}]
                }))
                .unwrap(),
            );
        let session = ChoiceSession::replay(w.clone(), run, &[attack(a)]).unwrap();
        let Status::Done { state, .. } = session.status() else {
            panic!("unexpected decision")
        };
        assert_eq!(state.game.player(P1).unwrap().life(), 24);
        w.emit(
            &mut ChoiceContext::auto_default(),
            EventBatch::from_events(vec![
                GameEvent::LifeChange {
                    player: P1,
                    delta: 4,
                },
                GameEvent::LifeChange {
                    player: P1,
                    delta: -3,
                },
                GameEvent::LifeChange {
                    player: P2,
                    delta: 2,
                },
            ]),
        )
        .unwrap();
        assert_eq!(w.game.player(P1).unwrap().life(), 25);
        assert_eq!(w.game.player(P2).unwrap().life(), 22);
        assert!(w.replacements.gain_only.is_empty());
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

    /// REQ-CAST-001, REQ-DSL-014. CR 702.11b–e. Live rules apply to
    /// trigger placement and activation. A spell may still target it.
    #[test]
    fn req_dsl_014_hexproof_from_abilities_propagates_to_trigger_placement() {
        use crate::casting::{CastKind, CastRequest, targeting_allows};
        let (mut w, a, b) = board(&[], &[]);
        let card = w.zones.object(b).unwrap().card;
        let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
        face.abilities.push(serde_json::from_value(serde_json::json!({
            "kind":"KEYWORD","abilityId":"guard","keyword":"HEXPROOF","params":{"abilitiesOnly":true}
        })).unwrap());
        w.play.rules = w.live_rules().unwrap();
        let mut req = CastRequest {
            object: a,
            caster: P1,
            kind: CastKind::Ability {
                ability_id: "test".into(),
            },
        };
        let target = ChoiceTarget::Object(b);
        assert!(!targeting_allows(&w, &req, a, target));
        req.kind = CastKind::Spell {
            face_index: 0,
            cast_mode: "NORMAL".into(),
        };
        assert!(targeting_allows(&w, &req, a, target));
        let slot = serde_json::from_value(serde_json::json!({
            "slot":0,"min":1,"max":1,"selector":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}
        }))
        .unwrap();
        for (controller, ok) in [(P1, false), (P2, true)] {
            let ctx = super::super::environment::context(controller, a);
            assert_eq!(w.candidates(&ctx, &slot).contains(&target), ok);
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

    mod live_statics {
        use super::*;
        use crate::layers::{LayerCache, StampReason};
        use crate::permanent::AttachTarget;
        use crate::state::GameEnvironment;
        use crate::zones::ZoneId;
        use serde_json::{Value, json};

        fn define(w: &mut World, id: ObjectId, effects: Value, condition: Option<Value>) {
            let key = w.zones.object(id).unwrap().card;
            let def = Arc::make_mut(&mut w.defs).get_mut(&key).unwrap();
            let face = &mut def.faces[0];
            face.card_types = vec!["Creature".into()];
            face.power = Some(ValueExpressionAST::Literal(2));
            face.toughness = Some(ValueExpressionAST::Literal(4));
            face.abilities.clear();
            if !effects.as_array().unwrap().is_empty() {
                if effects[0]["isCDA"] == true {
                    face.power = None;
                    face.toughness = None;
                }
                let mut a =
                    json!({"abilityId":"test.continuous","kind":"STATIC","effects":effects});
                if let Some(gate) = condition {
                    a["condition"] = gate;
                }
                face.abilities.push(serde_json::from_value(a).unwrap());
            }
            w.game.stamp_object(id, StampReason::EntersZone).unwrap();
        }

        /// REQ-LAYER-005. CR 613.6, 613.8. The layer-six grant
        /// depends on the earlier keyword, irrespective of timestamp.
        #[test]
        fn req_layer_005_reshape_tests_attachment_at_its_own_layer() {
            for newer in [false, true] {
                let (mut w, source, target) = board(&[], &[]);
                define(
                    &mut w,
                    target,
                    json!([{
                        "type":"CHAR","layer":"6",
                        "affected":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[
                            {"pred":"SAME_AS","ref":"SELF"},
                            {"pred":"HAS_KEYWORD","keyword":"DEFENDER"}
                        ]},
                        "modification":{"op":"ADD_ABILITY","ability":{
                            "kind":"KEYWORD","abilityId":"test.second","keyword":"REACH"}}
                    }]),
                    None,
                );
                let key = w.zones.object(target).unwrap().card;
                let face = &mut Arc::make_mut(&mut w.defs).get_mut(&key).unwrap().faces[0];
                face.card_types = vec!["Artifact".into()];
                face.subtypes = vec!["Vehicle".into()];
                define(
                    &mut w,
                    source,
                    json!([
                        {"type":"CHAR","layer":"4",
                         "affected":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[
                            {"pred":"SAME_AS","ref":"ENCHANTED"},
                            {"pred":"HAS_SUBTYPE","value":{"name":"Vehicle"}}
                         ]},
                         "modification":{"op":"ADD_TYPES","cardTypes":["Creature"]}},
                        {"type":"CHAR","layer":"6","affected":{"sameAsLayer":"4"},
                         "modification":{"op":"ADD_ABILITY","ability":{
                            "kind":"KEYWORD","abilityId":"test.first","keyword":"DEFENDER"}}}
                    ]),
                    None,
                );
                if newer {
                    w.game
                        .stamp_object(target, StampReason::EntersZone)
                        .unwrap();
                }
                w.rebuild_statics().unwrap();
                let mut cache = LayerCache::new();
                for on in [true, false, true] {
                    if on {
                        w.permanents
                            .attach(source, AttachTarget::Permanent(target))
                            .unwrap();
                    } else {
                        w.permanents.detach(source).unwrap();
                    }
                    w.refresh_statics(&[source]).unwrap();
                    let card = read(&w, target, &mut cache);
                    assert!(card.characteristics.card_types.contains("Artifact"));
                    assert_eq!(card.characteristics.card_types.contains("Creature"), on);
                    assert_eq!(has(&card, "DEFENDER"), on);
                    assert_eq!(has(&card, "REACH"), on);
                }
            }
        }

        /// REQ-LAYER-005. CR 613.1d-f, 613.6, 613.7. A grant
        /// survives removal of the recipient's other abilities. The
        /// original type and printed keyword return on detachment.
        #[test]
        fn req_layer_005_reshape_retains_only_the_new_grant() {
            let (mut w, source, target) = board(&[], &[]);
            define(&mut w, target, json!([]), None);
            let key = w.zones.object(target).unwrap().card;
            Arc::make_mut(&mut w.defs).get_mut(&key).unwrap().faces[0]
                .abilities
                .push(keyword_counter_ability("flying"));
            define(
                &mut w,
                source,
                json!([
                    {"type":"CHAR","layer":"4","affected":{"ref":"ENCHANTED"},
                     "modification":{"op":"SET_TYPES","cardTypes":["Artifact"],"subtypes":["Food"]}},
                    {"type":"CHAR","layer":"6","affected":{"sameAsLayer":"4"},
                     "modification":{"op":"REMOVE_ALL_ABILITIES"}},
                    {"type":"CHAR","layer":"6","affected":{"sameAsLayer":"4"},
                     "modification":{"op":"ADD_ABILITY","ability":{
                        "kind":"KEYWORD","abilityId":"test.shape.grant","keyword":"INDESTRUCTIBLE"
                     }}}
                ]),
                None,
            );
            w.rebuild_statics().unwrap();
            let mut cache = LayerCache::new();
            for on in [true, false, true] {
                if on {
                    w.permanents
                        .attach(source, AttachTarget::Permanent(target))
                        .unwrap();
                } else {
                    w.permanents.detach(source).unwrap();
                }
                w.refresh_statics(&[source]).unwrap();
                let card = read(&w, target, &mut cache);
                assert_eq!(card.characteristics.card_types.contains("Artifact"), on);
                assert_eq!(card.characteristics.subtypes.contains("Food"), on);
                assert_eq!(has(&card, "FLYING"), !on);
                assert_eq!(has(&card, "INDESTRUCTIBLE"), on);
            }
        }

        // REQ-LAYER-001/003/005. CR 613.7a, 613.8a. Each
        // attachment uses its own source. The granted ability exists
        // only while the first attachment supplies it to the second.
        #[test]
        fn req_layer_005_granted_static_follows_both_attachments() {
            for newer in [false, true] {
                let (mut w, source, gear) = board(&[], &[]);
                let key = w.game.issue_card_id().unwrap();
                Arc::make_mut(&mut w.defs).insert(key, defs().remove(0));
                let target = w
                    .zones
                    .create_object(&mut w.ids, key, P1, MoveRequest::new(ZoneKind::Battlefield))
                    .unwrap();
                w.permanents.enter(target, P1, 1).unwrap();
                define(&mut w, target, json!([]), None);
                define(&mut w, gear, json!([]), None);
                let grant = json!({"kind":"STATIC","abilityId":"test.derived","effects":[
                    {"type":"CHAR","layer":"6","affected":{"ref":"EQUIPPED"},"modification":{"op":"ADD_KEYWORD","keyword":"FLYING"}},
                    {"type":"CHAR","layer":"7c","affected":{"ref":"EQUIPPED"},"modification":{"op":"MODIFY_PT","power":3,"toughness":2}}
                ]});
                define(
                    &mut w,
                    source,
                    json!([{"type":"CHAR","layer":"6","affected":{"ref":"ENCHANTED"},
                    "modification":{"op":"ADD_ABILITY","ability":grant}}]),
                    None,
                );
                if newer {
                    w.game.stamp_object(gear, StampReason::EntersZone).unwrap();
                }
                w.permanents
                    .attach(gear, AttachTarget::Permanent(target))
                    .unwrap();
                w.rebuild_statics().unwrap();
                let mut cache = LayerCache::new();
                assert_eq!(pt(&w, target, &mut cache), (2, 4));
                w.permanents
                    .attach(source, AttachTarget::Permanent(gear))
                    .unwrap();
                w.refresh_statics(&[source]).unwrap();
                assert_eq!(pt(&w, target, &mut cache), (5, 6));
                assert!(has(&read(&w, target, &mut cache), "FLYING"));
                assert_eq!(pt(&w, gear, &mut cache), (2, 4));
                let receiver = w.game.timestamps().object_timestamp(gear).unwrap();
                let giver = w.game.timestamps().object_timestamp(source).unwrap();
                assert_eq!(
                    w.game
                        .effects()
                        .iter()
                        .filter(
                            |(_, e)| e.source == Some(gear) && e.timestamp == receiver.max(giver)
                        )
                        .count(),
                    2
                );
                w.permanents.detach(gear).unwrap();
                w.refresh_statics(&[gear]).unwrap();
                assert_eq!(pt(&w, target, &mut cache), (2, 4));
                w.permanents
                    .attach(gear, AttachTarget::Permanent(target))
                    .unwrap();
                w.refresh_statics(&[gear]).unwrap();
                assert_eq!(pt(&w, target, &mut cache), (5, 6));
                assert_eq!(pt(&w, target, &mut LayerCache::new()), (5, 6));
                w.permanents.detach(source).unwrap();
                w.refresh_statics(&[source]).unwrap();
                assert_eq!(pt(&w, target, &mut cache), (2, 4));
                assert!(!has(&read(&w, target, &mut cache), "FLYING"));
                assert!(!w.game.effects().iter().any(|(_, e)| e.source == Some(gear)));
            }
        }

        // REQ-LAYER-005. CR 123.4. A sticker is a live fact about its host.
        #[test]
        fn req_layer_005_stickered_checks_present_host_and_controller() {
            let (mut w, source, other) = board(&[], &[]);
            define(&mut w, other, json!([]), None);
            define(
                &mut w,
                source,
                json!([{"type":"CHAR","layer":"7c","affected":{"ref":"SELF"},"modification":{"op":"MODIFY_PT","power":1,"toughness":1}}]),
                Some(
                    json!({"pred":"COMPARE","cmp":"GE","lhs":{"COUNT":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[{"pred":"HAS_DESIGNATION","kind":"STICKERED"},{"pred":"CONTROLLED_BY","player":{"ref":"CONTROLLER"}}]}},"rhs":{"LITERAL":1}}),
                ),
            );
            w.rebuild_statics().unwrap();
            let mut cache = LayerCache::new();
            assert_eq!(pt(&w, source, &mut cache), (2, 4));
            w.game.stamp_sticker(other, 1).unwrap();
            w.refresh_counts().unwrap();
            assert_eq!(pt(&w, source, &mut cache), (2, 4));
            w.permanents.set_controller(source, P2, 1).unwrap();
            w.refresh_statics(&[source]).unwrap();
            assert_eq!(pt(&w, source, &mut cache), (3, 5));
            w.game.forget_object_stamps(other);
            w.game.stamp_object(other, StampReason::EntersZone).unwrap();
            // A direct ledger mutation bypasses the normal zone-change
            // observer. Refresh the installed count before evaluating it.
            w.refresh_counts().unwrap();
            assert_eq!(pt(&w, source, &mut cache), (2, 4));
        }

        // REQ-LAYER-005. CR 103.1. A control change rebinds "you"
        // independently of the active player.
        #[test]
        fn req_layer_005_starting_player_is_a_fixed_identity() {
            let (mut w, source, other) = board(&[], &[]);
            define(&mut w, other, json!([]), None);
            w.starting_player = Some(P2);
            define(
                &mut w,
                source,
                json!([{"type":"CHAR","layer":"7c","affected":{"ref":"SELF"},
              "modification":{"op":"MODIFY_PT","power":1,"toughness":1}}]),
                Some(
                    json!({"pred":"COMPARE","cmp":"EQ","lhs":{"MEMORY":"controller.startedGame"},"rhs":{"LITERAL":0}}),
                ),
            );
            w.rebuild_statics().unwrap();
            let mut cache = LayerCache::new();
            assert_eq!(pt(&w, source, &mut cache), (3, 5));
            w.permanents.set_controller(source, P2, 1).unwrap();
            w.refresh_statics(&[source]).unwrap();
            assert_eq!(pt(&w, source, &mut cache), (2, 4));
        }

        // REQ-LAYER-005, REQ-ING-009. CR 400.7, 406.3, 607.2a.
        // Hidden exiles and re-entered cards cannot supply an activation.
        #[test]
        fn req_layer_005_linked_activations_are_public_and_generation_scoped() {
            use crate::effects::{FlowHost, Remembered};
            use fineprint_dsl::effect::MemoryStore;
            let (mut w, source, second) = board(&[], &[]);
            let link = "action.linked.exiled.test";
            for donor in [source, second] {
                define(
                    &mut w,
                    donor,
                    json!([{"type":"CHAR","layer":"6","affected":{"ref":"SELF"},"modification":{
                    "op":"GAIN_LINKED_ACTIVATIONS","linkId":link,"cardType":"Artifact"}}]),
                    None,
                );
            }
            let mut exiled = vec![];
            for face_down in [false, true] {
                let key = w.game.issue_card_id().unwrap();
                let mut def = defs().remove(0);
                def.faces[0].card_types = vec!["Artifact".into()];
                def.faces[0].abilities=serde_json::from_value(json!([{
                    "kind":"ACTIVATED","abilityId":"test.public","isManaAbility":true,
                    "cost":[{"cost":"TAP_SOURCE"}],"effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,"params":{"mana":"{R}"}}]
                }])).unwrap();
                Arc::make_mut(&mut w.defs).insert(key, def);
                let mut req = MoveRequest::new(ZoneKind::Exile);
                req.face_down = face_down;
                exiled.push(w.zones.create_object(&mut w.ids, key, P2, req).unwrap());
            }
            let original = exiled[0];
            w.rebuild_statics().unwrap();
            FlowHost::remember(
                &mut w,
                Some(source),
                link,
                MemoryStore::Linked,
                Remembered::Objects(exiled),
            )
            .unwrap();
            w.refresh_statics(&[source]).unwrap();
            assert_eq!(w.activated_abilities(source, None).len(), 1);
            assert!(w.activated_abilities(second, None).is_empty());
            let old_card = w.zones.object(original).unwrap().card;
            w.zones
                .move_object(&mut w.ids, original, MoveRequest::new(ZoneKind::Graveyard))
                .unwrap();
            let other = w.zones.object_of_card(old_card).unwrap();
            w.zones
                .move_object(&mut w.ids, other, MoveRequest::new(ZoneKind::Exile))
                .unwrap();
            w.rebuild_statics().unwrap();
            assert!(w.activated_abilities(source, None).is_empty());
        }

        // REQ-LAYER-003. CR 607.2a, 607.3. Only the same public
        // objects in exile can provide names for the prohibition.
        #[test]
        fn req_layer_003_linked_name_filters_live_public_incarnations() {
            use crate::effects::{FlowHost, Remembered};
            use fineprint_dsl::effect::MemoryStore;
            let (mut w, source, other) = board(&[], &[]);
            let link = "action.linked.exiled.test";
            define(
                &mut w,
                source,
                json!([{"type":"RULE","kind":"PROHIBITION","action":"CAST","ofLinkedName":link,"objects":{"zones":["STACK"]}}]),
                None,
            );
            let key = w.zones.object(source).unwrap().card;
            let AbilityAST::Static(s) =
                &mut Arc::make_mut(&mut w.defs).get_mut(&key).unwrap().faces[0].abilities[0]
            else {
                panic!()
            };
            s.base.link_ids = Some(vec![link.into()]);
            let mut cards = Vec::new();
            for (name, hidden) in [("First", false), ("Second", false), ("Third", true)] {
                let key = w.game.issue_card_id().unwrap();
                let mut def = defs().remove(0);
                def.faces[0].name = name.into();
                Arc::make_mut(&mut w.defs).insert(key, def);
                let mut req = MoveRequest::new(ZoneKind::Exile);
                req.face_down = hidden;
                cards.push(w.zones.create_object(&mut w.ids, key, P2, req).unwrap());
            }
            w.rebuild_statics().unwrap();
            let matches = |w: &World, name: &str| {
                let mut view = crate::interp::InterpEnv::object(w, other).unwrap();
                view.zone = Zone::Stack;
                view.characteristics.names = std::collections::BTreeSet::from([name.to_string()]);
                w.live_rules()
                    .unwrap()
                    .entries(RuleKind::Prohibition)
                    .iter()
                    .any(|entry| w.covers(entry, &view))
            };
            assert!(!matches(&w, "First"));
            FlowHost::remember(
                &mut w,
                Some(source),
                link,
                MemoryStore::Linked,
                Remembered::Objects(cards.clone()),
            )
            .unwrap();
            assert!(matches(&w, "First"));
            assert!(matches(&w, "Second"));
            assert!(!matches(&w, "Third"));
            let card = w.zones.object(cards[0]).unwrap().card;
            w.zones
                .move_object(&mut w.ids, cards[0], MoveRequest::new(ZoneKind::Graveyard))
                .unwrap();
            let next = w.zones.object_of_card(card).unwrap();
            w.zones
                .move_object(&mut w.ids, next, MoveRequest::new(ZoneKind::Exile))
                .unwrap();
            assert!(!matches(&w, "First"));
            assert!(matches(&w, "Second"));
        }

        // REQ-LAYER-003/005. CR 113.10, 613.1f. Donors are live
        // public cards. An ability removed from a donor is unavailable
        // even when its removal has a later timestamp than the grant.
        #[test]
        fn req_layer_005_graveyard_activations_follow_donors() {
            let (mut w, source, lock) = board(&[], &[]);
            define(
                &mut w,
                source,
                json!([{"type":"CHAR","layer":"6","affected":{"ref":"SELF"},
                "modification":{"op":"GAIN_GRAVEYARD_ACTIVATIONS","cards":{"zones":["GRAVEYARD"],"op":"AND","conditions":[
                    {"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}},
                    {"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}}]}}}]),
                None,
            );
            define(&mut w, lock, json!([]), None);
            let mut cache = LayerCache::new();
            let mut check = |w: &World, n| {
                let active = w.activated_abilities(source, None);
                assert_eq!(active.len(), n);
                assert!(active.iter().all(|a| a.base.is_mana_ability == Some(true)));
                assert_eq!(
                    active
                        .iter()
                        .map(|a| &a.base.ability_id)
                        .collect::<std::collections::BTreeSet<_>>()
                        .len(),
                    n
                );
                assert!(!has(&read(w, source, &mut cache), "FLYING"));
            };
            w.rebuild_statics().unwrap();
            check(&w, 0);
            let mut donors = Vec::new();
            for (owner, kind) in [
                (P2, "Artifact"),
                (P1, "Creature"),
                (P1, "Artifact"),
                (P1, "Artifact"),
            ] {
                let key = w.game.issue_card_id().unwrap();
                let mut def = defs().remove(0);
                def.faces[0].card_types = vec![kind.into()];
                def.faces[0].abilities=serde_json::from_value(json!([
                    {"kind":"ACTIVATED","abilityId":"test.foo","isManaAbility":true,
                     "cost":[{"cost":"TAP_SOURCE"}],"effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,"params":{"mana":"{U}"}}]},
                    {"kind":"KEYWORD","abilityId":"test.fly","keyword":"FLYING"}
                ])).unwrap();
                Arc::make_mut(&mut w.defs).insert(key, def);
                let id = w
                    .zones
                    .create_object(
                        &mut w.ids,
                        key,
                        owner,
                        MoveRequest::new(ZoneKind::Graveyard),
                    )
                    .unwrap();
                donors.push(id);
                w.refresh_statics(&[id]).unwrap();
                check(&w, donors.len().saturating_sub(2));
            }
            define(
                &mut w,
                lock,
                json!([{"type":"RULE","kind":"ZONE_RULE","zone":"GRAVEYARD","action":"LOSE_ABILITIES"}]),
                None,
            );
            w.rebuild_statics().unwrap();
            check(&w, 0);
            define(&mut w, lock, json!([]), None);
            w.rebuild_statics().unwrap();
            check(&w, 2);
            w.zones
                .move_object(&mut w.ids, donors[2], MoveRequest::new(ZoneKind::Hand))
                .unwrap();
            w.rebuild_statics().unwrap();
            check(&w, 1);
        }

        // CR 613.5. The scoped, cached and full paths must read the same board.
        fn read(w: &World, id: ObjectId, cache: &mut LayerCache) -> Evaluated {
            let adapter = Board::of(w);
            let env = GameEnvironment::new(&w.game, &adapter);
            let full = crate::layers::evaluate(w.game.effects(), &env, id).unwrap();
            assert_eq!(adapter.live_value(id).as_ref(), Some(&full));
            assert_eq!(cache.evaluate(w.game.effects(), &env, id).unwrap(), full);
            assert_eq!(cache.evaluate(w.game.effects(), &env, id).unwrap(), full);
            full
        }
        // CR 508.1b, 508.4. Even with the same defending seat, an
        // attacker can receive different bonuses based on its destination.
        #[test]
        fn req_layer_005_attack_recipient_tracks_the_actual_destination() {
            use crate::permanent::{AttackState, AttackTarget};
            let (mut w, attacker, source) = board(&[], &[]);
            define(&mut w, attacker, json!([]), None);
            define(
                &mut w,
                source,
                json!([
                    {"type":"CHAR","layer":"7c","affected":{"zones":["BATTLEFIELD"],"pred":"ATTACKING_PLAYER","player":{"ref":"CONTROLLER"}},
                     "modification":{"op":"MODIFY_PT","power":1,"toughness":0}},
                    {"type":"CHAR","layer":"7c","affected":{"zones":["BATTLEFIELD"],"pred":"ATTACKING_LUMINARY","player":{"ref":"CONTROLLER"}},
                     "modification":{"op":"MODIFY_PT","power":0,"toughness":1}}
                ]),
                None,
            );
            let key = w.zones.object(source).unwrap().card;
            for kind in ["Luminary", "Battle"] {
                Arc::make_mut(&mut w.defs).get_mut(&key).unwrap().faces[0].card_types =
                    vec![kind.into()];
                w.rebuild_statics().unwrap();
                for (attack, expected) in [
                    (
                        AttackState::Attacking(Some(AttackTarget::Player(P2))),
                        (3, 4),
                    ),
                    (
                        AttackState::Attacking(Some(AttackTarget::Player(P1))),
                        (2, 4),
                    ),
                    (
                        AttackState::Attacking(Some(AttackTarget::Permanent(source))),
                        if kind == "Luminary" { (2, 5) } else { (2, 4) },
                    ),
                    (AttackState::Attacking(None), (2, 4)),
                    (AttackState::NotAttacking, (2, 4)),
                ] {
                    w.permanents.set_attack(attacker, attack).unwrap();
                    w.refresh_counts().unwrap();
                    assert_eq!(
                        pt(&w, attacker, &mut LayerCache::new()),
                        expected,
                        "{kind} {attack:?}"
                    );
                }
            }
        }

        fn pt(w: &World, id: ObjectId, cache: &mut LayerCache) -> (i64, i64) {
            let c = read(w, id, cache).characteristics;
            (
                literal_of(c.power.as_ref().unwrap()).unwrap(),
                literal_of(c.toughness.as_ref().unwrap()).unwrap(),
            )
        }

        // REQ-LAYER-001/003/005. CR 205.1a, 613.1d, 700.5. The hybrid
        // symbol counts once and a later condition sees the changed type.
        #[test]
        fn req_layer_003_devotion_changes_type_before_creature_count() {
            use fineprint_dsl::mana::ManaCostDSL;
            for reverse in [false, true] {
                let (mut w, source, other) = board(&[], &[]);
                let mut cards = [
                    (
                        source,
                        json!([{"type":"CHAR","layer":"4","affected":{"ref":"SELF"},
                        "modification":{"op":"REMOVE_CARD_TYPES","cardTypes":["Creature"]}}]),
                        json!({"pred":"COMPARE","cmp":"LT","lhs":{"PLAYER_ATTR":{"ref":"CONTROLLER",
                            "attr":{"DEVOTION":[{"name":"green"},{"name":"blue"}]}}},"rhs":{"LITERAL":2}}),
                    ),
                    (
                        other,
                        json!([{"type":"CHAR","layer":"7c","affected":{"ref":"SELF"},
                        "modification":{"op":"MODIFY_PT","power":1,"toughness":0}}]),
                        json!({"pred":"COMPARE","cmp":"GE","lhs":{"COUNT":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}},"rhs":{"LITERAL":2}}),
                    ),
                ];
                if reverse {
                    cards.reverse();
                }
                for (id, effects, condition) in cards {
                    define(&mut w, id, effects, Some(condition));
                    let key = w.zones.object(id).unwrap().card;
                    let face = &mut Arc::make_mut(&mut w.defs).get_mut(&key).unwrap().faces[0];
                    let mana = if id == source {
                        face.card_types.push("Enchantment".into());
                        face.subtypes = vec!["Spirit".into(), "Saga".into()];
                        "{G/U}"
                    } else {
                        "{G}"
                    };
                    face.mana_cost = Some(ManaCostDSL::parse(mana).unwrap());
                }
                let mut cache = LayerCache::new();
                w.rebuild_statics().unwrap();
                for p in [P2, P1, P2] {
                    w.permanents.set_controller(other, p, 2).unwrap();
                    w.refresh_statics(&[other]).unwrap();
                    let c = read(&w, source, &mut cache).characteristics;
                    assert!(c.card_types.contains("Enchantment") && c.subtypes.contains("Saga"));
                    assert_eq!(c.card_types.contains("Creature"), p == P1);
                    assert_eq!(c.subtypes.contains("Spirit"), p == P1);
                    assert_eq!(c.power.is_some(), p == P1);
                    assert_eq!(pt(&w, other, &mut cache).0, if p == P1 { 3 } else { 2 });
                }
            }
        }

        // REQ-CORE-006, REQ-DSL-013. CR 115, 109.5, 608.2b.
        #[test]
        fn req_layer_004_target_limit_uses_grantor_and_spell_kind() {
            use crate::interp::EvalContext;
            let (mut w, source, target) = board(&[], &[]);
            define(
                &mut w,
                source,
                json!([{
                    "type":"RULE","kind":"TARGETING_RULE","sources":"RULE_OPPONENTS",
                    "sourceKind":"SPELL","objects":{"ref":"ENCHANTED"},"keyword":"OTHER"
                }]),
                None,
            );
            define(&mut w, target, json!([]), None);
            w.permanents
                .attach(source, crate::permanent::AttachTarget::Permanent(target))
                .unwrap();
            w.rebuild_statics().unwrap();
            let slot=serde_json::from_value(json!({"slot":0,"min":1,"max":1,"selector":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}})).unwrap();
            let check = |w: &World, p: PlayerId, protected: bool| {
                let mut ctx = EvalContext::new(p);
                ctx.source = Some(source);
                let candidate = ChoiceTarget::Object(target);
                assert!(w.candidates(&ctx, &slot).contains(&candidate));
                assert_eq!(
                    w.spell_candidates(&ctx, &slot).contains(&candidate),
                    !protected
                );
            };
            check(&w, P1, false);
            check(&w, P2, true);
            w.permanents.set_controller(source, P2, 2).unwrap();
            w.refresh_statics(&[source]).unwrap();
            check(&w, P1, true);
            check(&w, P2, false);
            w.permanents.detach(source).unwrap();
            check(&w, P1, false);
        }

        /// REQ-TURN-002, REQ-CORE-006. CR 502.3, 805.4. A controller-only
        /// restriction survives an untap during another player's untap step.
        #[test]
        fn req_layer_003_other_untap_joins_the_step_once() {
            use crate::turn::TurnHost;
            let (mut w, a, b) = board(&[], &[]);
            let other = json!({"type":"RULE","kind":"UNTAP_RULE","objects":{"ref":"SELF"},"during":"OTHER","untaps":true});
            let set = json!({"type":"RULE","kind":"UNTAP_RULE","objects":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"},"during":"OTHER","untaps":true});
            let optional =
                json!({"type":"RULE","kind":"UNTAP_RULE","objects":{"ref":"SELF"},"optional":true});
            let skip =
                json!({"type":"RULE","kind":"UNTAP_RULE","objects":{"ref":"SELF"},"untaps":false});
            define(&mut w, a, json!([other, set, optional, skip]), None);
            define(&mut w, b, json!([]), None);
            w.rebuild_statics().unwrap();
            w.permanents.set_tapped(a, true).unwrap();
            w.permanents.set_tapped(b, true).unwrap();
            w.permanents
                .set_designation(a, "skipUntap", crate::state::DesignationValue::Flag)
                .unwrap();
            assert!(w.untap_options(P1).forced.is_empty());
            assert!(w.untap_options(P1).choosable.is_empty());
            let options = w.untap_options(P2);
            assert_eq!(options.forced, [a, b]);
            assert!(options.choosable.is_empty());
            w.untap(P2, &options.forced, &mut ChoiceContext::auto_default())
                .unwrap();
            for id in [a, b] {
                assert!(!w.permanents.get(id).unwrap().status().tapped);
            }
            assert!(
                w.permanents
                    .get(a)
                    .unwrap()
                    .designation("skipUntap")
                    .is_some()
            );
            w.permanents.set_tapped(a, true).unwrap();
            w.permanents.set_controller(a, P2, 2).unwrap();
            w.refresh_statics(&[a]).unwrap();
            assert!(w.untap_options(P2).forced.is_empty());
            assert_eq!(w.untap_options(P1).forced, [a]);
            w.permanents.set_phased_out(a, true).unwrap();
            assert!(w.untap_options(P1).forced.is_empty());
        }

        // REQ-TURN-002, REQ-CORE-006. CR 502.3.
        #[test]
        fn req_layer_003_untap_limit_is_simultaneous_and_control_scoped() {
            use crate::turn::TurnHost;
            let (mut w, a, b) = board(&[], &[]);
            define(
                &mut w,
                a,
                json!([{"type":"RULE","kind":"UNTAP_RULE",
                "players":{"players":"ALL_PLAYERS"},"objects":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"},"maximum":1}]),
                None,
            );
            define(&mut w, b, json!([]), None);
            w.permanents.set_controller(b, P1, 2).unwrap();
            w.rebuild_statics().unwrap();
            for id in [a, b] {
                w.permanents.set_tapped(id, true).unwrap();
            }
            for selected in [a, b] {
                let mut session = ChoiceSession::start(
                    w.clone(),
                    |world: &mut World, c: &mut ChoiceContext<'_>| {
                        let options = world.untap_options(P1);
                        world.untap(P1, &options.forced, c)
                    },
                )
                .unwrap();
                let request = session.pending().unwrap();
                assert_eq!((request.min, request.max), (1, 1));
                session
                    .submit(
                        request.request_id,
                        ChoiceResponse::SubmitSet {
                            objects: vec![selected],
                        },
                    )
                    .unwrap();
                let Status::Done { state, .. } = session.status() else {
                    panic!("incomplete untap")
                };
                for id in [a, b] {
                    assert_eq!(
                        state.permanents.get(id).unwrap().status().tapped,
                        id != selected
                    );
                }
            }
        }

        // REQ-EVENT-002, REQ-DSL-013. CR 603.2c–d, 603.10.
        // Suppression is checked on individual occurrences. Additional
        // effects are additive after grouping, before trigger limits.
        #[test]
        fn req_layer_004_trigger_modifiers_group_then_count() {
            use crate::triggers::TriggerEvent;
            use fineprint_dsl::ability::EventKind;
            for (batch, limit, expected) in [
                ("ONE_OR_MORE", false, 3),
                ("EACH", false, 6),
                ("ONE_OR_MORE", true, 2),
            ] {
                let (mut w, a, b) = board(&[], &[]);
                let extra = json!({"type":"RULE","kind":"TRIGGER_RULE","action":"ADDITIONAL",
                    "objects":{"ref":"SELF"},"kinds":["ENTERS"],"causes":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}});
                define(&mut w, a, json!([extra, extra]), None);
                define(
                    &mut w,
                    b,
                    json!([{"type":"RULE","kind":"TRIGGER_RULE","action":"SUPPRESS",
                    "kinds":["ENTERS"],"causes":{"ref":"SELF"}}]),
                    None,
                );
                let key = w.zones.object(a).unwrap().card;
                let mut ability = json!({"kind":"TRIGGERED","abilityId":"test.entry",
                    "trigger":{"mode":"EVENT","event":{"kind":"ENTERS","batch":batch,
                        "subject":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}}},
                    "effect":[{"op":"DRAW","player":{"ref":"CONTROLLER"},"count":{"LITERAL":1}}]});
                if limit {
                    ability["limit"] = json!({"perTurn":2});
                }
                Arc::make_mut(&mut w.defs).get_mut(&key).unwrap().faces[0]
                    .abilities
                    .push(serde_json::from_value(ability).unwrap());
                w.rebuild_statics().unwrap();
                let entry =
                    |id| TriggerEvent::new(vec![EventKind::Enters]).with_object(None, Some(id));
                w.detect_events(&[entry(b)]).unwrap();
                assert!(w.play.waiting.is_empty());
                w.detect_events(&[entry(a), entry(b), entry(a)]).unwrap();
                assert_eq!(w.play.waiting.len(), expected);
                if limit {
                    w.detect_events(&[entry(a)]).unwrap();
                    assert_eq!(w.play.waiting.len(), expected);
                }
            }
        }

        // REQ-CORE-006, REQ-DSL-013. CR 603.2d, 605.4a.
        #[test]
        fn req_layer_004_trigger_modifiers_also_apply_to_mana() {
            let (mut w, a, b) = board(&[], &[]);
            define(&mut w, a, json!([]), None);
            define(
                &mut w,
                b,
                json!([{"type":"RULE","kind":"TRIGGER_RULE","action":"ADDITIONAL",
                "objects":{"zones":["BATTLEFIELD"],"pred":"CONTROLLED_BY","player":{"ref":"CONTROLLER"}}}]),
                None,
            );
            let key = w.zones.object(a).unwrap().card;
            Arc::make_mut(&mut w.defs).get_mut(&key).unwrap().faces[0].abilities.push(serde_json::from_value(json!({
                "kind":"TRIGGERED","abilityId":"test.extra","isManaAbility":true,
                "trigger":{"mode":"EVENT","event":{"kind":"ACTIVATED","subject":{"ref":"SELF"}}},
                "effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,"params":{"mana":"{R}"}}]
            })).unwrap());
            w.rebuild_statics().unwrap();
            assert_eq!(w.mana_listeners().len(), 1);
            w.permanents.set_controller(b, P1, 2).unwrap();
            w.refresh_statics(&[b]).unwrap();
            assert_eq!(w.mana_listeners().len(), 2);
        }

        // REQ-LAYER-003/005. CR 113.6b, 109.5. No stamp is required
        // to be supplied by the caller for a graveyard residency.
        #[test]
        fn req_layer_003_graveyard_grant_follows_source_and_condition() {
            let (mut w, first, second) = board(&[], &[]);
            define(&mut w, first, json!([]), None);
            define(&mut w, second, json!([]), None);
            let card = w.game.issue_card_id().unwrap();
            let mut def = defs().remove(0);
            def.faces[0].abilities = serde_json::from_value(json!([
                {"kind":"STATIC","abilityId":"test.graveyard","functionsIn":["GRAVEYARD"],
                "condition":{"pred":"COMPARE","cmp":"GE","lhs":{"COUNT":{"zones":["BATTLEFIELD"],"pred":"CONTROLLED_BY","player":{"ref":"CONTROLLER"}}},"rhs":{"LITERAL":2}},
                "effects":[{"type":"CHAR","layer":"6","affected":{"zones":["BATTLEFIELD"],"pred":"CONTROLLED_BY","player":{"ref":"CONTROLLER"}},"modification":{"op":"ADD_KEYWORD","keyword":"VIGILANCE"}}]},
                {"kind":"STATIC","abilityId":"test.ordinary","effects":[{"type":"CHAR","layer":"6","affected":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"},"modification":{"op":"ADD_KEYWORD","keyword":"HASTE"}}]}
            ])).unwrap();
            Arc::make_mut(&mut w.defs).insert(card, def);
            let id = w
                .zones
                .create_object(&mut w.ids, card, P1, MoveRequest::new(ZoneKind::Graveyard))
                .unwrap();
            let mut cache = LayerCache::new();
            w.rebuild_statics().unwrap();
            let stamp = w.game.timestamps().object_timestamp(id).unwrap();
            assert!(!has(&read(&w, first, &mut cache), "VIGILANCE"));
            for player in [P1, P2, P1] {
                w.permanents.set_controller(second, player, 2).unwrap();
                w.refresh_statics(&[second]).unwrap();
                assert_eq!(w.game.timestamps().object_timestamp(id), Some(stamp));
                for object in [first, second] {
                    let evaluated = read(&w, object, &mut cache);
                    assert_eq!(has(&evaluated, "VIGILANCE"), player == P1);
                    assert!(!has(&evaluated, "HASTE"));
                }
            }
            w.zones
                .move_object(&mut w.ids, id, MoveRequest::new(ZoneKind::Hand))
                .unwrap();
            w.rebuild_statics().unwrap();
            assert!(!has(&read(&w, first, &mut cache), "VIGILANCE"));
        }

        // REQ-LAYER-001/005. CR 305.6-7. Only the land subtype changes.
        #[test]
        fn req_layer_001_land_type_reset_tracks_attachment_and_mana() {
            let (mut w, source, target) = board(&[], &["TRAMPLE"]);
            let mut cache = LayerCache::new();
            let key = w.zones.object(target).unwrap().card;
            let face = &mut Arc::make_mut(&mut w.defs).get_mut(&key).unwrap().faces[0];
            face.card_types = vec!["Land".into(), "Creature".into()];
            face.subtypes = vec!["Forest".into(), "Warrior".into()];
            w.game
                .stamp_object(target, StampReason::EntersZone)
                .unwrap();
            define(
                &mut w,
                source,
                json!([
                    {"type":"CHAR","layer":"4","affected":{"ref":"ENCHANTED"},"modification":{"op":"SET_TYPES","subtypes":["Island"]}},
                    {"type":"CHAR","layer":"6","affected":{"ref":"ENCHANTED"},"modification":{"op":"ADD_KEYWORD","keyword":"FLYING"}}
                ]),
                None,
            );
            w.rebuild_statics().unwrap();
            for attached in [false, true, false] {
                if attached {
                    w.permanents
                        .attach(source, AttachTarget::Permanent(target))
                        .unwrap();
                } else {
                    w.permanents.detach(source).unwrap();
                }
                w.refresh_statics(&[source]).unwrap();
                let c = read(&w, target, &mut cache).characteristics;
                assert!(c.subtypes.contains("Warrior"));
                assert!(c.card_types.contains("Creature"));
                assert_eq!(w.intrinsic_tap(target, "intrinsic:Island"), attached);
                assert_eq!(w.intrinsic_tap(target, "intrinsic:Forest"), !attached);
                let has = |word: &str| {
                    c.abilities
                        .iter()
                        .any(|a| matches!(a,AbilityAST::Keyword(k) if k.keyword == word))
                };
                assert_eq!(has("TRAMPLE"), !attached);
                assert_eq!(has("FLYING"), attached);
            }
        }

        // REQ-LAYER-003, REQ-CORE-006. CR 607.2d, 702.16n.
        #[test]
        fn req_layer_003_aura_protection_exempts_only_its_own_grant() {
            let (mut w, aura, target) = board(&[], &[]);
            define(&mut w, target, json!([]), None);
            let recipient = AttachTarget::Permanent(target);
            w.permanents.attach(aura, recipient).unwrap();
            w.memories.get_mut_or_default(aura).set_persistent_choice(
                "chosenColor",
                crate::memory::ChoiceValue::Color("R".into()),
            );
            for (exempt, protection) in [
                (
                    false,
                    json!({"op":"PROTECTION_FROM_CHOSEN_COLOR","keepGrantingAura":false}),
                ),
                (
                    true,
                    json!({"op":"PROTECTION_FROM_CHOSEN_COLOR","keepGrantingAura":true}),
                ),
                (true, json!({"op":"AURA_PROTECTION","color":"red"})),
            ] {
                define(
                    &mut w,
                    aura,
                    json!([
                        {"type":"CHAR","layer":"5","affected":{"ref":"SELF"},"modification":{"op":"SET_COLORS","chosenColor":true}},
                        {"type":"CHAR","layer":"6","affected":{"ref":"ENCHANTED"},"modification":protection}
                    ]),
                    None,
                );
                w.rebuild_statics().unwrap();
                assert_eq!(
                    w.combat_object(aura).unwrap().characteristics.colors,
                    fineprint_dsl::card::ColorBitmask::RED
                );
                assert!(has(&w.combat_object(target).unwrap(), "PROTECTION"));
                assert_eq!(w.attachment_rules_allow(aura, recipient), exempt);
            }
            let key = w.zones.object(target).unwrap().card;
            let face = &mut Arc::make_mut(&mut w.defs).get_mut(&key).unwrap().faces[0];
            face.abilities.push(
                serde_json::from_value(
                    json!({"kind":"KEYWORD","abilityId":"test.printed","keyword":"PROTECTION",
                "params":{"from":[{"pred":"HAS_COLOR","value":{"name":"red"}}]}}),
                )
                .unwrap(),
            );
            w.rebuild_statics().unwrap();
            assert!(!w.attachment_rules_allow(aura, recipient));
        }

        // REQ-LAYER-003, REQ-CORE-006. CR 607.1, 607.5a, 708.2.
        #[test]
        fn req_layer_003_entry_choices_stay_with_face_up_incarnation() {
            use crate::memory::ChoiceValue;
            let (mut w, source, target) = board(&[], &[]);
            let mut cache = LayerCache::new();
            define(&mut w, target, json!([]), None);
            let card = w.zones.object(target).unwrap().card;
            Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].subtypes =
                vec!["Frog".into()];
            define(
                &mut w,
                source,
                json!([
                    {"type":"CHAR","layer":"4","affected":{"ref":"SELF"},"modification":{"op":"ADD_TYPES","chosenSubtype":true}},
                    {"type":"CHAR","layer":"7c","affected":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"},
                     "modification":{"op":"MODIFY_PT","power":1,"toughness":2,"ofChoice":"chosenType"}}
                ]),
                None,
            );
            w.memories
                .get_mut_or_default(target)
                .set_persistent_choice("chosenType", ChoiceValue::CreatureType("Frog".into()));
            w.rebuild_statics().unwrap();
            assert_eq!(pt(&w, target, &mut cache), (2, 4));
            w.memories
                .get_mut_or_default(source)
                .set_persistent_choice("chosenType", ChoiceValue::CreatureType("Frog".into()));
            w.refresh_statics(&[source]).unwrap();
            assert_eq!(pt(&w, target, &mut cache), (3, 6));
            assert_eq!(pt(&w, source, &mut cache), (3, 6));
            for hidden in [true, false] {
                w.permanents.set_face_down(source, hidden).unwrap();
                w.refresh_statics(&[source]).unwrap();
                assert_eq!(
                    pt(&w, target, &mut cache),
                    if hidden { (2, 4) } else { (3, 6) }
                );
            }
            w.memories
                .get_mut_or_default(source)
                .set_persistent_choice("chosenType", ChoiceValue::CreatureType("Wizard".into()));
            w.refresh_statics(&[source]).unwrap();
            assert_eq!(pt(&w, target, &mut cache), (2, 4));
            assert_eq!(pt(&w, source, &mut cache), (3, 6));
        }

        /// REQ-LAYER-005. CR 613.1e, 613.4c. A count comparing
        /// characteristics sees the results of earlier color changes.
        #[test]
        fn req_layer_005_shared_color_follows_an_earlier_layer() {
            let (mut w, source, other) = board(&[], &[]);
            define(
                &mut w,
                source,
                json!([
                    {"type":"CHAR","layer":"5","affected":{"ref":"SELF"},"modification":{"op":"SET_COLORS","colors":["R"]}},
                    {"type":"CHAR","layer":"7c","affected":{"ref":"SELF"},
                        "modification":{"op":"MODIFY_PT","power":{"COUNT":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[
                            {"op":"NOT","condition":{"pred":"SAME_AS","ref":"SELF"}},
                            {"pred":"SHARES","with":{"ref":"SELF"},"attr":"COLOR"}
                        ]}},"toughness":0}}
                ]),
                None,
            );
            let mut cache = LayerCache::new();
            for (color, n) in [("G", 2), ("R", 3), ("U", 2)] {
                define(
                    &mut w,
                    other,
                    json!([{"type":"CHAR","layer":"5","affected":{"ref":"SELF"},
                    "modification":{"op":"SET_COLORS","colors":[color]}}]),
                    None,
                );
                w.rebuild_statics().unwrap();
                w.refresh_counts().unwrap();
                assert_eq!(pt(&w, source, &mut cache).0, n);
                assert_eq!(pt(&w, source, &mut LayerCache::new()).0, n);
            }
        }

        /// REQ-CORE-001, REQ-LAYER-001/002/003/005. CR 604.3, 113.6a, 613.4a.
        #[test]
        fn req_layer_005_attachment_color_intersection_tracks_the_live_host() {
            for reference in ["EQUIPPED", "ENCHANTED"] {
                let (mut w, source, target) = board(&[], &[]);
                let effects=["green","red"].into_iter().map(|color|json!({
                    "type":"CHAR","layer":"7c","affected":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[
                        {"pred":"SAME_AS","ref":reference},{"pred":"HAS_COLOR","value":{"name":color}}
                    ]},"modification":{"op":"MODIFY_PT","power":1,"toughness":0}
                })).collect::<Vec<_>>();
                define(&mut w, source, json!(effects), None);
                define(
                    &mut w,
                    target,
                    json!([{"type":"CHAR","layer":"5","affected":{"ref":"SELF"},"modification":{"op":"SET_COLORS","colors":["R","G"]}}]),
                    None,
                );
                w.rebuild_statics().unwrap();
                let mut cache = LayerCache::new();
                assert_eq!(pt(&w, target, &mut cache), (2, 4));
                w.permanents
                    .attach(source, AttachTarget::Permanent(target))
                    .unwrap();
                w.game.stamp_object(source, StampReason::Attached).unwrap();
                w.refresh_statics(&[source]).unwrap();
                assert_eq!(pt(&w, target, &mut cache), (4, 4));
                assert_eq!(pt(&w, source, &mut cache), (2, 4));
                w.permanents.detach(source).unwrap();
                w.refresh_statics(&[source]).unwrap();
                assert_eq!(pt(&w, target, &mut cache), (2, 4));
            }
        }

        #[test]
        fn req_layer_005_attachment_values_count_kinds_across_other_objects() {
            let (mut w, a, b) = board(&[], &[]);
            define(&mut w, b, json!([]), None);
            define(
                &mut w,
                a,
                json!([{"type":"CHAR","layer":"7c","affected":{"ref":"EQUIPPED"},
                "modification":{"op":"MODIFY_PT","power":{"AGGREGATE":{"op":"SUM","attr":"COUNTERS","counterKind":"charge",
                    "selector":{"zones":["BATTLEFIELD"],"op":"NOT","condition":{"pred":"SAME_AS","ref":"EQUIPPED"}}}},"toughness":0}}]),
                None,
            );
            w.permanents.attach(a, AttachTarget::Permanent(b)).unwrap();
            w.game.stamp_object(a, StampReason::Attached).unwrap();
            w.rebuild_statics().unwrap();
            let mut cache = LayerCache::new();
            for (id, kind, n, expected) in [
                (b, "charge", 3, 2),
                (a, "oil", 4, 2),
                (a, "charge", 2, 4),
                (a, "charge", 3, 7),
            ] {
                w.execute_one(GameEvent::AddCounters {
                    target: CounterTarget::Object(id),
                    kind: kind.into(),
                    amount: n,
                })
                .unwrap();
                w.refresh_counts().unwrap();
                assert_eq!(pt(&w, b, &mut cache).0, expected);
                assert_eq!(pt(&w, b, &mut LayerCache::new()).0, expected);
            }
        }

        /// REQ-LAYER-005. CR 611.3, 613.4b.
        #[test]
        fn req_layer_005_attachment_values_follow_new_controller() {
            let (mut w, source, recipient) = board(&[], &[]);
            define(&mut w, recipient, json!([]), None);
            let key = w.zones.object(recipient).unwrap().card;
            let face = &mut Arc::make_mut(&mut w.defs).get_mut(&key).unwrap().faces[0];
            face.mana_cost = Some(fineprint_dsl::mana::ManaCostDSL::parse("{2}{R}").unwrap());
            define(
                &mut w,
                source,
                json!([{"type":"CHAR","layer":"7b","affected":{"ref":"EQUIPPED"},
                "modification":{"op":"SET_BASE_PT","power":{"ATTR":{"ref":"EQUIPPED","attr":"MANA_VALUE"}},
                    "toughness":{"PLAYER_ATTR":{"ref":"CONTROLLER_OF","of":{"ref":"EQUIPPED"},"attr":"LIFE"}}}}]),
                None,
            );
            w.game.player_mut(P1).unwrap().set_life(9);
            w.game.player_mut(P2).unwrap().set_life(12);
            w.rebuild_statics().unwrap();
            let mut cache = LayerCache::new();
            assert_eq!(pt(&w, recipient, &mut cache), (2, 4));
            w.permanents
                .attach(source, AttachTarget::Permanent(recipient))
                .unwrap();
            w.game.stamp_object(source, StampReason::Attached).unwrap();
            w.refresh_statics(&[source]).unwrap();
            assert_eq!(pt(&w, recipient, &mut cache), (3, 12));
            w.permanents.set_controller(recipient, P1, 1).unwrap();
            w.refresh_statics(&[recipient]).unwrap();
            assert_eq!(pt(&w, recipient, &mut cache), (3, 9));
            w.permanents.detach(source).unwrap();
            w.refresh_statics(&[source]).unwrap();
            assert_eq!(pt(&w, recipient, &mut cache), (2, 4));
        }

        /// REQ-LAYER-005. CR 611.3a. Check the attachment dynamically.
        #[test]
        fn req_layer_005_opponent_count_scales_attachment_stats() {
            let (mut w, source, recipient) = board(&[], &[]);
            define(&mut w, recipient, json!([]), None);
            define(
                &mut w,
                source,
                json!([{"type":"CHAR","layer":"7c","affected":{"ref":"EQUIPPED"},
                "modification":{"op":"MODIFY_PT","power":{"MEMORY":"controller.opponents"},"toughness":0}}]),
                None,
            );
            w.rebuild_statics().unwrap();
            let mut cache = LayerCache::new();
            assert_eq!(pt(&w, recipient, &mut cache), (2, 4));
            w.permanents
                .attach(source, AttachTarget::Permanent(recipient))
                .unwrap();
            w.game.stamp_object(source, StampReason::Attached).unwrap();
            w.refresh_statics(&[source]).unwrap();
            assert_eq!(pt(&w, recipient, &mut cache), (3, 4));
            w.permanents.detach(source).unwrap();
            w.refresh_statics(&[source]).unwrap();
            assert_eq!(pt(&w, recipient, &mut cache), (2, 4));
        }
        /// REQ-LAYER-001/003. CR 613.4b, 613.4c. Each base component
        /// is independent and modifiers are applied after both assignments.
        #[test]
        fn req_layer_003_single_stat_expires_independently() {
            use crate::turn::TurnHost;
            let (mut w, a, b) = board(&[], &[]);
            define(
                &mut w,
                a,
                json!([
                    {"type":"CHAR","layer":"7b","affected":{"ref":"SELF"},"modification":{"op":"SET_BASE_TOUGHNESS","value":7}},
                    {"type":"CHAR","layer":"7c","affected":{"ref":"SELF"},"modification":{"op":"MODIFY_PT","power":1,"toughness":2}}
                ]),
                None,
            );
            w.rebuild_statics().unwrap();
            let mut cache = LayerCache::new();
            assert_eq!(pt(&w, a, &mut cache), (3, 9));
            let mut ctx = EvalContext::new(P2);
            ctx.source = Some(b);
            ctx.targets = vec![Some(crate::interp::Referent::Object(a))];
            let temp=serde_json::from_value(json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},"effects":[
                {"type":"CHAR","layer":"7b","affected":{"ref":"TARGET","slot":0},"modification":{"op":"SET_BASE_POWER","value":0}}
            ]})).unwrap();
            w.instruction(&mut ChoiceContext::auto_default(), &ctx, &temp)
                .unwrap();
            assert_eq!(pt(&w, a, &mut cache), (1, 9));
            w.end_of_turn_cleanup().unwrap();
            assert_eq!(pt(&w, a, &mut cache), (3, 9));
            for m in [
                json!({"op":"SET_BASE_POWER","value":"0"}),
                json!({"op":"SET_BASE_TOUGHNESS","value":0,"other":false}),
                json!({"op":"SET_BASE_POWER"}),
            ] {
                let part = serde_json::from_value(
                    json!({"type":"CHAR","layer":"7b","affected":{"ref":"SELF"},"modification":m}),
                )
                .unwrap();
                assert!(crate::layers::statics::check_resolved(&[part]).is_err());
            }
        }

        // CR 604.3, 613.4a, 107.1. A printed star uses the same
        // signed expression in hand and on the battlefield.
        #[test]
        fn req_layer_005_mana_symbols_and_opposing_life_recompute_off_board() {
            use fineprint_dsl::mana::ManaCostDSL;
            let (mut w, body) = world(0, 2);
            let hand = w.zones.contents(ZoneId::Hand(P1))[0];
            let mut cache = LayerCache::new();
            let own = json!({"PLAYER_ATTR":{"ref":"CONTROLLER","attr":"LIFE"}});
            let theirs = json!({"MEMORY":"opponent.highestLife"});
            for source in [body, hand] {
                define(
                    &mut w,
                    source,
                    json!([{
                        "type":"CHAR","layer":"7a","isCDA":true,"affected":{"ref":"SELF"},
                        "modification":{"op":"SET_BASE_PT",
                            "power":{"MATH":{"op":"SUB","lhs":own,"rhs":theirs}},
                            "toughness":{"MATH":{"op":"ADD",
                                "lhs":{"AGGREGATE":{"op":"SUM","attr":"MANA_SYMBOLS","color":{"name":"red"},
                                    "selector":{"zones":["BATTLEFIELD"],"pred":"CONTROLLED_BY","player":{"ref":"CONTROLLER"}}}},
                                "rhs":{"MATH":{"op":"DIV_CEIL","lhs":theirs,"rhs":{"LITERAL":2}}}
                            }}
                        }
                    }]),
                    None,
                );
                let key = w.zones.object(source).unwrap().card;
                let face = &mut Arc::make_mut(&mut w.defs).get_mut(&key).unwrap().faces[0];
                face.mana_cost = Some(ManaCostDSL::parse("{X}{R}{U/R}{2/R}").unwrap());
            }
            w.rebuild_statics().unwrap();
            for (life, other, expected) in [(17, 21, (-4, 14)), (11, 10, (1, 8)), (3, -5, (8, 1))] {
                w.game.player_mut(P1).unwrap().set_life(life);
                w.game.player_mut(P2).unwrap().set_life(other);
                w.refresh_counts().unwrap();
                for source in [body, hand] {
                    assert_eq!(pt(&w, source, &mut cache), expected);
                    assert_eq!(pt(&w, source, &mut LayerCache::new()), expected);
                }
            }
        }

        // CR 604.3, 613.4a. An off-board card must see completed draws
        // even when no corresponding static generator is installed.
        #[test]
        fn req_layer_005_draw_count_uses_the_current_turn_ledger() {
            for in_play in [false, true] {
                let (mut w, body) = world(4, 2);
                let hand = w.zones.contents(ZoneId::Hand(P1))[0];
                let mut cache = LayerCache::new();
                let mut sources = vec![hand];
                if in_play {
                    sources.push(body);
                }
                for &id in &sources {
                    define(
                        &mut w,
                        id,
                        json!([{
                            "type":"CHAR","layer":"7a","isCDA":true,"affected":{"ref":"SELF"},
                            "modification":{"op":"SET_BASE_PT",
                                "power":{"HISTORY":{"CARDS_DRAWN_THIS_TURN":{"player":{"ref":"CONTROLLER"}}}},
                                "toughness":4
                            }
                        }]),
                        None,
                    );
                }
                w.rebuild_statics().unwrap();
                for count in 0..=2 {
                    if count > 0 {
                        w.execute_one(GameEvent::Draw { player: P1 }).unwrap();
                    }
                    for &id in &sources {
                        assert_eq!(pt(&w, id, &mut cache), (count, 4));
                    }
                }
                let next = w.game.turn().turn_number() + 1;
                w.game.set_turn_number(next);
                w.refresh_counts().unwrap();
                for &id in &sources {
                    assert_eq!(pt(&w, id, &mut cache), (0, 4));
                }
            }
        }

        // REQ-LAYER-005. CR 402.3, 406.3. Check both ownership and controller
        // changes, including a hidden card that moves from hand to exile.
        #[test]
        fn req_layer_005_opposing_hand_penalty_and_exile_gate() {
            for exile_gate in [false, true] {
                let (mut w, source) = world(0, 2);
                let card = w.zones.contents(ZoneId::Hand(P1))[0];
                let owned = |zone| json!({"COUNT":{"zones":[zone],"pred":"OWNED_BY","player":{"ref":"EACH_OPPONENT"}}});
                let penalty = json!({"MATH":{"op":"MUL","lhs":{"LITERAL":-1},"rhs":owned("HAND")}});
                let change = if exile_gate { json!(2) } else { penalty };
                let condition = exile_gate.then(|| json!({"pred":"COMPARE","cmp":"GE","lhs":owned("EXILE"),"rhs":{"LITERAL":1}}));
                define(
                    &mut w,
                    source,
                    json!([{
                        "type":"CHAR","layer":"7c","affected":{"ref":"SELF"},
                        "modification":{"op":"MODIFY_PT","power":change,"toughness":change}
                    }]),
                    condition,
                );
                w.rebuild_statics().unwrap();
                let mut cache = LayerCache::new();
                assert_eq!(pt(&w, source, &mut cache), (2, 4));
                w.permanents.set_controller(source, P2, 1).unwrap();
                w.refresh_statics(&[source]).unwrap();
                assert_eq!(
                    pt(&w, source, &mut cache),
                    if exile_gate { (2, 4) } else { (0, 2) }
                );
                let mut request = MoveRequest::new(ZoneKind::Exile);
                request.face_down = true;
                w.zones.move_object(&mut w.ids, card, request).unwrap();
                w.rebuild_statics().unwrap();
                let expected = if exile_gate { (4, 6) } else { (1, 3) };
                assert_eq!(pt(&w, source, &mut cache), expected);
                assert_eq!(pt(&w, source, &mut LayerCache::new()), expected);
                w.permanents.set_controller(source, P1, 2).unwrap();
                w.refresh_statics(&[source]).unwrap();
                assert_eq!(pt(&w, source, &mut cache), (2, 4));
            }
        }

        // CR 406.3, 604.3. Hidden cards still have owners, but not even a
        // selector without an explicit FACE_UP guard can read their type.
        #[test]
        fn req_layer_005_exile_counts_never_read_face_down_characteristics() {
            let (mut w, body) = world(0, 4);
            let cards = w.zones.contents(ZoneId::Hand(P1)).to_vec();
            let owner = json!({"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}});
            for source in [body, cards[0]] {
                define(
                    &mut w,
                    source,
                    json!([{
                        "type":"CHAR","layer":"7a","isCDA":true,"affected":{"ref":"SELF"},
                        "modification":{"op":"SET_BASE_PT",
                            "power":{"COUNT":{"zones":["EXILE"],"op":"AND","conditions":[owner,
                                {"pred":"HAS_CARD_TYPE","value":{"name":"Instant"}}]}},
                            "toughness":{"COUNT":{"zones":["EXILE"],"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}}}
                        }
                    }]),
                    None,
                );
            }
            let mut cache = LayerCache::new();
            for (id, face_down, name, expected) in [
                (cards[1], true, "Instant", (0, 1)),
                (cards[2], false, "Instant", (1, 2)),
                (cards[3], false, "Sorcery", (1, 3)),
            ] {
                let key = w.zones.object(id).unwrap().card;
                Arc::make_mut(&mut w.defs).get_mut(&key).unwrap().faces[0].card_types =
                    vec![name.into()];
                let mut request = MoveRequest::new(ZoneKind::Exile);
                request.face_down = face_down;
                w.zones.move_object(&mut w.ids, id, request).unwrap();
                w.rebuild_statics().unwrap();
                for source in [body, cards[0]] {
                    assert_eq!(pt(&w, source, &mut cache), expected);
                }
            }
        }

        // REQ-LAYER-005. CR 604.3, 613.4a, 107.1b. Both players
        // can set the minimum and maximum, even for a negative stat.
        #[test]
        fn req_layer_005_signed_stats_follow_every_player() {
            let (mut w, id) = world(0, 2);
            let id2 = w.zones.contents(ZoneId::Hand(P1))[0];
            let mut cache = LayerCache::new();
            for source in [id, id2] {
                define(
                    &mut w,
                    source,
                    json!([{"type":"CHAR","layer":"7a","isCDA":true,"affected":{"ref":"SELF"},
                    "modification":{"op":"SET_BASE_PT","power":{"MATH":{"op":"SUB","lhs":{"LITERAL":23},"rhs":{"MEMORY":"game.maxLife"}}},"toughness":{"MEMORY":"game.minLife"}}}]),
                    None,
                );
            }
            w.rebuild_statics().unwrap();
            for (first, second) in [(20, 13), (12, 24), (22, 22)] {
                w.game.player_mut(P1).unwrap().set_life(first);
                w.game.player_mut(P2).unwrap().set_life(second);
                w.refresh_counts().unwrap();
                let expected = (23 - first.max(second), first.min(second));
                for object in [id, id2] {
                    assert_eq!(pt(&w, object, &mut cache), expected);
                    assert_eq!(pt(&w, object, &mut LayerCache::new()), expected);
                }
            }
        }

        // REQ-LAYER-005. CR 402.3, 604.3, 613.4a.
        #[test]
        fn req_layer_005_hand_sizes_are_public_across_zones() {
            let (mut w, id) = world(0, 2);
            let in_hand = w.zones.contents(ZoneId::Hand(P1))[0];
            let mut cache = LayerCache::new();
            for source in [id, in_hand] {
                define(
                    &mut w,
                    source,
                    json!([{"type":"CHAR","layer":"7a","isCDA":true,"affected":{"ref":"SELF"},
                    "modification":{"op":"SET_BASE_PT","power":{"MEMORY":"game.handTotal"},"toughness":{"MEMORY":"opponent.largestHand"}}}]),
                    None,
                );
            }
            w.rebuild_statics().unwrap();
            assert_eq!(pt(&w, id, &mut cache), (2, 0));
            w.permanents.set_controller(id, P2, 1).unwrap();
            w.refresh_statics(&[id]).unwrap();
            assert_eq!(pt(&w, id, &mut cache), (2, 2));
            assert_eq!(pt(&w, in_hand, &mut cache), (2, 0));
        }

        /// REQ-LAYER-005. CR 604.3, 613.4a, 613.5. Order of
        /// independent characteristics cannot change either calculation.
        #[test]
        fn req_layer_005_independent_stat_formulas() {
            for reverse in [false, true] {
                let (mut w, body) = world(0, 2);
                let hand = w.zones.contents(ZoneId::Hand(P1))[0];
                let mut cache = LayerCache::new();
                for id in [body, hand] {
                    define(&mut w, id, json!([]), None);
                    let key = w.zones.object(id).unwrap().card;
                    let face = &mut Arc::make_mut(&mut w.defs).get_mut(&key).unwrap().faces[0];
                    face.power = None;
                    face.toughness = None;
                    for (op, value) in [
                        (
                            "SET_BASE_POWER",
                            json!({"COUNT":{"zones":["HAND"],"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}}}),
                        ),
                        (
                            "SET_BASE_TOUGHNESS",
                            json!({"MATH":{"op":"ADD","lhs":{"DISTINCT":{"attr":"CARD_TYPE","selector":{"zones":["BATTLEFIELD"]}}},"rhs":{"LITERAL":3}}}),
                        ),
                    ] {
                        let raw = json!({"kind":"STATIC","abilityId":format!("test.{op}"),
                            "effects":[{"type":"CHAR","layer":"7a","isCDA":true,"affected":{"ref":"SELF"},
                                "modification":{"op":op,"value":value}}]});
                        face.abilities.push(serde_json::from_value(raw).unwrap());
                    }
                    if reverse {
                        face.abilities.reverse();
                    }
                }
                w.rebuild_statics().unwrap();
                assert_eq!(pt(&w, body, &mut cache), (2, 4));
                assert_eq!(pt(&w, hand, &mut cache), (2, 4));
                w.permanents.set_controller(body, P2, 1).unwrap();
                w.refresh_statics(&[body]).unwrap();
                assert_eq!(pt(&w, body, &mut cache), (0, 4));
                assert_eq!(pt(&w, hand, &mut cache), (2, 4));
                w.permanents.set_phased_out(body, true).unwrap();
                w.refresh_statics(&[body]).unwrap();
                assert_eq!(pt(&w, hand, &mut cache), (2, 3));
            }
        }

        // REQ-LAYER-005. CR 604.3, 613.4a.
        #[test]
        fn req_layer_005_formula_counts_in_hand_and_on_battlefield() {
            let (mut w, id) = world(0, 2);
            let mut cache = LayerCache::new();
            let in_hand = w.zones.contents(ZoneId::Hand(P1))[0];
            let count =
                json!({"COUNT":{"zones":["HAND"],"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}}});
            let types =
                json!({"DISTINCT":{"attr":"CARD_TYPE","selector":{"zones":["BATTLEFIELD"]}}});
            let effects = json!([{"type":"CHAR","layer":"7a","isCDA":true,"affected":{"ref":"SELF"},
                "modification":{"op":"SET_BASE_PT","power":count,
                    "toughness":{"MATH":{"op":"ADD","lhs":types,"rhs":{"LITERAL":3}}}}}]);
            for source in [id, in_hand] {
                define(&mut w, source, effects.clone(), None);
            }
            w.rebuild_statics().unwrap();
            assert_eq!(pt(&w, id, &mut cache), (2, 4));
            assert_eq!(pt(&w, in_hand, &mut cache), (2, 4));
            w.permanents.set_controller(id, P2, 1).unwrap();
            w.refresh_statics(&[id]).unwrap();
            assert_eq!(pt(&w, id, &mut cache), (0, 4));
            assert_eq!(pt(&w, in_hand, &mut cache), (2, 4));
            w.permanents.set_phased_out(id, true).unwrap();
            w.refresh_statics(&[id]).unwrap();
            assert_eq!(pt(&w, in_hand, &mut cache), (2, 3));
        }

        /// REQ-LAYER-001/002/003/005, REQ-CORE-006. CR 611.3, 613.1f, 613.4c, 613.7e.
        #[test]
        fn req_layer_005_live_attachments_and_controller_gate() {
            let (mut w, source, other) = board(&[], &[]);
            let card = w.game.issue_card_id().unwrap();
            Arc::make_mut(&mut w.defs).insert(card, defs().remove(0));
            let target = w
                .zones
                .create_object(
                    &mut w.ids,
                    card,
                    P1,
                    MoveRequest::new(ZoneKind::Battlefield),
                )
                .unwrap();
            w.permanents.enter(target, P1, 1).unwrap();
            let mut cache = LayerCache::new();
            define(&mut w, target, json!([]), None);
            define(&mut w, other, json!([]), None);
            let change = json!([{"type":"CHAR","layer":"6","affected":{"ref":"EQUIPPED"},
                "modification":{"op":"ADD_KEYWORD","keyword":"REACH"}},
                {"type":"CHAR","layer":"7c","affected":{"ref":"EQUIPPED"},
                    "modification":{"op":"MODIFY_PT","power":{"MATH":{"op":"MUL","lhs":{"LITERAL":2},
                        "rhs":{"COUNT":{"zones":["BATTLEFIELD"],"pred":"CONTROLLED_BY","player":{"ref":"EACH_OPPONENT"}}}}},"toughness":-1}}]);
            let condition = json!({"op":"AND","conditions":[{"pred":"UNTAPPED"},
                {"pred":"COMPARE","cmp":"GE","lhs":{"PLAYER_ATTR":{"ref":"CONTROLLER","attr":"LIFE"}},"rhs":{"LITERAL":10}}]});
            define(&mut w, source, change, Some(condition));
            w.rebuild_statics().unwrap();
            let check = |w: &World, id, cache: &mut LayerCache, yes| {
                assert_eq!(pt(w, id, cache), if yes { (4, 3) } else { (2, 4) });
                assert_eq!(has(&read(w, id, cache), "REACH"), yes);
            };
            check(&w, target, &mut cache, false);
            for next in [target, other] {
                w.permanents
                    .attach(source, AttachTarget::Permanent(next))
                    .unwrap();
                w.game.stamp_object(source, StampReason::Attached).unwrap();
                w.refresh_statics(&[source]).unwrap();
                check(&w, next, &mut cache, true);
                w.permanents.set_tapped(source, true).unwrap();
                w.refresh_counts().unwrap();
                check(&w, next, &mut cache, false);
                w.permanents.set_tapped(source, false).unwrap();
                w.game.player_mut(P1).unwrap().set_life(9);
                w.refresh_counts().unwrap();
                check(&w, next, &mut cache, false);
                w.game.player_mut(P1).unwrap().set_life(10);
                w.refresh_counts().unwrap();
                check(&w, next, &mut cache, true);
                w.permanents.detach(source).unwrap();
                w.refresh_statics(&[source]).unwrap();
                check(&w, next, &mut cache, false);
            }
        }

        // REQ-LAYER-002/003/005. CR 613.5, 613.6. Count only after grants,
        // and retain a selector that would exclude its own recipients.
        #[test]
        fn req_layer_002_grant_then_count_both_timestamps() {
            for reverse in [false, true] {
                let (mut w, source, other) = board(&[], &[]);
                let keyword = json!({"pred":"HAS_KEYWORD","keyword":"FLYING"});
                let filter = json!({"zones":["BATTLEFIELD"],"op":"NOT","condition":keyword});
                let grant = json!([
                    {"type":"CHAR","layer":"6","affected":filter,"modification":{"op":"ADD_KEYWORD","keyword":"FLYING"}},
                    {"type":"CHAR","layer":"7c","affected":{"sameAsLayer":"6"},"modification":{"op":"MODIFY_PT","power":1,"toughness":1}}
                ]);
                let condition = json!({"pred":"COMPARE","cmp":"EQ","lhs":{"MEMORY":"turn.controllerActive"},"rhs":{"LITERAL":1}});
                let count = json!([{"type":"CHAR","layer":"7c","affected":{"ref":"SELF"},
                    "modification":{"op":"MODIFY_PT","power":{"COUNT":{"zones":["BATTLEFIELD"],"pred":"HAS_KEYWORD","keyword":"FLYING"}},"toughness":0}}]);
                let mut cards = [(source, grant, Some(condition)), (other, count, None)];
                if reverse {
                    cards.reverse();
                }
                for (id, effects, gate) in cards {
                    define(&mut w, id, effects, gate);
                }
                let mut cache = LayerCache::default();
                w.rebuild_statics().unwrap();
                for turn in [P1, P2, P1] {
                    w.game.set_active_player(Some(turn)).unwrap();
                    w.refresh_counts().unwrap();
                    assert_eq!(has(&read(&w, other, &mut cache), "FLYING"), turn == P1);
                    assert_eq!(
                        pt(&w, other, &mut cache),
                        if turn == P1 { (5, 5) } else { (2, 4) }
                    );
                }
            }
        }

        // REQ-LAYER-005. CR 613.1d, 613.5. Attachment counts use the host
        // of the equipment, and attached-object conditions use the reverse link.
        #[test]
        fn req_layer_005_modified_groups_recompute_after_control_and_detach() {
            let (mut w, id, aura) = board(&[], &[]);
            let mut cache = LayerCache::new();
            let bonus = |what: &str, power: i32| {
                json!({"type":"CHAR","layer":"7c",
                "affected":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[{"pred":"IS_CREATURE"},{"pred":"HAS_DESIGNATION","kind":what}]},
                "modification":{"op":"MODIFY_PT","power":power,"toughness":0}})
            };
            define(
                &mut w,
                id,
                json!([
                    bonus("EQUIPPED", 1),
                    bonus("ENCHANTED", 2),
                    bonus("MODIFIED", 4)
                ]),
                None,
            );
            define(&mut w, aura, json!([]), None);
            let key = w.zones.object(aura).unwrap().card;
            let face = &mut Arc::make_mut(&mut w.defs).get_mut(&key).unwrap().faces[0];
            face.card_types = vec!["Enchantment".into()];
            face.subtypes = vec!["Aura".into()];
            w.rebuild_statics().unwrap();
            assert_eq!(pt(&w, id, &mut cache), (2, 4));
            w.permanents
                .attach(aura, AttachTarget::Permanent(id))
                .unwrap();
            w.refresh_statics(&[aura]).unwrap();
            assert_eq!(pt(&w, id, &mut cache), (4, 4));
            w.permanents.set_controller(aura, P1, 4).unwrap();
            w.refresh_statics(&[aura]).unwrap();
            assert_eq!(pt(&w, id, &mut cache), (8, 4));
            let face = &mut Arc::make_mut(&mut w.defs).get_mut(&key).unwrap().faces[0];
            face.card_types = vec!["Artifact".into()];
            face.subtypes = vec!["Equipment".into()];
            w.game.stamp_object(aura, StampReason::EntersZone).unwrap();
            w.refresh_statics(&[aura]).unwrap();
            assert_eq!(pt(&w, id, &mut cache), (7, 4));
            w.permanents.detach(aura).unwrap();
            w.refresh_statics(&[aura]).unwrap();
            assert_eq!(pt(&w, id, &mut cache), (2, 4));
        }
        #[test]
        fn req_layer_005_modification_requires_matching_aura_control() {
            let (mut w, id, aura) = board(&[], &[]);
            let mut cache = LayerCache::new();
            let guard = json!({"pred":"COMPARE","lhs":{"MEMORY":"source.modified"},"cmp":"GE","rhs":{"LITERAL":1}});
            define(
                &mut w,
                id,
                json!([{"type":"CHAR","layer":"7c","affected":{"ref":"SELF"},"modification":{"op":"MODIFY_PT","power":1,"toughness":1}}]),
                Some(guard),
            );
            define(&mut w, aura, json!([]), None);
            let key = w.zones.object(aura).unwrap().card;
            let face = &mut Arc::make_mut(&mut w.defs).get_mut(&key).unwrap().faces[0];
            face.card_types = vec!["Enchantment".into()];
            face.subtypes = vec!["Aura".into()];
            w.permanents
                .attach(aura, AttachTarget::Permanent(id))
                .unwrap();
            w.rebuild_statics().unwrap();
            assert_eq!(pt(&w, id, &mut cache), (2, 4));
            w.permanents.set_controller(aura, P1, 4).unwrap();
            w.refresh_counts().unwrap();
            assert_eq!(pt(&w, id, &mut cache), (3, 5));
            w.permanents.detach(aura).unwrap();
            w.refresh_counts().unwrap();
            assert_eq!(pt(&w, id, &mut cache), (2, 4));
        }
        #[test]
        fn req_layer_005_bidirectional_attachment_counts() {
            let (mut w, id, equipment) = board(&[], &[]);
            let mut cache = LayerCache::new();
            let count = json!({"MEMORY":"source.equipment"});
            let active = json!({"pred":"COMPARE","cmp":"GE","lhs":count,"rhs":{"LITERAL":1}});
            define(
                &mut w,
                id,
                json!([{"type":"CHAR","layer":"7c","affected":{"ref":"SELF"},
                "modification":{"op":"MODIFY_PT","power":count,"toughness":{"MEMORY":"source.auras"}}}]),
                Some(active),
            );
            let attached = json!({"COUNT":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[
                {"pred":"SAME_AS","ref":"EQUIPPED"},{"pred":"IS_CREATURE"}]}});
            define(
                &mut w,
                equipment,
                json!([{"type":"CHAR","layer":"6","affected":{"ref":"EQUIPPED"},
                "modification":{"op":"ADD_KEYWORD","keyword":"REACH"}}]),
                Some(json!({"pred":"COMPARE",
                "cmp":"GE","lhs":attached,"rhs":{"LITERAL":1}})),
            );
            let key = w.zones.object(equipment).unwrap().card;
            let face = &mut Arc::make_mut(&mut w.defs).get_mut(&key).unwrap().faces[0];
            face.card_types = vec!["Artifact".into()];
            face.subtypes = vec!["Equipment".into()];
            w.rebuild_statics().unwrap();
            assert_eq!(pt(&w, id, &mut cache), (2, 4));
            for on in [true, false, true] {
                if on {
                    w.permanents
                        .attach(equipment, AttachTarget::Permanent(id))
                        .unwrap();
                } else {
                    w.permanents.detach(equipment).unwrap();
                }
                w.refresh_statics(&[equipment]).unwrap();
                assert_eq!(pt(&w, id, &mut cache), if on { (3, 4) } else { (2, 4) });
                assert_eq!(has(&read(&w, id, &mut cache), "REACH"), on);
            }
        }

        // REQ-LAYER-005. CR 611.3a. Conditions read this turn and this
        // controller's ledger even when no objects have changed zones.
        #[test]
        fn req_layer_005_ledger_condition_expires() {
            let (mut w, id, _) = board(&[], &[]);
            let mut cache = LayerCache::new();
            let count =
                json!({"HISTORY":{"SPELLS_CAST_THIS_TURN":{"player":{"ref":"CONTROLLER"}}}});
            let condition = json!({"pred":"COMPARE","cmp":"GE","lhs":count,"rhs":{"LITERAL":1}});
            define(
                &mut w,
                id,
                json!([{"type":"CHAR","layer":"7c","affected":{"ref":"SELF"},
                "modification":{"op":"MODIFY_PT","power":3,"toughness":0}}]),
                Some(condition),
            );
            w.rebuild_statics().unwrap();
            for (turn, player, expected) in [(2, P2, 2), (2, P1, 5), (3, P2, 2)] {
                w.game.set_turn_number(turn);
                w.events.history_mut().record_spell_cast(turn, player);
                w.refresh_counts().unwrap();
                assert_eq!(pt(&w, id, &mut cache), (expected, 4));
            }
        }

        // REQ-LAYER-005. CR 613.4c, 613.5. A counter on a permanent is
        // distinct from a counter held by the ability's controller.
        #[test]
        fn req_layer_005_source_and_controller_counters() {
            let (mut w, id, other) = board(&[], &[]);
            // refresh_statics waits for the complete entry batch to be stamped.
            define(&mut w, other, json!([]), None);
            define(
                &mut w,
                id,
                json!([{"type":"CHAR","layer":"7c","affected":{"ref":"SELF"},
                "modification":{"op":"MODIFY_PT","power":{"ATTR":{"ref":"SELF","attr":{"COUNTERS":"charge"}}},
                "toughness":{"PLAYER_ATTR":{"ref":"CONTROLLER","attr":{"COUNTERS":"charge"}}}}}]),
                None,
            );
            let mut cache = LayerCache::new();
            w.rebuild_statics().unwrap();
            assert_eq!(pt(&w, id, &mut cache), (2, 4));
            w.execute_one(GameEvent::AddCounters {
                target: crate::events::CounterTarget::Object(id),
                kind: "charge".into(),
                amount: 3,
            })
            .unwrap();
            w.game.player_mut(P1).unwrap().set_counter("charge", 2);
            w.refresh_counts().unwrap();
            assert_eq!(pt(&w, id, &mut cache), (5, 6));
            w.permanents.set_controller(id, P2, 1).unwrap();
            w.refresh_statics(&[id]).unwrap();
            assert_eq!(pt(&w, id, &mut cache), (5, 4));
        }

        // REQ-DSL-010/013, REQ-LAYER-003. CR 122.5-6. A move
        // cannot remove counters first and discover a prohibited
        // destination afterward. Unrelated kinds are unaffected.
        #[test]
        fn req_layer_003_counter_placement_preserves_source_on_failed_move() {
            use crate::events::CounterTarget;
            let (mut w, from, to) = board(&[], &[]);
            define(&mut w, from, json!([]), None);
            let restrictions = json!([
                {"type":"RULE","kind":"PROHIBITION","action":"PUT_COUNTERS","counterKind":"charge","objects":{"ref":"SELF"}},
                {"type":"RULE","kind":"PROHIBITION","action":"PUT_COUNTERS","counterKind":"poison","players":{"ref":"CONTROLLER"}}
            ]);
            define(&mut w, to, restrictions, None);
            w.permanents
                .attach(from, AttachTarget::Permanent(to))
                .unwrap();
            let add = |target, kind: &str| GameEvent::AddCounters {
                target,
                kind: kind.to_owned(),
                amount: 2,
            };
            w.execute(vec![
                add(CounterTarget::Object(from), "charge"),
                add(CounterTarget::Object(to), "charge"),
                add(CounterTarget::Object(to), "shield"),
                add(CounterTarget::Player(P1), "poison"),
                add(CounterTarget::Player(P2), "poison"),
            ])
            .unwrap();
            assert_eq!(w.events.markers().counter(to, "charge"), 0);
            assert_eq!(w.events.markers().counter(to, "shield"), 2);
            assert_eq!(w.game.player(P1).unwrap().counter("poison"), 2);
            assert_eq!(w.game.player(P2).unwrap().counter("poison"), 0);
            for n in [0, 1] {
                if n == 1 {
                    define(&mut w, to, json!([]), None);
                }
                let run = |world: &mut World, c: &mut ChoiceContext<'_>| {
                    let mut ctx = EvalContext::new(P1);
                    ctx.source = Some(from);
                    let instruction = serde_json::from_value(
                        json!({"op":"MOVE_COUNTERS","from":{"ref":"SELF"},"to":{"ref":"EQUIPPED"},
                        "kind":"charge","count":{"LITERAL":1}}),
                    )
                    .unwrap();
                    crate::effects::execute_counter_instruction(world, c, &ctx, &instruction)
                };
                let session = ChoiceSession::start(w.clone(), run).unwrap();
                let Status::Done { state, .. } = session.status() else {
                    panic!("expected no choices")
                };
                assert_eq!(state.events.markers().counter(from, "charge"), 2 - n);
                assert_eq!(state.events.markers().counter(to, "charge"), n);
            }
        }

        // REQ-LAYER-005. CR 701.37b, 702.112b. Counters are not
        // evidence that the linked designation was gained or lost.
        #[test]
        fn req_layer_005_designation_is_independent_of_counter_count() {
            use crate::designations::DesignationHost;
            use crate::state::DesignationValue;
            for mark in ["Monstrous", "Renowned", "Suspected", "Harnessed"] {
                let (mut w, id, _) = board(&[], &[]);
                let mut cache = LayerCache::new();
                define(
                    &mut w,
                    id,
                    json!([{"type":"CHAR","layer":"7c","affected":{"ref":"SELF"},
                    "modification":{"op":"MODIFY_PT","power":2,"toughness":1}}]),
                    Some(json!({"pred":"HAS_DESIGNATION","kind":mark})),
                );
                w.rebuild_statics().unwrap();
                assert_eq!(pt(&w, id, &mut cache), (2, 4));
                w.set_object_designation(id, mark, Some(DesignationValue::Flag));
                assert_eq!(pt(&w, id, &mut cache), (4, 5));
                w.set_object_designation(id, mark, None);
                assert_eq!(pt(&w, id, &mut cache), (2, 4));
            }
        }

        // REQ-LAYER-005, REQ-DSL-014. CR 702.195a-c. A qualifying
        // permanent counts once even if it satisfies multiple criteria.
        #[test]
        fn req_layer_005_storied_applies_immediately_and_persists() {
            let (mut w, source, third) = board(&[], &[]);
            let card = w.game.issue_card_id().unwrap();
            Arc::make_mut(&mut w.defs).insert(card, defs().remove(0));
            let second = w
                .zones
                .create_object(
                    &mut w.ids,
                    card,
                    P1,
                    MoveRequest::new(ZoneKind::Battlefield),
                )
                .unwrap();
            w.permanents.enter(second, P1, 2).unwrap();
            define(
                &mut w,
                source,
                json!([{"type":"CHAR","layer":"7c","affected":{"ref":"SELF"},
                "modification":{"op":"MODIFY_PT","power":2,"toughness":1}}]),
                Some(
                    json!({"pred":"COMPARE","cmp":"EQ","lhs":{"MEMORY":"controller.enduringStory"},"rhs":{"LITERAL":1}}),
                ),
            );
            define(&mut w, third, json!([]), None);
            define(&mut w, second, json!([]), None);
            for id in [source, second, third] {
                let key = w.zones.object(id).unwrap().card;
                let face = &mut Arc::make_mut(&mut w.defs).get_mut(&key).unwrap().faces[0];
                face.card_types.push("Artifact".into());
                if id == source {
                    face.supertypes.push("Legendary".into());
                    face.abilities.push(
                        serde_json::from_value(
                            json!({"kind":"KEYWORD","keyword":"STORIED","abilityId":"test.story"}),
                        )
                        .unwrap(),
                    );
                }
            }
            w.rebuild_statics().unwrap();
            let mut cache = LayerCache::new();
            assert_eq!(pt(&w, source, &mut cache), (2, 4));
            for player in [P1, P2] {
                w.permanents.set_controller(third, player, 2).unwrap();
                w.refresh_statics(&[third]).unwrap();
                w.check_ascend().unwrap();
                assert_eq!(pt(&w, source, &mut cache), (4, 5));
                assert!(
                    w.game
                        .player(P2)
                        .unwrap()
                        .designation("EnduringStory")
                        .is_none()
                );
            }
        }

        // REQ-LAYER-005. CR 603.6a, 903.3b-d. The snapshot of
        // an entry is immutable, unlike control of a designated leader.
        #[test]
        fn req_layer_005_entry_history_and_live_leader() {
            let (mut w, source) = world(0, 1);
            let mut cache = LayerCache::new();
            let hand = w.zones.contents(ZoneId::Hand(P1))[0];
            define(
                &mut w,
                source,
                json!([{"type":"CHAR","layer":"7c","affected":{"ref":"SELF"},
                "modification":{"op":"MODIFY_PT","power":2,"toughness":1}}]),
                Some(json!({"op":"AND","conditions":[
                    {"pred":"COMPARE","cmp":"EQ","lhs":{"MEMORY":"controller.controlsOwnLeader"},"rhs":{"LITERAL":1}},
                    {"pred":"COMPARE","cmp":"EQ","lhs":{"HISTORY":{"PERMANENTS_ENTERED_THIS_TURN":{"where":{"pred":"IS_CREATURE"}}}},"rhs":{"LITERAL":1}}
                ]})),
            );
            define(&mut w, hand, json!([]), None);
            let card = w.zones.object(hand).unwrap().card;
            w.play.command.leaders.insert(card, P1);
            w.rebuild_statics().unwrap();
            assert_eq!(pt(&w, source, &mut cache), (2, 4));
            assert!(
                w.put_onto_battlefield(&mut ChoiceContext::auto_default(), P1, hand)
                    .unwrap()
            );
            assert_eq!(pt(&w, source, &mut cache), (4, 5));
            let leader = w.zones.object_of_card(card).unwrap();
            Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].card_types =
                vec!["Artifact".into()];
            for (player, expected) in [(P2, (2, 4)), (P1, (4, 5))] {
                w.permanents.set_controller(leader, player, 2).unwrap();
                w.refresh_statics(&[leader]).unwrap();
                assert_eq!(pt(&w, source, &mut cache), expected);
            }
        }

        // REQ-LAYER-005. CR 613.5. Recheck player facts against the
        // affected source's controller, including after control changes.
        #[test]
        fn req_layer_005_half_starting_life_is_not_rounded() {
            let (mut w, a, b) = board(&[], &[]);
            Arc::make_mut(&mut w.format).starting_life = 25;
            define(&mut w, b, json!([]), None);
            define(
                &mut w,
                a,
                json!([{"type":"CHAR","layer":"7c","affected":{"ref":"SELF"},
                "modification":{"op":"MODIFY_PT","power":1,"toughness":1}}]),
                Some(json!({
                    "pred":"COMPARE","cmp":"LE",
                    "lhs":{"MATH":{"op":"MUL","lhs":{"PLAYER_ATTR":{"ref":"CONTROLLER","attr":"LIFE"}},"rhs":{"LITERAL":2}}},
                    "rhs":{"MEMORY":"controller.startingLife"}
                })),
            );
            let mut cache = LayerCache::default();
            w.rebuild_statics().unwrap();
            for (life, expected) in [(13, (2, 4)), (12, (3, 5)), (25, (2, 4))] {
                w.game.player_mut(P1).unwrap().set_life(life);
                w.refresh_counts().unwrap();
                assert_eq!(pt(&w, a, &mut cache), expected);
            }
        }

        #[test]
        fn req_layer_005_player_designations_and_opponent_sizes() {
            use crate::state::DesignationValue::Flag;
            let (mut w, a, b) = board(&[], &[]);
            let mut cache = LayerCache::new();
            w.game.player_mut(P1).unwrap().set_life(6);
            w.game.player_mut(P2).unwrap().set_life(15);
            let guard = json!({"op":"AND","conditions":[
                {"pred":"COMPARE","cmp":"EQ","lhs":{"MEMORY":"game.minLife"},"rhs":{"LITERAL":6}},
                {"pred":"COMPARE","cmp":"EQ","lhs":{"MEMORY":"controller.opponents"},"rhs":{"LITERAL":1}},
                {"pred":"COMPARE","cmp":"EQ","lhs":{"MEMORY":"opponent.maxLife"},"rhs":{"LITERAL":15}},
                {"pred":"COMPARE","cmp":"EQ","lhs":{"MEMORY":"opponent.minLife"},"rhs":{"LITERAL":15}},
                {"pred":"COMPARE","cmp":"EQ","lhs":{"MEMORY":"opponent.maxGraveyard"},"rhs":{"LITERAL":0}},
                {"pred":"COMPARE","cmp":"EQ","lhs":{"MEMORY":"game.minHand"},"rhs":{"LITERAL":0}},
                {"pred":"COMPARE","cmp":"EQ","lhs":{"MEMORY":"game.maxHand"},"rhs":{"LITERAL":0}},
                {"pred":"COMPARE","cmp":"EQ","lhs":{"MEMORY":"game.minGraveyard"},"rhs":{"LITERAL":0}},
                {"pred":"COMPARE","cmp":"EQ","lhs":{"MEMORY":"game.maxGraveyard"},"rhs":{"LITERAL":0}},
                {"pred":"COMPARE","cmp":"EQ","lhs":{"MEMORY":"opponent.minHand"},"rhs":{"LITERAL":0}},
                {"pred":"COMPARE","cmp":"EQ","lhs":{"MEMORY":"opponent.minGraveyard"},"rhs":{"LITERAL":0}},
                {"pred":"COMPARE","cmp":"EQ","lhs":{"MEMORY":"controller.completedDungeon"},"rhs":{"LITERAL":1}},
                {"pred":"PLAYER_HAS_MAX_SPEED","player":{"ref":"CONTROLLER"}},
                {"pred":"COMPARE","cmp":"EQ","lhs":{"MEMORY":"controller.citysBlessing"},"rhs":{"LITERAL":1}},
                {"pred":"COMPARE","cmp":"EQ","lhs":{"MEMORY":"controller.monarch"},"rhs":{"LITERAL":1}},
                {"pred":"COMPARE","cmp":"GE","lhs":{"MEMORY":"opponent.maxCreatures"},"rhs":{"LITERAL":1}}
            ]});
            define(&mut w, b, json!([]), None);
            define(
                &mut w,
                a,
                json!([{"type":"CHAR","layer":"7c","affected":{"ref":"SELF"},
                "modification":{"op":"MODIFY_PT","power":1,"toughness":1}}]),
                Some(guard),
            );
            w.rebuild_statics().unwrap();
            w.game
                .player_mut(P1)
                .unwrap()
                .set_designation("monarch", Flag);
            w.game
                .player_mut(P1)
                .unwrap()
                .set_designation("citysBlessing", Flag);
            w.game
                .player_mut(P1)
                .unwrap()
                .set_designation("completedDungeon", Flag);
            for (speed, wanted) in [(3, (2, 4)), (4, (3, 5))] {
                w.game.player_mut(P1).unwrap().set_counter("speed", speed);
                w.refresh_counts().unwrap();
                assert_eq!(pt(&w, a, &mut cache), wanted);
            }
            w.permanents.set_controller(b, P1, 1).unwrap();
            w.refresh_statics(&[b]).unwrap();
            assert_eq!(pt(&w, a, &mut cache), (2, 4));
        }

        // REQ-CORE-006. CR 510.1a-c. An attacker can bypass its blocker
        // only for damage assignment. It remains blocked and takes damage.
        #[test]
        fn req_layer_003_assignment_uses_toughness_without_unblocking() {
            for bypass in [false, true] {
                let (mut w, a, b) = board(&[], &[]);
                define(&mut w, b, json!([]), None);
                define(
                    &mut w,
                    a,
                    json!([
                        {"type":"RULE","kind":"DAMAGE_ASSIGNMENT","assignment":"TOUGHNESS","objects":{"ref":"SELF"}},
                        {"type":"RULE","kind":"DAMAGE_ASSIGNMENT","assignment":"MAY_AS_UNBLOCKED","objects":{"ref":"SELF"}}
                    ]),
                    None,
                );
                w.rebuild_statics().unwrap();
                let mut session = ChoiceSession::start(w, run).unwrap();
                for answer in [
                    attack(a),
                    ChoiceResponse::SubmitBlockers {
                        blocks: vec![(b, vec![a])],
                    },
                    if bypass {
                        ChoiceResponse::Yes
                    } else {
                        ChoiceResponse::No
                    },
                ] {
                    let req = session.pending().unwrap().request_id;
                    session.submit(req, answer).unwrap();
                }
                let Status::Done { state, .. } = session.status() else {
                    panic!("incomplete combat")
                };
                assert_eq!(
                    state.game.player(P2).unwrap().life(),
                    if bypass { 16 } else { 20 }
                );
                assert_eq!(state.events.markers().damage(a), 2);
                assert_eq!(state.events.markers().damage(b), if bypass { 0 } else { 4 });
                assert!(state.is_blocked(a));
                assert_eq!(DamageHost::facts(state, a).unwrap().power, 2);
            }
        }

        #[test]
        fn req_layer_003_no_assignment_leaves_the_creature_in_combat() {
            use crate::turn::TurnHost;
            for (assignment, expire) in [("NONE", false), ("NONE", true), ("AS_UNBLOCKED", false)] {
                let (mut w, a, b) = board(&[], &[]);
                define(&mut w, b, json!([]), None);
                define(
                    &mut w,
                    a,
                    json!([
                        {"type":"RULE","kind":"DAMAGE_ASSIGNMENT","assignment":"TOUGHNESS","objects":{"ref":"SELF"}}
                    ]),
                    None,
                );
                w.rebuild_statics().unwrap();
                let mut ctx = EvalContext::new(P1);
                ctx.source = Some(a);
                let effect = serde_json::from_value(json!({
                    "op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},
                    "effects":[{"type":"RULE","kind":"DAMAGE_ASSIGNMENT","assignment":assignment,"objects":{"ref":"SELF"}}]
                })).unwrap();
                w.instruction(&mut ChoiceContext::auto_default(), &ctx, &effect)
                    .unwrap();
                if expire {
                    w.end_of_turn_cleanup().unwrap();
                }
                let mut session = ChoiceSession::start(w, run).unwrap();
                for answer in [
                    attack(a),
                    ChoiceResponse::SubmitBlockers {
                        blocks: vec![(b, vec![a])],
                    },
                ] {
                    let request = session.pending().unwrap().request_id;
                    session.submit(request, answer).unwrap();
                }
                let Status::Done { state, .. } = session.status() else {
                    panic!("incomplete combat")
                };
                assert!(state.is_blocked(a));
                assert_eq!(state.events.markers().damage(a), 2);
                assert_eq!(state.events.markers().damage(b), if expire { 4 } else { 0 });
                let life = if assignment == "AS_UNBLOCKED" { 16 } else { 20 };
                assert_eq!(state.game.player(P2).unwrap().life(), life);
                assert_eq!(DamageHost::facts(state, a).unwrap().power, 2);
            }
        }

        // REQ-LAYER-002/005. CR 613.1b. An Aura changes the actual host,
        // and a change in control of the Aura changes the result.
        #[test]
        fn req_layer_002_control_follows_attachment_and_controller() {
            let (mut w, source, target) = board(&[], &[]);
            let mut cache = LayerCache::new();
            define(&mut w, target, json!([]), None);
            define(
                &mut w,
                source,
                json!([{"type":"CHAR","layer":"2","affected":{"ref":"ENCHANTED"},
                "modification":{"op":"SET_SOURCE_CONTROLLER"}}]),
                None,
            );
            w.rebuild_statics().unwrap();
            assert_eq!(read(&w, target, &mut cache).controller, Some(P2));
            w.permanents
                .attach(source, AttachTarget::Permanent(target))
                .unwrap();
            w.refresh_statics(&[source]).unwrap();
            assert_eq!(read(&w, target, &mut cache).controller, Some(P1));
            for (owner, stamp) in [(P2, 3), (P1, 4)] {
                w.permanents.set_controller(source, owner, stamp).unwrap();
                w.refresh_statics(&[source]).unwrap();
                assert_eq!(read(&w, target, &mut cache).controller, Some(owner));
            }
            w.permanents.detach(source).unwrap();
            w.refresh_statics(&[source]).unwrap();
            assert_eq!(read(&w, target, &mut cache).controller, Some(P2));
        }

        // REQ-CORE-006, REQ-LAYER-003. CR 401.5, 502.3, 702.11c.
        // Private knowledge must not grant permission to cast. A prohibition
        // removes a permanent from both sets of untap choices.
        #[test]
        fn req_layer_003_player_rule_scope_and_untap_priority() {
            use crate::casting::{CastKind, CastRequest, targeting_allows};
            use crate::turn::TurnHost;
            let (mut w, source) = world(2, 0);
            let optional =
                json!({"type":"RULE","kind":"UNTAP_RULE","objects":{"ref":"SELF"},"optional":true});
            let abilities = json!([
                optional,
                {"type":"RULE","kind":"ZONE_RULE","action":"LOOK_AT_TOP","zone":"LIBRARY","players":{"ref":"CONTROLLER"}},
                {"type":"RULE","kind":"LIFE_RULE","action":"CANT_GAIN_LIFE","players":{"ref":"EACH_OPPONENT"}},
                {"type":"RULE","kind":"TARGETING_RULE","keyword":"HEXPROOF","target_player":{"ref":"CONTROLLER"},"sources":"OPPONENTS"}
            ]);
            define(&mut w, source, abilities, None);
            w.rebuild_statics().unwrap();
            w.refresh_rules().unwrap();
            assert_eq!(w.untap_options(P1).choosable, [source]);
            assert!(w.untap_options(P1).forced.is_empty());
            assert!(!w.life_prohibited(P1, 1));
            assert!(w.life_prohibited(P2, 1));
            assert!(!w.life_prohibited(P2, -1));
            let (library, seen) = w.library_state(P1);
            assert_eq!(seen[0].get(&0), Some(&library[0]));
            assert!(seen[1].is_empty());
            assert!(w.play.rules.entries(RuleKind::CastPermission).is_empty());
            assert!(w.play.rules.entries(RuleKind::PlayPermission).is_empty());
            for caster in [P1, P2] {
                let req = CastRequest {
                    caster,
                    object: source,
                    kind: CastKind::Ability {
                        ability_id: "ability".into(),
                    },
                };
                assert_eq!(
                    targeting_allows(&w, &req, source, ChoiceTarget::Player(P1)),
                    caster == P1
                );
                assert!(targeting_allows(&w, &req, source, ChoiceTarget::Player(P2)));
            }
            define(
                &mut w,
                source,
                json!([optional,{"type":"RULE","kind":"UNTAP_RULE","objects":{"ref":"SELF"},"untaps":false}]),
                None,
            );
            w.rebuild_statics().unwrap();
            assert!(w.untap_options(P1).choosable.is_empty());
            assert!(w.untap_options(P1).forced.is_empty());
        }

        #[test]
        fn req_layer_003_cast_limit_counts_each_player_independently() {
            let (mut w, source) = world(0, 0);
            define(
                &mut w,
                source,
                json!([{"type":"RULE","kind":"PROHIBITION","action":"CAST",
                "players":{"players":"ALL_PLAYERS"},"maxSpellsPerTurn":2}]),
                None,
            );
            w.game.set_turn_number(4);
            w.rebuild_statics().unwrap();
            let limited = |w: &World, p| {
                w.live_rules()
                    .unwrap()
                    .applying(RuleKind::Prohibition, p)
                    .any(|e| e.action() == Some("CAST"))
            };
            w.events.history_mut().record_spell_cast(4, P1);
            assert!(!limited(&w, P1));
            w.events.history_mut().record_spell_cast(4, P1);
            assert!(limited(&w, P1));
            assert!(!limited(&w, P2));
            w.game.set_turn_number(5);
            assert!(!limited(&w, P1));
        }

        // REQ-LAYER-003/005. CR 702.95a-e. Only the two linked
        // incarnations benefit, and control changes break the pair.
        #[test]
        fn req_layer_005_pair_binds_both_creatures() {
            use crate::state::DesignationValue::Text;
            let (mut w, a, b) = board(&[], &[]);
            let mut cache = LayerCache::new();
            let both = json!({"zones":["BATTLEFIELD"],"op":"OR","conditions":[
                {"pred":"SAME_AS","ref":"SELF"},
                {"pred":"SAME_AS","ref":"LINKED","linkId":"PAIRED"}]});
            define(
                &mut w,
                a,
                json!([{"type":"CHAR","layer":"7c","affected":both,
                "modification":{"op":"MODIFY_PT","power":2,"toughness":1}},
                {"type":"CHAR","layer":"6","affected":both,"modification":{"op":"ADD_ABILITY",
                "ability":{"abilityId":"pair.mana","kind":"ACTIVATED","isManaAbility":true,
                "cost":[{"cost":"TAP_SOURCE"}],"effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add",
                "version":1,"params":{"mana":"{B}"}}]}}}]),
                Some(json!({"pred":"HAS_DESIGNATION","kind":"PAIRED"})),
            );
            define(&mut w, b, json!([]), None);
            w.permanents.set_controller(b, P1, 1).unwrap();
            w.rebuild_statics().unwrap();
            let bind = |w: &mut World, left, right: ObjectId| {
                w.permanents
                    .set_designation(
                        left,
                        "PAIRED",
                        Text(format!("{}:{}", P1.get(), right.get())),
                    )
                    .unwrap();
                w.refresh_counts().unwrap();
            };
            bind(&mut w, a, b);
            assert_eq!(pt(&w, a, &mut cache), (2, 4));
            bind(&mut w, b, a);
            for id in [a, b] {
                assert_eq!(pt(&w, id, &mut cache), (4, 5));
                assert!(!w.activated_abilities(id, None).is_empty());
            }
            w.permanents.set_controller(b, P2, 2).unwrap();
            w.refresh_statics(&[b]).unwrap();
            for id in [a, b] {
                assert_eq!(pt(&w, id, &mut cache), (2, 4));
                assert!(w.activated_abilities(id, None).is_empty());
            }
        }

        // REQ-CORE-006, REQ-LAYER-003. CR 601.2b/f/h, 702.166.
        // A payable sacrifice may fund a discounted cast. Declining it
        // means paying full price, even when a sacrifice was available.
        #[test]
        fn req_layer_003_announced_additional_cost_controls_reduction() {
            use crate::casting::{CastKind, CastRequest};
            use crate::events::Phase;
            use crate::turn::TurnHost;
            use fineprint_dsl::mana::ManaCostDSL;
            let (mut w, body) = world(0, 1);
            w.begin_turn(P1).unwrap();
            w.begin_phase(Phase::PrecombatMain).unwrap();
            define(&mut w, body, json!([]), None);
            let id = w.zones.contents(ZoneId::Hand(P1))[0];
            let req = CastRequest {
                object: id,
                caster: P1,
                kind: CastKind::Spell {
                    cast_mode: "NORMAL".into(),
                    face_index: 0,
                },
            };
            let key = w.zones.object(id).unwrap().card;
            let face = &mut Arc::make_mut(&mut w.defs).get_mut(&key).unwrap().faces[0];
            face.card_types = vec!["Sorcery".into()];
            face.subtypes.clear();
            face.mana_cost = Some(ManaCostDSL::parse("{3}").unwrap());
            face.abilities=serde_json::from_value(json!([
                {"kind":"KEYWORD","keyword":"BARGAIN","abilityId":"test.optional"},
                {"kind":"STATIC","abilityId":"test.discount","functionsIn":["STACK"],
                 "effects":[{"type":"RULE","kind":"COST_REDUCTION","objects":{"ref":"SELF"},"ifAdditional":"BARGAIN",
                    "genericAmount":{"LITERAL":3}}]}
            ])).unwrap();
            assert!(!w.affordable(&req));
            let key = w.zones.object(body).unwrap().card;
            Arc::make_mut(&mut w.defs).get_mut(&key).unwrap().faces[0].card_types =
                vec!["Artifact".into()];
            w.game.stamp_object(body, StampReason::EntersZone).unwrap();
            assert!(w.affordable(&req));
            for choose in [false, true] {
                let run = |world: &mut World, ctx: &mut ChoiceContext<'_>| world.cast(&req, ctx);
                let mut cast = ChoiceSession::start(w.clone(), run).unwrap();
                let mut asked = false;
                while let Some(q) = cast.pending().cloned() {
                    let mut answer = q.default_on_timeout;
                    if let ChoiceResponse::ConfigureCosts { additional, .. } = &mut answer {
                        assert_eq!(additional.as_slice(), &[0]);
                        asked = true;
                        if !choose {
                            additional.clear();
                        }
                    }
                    cast.submit(q.request_id, answer).unwrap();
                }
                assert!(asked);
                let Status::Done { state, .. } = cast.status() else {
                    panic!("incomplete cast")
                };
                assert_eq!(state.play.reversed, !choose);
                assert_eq!(state.play.stack.is_empty(), !choose);
                assert_eq!(
                    state.zones.contents(ZoneId::Graveyard(P1)).len(),
                    usize::from(choose)
                );
            }
        }

        // REQ-CORE-006. CR 115.9a, 601.2f. The target surcharge is
        // zero up to one target. Count repeated selections across slots.
        #[test]
        fn req_layer_003_count_targets_beyond_first() {
            use crate::casting::{CastKind, CastRequest, Proposal};
            use fineprint_dsl::mana::ManaCostDSL;
            let (mut w, body) = world(0, 1);
            define(&mut w, body, json!([]), None);
            let id = w.zones.contents(ZoneId::Hand(P1))[0];
            let req = CastRequest {
                object: id,
                caster: P1,
                kind: CastKind::Spell {
                    cast_mode: "NORMAL".into(),
                    face_index: 0,
                },
            };
            let key = w.zones.object(id).unwrap().card;
            let face = &mut Arc::make_mut(&mut w.defs).get_mut(&key).unwrap().faces[0];
            face.mana_cost = Some(ManaCostDSL::parse("{0}").unwrap());
            face.card_types = vec!["Sorcery".into()];
            face.subtypes.clear();
            face.abilities=serde_json::from_value(json!([{"kind":"STATIC","abilityId":"test.extra","functionsIn":["STACK"],
                "effects":[{"type":"RULE","kind":"COST_INCREASE","objects":{"ref":"SELF"},"perTargetBeyondFirst":true,
                    "cost":[{"cost":"PAY_MANA","mana":"{1}{U}"}]}]}])).unwrap();
            for n in [0usize, 1, 2, 3, 1] {
                let proposal = Proposal {
                    targets: vec![vec![ChoiceTarget::Object(body)]; n],
                    ..Default::default()
                };
                let stages = w.targeted_spell_stages(&req, id, &proposal);
                let extras: Vec<_> = stages
                    .increases
                    .iter()
                    .flat_map(|e| e.modification.cost.iter().flatten())
                    .collect();
                assert_eq!(extras.len(), n.saturating_sub(1));
                assert!(extras.iter().all(|node| json!(node)["mana"] == "{1}{U}"));
            }
        }

        // REQ-CORE-006, REQ-LAYER-003. CR 601.2c, 601.2f. Eligibility
        // and final pricing use the same live characteristics. Discounts
        // from mutually exclusive single targets cannot be combined.
        #[test]
        fn req_layer_003_only_announced_targets_reduce_costs() {
            use crate::casting::{CastKind, CastRequest, Proposal};
            use crate::events::Phase;
            use crate::turn::TurnHost;
            use fineprint_dsl::mana::ManaCostDSL;

            let (mut w, a, b) = board(&[], &[]);
            w.begin_turn(P1).unwrap();
            w.begin_phase(Phase::PrecombatMain).unwrap();
            define(&mut w, a, json!([]), None);
            define(&mut w, b, json!([]), None);
            w.permanents.set_tapped(b, true).unwrap();
            let card = w.game.issue_card_id().unwrap();
            let id = w
                .zones
                .create_object(&mut w.ids, card, P1, MoveRequest::new(ZoneKind::Hand))
                .unwrap();
            let req = CastRequest {
                object: id,
                caster: P1,
                kind: CastKind::Spell {
                    cast_mode: "NORMAL".into(),
                    face_index: 0,
                },
            };
            let set_spell = |w: &mut World, max: u32, tests: &[&str]| {
                let mut d = defs().remove(0);
                let f = &mut d.faces[0];
                f.card_types = vec!["Sorcery".into()];
                f.mana_cost = Some(ManaCostDSL::parse("{2}").unwrap());
                f.subtypes.clear();
                (f.power, f.toughness) = (None, None);
                let run = json!({"kind":"SPELL","abilityId":"test.effect",
                    "targets":[{"slot":0,"min":1,"max":max,"selector":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}}],
                    "effect":[{"op":"EXILE_UNTIL","duration":{"kind":"UNTIL_END_OF_TURN"},
                       "objects":{"zones":["BATTLEFIELD"],"pred":"SAME_AS","ref":"TARGET","slot":0}}]});
                let mut abilities = vec![run];
                for (i, pred) in tests.iter().enumerate() {
                    abilities.push(json!({"kind":"STATIC","abilityId":format!("test.discount{i}"),"functionsIn":["STACK"],
                        "effects":[{"type":"RULE","kind":"COST_REDUCTION","objects":{"ref":"SELF"},
                        "genericAmount":{"LITERAL":if tests.len()==1 {2} else {1}},
                        "ifTargetMatches":{"zones":["BATTLEFIELD"],"pred":pred}}]}));
                }
                f.abilities = serde_json::from_value(Value::Array(abilities)).unwrap();
                Arc::make_mut(&mut w.defs).insert(card, d);
                w.play.rules = w.live_rules().unwrap();
            };
            let reductions = |w: &World, ids: &[ObjectId]| {
                let targets = vec![ids.iter().copied().map(ChoiceTarget::Object).collect()];
                let p = Proposal {
                    targets,
                    ..Proposal::default()
                };
                w.targeted_spell_stages(&req, id, &p).reductions.len()
            };
            set_spell(&mut w, 1, &["TAPPED"]);
            assert!(w.affordable(&req));
            assert_eq!(reductions(&w, &[a]), 0);
            assert_eq!(reductions(&w, &[b]), 1);
            assert_eq!(reductions(&w, &[]), 0);
            for (target, payable) in [(a, false), (b, true)] {
                let run = |world: &mut World, ctx: &mut ChoiceContext<'_>| world.cast(&req, ctx);
                let mut cast = ChoiceSession::start(w.clone(), run).unwrap();
                let mut selected = false;
                while let Some(q) = cast.pending().cloned() {
                    let mut answer = q.default_on_timeout;
                    if let ChoiceResponse::SelectTargets { targets } = &mut answer {
                        *targets = vec![vec![ChoiceTarget::Object(target)]];
                        selected = true;
                    }
                    cast.submit(q.request_id, answer).unwrap();
                }
                assert!(selected);
                let Status::Done { state, .. } = cast.status() else {
                    panic!("incomplete cast")
                };
                assert_eq!(state.play.stack.is_empty(), !payable);
                assert_eq!(state.play.reversed, !payable);
                if payable {
                    // A battlefield source protects existing spells on the stack.
                    // Changing its controller ends protection for the old player.
                    use crate::effects::Prohibited;
                    let mut live = state.clone();
                    let protects = json!([{"type":"RULE","kind":"PROHIBITION","action":"COUNTER",
                        "objects":{"zones":["STACK"],"pred":"CONTROLLED_BY","player":{"ref":"CONTROLLER"}}}]);
                    define(&mut live, a, protects, None);
                    live.rebuild_statics().unwrap();
                    let spell = live.zones.contents(ZoneId::Stack)[0];
                    assert!(live.prohibited(&Prohibited::Counter(spell)));
                    live.permanents.set_controller(a, P2, 2).unwrap();
                    live.refresh_statics(&[a]).unwrap();
                    assert!(!live.prohibited(&Prohibited::Counter(spell)));
                }
            }
            w.permanents.set_tapped(b, false).unwrap();
            assert!(!w.affordable(&req));
            w.permanents.set_tapped(b, true).unwrap();
            set_spell(&mut w, 1, &["TAPPED", "UNTAPPED"]);
            assert!(!w.affordable(&req));
            set_spell(&mut w, 2, &["TAPPED", "UNTAPPED"]);
            assert!(w.affordable(&req));
            assert_eq!(reductions(&w, &[a, b]), 2);
            w.permanents.set_tapped(a, true).unwrap();
            assert_eq!(reductions(&w, &[a, b]), 1);
            assert!(!w.affordable(&req));

            w.permanents.set_tapped(a, false).unwrap();
            // The same proposal must satisfy the discount and avoid
            // the opposing surcharge. Choosing the opponent's source
            // as a second target still incurs its tax exactly once.
            define(
                &mut w,
                b,
                json!([{"type":"RULE","kind":"COST_INCREASE",
                "objects":{"zones":["STACK"]},"players":{"ref":"EACH_OPPONENT"},
                "genericAmount":{"LITERAL":1},"ifTargetMatches":{"zones":["BATTLEFIELD"],"pred":"SAME_AS","ref":"SELF"}}]),
                None,
            );
            w.rebuild_statics().unwrap();
            set_spell(&mut w, 2, &["TAPPED"]);
            assert!(!w.affordable(&req), "every discounted choice is taxed");
            let increases = |w: &World, ids: &[ObjectId]| {
                let targets = vec![ids.iter().copied().map(ChoiceTarget::Object).collect()];
                let p = Proposal {
                    targets,
                    ..Proposal::default()
                };
                w.targeted_spell_stages(&req, id, &p).increases.len()
            };
            assert_eq!(increases(&w, &[a]), 0);
            assert_eq!(increases(&w, &[b]), 1);
            assert_eq!(increases(&w, &[a, b]), 1);
            w.permanents.set_tapped(a, true).unwrap();
            assert!(w.affordable(&req), "another discounted target avoids tax");
            w.permanents.set_tapped(a, false).unwrap();
            define(&mut w, b, json!([]), None);
            w.rebuild_statics().unwrap();
            let key = w.zones.object(b).unwrap().card;
            Arc::make_mut(&mut w.defs).get_mut(&key).unwrap().faces[0]
                .abilities
                .push(keyword_counter_ability("SHROUD"));
            set_spell(&mut w, 1, &["TAPPED"]);
            assert!(!w.affordable(&req), "the only tapped target has shroud");
        }

        /// REQ-EVENT-002, REQ-CORE-006. An attack and a block stay with
        /// the declaring objects, even across control changes. Combat
        /// history expires before turn history.
        #[test]
        fn req_event_002_declaration_history_expires_by_interval() {
            use crate::interp::InterpEnv;
            use crate::turn::TurnHost;
            let (mut w, a, b) = board(&[], &[]);
            let attack = Declaration::from([(a, AttackTarget::Player(P2))]);
            let block = BlockEvents {
                blocks: vec![b],
                ..Default::default()
            };
            w.remember_declaration(&attack);
            w.queue_block_triggers(&block);
            assert!(w.play.combat_declarations.is_empty());
            let card = w.zones.object(a).unwrap().card;
            let definition = Arc::make_mut(&mut w.defs).get_mut(&card).unwrap();
            definition.faces[0].abilities = vec![serde_json::from_value(json!({
                "kind":"TRIGGERED","abilityId":"probe","effect":[],
                "trigger":{"mode":"PHASE_STEP","step":"END_OF_COMBAT","whose":{"players":"ALL_PLAYERS"}},
                "interveningIf":{"op":"OR","conditions":[
                    {"pred":"HAS_DESIGNATION","kind":"attackedThisCombat"},
                    {"pred":"HAS_DESIGNATION","kind":"blockedThisCombat"},
                    {"pred":"HAS_DESIGNATION","kind":"blockedThisTurn"}
                ]}
            })).unwrap()];
            let checkpoint = |w: &World| {
                let mut bytes = Vec::new();
                w.play.encode(&w.permanents, &mut bytes);
                bytes
            };
            let before = checkpoint(&w);
            let mut replay = w.clone();
            for state in [&mut w, &mut replay] {
                state.remember_declaration(&attack);
                state.queue_block_triggers(&block);
                state.permanents.set_controller(a, P2, 3).unwrap();
                assert!(
                    state
                        .object(a)
                        .unwrap()
                        .designations
                        .contains("attackedThisCombat")
                );
                assert!(
                    !state
                        .object(a)
                        .unwrap()
                        .designations
                        .contains("blockedThisCombat")
                );
                assert!(
                    state
                        .object(b)
                        .unwrap()
                        .designations
                        .contains("blockedThisCombat")
                );
            }
            assert_ne!(before, checkpoint(&w));
            assert_eq!(checkpoint(&w), checkpoint(&replay));
            w.finish_combat();
            assert!(
                !w.object(a)
                    .unwrap()
                    .designations
                    .contains("attackedThisCombat")
            );
            assert!(
                !w.object(b)
                    .unwrap()
                    .designations
                    .contains("blockedThisCombat")
            );
            assert!(
                w.object(b)
                    .unwrap()
                    .designations
                    .contains("blockedThisTurn")
            );
            w.begin_turn(P2).unwrap();
            assert!(w.play.combat_declarations.is_empty());
        }

        #[test]
        fn req_event_002_first_attack_tracks_object_across_combat() {
            use crate::turn::TurnHost;
            let (mut w, a, b) = board(&[], &[]);
            let card = w.zones.object(b).unwrap().card;
            Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].abilities.push(
                serde_json::from_value(json!({
                    "kind":"TRIGGERED","abilityId":"first",
                    "trigger":{"mode":"EVENT","event":{"kind":"ATTACKS","filters":{"firstAttack":true}}},
                    "effect":[{"op":"DRAW","player":{"ref":"CONTROLLER"},"count":{"LITERAL":1}}]
                })).unwrap(),
            );
            let attack = |w: &mut World, id, attacker, defender, first| {
                w.queue_attack_triggers(&Declaration::from([(id, AttackTarget::Player(defender))]));
                let event = w.play.combat.triggers.pop().unwrap();
                assert_eq!(
                    event.fields["attackingPlayer"],
                    EventField::Player(attacker)
                );
                assert_eq!(
                    event.fields["firstAttack"],
                    EventField::Value(fineprint_dsl::ability::FilterValue::Bool(first))
                );
            };
            attack(&mut w, a, P1, P2, true);
            w.finish_combat();
            w.permanents.set_controller(a, P2, 3).unwrap();
            attack(&mut w, a, P2, P1, false);
            attack(&mut w, b, P2, P1, true);
            w.begin_turn(P2).unwrap();
            attack(&mut w, a, P2, P1, true);
        }

        // REQ-CORE-006, REQ-NFR-006. CR 508.1, 508.4, 608.2i.
        #[test]
        fn req_layer_003_attack_history_uses_declarations_and_combat_boundaries() {
            use crate::turn::TurnHost;
            let (mut w, a, b) = board(&[], &[]);
            let first = Declaration::from([(a, AttackTarget::Player(P2))]);
            w.remember_declaration(&first);
            assert!(w.play.attack_history.is_empty());
            assert!(w.play.combat_power.is_empty());
            define(
                &mut w,
                a,
                json!([{"type":"RULE","kind":"COST_REDUCTION","objects":{"zones":["STACK"]},
                "genericAmount":{"MEMORY":"controller.declaredAttackers"}}]),
                None,
            );
            define(
                &mut w,
                b,
                json!([{"type":"RULE","kind":"COST_REDUCTION","objects":{"zones":["STACK"]},
                "genericAmount":{"MEMORY":"combat.attackedPower"}}]),
                None,
            );
            w.remember_declaration(&first);
            w.permanents.set_controller(a, P2, 3).unwrap();
            assert_eq!(w.attack_fact(P1, "combat.attackedPower"), Some(2));
            assert_eq!(w.attack_fact(P1, "controller.declaredAttackers"), Some(1));
            assert_eq!(w.attack_fact(P2, "controller.declaredAttackers"), Some(0));
            w.finish_combat();
            assert_eq!(w.attack_fact(P1, "combat.attackedPower"), Some(0));
            w.remember_declaration(&Declaration::from([
                (a, AttackTarget::Player(P1)),
                (b, AttackTarget::Player(P1)),
            ]));
            assert_eq!(w.attack_fact(P2, "combat.attackedPower"), Some(4));
            assert_eq!(w.attack_fact(P2, "controller.declaredAttackers"), Some(2));
            assert_eq!(w.attack_fact(P2, "controller.attackedOpponents"), Some(1));
            assert_eq!(w.attack_fact(P1, "turn.attackers"), Some(2));
            assert_eq!(w.attack_fact(P1, "controller.attackedOpponents"), Some(1));
            w.begin_turn(P2).unwrap();
            assert!(w.play.attack_history.is_empty());
            assert!(w.play.combat_power.is_empty());
        }

        // REQ-LAYER-003. CR 607.2d. A name selected on entry belongs
        // to one rules source. Neither absence nor a different name matches.
        #[test]
        fn req_layer_003_named_price_and_activation_match_the_live_choice() {
            use crate::casting::{CastKind, CastRequest};
            use crate::memory::ChoiceValue;
            let (mut w, body) = world(0, 1);
            let id = w.zones.contents(ZoneId::Hand(P1))[0];
            define(
                &mut w,
                body,
                json!([
                    {"type":"RULE","kind":"COST_REDUCTION","objects":{"zones":["STACK"]},"ofChoice":"chosenName","genericAmount":{"LITERAL":1}},
                    {"type":"RULE","kind":"PROHIBITION","action":"ACTIVATE","objects":{"zones":["HAND","BATTLEFIELD"]},"ofChoice":"chosenName","exceptManaAbilities":true}
                ]),
                None,
            );
            define(&mut w, id, json!([]), None);
            let key = w.zones.object(id).unwrap().card;
            Arc::make_mut(&mut w.defs).get_mut(&key).unwrap().faces[0].name =
                "Synthetic Candidate".into();
            let req = CastRequest {
                object: id,
                caster: P1,
                kind: CastKind::Spell {
                    cast_mode: "NORMAL".into(),
                    face_index: 0,
                },
            };
            for (name, applies) in [
                (None, false),
                (Some("Synthetic Candidate"), true),
                (Some("Synthetic Alternate"), false),
            ] {
                if let Some(name) = name {
                    w.memories
                        .get_mut_or_default(body)
                        .set_persistent_choice("chosenName", ChoiceValue::CardName(name.into()));
                }
                w.play.rules = w.live_rules().unwrap();
                assert_eq!(
                    w.spell_stages(&req, id).reductions.len(),
                    usize::from(applies)
                );
                let view = crate::interp::InterpEnv::object(&w, id).unwrap();
                assert_eq!(
                    w.play
                        .rules
                        .entries(RuleKind::Prohibition)
                        .iter()
                        .any(|entry| w.covers(entry, &view)),
                    applies
                );
            }
        }

        // REQ-CORE-006, REQ-LAYER-003. CR 607.2d, 601.2f.
        #[test]
        fn req_layer_003_type_discount_requires_matching_spell_and_choice() {
            use crate::casting::{CastKind, CastRequest};
            use crate::memory::ChoiceValue;
            let (mut w, body) = world(0, 1);
            let id = w.zones.contents(ZoneId::Hand(P1))[0];
            define(
                &mut w,
                body,
                json!([{"type":"RULE","kind":"COST_REDUCTION","objects":{"zones":["STACK"],"pred":"IS_CREATURE"},"ofChoice":"chosenType","genericAmount":{"LITERAL":2}}]),
                None,
            );
            define(&mut w, id, json!([]), None);
            let key = w.zones.object(id).unwrap().card;
            Arc::make_mut(&mut w.defs).get_mut(&key).unwrap().faces[0].subtypes =
                vec!["Frog".into()];
            let req = CastRequest {
                object: id,
                caster: P1,
                kind: CastKind::Spell {
                    cast_mode: "NORMAL".into(),
                    face_index: 0,
                },
            };
            for (ty, count) in [(None, 0), (Some("Frog"), 1), (Some("Wizard"), 0)] {
                if let Some(ty) = ty {
                    w.memories
                        .get_mut_or_default(body)
                        .set_persistent_choice("chosenType", ChoiceValue::CreatureType(ty.into()));
                }
                w.play.rules = w.live_rules().unwrap();
                assert_eq!(w.spell_stages(&req, id).reductions.len(), count);
            }
        }

        // REQ-CORE-006. CR 601.2f. A cost reduction reads current controlled
        // objects. It is not a fixed discount remembered by a card in hand.
        #[test]
        fn req_layer_003_counted_spell_cost() {
            use crate::casting::{CastKind, CastRequest};
            let (mut w, body) = world(0, 1);
            let id = w.zones.contents(ZoneId::Hand(P1))[0];
            define(&mut w, body, json!([]), None);
            let key = w.zones.object(id).unwrap().card;
            let face = &mut Arc::make_mut(&mut w.defs).get_mut(&key).unwrap().faces[0];
            face.abilities=serde_json::from_value(json!([{"kind":"STATIC","abilityId":"test.discount","functionsIn":["STACK"],
                "effects":[{"type":"RULE","kind":"COST_REDUCTION","objects":{"ref":"SELF"},
                     "genericAmount":{"MATH":{"op":"MUL","lhs":{"LITERAL":2},"rhs":{"COUNT":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[
                     {"pred":"IS_CREATURE"},{"pred":"CONTROLLED_BY","player":{"ref":"CONTROLLER"}}]}}}}}]}])).unwrap();
            let req = CastRequest {
                object: id,
                caster: P1,
                kind: CastKind::Spell {
                    cast_mode: "NORMAL".into(),
                    face_index: 0,
                },
            };
            let stage = w.spell_stages(&req, id);
            let cost = stage.reductions[0].modification.cost.as_ref().unwrap();
            assert_eq!(json!(cost)[0]["mana"], "{2}");
            w.permanents.set_controller(body, P2, 1).unwrap();
            assert!(w.spell_stages(&req, id).reductions.is_empty());
        }

        // REQ-LAYER-003. CR 611.3a, 613.1f. A granted mana activation is
        // available only on the attached permanent.
        #[test]
        fn req_layer_003_quoted_activation_tracks_equipment() {
            let (mut w, source, target) = board(&[], &[]);
            let ability = json!({"kind":"ACTIVATED","abilityId":"test.granted","isManaAbility":true,
                "cost":[{"cost":"TAP_SOURCE"}],"effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add",
                "version":1,"params":{"mana":"{B}"}}]});
            define(&mut w, target, json!([]), None);
            define(
                &mut w,
                source,
                json!([{"type":"CHAR","layer":"6","affected":{"ref":"EQUIPPED"},
                "modification":{"op":"ADD_ABILITY","ability":ability}}]),
                None,
            );
            w.rebuild_statics().unwrap();
            let available = |w: &World, id| {
                w.activated_abilities(id, None)
                    .iter()
                    .any(|a| a.base.is_mana_ability == Some(true))
            };
            assert!(!available(&w, target));
            w.permanents
                .attach(source, AttachTarget::Permanent(target))
                .unwrap();
            w.refresh_statics(&[source]).unwrap();
            assert!(available(&w, target));
            assert!(!available(&w, source));
            w.permanents.detach(source).unwrap();
            w.refresh_statics(&[source]).unwrap();
            assert!(!available(&w, target));
        }

        // CR 201.5a, 400.7, 608.2h. Granted abilities on the stack and their
        // copies retain both objects even if the grant ends or changes hosts.
        #[test]
        fn req_layer_005_grant_source_survives_detach_but_not_reentry() {
            use crate::api::host::environment::context;
            use crate::events::ZoneChangeCause;
            use crate::interp::{Referent, resolve_reference};
            use fineprint_dsl::expr::ReferenceAST as Ref;
            let (mut w, grantor, recipient) = board(&[], &[]);
            define(&mut w, recipient, json!([]), None);
            define(
                &mut w,
                grantor,
                json!([{"type":"CHAR","layer":"6","affected":{"ref":"EQUIPPED"},
                "modification":{"op":"ADD_ABILITY","ability":{
                    "kind":"ACTIVATED","abilityId":"test.bound",
                    "cost":[{"cost":"TAP_OBJECTS","count":{"LITERAL":1},
                        "selector":{"ref":"GRANT_SOURCE"}}],
                    "effect":[{"op":"MOVE","objects":{"ref":"GRANT_SOURCE"},"toZone":"HAND"}]
                }}}]),
                None,
            );
            let attach = |w: &mut World, id| {
                w.permanents
                    .attach(id, AttachTarget::Permanent(recipient))
                    .unwrap();
                w.refresh_statics(&[id]).unwrap();
            };
            w.rebuild_statics().unwrap();
            attach(&mut w, grantor);
            let copy = json!(fineprint_dsl::ability::AbilityAST::Activated(
                w.activated_abilities(recipient, None)[0].clone()
            ));
            let named: Ref = serde_json::from_value(copy["effect"][0]["objects"].clone()).unwrap();
            assert_eq!(
                named,
                Ref::GrantSource {
                    object: Some(grantor.get())
                }
            );
            assert_eq!(copy["cost"][0]["selector"], copy["effect"][0]["objects"]);
            let read = |w: &World, r: &Ref| {
                resolve_reference(w, &context(P2, recipient), r)
                    .unwrap()
                    .items
            };
            assert_eq!(read(&w, &Ref::SelfRef), [Referent::Object(recipient)]);
            assert_eq!(read(&w, &Ref::Controller), [Referent::Player(P2)]);
            assert_eq!(
                read(
                    &w,
                    &Ref::ControllerOf {
                        of: Box::new(named.clone())
                    }
                ),
                [Referent::Player(P1)]
            );
            assert_eq!(
                read(
                    &w,
                    &Ref::OwnerOf {
                        of: Box::new(named.clone())
                    }
                ),
                [Referent::Player(P1)]
            );
            w.permanents.detach(grantor).unwrap();
            w.refresh_statics(&[grantor]).unwrap();
            assert!(w.activated_abilities(recipient, None).is_empty());
            assert_eq!(read(&w, &named), [Referent::Object(grantor)]);
            let exiled = w
                .move_card(grantor, ZoneKind::Exile, None, ZoneChangeCause::Exile)
                .unwrap();
            let next = w
                .move_card(
                    exiled,
                    ZoneKind::Battlefield,
                    Some(P1),
                    ZoneChangeCause::Other,
                )
                .unwrap();
            attach(&mut w, next);
            let again = json!(fineprint_dsl::ability::AbilityAST::Activated(
                w.activated_abilities(recipient, None)[0].clone()
            ));
            assert_eq!(again["cost"][0]["selector"]["grantObject"], next.get());
            assert!(!read(&w, &named).contains(&Referent::Object(next)));
        }

        // REQ-LAYER-005, REQ-CORE-006. CR 700.8a-b, 700.5, 305.6.
        // Greedily assigning the first creature as Cleric gives the wrong party size.
        #[test]
        fn req_layer_005_party_devotion_and_power_aggregates() {
            let (mut w, one, two) = board(&[], &[]);
            let mut cache = LayerCache::new();
            let party = json!({"MEMORY":"controller.partySize"});
            let devotion = json!({"PLAYER_ATTR":{"ref":"CONTROLLER","attr":{"DEVOTION":[{"name":"red"},{"name":"blue"}]}}});
            define(
                &mut w,
                one,
                json!([{"type":"CHAR","layer":"7c","affected":{"ref":"SELF"},
                "modification":{"op":"MODIFY_PT","power":party,"toughness":devotion}}]),
                None,
            );
            define(&mut w, two, json!([]), None);
            for (id, types, mana) in [
                (one, vec!["Cleric", "Wizard"], "{R/U}"),
                (two, vec!["Cleric"], "{R}{U}"),
            ] {
                let key = w.zones.object(id).unwrap().card;
                let face = &mut Arc::make_mut(&mut w.defs).get_mut(&key).unwrap().faces[0];
                face.subtypes = types.into_iter().map(str::to_owned).collect();
                face.mana_cost = Some(fineprint_dsl::mana::ManaCostDSL::parse(mana).unwrap());
            }
            let value = |world: &World, key: &str| {
                crate::interp::eval_value(
                    world,
                    &EvalContext::new(P1),
                    &ValueExpressionAST::Memory(key.into()),
                )
                .unwrap()
            };
            w.rebuild_statics().unwrap();
            assert_eq!(pt(&w, one, &mut cache), (3, 5));
            w.permanents.set_controller(two, P1, 1).unwrap();
            w.refresh_statics(&[two]).unwrap();
            assert_eq!(pt(&w, one, &mut cache), (4, 7));
            assert_eq!(value(&w, "controller.greatestPower"), 4);
            assert_eq!(value(&w, "controller.totalPower"), 6);
            for id in [one, two] {
                let key = w.zones.object(id).unwrap().card;
                let face = &mut Arc::make_mut(&mut w.defs).get_mut(&key).unwrap().faces[0];
                face.card_types = vec!["Land".into()];
                face.subtypes = vec!["Forest".into()];
                if id == one {
                    face.subtypes.push("Island".into());
                }
            }
            w.rebuild_statics().unwrap();
            assert_eq!(value(&w, "controller.basicLandTypes"), 2);
            assert_eq!(value(&w, "controller.partySize"), 0);
        }

        // REQ-LAYER-005. The member list changes with control even when
        // the definition and installed static effect did not change.
        #[test]
        fn req_layer_005_aggregate_changes_with_live_membership() {
            let (mut w, one, two) = board(&[], &[]);
            let mut cache = LayerCache::new();
            let term = |op| {
                json!({"AGGREGATE":{"attr":"MANA_VALUE","op":op,
                "selector":{"zones":["BATTLEFIELD"],"pred":"CONTROLLED_BY","player":{"ref":"CONTROLLER"}}}})
            };
            define(
                &mut w,
                one,
                json!([{"type":"CHAR","layer":"7c","affected":{"ref":"SELF"},
                "modification":{"op":"MODIFY_PT","power":term("SUM"),"toughness":term("MAX")}}]),
                None,
            );
            define(&mut w, two, json!([]), None);
            for (id, mana) in [(one, "{U}"), (two, "{2}{R}")] {
                let key = w.zones.object(id).unwrap().card;
                let face = &mut Arc::make_mut(&mut w.defs).get_mut(&key).unwrap().faces[0];
                face.mana_cost = Some(fineprint_dsl::mana::ManaCostDSL::parse(mana).unwrap());
            }
            w.rebuild_statics().unwrap();
            assert_eq!(pt(&w, one, &mut cache), (3, 5));
            w.permanents.set_controller(two, P1, 1).unwrap();
            w.refresh_statics(&[two]).unwrap();
            assert_eq!(pt(&w, one, &mut cache), (6, 7));
            assert_eq!(pt(&w, one, &mut LayerCache::new()), (6, 7));
        }

        // REQ-LAYER-005. CR 613.1f. Removing a keyword suppresses every
        // instance on the host until the attachment ceases to function.
        #[test]
        fn req_layer_005_remove_keyword_and_count_attached_counters() {
            let (mut w, target, source) = board(&["FLYING", "FLYING", "REACH"], &[]);
            let mut cache = LayerCache::new();
            let charge = json!({"ATTR":{"ref":"ENCHANTED","attr":{"COUNTERS":"charge"}}});
            define(
                &mut w,
                source,
                json!([
                  {"type":"CHAR","layer":"6","affected":{"ref":"ENCHANTED"},
                   "modification":{"op":"REMOVE_KEYWORD","allInstances":true,"keyword":"FLYING"}},
                  {"type":"CHAR","layer":"7c","affected":{"ref":"ENCHANTED"},
                   "modification":{"op":"MODIFY_PT","power":charge,"toughness":{"MEMORY":"attachment.counters"}}}
                ]),
                None,
            );
            w.game
                .stamp_object(target, StampReason::EntersZone)
                .unwrap();
            w.rebuild_statics().unwrap();
            let (power, toughness) = pt(&w, target, &mut cache);
            assert!(has(&read(&w, target, &mut cache), "FLYING"));
            for (kind, amount) in [("charge", 2), ("oil", 1)] {
                w.execute_one(GameEvent::AddCounters {
                    target: crate::events::CounterTarget::Object(target),
                    kind: kind.into(),
                    amount,
                })
                .unwrap();
            }
            w.permanents
                .attach(source, AttachTarget::Permanent(target))
                .unwrap();
            w.refresh_statics(&[source]).unwrap();
            let modified = read(&w, target, &mut cache);
            assert!(!has(&modified, "FLYING"));
            assert!(has(&modified, "REACH"));
            assert_eq!(pt(&w, target, &mut cache), (power + 2, toughness + 3));
            w.permanents.detach(source).unwrap();
            w.refresh_statics(&[source]).unwrap();
            assert!(has(&read(&w, target, &mut cache), "FLYING"));
            assert_eq!(pt(&w, target, &mut cache), (power, toughness));
        }

        // REQ-LAYER-003. CR 701.15b-d. The goader is the source's controller.
        #[test]
        fn req_layer_003_goad_follows_attachment() {
            let (mut w, source, target) = board(&[], &[]);
            define(
                &mut w,
                source,
                json!([{"type":"RULE","kind":"ATTACK_REQUIREMENT",
                "attackers":{"ref":"ENCHANTED"},"goaded":true}]),
                None,
            );
            define(&mut w, target, json!([]), None);
            assert!(w.live_goaders(target).is_empty());
            w.permanents
                .attach(source, AttachTarget::Permanent(target))
                .unwrap();
            assert_eq!(w.live_goaders(target), BTreeSet::from([P1]));
            assert!(w.live_goaders(source).is_empty());
            w.permanents.detach(source).unwrap();
            assert!(w.live_goaders(target).is_empty());
        }

        /// REQ-LAYER-003. CR 502.3. A turn-based restriction moves with its Aura.
        #[test]
        fn req_layer_003_untap_rule_follows_attachment() {
            let (mut w, source, target) = board(&[], &[]);
            define(
                &mut w,
                source,
                json!([{"type":"RULE","kind":"UNTAP_RULE",
                "objects":{"ref":"ENCHANTED"},"untaps":false}]),
                None,
            );
            define(&mut w, target, json!([]), None);
            w.permanents.set_tapped(target, true).unwrap();
            let allowed = |w: &World| w.can_untap_in_step(&w.live_rules().unwrap(), target);
            assert!(allowed(&w));
            w.permanents
                .attach(source, AttachTarget::Permanent(target))
                .unwrap();
            assert!(!allowed(&w));
            assert!(w.can_untap_in_step(&w.live_rules().unwrap(), source));
            w.permanents.set_tapped(target, false).unwrap();
            assert!(!w.permanents.get(target).unwrap().status().tapped);
            w.permanents.detach(source).unwrap();
            assert!(allowed(&w));
        }

        // REQ-CORE-006. CR 508.1b-c. "You" is the controller
        // of the grant, including when the attacker belongs to an opponent.
        #[test]
        fn req_layer_003_guard_follows_controlled_luminaries() {
            let (mut w, source, target) = board(&[], &[]);
            define(
                &mut w,
                source,
                json!([{"type":"RULE","kind":"ATTACK_RESTRICTION",
                "attackers":{"ref":"ENCHANTED"},"attackTarget":{"ref":"CONTROLLER"},
                "includeControlledLuminaries":true,"rule":"CANT_ATTACK"}]),
                None,
            );
            w.permanents
                .attach(source, AttachTarget::Permanent(target))
                .unwrap();
            let rules = w.live_rules().unwrap();
            let attack = &rules.entries(RuleKind::AttackRestriction)[0];
            assert!(AttackHost::attacker_matches(&w, attack, target));
            assert!(!AttackHost::attacker_matches(&w, attack, source));
            assert!(AttackHost::target_matches(
                &w,
                attack,
                target,
                AttackTarget::Player(P1)
            ));
            assert!(!AttackHost::target_matches(
                &w,
                attack,
                target,
                AttackTarget::Player(P2)
            ));
            let obj = AttackTarget::Permanent(target);
            let key = w.zones.object(target).unwrap().card;
            Arc::make_mut(&mut w.defs).get_mut(&key).unwrap().faces[0]
                .card_types
                .push("Luminary".into());
            assert!(!AttackHost::target_matches(&w, attack, target, obj));
            w.permanents.set_controller(target, P1, 1).unwrap();
            assert!(AttackHost::target_matches(&w, attack, target, obj));
            w.permanents.detach(source).unwrap();
            assert!(!AttackHost::attacker_matches(&w, attack, target));
        }

        // REQ-CORE-006, REQ-TURN-002. CR 508.1c, 508.5. The
        // candidate defender can change during attack proposal.
        #[test]
        fn req_layer_003_prospective_defender_has_its_own_state() {
            use crate::designations::DesignationHost;
            let (mut w, a, _) = board(&[], &[]);
            let p3 = w.game.add_player(20).unwrap();
            let mut rules = vec![];
            for lhs in [
                json!({"PLAYER_ATTR":{"ref":"THAT_PLAYER","attr":{"COUNTERS":"poison"}}}),
                json!({"MEMORY":"thatPlayer.monarch"}),
            ] {
                rules.push(json!({"type":"RULE","kind":"ATTACK_RESTRICTION","attackers":{"ref":"SELF"},
                    "attackTarget":{"defendingPlayer":{"pred":"COMPARE","cmp":"GE","lhs":lhs,"rhs":{"LITERAL":1}}}}));
            }
            define(&mut w, a, json!(rules), None);
            let active = w.live_rules().unwrap();
            let effects = active.entries(RuleKind::AttackRestriction);
            assert_eq!(effects.len(), 2);
            for (poison, monarch) in [(P2, p3), (p3, P2)] {
                w.game.player_mut(poison).unwrap().set_counter("poison", 1);
                w.game.player_mut(monarch).unwrap().set_counter("poison", 0);
                w.set_monarch(Some(monarch));
                for (i, entry) in effects.iter().enumerate() {
                    assert_eq!(
                        AttackHost::target_matches(&w, entry, a, AttackTarget::Player(poison)),
                        i == 0
                    );
                    assert_eq!(
                        AttackHost::target_matches(&w, entry, a, AttackTarget::Player(monarch)),
                        i == 1
                    );
                }
            }
        }

        // REQ-CORE-006, REQ-TURN-002. CR 508.5, 310.9d. A battle's
        // controller and protector need not be the same player.
        #[test]
        fn req_layer_003_target_relative_restrictions() {
            let (mut w, a, b) = board(&[], &[]);
            let selector = json!({"zones":["BATTLEFIELD"],"pred":"SAME_AS","ref":"SELF"});
            let test = json!({"pred":"CONTROLS","selector":selector});
            define(
                &mut w,
                a,
                json!([
                    {"type":"RULE","kind":"ATTACK_RESTRICTION","attackers":{"ref":"SELF"},"attackTarget":{"defendingPlayer":test}},
                    {"type":"RULE","kind":"BLOCK_RESTRICTION","attackers":{"ref":"SELF"},"defendingPlayer":test}
                ]),
                None,
            );
            let rules = w.live_rules().unwrap();
            let attack = &rules.entries(RuleKind::AttackRestriction)[0];
            assert!(AttackHost::target_matches(
                &w,
                attack,
                a,
                AttackTarget::Player(P1)
            ));
            assert!(!AttackHost::target_matches(
                &w,
                attack,
                a,
                AttackTarget::Permanent(b)
            ));
            let key = w.zones.object(b).unwrap().card;
            let face = &mut Arc::make_mut(&mut w.defs).get_mut(&key).unwrap().faces[0];
            face.card_types = vec!["Battle".into()];
            face.power = None;
            face.toughness = None;
            w.sba_env.set_battle_protector(b, P1);
            assert!(AttackHost::target_matches(
                &w,
                attack,
                a,
                AttackTarget::Permanent(b)
            ));
            let block = &rules.entries(RuleKind::BlockRestriction)[0];
            for player in [P1, P2] {
                w.permanents
                    .set_attack(a, Attacking::Attacking(Some(AttackTarget::Player(player))))
                    .unwrap();
                assert_eq!(BlockHost::attacker_matches(&w, block, a), player == P1);
            }
        }

        /// REQ-CORE-006, REQ-EVENT-002. CR 508.1g, 607.2h,
        /// 701.43. Optional attack payments trigger only their own link.
        #[test]
        fn req_layer_003_exerted_optional_attack_is_linked() {
            use crate::turn::TurnHost;
            let (mut w, id, _) = board(&[], &[]);
            define(
                &mut w,
                id,
                json!([{"type":"RULE","kind":"ATTACK_COST","keyword":"EXERT",
                "optional":true,"linkId":"test.exert","attackers":{"ref":"SELF"},"players":{"ref":"CONTROLLER"}}]),
                None,
            );
            let key = w.zones.object(id).unwrap().card;
            let face = &mut Arc::make_mut(&mut w.defs).get_mut(&key).unwrap().faces[0];
            for link in ["test.exert", "test.other"] {
                face.abilities.push(serde_json::from_value(json!({
                    "kind":"TRIGGERED","abilityId":link,"linkIds":[link],
                    "trigger":{"mode":"EVENT","event":{"kind":"EXERTED","subject":{"ref":"SELF"},"filters":{"paidCost":link}}},
                    "effect":[{"op":"DRAW","player":{"ref":"CONTROLLER"},"count":{"LITERAL":1}}]
                })).unwrap());
            }
            for paid in [false, true] {
                let run = |world: &mut World, c: &mut ChoiceContext<'_>| {
                    world.combat_step(Step::DeclareAttackers, P1, c)
                };
                let mut session = ChoiceSession::start(w.clone(), run).unwrap();
                let pick = session.pending().unwrap().request_id;
                session.submit(pick, attack(id)).unwrap();
                let pay = session.pending().unwrap();
                assert_eq!(pay.reason.cr, "CR 508.1g");
                assert_eq!(pay.default_on_timeout, ChoiceResponse::No);
                session
                    .submit(
                        pay.request_id,
                        if paid {
                            ChoiceResponse::Yes
                        } else {
                            ChoiceResponse::No
                        },
                    )
                    .unwrap();
                let Status::Done { state, .. } = session.status() else {
                    panic!("expected declared attacks")
                };
                assert_eq!(state.play.waiting.len(), usize::from(paid));
                assert_eq!(state.untap_options(P1).forced.contains(&id), !paid);
                if paid {
                    assert_eq!(state.play.waiting[0].0.ability_id, "test.exert");
                }
            }
            // CR 701.43. The action itself needs no linked trigger.
            // A malformed payment with neither opt-in nor link is ignored.
            for standalone in [true, false] {
                let mut bare = json!({"type":"RULE","kind":"ATTACK_COST","keyword":"EXERT","optional":true,
                    "attackers":{"ref":"SELF"},"players":{"ref":"CONTROLLER"}});
                if standalone {
                    bare["standalone"] = json!(true);
                }
                define(&mut w, id, json!([bare]), None);
                let mut session =
                    ChoiceSession::start(w.clone(), |w: &mut World, c: &mut ChoiceContext<'_>| {
                        w.combat_step(Step::DeclareAttackers, P1, c)
                    })
                    .unwrap();
                let request = session.pending().unwrap().request_id;
                session.submit(request, attack(id)).unwrap();
                if standalone {
                    let exert = session.pending().unwrap().request_id;
                    session.submit(exert, ChoiceResponse::Yes).unwrap();
                }
                let Status::Done { state, .. } = session.status() else {
                    panic!("declared attack")
                };
                assert!(state.play.waiting.is_empty());
                assert_eq!(state.untap_options(P1).forced.contains(&id), !standalone);
            }
            w.exert_permanent(id, P1, None).unwrap();
            assert!(w.play.waiting.is_empty());
        }

        /// REQ-LAYER-003, REQ-CORE-006. CR 506.4c, 506.5. A second
        /// creature that no longer has an attack target still counts.
        #[test]
        fn req_layer_003_attacking_alone_is_a_live_restriction() {
            let (mut w, a, b) = board(&[], &[]);
            w.permanents.set_controller(b, P1, 1).unwrap();
            define(&mut w, b, json!([]), None);
            let gate = json!({"op":"AND","conditions":[
                {"pred":"ATTACKING"},
                {"pred":"COMPARE","cmp":"EQ","lhs":{"COUNT":{"zones":["BATTLEFIELD"],"pred":"ATTACKING"}},"rhs":{"LITERAL":1}}
            ]});
            define(
                &mut w,
                a,
                json!([{"type":"RULE","kind":"BLOCK_RESTRICTION","attackers":{"ref":"SELF"}}]),
                Some(gate),
            );
            w.play.combat.active = Some(P1);
            w.play.combat.defender = Some(P2);
            for (first, second) in [(false, true), (true, true), (true, false), (false, false)] {
                let attack = if first {
                    Attacking::Attacking(Some(AttackTarget::Player(P2)))
                } else {
                    Attacking::NotAttacking
                };
                w.permanents.set_attack(a, attack).unwrap();
                w.permanents
                    .set_attack(
                        b,
                        if second {
                            Attacking::Attacking(None)
                        } else {
                            Attacking::NotAttacking
                        },
                    )
                    .unwrap();
                let rules = w.live_rules().unwrap();
                assert_eq!(
                    !rules.entries(RuleKind::BlockRestriction).is_empty(),
                    first && !second
                );
            }
        }

        /// REQ-EVENT-001, REQ-LAYER-003. CR 607.2d. A missing
        /// choice never means all sources qualify for prevention.
        #[test]
        fn req_event_001_standing_prevention_uses_source_choice() {
            use crate::memory::ChoiceValue;
            let (mut w, source, other) = board(&[], &[]);
            let card = w.zones.object(source).unwrap().card;
            let dealer = w.zones.object(other).unwrap().card;
            Arc::make_mut(&mut w.defs).get_mut(&dealer).unwrap().faces[0].name =
                "Synthetic Light".into();
            Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].abilities=serde_json::from_value(json!([{
                "kind":"REPLACEMENT","abilityId":"test.chosen",
                "match":{"event":"DAMAGE_DEALT","affected":{"ref":"CONTROLLER"},"filters":{"ofChoice":"chosenName"}},
                "replaceWith":[{"op":"PREVENT"}]
            }])).unwrap();
            w.rebuild_statics().unwrap();
            for (name, expected) in [
                (None, 0),
                (Some("Synthetic Lantern"), 0),
                (Some("Synthetic Light"), 3),
            ] {
                let mut trial = w.clone();
                if let Some(name) = name {
                    trial
                        .memories
                        .get_mut_or_default(source)
                        .set_persistent_choice("chosenName", ChoiceValue::CardName(name.into()));
                }
                let batch = EventBatch::from_events(vec![GameEvent::Damage {
                    source: Some(other),
                    source_controller: Some(P2),
                    target: DamageTarget::Player(P1),
                    amount: 3,
                    combat: false,
                }]);
                let report = trial
                    .emit(&mut ChoiceContext::auto_default(), batch)
                    .unwrap();
                assert_eq!(report.prevented, expected);
            }
        }

        /// REQ-EVENT-001, REQ-CORE-006. CR 509.1, 510.2, 615.1a.
        /// Attacker and blocker must name each other in the right roles.
        #[test]
        fn req_event_001_standing_prevention_respects_blocking_direction() {
            for (on_attacker, relation, protects) in [
                (true, "BLOCKS", true),
                (false, "BLOCKED_BY", true),
                (false, "BLOCKS", false),
            ] {
                let (mut w, a, b) = board(&[], &[]);
                let (source, other) = if on_attacker { (a, b) } else { (b, a) };
                let card = w.zones.object(source).unwrap().card;
                Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].abilities=serde_json::from_value(json!([{
                    "kind":"REPLACEMENT","abilityId":"test.opposing",
                    "match":{"event":"DAMAGE_DEALT","affected":{"ref":"SELF"},"filters":{"combat":true,
                        "sourceZone":"BATTLEFIELD","source":{"op":"AND","conditions":[{"pred":"IS_CREATURE"},{"pred":relation,"ref":"SELF"}]}}},
                    "replaceWith":[{"op":"PREVENT"}]
                }])).unwrap();
                w.rebuild_statics().unwrap();
                let mut session = ChoiceSession::start(w, run).unwrap();
                let attack_id = session.pending().unwrap().request_id;
                session.submit(attack_id, attack(a)).unwrap();
                let block_id = session.pending().unwrap().request_id;
                session
                    .submit(
                        block_id,
                        ChoiceResponse::SubmitBlockers {
                            blocks: vec![(b, vec![a])],
                        },
                    )
                    .unwrap();
                let Status::Done { state, .. } = session.status() else {
                    panic!("pending combat");
                };
                assert_eq!(
                    state.events.markers().damage(source),
                    if protects { 0 } else { 2 }
                );
                assert_eq!(state.events.markers().damage(other), 2);
            }
        }

        /// REQ-EVENT-001. CR 615.1a. The same damage batch can
        /// name both a player and a permanent that player controls.
        #[test]
        fn req_event_001_standing_prevention_rechecks_each_recipient() {
            let (mut w, source, other) = board(&[], &[]);
            let card = w.zones.object(source).unwrap().card;
            Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].abilities=serde_json::from_value(json!([{
                "kind":"REPLACEMENT","abilityId":"test.team",
                "condition":{"pred":"COMPARE","cmp":"EQ","lhs":{"MEMORY":"turn.controllerActive"},"rhs":{"LITERAL":1}},
                "match":{"event":"DAMAGE_DEALT","filters":{"combat":false},"affected":{"op":"OR","conditions":[
                    {"op":"AND","conditions":[{"pred":"IS_PLAYER"},{"pred":"SAME_AS","ref":"CONTROLLER"}]},
                    {"op":"AND","conditions":[{"pred":"IS_PERMANENT"},{"pred":"CONTROLLED_BY","player":{"ref":"CONTROLLER"}}]}
                ]}},
                "replaceWith":[{"op":"PREVENT"}]
            }])).unwrap();
            w.rebuild_statics().unwrap();
            for (active, combat, prevented) in [(P1, false, 2), (P1, true, 0), (P2, false, 0)] {
                let mut trial = w.clone();
                trial.game.set_active_player(Some(active)).unwrap();
                let batch = EventBatch::from_events(
                    [
                        DamageTarget::Player(P1),
                        DamageTarget::Player(P2),
                        DamageTarget::Object(source),
                        DamageTarget::Object(other),
                    ]
                    .into_iter()
                    .map(|target| GameEvent::Damage {
                        source: Some(other),
                        source_controller: Some(P2),
                        target,
                        amount: 1,
                        combat,
                    })
                    .collect(),
                );
                let report = trial
                    .emit(&mut ChoiceContext::auto_default(), batch)
                    .unwrap();
                assert_eq!(report.prevented, prevented);
                assert_eq!(trial.game.player(P2).unwrap().life(), 19);
            }
        }

        /// REQ-EVENT-001, CR 615.10. The unprevented remainder is
        /// computed independently after checking the current event amount.
        #[test]
        fn req_event_001_printed_damage_prevention_preserves_a_floor() {
            let (mut w, subject, dealer) = board(&[], &[]);
            let card = w.zones.object(subject).unwrap().card;
            Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].abilities=serde_json::from_value(json!([{
                "kind":"REPLACEMENT","abilityId":"test.remainder",
                "match":{"event":"DAMAGE_DEALT","filters":{"leaveDamage":2,"amountBelow":6},"affected":{"ref":"CONTROLLER"}},
                "replaceWith":[{"op":"PREVENT"}]
            }])).unwrap();
            w.rebuild_statics().unwrap();
            let batch = EventBatch::from_events(
                [1, 3, 5, 6]
                    .into_iter()
                    .map(|amount| GameEvent::Damage {
                        source: Some(dealer),
                        source_controller: Some(P2),
                        target: DamageTarget::Player(P1),
                        amount,
                        combat: false,
                    })
                    .collect(),
            );
            let report = w.emit(&mut ChoiceContext::auto_default(), batch).unwrap();
            assert_eq!(report.prevented, 4);
            assert_eq!(w.game.player(P1).unwrap().life(), 9);
        }

        /// REQ-EVENT-001. CR 614.1a, 614.5. Each qualifying instance
        /// changes once. Neither combat nor a wrong controller qualifies.
        #[test]
        fn req_event_001_printed_damage_uses_both_sides_of_the_match() {
            for (set, expected) in [
                (json!({"multiply":3}), 6),
                (json!({"add":2}), 4),
                (json!({"add":-5}), 0),
            ] {
                let (mut w, source, other) = board(&[], &[]);
                let card = w.zones.object(source).unwrap().card;
                let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
                face.abilities=serde_json::from_value(json!([{
                    "kind":"REPLACEMENT","abilityId":"test.adjust",
                    "match":{"event":"DAMAGE_DEALT","filters":{"combat":false,
                        "source":{"pred":"CONTROLLED_BY","player":{"ref":"CONTROLLER"}}},
                        "affected":{"op":"OR","conditions":[
                            {"op":"AND","conditions":[{"pred":"IS_PLAYER"},{"pred":"SAME_AS","ref":"EACH_OPPONENT"}]},
                            {"op":"AND","conditions":[{"pred":"IS_PERMANENT"},{"pred":"CONTROLLED_BY","player":{"ref":"EACH_OPPONENT"}}]}
                        ]}},
                    "replaceWith":[{"op":"MODIFY_EVENT","set":set}]
                }])).unwrap();
                w.rebuild_statics().unwrap();
                let hit = |id, target, combat| GameEvent::Damage {
                    source: Some(id),
                    source_controller: Some(if id == source { P1 } else { P2 }),
                    target,
                    amount: 2,
                    combat,
                };
                w.emit(
                    &mut ChoiceContext::auto_default(),
                    EventBatch::from_events(vec![
                        hit(source, DamageTarget::Player(P2), false),
                        hit(source, DamageTarget::Object(other), false),
                        hit(source, DamageTarget::Player(P1), false),
                        hit(source, DamageTarget::Player(P2), true),
                        hit(other, DamageTarget::Player(P2), false),
                    ]),
                )
                .unwrap();
                assert_eq!(w.game.player(P1).unwrap().life(), 18);
                assert_eq!(w.game.player(P2).unwrap().life(), 16 - expected);
                assert_eq!(w.events.markers().damage(other), expected);
                assert!(w.replacements.is_empty());
            }
        }

        /// REQ-EVENT-001. CR 120.4, 615.12. One assignment or a
        /// simultaneous group bypasses prevention for exactly one batch.
        #[test]
        fn req_event_001_unpreventable_one_batch_only() {
            let (mut w, source, _) = board(&[], &[]);
            let card = w.zones.object(source).unwrap().card;
            Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].abilities =
                serde_json::from_value(json!([{
                    "kind":"REPLACEMENT","abilityId":"test.shield",
                    "match":{"event":"DAMAGE_DEALT","affected":{"players":"ALL_PLAYERS"}},
                    "replaceWith":[{"op":"PREVENT"}]
                }]))
                .unwrap();
            w.rebuild_statics().unwrap();
            let run = move |w: &mut World, c: &mut ChoiceContext<'_>| {
                let hit = |who: &str, n, forced| {
                    json!({"op":"DEAL_DAMAGE","source":{"ref":"SELF"},
                    "amount":{"LITERAL":n},"recipients":{"ref":who},"unpreventable":forced})
                };
                let mut ctx = EvalContext::new(P1);
                ctx.source = Some(source);
                for event in [
                    hit("CONTROLLER", 1, true),
                    json!({"op":"DEAL_DAMAGE_GROUP","body":[hit("EACH_OPPONENT",2,true),hit("CONTROLLER",3,true),hit("EACH_OPPONENT",1,true)]}),
                    hit("CONTROLLER", 5, false),
                    hit("EACH_OPPONENT", 4, false),
                ] {
                    w.instruction(c, &ctx, &serde_json::from_value(event).unwrap())?;
                    assert!(w.replacements.unpreventable.is_empty());
                }
                Ok(())
            };
            let session = ChoiceSession::start(w.clone(), run).unwrap();
            let Status::Done { state, .. } = session.status() else {
                panic!("unexpected choice")
            };
            assert_eq!(state.game.player(P1).unwrap().life(), 16);
            assert_eq!(state.game.player(P2).unwrap().life(), 17);
            let replay = ChoiceSession::replay(w, run, session.answers()).unwrap();
            assert_eq!(session.state_hash(), replay.state_hash());
        }

        /// REQ-EVENT-001. CR 615.12. Damage from a specific permanent
        /// and a turn-wide prohibition both leave the shield intact.
        #[test]
        fn req_event_001_unpreventable_tracks_source_and_duration() {
            use crate::turn::TurnHost;
            let (mut w, source, other) = board(&[], &[]);
            let card = w.zones.object(source).unwrap().card;
            Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].abilities=serde_json::from_value(json!([{
                "kind":"STATIC","abilityId":"test.force","effects":[{"type":"RULE","kind":"PROHIBITION",
                    "action":"PREVENT_DAMAGE","objects":{"ref":"SELF"},"combat":true}]
            },{
                "kind":"REPLACEMENT","abilityId":"test.guard",
                "match":{"event":"DAMAGE_DEALT","affected":{"ref":"CONTROLLER"}},
                "replaceWith":[{"op":"PREVENT"}]
            }])).unwrap();
            w.rebuild_statics().unwrap();
            let hit = |w: &mut World, id, combat| {
                w.emit(
                    &mut ChoiceContext::auto_default(),
                    EventBatch::from_events(vec![GameEvent::Damage {
                        source: Some(id),
                        source_controller: Some(if id == source { P1 } else { P2 }),
                        target: DamageTarget::Player(P1),
                        amount: 2,
                        combat,
                    }]),
                )
                .unwrap()
                .prevented
            };
            assert_eq!(hit(&mut w, source, true), 0);
            assert_eq!(hit(&mut w, other, true), 2);
            assert_eq!(hit(&mut w, source, false), 2);
            let effect = serde_json::from_value(json!({"op":"CREATE_CONTINUOUS_EFFECT",
                "duration":{"kind":"UNTIL_END_OF_TURN"},
                "effects":[{"type":"RULE","kind":"PROHIBITION","action":"PREVENT_DAMAGE",
                    "players":{"players":"ALL_PLAYERS"}}]}))
            .unwrap();
            let mut ctx = EvalContext::new(P1);
            ctx.source = Some(source);
            w.instruction(&mut ChoiceContext::auto_default(), &ctx, &effect)
                .unwrap();
            assert_eq!(hit(&mut w, other, false), 0);
            w.end_of_turn_cleanup().unwrap();
            assert_eq!(hit(&mut w, other, false), 2);
            assert_eq!(w.game.player(P1).unwrap().life(), 16);
        }

        /// REQ-EVENT-001. CR 614.9. Use the current attachment only.
        #[test]
        fn req_event_001_redirect_damage_follows_attachment_and_prevention() {
            for destination in ["ENCHANTED", "EQUIPPED"] {
                let (mut w, aura, host) = board(&[], &[]);
                let card = w.zones.object(aura).unwrap().card;
                Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].abilities =
                    serde_json::from_value(json!([{
                        "kind":"REPLACEMENT","abilityId":"test.route",
                        "match":{"event":"DAMAGE_DEALT","affected":{"ref":"CONTROLLER"}},
                        "replaceWith":[{"op":"MODIFY_EVENT","set":{"recipient":destination}}]
                    }]))
                    .unwrap();
                w.rebuild_statics().unwrap();
                let hit = |w: &mut World| {
                    w.emit(
                        &mut ChoiceContext::auto_default(),
                        EventBatch::from_events(vec![GameEvent::Damage {
                            source: Some(host),
                            source_controller: Some(P2),
                            target: DamageTarget::Player(P1),
                            amount: 2,
                            combat: true,
                        }]),
                    )
                    .unwrap()
                    .prevented
                };
                assert_eq!(hit(&mut w), 0);
                assert_eq!(w.game.player(P1).unwrap().life(), 18);
                w.permanents
                    .attach(aura, AttachTarget::Permanent(host))
                    .unwrap();
                w.refresh_statics(&[aura]).unwrap();
                assert_eq!(hit(&mut w), 0);
                assert_eq!(w.game.player(P1).unwrap().life(), 18);
                assert_eq!(w.events.markers().damage(host), 2);
                let card = w.zones.object(host).unwrap().card;
                Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].abilities =
                    serde_json::from_value(json!([{
                        "kind":"REPLACEMENT","abilityId":"test.guard",
                        "match":{"event":"DAMAGE_DEALT","affected":{"ref":"SELF"}},
                        "replaceWith":[{"op":"PREVENT"}]
                    }]))
                    .unwrap();
                w.rebuild_statics().unwrap();
                assert_eq!(hit(&mut w), 2);
                assert_eq!(w.events.markers().damage(host), 2);
                w.permanents.detach(aura).unwrap();
                w.refresh_statics(&[aura]).unwrap();
                assert_eq!(hit(&mut w), 0);
                assert_eq!(w.game.player(P1).unwrap().life(), 16);
            }
        }

        /// REQ-EVENT-001. CR 614.6, 615.5, 615.12, 616.1.
        #[test]
        fn req_event_001_measured_prevention_distinguishes_instead() {
            for instead in [false, true] {
                let (mut w, subject, dealer) = board(&[], &[]);
                let card = w.zones.object(subject).unwrap().card;
                let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
                face.card_types = vec!["Creature".into()];
                face.power = Some(ValueExpressionAST::Literal(2));
                face.toughness = Some(ValueExpressionAST::Literal(7));
                let ops = if instead {
                    json!([{"op":"MODIFY_EVENT","set":{"damageToCounters":"+1/+1"}}])
                } else {
                    json!([{"op":"PREVENT"},{"op":"MODIFY_EVENT","set":{"addPerPrevented":"+1/+1"}}])
                };
                face.abilities = serde_json::from_value(json!([{
                    "kind":"REPLACEMENT","abilityId":"test.result",
                    "match":{"event":"DAMAGE_DEALT","affected":{"ref":"SELF"}},
                    "replaceWith":ops
                }]))
                .unwrap();
                w.rebuild_statics().unwrap();
                let mut c = ChoiceContext::auto_default();
                let hit = |amount| GameEvent::Damage {
                    source: Some(dealer),
                    source_controller: Some(P2),
                    target: DamageTarget::Object(subject),
                    amount,
                    combat: false,
                };
                let batch = EventBatch::from_events(vec![hit(1), hit(3)]);
                assert_eq!(
                    w.emit(&mut c, batch).unwrap().prevented,
                    if instead { 0 } else { 4 }
                );
                assert_eq!(w.events.markers().counter(subject, "+1/+1"), 4);
                let forced = EventBatch::from_events(vec![hit(2)]);
                assert_eq!(w.emit_unpreventable(&mut c, forced).unwrap().prevented, 0);
                assert_eq!(
                    w.events.markers().counter(subject, "+1/+1"),
                    if instead { 6 } else { 4 }
                );
                assert_eq!(
                    w.events.markers().damage(subject),
                    if instead { 0 } else { 2 }
                );
            }
        }

        #[test]
        fn req_event_001_prevention_follows_up_once_per_damage_batch() {
            for guarded in [true, false] {
                let (mut w, defender, dealer) = board(&[], &[]);
                let key = w.zones.object(defender).unwrap().card;
                let face = &mut Arc::make_mut(&mut w.defs).get_mut(&key).unwrap().faces[0];
                face.card_types = vec!["Creature".into()];
                face.power = Some(ValueExpressionAST::Literal(2));
                face.toughness = Some(ValueExpressionAST::Literal(6));
                let mut rule = json!({"kind":"REPLACEMENT","abilityId":"test.prevention",
                    "match":{"event":"DAMAGE_DEALT","affected":{"ref":"SELF"}},
                    "replaceWith":[{"op":"PREVENT"},{"op":"MODIFY_EVENT","set":{"removeCounter":"+1/+1"}}]});
                if guarded {
                    rule["condition"] = json!({"pred":"HAS_COUNTER","kind":"+1/+1"});
                }
                face.abilities = vec![serde_json::from_value(rule).unwrap()];
                w.rebuild_statics().unwrap();
                let mut choices = ChoiceContext::auto_default();
                w.emit(
                    &mut choices,
                    EventBatch::from_events(vec![GameEvent::AddCounters {
                        target: CounterTarget::Object(defender),
                        kind: "+1/+1".into(),
                        amount: 2,
                    }]),
                )
                .unwrap();
                let hit = GameEvent::Damage {
                    source: Some(dealer),
                    source_controller: Some(P2),
                    target: DamageTarget::Object(defender),
                    amount: 2,
                    combat: false,
                };
                for (events, left, damage) in [
                    (vec![hit.clone(), hit.clone()], 1, 0),
                    (vec![hit.clone()], 0, 0),
                    (vec![hit], 0, if guarded { 2 } else { 0 }),
                ] {
                    w.emit(&mut choices, EventBatch::from_events(events))
                        .unwrap();
                    assert_eq!(w.events.markers().counter(defender, "+1/+1"), left);
                    assert_eq!(w.events.markers().damage(defender), damage);
                    assert!(w.replacements.is_empty());
                }
            }
        }

        // REQ-TURN-002. CR 107.4f, 508.1d, 508.1h-j. Declining
        // the attack skips its cost. Otherwise each symbol binds once.
        #[test]
        fn req_layer_003_combat_symbol_choice_after_declaration() {
            let (mut w, a, b) = board(&[], &[]);
            define(
                &mut w,
                b,
                json!([{"type":"RULE","kind":"ATTACK_COST",
                "attackTarget":{"ref":"CONTROLLER"},"per":"EACH_ATTACKER",
                "cost":[{"cost":"PAY_MANA","mana":"{U/P}{R/P}"}]}]),
                None,
            );
            let life = w.game.player(P1).unwrap().life();
            for declare in [false, true] {
                let mut session =
                    ChoiceSession::start(w.clone(), |w: &mut World, c: &mut ChoiceContext<'_>| {
                        w.combat_step(Step::DeclareAttackers, P1, c)
                    })
                    .unwrap();
                let request = session.pending().unwrap().request_id;
                let answer = if declare {
                    attack(a)
                } else {
                    ChoiceResponse::SubmitAttackers { attacks: vec![] }
                };
                session.submit(request, answer).unwrap();
                if declare {
                    let q = session.pending().expect("choose symbols");
                    assert_eq!(q.reason.cr, "CR 508.1h");
                    assert_eq!(q.chooser, P1);
                    let mut answer = q.default_on_timeout.clone();
                    let ChoiceResponse::ConfigureCosts { symbol_options, .. } = &mut answer else {
                        panic!("choices")
                    };
                    assert_eq!(*symbol_options, [0, 0]);
                    symbol_options.fill(1);
                    session.submit(q.request_id, answer).unwrap();
                }
                let Status::Done { state, .. } = session.status() else {
                    panic!("finished declaration")
                };
                assert_eq!(
                    state.game.player(P1).unwrap().life(),
                    life - if declare { 4 } else { 0 }
                );
                assert_eq!(state.has_attackers(), declare);
            }
        }

        // REQ-TURN-002. CR 118.10, 508.1j, 734.1. Two prices cannot
        // consume the same permanent twice. The failed payment restores
        // the first sacrifice and the attacker's tap.
        #[test]
        fn req_layer_003_combat_symbol_distinct_permanent_payments() {
            let (mut w, a, b) = board(&[], &[]);
            let card = w.game.issue_card_id().unwrap();
            Arc::make_mut(&mut w.defs).insert(card, defs().remove(0));
            let land = w
                .zones
                .create_object(
                    &mut w.ids,
                    card,
                    P1,
                    MoveRequest::new(ZoneKind::Battlefield),
                )
                .unwrap();
            w.permanents.enter(land, P1, 1).unwrap();
            let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
            face.card_types = vec!["Land".into()];
            face.abilities.clear();
            let item = json!({"cost":"SACRIFICE","selector":{"zones":["BATTLEFIELD"],"pred":"IS_LAND"},"count":{"LITERAL":1}});
            for copies in [1, 2] {
                let costs = vec![item.clone(); copies];
                define(
                    &mut w,
                    b,
                    json!([{"type":"RULE","kind":"ATTACK_COST","per":"EACH_ATTACKER",
                    "attackTarget":{"ref":"CONTROLLER"},"cost":costs}]),
                    None,
                );
                w.play.combat.active = Some(P1);
                w.play.combat.defender = Some(P2);
                w.play.combat.rules = w.live_rules().unwrap();
                let mut session = ChoiceSession::start(
                    w.clone(),
                    move |w: &mut World, c: &mut ChoiceContext<'_>| {
                        let mut txn = Transactions::new(w.clone());
                        let declaration = BTreeMap::from([(a, AttackTarget::Player(P2))]);
                        let result = combat::attack::declare_attackers_with(
                            &mut txn,
                            c,
                            &declaration,
                            lock_combat_cost,
                        )?;
                        *w = txn.into_state().unwrap();
                        Ok::<_, Interrupt>(result)
                    },
                )
                .unwrap();
                while let Some(q) = session.pending().cloned() {
                    session.submit(q.request_id, q.default_on_timeout).unwrap();
                }
                let Status::Done { state, output } = session.status() else {
                    panic!("declaration")
                };
                assert_eq!(
                    matches!(output, AttackOutcome::Declared { .. }),
                    copies == 1,
                    "{output:?}"
                );
                assert_eq!(state.permanents.get(land).is_some(), copies == 2);
                assert_eq!(
                    state.permanents.get(a).unwrap().status().tapped,
                    copies == 1
                );
            }
        }

        // REQ-LAYER-005, REQ-EVENT-002. CR 603.4, 720.3a-b.
        // The end step checks the condition twice and one physical
        // object never solves twice. Reentry has a fresh designation.
        #[test]
        fn req_layer_005_case_solve_rechecks_and_follows_incarnation() {
            use crate::turn::HeartbeatHost;
            use fineprint_dsl::ability::StepId;
            let (mut w, id, _) = board(&[], &[]);
            let mut cache = LayerCache::new();
            define(
                &mut w,
                id,
                json!([{"type":"CHAR","layer":"7c","affected":{"ref":"SELF"},
                "modification":{"op":"MODIFY_PT","power":3,"toughness":1}}]),
                Some(json!({"pred":"HAS_DESIGNATION","kind":"solved"})),
            );
            let ability=serde_json::from_value(json!({
                "kind":"TRIGGERED","abilityId":"test.solve","trigger":{"mode":"PHASE_STEP","step":"END","whose":{"ref":"CONTROLLER"}},
                "interveningIf":{"op":"AND","conditions":[{"pred":"TAPPED"},
                    {"pred":"COMPARE","cmp":"EQ","lhs":{"COUNT":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[
                        {"pred":"SAME_AS","ref":"SELF"},{"op":"NOT","condition":{"pred":"HAS_DESIGNATION","kind":"solved"}}
                    ]}},"rhs":{"LITERAL":1}}]},
                "effect":[{"op":"SET_DESIGNATION","kind":"solved","value":true,"to":{"ref":"SELF"}}]
            })).unwrap();
            let key = w.zones.object(id).unwrap().card;
            Arc::make_mut(&mut w.defs).get_mut(&key).unwrap().faces[0]
                .abilities
                .push(ability);
            w.rebuild_statics().unwrap();
            w.phase_triggers(StepId::End);
            assert!(w.play.waiting.is_empty());
            for stays in [false, true] {
                w.permanents.set_tapped(id, true).unwrap();
                w.phase_triggers(StepId::End);
                assert_eq!(w.play.waiting.len(), 1);
                w.stack_waiting(&[P1, P2], &mut ChoiceContext::auto_default())
                    .unwrap();
                w.permanents.set_tapped(id, stays).unwrap();
                w.resolve_top(&mut ChoiceContext::auto_default()).unwrap();
                assert_eq!(pt(&w, id, &mut cache), if stays { (5, 5) } else { (2, 4) });
            }
            w.phase_triggers(StepId::End);
            assert!(w.play.waiting.is_empty());
            let exiled = w
                .move_card(
                    id,
                    ZoneKind::Exile,
                    None,
                    crate::events::ZoneChangeCause::Exile,
                )
                .unwrap();
            let again = w
                .move_card(
                    exiled,
                    ZoneKind::Battlefield,
                    Some(P1),
                    crate::events::ZoneChangeCause::Other,
                )
                .unwrap();
            assert_eq!(pt(&w, again, &mut cache), (2, 4));
        }

        // REQ-LAYER-005. CR 702.178a, 113.7a. Gaining and losing
        // speed changes grants live. It cannot undo a pending trigger.
        #[test]
        fn req_layer_005_speed_grants_follow_the_controller() {
            use crate::designations::DesignationHost;
            let (mut w, source) = world(6, 0);
            let grant = |ability: Value| {
                json!({"type":"CHAR","layer":"6","affected":{"ref":"SELF"},
                "modification":{"op":"ADD_ABILITY","ability":ability}})
            };
            let draw =
                |n: i64| json!({"op":"DRAW","player":{"ref":"CONTROLLER"},"count":{"LITERAL":n}});
            let effects = json!([
                grant(json!({"kind":"STATIC","abilityId":"test.speed.stat",
                    "effects":[{"type":"CHAR","layer":"7c","affected":{"ref":"SELF"},
                        "modification":{"op":"MODIFY_PT","power":2,"toughness":1}}]})),
                grant(json!({"kind":"TRIGGERED","abilityId":"test.speed.watch",
                    "trigger":{"mode":"EVENT","event":{"kind":"DRAWN","subject":{"ref":"CONTROLLER"}}},
                    "effect":[]})),
                grant(json!({"kind":"REPLACEMENT","abilityId":"test.speed.draw",
                    "match":{"event":"DRAWN","affected":{"ref":"CONTROLLER"}},
                    "replaceWith":[{"op":"INSTEAD","instructions":[draw(2)]}]}))
            ]);
            define(
                &mut w,
                source,
                effects,
                Some(json!({"pred":"PLAYER_HAS_MAX_SPEED","player":{"ref":"CONTROLLER"}})),
            );
            w.rebuild_statics().unwrap();
            let mut cache = LayerCache::new();
            w.set_speed(P2, Some(4));
            let ctx = super::super::super::environment::context(P1, source);
            let op = serde_json::from_value(draw(1)).unwrap();
            for (speed, wanted, hand, pending) in
                [(3, (2, 4), 1, 0), (4, (4, 5), 3, 2), (2, (2, 4), 4, 2)]
            {
                w.set_speed(P1, Some(speed));
                assert_eq!(pt(&w, source, &mut cache), wanted, "speed {speed}");
                w.instruction(&mut ChoiceContext::auto_default(), &ctx, &op)
                    .unwrap();
                assert_eq!(
                    w.zones.contents(ZoneId::Hand(P1)).len(),
                    hand,
                    "speed {speed}"
                );
                assert_eq!(w.play.waiting.len(), pending, "speed {speed}");
            }
        }

        // REQ-LAYER-005. CR 509.1g, 608.2h, 611.2c. A spell
        // measures current assignments at resolution and fixes its bonus.
        #[test]
        fn req_layer_005_blocker_count_ignores_historical_status() {
            let (mut w, a, b) = board(&[], &[]);
            let mut ctx = EvalContext::new(P1);
            ctx.source = Some(a);
            let amount = json!({"ATTR":{"ref":"SELF","attr":"BLOCKER_COUNT"}});
            let n = serde_json::from_value(amount.clone()).unwrap();
            let instruction = serde_json::from_value(json!({
                "op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},
                "effects":[{"type":"CHAR","layer":"7c","affected":{"ref":"SELF"},
                    "modification":{"op":"MODIFY_PT","power":amount,"toughness":0}}]
            }))
            .unwrap();
            let mut cache = LayerCache::new();
            let base = pt(&w, a, &mut cache);
            w.permanents.set_blocking(b, &[a, a]).unwrap();
            w.permanents.set_blocked(a, true).unwrap();
            assert_eq!(crate::interp::eval_value(&w, &ctx, &n).unwrap(), 1);
            w.instruction(&mut ChoiceContext::auto_default(), &ctx, &instruction)
                .unwrap();
            w.permanents.set_blocking(b, &[]).unwrap();
            assert_eq!(crate::interp::eval_value(&w, &ctx, &n).unwrap(), 0);
            assert_eq!(pt(&w, a, &mut cache), (base.0 + 1, base.1));
        }

        // REQ-LAYER-003. CR 508.1h, 608.2h. A resolving price
        // observes the original X and the controller of the spell.
        #[test]
        fn req_layer_003_declaration_price_survives_source_and_expires() {
            use crate::effects::TurnEvent;
            let (mut w, a, b) = board(&[], &[]);
            let mut ctx = crate::api::host::environment::context(P2, b);
            ctx.x = Some(3);
            let effect = serde_json::from_value(json!({
                "op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_YOUR_NEXT_TURN"},
                "effects":[{"type":"RULE","kind":"ATTACK_COST","per":"EACH_ATTACKER",
                    "attackTarget":{"ref":"CONTROLLER"},"includeControlledLuminaries":true,
                    "genericAmount":"X"}]
            }))
            .unwrap();
            let mut choices = ChoiceContext::auto_default();
            w.instruction(&mut choices, &ctx, &effect).unwrap();
            let mana = fineprint_dsl::mana::ManaCostDSL::parse("{3}").unwrap();
            let price = vec![CostAST::PayMana { mana }];
            let cost = |w: &mut World, target| {
                w.play.combat.active = Some(P1);
                w.play.combat.defender = Some(P2);
                w.play.combat.rules = w.live_rules().unwrap();
                combat::attack_costs(w, &Declaration::from([(a, target)]))
            };
            assert_eq!(cost(&mut w, AttackTarget::Player(P2)), price);
            assert!(cost(&mut w, AttackTarget::Player(P1)).is_empty());
            assert!(cost(&mut w, AttackTarget::Permanent(b)).is_empty());
            let key = w.zones.object(b).unwrap().card;
            Arc::make_mut(&mut w.defs).get_mut(&key).unwrap().faces[0].card_types =
                vec!["Luminary".into()];
            w.rebuild_statics().unwrap();
            assert_eq!(cost(&mut w, AttackTarget::Permanent(b)), price);
            w.move_card(
                b,
                ZoneKind::Graveyard,
                None,
                crate::events::ZoneChangeCause::Other,
            )
            .unwrap();
            w.fire_hooks(TurnEvent::TurnBegins {
                player: P1,
                turn: 3,
            })
            .unwrap();
            assert_eq!(cost(&mut w, AttackTarget::Player(P2)), price);
            w.fire_hooks(TurnEvent::TurnBegins {
                player: P2,
                turn: 4,
            })
            .unwrap();
            assert!(cost(&mut w, AttackTarget::Player(P2)).is_empty());
        }

        // REQ-TURN-002. No life is due unless the player actually
        // declares an attacker against the protected player.
        #[test]
        fn req_layer_003_declaration_price_is_paid_by_the_attacker() {
            let (mut w, a, b) = board(&[], &[]);
            define(
                &mut w,
                b,
                json!([{"type":"RULE","kind":"ATTACK_COST","per":"EACH_ATTACKER",
                "attackTarget":{"ref":"CONTROLLER"},
                "cost":[{"cost":"PAY_LIFE","amount":{"LITERAL":3}}]}]),
                None,
            );
            let life = w.game.player(P1).unwrap().life();
            let protected = w.game.player(P2).unwrap().life();
            for choose in [false, true] {
                let mut session =
                    ChoiceSession::start(w.clone(), |w: &mut World, c: &mut ChoiceContext<'_>| {
                        w.combat_step(Step::DeclareAttackers, P1, c)
                    })
                    .unwrap();
                let response = if choose {
                    attack(a)
                } else {
                    ChoiceResponse::SubmitAttackers {
                        attacks: Vec::new(),
                    }
                };
                let request = session.pending().unwrap().request_id;
                session.submit(request, response).unwrap();
                let Status::Done { state, .. } = session.status() else {
                    panic!("unfinished declaration")
                };
                assert_eq!(
                    state.game.player(P1).unwrap().life(),
                    life - if choose { 3 } else { 0 }
                );
                assert_eq!(state.game.player(P2).unwrap().life(), protected);
            }
        }

        // REQ-LAYER-003. CR 508.1j, 509.1g.
        #[test]
        fn req_layer_003_combat_payment_uses_live_source_counters() {
            let (mut w, a, b) = board(&[], &[]);
            let amount = json!({"MATH":{"op":"MUL","lhs":{"LITERAL":2},
                "rhs":{"ATTR":{"ref":"SELF","attr":{"COUNTERS":"charge"}}}}});
            define(
                &mut w,
                a,
                json!([
                    {"type":"RULE","kind":"ATTACK_COST","attackers":{"ref":"SELF"},"genericAmount":amount},
                    {"type":"RULE","kind":"BLOCK_COST","blockers":{"ref":"SELF"},"genericAmount":amount}
                ]),
                None,
            );
            w.rebuild_statics().unwrap();
            w.play.combat.active = Some(P1);
            w.play.combat.defender = Some(P2);
            let attack = Declaration::from([(a, AttackTarget::Player(P2))]);
            w.play.combat.rules = w.live_rules().unwrap();
            assert!(combat::attack_costs(&w, &attack).is_empty());
            w.emit(
                &mut ChoiceContext::auto_default(),
                EventBatch::from_events(vec![GameEvent::AddCounters {
                    target: CounterTarget::Object(a),
                    kind: "charge".into(),
                    amount: 3,
                }]),
            )
            .unwrap();
            w.play.combat.rules = w.live_rules().unwrap();
            let cost = vec![CostAST::PayMana {
                mana: fineprint_dsl::mana::ManaCostDSL::parse("{6}").unwrap(),
            }];
            assert_eq!(combat::attack_costs(&w, &attack), cost);
            w.play.combat.active = Some(P2);
            w.play.combat.defender = Some(P1);
            w.permanents
                .set_attack(b, Attacking::Attacking(Some(AttackTarget::Player(P1))))
                .unwrap();
            let blocks = BTreeMap::from([(a, BTreeSet::from([b]))]);
            assert_eq!(combat::block_costs(&w, &blocks), cost);
        }

        /// REQ-LAYER-005. A player's team includes the controller.
        /// A teammate's creature ceases to contribute after a control change.
        #[test]
        fn req_layer_005_team_control_uses_current_controller() {
            let (mut w, a, b) = board(&[], &[]);
            let other = w.game.add_player(20).unwrap();
            w.game.add_player(20).unwrap();
            crate::format::paired::install(&mut w.game);
            let team = json!({"zones":["BATTLEFIELD"],"pred":"CONTROLLED_BY","player":{"players":"YOUR_TEAM"}});
            define(
                &mut w,
                a,
                json!([{"type":"CHAR","layer":"7c","affected":{"ref":"SELF"},
                    "modification":{"op":"MODIFY_PT","power":{"COUNT":team},"toughness":0}}]),
                Some(json!({"pred":"CONTROLS","player":{"players":"TEAMMATES"},"selector":team})),
            );
            w.rebuild_statics().unwrap();
            for (controller, power) in [(P2, 4), (other, 2), (P2, 4)] {
                w.permanents.set_controller(b, controller, 3).unwrap();
                w.refresh_counts().unwrap();
                assert_eq!(pt(&w, a, &mut LayerCache::new()).0, power);
            }
        }

        /// REQ-LAYER-005. CR 810.10a. Opposing seats in a pair
        /// share a poison ledger. Each ledger counts once.
        #[test]
        fn req_layer_005_poison_aggregate_counts_shared_ledgers_once() {
            use crate::interp::InterpEnv;
            let (mut w, a, _) = board(&[], &[]);
            let third = w.game.add_player(20).unwrap();
            let fourth = w.game.add_player(20).unwrap();
            define(
                &mut w,
                a,
                json!([{"type":"CHAR","layer":"7c","affected":{"ref":"SELF"},
                "modification":{"op":"MODIFY_PT","power":{"MEMORY":"opponent.totalPoison"},"toughness":0}}]),
                None,
            );
            for (player, n) in [(P1, 2), (P2, 2), (third, 3), (fourth, 3)] {
                w.game.player_mut(player).unwrap().set_counter("poison", n);
            }
            w.rebuild_statics().unwrap();
            for (paired, n) in [(false, 8), (true, 3)] {
                if paired {
                    crate::format::paired::install(&mut w.game);
                }
                w.refresh_counts().unwrap();
                assert_eq!(
                    InterpEnv::condition_fact(&w, P1, "opponent.totalPoison"),
                    Some(n)
                );
                assert_eq!(pt(&w, a, &mut LayerCache::new()).0, 2 + n);
            }
        }

        /// REQ-LAYER-005. The count belongs to one opponent, never
        /// the controller and never a sum across several opponents.
        #[test]
        fn req_layer_005_poison_threshold_tracks_one_opponent() {
            let (mut w, a, _) = board(&[], &[]);
            let third = w.game.add_player(20).unwrap();
            define(
                &mut w,
                a,
                json!([{"type":"CHAR","layer":"7c","affected":{"ref":"SELF"},
                "modification":{"op":"MODIFY_PT","power":3,"toughness":2}}]),
                Some(
                    json!({"pred":"COMPARE","cmp":"GE","lhs":{"MEMORY":"opponent.maxPoison"},"rhs":{"LITERAL":4}}),
                ),
            );
            w.game.player_mut(P1).unwrap().set_counter("poison", 5);
            w.game.player_mut(P2).unwrap().set_counter("poison", 2);
            w.rebuild_statics().unwrap();
            for (n, p) in [(3, 2), (4, 5), (0, 2)] {
                w.game.player_mut(third).unwrap().set_counter("poison", n);
                w.refresh_counts().unwrap();
                assert_eq!(pt(&w, a, &mut LayerCache::new()).0, p);
            }
        }

        // REQ-LAYER-005. CR 105.2b, 613.1e-f. One multicolored
        // permanent supplies both counts in the initial tie.
        #[test]
        fn req_layer_005_color_comparison_tracks_a_tie() {
            use fineprint_dsl::card::ColorBitmask as Colors;
            // A colored tie and a board with no colored permanents both
            // produce equal counts. A green permanent breaks either tie.
            for multicolored in [true, false] {
                let (mut w, a, b) = board(&[], &[]);
                define(
                    &mut w,
                    a,
                    json!([{"type":"CHAR","layer":"5","affected":{"ref":"SELF"},
                "modification":{"op":"SET_COLORS","colors":["G"]}}]),
                    Some(json!({"pred":"TAPPED"})),
                );
                define(
                    &mut w,
                    b,
                    json!([{"type":"CHAR","layer":"6","affected":{"ref":"SELF"},
                "modification":{"op":"ADD_KEYWORD","keyword":"REACH"}}]),
                    Some(json!({
                        "pred":"COMPARE","cmp":"GE","lhs":{"COUNT":{"zones":["BATTLEFIELD"],"pred":"HAS_COLOR","value":{"name":"red"}}},
                        "rhs":{"COUNT":{"zones":["BATTLEFIELD"],"pred":"HAS_COLOR","value":{"name":"green"}}}
                    })),
                );
                for id in [a, b] {
                    let key = w.zones.object(id).unwrap().card;
                    let face = &mut Arc::make_mut(&mut w.defs).get_mut(&key).unwrap().faces[0];
                    face.mana_cost = None;
                    face.color_indicator = if multicolored && id == b {
                        Colors::new(Colors::RED.bits() | Colors::GREEN.bits())
                    } else {
                        None
                    };
                }
                let mut cache = LayerCache::new();
                w.rebuild_statics().unwrap();
                for tapped in [false, true, false] {
                    w.permanents.set_tapped(a, tapped).unwrap();
                    w.refresh_counts().unwrap();
                    assert_eq!(has(&read(&w, b, &mut cache), "REACH"), !tapped);
                }
            }
        }

        /// REQ-LAYER-003/005. CR 613.1e-f. A per-color defense depends
        /// on the recipient's evaluated color even when a different permanent
        /// supplies it. The same cache also observes the condition expiring.
        #[test]
        fn req_layer_005_recipient_color_defense_tracks_later_changes() {
            let (mut w, a, b) = board(&[], &[]);
            define(
                &mut w,
                a,
                json!([{"type":"CHAR","layer":"5","affected":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"},
                    "modification":{"op":"SET_COLORS","colors":["G"]}}]),
                Some(json!({"pred":"TAPPED"})),
            );
            define(
                &mut w,
                b,
                json!([{"type":"CHAR","layer":"6","affected":{"zones":["BATTLEFIELD"],"op":"AND",
                    "conditions":[{"pred":"SAME_AS","ref":"SELF"},{"pred":"HAS_COLOR","value":{"name":"green"}}]},
                    "modification":{"op":"ADD_ABILITY","ability":{"abilityId":"test.shield","kind":"KEYWORD",
                        "keyword":"PROTECTION","params":{"from":[{"pred":"HAS_COLOR","value":{"name":"green"}}]}}}}]),
                None,
            );
            let key = w.zones.object(b).unwrap().card;
            let face = &mut Arc::make_mut(&mut w.defs).get_mut(&key).unwrap().faces[0];
            face.mana_cost = None;
            face.color_indicator = None;
            let mut cache = LayerCache::new();
            w.rebuild_statics().unwrap();
            for tapped in [false, true, false] {
                w.permanents.set_tapped(a, tapped).unwrap();
                w.refresh_counts().unwrap();
                assert_eq!(has(&read(&w, b, &mut cache), "PROTECTION"), tapped);
                assert!(!has(&read(&w, a, &mut cache), "PROTECTION"));
            }
        }

        /// REQ-LAYER-003/005. The layer-five color is visible to a
        /// different source's later condition, in either timestamp order.
        #[test]
        fn req_layer_005_independent_color_change_precedes_keyword_grant() {
            for reverse in [true, false] {
                let (mut w, a, b) = board(&[], &[]);
                let mut parts = [
                    (
                        a,
                        json!([{"type":"CHAR","layer":"5","affected":{"ref":"SELF"},
                        "modification":{"op":"SET_COLORS","colors":["G"]}}]),
                        json!({"pred":"TAPPED"}),
                    ),
                    (
                        b,
                        json!([{"type":"CHAR","layer":"6","affected":{"ref":"SELF"},
                        "modification":{"op":"ADD_KEYWORD","keyword":"REACH"}}]),
                        json!({"pred":"COMPARE","cmp":"GE","lhs":{"COUNT":{"zones":["BATTLEFIELD"],
                        "pred":"HAS_COLOR","value":{"name":"green"}}},"rhs":{"LITERAL":1}}),
                    ),
                ];
                if reverse {
                    parts.reverse();
                }
                for (id, effects, condition) in parts {
                    define(&mut w, id, effects, Some(condition));
                    let key = w.zones.object(id).unwrap().card;
                    let face = &mut Arc::make_mut(&mut w.defs).get_mut(&key).unwrap().faces[0];
                    face.mana_cost = None;
                    face.color_indicator = None;
                }
                let mut cache = LayerCache::new();
                w.rebuild_statics().unwrap();
                for tapped in [false, true, false] {
                    w.permanents.set_tapped(a, tapped).unwrap();
                    w.refresh_counts().unwrap();
                    assert_eq!(has(&read(&w, b, &mut cache), "REACH"), tapped);
                }
            }
        }

        /// REQ-LAYER-005, REQ-CORE-004. CR 903.3b-c, 113.8.
        /// Grant by ownership, trigger under current control, and project
        /// the identical public result without divulging a hidden card.
        #[test]
        fn req_layer_005_leader_control_rechecks_triggered_keyword() {
            use crate::triggers::{EventField, TriggerEvent};
            use fineprint_dsl::ability::{EventKind, FilterValue};
            let (mut w, a, b) = board(&[], &[]);
            let member = json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[
                {"pred":"HAS_DESIGNATION","kind":"LEADER"},{"pred":"CONTROLLED_BY","player":{"ref":"CONTROLLER"}}]});
            define(
                &mut w,
                a,
                json!([{"type":"CHAR","layer":"6","affected":member,
                "modification":{"op":"ADD_ABILITY","ability":{"kind":"KEYWORD","keyword":"DETHRONE","abilityId":"test.leaderDethrone"}}}]),
                None,
            );
            define(&mut w, b, json!([]), None);
            w.play
                .command
                .leaders
                .insert(w.zones.object(b).unwrap().card, P2);
            let event = TriggerEvent::new(vec![EventKind::Attacks])
                .with_object(None, Some(b))
                .with_field("defender", EventField::Player(P2))
                .with_field(
                    "defenderHasMostLife",
                    EventField::Value(FilterValue::Bool(true)),
                );
            w.rebuild_statics().unwrap();
            w.detect_events(std::slice::from_ref(&event)).unwrap();
            assert!(w.play.waiting.is_empty());
            w.permanents.set_controller(b, P1, 2).unwrap();
            w.refresh_statics(&[b]).unwrap();
            w.detect_events(std::slice::from_ref(&event)).unwrap();
            assert_eq!(w.play.waiting.len(), 1);
            assert_eq!(w.play.waiting[0].0.controller, P1);
            assert_eq!(w.play.waiting[0].0.source, Some(b));
            w.permanents.set_controller(b, P2, 2).unwrap();
            w.refresh_statics(&[b]).unwrap();
            w.detect_events(&[event]).unwrap();
            assert_eq!(w.play.waiting.len(), 1);
        }

        /// REQ-LAYER-005, REQ-CORE-006. CR 903.3, 113.8.
        #[test]
        fn req_layer_005_leader_grant_projects_owner_and_trigger_controller() {
            use crate::triggers::TriggerEvent;
            use fineprint_dsl::ability::EventKind;
            let (mut w, a, b) = board(&[], &[]);
            let member = json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[
                {"pred":"IS_CREATURE"},{"pred":"HAS_DESIGNATION","kind":"LEADER"},
                {"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}}]});
            let trigger = json!({"kind":"TRIGGERED","abilityId":"test.leaderEntry",
                "trigger":{"mode":"EVENT","event":{"kind":"ENTERS","batch":"EACH",
                    "subject":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}}},
                "effect":[{"op":"DRAW","player":{"ref":"CONTROLLER"},"count":{"LITERAL":1}}]});
            define(&mut w, a, json!([]), None);
            define(
                &mut w,
                b,
                json!([
                    {"type":"CHAR","layer":"6","affected":member,"modification":{"op":"ADD_ABILITY","ability":trigger}},
                    {"type":"CHAR","layer":"7c","affected":member,"modification":{"op":"MODIFY_PT","power":3,"toughness":2}}
                ]),
                None,
            );
            let hidden = w.game.issue_card_id().unwrap();
            Arc::make_mut(&mut w.defs).insert(hidden, defs().remove(0));
            w.zones
                .create_object(&mut w.ids, hidden, P1, MoveRequest::new(ZoneKind::Library))
                .unwrap();
            // The P2-owned source and the P1-owned leader swap controllers.
            for (id, owner, controller) in [(a, P1, P2), (b, P2, P1)] {
                w.play
                    .command
                    .leaders
                    .insert(w.zones.object(id).unwrap().card, owner);
                w.permanents.set_controller(id, controller, 2).unwrap();
            }
            w.rebuild_statics().unwrap();
            let mut cache = LayerCache::new();
            assert_eq!(pt(&w, a, &mut cache), (5, 6));
            assert_eq!(pt(&w, b, &mut cache), (2, 4));
            let event = TriggerEvent::new(vec![EventKind::Enters]).with_object(None, Some(b));
            w.detect_events(&[event]).unwrap();
            assert_eq!(w.play.waiting.len(), 1);
            assert_eq!(w.play.waiting[0].0.controller, P2);
            assert_eq!(w.play.waiting[0].0.source, Some(a));
            let source = crate::view::ViewSource::new(
                &w.game,
                &w.zones,
                &w.permanents,
                &w.memories,
                &w.play.knowledge,
                &w.defs,
            )
            .with_command_state(&w.play.command.damage, w.command_leaders())
            .with_events(&w.events);
            let view = crate::view::project_view(&source, crate::view::Viewer::Spectator).unwrap();
            let mut augmented = w.command_leaders().clone();
            augmented.insert(hidden, P1);
            let same = source.with_command_state(&w.play.command.damage, &augmented);
            let projected =
                crate::view::project_view(&same, crate::view::Viewer::Spectator).unwrap();
            assert_eq!(view.to_json().unwrap(), projected.to_json().unwrap());
            for (id, power) in [(a, 5), (b, 2)] {
                let entry = view
                    .zones
                    .battlefield
                    .iter()
                    .find(|v| v.object_id == format!("OBJ_{}", id.get()))
                    .unwrap();
                assert_eq!(
                    entry.evaluated_characteristics.as_ref().unwrap().power,
                    Some(power)
                );
            }
        }

        /// REQ-LAYER-003, REQ-ING-008. CR 205.1a-b, 305.7, 608.2d, 611.2c.
        /// The resolving controller chooses one type. Preserve unrelated
        /// subtypes and restore the original subtypes at cleanup.
        #[test]
        fn req_layer_003_creature_type_choice_is_local_and_replayable() {
            use crate::turn::TurnHost;
            let (mut w, source, target) = board(&[], &[]);
            let key = w.zones.object(target).unwrap().card;
            let f = &mut Arc::make_mut(&mut w.defs).get_mut(&key).unwrap().faces[0];
            f.card_types = vec!["Land".into(), "Creature".into()];
            f.subtypes = vec!["Forest".into(), "Warrior".into()];
            w.game
                .stamp_object(target, StampReason::EntersZone)
                .unwrap();
            w.rebuild_statics().unwrap();
            let part = |layer: &str, m: Value| json!({"type":"CHAR","layer":layer,"affected":{"ref":"TARGET","slot":0},"modification":m});
            for bad in [
                part("4", json!({"op":"CHOOSE_CREATURE_TYPE"})),
                part("4", json!({"op":"CHOOSE_CREATURE_TYPE","keep":1})),
                part(
                    "4",
                    json!({"op":"CHOOSE_CREATURE_TYPE","keep":false,"except":"Swamp"}),
                ),
                part(
                    "4",
                    json!({"op":"CHOOSE_CREATURE_TYPE","keep":false,"except":true}),
                ),
                part(
                    "4",
                    json!({"op":"CHOOSE_CREATURE_TYPE","keep":true,"extra":true}),
                ),
                part("5", json!({"op":"CHOOSE_CREATURE_TYPE","keep":false})),
                part(
                    "4",
                    json!({"op":"CHOOSE_BASIC_LAND_TYPE","keep":false,"options":["Plains","Plains"]}),
                ),
                part(
                    "4",
                    json!({"op":"CHOOSE_BASIC_LAND_TYPE","keep":true,"options":["Plains","Cave"]}),
                ),
                part("4", json!({"op":"CHOOSE_BASIC_LAND_TYPE","keep":1})),
            ] {
                let effects =
                    serde_json::from_value::<Vec<fineprint_dsl::ability::StaticEffect>>(json!([
                        bad
                    ]))
                    .unwrap();
                assert!(crate::layers::statics::check_resolved(&effects).is_err());
            }
            for keep in [true, false] {
                for (modification, reject, accept) in [
                    (
                        json!({"op":"CHOOSE_CREATURE_TYPE","keep":keep}),
                        "Forest",
                        "Wizard",
                    ),
                    (
                        json!({"op":"CHOOSE_CREATURE_TYPE","keep":keep,"except":"Human"}),
                        "Human",
                        "Wizard",
                    ),
                    (
                        json!({"op":"CHOOSE_BASIC_LAND_TYPE","keep":keep}),
                        "Cave",
                        "Island",
                    ),
                    (
                        json!({"op":"CHOOSE_BASIC_LAND_TYPE","keep":keep,"options":["Swamp","Island"]}),
                        "Mountain",
                        "Island",
                    ),
                ] {
                    let effects = json!([part("4", modification)]);
                    let checked =
                        serde_json::from_value::<Vec<fineprint_dsl::ability::StaticEffect>>(
                            effects.clone(),
                        )
                        .unwrap();
                    crate::layers::statics::check_resolved(&checked).unwrap();
                    let ability = serde_json::from_value(json!({"op":"CREATE_CONTINUOUS_EFFECT",
                            "duration":{"kind":"UNTIL_END_OF_TURN"},"effects":effects}))
                    .unwrap();
                    let run = |w: &mut World, c: &mut ChoiceContext<'_>| {
                        let mut ctx = EvalContext::new(P1);
                        ctx.source = Some(source);
                        ctx.targets = vec![Some(crate::interp::Referent::Object(target))];
                        w.instruction(c, &ctx, &ability)
                    };
                    let mut session = ChoiceSession::start(w.clone(), run).unwrap();
                    let q = session.pending().unwrap();
                    assert_eq!(q.chooser, P1);
                    let id = q.request_id;
                    let answer = |name: &str| ChoiceResponse::SubmitChoiceValue {
                        value: crate::choice::ChoiceValue::Text(name.to_string()),
                    };
                    assert!(session.submit(id, answer(reject)).is_err());
                    session.submit(id, answer(accept)).unwrap();
                    let Status::Done { state, .. } = session.status() else {
                        panic!("expected one type choice")
                    };
                    let names = |w: &World| {
                        w.combat_object(target)
                            .unwrap()
                            .characteristics
                            .subtypes
                            .clone()
                    };
                    assert!(names(state).contains(accept));
                    assert_eq!(names(state).contains("Warrior"), accept == "Island" || keep);
                    assert_eq!(names(state).contains("Forest"), accept == "Wizard" || keep);
                    let view = state.combat_object(target).unwrap();
                    let intrinsic = |kind: &str| {
                        view.characteristics.abilities.iter().any(|ability|
                            matches!(ability,fineprint_dsl::ability::AbilityAST::Activated(a) if a.base.ability_id==format!("intrinsic.{kind}")))
                    };
                    assert_eq!(intrinsic("Island"), accept == "Island");
                    assert_eq!(intrinsic("Forest"), accept == "Wizard" || keep);
                    let replay = ChoiceSession::replay(w.clone(), run, session.answers()).unwrap();
                    assert_eq!(replay.state_hash(), session.state_hash());
                    let mut next = state.clone();
                    next.end_of_turn_cleanup().unwrap();
                    assert_eq!(names(&next), names(&w));
                }
            }
        }

        /// REQ-LAYER-003, REQ-CORE-006. CR 608.2d, 611.2c. One late choice
        /// applies its keyword and shared bonus to the already selected target.
        #[test]
        fn req_layer_003_options_share_target_and_expire_together() {
            use crate::turn::TurnHost;
            let (mut w, source, target) = board(&[], &[]);
            define(&mut w, source, json!([]), None);
            define(&mut w, target, json!([]), None);
            w.rebuild_statics().unwrap();
            let original = DamageHost::facts(&w, target).unwrap().power;
            let modes=["REACH","FLYING"].map(|word|json!({"id":word,"effect":[
                {"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},
                "effects":[
                    {"type":"CHAR","layer":"7c","affected":{"ref":"TARGET","slot":0},
                    "modification":{"op":"MODIFY_PT","power":3,"toughness":1}},
                    {"type":"CHAR","layer":"6","affected":{"ref":"TARGET","slot":0},
                    "modification":{"op":"ADD_ABILITY","ability":{"abilityId":"option.1","kind":"KEYWORD","keyword":word}}}]}]}));
            let ability = serde_json::from_value(json!({"op":"REPEAT","times":{"LITERAL":1},"body":[
                {"op":"CHOOSE_MODE","min":1,"max":1,"chooser":{"ref":"CONTROLLER"},"modes":modes}]}))
            .unwrap();
            let run = |w: &mut World, c: &mut ChoiceContext<'_>| {
                let mut ctx = EvalContext::new(P1);
                ctx.source = Some(source);
                ctx.targets = vec![Some(crate::interp::Referent::Object(target))];
                w.instruction(c, &ctx, &ability)
            };
            for index in [0, 1] {
                let mut session = ChoiceSession::start(w.clone(), run).unwrap();
                let q = session.pending().unwrap();
                assert_eq!(q.chooser, P1);
                assert_eq!((q.min, q.max), (1, 1));
                session
                    .submit(
                        q.request_id,
                        ChoiceResponse::SelectModes { modes: vec![index] },
                    )
                    .unwrap();
                let Status::Done { state, .. } = session.status() else {
                    panic!("choice did not finish")
                };
                let live = state.combat_object(target).unwrap();
                assert_eq!(has(&live, "REACH"), index == 0);
                assert_eq!(has(&live, "FLYING"), index == 1);
                assert_eq!(
                    DamageHost::facts(state, target).unwrap().power,
                    original + 3
                );
                let replay = ChoiceSession::replay(w.clone(), run, session.answers()).unwrap();
                assert_eq!(replay.state_hash(), session.state_hash());
                let mut next = state.clone();
                next.end_of_turn_cleanup().unwrap();
                let expired = next.combat_object(target).unwrap();
                assert!(!has(&expired, "REACH") && !has(&expired, "FLYING"));
                assert_eq!(DamageHost::facts(&next, target).unwrap().power, original);
            }
        }

        /// REQ-LAYER-003. CR 608.2d, 702.16. Choose one protection
        /// during resolution and prevent only the matching damage.
        #[test]
        fn req_layer_003_resolution_choice_grants_one_color() {
            for (index, damage) in [(0, 1), (1, 0)] {
                let (mut w, protected, dealer) = board(&[], &[]);
                define(&mut w, protected, json!([]), None);
                define(&mut w, dealer, json!([]), None);
                let key = w.zones.object(dealer).unwrap().card;
                let face = &mut Arc::make_mut(&mut w.defs).get_mut(&key).unwrap().faces[0];
                face.mana_cost = Some(fineprint_dsl::mana::ManaCostDSL::parse("{R}").unwrap());
                w.rebuild_statics().unwrap();
                let modes = ["blue", "red"].map(|color| {
                    json!({"id":color,"effect":[
                    {"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},
                    "effects":[{"type":"CHAR","layer":"6","affected":{"ref":"SELF"},
                    "modification":{"op":"ADD_ABILITY","ability":{"abilityId":"test.choice",
                    "kind":"KEYWORD","keyword":"PROTECTION","params":{"from":[
                    {"pred":"HAS_COLOR","value":{"name":color}}]}}}}]}]})
                });
                let ability = serde_json::from_value(json!({"op":"CHOOSE_MODE","min":1,"max":1,
                    "chooser":{"ref":"CONTROLLER"},"modes":modes}))
                .unwrap();
                let mut session = ChoiceSession::start(w, move |w, choices| {
                    let mut ctx = EvalContext::new(P1);
                    ctx.source = Some(protected);
                    w.instruction(choices, &ctx, &ability)?;
                    w.apply_combat_damage(
                        &[CombatDamage {
                            source: dealer,
                            target: DamageTarget::Object(protected),
                            amount: 1,
                        }],
                        choices,
                    )
                })
                .unwrap();
                let id = session.pending().unwrap().request_id;
                session
                    .submit(id, ChoiceResponse::SelectModes { modes: vec![index] })
                    .unwrap();
                let Status::Done { state, .. } = session.status() else {
                    panic!("expected one color choice")
                };
                assert!(has(&state.combat_object(protected).unwrap(), "PROTECTION"));
                assert_eq!(state.events.markers().damage(protected), damage);
            }
        }

        // REQ-LAYER-005, REQ-TURN-002. CR 702.22c, j, k.
        // A matching holder alone cannot lend unrestricted banding.
        #[test]
        fn req_layer_005_bands_with_other_requires_matching_members() {
            let (mut w, a, b) = board(&[], &[]);
            define(
                &mut w,
                a,
                json!([{"type":"CHAR","layer":"6","affected":{"ref":"SELF"},
                "modification":{"op":"ADD_ABILITY","ability":{"abilityId":"test.bands","kind":"KEYWORD",
                    "keyword":"BANDING","params":{"bandsWithOther":{"zones":["BATTLEFIELD"],"pred":"HAS_SUPERTYPE",
                        "value":{"name":"Legendary"}}}}}}]),
                None,
            );
            define(&mut w, b, json!([]), None);
            for (first, second) in [(true, false), (false, true), (true, true), (false, false)] {
                for (id, legendary) in [(a, first), (b, second)] {
                    let key = w.zones.object(id).unwrap().card;
                    let face = &mut Arc::make_mut(&mut w.defs).get_mut(&key).unwrap().faces[0];
                    face.supertypes.clear();
                    if legendary {
                        face.supertypes.push("Legendary".into());
                    }
                }
                w.rebuild_statics().unwrap();
                for declaration in [false, true] {
                    assert_eq!(
                        w.banding_right(&BTreeSet::from([a, b]), declaration),
                        first && second
                    );
                }
            }
        }

        /// REQ-LAYER-005. Check the actual spell record and this turn's
        /// declarations, independently of zone neighbors or current combat.
        #[test]
        fn req_layer_005_history_guards_distinguish_objects_and_turns() {
            for cast in [false, true] {
                let (mut w, a, b) = board(&[], &[]);
                let gate = if cast {
                    json!({"pred":"WAS_CAST"})
                } else {
                    json!({"pred":"HAS_DESIGNATION","kind":"attackedThisTurn"})
                };
                define(
                    &mut w,
                    a,
                    json!([{"type":"CHAR","layer":"7c","affected":{"ref":"SELF"},
                    "modification":{"op":"MODIFY_PT","power":2,"toughness":1}}]),
                    Some(gate),
                );
                w.rebuild_statics().unwrap();
                let mut cache = LayerCache::new();
                for id in [b, a] {
                    if cast {
                        w.memories
                            .get_mut_or_default(id)
                            .set_spell_history(crate::memory::SpellHistory::default());
                    } else {
                        w.record_attacked(&BTreeMap::from([(id, AttackTarget::Player(P2))]));
                    }
                    w.refresh_counts().unwrap();
                    assert_eq!(pt(&w, a, &mut cache), if id == a { (4, 5) } else { (2, 4) });
                }
                w.play.attacked.clear();
                w.refresh_counts().unwrap();
                assert_eq!(pt(&w, a, &mut cache), if cast { (4, 5) } else { (2, 4) });
            }
        }

        /// REQ-LAYER-003. CR 702.26a and 613.1f. Check the granted ability before phasing.
        #[test]
        fn req_layer_003_phasing_uses_current_abilities() {
            let (mut w, a, b) = board(&[], &[]);
            define(
                &mut w,
                a,
                json!([{"type":"CHAR","layer":"6","affected":{"ref":"SELF"},
                  "modification":{"op":"ADD_ABILITY","ability":{"kind":"KEYWORD","keyword":"PHASING","abilityId":"gift"}}}]),
                None,
            );
            w.rebuild_statics().unwrap();
            w.phasing_step(P2).unwrap();
            assert!(!w.permanents.get(a).unwrap().status().phased_out);
            w.phasing_step(P1).unwrap();
            assert!(w.permanents.get(a).unwrap().status().phased_out);
            assert!(!w.permanents.get(b).unwrap().status().phased_out);
            w.phasing_step(P1).unwrap();
            assert!(!w.permanents.get(a).unwrap().status().phased_out);
            define(&mut w, a, json!([]), None);
            w.rebuild_statics().unwrap();
            w.phasing_step(P1).unwrap();
            assert!(!w.permanents.get(a).unwrap().status().phased_out);
        }

        /// REQ-LAYER-003. CR 509.1a–b, 609.4. Two independent blocking permissions.
        #[test]
        fn req_layer_003_as_reach_and_untapped_only_affect_block_eligibility() {
            let (mut w, a, b) = board(&["FLYING"], &[]);
            w.play.combat.active = Some(P1);
            w.play.combat.defender = Some(P2);
            w.permanents.set_tapped(b, true).unwrap();
            w.permanents
                .set_attack(a, Attacking::Attacking(Some(AttackTarget::Player(P2))))
                .unwrap();
            let block = BTreeMap::from([(b, BTreeSet::from([a]))]);
            for (tap, reach, matched) in [
                (true, false, true),
                (false, true, true),
                (true, true, false),
                (true, true, true),
                (false, false, false),
            ] {
                let mut effects = Vec::new();
                if tap {
                    effects.push(json!({"type":"RULE","kind":"EVASION","blockers":{"ref":"SELF"},"asUntapped":true}));
                }
                if reach {
                    let attackers = if matched {
                        json!({"pred":"IS_CREATURE"})
                    } else {
                        json!({"ref":"SELF"})
                    };
                    effects.push(json!({"type":"RULE","kind":"EVASION","blockers":{"ref":"SELF"},"attackers":attackers,"asReach":true}));
                }
                define(&mut w, b, json!(effects), None);
                w.rebuild_statics().unwrap();
                w.play.combat.rules = w.live_rules().unwrap();
                assert_eq!(
                    combat::check_block_declaration(&w, &block).is_ok(),
                    tap && reach && matched
                );
                assert!(w.permanents.get(b).unwrap().status().tapped);
                assert!(!has(&w.combat_object(b).unwrap(), "REACH"));
            }
        }

        // REQ-LAYER-003. CR 509.1b, 609.4, 702.28. The blocker
        // may ignore shadow without also ignoring flying.
        #[test]
        fn req_layer_003_ignore_shadow_only_for_selected_blocker() {
            for flying in [false, true] {
                let mut keywords = vec!["SHADOW"];
                if flying {
                    keywords.push("FLYING");
                }
                let (mut w, a, b) = board(&keywords, &[]);
                w.play.combat.active = Some(P1);
                w.play.combat.defender = Some(P2);
                w.permanents
                    .set_attack(a, Attacking::Attacking(Some(AttackTarget::Player(P2))))
                    .unwrap();
                let block = BTreeMap::from([(b, BTreeSet::from([a]))]);
                for enabled in [false, true, false] {
                    let effects = if enabled {
                        json!([{"type":"RULE","kind":"EVASION","ignoreShadow":true,"blockers":{"ref":"SELF"}}])
                    } else {
                        json!([])
                    };
                    define(&mut w, b, effects, None);
                    w.rebuild_statics().unwrap();
                    w.play.combat.rules = w.live_rules().unwrap();
                    assert_eq!(
                        combat::check_block_declaration(&w, &block).is_ok(),
                        enabled && !flying
                    );
                }
            }
        }

        /// REQ-LAYER-003/005. CR 702.14. Losing one walk leaves both the other
        /// walk and a compound ability incorporating the same land subtype intact.
        #[test]
        fn req_layer_005_landwalk_scoped_removal_and_interpretation() {
            let (mut w, a, b) = board(&[], &[]);
            let key = w.zones.object(a).unwrap().card;
            let face = &mut Arc::make_mut(&mut w.defs).get_mut(&key).unwrap().faces[0];
            for (id, types) in [
                ("ta", json!(["Forest"])),
                ("tb", json!(["Island"])),
                ("tc", json!([{"kind":"SUPERTYPE","value":"Snow"},"Forest"])),
            ] {
                face.abilities.push(serde_json::from_value(json!({"kind":"KEYWORD","abilityId":id,"keyword":"LANDWALK","params":{"types":types}})).unwrap());
            }
            for (remove, forest, island, remaining) in [
                (None, true, true, 3),
                (Some("FORESTWALK"), false, true, 2),
                (Some("LANDWALK"), false, false, 0),
            ] {
                let effects = remove.map_or_else(
                    || json!([]),
                    |keyword| {
                        json!([{"type":"CHAR","layer":"6",
                    "affected":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"},
                    "modification":{"op":"REMOVE_KEYWORD","keyword":keyword,"allInstances":true}}])
                    },
                );
                define(&mut w, b, effects, None);
                w.rebuild_statics().unwrap();
                let view = crate::interp::InterpEnv::object(&w, a).unwrap();
                let count = view
                    .characteristics
                    .abilities
                    .iter()
                    .filter(|a| matches!(a, AbilityAST::Keyword(k) if k.keyword=="LANDWALK"))
                    .count();
                assert_eq!(count, remaining);
                for (keyword, expected) in [
                    ("FORESTWALK", forest),
                    ("ISLANDWALK", island),
                    ("LANDWALK", remaining > 0),
                ] {
                    let test =
                        serde_json::from_value(json!({"pred":"HAS_KEYWORD","keyword":keyword}))
                            .unwrap();
                    assert_eq!(
                        crate::interp::eval_predicate_object(
                            &w,
                            &crate::interp::EvalContext::new(P1),
                            &test,
                            &view
                        )
                        .unwrap(),
                        expected
                    );
                }
            }
        }

        /// REQ-LAYER-003/005. CR 702.14. A granted keyword retains its
        /// matching land subtype and disappears when its gate turns off.
        #[test]
        fn req_layer_005_landwalk_grant_tracks_ability_and_land() {
            let (mut w, a, b) = board(&[], &[]);
            define(
                &mut w,
                a,
                json!([
                    {"type":"CHAR","layer":"6","affected":{"ref":"SELF"},
                     "modification":{"op":"ADD_ABILITY","ability":{"abilityId":"test.walk","kind":"KEYWORD",
                        "keyword":"LANDWALK","params":{"types":["Forest"]}}}}
                ]),
                Some(json!({"pred":"UNTAPPED"})),
            );
            define(&mut w, b, json!([]), None);
            w.play.combat.active = Some(P1);
            w.play.combat.defender = Some(P2);
            w.permanents
                .set_attack(a, Attacking::Attacking(Some(AttackTarget::Player(P2))))
                .unwrap();
            let block = BTreeMap::from([(b, BTreeSet::from([a]))]);
            for (land, tapped, ignore, blocked) in [
                ("Island", false, None, true),
                ("Forest", false, None, false),
                ("Forest", true, None, true),
                ("Forest", false, Some("Island"), false),
                ("Forest", false, Some("Forest"), true),
                ("Forest", false, Some("ALL"), true),
                ("Forest", false, None, false),
            ] {
                let effects = ignore.map_or_else(
                    || json!([]),
                    |name| {
                        json!([{
                            "type":"RULE","kind":"EVASION","ignoreLandwalk":name
                        }])
                    },
                );
                define(&mut w, b, effects, None);
                let key = w.zones.object(b).unwrap().card;
                let face = &mut Arc::make_mut(&mut w.defs).get_mut(&key).unwrap().faces[0];
                face.card_types = vec!["Land".into(), "Creature".into()];
                face.subtypes = vec![land.into()];
                w.permanents.set_tapped(a, tapped).unwrap();
                w.rebuild_statics().unwrap();
                w.play.combat.rules = w.live_rules().unwrap();
                assert_eq!(
                    combat::check_block_declaration(&w, &block).is_ok(),
                    blocked,
                    "{land} {tapped}"
                );
            }
        }

        /// REQ-LAYER-003. CR 305.2, 611.2a. A resolution changes only
        /// the controller's limit and independent resolutions stack.
        #[test]
        fn req_layer_003_player_restrictions_follow_their_own_duration() {
            use crate::turn::TurnHost;
            let (mut w, a, _) = board(&[], &[]);
            define(
                &mut w,
                a,
                json!([{"type":"RULE","kind":"PROHIBITION","action":"PLAY_LAND","players":{"ref":"CONTROLLER"}}]),
                None,
            );
            w.rebuild_statics().unwrap();
            let mut ctx = EvalContext::new(P1);
            ctx.source = Some(a);
            ctx.targets = vec![Some(crate::interp::Referent::Player(P2))];
            let ability=serde_json::from_value(json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},
                "effects":[{"type":"RULE","kind":"PROHIBITION","action":"PLAY_LAND","players":{"ref":"TARGET","slot":0}},
                    {"type":"RULE","kind":"LIFE_RULE","action":"CANT_GAIN_LIFE","players":{"ref":"TARGET","slot":0}}]})).unwrap();
            let prohibited = |w: &World, p| {
                w.live_rules()
                    .unwrap()
                    .applying(RuleKind::Prohibition, p)
                    .any(|entry| entry.action() == Some("PLAY_LAND"))
            };
            assert!(prohibited(&w, P1));
            assert!(!prohibited(&w, P2));
            w.instruction(&mut ChoiceContext::auto_default(), &ctx, &ability)
                .unwrap();
            assert!(prohibited(&w, P2));
            w.move_card(
                a,
                ZoneKind::Graveyard,
                None,
                crate::events::ZoneChangeCause::Other,
            )
            .unwrap();
            assert!(!prohibited(&w, P1));
            assert!(prohibited(&w, P2));
            assert!(!w.life_prohibited(P1, 1));
            assert!(w.life_prohibited(P2, 1));
            assert!(!w.life_prohibited(P2, -1));
            w.end_of_turn_cleanup().unwrap();
            assert!(!prohibited(&w, P2));
            assert!(!w.life_prohibited(P2, 1));
        }

        /// REQ-LAYER-003. CR 305.2, 611.2a.
        #[test]
        fn req_layer_003_resolved_land_play_allowances_expire() {
            use crate::turn::TurnHost;
            let (mut w, a, _) = board(&[], &[]);
            let mut ctx = EvalContext::new(P1);
            ctx.source = Some(a);
            for (count, total) in [(2, 3), (1, 4)] {
                let effect=serde_json::from_value(json!({"op":"CREATE_CONTINUOUS_EFFECT",
                    "duration":{"kind":"UNTIL_END_OF_TURN"},
                    "effects":[{"type":"RULE","kind":"ADDITIONAL_LAND_PLAY","players":{"ref":"CONTROLLER"},"count":count}]})).unwrap();
                w.instruction(&mut ChoiceContext::auto_default(), &ctx, &effect)
                    .unwrap();
                let limits = w.live_rules().unwrap();
                assert_eq!(limits.land_plays_allowed(P1), total);
                assert_eq!(limits.land_plays_allowed(P2), 1);
            }
            w.end_of_turn_cleanup().unwrap();
            assert_eq!(w.live_rules().unwrap().land_plays_allowed(P1), 1);
        }

        /// REQ-TURN-002, REQ-LAYER-003. CR 509.1b-c, 611.2c.
        /// A resolved rule fixes its blocker, survives a new resolution
        /// context and expires at cleanup. An illegal block is never forced.
        #[test]
        fn req_layer_003_resolved_combat_pair_obeys_restrictions_until_cleanup() {
            use crate::turn::TurnHost;
            let (mut w, a, b) = board(&[], &[]);
            define(&mut w, a, json!([]), None);
            define(&mut w, b, json!([]), None);
            w.play.combat.active = Some(P1);
            w.play.combat.defender = Some(P2);
            w.permanents
                .set_attack(a, Attacking::Attacking(Some(AttackTarget::Player(P2))))
                .unwrap();
            let block = BTreeMap::from([(b, BTreeSet::from([a]))]);
            let perform = |w: &mut World, kind: &str| {
                let ability = serde_json::from_value(json!({"op":"CREATE_CONTINUOUS_EFFECT",
                    "duration":{"kind":"UNTIL_END_OF_TURN"},
                    "effects":[{"type":"RULE","kind":kind,"attackers":{"ref":"SELF"},
                         "blockers":{"ref":"TARGET","slot":0}}]}))
                .unwrap();
                let mut ctx = EvalContext::new(P1);
                ctx.source = Some(a);
                ctx.targets = vec![Some(crate::interp::Referent::Object(b))];
                w.instruction(&mut ChoiceContext::auto_default(), &ctx, &ability)
                    .unwrap();
                w.play.combat.rules = w.live_rules().unwrap();
            };
            perform(&mut w, "BLOCK_REQUIREMENT");
            assert!(combat::check_block_declaration(&w, &BTreeMap::new()).is_err());
            assert_eq!(combat::check_block_declaration(&w, &block), Ok(1));
            perform(&mut w, "BLOCK_RESTRICTION");
            assert_eq!(combat::check_block_declaration(&w, &BTreeMap::new()), Ok(0));
            assert!(combat::check_block_declaration(&w, &block).is_err());
            w.end_of_turn_cleanup().unwrap();
            w.play.combat.rules = w.live_rules().unwrap();
            assert_eq!(combat::check_block_declaration(&w, &BTreeMap::new()), Ok(0));
            assert_eq!(combat::check_block_declaration(&w, &block), Ok(0));
        }

        /// REQ-LAYER-003, REQ-TURN-002. CR 509.1b, 611.2. A
        /// resolution fixes the attacker and leaves the blocker test live.
        #[test]
        fn req_layer_003_resolved_evasion_has_live_blockers() {
            use crate::turn::TurnHost;
            let (mut w, a, b) = board(&[], &[]);
            define(&mut w, a, json!([]), None);
            define(&mut w, b, json!([]), None);
            w.play.combat.active = Some(P1);
            w.play.combat.defender = Some(P2);
            w.permanents
                .set_attack(a, Attacking::Attacking(Some(AttackTarget::Player(P2))))
                .unwrap();
            let block = BTreeMap::from([(b, BTreeSet::from([a]))]);
            let ability=serde_json::from_value(json!({"op":"CREATE_CONTINUOUS_EFFECT",
                "duration":{"kind":"UNTIL_END_OF_TURN"},
                "effects":[{"type":"RULE","kind":"EVASION","attackers":{"ref":"TARGET","slot":0},
                    "blockedOnlyBy":{"zones":["BATTLEFIELD"],"pred":"POWER","cmp":"GE","value":{"LITERAL":3}}}]})).unwrap();
            let mut ctx = EvalContext::new(P1);
            ctx.source = Some(a);
            ctx.targets = vec![Some(crate::interp::Referent::Object(a))];
            w.instruction(&mut ChoiceContext::auto_default(), &ctx, &ability)
                .unwrap();
            w.play.combat.rules = w.live_rules().unwrap();
            assert!(combat::check_block_declaration(&w, &block).is_err());
            define(
                &mut w,
                b,
                json!([{"type":"CHAR","layer":"7c","affected":{"ref":"SELF"},
                "modification":{"op":"MODIFY_PT","power":1,"toughness":0}}]),
                None,
            );
            w.rebuild_statics().unwrap();
            assert_eq!(combat::check_block_declaration(&w, &block), Ok(0));
            define(&mut w, b, json!([]), None);
            w.rebuild_statics().unwrap();
            assert!(combat::check_block_declaration(&w, &block).is_err());
            w.end_of_turn_cleanup().unwrap();
            w.play.combat.rules = w.live_rules().unwrap();
            assert_eq!(combat::check_block_declaration(&w, &block), Ok(0));
        }

        /// REQ-LAYER-003, REQ-TURN-002. CR 509.1. An impossible requirement cannot
        /// force an illegal block. Removing the restriction makes the block mandatory.
        #[test]
        fn req_layer_003_combat_constraints_are_simultaneous() {
            let (mut w, a, b) = board(&[], &[]);
            let evasion = json!([{"type":"RULE","kind":"EVASION","attackers":{"ref":"SELF"},
                "blockedOnlyBy":{"zones":["BATTLEFIELD"],"pred":"HAS_KEYWORD","keyword":"FLYING"}}]);
            define(&mut w, a, evasion, None);
            define(
                &mut w,
                b,
                json!([{"type":"RULE","kind":"BLOCK_REQUIREMENT","blockers":{"ref":"SELF"}}]),
                None,
            );
            w.play.combat.active = Some(P1);
            w.play.combat.defender = Some(P2);
            w.permanents
                .set_attack(a, Attacking::Attacking(Some(AttackTarget::Player(P2))))
                .unwrap();
            let block = BTreeMap::from([(b, BTreeSet::from([a]))]);
            w.play.combat.rules = w.live_rules().unwrap();
            assert!(combat::check_block_declaration(&w, &block).is_err());
            assert_eq!(combat::check_block_declaration(&w, &BTreeMap::new()), Ok(0));
            define(&mut w, a, json!([]), None);
            w.play.combat.rules = w.live_rules().unwrap();
            assert!(combat::check_block_declaration(&w, &BTreeMap::new()).is_err());
            assert_eq!(combat::check_block_declaration(&w, &block), Ok(1));
        }
    }
}
