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
//! Triggered, activated and spell abilities are left out: they go on the stack or are played only
//! after a check that performs nothing (CR 704.3). A waiting trigger can still end the run, because
//! some checks spare its source; [`World::a_trigger_could_spare`] looks for what they spare,
//! whatever triggers exist.
//!
//! Hidden cards are left out as well: no replacement effect or rule of a card in a hand or library,
//! or of a face-down object, takes part in such a check, and a verdict that depended on one would
//! tell the players about it (REQ-CORE-004). Their power and toughness can still change with a
//! number that grows (CR 604.3). So whatever asks for those among cards that can be hidden counts
//! as reading, whichever cards are there. So does a face-down card where its abilities can still
//! function ([`World::a_face_down_card_may_function`]).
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
    DistinctAttr, ObjectAttr, ObjectSelectorAST, OrderKey, PlayerAttr, PlayerSelectorAST,
    PredicateAST, ReferenceAST, SelectorFilter, ValueExpressionAST, Zone,
};
use serde_json::Value;
use std::collections::BTreeSet;

impl World {
    /// Whether something that functions now reads a life total, the history, memory or a counter
    /// kind of `kinds`, or may read one.
    pub(super) fn growth_is_read(&self, kinds: &BTreeSet<String>) -> bool {
        let mut others = self.public_zones().into_iter();
        let reads = Reads {
            kinds,
            face_down: others.any(|zone| {
                zone != ZoneId::Battlefield
                    && self
                        .zones
                        .contents(zone)
                        .into_iter()
                        .any(|id| self.is_face_down(id))
            }),
            hidden: false,
        };
        // CR 122.4. The checks themselves read a counter with a limit.
        let limited = self.live_rules().is_ok_and(|rules| {
            let checks = rules.entries(fineprint_dsl::ability::RuleKind::SbaRule);
            checks.iter().any(|r| {
                let rule = r.modification.params.get("rule");
                rule.is_some_and(|v| v == "COUNTER_LIMIT")
            })
        });
        if limited
            || !self.sba_env.counter_limits.is_empty()
            || self.a_trigger_could_spare()
            || self.a_face_down_card_may_function()
        {
            return true;
        }
        let printed = self.any_functioning(|a| reads.ability(a)) || self.any_printed_size(&reads);
        let play = &self.play;
        let flow = &play.hooks.flow;
        printed
            || self
                .game
                .effects()
                .iter()
                .filter(|(_, e)| !self.is_from_a_face_down_card(e))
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
            // It can only be a reference or a group, so what `players` refuses is memory, which no
            // run changes: a precaution, as wherever `players` is asked below.
            || flow
                .unlocked
                .values()
                .any(|(players, _)| reads.players(players))
            || flow.conditions().any(|h| reads.expiry(h))
            // Never true today: nothing but `flow.conditions()` ends by a predicate (see
            // `effects::hook_expires`). Kept in case that changes.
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

    /// CR 704.5v, 310.7, 310.4c; CR 704.5s, 715.2d. Whether a permanent meets the condition of a
    /// state-based action that spares the source of a waiting trigger: a Siege with defense 0, or
    /// a Saga with its final number of lore counters. A trigger can then end the run, and nothing
    /// here says when: printed, granted and delayed ones may all have a condition of their own.
    /// A chapter ability is recognised by its id, which another ability of the Saga can share.
    ///
    /// Nothing can come to meet these conditions later in a run: a change of type, of face or of
    /// a "defense" or "lore" counter is no growth, or is made by an effect that is looked at.
    ///
    /// The other actions that wait for triggers can't be replaced, so they happen in the first
    /// check or are held by a trigger that already waits, and one that waits stays until the run
    /// ends: a completed dungeon (CR 704.5t), whatever ability triggered, a non-ongoing scheme
    /// (CR 704.6e) and a phenomenon (CR 704.6f). Traveling also makes a new object each time.
    fn a_trigger_could_spare(&self) -> bool {
        use crate::interp::InterpEnv;
        self.permanents.ids().into_iter().any(|id| {
            let Some(o) = self.object(id) else {
                return false;
            };
            let c = &o.characteristics;
            let markers = self.events.markers();
            let siege = c.card_types.contains("Battle") && c.subtypes.contains("Siege");
            let last = c.abilities.iter().filter_map(|a| match a {
                AbilityAST::Triggered(a) => super::sagas::chapter(a),
                _ => None,
            });
            siege && markers.counter(id, "defense") <= 0
                || c.subtypes.contains("Saga")
                    && last.max().is_some_and(|n| markers.counter(id, "lore") >= n)
        })
    }

    /// Whether a face-down card is where its printed abilities can still take part in a check:
    /// in a graveyard, or on the battlefield without the characteristics that turning it face
    /// down gives it (CR 708.2a). By the rules neither exists (CR 404.2, 708.2a) and no move makes
    /// one, only a test position. It counts as reading, whatever the card is (REQ-CORE-004).
    fn a_face_down_card_may_function(&self) -> bool {
        let in_a_graveyard = |&p: &PlayerId| {
            let cards = self.zones.contents(ZoneId::Graveyard(p));
            cards.into_iter().any(|id| self.is_face_down(id))
        };
        self.game.turn_order().iter().any(in_a_graveyard)
            || self
                .permanents
                .ids()
                .into_iter()
                .any(|id| self.is_face_down(id) && !self.play.face_down_effects.contains_key(&id))
    }

    /// CR 708.2, 611.3a. Whether `effect` belongs to a static ability printed on a permanent that
    /// is face down now. It stays registered but doesn't apply, because the permanent doesn't have
    /// the ability. If something gives it the same ability, that effect is looked at itself.
    fn is_from_a_face_down_card(&self, effect: &crate::layers::ContinuousEffect) -> bool {
        use crate::layers::EffectOrigin;
        matches!(effect.origin, EffectOrigin::Static { granted_at: None })
            && effect.source.is_some_and(|id| self.is_face_down(id))
    }

    /// The zones whose objects every player can see.
    fn public_zones(&self) -> Vec<ZoneId> {
        let mut zones = vec![
            ZoneId::Battlefield,
            ZoneId::Stack,
            ZoneId::Command,
            ZoneId::Exile,
        ];
        zones.extend(self.game.turn_order().iter().map(|&p| ZoneId::Graveyard(p)));
        zones
    }

    /// Whether `id` is face down.
    pub(super) fn is_face_down(&self, id: ObjectId) -> bool {
        self.zones.object(id).is_some_and(|o| o.face_down)
            || self
                .permanents
                .get(id)
                .is_some_and(|p| p.status().face_down)
    }

    /// CR 604.3, 208.2. Whether an object that every player can see has a printed power or
    /// toughness that is an expression which reads. No ability shows it.
    fn any_printed_size(&self, reads: &Reads<'_>) -> bool {
        let board = Board::of(self);
        let mut objects = self.public_zones().into_iter();
        objects.any(|zone| {
            self.zones.contents(zone).into_iter().any(|id| {
                !self.is_face_down(id)
                    && board
                        .base(id)
                        .is_some_and(|b| reads.size(&b.characteristics))
            })
        })
    }

    /// Whether `test` holds for an ability that functions where its object is, among the objects
    /// that every player can see.
    fn any_functioning(&self, test: impl Fn(&AbilityAST) -> bool) -> bool {
        self.public_zones().into_iter().any(|zone| {
            self.zones.contents(zone).into_iter().any(|id| {
                self.functioning_abilities(id)
                    .iter()
                    .any(|a| functions_in(a, zone.kind()) && test(a))
            })
        })
    }

    /// The abilities of `id` as printed on the faces in use and as the layers give them (CR
    /// 613.1f). None of a face-down object but those it has face down.
    pub(super) fn functioning_abilities(&self, id: ObjectId) -> Vec<AbilityAST> {
        let mut out: Vec<AbilityAST> = Vec::new();
        let Some(object) = self.zones.object(id) else {
            return out;
        };
        let hidden = self.is_face_down(id);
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
#[derive(Clone, Copy)]
struct Reads<'a> {
    kinds: &'a BTreeSet<String>,
    /// An object outside the battlefield, a hand or a library is face down. A selector there
    /// still finds the card.
    face_down: bool,
    /// The objects looked at can be hidden cards.
    hidden: bool,
}

impl Reads<'_> {
    fn kind(&self, kind: &str) -> bool {
        // A chosen kind can be any of them.
        kind.starts_with('$') && !self.kinds.is_empty()
            || self.kinds.iter().any(|k| k.eq_ignore_ascii_case(kind))
    }

    /// CR 604.3, 208.2.
    fn size(&self, c: &crate::objects::Characteristics) -> bool {
        let mut size = c.power.iter().chain(&c.toughness);
        size.any(|v| self.value(v))
    }

    /// Whether hidden cards can be in one of `zones`.
    fn hidden_in(&self, zones: Option<&[Zone]>) -> bool {
        zones.into_iter().flatten().any(|z| match z {
            Zone::Hand | Zone::Library | Zone::Ante | Zone::OutsideGame => true,
            Zone::Exile | Zone::Graveyard | Zone::Stack | Zone::Command => self.face_down,
            Zone::Battlefield => false,
        })
    }

    fn finds_hidden(&self, selector: &ObjectSelectorAST) -> bool {
        match selector {
            ObjectSelectorAST::Filter(f) => self.hidden_in(f.zones.as_deref()),
            ObjectSelectorAST::Ref(_) => false,
        }
    }

    /// A word in the free-form part of a definition. One that names such a number may read it.
    fn word(&self, word: &str) -> bool {
        let upper = word.to_ascii_uppercase();
        if matches!(
            upper.as_str(),
            "CANT_GAIN_LIFE"
                | "CANT_LOSE_LIFE"
                | "DAMAGE_COSTS_NO_LIFE"
                | "LIFELINK"
                | "LIFE_GAINED"
                | "LIFE_LOST"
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
            // One with a limited number of uses does nothing in play.
            AbilityAST::Replacement(a) => {
                !super::replacement::has_limited_uses(a) && self.replacement(a)
            }
            AbilityAST::Keyword(a) => {
                // The abilities it stands for repeat its condition.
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
            fallback_cost,
            params,
        } = r;
        cost.iter()
            .chain(fallback_cost)
            .flatten()
            .any(|c| self.cost(c))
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
            // An ability with one isn't asked about here, and no injected one in play has it.
            shield: _,
        } = a;
        self.base(base)
            || self.subject(&matcher.affected)
            || matcher.filters.iter().any(|f| self.filters(f))
            || replace_with.iter().any(|op| match op {
                ReplacementOp::ModifyEvent { set } => self.filters(set),
                ReplacementOp::Instead { instructions } => self.instructions(instructions),
                ReplacementOp::Skip => false,
                // Of damage, which is no growth.
                ReplacementOp::Prevent { amount } => amount.as_ref().is_some_and(|v| self.value(v)),
                ReplacementOp::ChangeAmount { add } => self.value(add),
                // It asks a player or draws a random number, and either ends the run.
                ReplacementOp::Choose { .. }
                | ReplacementOp::CopyEntry { .. }
                | ReplacementOp::EnterAs { .. } => true,
            })
    }

    fn filters(&self, filters: &BTreeMap<String, FilterValue>) -> bool {
        filters.iter().any(|(key, value)| {
            key == "damagedBySourceThisTurn"
                || self.word(key)
                || match value {
                    FilterValue::Bool(_)
                    | FilterValue::Int(_)
                    | FilterValue::Any
                    | FilterValue::Zone(_) => false,
                    // The kind of counters being put isn't how many there are.
                    FilterValue::Name(name) => key != "kind" && self.word(name),
                    FilterValue::Predicate(p) => self.predicate(p),
                    FilterValue::Value(v) => self.value(v),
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
            amount_at_least: _,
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

    /// A live continuous effect. Its numbers are fixed; only an ability that it gives, or a power
    /// or toughness that it copies, can read.
    fn layer(&self, m: &LayerModification) -> bool {
        match m {
            LayerModification::CopyValues(c)
            | LayerModification::SetFullText(c)
            | LayerModification::FaceDown(c) => {
                self.size(c) || c.abilities.iter().any(|a| self.ability(a))
            }
            LayerModification::CopyValuesWithProvenance {
                characteristics,
                provenance: _,
            } => {
                self.size(characteristics)
                    || characteristics.abilities.iter().any(|a| self.ability(a))
            }
            LayerModification::ApplyCopyExceptions(all) => all.iter().any(|e| match e {
                CopyException::GainAbility(a) => self.ability(a),
                CopyException::SetPower(v) | CopyException::SetToughness(v) => self.value(v),
                CopyException::SetNames(_)
                | CopyException::SetManaCost(_)
                | CopyException::SetColors(_)
                | CopyException::AddColors(_)
                | CopyException::SetLoyalty(_)
                | CopyException::LoseAbilities(_)
                | CopyException::SetSupertypes(_)
                | CopyException::SetCardTypes(_)
                | CopyException::SetSubtypes(_)
                | CopyException::AddSupertypes(_)
                | CopyException::RemoveSupertypes(_)
                | CopyException::AddCardTypes(_)
                | CopyException::AddSubtypes(_)
                | CopyException::NotCopied(_) => false,
            }),
            LayerModification::AddAbility(a) => self.ability(a),
            LayerModification::SetTextBox { abilities, .. } => {
                abilities.iter().any(|a| self.ability(a))
            }
            LayerModification::SetController(_)
            | LayerModification::SetText(_)
            | LayerModification::ReplaceTextWord { .. }
            | LayerModification::RewriteText { .. }
            | LayerModification::AddTypes { .. }
            | LayerModification::SetTypes { .. }
            | LayerModification::RemoveCardTypes(_)
            | LayerModification::RemoveSubtypes(_)
            | LayerModification::SetColors(_)
            | LayerModification::AddColors(_)
            | LayerModification::RemoveAllAbilities
            | LayerModification::RemoveNonmanaAbilities
            | LayerModification::RemoveKeyword(_)
            | LayerModification::ForbidKeyword(_)
            | LayerModification::RemoveAbility { .. }
            | LayerModification::SetPt { .. }
            | LayerModification::ModifyPt { .. }
            | LayerModification::ShrinkPt { .. }
            | LayerModification::PtByObject { .. }
            | LayerModification::GrantScavengeAtManaCost
            | LayerModification::SetName(_)
            | LayerModification::AddNames(_)
            | LayerModification::InsertNameSticker { .. }
            | LayerModification::SetSourceController
            | LayerModification::SwitchPt => false,
        }
    }

    fn expiry(&self, hook: &ExpiryHook) -> bool {
        match hook {
            ExpiryHook::WhilePredicateHolds(p) => self.predicate(p),
            ExpiryHook::EventHappens { event, .. } => {
                event.subject.as_ref().is_some_and(|s| self.subject(s))
            }
            ExpiryHook::EndOfTurnCleanup
            | ExpiryHook::EndOfCombatPhase
            | ExpiryHook::BeginningOfStep { .. }
            | ExpiryHook::BeginningOfLaterStep { .. }
            | ExpiryHook::BeginningOfNextTurnOf { .. }
            | ExpiryHook::CleanupOfNextTurnOf { .. }
            | ExpiryHook::CleanupOfNextTurn { .. }
            | ExpiryHook::CombatOfNextTurnOf { .. }
            | ExpiryHook::SourceLeavesBattlefield(_)
            | ExpiryHook::PlayerStopsControlling { .. }
            | ExpiryHook::BecomesMonarch { .. }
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
                    zones,
                    count,
                    // By a characteristic, a timestamp or a position.
                    ordering,
                    predicate,
                } = f;
                let hidden = self.hidden || self.hidden_in(zones.as_deref());
                let inside = Reads { hidden, ..*self };
                let by_size = |o: &fineprint_dsl::expr::Ordering| match o.by {
                    OrderKey::Power | OrderKey::Toughness => hidden,
                    OrderKey::Timestamp | OrderKey::ManaValue | OrderKey::ZonePosition => false,
                };
                count.as_deref().is_some_and(|v| self.value(v))
                    || ordering.as_ref().is_some_and(by_size)
                    || predicate.as_deref().is_some_and(|p| inside.predicate(p))
            }
        }
    }

    fn reference(&self, r: &ReferenceAST) -> bool {
        match r {
            ReferenceAST::SelfRef
            | ReferenceAST::Controller
            | ReferenceAST::Owner
            | ReferenceAST::ActivePlayer
            | ReferenceAST::LeftOpponent
            | ReferenceAST::DesignatedPlayer { kind: _ }
            | ReferenceAST::DefendingPlayer
            | ReferenceAST::Enchanted
            | ReferenceAST::Equipped
            | ReferenceAST::AttachedTo
            | ReferenceAST::ThatPlayer
            | ReferenceAST::EachOpponent
            | ReferenceAST::Target { slot: _ }
            | ReferenceAST::Bound { var: _ } => false,
            // Last known information, a stored choice and what is remembered are memory. It doesn't
            // change while only numbers grow, so this is a precaution.
            ReferenceAST::SourceLki
            | ReferenceAST::Affected
            | ReferenceAST::Chosen { key: _ }
            | ReferenceAST::Linked { link_id: _ }
            | ReferenceAST::ControllerOf { .. }
            | ReferenceAST::AttackTargetOf { .. }
            | ReferenceAST::DefendingPlayerOf { .. }
            | ReferenceAST::GrantSource { .. }
            | ReferenceAST::OwnerOf { .. }
            | ReferenceAST::Remembered { key: _ } => true,
        }
    }

    fn predicate(&self, p: &PredicateAST) -> bool {
        match p {
            PredicateAST::And(all) | PredicateAST::Or(all) => all.iter().any(|p| self.predicate(p)),
            PredicateAST::Not(p) | PredicateAST::ControllerMatches { matches: p } => {
                self.predicate(p)
            }
            PredicateAST::IsCreature
            | PredicateAST::IsLand
            | PredicateAST::IsPermanent
            | PredicateAST::IsPlayer
            | PredicateAST::IsCardOrToken
            | PredicateAST::IsToken
            | PredicateAST::IsColorless
            | PredicateAST::NoAbilities
            | PredicateAST::IsMulticolored
            | PredicateAST::HasAdventure
            | PredicateAST::IsDoubleFaced
            | PredicateAST::HasAbility { .. }
            | PredicateAST::FaceUp
            | PredicateAST::FaceDown
            | PredicateAST::Tapped
            | PredicateAST::Untapped
            | PredicateAST::Attacking
            | PredicateAST::Blocking
            | PredicateAST::Blocked
            | PredicateAST::Unblocked
            | PredicateAST::EnteredThisTurn
            | PredicateAST::HasManaSymbol { .. }
            | PredicateAST::CouldProduce { .. }
            | PredicateAST::HasName { value: _ }
            | PredicateAST::HasNameIn { names: _ }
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
            // The history of the spell it was. It doesn't change either.
            PredicateAST::DamageThisTurn { .. }
            | PredicateAST::PutIntoZoneThisTurn { .. }
            | PredicateAST::BlockPairThisTurn { .. }
            | PredicateAST::AttackedBy { .. }
            | PredicateAST::WasAttachedTo { .. }
            | PredicateAST::HadAttached { .. }
            | PredicateAST::DamagedThisGame { .. }
            | PredicateAST::HasAbilityId { .. }
            | PredicateAST::CrewedThisTurn { .. }
            | PredicateAST::CountersPutThisTurn { .. }
            | PredicateAST::AttackedLastTurn { .. }
            | PredicateAST::AttackedThisTurn { .. }
            | PredicateAST::CouldBeEnchantedBy { .. }
            | PredicateAST::ControlledSinceTurnBegan
            | PredicateAST::ControlledSinceYourTurnBegan
            | PredicateAST::ProtectedBy { .. }
            | PredicateAST::HasMost { .. }
            | PredicateAST::Enchants { .. }
            | PredicateAST::BandedWith { .. }
            | PredicateAST::PairedWith { .. }
            | PredicateAST::ExploitedBy { .. }
            | PredicateAST::ExiledBy { .. }
            | PredicateAST::DrawnThisTurn { .. }
            | PredicateAST::EnteredSinceYourLastTurn
            | PredicateAST::CastFromZone { .. }
            | PredicateAST::CouldBeTargetOf { .. }
            | PredicateAST::Targets { .. }
            | PredicateAST::TargetedBy { .. }
            | PredicateAST::WasCast => true,
            PredicateAST::HasCounter { kind, compare } => {
                self.kind(kind) || compare.as_ref().is_some_and(|(_, v)| self.value(v))
            }
            PredicateAST::AttackingPlayer { player }
            | PredicateAST::AttackingLuminary { player }
            | PredicateAST::ControlledBy { player }
            | PredicateAST::OwnedBy { player }
            | PredicateAST::PlayerHasMaxSpeed { player } => self.players(player),
            PredicateAST::ZonePosition { cmp: _, value }
            | PredicateAST::ManaValue { cmp: _, value } => self.value(value),
            // What decides it is an ability or an effect that is looked at itself, except on a
            // hidden card.
            PredicateAST::Power { cmp: _, value }
            | PredicateAST::Toughness { cmp: _, value }
            | PredicateAST::BasePower { cmp: _, value }
            | PredicateAST::BaseToughness { cmp: _, value } => self.hidden || self.value(value),
            PredicateAST::Blocks { reference }
            | PredicateAST::BlockedBy { reference }
            | PredicateAST::SameAs { reference }
            | PredicateAST::Shares {
                with: reference, ..
            } => self.reference(reference),
            PredicateAST::AttachedTo { to: selector }
            | PredicateAST::HasAttached { selector }
            | PredicateAST::SharesAny {
                with_any: selector, ..
            } => self.objects(selector),
            PredicateAST::Controls { selector, player } => {
                self.objects(selector) || player.as_ref().is_some_and(|p| self.players(p))
            }
            PredicateAST::Compare { cmp: _, lhs, rhs } => self.value(lhs) || self.value(rhs),
        }
    }

    fn value(&self, v: &ValueExpressionAST) -> bool {
        match v {
            ValueExpressionAST::Literal(_) => false,
            // Nothing says where its value comes from. It is fixed during a run.
            ValueExpressionAST::X => true,
            ValueExpressionAST::Count(s) => self.objects(s),
            ValueExpressionAST::Attr { reference, attr } => {
                self.reference(reference)
                    || match attr {
                        // As for the predicates.
                        ObjectAttr::Power
                        | ObjectAttr::Toughness
                        | ObjectAttr::BasePower
                        | ObjectAttr::BaseToughness => self.hidden,
                        // Every card that a run puts on top changes it.
                        ObjectAttr::ZonePosition => true,
                        // What decides them is an effect or a counter that is looked at itself.
                        ObjectAttr::ManaValue
                        | ObjectAttr::BlockerCount
                        | ObjectAttr::AttacksThisTurn
                        | ObjectAttr::ColorCount
                        | ObjectAttr::NotedTypes
                        | ObjectAttr::Loyalty
                        | ObjectAttr::Defense => false,
                        ObjectAttr::Counters(kind) => self.kind(kind),
                        ObjectAttr::Attached(_)
                        | ObjectAttr::KeywordSum(_)
                        | ObjectAttr::IsType(_) => true,
                    }
            }
            ValueExpressionAST::PlayerAttr { reference, attr } => {
                self.reference(reference)
                    || match attr {
                        PlayerAttr::Life => true,
                        // Counters put on a player are no growth, so only its name can match.
                        PlayerAttr::Counters(kind) => self.kind(kind),
                        // Mana is no part of the growth that a loop is measured by.
                        PlayerAttr::UnspentMana(_)
                        | PlayerAttr::CommandCasts
                        | PlayerAttr::LifeAtTurnStart => true,
                        PlayerAttr::Speed
                        | PlayerAttr::HandSize
                        | PlayerAttr::LibrarySize
                        | PlayerAttr::GraveyardSize
                        | PlayerAttr::Devotion(_) => false,
                    }
            }
            ValueExpressionAST::Math { op: _, lhs, rhs } => self.value(lhs) || self.value(rhs),
            ValueExpressionAST::Aggregate {
                attr,
                counter_kind,
                selector,
                ..
            } => {
                use fineprint_dsl::expr::AggregateAttr;
                self.objects(selector)
                    || match attr {
                        AggregateAttr::ManaValue | AggregateAttr::ManaSymbols => false,
                        AggregateAttr::Counters => {
                            counter_kind.as_ref().is_none_or(|kind| self.kind(kind))
                        }
                        AggregateAttr::Power | AggregateAttr::Toughness => {
                            self.finds_hidden(selector)
                        }
                    }
            }
            ValueExpressionAST::Distinct { attr, selector, .. } => {
                let hidden = self.finds_hidden(selector);
                self.objects(selector)
                    || match attr {
                        DistinctAttr::Power | DistinctAttr::Toughness => hidden,
                        DistinctAttr::CardType
                        | DistinctAttr::Subtype
                        | DistinctAttr::CreatureType
                        | DistinctAttr::Supertype
                        | DistinctAttr::Color
                        | DistinctAttr::Name
                        | DistinctAttr::ManaValue
                        | DistinctAttr::ManaCost
                        | DistinctAttr::CounterKind => false,
                    }
            }
            ValueExpressionAST::History(_) | ValueExpressionAST::Memory(_) => true,
        }
    }

    /// Nobody pays a cost during a run of checks, so all of this is a precaution.
    fn cost(&self, c: &CostAST) -> bool {
        match c {
            CostAST::PayMana { mana: _ }
            | CostAST::Waterbend { .. }
            | CostAST::TapSource
            | CostAST::UntapSource
            | CostAST::ExertSource
            | CostAST::RevealChoice { .. }
            | CostAST::Forage => false,
            CostAST::Detach { object } => self.objects(object),
            CostAST::TapObjects { selector, count }
            | CostAST::UntapObjects { selector, count }
            | CostAST::ReturnManyToHand { selector, count }
            | CostAST::Sacrifice { selector, count } => self.objects(selector) || self.value(count),
            CostAST::PutInLibrary { selector, .. }
            | CostAST::PutManyInLibrary { selector, .. }
            | CostAST::ExileToGraveyard { selector }
            | CostAST::ReturnToHand { selector } => self.objects(selector),
            // CR 119.4, 122.1. Whether they can be paid depends on a life total or on counters.
            CostAST::PayLife { .. }
            | CostAST::RemoveCounters { .. }
            | CostAST::PayEnergy { .. }
            | CostAST::PlayersGainLife { .. }
            | CostAST::Loyalty { .. } => true,
            CostAST::Discard { .. }
            | CostAST::ExileFromZone { .. }
            | CostAST::RemoveSelectedCounters { .. }
            | CostAST::Blight { .. }
            | CostAST::Mill { .. }
            | CostAST::RollDie { .. }
            | CostAST::PutCounters { .. }
            | CostAST::Behold { .. }
            | CostAST::Reveal { .. }
            | CostAST::RevealMany { .. }
            | CostAST::BeholdMany { .. }
            | CostAST::TapPower { .. }
            | CostAST::Grouped { .. }
            | CostAST::CollectEvidence { .. } => true,
            CostAST::Composite { costs } | CostAST::PayOneOf { options: costs } => {
                costs.iter().any(|c| self.cost(c))
            }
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
                maximum_total: _,
                up_to: _,
                divided: _,
                objects,
                kind: _,
                count,
            } => self.objects(objects) || self.value(count),
            Instruction::RemoveCounters {
                objects,
                kind,
                count,
            } => {
                // What it removes is no growth, so the kind is a precaution.
                self.kind(kind) || self.objects(objects) || self.value(count)
            }
            Instruction::Move {
                attached_to,
                entry_counters,
                attacking,
                face_down_as,
                enter_as,
                objects,
                to_zone: _,
                position: _,
                face_down: _,
                tapped: _,
                under_control_of,
                transformed: _,
                choice,
            } => {
                // A choice asks a player or draws a random number, and either ends the run.
                choice.is_some()
                    || attacking
                        .as_ref()
                        .is_some_and(fineprint_dsl::effect::EnterAttacking::attacks)
                    || face_down_as.is_some()
                    || enter_as.is_some()
                    || attached_to.as_ref().is_some_and(|s| self.objects(s))
                    || entry_counters
                        .as_ref()
                        .is_some_and(|map| map.values().any(|v| self.value(v)))
                    || self.objects(objects)
                    || under_control_of.as_ref().is_some_and(|p| self.players(p))
            }
            Instruction::DealDamageGroup { body } => self.instructions(body),
            Instruction::DealDamage {
                unpreventable: _,
                source,
                recipients,
                amount,
                divided: _,
                excess_to,
                choice,
            } => {
                choice.is_some()
                    || excess_to.as_ref().is_some_and(|to| self.subject(to))
                    || self.objects(source)
                    || self.subject(recipients)
                    || self.value(amount)
            }
            Instruction::Destroy {
                objects,
                no_regeneration: _,
            }
            | Instruction::Regenerate { objects, then: _ }
            | Instruction::RemoveFromCombat { objects, .. }
            | Instruction::BecomeBlocked { objects, .. }
            | Instruction::PutSticker { objects, kind: _ }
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
                include_gone: _,
                body,
            } => {
                // The body names each object it finds by a variable.
                let hidden = match iterator {
                    EventSubject::Object(s) => self.hidden || self.finds_hidden(s),
                    EventSubject::Players(_) => self.hidden,
                };
                self.subject(iterator) || Reads { hidden, ..*self }.instructions(body)
            }
            Instruction::Repeat {
                times,
                body,
                with_x,
            } => {
                self.value(times)
                    || with_x.as_ref().is_some_and(|x| self.value(x))
                    || self.instructions(body)
            }
            // These read a life total or counters, ask a player, use memory or leave something
            // behind that isn't an event, or nothing shows that they don't.
            Instruction::Discard { .. }
            | Instruction::LibraryUntil { .. }
            | Instruction::RandomTrial { .. }
            | Instruction::FollowDamage { .. }
            | Instruction::FollowMove { .. }
            | Instruction::ChooseFrom { .. }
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
            | Instruction::ExchangeLife { .. }
            | Instruction::Prevent { .. }
            | Instruction::RedirectDamage { .. }
            | Instruction::Sacrifice { .. }
            | Instruction::CounterSpell { .. }
            | Instruction::RemoveSelectedCounters { .. }
            | Instruction::CopyCounters { .. }
            | Instruction::MoveCounters { .. }
            | Instruction::Proliferate { .. }
            | Instruction::CreateEmblem { .. }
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
            | Instruction::ChaosEnsues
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

#[cfg(test)]
#[path = "loop_reads_tests.rs"]
mod tests;
