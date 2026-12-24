// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Whether anything that functions now reads a number that grows (REQ-LOOP-001; CR 104.4b;
//! docs/DECISIONS.md "#422 — Endless chains of state-based actions", decision 1).
//!
//! A whitelist: a construct passes only if it is known to read neither a life total, nor the
//! history, nor memory, nor a counter kind that grew. Every match lists all variants, so a new one
//! needs a decision here. Native code and what can't be decoded count as reading.
//!
//! Triggered, activated and spell abilities are left out: they do nothing during a run of checks
//! of state-based actions, because they go on the stack or are played only after a check that
//! performs nothing (CR 704.3). Hidden cards are left out as well: no static or replacement
//! ability of a card in a hand or library, or of a face-down object, takes part in such a check,
//! and a verdict that depended on one would tell the players about it (REQ-CORE-004).
use super::*;
use crate::effects::ExpiryHook;
use crate::layers::{Affected, CopyException, LayerModification, PlayerAffected};
use crate::replacement::{Action, EventMatcher, ReplacementEffect};
use fineprint_dsl::ability::{
    AbilityAST, AbilityBase, Affected as StaticAffected, CostAST, EventSubject, FilterValue,
    Modification, PtValue, ReplacementAbilityAST, ReplacementOp, RuleModification,
    StaticAbilityAST, StaticEffect,
};
use fineprint_dsl::effect::Instruction;
use fineprint_dsl::expr::{
    ObjectAttr, ObjectSelectorAST, PlayerAttr, PlayerSelectorAST, PredicateAST, ReferenceAST,
    SelectorFilter, ValueExpressionAST,
};
use serde_json::Value;
use std::collections::BTreeSet;

impl World {
    /// Whether something that functions now reads a life total, the history, memory or a counter
    /// kind of `kinds`, or may read one.
    pub(super) fn growth_is_read(&self, kinds: &BTreeSet<String>) -> bool {
        let reads = Reads { kinds };
        // CR 122.4. The checks themselves read a counter with a limit.
        if !self.sba_env.counter_limits.is_empty() {
            return true;
        }
        let printed = self.any_functioning(|a| reads.ability(a));
        let play = &self.play;
        let flow = &play.hooks.flow;
        printed
            || self
                .game
                .effects()
                .iter()
                .any(|(_, e)| reads.affected(&e.affected) || reads.layer(&e.modification))
            || [&flow.post, &play.injected_layers].into_iter().any(|post| {
                post.player_effects().any(|(_, e)| {
                    reads.players_affected(&e.affected) || reads.modification(&e.modification)
                }) || post
                    .rule_effects()
                    .any(|(_, e)| reads.players_affected(&e.players) || reads.rule(&e.modification))
            })
            || play
                .injected_replacements
                .iter()
                .any(|(_, _, a)| reads.replacement(a))
            || flow
                .unlocked
                .values()
                .any(|(players, _)| reads.players(players))
            || flow.conditions().any(|h| reads.expiry(h))
            || play.hooks.returns.iter().any(|(_, h)| reads.expiry(h))
            || play.hooks.shields.iter().any(|(_, h)| reads.expiry(h))
            || play.hooks.grants.iter().any(|(_, h)| reads.expiry(h))
            || self
                .replacements
                .ids()
                .into_iter()
                .filter_map(|id| self.replacements.get(id))
                .any(|e| reads.registered(e))
    }

    /// Whether `test` holds for an ability that functions where its object is, among the objects
    /// that every player can see.
    fn any_functioning(&self, test: impl Fn(&AbilityAST) -> bool) -> bool {
        let mut zones = vec![
            ZoneId::Battlefield,
            ZoneId::Stack,
            ZoneId::Command,
            ZoneId::Exile,
        ];
        zones.extend(self.game.turn_order().iter().map(|&p| ZoneId::Graveyard(p)));
        zones.into_iter().any(|zone| {
            self.zones.contents(zone).into_iter().any(|id| {
                self.functioning_abilities(id)
                    .iter()
                    .any(|a| functions_in(a, zone.kind()) && test(a))
            })
        })
    }

    /// Whether a replacement ability with a limited number of uses functions now. The host
    /// doesn't count the uses of such an ability, only those of a registered effect, so a chain
    /// that seems to repeat may be one that uses it up (docs/DECISIONS.md "#422").
    pub(super) fn has_untracked_uses(&self) -> bool {
        let limited = |a: &ReplacementAbilityAST| a.shield.is_some();
        self.any_functioning(|a| matches!(a, AbilityAST::Replacement(r) if limited(r)))
            || self
                .play
                .injected_replacements
                .iter()
                .any(|(_, _, a)| limited(a))
    }

    /// The abilities of `id` as printed on the faces in use and as the layers give them (CR
    /// 613.1f). None of a face-down object but those it has face down.
    pub(super) fn functioning_abilities(&self, id: ObjectId) -> Vec<AbilityAST> {
        let mut out: Vec<AbilityAST> = Vec::new();
        let Some(object) = self.zones.object(id) else {
            return out;
        };
        let hidden = object.face_down
            || self
                .permanents
                .get(id)
                .is_some_and(|p| p.status().face_down);
        if !hidden {
            let faces = self.active_faces(id).into_iter().chain(self.face(id));
            out.extend(faces.flat_map(|f| f.abilities.iter().cloned()));
        }
        if !hidden || object.zone == ZoneId::Battlefield {
            let board = Board::of(self);
            let env = GameEnvironment::new(&self.game, &board);
            if let Ok(e) = crate::layers::evaluate(self.game.effects(), &env, id) {
                out.extend(e.characteristics.abilities);
            }
        }
        out
    }
}

/// CR 113.6, 604.3. Whether `ability` can function in a zone of kind `zone`: in the zones it names,
/// else everywhere but in a graveyard or in exile, where only an ability that defines a
/// characteristic does.
fn functions_in(ability: &AbilityAST, zone: ZoneKind) -> bool {
    match &ability.base().functions_in {
        Some(zones) => zones
            .iter()
            .any(|z| crate::effects::zone_kind(*z) == Some(zone)),
        None => {
            !matches!(zone, ZoneKind::Graveyard | ZoneKind::Exile)
                || matches!(ability, AbilityAST::Static(s) if s.effects.iter().any(
                    |e| matches!(e, StaticEffect::Char(c) if c.is_cda == Some(true))
                ))
                || matches!(ability, AbilityAST::Keyword(_))
        }
    }
}

/// The numbers whose readers are looked for: life totals, the history, memory and these counters.
struct Reads<'a> {
    kinds: &'a BTreeSet<String>,
}

impl Reads<'_> {
    fn kind(&self, kind: &str) -> bool {
        self.kinds.iter().any(|k| k.eq_ignore_ascii_case(kind))
    }

    /// A word in the free-form part of a definition. One that names such a number may read it.
    fn word(&self, word: &str) -> bool {
        let upper = word.to_ascii_uppercase();
        if matches!(
            upper.as_str(),
            "CANT_GAIN_LIFE" | "CANT_LOSE_LIFE" | "LIFELINK" | "LIFE_GAINED" | "LIFE_LOST"
        ) {
            return false;
        }
        upper == "X"
            || self.kind(word)
            || [
                "LIFE", "COUNTERS", "HISTORY", "MEMORY", "REMEMBER", "NATIVE",
            ]
            .iter()
            .any(|w| upper.contains(w))
    }

    fn base(&self, base: &AbilityBase) -> bool {
        base.condition.as_ref().is_some_and(|c| self.predicate(c))
    }

    fn ability(&self, ability: &AbilityAST) -> bool {
        match ability {
            AbilityAST::Spell(_) | AbilityAST::Activated(_) | AbilityAST::Triggered(_) => false,
            AbilityAST::Static(a) => self.static_ability(a),
            AbilityAST::Replacement(a) => self.replacement(a),
            AbilityAST::Keyword(a) => {
                self.base(&a.base)
                    || combat::ALL_KEYWORDS.expand(a).map_or(true, |e| {
                        e.abilities
                            .iter()
                            .any(|a| matches!(a, AbilityAST::Keyword(_)) || self.ability(a))
                    })
            }
        }
    }

    fn static_ability(&self, a: &StaticAbilityAST) -> bool {
        self.base(&a.base) || a.effects.iter().any(|e| self.static_effect(e))
    }

    fn static_effect(&self, effect: &StaticEffect) -> bool {
        match effect {
            StaticEffect::Char(c) => {
                self.static_affected(&c.affected) || self.modification(&c.modification)
            }
            StaticEffect::Player(p) => {
                self.players(&p.affected) || self.modification(&p.modification)
            }
            StaticEffect::Rule(r) => self.rule(r),
        }
    }

    fn static_affected(&self, affected: &StaticAffected) -> bool {
        match affected {
            StaticAffected::Selector(s) => self.objects(s),
            StaticAffected::SameAsLayer(_) => false,
        }
    }

    fn modification(&self, m: &Modification) -> bool {
        let Modification {
            op,
            power,
            toughness,
            params,
        } = m;
        self.word(op)
            || [power, toughness].into_iter().flatten().any(|v| match v {
                PtValue::Int(_) => false,
                PtValue::Expr(v) => self.value(v),
            })
            || params.iter().any(|(k, v)| self.word(k) || self.json(v))
    }

    fn rule(&self, r: &RuleModification) -> bool {
        // The kind says which procedure reads the parameters. None of them reads a number that
        // the parameters don't name.
        let RuleModification {
            kind: _,
            cost,
            params,
        } = r;
        cost.iter().flatten().any(|c| self.cost(c))
            || params.iter().any(|(k, v)| self.word(k) || self.json(v))
    }

    /// A free-form parameter: a plain value, or a document that one of the typed forms decodes.
    fn json(&self, v: &Value) -> bool {
        fn typed<T: serde::de::DeserializeOwned>(v: &Value) -> Option<T> {
            serde_json::from_value(v.clone()).ok()
        }
        match v {
            Value::Null | Value::Bool(_) | Value::Number(_) => false,
            Value::String(s) => self.word(s),
            Value::Array(items) => items.iter().any(|v| self.json(v)),
            Value::Object(_) => {
                if let Some(p) = typed::<PredicateAST>(v) {
                    self.predicate(&p)
                } else if let Some(x) = typed::<ValueExpressionAST>(v) {
                    self.value(&x)
                } else if let Some(s) = typed::<EventSubject>(v) {
                    self.subject(&s)
                } else if let Some(a) = typed::<AbilityAST>(v) {
                    self.ability(&a)
                } else if let Some(c) = typed::<CostAST>(v) {
                    self.cost(&c)
                } else {
                    true
                }
            }
        }
    }

    fn replacement(&self, a: &ReplacementAbilityAST) -> bool {
        let ReplacementAbilityAST {
            base,
            is_self_replacement: _,
            tier_hint: _,
            matcher,
            replace_with,
            // A player who is asked ends the run.
            optional: _,
            overrides_614_5: _,
            // Its remaining uses are not tracked: see `World::has_untracked_uses`.
            shield,
        } = a;
        self.base(base)
            || self.subject(&matcher.affected)
            || matcher.filters.iter().any(|f| self.filters(f))
            || replace_with.iter().any(|op| match op {
                ReplacementOp::ModifyEvent { set } => self.filters(set),
                ReplacementOp::Instead { instructions } => self.instructions(instructions),
                ReplacementOp::Skip => false,
                ReplacementOp::Prevent { amount } => amount.as_ref().is_some_and(|v| self.value(v)),
                ReplacementOp::Choose { .. } => true,
            })
            || shield.is_some()
    }

    fn filters(&self, filters: &BTreeMap<String, FilterValue>) -> bool {
        filters.iter().any(|(key, value)| {
            self.word(key)
                || match value {
                    FilterValue::Bool(_)
                    | FilterValue::Int(_)
                    | FilterValue::Any
                    | FilterValue::Zone(_) => false,
                    // The kind of counters being put isn't how many there are.
                    FilterValue::Name(name) => key != "kind" && self.word(name),
                    FilterValue::Predicate(p) => self.predicate(p),
                }
        })
    }

    /// An effect of the replacement registry. Its events and numbers are fixed.
    fn registered(&self, e: &ReplacementEffect) -> bool {
        let EventMatcher {
            kind: _,
            affected_object: _,
            affected_player: _,
            from: _,
            to: _,
            cause: _,
            combat: _,
            counter_kind: _,
            amount_below: _,
            requires_counter,
        } = &e.matcher;
        requires_counter.as_ref().is_some_and(|(_, k)| self.kind(k))
            || match &e.action {
                Action::Modify(_) | Action::Skip | Action::Instead(_) | Action::Prevent { .. } => {
                    false
                }
            }
    }

    fn affected(&self, affected: &Affected) -> bool {
        match affected {
            Affected::Objects(_) | Affected::SameAsLayer(_) => false,
            Affected::Selector(s) => self.objects(s),
        }
    }

    fn players_affected(&self, affected: &PlayerAffected) -> bool {
        match affected {
            PlayerAffected::Fixed(_) => false,
            PlayerAffected::Selector(s) => self.players(s),
        }
    }

    /// A live continuous effect. Its numbers are fixed; only an ability it gives can read.
    fn layer(&self, m: &LayerModification) -> bool {
        match m {
            LayerModification::CopyValues(c) | LayerModification::FaceDown(c) => {
                c.abilities.iter().any(|a| self.ability(a))
            }
            LayerModification::CopyValuesWithProvenance {
                characteristics,
                provenance: _,
            } => characteristics.abilities.iter().any(|a| self.ability(a)),
            LayerModification::ApplyCopyExceptions(all) => all.iter().any(|e| match e {
                CopyException::GainAbility(a) => self.ability(a),
                CopyException::SetPower(v) | CopyException::SetToughness(v) => self.value(v),
                CopyException::SetNames(_)
                | CopyException::SetManaCost(_)
                | CopyException::SetColors(_)
                | CopyException::SetSupertypes(_)
                | CopyException::SetCardTypes(_)
                | CopyException::SetSubtypes(_)
                | CopyException::AddSupertypes(_)
                | CopyException::AddCardTypes(_)
                | CopyException::AddSubtypes(_)
                | CopyException::NotCopied(_) => false,
            }),
            LayerModification::AddAbility(a) => self.ability(a),
            LayerModification::SetController(_)
            | LayerModification::SetText(_)
            | LayerModification::ReplaceTextWord { .. }
            | LayerModification::AddTypes { .. }
            | LayerModification::SetTypes { .. }
            | LayerModification::RemoveSubtypes(_)
            | LayerModification::SetColors(_)
            | LayerModification::AddColors(_)
            | LayerModification::RemoveAllAbilities
            | LayerModification::RemoveKeyword(_)
            | LayerModification::SetPt { .. }
            | LayerModification::ModifyPt { .. }
            | LayerModification::SwitchPt => false,
        }
    }

    fn expiry(&self, hook: &ExpiryHook) -> bool {
        match hook {
            ExpiryHook::WhilePredicateHolds(p) => self.predicate(p),
            ExpiryHook::EndOfTurnCleanup
            | ExpiryHook::EndOfCombatPhase
            | ExpiryHook::BeginningOfStep { .. }
            | ExpiryHook::BeginningOfNextTurnOf { .. }
            | ExpiryHook::SourceLeavesBattlefield(_)
            | ExpiryHook::PlayerStopsControlling { .. }
            | ExpiryHook::Never => false,
        }
    }

    fn subject(&self, s: &EventSubject) -> bool {
        match s {
            EventSubject::Object(s) => self.objects(s),
            EventSubject::Players(_) => false,
        }
    }

    fn players(&self, s: &PlayerSelectorAST) -> bool {
        match s {
            PlayerSelectorAST::Ref(r) => self.reference(r),
            PlayerSelectorAST::Players(_) => false,
        }
    }

    fn objects(&self, s: &ObjectSelectorAST) -> bool {
        match s {
            ObjectSelectorAST::Ref(r) => self.reference(r),
            ObjectSelectorAST::Filter(f) => {
                let SelectorFilter {
                    zones: _,
                    count,
                    // By a characteristic, a timestamp or a position.
                    ordering: _,
                    predicate,
                } = f;
                count.as_deref().is_some_and(|v| self.value(v))
                    || predicate.as_deref().is_some_and(|p| self.predicate(p))
            }
        }
    }

    fn reference(&self, r: &ReferenceAST) -> bool {
        match r {
            ReferenceAST::SelfRef
            | ReferenceAST::Controller
            | ReferenceAST::Owner
            | ReferenceAST::ActivePlayer
            | ReferenceAST::DefendingPlayer
            | ReferenceAST::Enchanted
            | ReferenceAST::Equipped
            | ReferenceAST::AttachedTo
            | ReferenceAST::ThatPlayer
            | ReferenceAST::EachOpponent
            | ReferenceAST::Target { slot: _ }
            | ReferenceAST::Bound { var: _ } => false,
            // Last known information, a stored choice and what is remembered are memory.
            ReferenceAST::SourceLki
            | ReferenceAST::Chosen { key: _ }
            | ReferenceAST::Linked { link_id: _ }
            | ReferenceAST::Remembered { key: _ } => true,
        }
    }

    fn predicate(&self, p: &PredicateAST) -> bool {
        match p {
            PredicateAST::And(all) | PredicateAST::Or(all) => all.iter().any(|p| self.predicate(p)),
            PredicateAST::Not(p) => self.predicate(p),
            PredicateAST::IsCreature
            | PredicateAST::IsLand
            | PredicateAST::IsPermanent
            | PredicateAST::IsPlayer
            | PredicateAST::IsCardOrToken
            | PredicateAST::IsToken
            | PredicateAST::IsColorless
            | PredicateAST::IsMulticolored
            | PredicateAST::FaceUp
            | PredicateAST::FaceDown
            | PredicateAST::Tapped
            | PredicateAST::Untapped
            | PredicateAST::Attacking
            | PredicateAST::Blocking
            | PredicateAST::EnteredThisTurn
            | PredicateAST::HasCardType { value: _ }
            | PredicateAST::HasSubtype { value: _ }
            | PredicateAST::HasSupertype { value: _ }
            | PredicateAST::HasColor { value: _ }
            | PredicateAST::HasKeyword { keyword: _ }
            | PredicateAST::HasDesignation { kind: _ }
            | PredicateAST::TextTokenMatch {
                text_token: _,
                value: _,
            } => false,
            // The history of the spell it was.
            PredicateAST::WasCast => true,
            PredicateAST::HasCounter { kind, compare } => {
                self.kind(kind) || compare.as_ref().is_some_and(|(_, v)| self.value(v))
            }
            PredicateAST::ControlledBy { player }
            | PredicateAST::OwnedBy { player }
            | PredicateAST::PlayerHasMaxSpeed { player } => self.players(player),
            PredicateAST::ManaValue { cmp: _, value }
            | PredicateAST::Power { cmp: _, value }
            | PredicateAST::Toughness { cmp: _, value } => self.value(value),
            PredicateAST::SameAs { reference } => self.reference(reference),
            PredicateAST::Controls { selector, player } => {
                self.objects(selector) || player.as_ref().is_some_and(|p| self.players(p))
            }
            PredicateAST::Compare { cmp: _, lhs, rhs } => self.value(lhs) || self.value(rhs),
        }
    }

    fn value(&self, v: &ValueExpressionAST) -> bool {
        match v {
            ValueExpressionAST::Literal(_) => false,
            // Nothing says where its value comes from.
            ValueExpressionAST::X => true,
            ValueExpressionAST::Count(s) => self.objects(s),
            ValueExpressionAST::Attr { reference, attr } => {
                self.reference(reference)
                    || match attr {
                        // What decides them is an effect or a counter that is looked at itself.
                        ObjectAttr::Power
                        | ObjectAttr::Toughness
                        | ObjectAttr::ManaValue
                        | ObjectAttr::ColorCount
                        | ObjectAttr::Loyalty
                        | ObjectAttr::Defense => false,
                        ObjectAttr::Counters(kind) => self.kind(kind),
                    }
            }
            ValueExpressionAST::PlayerAttr { reference, attr } => {
                self.reference(reference)
                    || match attr {
                        PlayerAttr::Life => true,
                        PlayerAttr::Counters(kind) => self.kind(kind),
                        PlayerAttr::Speed
                        | PlayerAttr::HandSize
                        | PlayerAttr::LibrarySize
                        | PlayerAttr::GraveyardSize
                        | PlayerAttr::Devotion(_) => false,
                    }
            }
            ValueExpressionAST::Math { op: _, lhs, rhs } => self.value(lhs) || self.value(rhs),
            ValueExpressionAST::Distinct { attr: _, selector } => self.objects(selector),
            ValueExpressionAST::History(_) | ValueExpressionAST::Memory(_) => true,
        }
    }

    fn cost(&self, c: &CostAST) -> bool {
        match c {
            CostAST::PayMana { mana: _ }
            | CostAST::Waterbend { mana: _ }
            | CostAST::TapSource
            | CostAST::UntapSource
            | CostAST::Forage => false,
            CostAST::TapObjects { selector, count } | CostAST::Sacrifice { selector, count } => {
                self.objects(selector) || self.value(count)
            }
            CostAST::ReturnToHand { selector } => self.objects(selector),
            // CR 119.4, 122.1. Whether they can be paid depends on a life total or on counters.
            CostAST::PayLife { .. }
            | CostAST::RemoveCounters { .. }
            | CostAST::PayEnergy { .. }
            | CostAST::Loyalty { .. } => true,
            CostAST::Discard { .. }
            | CostAST::ExileFromZone { .. }
            | CostAST::PutCounters { .. }
            | CostAST::Reveal { .. }
            | CostAST::CollectEvidence { .. } => true,
            CostAST::Composite { costs } => costs.iter().any(|c| self.cost(c)),
        }
    }

    fn instructions(&self, all: &[Instruction]) -> bool {
        all.iter().any(|i| self.instruction(i))
    }

    fn instruction(&self, i: &Instruction) -> bool {
        match i {
            Instruction::GainLife { player, amount } | Instruction::LoseLife { player, amount } => {
                self.players(player) || self.value(amount)
            }
            Instruction::Draw { player, count } | Instruction::Mill { player, count } => {
                self.players(player) || self.value(count)
            }
            Instruction::PutCounters {
                objects,
                kind: _,
                count,
            } => self.objects(objects) || self.value(count),
            Instruction::RemoveCounters {
                objects,
                kind,
                count,
            } => self.kind(kind) || self.objects(objects) || self.value(count),
            Instruction::Move {
                objects,
                to_zone: _,
                position: _,
                face_down: _,
                tapped: _,
                under_control_of,
                transformed: _,
                choice,
            } => {
                choice.is_some()
                    || self.objects(objects)
                    || under_control_of.as_ref().is_some_and(|p| self.players(p))
            }
            Instruction::DealDamage {
                source,
                recipients,
                amount,
                divided: _,
                choice,
            } => {
                choice.is_some()
                    || self.objects(source)
                    || self.subject(recipients)
                    || self.value(amount)
            }
            Instruction::Destroy {
                objects,
                no_regeneration: _,
            }
            | Instruction::Regenerate { objects }
            | Instruction::TapOrUntap { objects, action: _ } => self.objects(objects),
            Instruction::If {
                cond,
                then,
                otherwise,
            } => {
                self.predicate(cond)
                    || self.instructions(then)
                    || otherwise.as_ref().is_some_and(|i| self.instructions(i))
            }
            Instruction::ForEach {
                iterator,
                bind: _,
                body,
            } => self.subject(iterator) || self.instructions(body),
            Instruction::Repeat { times, body } => self.value(times) || self.instructions(body),
            // These read a life total or counters, ask a player, use memory or leave something
            // behind that isn't an event, or nothing shows that they don't.
            Instruction::Discard { .. }
            | Instruction::SearchLibrary { .. }
            | Instruction::Shuffle { .. }
            | Instruction::Reveal { .. }
            | Instruction::LookAt { .. }
            | Instruction::PutOnTopOrBottom { .. }
            | Instruction::ExileUntil { .. }
            | Instruction::PlayPermissionGrant { .. }
            | Instruction::Fight { .. }
            | Instruction::Bite { .. }
            | Instruction::SetLife { .. }
            | Instruction::Prevent { .. }
            | Instruction::Sacrifice { .. }
            | Instruction::CounterSpell { .. }
            | Instruction::MoveCounters { .. }
            | Instruction::Proliferate { .. }
            | Instruction::CreateToken { .. }
            | Instruction::CreatePredefinedToken { .. }
            | Instruction::CreateCopyToken { .. }
            | Instruction::Populate
            | Instruction::Amass { .. }
            | Instruction::Incubate { .. }
            | Instruction::CopySpellOrAbility { .. }
            | Instruction::ChangeTargets { .. }
            | Instruction::CastFrom { .. }
            | Instruction::Transform { .. }
            | Instruction::Convert { .. }
            | Instruction::TurnFaceUp { .. }
            | Instruction::TurnFaceDown { .. }
            | Instruction::PhaseOut { .. }
            | Instruction::Attach { .. }
            | Instruction::GainControl { .. }
            | Instruction::ExchangeControl { .. }
            | Instruction::Goad { .. }
            | Instruction::SetDesignation { .. }
            | Instruction::Venture
            | Instruction::RingTempts
            | Instruction::IncreaseSpeed { .. }
            | Instruction::EmpowerAlly { .. }
            | Instruction::Meld { .. }
            | Instruction::MutateMerge { .. }
            | Instruction::Manifest { .. }
            | Instruction::Cloak { .. }
            | Instruction::Explore { .. }
            | Instruction::Connive { .. }
            | Instruction::Discover { .. }
            | Instruction::Blight { .. }
            | Instruction::Waterbend { .. }
            | Instruction::CreateContinuousEffect { .. }
            | Instruction::CreateDelayedTrigger { .. }
            | Instruction::ReflexiveTrigger { .. }
            | Instruction::RepeatWhile { .. }
            | Instruction::May { .. }
            | Instruction::Unless { .. }
            | Instruction::ChooseMode { .. }
            | Instruction::Vote { .. }
            | Instruction::Remember { .. }
            | Instruction::NativeEffect(_) => true,
        }
    }
}
