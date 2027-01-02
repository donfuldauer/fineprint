// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Cast proposals and resolution share target selectors, stack objects, and live events.
use super::environment::context;
use super::play::{has_type, keyword};
use super::*;
use crate::casting::*;
use crate::choice::ChoiceTarget;
use crate::interp::{self, EvalContext, InterpEnv, Referent};
use crate::layers::{RuleEntry, RuleSet};
use crate::resolve::*;
use fineprint_dsl::ability::{
    AbilityAST, EventKind, KeywordInstanceAST, ModeSetAST, PreviousTest, SpellAbilityAST,
    TargetSlotAST,
};
use fineprint_dsl::card::CardFaceDSL;
use fineprint_dsl::effect::Instruction;
use fineprint_dsl::expr::{ObjectSelectorAST, PredicateAST, ReferenceAST, Zone};

/// The profile of a face-down spell, and of the permanent that it becomes, which is turned face up
/// instead of dealing damage, being dealt damage or becoming tapped (see [`World::unmask`]).
pub(super) const MASKED: &str = "MASKED";

/// Whether the spell with this mark is face down, and the permanent enters face down.
pub(super) fn face_down_mode(mode: &str) -> bool {
    matches!(mode, "MORPH" | "DISGUISE" | MASKED)
}

pub(super) fn face_down_cast(req: &CastRequest) -> Option<&str> {
    match &req.kind {
        CastKind::Spell { cast_mode, .. } if matches!(cast_mode.as_str(), "MORPH" | "DISGUISE") => {
            Some(cast_mode)
        }
        _ => None,
    }
}

pub(super) fn spell_facts(face: &CardFaceDSL) -> SpellFacts {
    if has_type(face, "Instant") || has_type(face, "Sorcery") {
        SpellFacts::instant_or_sorcery()
    } else if face.subtypes.iter().any(|s| s == "Aura") {
        SpellFacts::permanent(PermanentSpellKind::Aura)
    } else {
        SpellFacts::permanent(PermanentSpellKind::Plain)
    }
}

#[derive(Clone, Default)]
pub(super) struct Script {
    pub(super) slots: Vec<TargetSlotAST>,
    pub(super) modes: Option<ModeSetAST>,
    pub(super) effect: Vec<Instruction>,
    /// How many of `slots` and of `effect` come before those of the chosen modes. Both are
    /// read in the order written (CR 601.2c, 608.2c).
    pub(super) modes_at: (usize, usize),
}

/// The spell abilities that a keyword of a spell cast with `cast_mode` stands for (CR 702.50a,
/// 702.99a, 702.113a, 702.131a, 702.192a). One with a condition belongs to a spell whose
/// keyword cost is paid; otherwise the spell is cast as if it did not have it (CR 702.113b).
fn keyword_spell_abilities(k: &KeywordInstanceAST, cast_mode: &str) -> Vec<SpellAbilityAST> {
    let Ok(expansion) = super::combat::ALL_KEYWORDS.expand(k) else {
        return vec![];
    };
    expansion
        .abilities
        .into_iter()
        .filter_map(|a| match a {
            AbilityAST::Spell(a)
                if a.base.condition.is_none() || k.keyword.eq_ignore_ascii_case(cast_mode) =>
            {
                Some(a)
            }
            _ => None,
        })
        .collect()
}

/// The target slots that `value`, an ability as JSON, states, also those of its modes. What its
/// effect creates has targets of its own.
fn stated_slots(value: &serde_json::Value, out: &mut Vec<TargetSlotAST>) {
    match value {
        serde_json::Value::Object(map) => {
            for (key, inner) in map.iter().filter(|(key, _)| *key != "effect") {
                match serde_json::from_value::<Vec<TargetSlotAST>>(inner.clone()) {
                    Ok(slots) if key == "targets" => out.extend(slots),
                    _ => stated_slots(inner, out),
                }
            }
        }
        serde_json::Value::Array(items) => items.iter().for_each(|v| stated_slots(v, out)),
        _ => {}
    }
}

/// Whether everything that `selector` finds has the subtype `word`.
fn needs_subtype(selector: &fineprint_dsl::expr::ObjectSelectorAST, word: &str) -> bool {
    use fineprint_dsl::expr::{ObjectSelectorAST, PredicateAST};
    fn needs(p: &PredicateAST, word: &str) -> bool {
        match p {
            PredicateAST::And(all) => all.iter().any(|p| needs(p, word)),
            PredicateAST::Or(all) => !all.is_empty() && all.iter().all(|p| needs(p, word)),
            PredicateAST::HasSubtype {
                value: fineprint_dsl::expr::WordRef::Name(name),
            } => name == word,
            _ => false,
        }
    }
    matches!(selector, ObjectSelectorAST::Filter(f)
        if f.predicate.as_deref().is_some_and(|p| needs(p, word)))
}

/// `value` with every reference to target slot `n` made a reference to slot `n + by`.
fn shift_target_slots(value: &mut serde_json::Value, by: u32) {
    match value {
        serde_json::Value::Object(map) => {
            if map.get("ref").is_some_and(|r| r == "TARGET")
                && let Some(n) = map.get("slot").and_then(serde_json::Value::as_u64)
            {
                map.insert("slot".into(), n.saturating_add(u64::from(by)).into());
            }
            map.values_mut().for_each(|v| shift_target_slots(v, by));
        }
        serde_json::Value::Array(items) => {
            items.iter_mut().for_each(|v| shift_target_slots(v, by));
        }
        _ => {}
    }
}

/// Puts how often each cost was `paid` in the place of the `costPaid` numbers in `v`.
fn put_paid(v: &mut serde_json::Value, paid: &impl Fn(&str) -> u64) {
    match v {
        serde_json::Value::Object(map) => {
            let key = map.get("MEMORY").and_then(|k| k.as_str());
            if let Some(name) = key.and_then(|k| k.strip_prefix("costPaid.")) {
                *v = serde_json::json!({"LITERAL": paid(name)});
            } else {
                map.values_mut().for_each(|v| put_paid(v, paid));
            }
        }
        serde_json::Value::Array(items) => items.iter_mut().for_each(|v| put_paid(v, paid)),
        _ => (),
    }
}

/// CR 601.2d. A division names one slot and one total, whether its
/// recipients will be dealt damage or receive counters.
fn division(i: &Instruction) -> Option<(u32, &fineprint_dsl::expr::ValueExpressionAST)> {
    match i {
        Instruction::DealDamage {
            recipients:
                fineprint_dsl::ability::EventSubject::Object(ObjectSelectorAST::Ref(
                    ReferenceAST::Target { slot },
                )),
            amount,
            divided: Some(true),
            ..
        }
        | Instruction::PutCounters {
            objects: ObjectSelectorAST::Ref(ReferenceAST::Target { slot }),
            count: amount,
            divided: Some(true),
            ..
        }
        | Instruction::Prevent {
            recipients:
                Some(fineprint_dsl::ability::EventSubject::Object(ObjectSelectorAST::Ref(
                    ReferenceAST::Target { slot },
                ))),
            amount: Some(amount),
            divided: Some(true),
            ..
        } => Some((*slot, amount)),
        _ => None,
    }
}

pub(super) fn divided_slot(i: &Instruction, slots: &[TargetSlotAST]) -> Option<usize> {
    let (slot, _) = division(i)?;
    slots.iter().position(|s| s.slot == slot)
}

impl Script {
    /// The script of one ability: its modes follow what it says itself.
    pub(super) fn new(
        slots: Vec<TargetSlotAST>,
        modes: Option<ModeSetAST>,
        effect: Vec<Instruction>,
    ) -> Self {
        let modes_at = (slots.len(), effect.len());
        Script {
            slots,
            modes,
            effect,
            modes_at,
        }
    }
    // CR 601.2b-c, 707.10. Preserve slot numbers but remove all
    // targeting requirements of the unannounced additional cost.
    pub(super) fn freeze_optional_targets(&mut self, selected: bool) {
        for slot in &mut self.slots {
            if slot
                .if_cost
                .is_some_and(|condition| condition.requires_payment() != selected)
            {
                slot.min = 0;
                slot.max = 0;
                slot.x_bound = None;
                slot.previous = None;
            }
        }
    }
    pub(super) fn select(mut self, indices: &[u32]) -> Self {
        if let Some(set) = self.modes.take() {
            // CR 700.2d, 700.2g. Repeating a mode repeats the target
            // *declaration*, even for the same object. Keep all existing
            // numbers and allocate fresh slots only for further occurrences.
            let mut next = self
                .slots
                .iter()
                .chain(set.modes.iter().flat_map(|m| m.targets.iter().flatten()))
                .map(|s| s.slot.saturating_add(1))
                .max()
                .unwrap_or(0);
            let mut seen = std::collections::BTreeSet::new();
            let later_slots = self.slots.split_off(self.modes_at.0);
            let later_effect = self.effect.split_off(self.modes_at.1);
            for i in indices {
                if let Some(m) = set.modes.get(*i as usize) {
                    let mut slots = m.targets.clone().unwrap_or_default();
                    let mut effect = m.effect.clone();
                    if set.repeats_allowed == Some(true) && !seen.insert(*i) && !slots.is_empty() {
                        let offset = next;
                        for slot in &mut slots {
                            slot.slot = slot.slot.saturating_add(offset);
                            next = next.max(slot.slot.saturating_add(1));
                        }
                        if let Ok(mut raw) = serde_json::to_value((&slots, &effect)) {
                            shift_target_slots(&mut raw, offset);
                            if let Ok(shifted) = serde_json::from_value(raw) {
                                (slots, effect) = shifted;
                            }
                        }
                    }
                    if set.different_targets == Some(true) && i != &indices[0] {
                        for slot in &mut slots {
                            slot.previous = Some(fineprint_dsl::ability::PreviousTarget::Different);
                        }
                    }
                    self.slots.extend(slots);
                    self.effect.extend(effect);
                }
            }
            self.slots.extend(later_slots);
            self.effect.extend(later_effect);
        }
        self
    }
    // CR 601.2c. The targets of a keyword's ability are announced beside those of the others,
    // so its slots are numbered after theirs.
    pub(super) fn push_keyword_ability(&mut self, mut a: SpellAbilityAST) {
        let used = self
            .slots
            .iter()
            .chain(
                self.modes
                    .iter()
                    .flat_map(|set| &set.modes)
                    .flat_map(|m| m.targets.iter().flatten()),
            )
            .map(|s| s.slot.saturating_add(1))
            .max()
            .unwrap_or(0);
        if used > 0
            && a.targets.is_some()
            && let Ok(mut raw) = serde_json::to_value(&a.effect)
        {
            shift_target_slots(&mut raw, used);
            if let Ok(effect) = serde_json::from_value(raw) {
                a.effect = effect;
                for slot in a.targets.iter_mut().flatten() {
                    slot.slot = slot.slot.saturating_add(used);
                }
            }
        }
        self.slots.extend(a.targets.unwrap_or_default());
        self.effect.extend(a.effect);
    }
    // CR 601.2d, 603.3d. Only a division among targets is announced.
    // Nontargeted recipient choices are made during resolution.
    pub(super) fn divisions(&self, world: &World, ctx: &EvalContext) -> Vec<(usize, u64)> {
        self.effect
            .iter()
            .filter_map(|i| {
                let index = divided_slot(i, &self.slots)?;
                let (_, amount) = division(i)?;
                let n = interp::eval_value(world, ctx, amount)
                    .ok()
                    .and_then(|n| u64::try_from(n).ok())
                    .unwrap_or_default();
                Some((index, n))
            })
            .collect()
    }
    /// Whether the controller may divide less than the total among the targets at `index`.
    pub(super) fn divides_up_to(&self, index: usize) -> bool {
        self.effect.iter().any(|i| {
            matches!(i, Instruction::PutCounters { up_to: true, .. })
                && divided_slot(i, &self.slots) == Some(index)
        })
    }
    fn uses_x_for(&self, i: &Instruction) -> bool {
        divided_slot(i, &self.slots).is_some()
            && division(i).is_some_and(|(_, amount)| super::undefined_x::uses_x(amount))
    }
    /// Whether what is announced after the choice of modes needs X (CR 601.2c, 601.2d).
    pub(super) fn announces_x(&self) -> bool {
        super::undefined_x::uses_x(&self.slots) || self.effect.iter().any(|i| self.uses_x_for(i))
    }
    /// Whether the legal targets, in some mode, depend on X.
    fn targets_use_x(&self) -> bool {
        super::undefined_x::uses_x(&self.slots)
            || self
                .modes
                .iter()
                .flat_map(|set| &set.modes)
                .any(|m| super::undefined_x::uses_x(&m.targets))
    }
    fn supported(&self) -> bool {
        super::instructions::unsupported_in_script(&self.effect, self.modes.as_ref()).is_none()
    }
}

/// What an announcement leaves to choose from.
pub(super) enum Announce {
    /// The host cannot run this spell or ability.
    Unsupported,
    /// A required target slot, or too many of the modes, have too few legal targets.
    NoTargets,
    /// The modes that can be chosen (CR 700.2a), if there are any.
    Legal(Vec<u32>),
}

/// CR 608.2b. `slot` as the targets are checked on resolution: without the condition that only
/// their choice has to meet.
/// Set while the targets of a new copy are listed: the spell copied is not the copy (CR 707.10c).
pub(super) const FOR_A_COPY: &str = "$forACopy";

fn checked_slot(slot: &TargetSlotAST) -> std::borrow::Cow<'_, TargetSlotAST> {
    if slot.only_as_chosen.is_none() {
        return std::borrow::Cow::Borrowed(slot);
    }
    std::borrow::Cow::Owned(TargetSlotAST {
        only_as_chosen: None,
        ..slot.clone()
    })
}

/// CR 702.148a. The keyword with one set of targets for its own cost and one for every other.
const CLEAVE: &str = "CLEAVE";

/// Whether `req` casts the spell for its cleave cost.
fn cleaves(req: &CastRequest) -> bool {
    matches!(&req.kind, CastKind::Spell { cast_mode, .. } if cast_mode == CLEAVE)
}

impl World {
    // CR 601.2b, 702.194b. A teamwork cost linked to a mandatory
    // second mode is announced together with that mode, before targets.
    pub(super) fn teamwork_modes(&self, req: &CastRequest) -> bool {
        self.both_modes_cost(req) == Some("teamwork")
    }

    /// CR 601.2b, 700.2. The additional cost for which both of two modes must be chosen instead of
    /// one, by its name in the history of the spell: teamwork, or the link of a printed cost.
    pub(super) fn both_modes_cost(&self, req: &CastRequest) -> Option<&str> {
        use fineprint_dsl::expr::{Cmp, ValueExpressionAST as V};
        self.request_face(req)?
            .abilities
            .iter()
            .find_map(|ability| {
                let AbilityAST::Spell(spell) = ability else {
                    return None;
                };
                let set = spell.modes.as_ref()?;
                let bounds = set.conditional.as_ref()?;
                let PredicateAST::Compare {
                    cmp: Cmp::Ge,
                    lhs,
                    rhs,
                } = &bounds.when
                else {
                    return None;
                };
                let V::Memory(key) = lhs.as_ref() else {
                    return None;
                };
                let paired = set.min == 1
                    && set.max == 1
                    && set.modes.len() == 2
                    && set.repeats_allowed != Some(true)
                    && bounds.min == 2
                    && bounds.max == 2
                    && matches!(rhs.as_ref(), V::Literal(1));
                ["teamwork", "printed"]
                    .into_iter()
                    .find(|name| paired && key.strip_prefix("costPaid.") == Some(*name))
            })
    }

    fn request_face(&self, req: &CastRequest) -> Option<&CardFaceDSL> {
        match &req.kind {
            CastKind::Spell {
                face_index,
                cast_mode,
            } => self.spell_face(req.object, *face_index, cast_mode),
            CastKind::Ability { .. } => self.face(req.object),
        }
    }
    // CR 601.2b–c. The announced cost, not whether it will later
    // be copied or actually paid, determines which slots are active.
    pub(super) fn target_cost(&self, req: &CastRequest) -> Option<&'static str> {
        if !matches!(req.kind, CastKind::Spell { .. }) {
            return None;
        }
        self.request_face(req)?.abilities.iter().find_map(|a| {
            let AbilityAST::Spell(spell) = a else {
                return None;
            };
            spell
                .targets
                .iter()
                .flatten()
                .chain(
                    spell
                        .modes
                        .iter()
                        .flat_map(|m| &m.modes)
                        .flat_map(|m| m.targets.iter().flatten()),
                )
                .find_map(|s| s.if_cost.map(|condition| condition.keyword()))
        })
    }

    fn announces_cost(
        &self,
        req: &CastRequest,
        modes: &[u32],
        costs: &CostChoice,
        keyword: &str,
    ) -> bool {
        if keyword == "TEAMWORK" && modes.len() == 2 && self.teamwork_modes(req) {
            return self.additional_rules(req).iter().any(|rule| {
                rule.params.get("keyword").is_some_and(|v| v == "TEAMWORK")
                    && super::payments::automatic_payments(rule, modes.len()) > 0
            });
        }
        if keyword == CLEAVE {
            return cleaves(req);
        }
        if costs.additional.is_empty() {
            return false;
        }
        let rules = self.additional_rules(req);
        costs.additional.iter().any(|i| {
            super::payments::additional_at(&rules, *i as usize)
                .and_then(|r| r.params.get("keyword"))
                .is_some_and(|k| k == keyword)
        })
    }

    /// CR 107.3i, 601.2c. The number of targets of `slot` as they are chosen, with an X that the
    /// text defines determined at that moment.
    pub(super) fn slot_bounds(&self, ctx: &EvalContext, slot: &TargetSlotAST) -> (u32, u32) {
        let mut slot = slot.clone();
        self.settle_slot(ctx, &mut slot);
        slot.bounds(ctx.x)
    }

    /// Puts the number in the place of the value that limits `slot`, if there is one.
    pub(super) fn settle_slot(&self, ctx: &EvalContext, slot: &mut TargetSlotAST) {
        use fineprint_dsl::ability::XBound;
        let (value, exact) = match &slot.x_bound {
            Some(XBound::UpToValue(value)) => (value, false),
            Some(XBound::ExactValue(value)) => (value, true),
            _ => return,
        };
        let n = interp::eval_value(self, ctx, value).unwrap_or_default();
        slot.max = u32::try_from(n.max(0)).unwrap_or(u32::MAX);
        if exact {
            slot.min = slot.max;
        }
        slot.x_bound = None;
    }

    pub(super) fn script(&self, req: &CastRequest) -> Script {
        self.script_with(req, self.awaken_instance(req, None).as_deref())
    }
    /// The script of `req`. Of several awaken abilities only `awaken` applies (CR 118.9a).
    pub(super) fn script_with(&self, req: &CastRequest, awaken: Option<&str>) -> Script {
        let mut script = self.written_script(req, awaken);
        if matches!(req.kind, CastKind::Spell { .. }) {
            for change in self.play.color_words.values() {
                change.reword(&mut script.slots);
                change.reword(&mut script.modes);
                change.reword(&mut script.effect);
            }
        }
        script
    }

    fn written_script(&self, req: &CastRequest, awaken: Option<&str>) -> Script {
        if face_down_cast(req).is_some() {
            return Script::default();
        }
        if let CastKind::Ability { ability_id } = &req.kind
            && let Some(a) = self.activation(req.object, ability_id)
        {
            return Script::new(a.targets.unwrap_or_default(), a.modes, a.effect);
        }
        let mut out = Script::default();
        let mut awakened = false;
        if let Some(face) = self.request_face(req) {
            let granted = self.granted_mode_abilities(req);
            for a in face.abilities.iter().chain(&granted) {
                match (a, &req.kind) {
                    (AbilityAST::Spell(a), CastKind::Spell { .. }) => {
                        out.slots.extend(a.targets.clone().unwrap_or_default());
                        out.effect.extend(a.effect.clone());
                        if a.modes.is_some() {
                            out.modes = a.modes.clone();
                            // CR 601.2b. The same script feeds legality, AI
                            // proposals and the chooser. Selection consumes
                            // the set before resolution and copying.
                            if let Some(set) = &mut out.modes
                                && let Some(bounds) = set.conditional.take()
                                && interp::eval_predicate_player(
                                    self,
                                    &self.linked_context(req.caster, req.object),
                                    &bounds.when,
                                    req.caster,
                                ) == Ok(true)
                            {
                                set.min = bounds.min;
                                set.max = bounds.max;
                            }
                            out.modes_at = (out.slots.len(), out.effect.len());
                        }
                    }
                    // CR 113.3a. Only an instant or sorcery follows a spell ability.
                    (AbilityAST::Keyword(k), CastKind::Spell { cast_mode, .. })
                        if spell_facts(face).permanent.is_none() =>
                    {
                        if let Some(chosen) = awaken
                            && super::awaken::is_awaken(k)
                        {
                            if awakened || k.base.ability_id != chosen {
                                continue;
                            }
                            awakened = true;
                        }
                        for a in keyword_spell_abilities(k, cast_mode) {
                            out.push_keyword_ability(a);
                        }
                    }
                    (AbilityAST::Activated(a), CastKind::Ability { ability_id })
                        if a.base.ability_id == *ability_id =>
                    {
                        return Script::new(
                            a.targets.clone().unwrap_or_default(),
                            a.modes.clone(),
                            a.effect.clone(),
                        );
                    }
                    _ => (),
                }
            }
            if matches!(req.kind, CastKind::Spell { .. })
                && out.slots.is_empty()
                && face.subtypes.iter().any(|s| s == "Aura")
                && let Some(enchant) = Self::enchant_slots(face)
            {
                out.slots.push(enchant[0].clone());
            }
        }
        if let CastKind::Spell { cast_mode, .. } = &req.kind
            && cast_mode == "BESTOW"
        {
            out.slots.push(TargetSlotAST {
                x_bound: None,
                single_graveyard: None,
                per_opponent: None,
                per_player: None,
                only_as_chosen: None,
                group: None,
                total: None,
                previous: None,
                stack_kind: None,
                chooser: None,
                stack_targets: None,
                if_cost: None,
                random: None,
                slot: 0,
                min: 1,
                max: 1,
                selector: ObjectSelectorAST::Filter(fineprint_dsl::expr::SelectorFilter {
                    zones: Some(vec![Zone::Battlefield]),
                    count: None,
                    ordering: None,
                    predicate: Some(Box::new(PredicateAST::IsCreature)),
                }),
            });
        }
        // CR 702.140a. Use the keyword's non-Human, same-owner selector for
        // both announcement and rechecking on resolution.
        if let CastKind::Spell {
            cast_mode,
            face_index,
        } = &req.kind
            && cast_mode == "MUTATE"
            && let Some(selector) = self
                .cost_rules(req.object, *face_index)
                .into_iter()
                .find_map(|r| {
                    if r.params.get("castMode")?.as_str()? != "MUTATE" {
                        return None;
                    }
                    serde_json::from_value(r.params.get("target")?.clone()).ok()
                })
        {
            out.slots.push(TargetSlotAST {
                x_bound: None,
                single_graveyard: None,
                per_opponent: None,
                per_player: None,
                only_as_chosen: None,
                group: None,
                total: None,
                previous: None,
                stack_kind: None,
                chooser: None,
                stack_targets: None,
                if_cost: None,
                random: None,
                slot: 0,
                min: 1,
                max: 1,
                selector,
            });
        }
        out
    }
    /// CR 601.2c. Which player's object this is for a slot with a target for each opponent: the
    /// controller of a permanent, the owner of a card in a graveyard (CR 108.4a).
    pub(super) fn seat_of_target(&self, id: ObjectId) -> Option<PlayerId> {
        self.live_controller(id).or_else(|| {
            let card = self.zones.object(id)?;
            (card.zone.kind() == ZoneKind::Graveyard).then_some(card.owner)
        })
    }

    pub(super) fn opponent_target_count(&self, player: PlayerId) -> usize {
        InterpEnv::players(self)
            .into_iter()
            .filter(|&other| CastState::are_opponents(self, player, other))
            .count()
    }

    /// CR 601.2c. How many targets a slot with one for each opponent or player needs. A player
    /// without anything to target is left out of `perPlayer`; `groups` counts those with some.
    pub(super) fn seat_target_count(
        &self,
        slot: &TargetSlotAST,
        player: PlayerId,
        groups: usize,
    ) -> usize {
        if slot.per_player == Some(true) {
            groups
        } else {
            self.opponent_target_count(player)
        }
    }

    // CR 608.2b, 707.10. Keep the opponent associated with each
    // target when copying or retaining targets, including illegal ones.
    pub(super) fn remember_target_controllers(
        &mut self,
        id: ObjectId,
        slots: &[TargetSlotAST],
        targets: &[Vec<ChoiceTarget>],
    ) {
        let mut previous = self.play.target_controllers.remove(&id).unwrap_or_default();
        let mut bindings = std::collections::BTreeMap::new();
        for (slot, objects) in slots.iter().zip(targets) {
            if !slot.per_seat() {
                continue;
            }
            for target in objects {
                if let ChoiceTarget::Object(object) = *target
                    && let Some(player) = previous
                        .remove(&object)
                        .or_else(|| self.seat_of_target(object))
                {
                    bindings.insert(object, player);
                }
            }
        }
        if !bindings.is_empty() {
            self.play.target_controllers.insert(id, bindings);
        }
    }

    // CR 107.1b, 107.3, 601.2c. Bind the maximum once at
    // announcement. Current or retained targets of a copy are included
    // so the UI can show their actual contribution.
    pub(super) fn slot_constraint(
        &self,
        slot: &TargetSlotAST,
        targets: impl IntoIterator<Item = ChoiceTarget>,
        x: Option<i64>,
    ) -> Option<crate::choice::TargetConstraint> {
        use crate::choice::TargetConstraint;
        use fineprint_dsl::{ability::TargetMetric as M, expr::ValueExpressionAST as V};
        let Some(total) = &slot.total else {
            return slot.group.map(TargetConstraint::Group);
        };
        let max = match total.max {
            V::Literal(n) => n,
            V::X => x.unwrap_or_default().max(0),
            _ => return None,
        };
        let values = targets
            .into_iter()
            .filter_map(|t| {
                let ChoiceTarget::Object(id) = t else {
                    return None;
                };
                let o = self.object(id).or_else(|| self.lki(id))?;
                let n = match total.metric {
                    M::ManaValue => o.mana_value,
                    M::Power => o.power?,
                    M::Toughness => o.toughness?,
                };
                Some((t, n))
            })
            .collect();
        Some(TargetConstraint::Total {
            metric: total.metric,
            max,
            values,
        })
    }

    // CR 115.3, 201.2a, 205.3, 601.2c. A shared characteristic may
    // overlap others. Keep every partition, including for multicolored
    // objects, split cards and creatures with multiple types.
    fn characteristic_groups(
        &self,
        group: fineprint_dsl::ability::TargetGroup,
        targets: &[ChoiceTarget],
    ) -> Vec<Vec<ChoiceTarget>> {
        use fineprint_dsl::ability::TargetGroup as G;
        let mut groups = std::collections::BTreeMap::<String, Vec<_>>::new();
        for &t in targets {
            let ChoiceTarget::Object(id) = t else {
                continue;
            };
            let Some(o) = self.object(id).or_else(|| self.lki(id)) else {
                continue;
            };
            let c = &o.characteristics;
            let mut add = |key: String| groups.entry(key).or_default().push(t);
            match group {
                G::SharedCreatureType => {
                    for ty in &c.subtypes {
                        if self.vocabulary.is_subtype_of("Creature", ty) {
                            add(ty.clone());
                        }
                    }
                }
                G::SharedName => {
                    for name in &c.names {
                        add(name.clone());
                    }
                }
                G::SharedColor => {
                    for n in 0..5 {
                        if c.colors.bits() & (1 << n) != 0 {
                            add(n.to_string());
                        }
                    }
                }
                G::SharedCardType | G::SharedPermanentType => {
                    for ty in &c.card_types {
                        if group == G::SharedCardType
                            || matches!(
                                ty.as_str(),
                                "Artifact"
                                    | "Battle"
                                    | "Creature"
                                    | "Enchantment"
                                    | "Land"
                                    | "Luminary"
                            )
                        {
                            add(ty.clone());
                        }
                    }
                }
                G::EqualPower => {
                    if let Some(n) = o.power {
                        add(n.to_string())
                    }
                }
                G::EqualToughness => {
                    if let Some(n) = o.toughness {
                        add(n.to_string())
                    }
                }
                G::EqualManaValue | G::DifferentManaValues => add(o.mana_value.to_string()),
                // CR 201.2b. An object without a name is alike with the others that have none.
                G::DifferentNames => add(c.names.iter().cloned().collect::<Vec<_>>().join("\n")),
                G::DifferentControllers | G::SameController => {
                    if let Some(p) = self.live_controller(id) {
                        add(p.get().to_string())
                    }
                }
            }
        }
        // An absent partition list denotes an unrestricted choice. An
        // explicit empty partition has no eligible members.
        if groups.is_empty() {
            vec![Vec::new()]
        } else {
            groups.into_values().collect()
        }
    }

    // CR 608.2b. Check the surviving objects again with their current
    // characteristics. A target that left its zone cannot veto the rest.
    fn target_group_matches(
        &self,
        slot: &TargetSlotAST,
        entry: &StackEntry,
        target: ChoiceTarget,
        x: Option<i64>,
    ) -> bool {
        if slot.group.is_none() && slot.total.is_none() {
            return true;
        }
        let live = entry
            .targets
            .iter()
            .filter(|r| r.slot == slot.slot)
            .filter(
                |r| matches!(r.target,ChoiceTarget::Object(id) if self.zones.object(id).is_some()),
            )
            .map(|r| r.target)
            .collect::<Vec<_>>();
        let Some(group) = slot.group else {
            let Some(crate::choice::TargetConstraint::Total { values, max, .. }) =
                self.slot_constraint(slot, live.iter().copied(), x)
            else {
                return false;
            };
            return values.len() == live.len()
                && values.values().copied().map(i128::from).sum::<i128>() <= i128::from(max);
        };
        self.characteristic_groups(group, &live).iter().any(|g| {
            if slot.distinct_groups() {
                g.contains(&target) && g.len() == 1
            } else {
                g.contains(&target) && g.len() == live.len()
            }
        })
    }

    // CR-138. Cards in a graveyard are partitioned by owner. A copied
    // spell may retain a target that has already left, hence the LKI.
    pub(super) fn target_partitions(
        &self,
        slot: &TargetSlotAST,
        targets: &[ChoiceTarget],
    ) -> Vec<Vec<ChoiceTarget>> {
        use fineprint_dsl::ability::PreviousTarget;
        if let Some(group) = slot.group {
            return self.characteristic_groups(group, targets);
        }
        if let Some(
            link @ (PreviousTarget::OwnedBy
            | PreviousTarget::ControlledBy
            | PreviousTarget::SameController),
        ) = slot.previous
        {
            let mut groups = std::collections::BTreeMap::new();
            for &target in targets {
                let ChoiceTarget::Object(object) = target else {
                    continue;
                };
                let player = if link == PreviousTarget::OwnedBy {
                    self.zones
                        .object(object)
                        .map(|o| o.owner)
                        .or_else(|| self.lki(object).map(|o| o.owner))
                } else {
                    // CR 404.1. A card in a graveyard is in "that player's graveyard".
                    self.live_controller(object).or_else(|| {
                        let card = self.zones.object(object)?;
                        (link == PreviousTarget::SameController
                            && card.zone == ZoneId::Graveyard(card.owner))
                        .then_some(card.owner)
                    })
                };
                if let Some(p) = player {
                    let bucket = groups
                        .entry(p)
                        .or_insert_with(|| vec![ChoiceTarget::Player(p)]);
                    if !bucket.contains(&target) {
                        bucket.push(target);
                    }
                }
            }
            if link == PreviousTarget::SameController {
                // CR 601.2c. A permanent stands for its controller.
                let mut out = Vec::new();
                for id in self.permanents.ids() {
                    let of = self.live_controller(id).and_then(|p| groups.get(&p));
                    if let Some(group) = of {
                        let first = std::iter::once(ChoiceTarget::Object(id));
                        out.push(first.chain(group[1..].iter().copied()).collect());
                    }
                }
                out.extend(groups.into_values());
                return out;
            }
            return groups.into_values().collect();
        }
        if let Some(PreviousTarget::Related { test, different }) = slot.previous {
            return self.related_groups(test, different, targets);
        }
        if slot.per_seat() {
            return self.controller_groups(targets, None);
        }
        if slot.single_graveyard != Some(true) {
            return vec![];
        }
        let mut partitions = std::collections::BTreeMap::<_, Vec<_>>::new();
        for &target in targets {
            let ChoiceTarget::Object(id) = target else {
                continue;
            };
            let owner = self
                .zones
                .object(id)
                .map(|o| o.owner)
                .or_else(|| self.lki(id).map(|v| v.owner));
            partitions.entry(owner).or_default().push(target);
        }
        partitions.into_values().collect()
    }

    /// CR 601.2c. For each object or player that can be the earlier target, it and those of
    /// `targets` that go with it. An earlier target without any has no group.
    fn related_groups(
        &self,
        test: PreviousTest,
        different: bool,
        targets: &[ChoiceTarget],
    ) -> Vec<Vec<ChoiceTarget>> {
        let mut zones = vec![ZoneId::Battlefield, ZoneId::Stack, ZoneId::Exile];
        zones.extend(self.zones.players().into_iter().map(ZoneId::Graveyard));
        let mut firsts: Vec<_> = zones
            .into_iter()
            .flat_map(|zone| self.zones.contents(zone))
            .map(ChoiceTarget::Object)
            .collect();
        firsts.extend(self.zones.players().into_iter().map(ChoiceTarget::Player));
        let mut out = Vec::new();
        for first in firsts {
            let mut group = vec![first];
            group.extend(
                targets
                    .iter()
                    .copied()
                    .filter(|&t| self.goes_with(test, different, first, t)),
            );
            if group.len() > 1 {
                out.push(group);
            }
        }
        out
    }

    /// Whether `target` stands in the relation `test` to the earlier target `first`, which is seen
    /// as it last was if it is gone (CR 608.2h).
    fn goes_with(
        &self,
        test: PreviousTest,
        different: bool,
        first: ChoiceTarget,
        target: ChoiceTarget,
    ) -> bool {
        use fineprint_dsl::ability::{PreviousShare as S, TargetMetric as M};
        if different && first == target {
            return false;
        }
        let ChoiceTarget::Object(id) = target else {
            return false;
        };
        let first = match first {
            ChoiceTarget::Object(first) => first,
            ChoiceTarget::Player(p) => {
                return self.live_controller(id).is_some_and(|own| match test {
                    PreviousTest::SameController => own == p,
                    PreviousTest::OpponentControls => InterpEnv::opponents(self, p, own),
                    _ => false,
                });
            }
        };
        let view = |id| self.object(id).or_else(|| self.lki(id));
        let (Some(a), Some(b)) = (view(first), view(id)) else {
            return false;
        };
        let (c, d) = (&a.characteristics, &b.characteristics);
        match test {
            PreviousTest::Number(metric, cmp) => {
                let number = |o: &crate::interp::ObjectView| match metric {
                    M::ManaValue => Some(o.mana_value),
                    M::Power => o.power,
                    M::Toughness => o.toughness,
                };
                let (Some(earlier), Some(own)) = (number(&a), number(&b)) else {
                    return false;
                };
                interp::compare(cmp, own, earlier)
            }
            PreviousTest::Shares(what) => match what {
                S::CardType => c.card_types.iter().any(|t| d.card_types.contains(t)),
                S::ArtifactCreatureOrLand => ["Artifact", "Creature", "Land"]
                    .iter()
                    .any(|t| c.card_types.contains(*t) && d.card_types.contains(*t)),
                S::CreatureType | S::NoCreatureType => {
                    let common = c.subtypes.iter().any(|t| {
                        d.subtypes.contains(t) && self.vocabulary.is_subtype_of("Creature", t)
                    });
                    common == (what == S::CreatureType)
                }
                S::ArtifactOrCreature => ["Artifact", "Creature"]
                    .into_iter()
                    .any(|t| c.card_types.contains(t) && d.card_types.contains(t)),
                S::Color => c.colors.bits() & d.colors.bits() != 0,
                S::Name => c.names.iter().any(|n| d.names.contains(n)),
            },
            PreviousTest::AttachedTo => self.attached_to(id) == Some(Referent::Object(first)),
            PreviousTest::BlockedByIt => (self.play.block_pairs.iter())
                .any(|(attacker, blocker)| attacker.id == id && blocker.id == first),
            PreviousTest::SameController => {
                a.controller.is_some() && a.controller == self.live_controller(id)
            }
            PreviousTest::OpponentControls => (a.controller)
                .zip(self.live_controller(id))
                .is_some_and(|(p, own)| InterpEnv::opponents(self, p, own)),
        }
    }

    pub(super) fn controller_groups(
        &self,
        targets: &[ChoiceTarget],
        original: Option<&std::collections::BTreeMap<ObjectId, PlayerId>>,
    ) -> Vec<Vec<ChoiceTarget>> {
        let mut partitions = std::collections::BTreeMap::<_, Vec<_>>::new();
        for &target in targets {
            if let ChoiceTarget::Object(id) = target
                && let Some(player) = original
                    .and_then(|map| map.get(&id).copied())
                    .or_else(|| self.seat_of_target(id))
            {
                partitions.entry(player).or_default().push(target);
            }
        }
        partitions.into_values().collect()
    }

    // CR 115.9a-c. Target records retain every occurrence, including
    // illegal ones. Match only current player/object information. Don't call
    // target legality on the other stack entry or read last known values.
    fn stack_targets_match(
        &self,
        ctx: &EvalContext,
        entry: &StackEntry,
        test: &fineprint_dsl::ability::StackTargets,
    ) -> bool {
        use fineprint_dsl::ability::StackTargets;
        let targets = &entry.targets;
        let pred = match test {
            StackTargets::Source(test) => {
                // CR 113.7a, 608.2h. A stack entry retains the original
                // source identity if it is copied or the source leaves.
                return !matches!(entry.kind, EntryKind::Spell(_))
                    && entry
                        .source
                        .and_then(|id| self.object(id).or_else(|| self.lki(id)))
                        .is_some_and(|view| {
                            interp::eval_predicate_object(self, ctx, test, &view) == Ok(true)
                        });
            }
            StackTargets::Count(n) => return targets.len() as u64 == u64::from(*n),
            StackTargets::Only(pred) => {
                let Some(first) = targets.first() else {
                    return false;
                };
                if targets.iter().any(|r| r.target != first.target) {
                    return false;
                }
                pred
            }
            StackTargets::Matches(pred) => pred,
        };
        targets.iter().any(|r| match r.target {
            ChoiceTarget::Player(p) => {
                InterpEnv::players(self).contains(&p)
                    && interp::eval_predicate_player(self, ctx, pred, p) == Ok(true)
            }
            ChoiceTarget::Object(id) => self.object(id).is_some_and(|obj| {
                interp::eval_predicate_object(self, ctx, pred, &obj) == Ok(true)
            }),
        })
    }

    pub(super) fn raw_candidates(
        &self,
        ctx: &EvalContext,
        slot: &TargetSlotAST,
    ) -> Vec<ChoiceTarget> {
        // CR 115.1. A condition for the choice alone narrows the selector for as long as the slot
        // has it; the check on resolution takes it away first ([`checked_slot`]).
        let mut narrowed = None;
        if let (Some(also), ObjectSelectorAST::Filter(f)) = (&slot.only_as_chosen, &slot.selector) {
            let mut filter = f.clone();
            let both = filter.predicate.take().into_iter().map(|p| *p);
            let both = both.chain([also.clone()]).collect();
            filter.predicate = Some(Box::new(PredicateAST::And(both)));
            let mut slot = slot.clone();
            slot.selector = ObjectSelectorAST::Filter(filter);
            narrowed = Some(slot);
        }
        let slot = narrowed.as_ref().unwrap_or(slot);
        let mut named = None;
        if let Some(player) = slot.settled_chooser() {
            let player = Referent::Player(PlayerId::new(player));
            let ctx = named.insert(ctx.clone());
            ctx.bindings.insert("$chooser".into(), vec![player]);
        }
        let ctx = named.as_ref().unwrap_or(ctx);
        let mixed = super::event_clauses::mixed_scope(&slot.selector);
        if let Some(scope) = slot.stack_kind.or(mixed) {
            // CR 113.9, 115.5, 405.4. These are stack identities, not
            // the permanents that generated the abilities.
            use fineprint_dsl::ability::StackTargetKind as K;
            let ObjectSelectorAST::Filter(f) = &slot.selector else {
                return vec![];
            };
            let mut entries: Vec<_> = self
                .play
                .stack
                .iter()
                .filter(|entry| {
                    (Some(entry.id) != ctx.source || ctx.bindings.contains_key(FOR_A_COPY))
                        && self.stack_selector_admits(ctx, entry, f.predicate.as_deref())
                })
                .filter(|entry| {
                    slot.stack_targets
                        .as_ref()
                        .is_none_or(|test| self.stack_targets_match(ctx, entry, test))
                })
                .filter(|entry| match entry.kind {
                    EntryKind::Spell(_) => matches!(scope, K::Spell | K::SpellOrAbility),
                    EntryKind::Activated => {
                        matches!(scope, K::Activated | K::Ability | K::SpellOrAbility)
                    }
                    EntryKind::Triggered(_) => {
                        matches!(scope, K::Triggered | K::Ability | K::SpellOrAbility)
                    }
                })
                .map(|entry| ChoiceTarget::Object(entry.id))
                .collect();
            entries.sort_unstable();
            return entries;
        }
        let mut out = Vec::new();
        if let ObjectSelectorAST::Filter(f) = &slot.selector
            && f.zones.is_none()
            && let Some(pred) = &f.predicate
        {
            for p in self.players() {
                if interp::eval_predicate_player(self, ctx, pred, p) == Ok(true) {
                    out.push(ChoiceTarget::Player(p));
                }
            }
        }
        if let Ok(r) = interp::select_objects(self, ctx, &slot.selector) {
            for id in r.items {
                let Some(o) = self.zones.object(id) else {
                    continue;
                };
                // CR 115.5. A spell cannot be its own target.
                let itself = ctx.source == Some(id) && !ctx.bindings.contains_key(FOR_A_COPY);
                if (o.zone == ZoneId::Stack && itself)
                    || matches!(o.zone.kind(), ZoneKind::Library | ZoneKind::Hand)
                    || o.face_down && o.zone == ZoneId::Exile
                {
                    continue;
                }
                if let Some(test) = &slot.stack_targets
                    && !self
                        .play
                        .stack
                        .iter()
                        .any(|e| e.id == id && self.stack_targets_match(ctx, e, test))
                {
                    continue;
                }
                out.push(ChoiceTarget::Object(id));
            }
        }
        out
    }
    pub(super) fn candidates(&self, ctx: &EvalContext, slot: &TargetSlotAST) -> Vec<ChoiceTarget> {
        self.filtered_candidates(
            ctx,
            slot,
            CastKind::Ability {
                ability_id: String::new(),
            },
        )
    }

    /// The players of whom one chooses the targets of `slot` (CR 601.2c, 603.3d), in turn order.
    /// If the player isn't there any more, the controller chooses.
    pub(super) fn slot_players(&self, ctx: &EvalContext, slot: &TargetSlotAST) -> Vec<PlayerId> {
        let Some(chooser) = &slot.chooser else {
            return vec![ctx.controller];
        };
        let there = InterpEnv::players(self);
        let named = match slot.settled_chooser() {
            Some(player) => vec![PlayerId::new(player)],
            None => {
                let chooser = fineprint_dsl::expr::PlayerSelectorAST::Ref(chooser.clone());
                interp::resolve_players(self, ctx, &chooser)
                    .map(|found| found.items)
                    .unwrap_or_default()
            }
        };
        let found: Vec<_> = there.into_iter().filter(|p| named.contains(p)).collect();
        if found.is_empty() {
            vec![ctx.controller]
        } else {
            found
        }
    }

    /// As [`Self::slot_players`], or everybody while the earlier target that says who it is
    /// isn't chosen yet.
    fn possible_choosers(&self, ctx: &EvalContext, slot: &TargetSlotAST) -> Vec<PlayerId> {
        fn earlier(r: &ReferenceAST) -> Option<u32> {
            match r {
                ReferenceAST::Target { slot } => Some(*slot),
                ReferenceAST::ControllerOf { of } | ReferenceAST::OwnerOf { of } => earlier(of),
                _ => None,
            }
        }
        match slot.chooser.as_ref().and_then(earlier) {
            Some(n) if ctx.slot_targets(n as usize).next().is_none() => InterpEnv::players(self),
            _ => self.slot_players(ctx, slot),
        }
    }

    /// `ctx` with the targets chosen for the first of `slots`.
    pub(super) fn with_chosen_targets(
        &self,
        mut ctx: EvalContext,
        slots: &[TargetSlotAST],
        chosen: &[Vec<ChoiceTarget>],
    ) -> EvalContext {
        for (slot, targets) in slots.iter().zip(chosen) {
            for target in targets {
                let target = match *target {
                    ChoiceTarget::Player(p) => Referent::Player(p),
                    ChoiceTarget::Object(o) => Referent::Object(o),
                };
                ctx.add_target(slot.slot as usize, target);
            }
        }
        ctx
    }

    /// CR 601.2b-c, 702.33. Puts how often each announced cost will be paid in the place of
    /// `costPaid` in the number of targets of `slot`: the history of the spell isn't there yet.
    fn count_announced_costs(
        &self,
        req: &CastRequest,
        modes: &[u32],
        costs: &CostChoice,
        slot: &mut TargetSlotAST,
    ) {
        use fineprint_dsl::ability::XBound;
        if !matches!(req.kind, CastKind::Spell { .. })
            || !matches!(
                slot.x_bound,
                Some(XBound::UpToValue(_) | XBound::ExactValue(_))
            )
        {
            return;
        }
        let Ok(mut raw) = serde_json::to_value(&*slot) else {
            return;
        };
        let proposal = Proposal {
            modes: modes.to_vec(),
            costs: costs.clone(),
            ..Proposal::default()
        };
        let history =
            <Self as crate::casting::ActivateState>::base_history(self, req, req.object, &proposal);
        if let Some(bound) = raw.get_mut("xBound") {
            put_paid(bound, &|name| crate::keywords::paid_times(&history, name));
        }
        if let Ok(counted) = serde_json::from_value(raw) {
            *slot = counted;
        }
    }

    fn filtered_candidates(
        &self,
        ctx: &EvalContext,
        slot: &TargetSlotAST,
        kind: CastKind,
    ) -> Vec<ChoiceTarget> {
        if slot.chooser.is_some() && slot.settled_chooser().is_none() {
            // CR 601.2c. Whatever one of the players who might choose can choose.
            let mut out = Vec::new();
            for player in self.possible_choosers(ctx, slot) {
                let mut slot = slot.clone();
                slot.settle_chooser(player.get());
                let found = self.filtered_candidates(ctx, &slot, kind.clone());
                if found.len() >= self.slot_bounds(ctx, &slot).0 as usize {
                    out.extend(found);
                }
            }
            out.sort();
            out.dedup();
            return out;
        }
        let mut out = self.raw_candidates(ctx, slot);
        if slot.per_opponent == Some(true) {
            out.retain(|t| matches!(t, ChoiceTarget::Object(id)
                if self.seat_of_target(*id).is_some_and(|player| CastState::are_opponents(self, ctx.controller, player))));
        }
        out.retain(|&target| self.influence(ctx.controller, self.target_controller(target)));
        // CR 608.2b: use the same interpreted targeting rules at resolution
        // and during trigger placement as during spell announcement.
        if !out.is_empty()
            && let Some(source) = ctx.source
        {
            let req = CastRequest {
                caster: ctx.controller,
                object: source,
                kind,
            };
            if let Ok(rules) = self.live_rules()
                && !rules
                    .entries(fineprint_dsl::ability::RuleKind::TargetingRule)
                    .is_empty()
            {
                let mut snapshot = self.clone();
                snapshot.play.rules = rules;
                out.retain(|&target| targeting_allows(&snapshot, &req, source, target));
            }
        }
        out.sort();
        out.dedup();
        out
    }
    // CR 702.5a, 303.4a. Enchant restricts what an Aura spell can target.
    // Abilities of the same card have only their own target requirements.
    pub(super) fn spell_candidates(
        &self,
        ctx: &EvalContext,
        slot: &TargetSlotAST,
    ) -> Vec<ChoiceTarget> {
        let mut out = self.filtered_candidates(
            ctx,
            slot,
            CastKind::Spell {
                face_index: 0,
                cast_mode: "NORMAL".into(),
            },
        );
        if let Some(id) = ctx.source
            && self.permanents.get(id).is_none()
            && let Some(face) = self.face(id)
            && face.subtypes.iter().any(|s| s == "Aura")
        {
            let legal = self.enchant_candidates(ctx, face);
            out.retain(|v| legal.contains(v));
        }
        out
    }
    /// The value of X mode `mode` sees, or the script outside its modes: `x`, if a cost announces
    /// one then (CR 107.3a), or if only a cost for another way to cast the face has the {X}.
    pub(super) fn announced_x(
        &self,
        req: &CastRequest,
        modes: &[u32],
        x: Option<u64>,
    ) -> Option<u64> {
        let announces = |modes: &[u32]| self.announced_spec(req, modes).x_range.is_some();
        // A match never tries an X for a cast that announces none in any mode; only a trial does.
        let elsewhere = || self.cost_has_x(req) && !announces(&self.all_modes(req));
        x.filter(|_| announces(modes) || elsewhere())
    }

    /// CR 601.2c, 700.2a. What announcing `x` leaves to choose from.
    pub(super) fn announce_at(&self, req: &CastRequest, x: Option<u64>) -> Announce {
        let script = self.script(req);
        if matches!(&req.kind,CastKind::Spell{cast_mode,..} if cast_mode=="MUTATE")
            && script.slots.len() != 1
            || !script.supported()
        {
            return Announce::Unsupported;
        }
        // CR 702.96c replaces target with each, including when the set is empty.
        if matches!(&req.kind, CastKind::Spell { cast_mode, .. } if cast_mode == "OVERLOAD") {
            return Announce::Legal(self.all_modes(req));
        }
        let mut ctx = self.linked_context(req.caster, req.object);
        let spell = matches!(req.kind, CastKind::Spell { .. });
        let fill = |ctx: &EvalContext, slot: &TargetSlotAST, effect: &[Instruction]| {
            let candidates = self.script_candidates(ctx, slot, effect, spell);
            let (min, _) = self.slot_bounds(ctx, slot);
            if slot.per_seat() && min > 0 {
                let groups = self.controller_groups(&candidates, None).len();
                groups == self.seat_target_count(slot, req.caster, groups)
            } else if slot.group.is_some() && min > 0 {
                let groups = self.target_partitions(slot, &candidates);
                if slot.distinct_groups() {
                    groups.iter().filter(|g| !g.is_empty()).count() >= min as usize
                } else {
                    groups.iter().any(|g| g.len() >= min as usize)
                }
            } else if slot.single_graveyard == Some(true) && min > 1 {
                self.target_partitions(slot, &candidates)
                    .iter()
                    .any(|g| g.len() >= min as usize)
            } else {
                min as usize <= candidates.len()
            }
        };
        ctx.x = x.and_then(|x| i64::try_from(x).ok());
        // The card can be offered when at least one announcement is
        // legal. Affordability probes the exact active branch again.
        let routes = |ctx: &EvalContext, slots: &[TargetSlotAST], effect: &[Instruction]| {
            let mut allowed = [true, true];
            for (i, slot) in slots.iter().enumerate() {
                if slot.previous.is_some() {
                    let Some(anchor) = i.checked_sub(1).and_then(|j| slots.get(j)) else {
                        return [false, false];
                    };
                    let legal = self.script_candidates(ctx, slot, effect, spell);
                    let (min, max) = self.slot_bounds(ctx, slot);
                    let follower = crate::choice::TargetSlot {
                        min: u64::from(min),
                        max: u64::from(max),
                        previous: slot.previous,
                        groups: self.target_partitions(slot, &legal),
                        distinct_groups: false,
                        constraint: None,
                        legal,
                        current: vec![],
                    };
                    let start = crate::choice::TargetSlot::related_from(
                        |j| slots.get(j).and_then(|s| s.previous),
                        i,
                    );
                    let chain_fits = start + 1 >= i || {
                        // CR 115.3. Every slot of the chain needs its own target.
                        let mut chain: Vec<_> = slots[start..i]
                            .iter()
                            .map(|slot| crate::choice::TargetSlot {
                                min: u64::from(slot.min),
                                max: u64::from(slot.max),
                                previous: slot.previous,
                                groups: vec![],
                                distinct_groups: false,
                                constraint: None,
                                legal: self.script_candidates(ctx, slot, effect, spell),
                                current: vec![],
                            })
                            .collect();
                        chain.push(follower.clone());
                        crate::choice::TargetSlot::minimum_answer(&chain).is_some()
                    };
                    if !chain_fits
                        // CR 115.3. The slot before can stay empty in a longer chain.
                        || start + 1 >= i && !self
                            .script_candidates(ctx, anchor, effect, spell)
                            .into_iter()
                            .any(|a| {
                                follower.follows(Some(&[a]), &[])
                                    && follower
                                        .legal
                                        .iter()
                                        .filter(|&&t| follower.follows(Some(&[a]), &[t]))
                                        .take(min as usize)
                                        .count()
                                        >= min as usize
                            })
                    {
                        // CR 601.2b–c. A conditional follower only
                        // constrains the payment that calls for it.
                        if let Some(condition) = slot.if_cost {
                            allowed[usize::from(condition.requires_payment())] = false;
                            continue;
                        }
                        return [false, false];
                    }
                }
                if !fill(ctx, slot, effect) {
                    if let Some(condition) = slot.if_cost {
                        allowed[usize::from(condition.requires_payment())] = false;
                    } else {
                        return [false, false];
                    }
                }
            }
            allowed
        };
        let mut possible = routes(&ctx, &script.slots, &script.effect);
        // CR 702.148a. The way to cast it was chosen already, so only its targets matter.
        if self.target_cost(req) == Some(CLEAVE) {
            possible[usize::from(!cleaves(req))] = false;
        } else if !possible[0]
            && !self.target_cost(req).is_some_and(|keyword| {
                self.additional_rules(req)
                    .iter()
                    .any(|r| r.params.get("keyword").is_some_and(|n| n == keyword))
            })
        {
            possible[1] = false;
        }
        if !possible.contains(&true) {
            return Announce::NoTargets;
        }
        let Some(set) = script.modes else {
            return Announce::Legal(vec![]);
        };
        let legal: Vec<_> = (0u32..)
            .zip(&set.modes)
            .filter(|(i, m)| {
                if self.mode_used_up(req, *i) {
                    return false;
                }
                let mut ctx = ctx.clone();
                ctx.x = self
                    .announced_x(req, &[*i], x)
                    .and_then(|x| i64::try_from(x).ok());
                let mode = routes(&ctx, m.targets.as_deref().unwrap_or_default(), &m.effect);
                (mode[0] && possible[0]) || (mode[1] && possible[1])
            })
            .map(|(i, _)| i)
            .collect();
        let need = if set.repeats_allowed == Some(true) {
            set.min.min(1)
        } else {
            set.min
        };
        if legal.len() < need as usize {
            return Announce::NoTargets;
        }
        Announce::Legal(legal)
    }

    /// CR 700.2. Whether the ability of `req` chose `mode` before and can't choose it again.
    fn mode_used_up(&self, req: &CastRequest, mode: u32) -> bool {
        let CastKind::Ability { ability_id } = &req.kind else {
            return false;
        };
        !self.play.chosen_modes.is_empty()
            && (self.script(req).modes)
                .filter(|set| set.once_per.is_some())
                .is_some_and(|set| {
                    let key = self.mode_key(req.object, ability_id, Some(&set));
                    (self.play.chosen_modes).contains_key(&(req.object, key, mode))
                })
    }

    /// CR 700.2. Keeps the modes that the ability `id` on the stack was activated with, if they
    /// can't be chosen again.
    pub(super) fn note_chosen_modes(&mut self, req: &CastRequest, id: ObjectId) {
        let CastKind::Ability { ability_id } = &req.kind else {
            return;
        };
        let Some(set) = self.script(req).modes else {
            return;
        };
        let Some(period) = set.once_per else {
            return;
        };
        let key = self.mode_key(req.object, ability_id, Some(&set));
        let modes = self.play.proposals.get(&id).map(|p| p.modes.clone());
        for mode in modes.unwrap_or_default() {
            self.play.chosen_modes.insert(
                (req.object, key.clone(), mode),
                period == fineprint_dsl::ability::ModePeriod::Turn,
            );
        }
    }

    /// CR 107.3f. Whether the controller chooses, on announcement, an X that no cost has.
    pub(super) fn announces_undefined_x(&self, req: &CastRequest, modes: &[u32]) -> bool {
        self.needs_announced_x(req, modes) && self.cost_announcement(req, modes).x_range.is_none()
    }

    /// Whether some cost to cast the spell of `req` has an {X}, paid or not.
    fn cost_has_x(&self, req: &CastRequest) -> bool {
        self.request_face(req)
            .is_some_and(super::undefined_x_limits::casting_cost_has_x)
    }

    /// Whether the announced targets or division need an X that no cost to cast the spell has.
    pub(super) fn needs_announced_x(&self, req: &CastRequest, modes: &[u32]) -> bool {
        if face_down_cast(req).is_some() {
            return false;
        }
        // CR 702.96c. An overloaded spell has no targets.
        if matches!(&req.kind, CastKind::Spell { cast_mode, .. } if cast_mode == "OVERLOAD") {
            return false;
        }
        let script = self.script(req);
        let effect = script.effect.clone();
        script.select(modes).announces_x()
            && match &req.kind {
                // CR 107.3f. An {X} in a cost that isn't paid leaves nothing to choose either.
                CastKind::Spell { .. } => !self.cost_has_x(req),
                CastKind::Ability { .. } => self.chooses_x(req.object, &effect),
            }
    }

    fn all_modes(&self, req: &CastRequest) -> Vec<u32> {
        let modes = self.script(req).modes.map_or(0, |set| set.modes.len());
        (0u32..).take(modes).collect()
    }

    /// CR 601.2b, 601.2c, 107.3a. Whether some X that `req` can announce lets `legal` succeed
    /// and `pay`, given that X and the modes that are legal then (any at first). A range of more than
    /// [`PROBE_BUDGET`] values is not searched (CR-014): the announcement then decides.
    fn offered(
        &self,
        req: &CastRequest,
        pay: impl Fn(u64, Option<&[u32]>) -> bool,
        legal: impl Fn(Option<u64>) -> Announce,
    ) -> bool {
        if !self.cast_window_open(req) {
            return false;
        }
        let law = self.x_law(req);
        if law.max.is_some_and(|most| most < law.min) {
            return false;
        }
        let depends = self.script(req).targets_use_x();
        let unannounced = match legal(None) {
            Announce::Unsupported => return false,
            // Most payments are cheapest at zero. A required card with
            // mana value X may exist only at a strictly positive value.
            Announce::Legal(_) if !depends => {
                return pay(law.min, None)
                    || self
                        .card_price_values(req, &self.all_modes(req))
                        .into_iter()
                        .filter(|x| *x >= law.min && law.max.is_none_or(|most| *x <= most))
                        .any(|x| pay(x, None));
            }
            found => matches!(found, Announce::Legal(_)),
        };
        let every = self.all_modes(req);
        let Some((lo, hi)) = self.announced_spec(req, &every).x_range else {
            // CR 107.3j. An X that is neither announced nor chosen is 0.
            return unannounced && pay(0, None);
        };
        let free = self.announces_undefined_x(req, &every);
        if hi.saturating_sub(lo) >= PROBE_BUDGET as u64 {
            return pay(lo, None)
                || self.card_price_values(req, &every).into_iter().any(|x| {
                    x <= hi
                        && matches!(legal(Some(x)), Announce::Legal(modes) if pay(x,Some(&modes)))
                });
        }
        let mut checked = false;
        let mut refused: Option<Vec<u32>> = None;
        for x in (lo..=hi).filter(|x| law.values.is_empty() || law.values.contains(x)) {
            let Announce::Legal(modes) = legal(Some(x)) else {
                continue;
            };
            // An X that no cost has does not change what is paid.
            if free && refused.as_ref() == Some(&modes) {
                continue;
            }
            if pay(x, Some(&modes)) {
                return true;
            }
            if !checked && !pay(lo, None) && self.card_price_values(req, &every).is_empty() {
                return false;
            }
            checked = true;
            refused = Some(modes);
        }
        false
    }

    #[cfg(test)]
    pub(super) fn can_announce(&self, req: &CastRequest) -> bool {
        self.offered(req, |_, _| true, |x| self.announce_at(req, x))
    }

    /// CR 601.3, 601.2b. Whether the spell `req` casts, with this face, has an announcement that
    /// is legal and payable.
    pub(super) fn castable(&self, req: &CastRequest, f: &CardFaceDSL) -> bool {
        self.spell_offered(req, f, true)
    }

    /// As [`World::spell_supported`], for a cast without paying the mana cost (CR 107.3b).
    pub(super) fn free_spell_supported(
        &self,
        p: PlayerId,
        object: ObjectId,
        f: &CardFaceDSL,
    ) -> bool {
        let mut req = self.face_request(p, object, f);
        if let CastKind::Spell { cast_mode, .. } = &mut req.kind {
            *cast_mode = "CASCADE".into();
        }
        self.spell_offered(&req, f, false)
    }

    pub(super) fn spell_supported(&self, p: PlayerId, object: ObjectId, f: &CardFaceDSL) -> bool {
        self.spell_offered(&self.face_request(p, object, f), f, false)
    }

    fn spell_offered(&self, req: &CastRequest, f: &CardFaceDSL, pay: bool) -> bool {
        self.offered_with_payment(req, f, pay, None)
    }
    pub(super) fn offered_with_payment(
        &self,
        req: &CastRequest,
        f: &CardFaceDSL,
        pay: bool,
        payment: Option<&str>,
    ) -> bool {
        // These modes change what the spell says; the others only what it costs.
        let own = matches!(&req.kind, CastKind::Spell { cast_mode, .. } if matches!(
            cast_mode.as_str(),
            "OVERLOAD" | "BESTOW" | "MUTATE" | "MORPH" | "DISGUISE" | "AWAKEN" | CLEAVE
        ));
        let payable = |x: u64, modes: Option<&[u32]>| {
            !pay || self.affordable_with_payment(req, x, modes, payment)
        };
        if own {
            return self.offered(req, payable, |x| self.announce_at(req, x));
        }
        self.offered(req, payable, |x| {
            self.spell_announce_at(req.caster, req.object, f, x)
        })
    }

    /// The ordinary cast of this face of `object`.
    fn face_request(&self, p: PlayerId, object: ObjectId, f: &CardFaceDSL) -> CastRequest {
        let face_index = u32::from(matches!(
            f.face_kind,
            fineprint_dsl::card::FaceKind::Back
                | fineprint_dsl::card::FaceKind::Prototype
                | fineprint_dsl::card::FaceKind::PrepareSpell
                | fineprint_dsl::card::FaceKind::Adventure
                | fineprint_dsl::card::FaceKind::Omen
                | fineprint_dsl::card::FaceKind::RightHalf
        ));
        // CR 712.8a. Only a transformed cast offers the back of a nonmodal card.
        let back = f.face_kind == fineprint_dsl::card::FaceKind::Back
            && self.nonmodal_back(object).is_some();
        let cast_mode = if back {
            super::play::TRANSFORMED
        } else {
            "NORMAL"
        };
        CastRequest {
            caster: p,
            object,
            kind: CastKind::Spell {
                face_index,
                cast_mode: cast_mode.into(),
            },
        }
    }

    /// As [`World::announce_at`], for an ordinary cast of this face of `object`.
    pub(super) fn spell_announce_at(
        &self,
        p: PlayerId,
        object: ObjectId,
        f: &CardFaceDSL,
        x: Option<u64>,
    ) -> Announce {
        let req = self.face_request(p, object, f);
        if !f.subtypes.iter().any(|s| s == "Aura") {
            return self.announce_at(&req, x);
        }
        // Aura entry is performed by the permanent resolver. Accept only
        // an unambiguous attachment of the source to one required target.
        let script = self.script(&req);
        let [slot] = script.slots.as_slice() else {
            return Announce::Unsupported;
        };
        let attachment = match script.effect.as_slice() {
            [] => true,
            [
                Instruction::Attach {
                    objects: ObjectSelectorAST::Ref(ReferenceAST::SelfRef),
                    to: ObjectSelectorAST::Ref(ReferenceAST::Target { slot: index }),
                },
            ] => *index == slot.slot,
            _ => false,
        };
        if !has_type(f, "Enchantment")
            || has_type(f, "Creature")
            || !attachment
            || Self::enchant_slots(f).is_none()
            || slot.min != 1
            || slot.max != 1
            || script.modes.is_some()
        {
            return Announce::Unsupported;
        }
        let mut ctx = context(p, object);
        ctx.x = x.and_then(|x| i64::try_from(x).ok());
        if self.spell_candidates(&ctx, slot).is_empty() {
            return Announce::NoTargets;
        }
        Announce::Legal(vec![])
    }
    /// CR 602.2b. Whether the activation `req` of `a` has an announcement that is legal and
    /// payable.
    pub(super) fn activatable(&self, req: &CastRequest) -> bool {
        self.offered(
            req,
            |x, modes| self.affordable_with(req, x, modes),
            |x| self.announce_at(req, x),
        )
    }
    pub(super) fn finish_entry(
        &mut self,
        req: &CastRequest,
        id: ObjectId,
        proposal: &Proposal,
    ) -> Result<(), Interrupt> {
        self.check_action()?;
        let awaken = self
            .play
            .awaken
            .get(&id)
            .cloned()
            .or_else(|| self.awaken_instance(req, proposal.costs.alternative));
        let script = self.script_with(req, awaken.as_deref());
        let mut script = script.select(&proposal.modes);
        self.splice_onto(&mut script, req, &proposal.costs, Some(id));
        for (slot, player) in self.play.target_choosers.remove(&id).unwrap_or_default() {
            if let Some(slot) = script.slots.get_mut(slot as usize) {
                slot.settle_chooser(player.get());
            }
        }
        if let CastKind::Spell { cast_mode, .. } = &req.kind
            && matches!(cast_mode.as_str(), "OVERLOAD" | "BESTOW" | "CLEAVE")
        {
            self.cost_layer(id, req.caster, cast_mode)?;
            if cast_mode == "OVERLOAD" {
                script.effect =
                    crate::layers::overload::instructions(&script.effect, &script.slots)
                        .map_err(broken)?;
                script.slots.clear();
            }
        }
        // CR 702.174j. A promised gift is the first instruction on the same spell.
        if let Some(crate::memory::ChoiceValue::Player(player)) =
            self.memories.get(id).and_then(|m| m.choice("gift"))
            && let Some(face) = self.request_face(req)
            && (has_type(face, "Instant") || has_type(face, "Sorcery"))
        {
            for a in &face.abilities {
                if let AbilityAST::Keyword(k) = a
                    && k.keyword == "GIFT"
                {
                    // Gift has no short form.
                    #[allow(clippy::disallowed_methods)]
                    let args = crate::keywords::KeywordArgs::new(k);
                    let kind = args
                        .raw("kind")
                        .and_then(|v| v.as_str())
                        .ok_or_else(|| broken("gift kind"))?;
                    let mut effect = crate::keywords::gift_effect(&args, kind).map_err(broken)?;
                    if let Instruction::NativeEffect(n) = &mut effect {
                        n.params
                            .insert("player".into(), serde_json::Value::from(player.get()));
                    }
                    script.effect.insert(0, effect);
                }
            }
        }
        if let Some(h) = self.memories.get(id).and_then(|m| m.spell_history())
            && let Some(entry) = self.play.stack.iter_mut().find(|e| e.id == id)
            && let EntryKind::Spell(facts) = &mut entry.kind
        {
            facts.buyback_paid = crate::keywords::was_cast_with(h, "buyback");
            facts.exile_instead = if crate::keywords::was_cast_with(h, "flashback") {
                Some(ExileInstead::Flashback)
            } else if crate::keywords::was_cast_with(h, "harmonize") {
                Some(ExileInstead::Harmonize)
            } else {
                None
            };
        }
        // CR 707.10. Freeze inactive positions in the stack's script,
        // so copies and retargeting cannot reopen an unannounced target.
        if let Some(keyword) = script
            .slots
            .iter()
            .find_map(|s| s.if_cost.map(|c| c.keyword()))
        {
            let selected = self
                .memories
                .get(id)
                .and_then(|m| m.spell_history())
                .map_or_else(
                    || self.announces_cost(req, &proposal.modes, &proposal.costs, keyword),
                    |h| crate::keywords::was_cast_with(h, &keyword.to_ascii_lowercase()),
                );
            script.freeze_optional_targets(selected);
        }
        let zero = self.play.proposals.get(&id).and_then(|p| p.costs.x);
        let mut announced = proposal.clone();
        announced.costs.x = announced.costs.x.or(zero);
        self.play.proposals.insert(id, announced);
        self.bind(id, script, &proposal.targets)?;
        self.finish_splice(req.caster, id)?;
        if !proposal.modes.is_empty() {
            self.face_dilemma(req.caster)?;
        }
        self.announced_targets(req.caster, id, &proposal.targets)
    }
    pub(super) fn bind(
        &mut self,
        id: ObjectId,
        script: Script,
        targets: &[Vec<ChoiceTarget>],
    ) -> Result<(), Interrupt> {
        let entry = self
            .play
            .stack
            .iter_mut()
            .find(|e| e.id == id)
            .ok_or_else(|| failure("stack entry missing".into()))?;
        entry.instructions = script.effect;
        entry.targets = script
            .slots
            .iter()
            .zip(targets)
            .flat_map(|(s, ts)| {
                ts.iter().map(move |&target| TargetRecord {
                    slot: s.slot,
                    target,
                })
            })
            .collect();
        self.remember_target_controllers(id, &script.slots, targets);
        self.play.slots.insert(id, script.slots);
        Ok(())
    }
    // CR 708.2. The zone record is hidden before any player can observe
    // the cast. The same layer supplies the spell's public characteristics.
    fn face_down_stack_entry(
        &mut self,
        req: &CastRequest,
        profile: &str,
    ) -> Result<ObjectId, Interrupt> {
        let card = self
            .zones
            .object(req.object)
            .ok_or_else(|| failure("missing spell".into()))?
            .card;
        let before = self.clone();
        self.with_context(|ctx| {
            ctx.execute(GameEvent::ZoneChange {
                object: req.object,
                request: MoveRequest {
                    controller: Some(req.caster),
                    face_down: true,
                    ..MoveRequest::new(ZoneKind::Stack)
                },
                cause: ZoneChangeCause::Other,
            })
        })
        .map_err(|e| failure(e.to_string()))?;
        let id = self
            .zones
            .object_of_card(card)
            .ok_or_else(|| failure("missing face-down spell".into()))?;
        let timestamp = self
            .game
            .stamp_object(id, crate::layers::StampReason::EntersZone)
            .map_err(|e| failure(e.to_string()))?;
        let values = if profile == "DISGUISE" {
            crate::layouts::FaceDownProfile::with_ward_2()
        } else {
            crate::layouts::FaceDownProfile::default_2_2()
        };
        let layer = crate::layers::face_down_effect(
            &values,
            None,
            req.caster,
            crate::layers::EffectOrigin::Resolved,
            timestamp,
            id,
        );
        let effect = self
            .game
            .register_effect(layer, None)
            .map_err(|e| failure(e.to_string()))?;
        self.play.cost_layers.insert(id, (profile.into(), effect));
        self.observe_batches(&before)?;
        Ok(id)
    }

    fn create_entry(&mut self, req: &CastRequest) -> Result<ObjectId, Interrupt> {
        if matches!(req.kind, CastKind::Spell { .. })
            && let Some(o) = self.zones.object(req.object)
            && o.zone == ZoneId::Command
            && self.can_cast_command(req.object, req.caster)
        {
            self.play.command.announcing.insert(req.object, o.card);
        }
        let owner = self
            .zones
            .object(req.object)
            .ok_or_else(|| failure("unknown source".into()))?
            .owner;
        let (id, source, kind) = match req.kind {
            CastKind::Spell { face_index, .. } => {
                let face = self
                    .request_face(req)
                    .ok_or_else(|| failure("unknown spell".into()))?;
                let mut facts = spell_facts(face);
                facts.adventure = face.face_kind == fineprint_dsl::card::FaceKind::Adventure;
                facts.omen = face.face_kind == fineprint_dsl::card::FaceKind::Omen;
                if matches!(&req.kind,CastKind::Spell{cast_mode,..} if cast_mode=="BESTOW") {
                    facts.permanent = Some(PermanentSpellKind::BestowedAura);
                }
                if matches!(&req.kind,CastKind::Spell{cast_mode,..} if cast_mode=="MUTATE") {
                    facts.permanent = Some(PermanentSpellKind::Mutating);
                }
                if face_index == 1 {
                    self.play.play_back = Some(req.object);
                }
                let id = if let Some(profile) = face_down_cast(req) {
                    facts = SpellFacts::permanent(PermanentSpellKind::Plain);
                    self.face_down_stack_entry(req, profile)?
                } else {
                    self.move_card(
                        req.object,
                        ZoneKind::Stack,
                        Some(req.caster),
                        ZoneChangeCause::Other,
                    )?
                };
                if let Some(card) = self.play.command.announcing.get(&req.object).copied() {
                    self.play.command.on_stack.insert(id, (req.object, card));
                }
                (id, id, EntryKind::Spell(facts))
            }
            CastKind::Ability { .. } => {
                // CR 602.2a. Reveal within the activation checkpoint, before
                // costs can move the source. Cancellation restores knowledge.
                if self
                    .zones
                    .object(req.object)
                    .is_some_and(|o| o.zone == ZoneId::Hand(req.caster))
                {
                    self.show_action_object(req.object)?;
                }
                (
                    self.ids.issue().map_err(|e| failure(e.to_string()))?,
                    req.object,
                    EntryKind::Activated,
                )
            }
        };
        self.activation_payment(req, id)?;
        // CR 702.65a, 707.10. Record the keyword at announcement.
        // It can be lost before resolution. Stack copies retain the mark.
        if let CastKind::Ability { ability_id } = &req.kind
            && self.is_keyword_activation(source, ability_id, "AURA_SWAP")
        {
            self.memories
                .get_mut_or_default(id)
                .set_choice("activation.auraSwap", crate::memory::ChoiceValue::Number(1));
        }
        // CR 702.29a. A draw can be replaced because a cycling ability causes it.
        if let CastKind::Ability { ability_id } = &req.kind
            && self.is_keyword_activation(source, ability_id, "CYCLING")
            && self.uses_turn_fact(super::replacement::CYCLING_OF)
        {
            self.memories.get_mut_or_default(id).set_choice(
                super::cycling::BY_CYCLING,
                crate::memory::ChoiceValue::Number(1),
            );
        }
        // CR 702.6e, 602.2a. The as-though exception belongs to the equip ability that is
        // activated, printed or granted, and stays with it on the stack.
        if let CastKind::Ability { ability_id } = &req.kind
            && self.equips_luminary(source, ability_id)
        {
            self.play.equip_luminaries.insert(id);
        }
        self.play
            .flip_snapshot
            .insert(id, self.play.flips.get(&source).copied().unwrap_or(0));
        self.play.stack.push(StackEntry {
            id,
            controller: req.caster,
            owner,
            source: Some(source),
            kind,
            targets: vec![],
            has_intervening_if: false,
            instructions: vec![],
        });
        // CR 107.3j. Decided while the source is still there. Payments can remove it.
        if matches!(req.kind, CastKind::Ability { .. }) {
            let script = self.script(req);
            if (super::undefined_x::uses_x(&script.effect)
                || super::undefined_x::uses_x(&script.modes))
                && !self.chooses_x(source, &script.effect)
            {
                self.play.proposals.entry(id).or_default().costs.x = Some(0);
            }
        }
        Ok(id)
    }

    // CR 702.96c, 702.103b, 702.176a. Keep these effects in the common layer
    // pipeline so later modifications and inspection see the same characteristics.
    pub(super) fn cost_layer(
        &mut self,
        id: ObjectId,
        controller: PlayerId,
        mode: &str,
    ) -> Result<(), Interrupt> {
        use crate::layers::{Affected, ContinuousEffect, EffectOrigin, LayerModification};
        use fineprint_dsl::ability::Layer;
        let base = Board::of(self)
            .base(id)
            .ok_or_else(|| failure("missing cost effect source".into()))?
            .characteristics;
        let (layer, modification) = match mode {
            "CLEAVE" => (
                Layer::L3,
                LayerModification::SetText(
                    crate::layers::statics::cleaved_text(&base.rules_text).map_err(broken)?,
                ),
            ),
            "OVERLOAD" => (
                Layer::L3,
                LayerModification::SetText(crate::layers::overload::text(&base.rules_text)),
            ),
            "IMPENDING" | "BESTOW" | "RECONFIGURE" => {
                let mut types = base.card_types;
                types.remove("Creature");
                let subtypes = if mode == "BESTOW" {
                    types.insert("Enchantment".into());
                    Some(["Aura".into()].into())
                } else {
                    None
                };
                (
                    Layer::L4,
                    LayerModification::SetTypes {
                        supertypes: None,
                        card_types: Some(types),
                        subtypes,
                    },
                )
            }
            _ => return Err(broken("unsupported cost effect")),
        };
        if self.game.timestamps().object_timestamp(id).is_none() {
            self.game
                .stamp_object(id, crate::layers::StampReason::EntersZone)
                .map_err(|e| failure(e.to_string()))?;
        }
        let timestamp = self
            .game
            .timestamps()
            .object_timestamp(id)
            .ok_or_else(|| failure("unstamped spell".into()))?;
        let effect = self
            .game
            .register_effect(
                ContinuousEffect {
                    source: Some(id),
                    controller,
                    timestamp,
                    layer,
                    is_cda: false,
                    origin: EffectOrigin::Resolved,
                    affected: Affected::Objects([id].into()),
                    modification,
                },
                None,
            )
            .map_err(broken)?;
        self.play.cost_layers.insert(id, (mode.into(), effect));
        Ok(())
    }
    pub(super) fn expire_cost_layers(&mut self) {
        self.expire_encoded();
        let mut expired = vec![];
        for (&id, (cast_mode, effect)) in &self.play.cost_layers {
            if self.zones.object(id).is_none()
                || matches!(cast_mode.as_str(), "BESTOW" | "RECONFIGURE")
                    && self
                        .permanents
                        .get(id)
                        .is_some_and(|p| p.attached_to().is_none())
                || cast_mode == "IMPENDING" && self.events.markers().counter(id, "time") == 0
            {
                self.game.remove_effect(*effect);
                expired.push(id);
            }
        }
        for id in expired {
            self.play.cost_layers.remove(&id);
        }
    }
    // CR 608.3c, CR 608.3f. The first observer of a successful entry
    // must see the Aura already attached and a spell copy already a token.
    fn resolve_permanent_entry(
        &mut self,
        entry: &StackEntry,
        controller: PlayerId,
        mode: EntryMode,
    ) -> Result<ObjectId, Interrupt> {
        let id = entry.id;
        // CR 608.3f, 707.12. The spell that a copy of a card became is a copy too.
        let markers = self.events.markers();
        let copied = self
            .zones
            .object(id)
            .is_some_and(|o| markers.is_card_copy(o.card) && !markers.is_prepare_spell(o.card));
        let mode = EntryMode {
            as_token: mode.as_token || copied,
            ..mode
        };
        let profile = self
            .play
            .cost_layers
            .get(&id)
            .map(|(profile, _)| profile.clone())
            .filter(|profile| face_down_mode(profile));
        let sneak = self.play.sneak.get(&id).copied().flatten();
        // CR 712.10, 702.146b. The permanent enters with the face that was up on the stack.
        let back = self.play.back_faces.contains(&id) && self.nonmodal_back(id).is_some();
        if sneak.is_none() && profile.is_none() && mode.attach_to.is_none() && !mode.as_token {
            let enter = |w: &mut World| {
                w.move_card(
                    id,
                    ZoneKind::Battlefield,
                    Some(controller),
                    ZoneChangeCause::Other,
                )
            };
            if !back {
                return enter(self);
            }
            let before = self.clone();
            return self.assemble_entry(&before, |w| {
                let new = enter(w)?;
                if w.permanents.get(new).is_some() {
                    w.show_back(new)?;
                }
                Ok(new)
            });
        }
        let before = self.clone();
        let card = self
            .zones
            .object(id)
            .ok_or_else(|| failure("missing permanent spell".into()))?
            .card;
        self.with_context(|ctx| {
            ctx.execute(GameEvent::ZoneChange {
                object: id,
                request: MoveRequest {
                    controller: Some(controller),
                    face_down: profile.is_some(),
                    ..MoveRequest::new(ZoneKind::Battlefield)
                },
                cause: ZoneChangeCause::Other,
            })
        })
        .map_err(|e| failure(e.to_string()))?;
        let new = self
            .zones
            .object_of_card(card)
            .ok_or_else(|| failure("missing permanent".into()))?;
        if self.permanents.get(new).is_some() {
            if back {
                self.show_back(new)?;
            }
            if let Some(target) = sneak {
                // CR 614.12. The entry plan handles orientation separately.
                crate::combat::AttackState::set_attacking(self, new, target);
            }
            if let Some(profile) = profile {
                crate::effects::StateHost::set_face_down_profile(self, new, &profile)?;
            }
            if mode.as_token {
                let markers = self.events.markers_mut();
                markers.mark_spell_copy(card);
                markers.resolve_permanent_copy(card);
            }
            if let Some(target) = mode.attach_to {
                let target = match target {
                    ChoiceTarget::Object(o) => self.object_host(o),
                    ChoiceTarget::Player(p) => AttachTarget::Player(p),
                };
                self.attach_entrant(new, target)?;
                if matches!(
                    entry.kind,
                    EntryKind::Spell(SpellFacts {
                        permanent: Some(PermanentSpellKind::BestowedAura),
                        ..
                    })
                ) {
                    self.cost_layer(new, controller, "BESTOW")?;
                }
            }
        }
        self.observe_batches(&before)?;
        Ok(new)
    }

    pub(super) fn attach_entrant(
        &mut self,
        attachment: ObjectId,
        target: AttachTarget,
    ) -> Result<(), Interrupt> {
        self.with_context(|ctx| ctx.execute(GameEvent::Attach { attachment, target }))
            .map_err(|e| failure(e.to_string()))?;
        Ok(())
    }

    pub(super) fn pop_entry(&mut self, id: ObjectId) {
        self.play.cleanup_spells.remove(&id);
        self.play.stack_grave_exile.remove(&id);
        self.play.stack_grave_library.remove(&id);
        self.play.stack_enters_tapped.remove(&id);
        self.play.sneak.remove(&id);
        self.play.awaken.remove(&id);
        self.play.links.entry_left(id);
        self.end_stack_reveal(id);
        if let Some(e) = self.play.stack.iter().find(|e| e.id == id)
            && let EntryKind::Triggered(t) = &e.kind
        {
            // CR 603.8, 113.2c. The copy that triggered can trigger again, whatever copies the
            // source has now. A copy of the triggered ability itself has no key.
            if let Some(source) = t.source
                && let Some(key) = self.play.state_keys.remove(&id)
            {
                self.release_state_trigger(source, &key);
            }
        }
        self.play.stack.retain(|e| e.id != id);
        if !self.play.hooks.storm.is_empty() {
            let mut storm = std::mem::take(&mut self.play.hooks.storm);
            storm.retain(|&spell, _| self.has_copy_trigger(spell) || self.copied_later(spell));
            self.play.hooks.storm = storm;
        }
        self.play.slots.remove(&id);
        self.play.target_controllers.remove(&id);
        self.play.target_choosers.remove(&id);
        self.play.trigger_modes.remove(&id);
        self.play.announced.remove(&id);
        self.play.flip_snapshot.remove(&id);
        self.play.proposals.remove(&id);
    }
}

/// Whether the number of targets of `slot` is a value about the targets of an earlier slot.
fn counts_targets(slot: &TargetSlotAST) -> bool {
    use fineprint_dsl::ability::XBound;
    slot.chooser.is_none()
        && slot.slot > 0
        && matches!(&slot.x_bound, Some(XBound::UpToValue(value))
            if serde_json::to_string(value).is_ok_and(|raw| raw.contains("\"ref\":\"TARGET\"")))
}

impl CastState for World {
    fn rule_set(&self) -> &RuleSet {
        &self.play.rules
    }
    fn are_opponents(&self, a: PlayerId, b: PlayerId) -> bool {
        !crate::format::paired::allied(&self.game, a, b)
    }
    fn target_controller(&self, t: ChoiceTarget) -> PlayerId {
        match t {
            ChoiceTarget::Player(p) => p,
            ChoiceTarget::Object(o) => self
                .object(o)
                .map(|v| v.controller.unwrap_or(v.owner))
                .or_else(|| {
                    self.play
                        .stack
                        .iter()
                        .find(|e| e.id == o)
                        .map(|e| e.controller)
                })
                .unwrap_or(PlayerId::new(0)),
        }
    }
    fn mode_spec(&self, req: &CastRequest) -> Option<ModeSpec> {
        let set = self.script(req).modes?;
        let mode_costs = if set.modes.iter().any(|m| m.cost.is_some()) {
            set.modes
                .iter()
                .map(|m| super::symbols::mode_label(m.cost.as_deref().unwrap_or_default()))
                .collect()
        } else {
            vec![]
        };
        let (mut min, mut max) = (set.min, set.max);
        for rule in self.additional_rules(req) {
            if let Some(count) = rule.params.get("chooseModes").and_then(|v| v.as_u64())
                && let Ok(n) = u32::try_from(count)
            {
                min = n;
                max = n;
            }
        }
        Some(ModeSpec {
            labels: set.modes.into_iter().map(|m| m.id).collect(),
            min,
            max,
            repeats_allowed: set.repeats_allowed == Some(true),
            mode_costs,
        })
    }
    fn x_values(&self, req: &CastRequest) -> Vec<u64> {
        let values = self.x_law(req).values;
        if !values.is_empty() {
            return values;
        }
        // A price by mana value with gaps is not a range: its values are listed.
        let priced = self.priced_x(req, &self.all_modes(req), &self.keyword_cost_spec(req));
        let priced = priced.unwrap_or_default();
        match (priced.first(), priced.last()) {
            (Some(&least), Some(&most)) if most - least >= priced.len() as u64 => {
                priced.into_iter().collect()
            }
            _ => vec![],
        }
    }
    fn mode_spent(&self, req: &CastRequest, mode: u32) -> bool {
        self.mode_used_up(req, mode)
    }
    fn cost_spec(&self, req: &CastRequest, modes: &[u32]) -> CostSpec {
        self.announced_spec(req, modes)
    }
    fn mode_chooser(
        &mut self,
        ctx: &mut ChoiceContext<'_>,
        req: &CastRequest,
        stack_object: ObjectId,
    ) -> Result<PlayerId, Interrupt> {
        self.pick_mode_chooser(ctx, req, stack_object)
    }
    fn choose_cost_objects(
        &mut self,
        ctx: &mut ChoiceContext<'_>,
        req: &CastRequest,
        stack_object: ObjectId,
        costs: &CostChoice,
    ) -> Result<(), Interrupt> {
        self.offer_free_spending(ctx, req, stack_object, costs)?;
        self.announce_sacrifices(ctx, req, stack_object, costs)
    }
    fn cost_objects_missing(&self, stack_object: ObjectId) -> bool {
        self.play
            .announced_sacrifices
            .get(&stack_object)
            .is_some_and(Vec::is_empty)
    }
    fn paid_x(&self, req: &CastRequest, modes: &[u32], costs: &CostChoice) -> Option<u64> {
        let x = costs.x.filter(|x| *x > 0)?;
        let mut nodes = self.cost_nodes(req, costs.alternative);
        nodes.extend(self.extra_nodes(req, modes, costs));
        let paid =
            super::symbols::has_x(&nodes) || self.cost_announcement(req, modes).x_range.is_none();
        Some(if paid { x } else { 0 })
    }
    fn symbol_slots(
        &self,
        req: &CastRequest,
        modes: &[u32],
        costs: &CostChoice,
    ) -> Vec<Vec<String>> {
        let mut nodes = self.cost_nodes(req, costs.alternative);
        let split = self.x_split_slot(req, &nodes);
        nodes.extend(self.extra_nodes(req, modes, costs));
        let mut slots: Vec<_> = split.into_iter().collect();
        slots.extend(super::symbols::labels(&nodes, false));
        slots
    }
    fn target_slots(
        &self,
        req: &CastRequest,
        modes: &[u32],
        costs: &CostChoice,
    ) -> Vec<TargetSlotSpec> {
        self.slot_specs(req, modes, costs, None)
    }
    fn draws_targets(&self, req: &CastRequest) -> bool {
        matches!(req.kind, CastKind::Ability { .. })
            && (self.script(req).slots.iter()).any(|s| s.random == Some(true))
    }
    fn draw_below(&mut self, n: u64) -> u64 {
        crate::effects::EffectHost::random_below(self, n)
    }
    fn slot_chosen_by(
        &self,
        req: &CastRequest,
        modes: &[u32],
        costs: &CostChoice,
        slot: usize,
        (chooser, chosen): (PlayerId, &[Vec<ChoiceTarget>]),
    ) -> TargetSlotSpec {
        self.slot_specs(req, modes, costs, Some((slot, chooser, chosen)))
            .swap_remove(slot)
    }
    fn slot_choosers(
        &self,
        req: &CastRequest,
        modes: &[u32],
        costs: &CostChoice,
        slot: usize,
        chosen: &[Vec<ChoiceTarget>],
    ) -> Option<Vec<PlayerId>> {
        let awaken = self.awaken_instance(req, costs.alternative);
        let mut script = self.script_with(req, awaken.as_deref()).select(modes);
        self.splice_onto(&mut script, req, costs, None);
        let ast = script.slots.get(slot)?;
        if counts_targets(ast) {
            return Some(vec![req.caster]);
        }
        ast.chooser.as_ref()?;
        let ctx = self.linked_context(req.caster, req.object);
        let ctx = self.with_chosen_targets(ctx, &script.slots, chosen);
        Some(self.slot_players(&ctx, ast))
    }
    fn settle_chooser(&mut self, stack_object: ObjectId, slot: usize, chooser: PlayerId) {
        let counted = self.play.slots.get(&stack_object);
        if counted
            .and_then(|all| all.get(slot))
            .is_some_and(counts_targets)
        {
            return;
        }
        if let Ok(slot) = u32::try_from(slot) {
            let settled = self.play.target_choosers.entry(stack_object).or_default();
            settled.insert(slot, chooser);
        }
    }
    fn modes_by_x(&self, req: &CastRequest) -> Option<bool> {
        let bound = self.script(req).modes?.x_bound?;
        Some(bound == fineprint_dsl::ability::XBound::Exact)
    }
    fn division_total(&self, req: &CastRequest, proposal: &Proposal) -> Option<u64> {
        self.division_groups(req, proposal).first().map(|(_, n)| *n)
    }
    fn division_slot(&self, req: &CastRequest, proposal: &Proposal) -> Option<usize> {
        self.division_groups(req, proposal)
            .first()
            .and_then(|(slot, _)| *slot)
    }
    fn division_groups(&self, req: &CastRequest, proposal: &Proposal) -> Vec<(Option<usize>, u64)> {
        let mut ctx = self.linked_context(req.caster, req.object);
        ctx.x = proposal.costs.x.and_then(|x| i64::try_from(x).ok());
        let awaken = self.awaken_instance(req, proposal.costs.alternative);
        let mut script = self
            .script_with(req, awaken.as_deref())
            .select(&proposal.modes);
        self.splice_onto(&mut script, req, &proposal.costs, None);
        // CR 601.2b, 601.2d, 702.33. The total can count the costs announced just before: the
        // history of the spell isn't there yet.
        if matches!(req.kind, CastKind::Spell { .. })
            && script.effect.iter().any(|i| division(i).is_some())
        {
            let history = <Self as crate::casting::ActivateState>::base_history(
                self, req, req.object, proposal,
            );
            for i in script.effect.iter_mut().filter(|i| division(i).is_some()) {
                let Ok(mut raw) = serde_json::to_value(&*i) else {
                    continue;
                };
                put_paid(&mut raw, &|name| {
                    crate::keywords::paid_times(&history, name)
                });
                if let Ok(counted) = serde_json::from_value(raw) {
                    *i = counted;
                }
            }
        }
        script
            .divisions(self, &ctx)
            .into_iter()
            .map(|(slot, n)| (Some(slot), n))
            .collect()
    }
    fn put_on_stack(&mut self, req: &CastRequest) -> ObjectId {
        self.create_entry(req).unwrap_or_else(|e| {
            self.play.error = Some(e);
            req.object
        })
    }
    fn targets_only(&self, req: &CastRequest, word: &str) -> bool {
        let object = match &req.kind {
            CastKind::Spell {
                face_index,
                cast_mode,
            } => self.proposed_view(req.caster, req.object, *face_index, cast_mode),
            CastKind::Ability { .. } => self.object(req.object).or_else(|| self.lki(req.object)),
        };
        let mut slots = Vec::new();
        for ability in object.iter().flat_map(|o| &o.characteristics.abilities) {
            let asked = match &req.kind {
                CastKind::Spell { .. } => matches!(ability, AbilityAST::Spell(_)),
                CastKind::Ability { ability_id } => &ability.base().ability_id == ability_id,
            };
            if asked && let Ok(value) = serde_json::to_value(ability) {
                stated_slots(&value, &mut slots);
            }
        }
        !slots.is_empty() && slots.iter().all(|slot| needs_subtype(&slot.selector, word))
    }
    fn is_activation(&self, req: &CastRequest) -> bool {
        let CastKind::Ability { ability_id } = &req.kind else {
            return false;
        };
        if self.object(req.object).is_some() {
            return self.activation(req.object, ability_id).is_some();
        }
        // CR 113.7a. The source is gone, but its ability is still on the stack.
        let mut stack = self.play.stack.iter();
        stack.any(|e| {
            e.source == Some(req.object) && matches!(e.kind, crate::resolve::EntryKind::Activated)
        })
    }
    fn source_has_quality(&self, req: &CastRequest, stack: ObjectId, q: &str) -> bool {
        if let Ok(selector) = serde_json::from_str::<ObjectSelectorAST>(q) {
            let id = if matches!(req.kind, CastKind::Ability { .. })
                || self.object(req.object).is_some()
            {
                req.object
            } else {
                stack
            };
            let ctx = context(req.caster, id);
            if let ObjectSelectorAST::Filter(f) = &selector
                && f.zones.is_none()
                && let Some(view) = self.object(id).or_else(|| self.lki(id))
            {
                return f.predicate.as_ref().is_none_or(|p| {
                    interp::eval_predicate_object(self, &ctx, p, &view) == Ok(true)
                });
            }
            return interp::select_objects(self, &ctx, &selector)
                .is_ok_and(|s| s.items.contains(&id));
        }
        self.request_face(req)
            .is_some_and(|f| has_type(f, q) || keyword(f, q) || f.subtypes.iter().any(|s| s == q))
    }
    fn prohibition_applies(
        &self,
        e: &RuleEntry,
        req: &CastRequest,
        stack: ObjectId,
        _: &Proposal,
    ) -> bool {
        self.prohibits(e, req, stack)
    }
    // CR 601.3a. Choices are not searched for one that would lift the prohibition; one that does
    // not describe the proposal as it stands does not stop it from beginning.
    fn prohibition_could_lapse(&self, e: &RuleEntry, req: &CastRequest) -> bool {
        !self.prohibits(e, req, req.object)
    }
}

impl World {
    /// The target slots of an announcement, with one slot as its chooser sees it (CR 601.2c).
    fn slot_specs(
        &self,
        req: &CastRequest,
        modes: &[u32],
        costs: &CostChoice,
        settled: Option<(usize, PlayerId, &[Vec<ChoiceTarget>])>,
    ) -> Vec<TargetSlotSpec> {
        if matches!(&req.kind,CastKind::Spell{cast_mode,..} if cast_mode=="OVERLOAD") {
            return vec![];
        }
        let mut ctx = self.linked_context(req.caster, req.object);
        ctx.x = costs.x.and_then(|n| i64::try_from(n).ok());
        let awaken = self.awaken_instance(req, costs.alternative);
        let mut script = self.script_with(req, awaken.as_deref()).select(modes);
        self.splice_onto(&mut script, req, costs, None);
        for slot in &mut script.slots {
            self.count_announced_costs(req, modes, costs, slot);
        }
        if let Some((slot, chooser, chosen)) = settled {
            if script.slots.get(slot).is_some_and(counts_targets) {
                // CR 107.3i, 601.2c. The number is worked out once the earlier targets are known.
                ctx = self.with_chosen_targets(ctx, &script.slots, chosen);
            } else if let Some(slot) = script.slots.get_mut(slot) {
                slot.settle_chooser(chooser.get());
            }
        }
        let spell = matches!(req.kind, CastKind::Spell { .. });
        let selected = script
            .slots
            .iter()
            .find_map(|s| s.if_cost)
            .is_some_and(|condition| self.announces_cost(req, modes, costs, condition.keyword()));
        let inactive = |s: &TargetSlotAST| {
            s.if_cost
                .is_some_and(|condition| condition.requires_payment() != selected)
        };
        if script.slots.iter().all(inactive) {
            return Vec::new();
        }
        script
            .slots
            .iter()
            .map(|s| {
                if inactive(s) {
                    return TargetSlotSpec {
                        min: 0,
                        max: 0,
                        candidates: vec![],
                        distinct_groups: false,
                        constraint: None,
                        previous: None,
                        groups: vec![],
                    };
                }
                let candidates = self.script_candidates(&ctx, s, &script.effect, spell);
                let (min, max) = self.slot_bounds(&ctx, s);
                TargetSlotSpec {
                    distinct_groups: s.distinct_groups(),
                    constraint: self.slot_constraint(s, candidates.iter().copied(), ctx.x),
                    previous: s.previous,
                    groups: self.target_partitions(s, &candidates),
                    min: if s.per_seat() && min > 0 {
                        let groups = self.controller_groups(&candidates, None).len();
                        self.seat_target_count(s, req.caster, groups) as u64
                    } else {
                        min.into()
                    },
                    max: max.into(),
                    candidates,
                }
            })
            .collect()
    }
    /// CR 101.2, 601.2e, 601.3. Whether `e` prohibits this cast or activation. `object` is the
    /// card to cast, or the spell it has become.
    fn prohibits(&self, e: &RuleEntry, req: &CastRequest, object: ObjectId) -> bool {
        use crate::actions::ActionHost;
        if !e.applies_to(req.caster) {
            return false;
        }
        match &req.kind {
            CastKind::Spell {
                face_index,
                cast_mode,
            } => {
                // A card on the stack is looked up where it was cast from.
                let from = InterpEnv::object(self, req.object)
                    .or_else(|| InterpEnv::lki(self, req.object))
                    .map(|view| view.zone);
                from.is_none_or(|zone| crate::actions::prohibits_from(e, zone))
                    && self.prohibition_covers(
                        e,
                        req.caster,
                        object,
                        Some((*face_index, cast_mode)),
                    )
            }
            CastKind::Ability { ability_id } => {
                let ability = self.activation(req.object, ability_id);
                let mana = ability
                    .as_ref()
                    .is_some_and(|a| a.base.is_mana_ability == Some(true));
                let kind = |kind: &str| self.is_kind_of_activation(req.object, ability_id, kind);
                crate::actions::prohibits_ability(e, mana, kind, || {
                    ability.is_some_and(|a| {
                        a.cost.contains(&fineprint_dsl::ability::CostAST::TapSource)
                    })
                }) && self.prohibition_covers(e, req.caster, req.object, None)
            }
        }
    }
}

// CR 608.2a–c, 707.10b. Only successful resolutions reach instruction
// dispatch. The selected script travels with a copy, even after its source
// leaves play. Never key on a temporary stack identity or on the controller.
fn resolution_ordinal(entry: &StackEntry) -> Option<(ObjectId, String)> {
    if matches!(entry.kind, EntryKind::Spell(_)) {
        return None;
    }
    let source = entry.source?;
    entry.instructions.iter().find_map(|step| {
        let Instruction::If {
            cond: PredicateAST::Compare { lhs, .. },
            ..
        } = step
        else {
            return None;
        };
        let fineprint_dsl::expr::ValueExpressionAST::Memory(key) = lhs.as_ref() else {
            return None;
        };
        let name = key.strip_prefix("ability.resolutionThisTurn.")?;
        (!name.is_empty()).then(|| (source, key.clone()))
    })
}

impl World {
    fn plus_counters(&self, id: ObjectId) -> i64 {
        let counters = self.events.markers().counters(id);
        counters.get("+1/+1").copied().unwrap_or(0)
    }

    /// If `e` is a resolving training or evolve ability: what its source does with it, the source,
    /// and the +1/+1 counters on it.
    fn growing_source(&self, e: &StackEntry, index: usize) -> Option<(EventKind, ObjectId, i64)> {
        let EntryKind::Triggered(t) = &e.kind else {
            return None;
        };
        if index != 0 || !matches!(e.instructions.as_slice(), [Instruction::PutCounters { .. }]) {
            return None;
        }
        let source = e.source?;
        let ability = t
            .snapshot
            .as_deref()
            .cloned()
            .or_else(|| self.triggered(source, &t.ability_id))?;
        let kind = if crate::keywords::is_training(&ability) {
            EventKind::Trained
        } else if crate::keywords::is_evolve(&ability) {
            EventKind::Evolved
        } else {
            return None;
        };
        Some((kind, source, self.plus_counters(source)))
    }

    /// Instruction `index` of the resolving object, special forms of it first.
    fn carry_out_step(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        e: &StackEntry,
        index: usize,
        check: &TargetCheck,
    ) -> Result<(), Interrupt> {
        // An earlier instruction can have changed the top card a player may look at.
        if self
            .zones
            .players()
            .into_iter()
            .any(|p| Self::looks_at_library_top(&self.play.rules, p))
        {
            self.refresh_rules()?;
        }
        if self.resolve_contributors(e, choices)?
            || self.resolve_ninjutsu(choices, e)?
            || self.resolve_aura_swap(choices, e)?
            || self.resolve_ripple(choices, e, index)?
            || self.resolve_keyword_instruction(choices, e, index)?
            || self.resolve_spell_keyword(choices, e, index)?
        {
            return Ok(());
        }
        if let EntryKind::Triggered(t) = &e.kind
            && let Some(crate::triggers::EventField::Object(id)) =
                t.bindings.get("$discardedToExile")
            && matches!(
                e.instructions.as_slice(),
                [Instruction::May { .. }, Instruction::If { .. }]
            )
        {
            // CR 702.35a-b. A declined or failed proposal leaves the original
            // object in exile until the second instruction moves it.
            use crate::choice::*;
            if !self
                .zones
                .object(*id)
                .is_some_and(|r| r.zone == ZoneId::Exile)
            {
                return Ok(());
            }
            if index == 0 {
                let request = PendingChoiceRequest {
                    request_id: choices.next_request_id(),
                    chooser: e.controller,
                    choice_type: ChoiceType::ChooseOptionalTrigger,
                    reason: ChoiceReason {
                        cr: "CR 702.35a".into(),
                        source: Some(*id),
                    },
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
                        description: "Cast for madness cost".into(),
                    },
                };
                let answer = choices.ask(request.clone())?;
                request.validate(&answer).map_err(failure)?;
                if answer == ChoiceResponse::Yes {
                    self.perform(
                        e.controller,
                        &ChoiceResponse::InitiateCast {
                            object: *id,
                            face_index: 0,
                            cast_mode: "MADNESS".into(),
                        },
                        choices,
                    )?;
                    self.play.reversed = false;
                }
            } else {
                self.move_card(*id, ZoneKind::Graveyard, None, ZoneChangeCause::Other)?;
            }
            return Ok(());
        }
        let mut ctx = context(e.controller, e.source.unwrap_or(e.id));
        // The activation has its own stack memory. Do not read the
        // permanent's cast history, including after paying a sacrifice.
        if matches!(&e.kind, EntryKind::Activated)
            && let Some(history) = self.memory(e.id).and_then(|m| m.spell_history())
        {
            // CR 602.2b. Bind only the alternative paid for this activation.
            // A permanent's own spell history is unrelated.
            if let Some(index) = history
                .costs_paid
                .iter()
                .find_map(|entry| entry.strip_prefix("alternative.")?.parse::<u32>().ok())
            {
                ctx.chosen.insert(
                    "activation.alternative".into(),
                    interp::ChosenValue::Number(i64::from(index)),
                );
            }
            // CR 105.1. Colorless is no color.
            let colors: std::collections::BTreeSet<&str> = history
                .mana_spent
                .iter()
                .filter(|(_, n)| **n > 0)
                .map(|((kind, _), _)| kind.as_str())
                .filter(|kind| *kind != crate::mana::ManaType::Colorless.as_str())
                .collect();
            ctx.chosen.insert(
                crate::mana::COLORS_SPENT.into(),
                interp::ChosenValue::Number(i64::try_from(colors.len()).unwrap_or(0)),
            );
            for (name, letter) in [
                (crate::mana::ManaType::White, 'W'),
                (crate::mana::ManaType::Blue, 'U'),
                (crate::mana::ManaType::Black, 'B'),
                (crate::mana::ManaType::Red, 'R'),
                (crate::mana::ManaType::Green, 'G'),
                (crate::mana::ManaType::Colorless, 'C'),
            ] {
                let units = history.mana_spent.iter();
                let units = units.filter(|((kind, _), _)| kind == name.as_str());
                let spent: i64 = units.map(|(_, n)| *n).sum();
                if spent > 0 {
                    ctx.chosen.insert(
                        format!("{}{letter}", crate::mana::TYPE_SPENT),
                        interp::ChosenValue::Number(spent),
                    );
                }
            }
            for key in crate::mana::MANA_FROM {
                let count = crate::keywords::paid_times(history, key);
                if count > 0 {
                    ctx.chosen.insert(
                        format!("activation.{key}"),
                        interp::ChosenValue::Number(i64::try_from(count).unwrap_or(i64::MAX)),
                    );
                }
            }
        }
        if let Some(key) = resolution_ordinal(e)
            && let Some(&ordinal) = self.play.ability_resolutions.get(&key)
        {
            ctx.chosen
                .insert(key.1, interp::ChosenValue::Number(ordinal));
        }
        if let Some(memory) = self.memories.get(e.id) {
            for (key, choice) in memory.choices() {
                if key.starts_with("cost.object.")
                    && let crate::memory::ChoiceValue::Number(n) = choice
                {
                    ctx.chosen
                        .insert(key.to_owned(), interp::ChosenValue::Number(*n));
                }
            }
        }
        super::payments::bind_sacrificed(&mut ctx);
        // CR 702.174a–j. A permanent's gift is a separate trigger.
        // Consult its exact source identity even if it already left play.
        let recipient = self.memories.get(e.id).and_then(|m| m.choice("gift")).or_else(|| {
            let EntryKind::Triggered(t) = &e.kind else { return None };
            let source=t.source?;
            let ability=t.snapshot.as_deref().cloned().or_else(||self.triggered(source,&t.ability_id))?;
            let PredicateAST::Compare{lhs,..} = ability.intervening_if? else {return None};
            if !matches!(lhs.as_ref(),fineprint_dsl::expr::ValueExpressionAST::Memory(key) if key=="costPaid.gift") {
                return None;
            }
            self.memories.get(source).or_else(||self.lki.get(source).map(|old|old.memory()))?.choice("gift")
        });
        if let Some(crate::memory::ChoiceValue::Player(player)) = recipient {
            ctx.chosen
                .insert("gift".into(), interp::ChosenValue::Player(*player));
            if index == 0 {
                if !InterpEnv::players(self).contains(player) {
                    return Ok(());
                }
                match &e.instructions[index] {
                    Instruction::CreatePredefinedToken { .. } => ctx.controller = *player,
                    Instruction::NativeEffect(n) if n.id == "native.turn.extra_turn" => {
                        let mut call = n.clone();
                        call.params
                            .insert("player".into(), serde_json::Value::from(player.get()));
                        return self.instruction(choices, &ctx, &Instruction::NativeEffect(call));
                    }
                    _ => {}
                }
            }
        }
        ctx.x = self
            .memory(e.id)
            .and_then(|m| m.spell_history())
            .and_then(|h| h.x_value)
            .or_else(|| {
                let x = self.play.proposals.get(&e.id)?.costs.x?;
                i64::try_from(x).ok()
            });
        if let EntryKind::Triggered(t) = &e.kind {
            super::triggers::bind_fields(&mut ctx, &t.bindings);
            self.follow_captured(&mut ctx, t);
        }
        self.begin_undefined_x(choices, &mut ctx, e, &e.instructions[index])?;
        self.follow_source(&mut ctx, e, index);
        self.follow_host(&mut ctx, e);
        for t in &check.legal {
            let i = t.slot as usize;
            if i > 4096 {
                return Err(broken("target slot exceeds limit"));
            }
            ctx.add_target(
                i,
                match t.target {
                    ChoiceTarget::Player(p) => Referent::Player(p),
                    ChoiceTarget::Object(o) => Referent::Object(o),
                },
            );
        }
        if let Some((slot, _)) = division(&e.instructions[index])
            && let Some(proposal) = self.play.proposals.get(&e.id)
            && let Some(shares) = &proposal.division
            && let Some(slots) = self.play.slots.get(&e.id)
        {
            let size = |i: &Instruction| {
                divided_slot(i, slots)
                    .and_then(|idx| proposal.targets.get(idx))
                    .map_or(0, Vec::len)
            };
            let start: usize = e.instructions[..index].iter().map(size).sum();
            let legal = shares
                .iter()
                .skip(start)
                .take(size(&e.instructions[index]))
                .copied()
                .filter(|(target, _)| {
                    check
                        .legal
                        .iter()
                        .any(|r| r.slot == slot && r.target == *target)
                })
                .collect::<Vec<_>>();
            return match &e.instructions[index] {
                Instruction::DealDamage { source, .. } => {
                    crate::effects::announced_damage(self, choices, &ctx, source, legal.into_iter())
                }
                Instruction::PutCounters { kind, .. } => {
                    crate::effects::announced_counters(self, choices, kind, legal)
                }
                Instruction::Prevent { .. } => {
                    // CR 615.7. A shield of its own for the share of each target.
                    for (target, n) in legal {
                        let mut share = e.instructions[index].clone();
                        if let Instruction::Prevent {
                            amount, divided, ..
                        } = &mut share
                        {
                            *amount = Some(fineprint_dsl::expr::ValueExpressionAST::Literal(
                                i64::try_from(n).unwrap_or(i64::MAX),
                            ));
                            *divided = None;
                        }
                        let mut one = ctx.clone();
                        one.targets.clear();
                        // The other targets of the slot have shares of their own.
                        one.bindings.remove(&format!("$target.rest.{slot}"));
                        one.add_target(
                            slot as usize,
                            match target {
                                ChoiceTarget::Player(p) => Referent::Player(p),
                                ChoiceTarget::Object(o) => Referent::Object(o),
                            },
                        );
                        self.instruction(choices, &one, &share)?;
                    }
                    Ok(())
                }
                _ => Err(broken("invalid division instruction")),
            };
        }
        // CR 702.21a. The trigger refers to its original spell or ability.
        // Ability objects are cardless and so cannot be found by a zones query.
        if let Instruction::CounterSpell {
            abilities: None,
            destination: None,
            generic_unless: None,
            objects: ObjectSelectorAST::Ref(ReferenceAST::Bound { var }),
            unless,
            remember_sources: None,
        } = &e.instructions[index]
            && let Some([Referent::Object(target)]) = ctx.bindings.get(var).map(Vec::as_slice)
        {
            use crate::effects::{EffectHost, Prohibited};
            let Some(entry) = self.stack_entry(*target) else {
                return Ok(());
            };
            if self.prohibited(&Prohibited::Counter(*target)) {
                return Ok(());
            }
            if let Some(items) = unless {
                // The cost can use the X of this ability.
                let outer = self.play.hooks.current.clone();
                if ctx.x.is_some() {
                    self.play.hooks.current = Some(ctx.clone());
                }
                let paid = self.pay_unless_cost(choices, entry.controller, items, e.source);
                self.play.hooks.current = outer;
                if paid? {
                    return Ok(());
                }
            }
            if matches!(entry.kind, EntryKind::Spell(_)) {
                // CR 701.6a. Countering is no resolution, so triggers and replacements see it.
                crate::effects::EffectHost::emit(
                    self,
                    choices,
                    EventBatch::from_events(vec![GameEvent::ZoneChange {
                        object: *target,
                        request: MoveRequest::new(ZoneKind::Graveyard),
                        cause: ZoneChangeCause::CounterSpell,
                    }]),
                )?;
            }
            self.pop_entry(*target);
            return self.check_action();
        }
        if self.play.equip_luminaries.contains(&e.id) {
            ctx.chosen.insert(
                "equipLuminary".into(),
                crate::interp::ChosenValue::Number(1),
            );
        }
        if let EntryKind::Triggered(t) = &e.kind
            && t.origin == crate::triggers::TriggerOrigin::Delayed
            && let Some(crate::triggers::EventField::Object(object)) =
                t.bindings.get("$warpPermanent")
            && matches!(
                e.instructions[index],
                Instruction::Move {
                    to_zone: Zone::Exile,
                    ..
                }
            )
        {
            if self.permanents.get(*object).is_some() {
                let new = self.move_card(*object, ZoneKind::Exile, None, ZoneChangeCause::Exile)?;
                if let Some(record) = self.zones.object(new)
                    && record.zone == ZoneId::Exile
                {
                    self.play.exiled.insert(
                        new,
                        (
                            record.owner,
                            self.game.turn().turn_number(),
                            "WARPED".into(),
                        ),
                    );
                }
            }
            return Ok(());
        }
        use fineprint_dsl::expr::ValueExpressionAST;
        if let Instruction::PutCounters {
            maximum_total: None,
            up_to: false,
            divided: None | Some(false),
            objects,
            kind,
            count: ValueExpressionAST::Memory(key),
        } = &e.instructions[index]
            && key == "station.counterAmount"
            && let Some(crate::memory::ChoiceValue::Number(n)) = self
                .memories
                .get(e.id)
                .and_then(|m| m.choice("cost.tapped"))
        {
            let count = self.station_count(e.controller, ObjectId::new(*n as u64))?;
            return self.instruction(
                choices,
                &ctx,
                &Instruction::PutCounters {
                    maximum_total: None,
                    up_to: false,
                    divided: None,
                    objects: objects.clone(),
                    kind: kind.clone(),
                    count: ValueExpressionAST::Literal(count),
                },
            );
        }
        // Track only the new identities that actually reached the requested zone.
        // A redirected move never confers permission on an unrelated card.
        let newly_moved = |step: &Instruction| {
            matches!(step,
                Instruction::PlayPermissionGrant{objects:ObjectSelectorAST::Ref(ReferenceAST::Bound{var}),..}
                |Instruction::TapOrUntap{objects:ObjectSelectorAST::Ref(ReferenceAST::Bound{var}),..}
                if var=="$newlyMoved"
            )
        };
        if newly_moved(&e.instructions[index]) {
            ctx.source = Some(e.id);
            self.install_links(&mut ctx);
            let objects = ctx.linked.remove("$newlyMoved").unwrap_or_default();
            ctx.source = e.source;
            ctx.bindings.insert("$newlyMoved".into(), objects);
        }
        if e.instructions.get(index + 1).is_some_and(newly_moved)
            && let Instruction::SearchLibrary { to_zone, .. } | Instruction::Move { to_zone, .. } =
                &e.instructions[index]
        {
            let cards: Vec<_> = self
                .zones
                .contents(ZoneId::Library(e.controller))
                .into_iter()
                .filter_map(|id| self.zones.object(id).map(|o| o.card))
                .collect();
            self.instruction(choices, &ctx, &e.instructions[index])?;
            let moved = cards
                .into_iter()
                .filter_map(|card| self.zones.object_of_card(card))
                .filter(|&id| {
                    self.zones
                        .object(id)
                        .is_some_and(|o| super::environment::zone(o.zone.kind()) == *to_zone)
                })
                .collect();
            return crate::effects::FlowHost::remember(
                self,
                Some(e.id),
                "$newlyMoved",
                fineprint_dsl::effect::MemoryStore::Memory,
                crate::effects::Remembered::Objects(moved),
            )
            .map_err(Interrupt::Error);
        }
        let haunts = self.about_to_haunt(e, index);
        let shuffled = crate::effects::shuffled_next(self, &ctx, &e.instructions[index..]);
        let outer = std::mem::replace(&mut choices.shuffled_next, shuffled);
        let done = self.instruction(choices, &ctx, &e.instructions[index]);
        choices.shuffled_next = outer;
        done?;
        if let Some(card) = haunts {
            self.note_haunting(e, &ctx, card);
        }
        Ok(())
    }
}

impl ResolveState for World {
    fn stack_top(&self) -> Option<ObjectId> {
        self.play.stack.last().map(|e| e.id)
    }
    fn stack_entry(&self, id: ObjectId) -> Option<StackEntry> {
        self.play.stack.iter().find(|e| e.id == id).cloned()
    }
    fn source_in_original_zone(&self, e: &StackEntry) -> bool {
        e.source.is_some_and(|s| self.zones.object(s).is_some())
    }
    fn target_in_original_zone(&self, _: &StackEntry, t: &TargetRecord) -> bool {
        match t.target {
            ChoiceTarget::Player(p) => !self.has_lost(p),
            ChoiceTarget::Object(o) => {
                self.zones.object(o).is_some()
                    || self
                        .play
                        .stack
                        .iter()
                        .any(|e| e.id == o && !matches!(e.kind, EntryKind::Spell(_)))
            }
        }
    }
    fn target_still_matches(&self, e: &StackEntry, t: &TargetRecord, _: SourceView) -> bool {
        let mut ctx = context(e.controller, e.source.unwrap_or(e.id));
        ctx.x = self
            .play
            .proposals
            .get(&e.id)
            .and_then(|p| p.costs.x)
            .and_then(|n| i64::try_from(n).ok());
        // CR 608.2b. The slots of a trigger can name what its event bound, as at placement.
        if let EntryKind::Triggered(t) = &e.kind {
            super::triggers::bind_fields(&mut ctx, &t.bindings);
        }
        self.install_links(&mut ctx);
        let spell = matches!(e.kind, EntryKind::Spell(_));
        self.play.slots.get(&e.id).is_some_and(|v| {
            v.iter().enumerate().any(|(i,s)| {
                // CR 608.2b. Each target is checked separately. A player
                // becoming illegal does not erase their identity for the
                // ownership or control test of a different target.
                s.slot == t.slot
                    && self.target_group_matches(s,e,t.target,ctx.x)
                    && s.previous.is_none_or(|link| {
                        if link == fineprint_dsl::ability::PreviousTarget::Different {
                            let start = crate::choice::TargetSlot::related_from(
                                |j| v.get(j).and_then(|s| s.previous), i);
                            return i > 0 && v[start..i].iter().all(|a| e.targets.iter()
                                .all(|r| r.slot != a.slot || r.target != t.target));
                        }
                        let Some(anchor)=i.checked_sub(1).and_then(|j|v.get(j)) else{return false;};
                        let Some(first)=e.targets.iter().find(|r|r.slot==anchor.slot) else{return false;};
                        if let fineprint_dsl::ability::PreviousTarget::Related { test, different } = link {
                            return self.goes_with(test, different, first.target, t.target);
                        }
                        self.target_partitions(s,&[t.target]).iter().any(|g|g.first()==Some(&first.target))
                    })
                    && (!s.per_seat()
                        || matches!(t.target, ChoiceTarget::Object(object)
                            if self.play.target_controllers.get(&e.id)
                                .and_then(|m| m.get(&object))
                                .is_some_and(|player| self.seat_of_target(object) == Some(*player))))
                    && self
                        .script_candidates(&ctx, &checked_slot(s), &e.instructions, spell)
                        .contains(&t.target)
            })
        })
    }
    fn intervening_if_holds(&self, e: &StackEntry, _: SourceView) -> bool {
        self.trigger_condition(e)
    }
    fn execute_instruction(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        e: &StackEntry,
        index: usize,
        check: &TargetCheck,
        _: SourceView,
    ) -> Result<(), Interrupt> {
        // SRS 12.1. Once the instruction budget is used up, the object finishes resolving.
        if choices.resolution_ended()
            || choices.loop_halted
            || self.game_over.is_some()
            || self.work_spent()
        {
            return Ok(());
        }
        if index == 0
            && let Some(key) = resolution_ordinal(e)
        {
            let count = self.play.ability_resolutions.entry(key).or_default();
            *count = count.saturating_add(1);
        }
        let name = e.instructions[index].name();
        let source = e.source.or(Some(e.id));
        self.leaving_out(choices, Some(name), source, |w, choices| {
            let grown = w.growing_source(e, index);
            let outer = w.play.hooks.resolving.replace(e.id);
            let done = w.carry_out_step(choices, e, index, check);
            w.play.hooks.resolving = outer;
            done?;
            if index + 1 == e.instructions.len() {
                w.trigger_resolved(e)?;
            }
            match grown {
                // CR 702.100b, 702.149. Only if at least one counter was put on it.
                Some((kind, id, n)) if w.plus_counters(id) > n => {
                    crate::effects::EffectHost::note_deeds(w, kind, &[(e.controller, Some(id))])
                }
                _ => Ok(()),
            }
        })
    }
    fn remove_ability(&mut self, id: ObjectId) {
        self.play.equip_luminaries.remove(&id);
        self.pop_entry(id);
    }
    fn spell_resolved(&mut self, id: ObjectId) {
        self.play.hooks.resolved_spell = Some(id);
    }
    fn finish_spell(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        id: ObjectId,
        to: SpellDestination,
    ) -> Result<(), Interrupt> {
        use crate::replacement::{
            Action, BusEventKind, EventMatcher, Modification, ReplacementEffect,
        };
        let history = self.memories.get(id).and_then(|m| m.spell_history());
        let buyback = to == SpellDestination::Hand
            && history.is_some_and(|h| crate::keywords::was_cast_with(h, "buyback"));
        let exile = history.is_some_and(|h| {
            ["flashback", "harmonize", "jump_start", "beam_me_up"]
                .iter()
                .any(|name| crate::keywords::was_cast_with(h, name))
        });
        let zone = if buyback || exile {
            ZoneKind::Graveyard
        } else {
            spell_zone(to)
        };
        let card = self.zones.object(id).map(|o| o.card);
        let entry = self.stack_entry(id);
        let resolved = self.play.hooks.resolved_spell == Some(id);
        // CR 702.27a. Buyback is only operative on successful resolution.
        // Any-time leave replacements are gathered by emit on the same batch.
        let mut temporary = None;
        if buyback {
            let mut matcher = EventMatcher::new(BusEventKind::ZoneChange);
            matcher.affected_object = Some(id);
            matcher.from = Some(ZoneKind::Stack);
            matcher.to = Some(ZoneKind::Graveyard);
            let effect = self
                .game
                .issue_effect_id()
                .map_err(|e| failure(e.to_string()))?;
            self.replacements
                .add(
                    ReplacementEffect::new(
                        effect,
                        matcher,
                        Action::Modify(Modification::SetDestination(ZoneKind::Hand)),
                    )
                    .with_source(id),
                )
                .map_err(|e| failure(e.to_string()))?;
            temporary = Some(effect);
        }
        let result = crate::effects::EffectHost::emit(
            self,
            choices,
            EventBatch::from_events(vec![GameEvent::ZoneChange {
                object: id,
                request: MoveRequest::new(zone),
                cause: ZoneChangeCause::Other,
            }]),
        );
        if let Some(effect) = temporary {
            self.replacements.remove(effect);
        }
        self.play.hooks.resolved_spell = None;
        result?;
        self.pop_entry(id);
        if let Some(entry) = entry
            && let Some(new) = card.and_then(|card| self.zones.object_of_card(card))
        {
            self.after_spell_move(&entry, to, new, resolved)?;
        }
        self.check_action()
    }

    fn move_spell(&mut self, id: ObjectId, to: SpellDestination) {
        let zone = spell_zone(to);
        // CR 702.34, 702.180a, 702.27. Read payment history while the spell exists.
        let zone = match self.memories.get(id).and_then(|m| m.spell_history()) {
            Some(h)
                if ["flashback", "harmonize", "jump_start", "beam_me_up"]
                    .iter()
                    .any(|k| crate::keywords::was_cast_with(h, k)) =>
            {
                ZoneKind::Exile
            }
            _ => zone,
        };
        let entry = self.stack_entry(id);
        let resolved = self.play.hooks.resolved_spell == Some(id);
        match self.move_card(id, zone, None, ZoneChangeCause::Other) {
            Err(err) => self.play.error = Some(err),
            Ok(new) => {
                if let Some(entry) = entry
                    && let Err(err) = self.after_spell_move(&entry, to, new, resolved)
                {
                    self.play.error = Some(err);
                }
            }
        }
        self.pop_entry(id);
    }
    fn enter_battlefield(&mut self, id: ObjectId, mode: EntryMode) -> bool {
        match self.enter_with_choices(&mut ChoiceContext::auto_default(), id, mode) {
            Ok(entered) => entered,
            Err(e) => {
                self.play.error = Some(e);
                false
            }
        }
    }
    fn enter_with_choices(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        id: ObjectId,
        mode: EntryMode,
    ) -> Result<bool, Interrupt> {
        let Some(entry) = self.stack_entry(id) else {
            return Ok(false);
        };
        let history = self
            .memories
            .get(id)
            .and_then(|m| m.spell_history())
            .filter(|_| !self.zones.object(id).is_some_and(|o| o.face_down))
            .cloned();
        let controller = self.play.entry.controller.unwrap_or(entry.controller);
        let counters = history
            .as_ref()
            .map(|h| self.cost_entry_counters(id, controller, h))
            .transpose()?
            .unwrap_or_default();
        let grant = history.as_ref().and_then(|h| self.kept_granted_cost(id, h));
        self.linked_spell_enters(id);
        let entered = self.resolve_permanent_entry(&entry, controller, mode);
        if let Ok(new) = &entered
            && self.permanents.get(*new).is_some()
        {
            self.craft_returned(*new);
        }
        self.play.links.entry_ended();
        let new = entered?;
        if self.zones.object(new).is_some_and(|o| o.face_down) {
            self.pop_entry(id);
            return Ok(true);
        }
        if self.permanents.attached_to(new).is_some() {
            self.as_becomes(choices, new, fineprint_dsl::ability::EventKind::Attached)?;
        }
        use crate::objects::SplitHalf;
        if self.room_half(new, SplitHalf::Left).is_some() {
            let half = if self.play.back_faces.contains(&new) {
                SplitHalf::Right
            } else {
                SplitHalf::Left
            };
            self.unlock_door(new, half)?;
        }
        if let Some(h) = history
            && self.permanents.get(new).is_some()
        {
            self.spell_cost_entry(choices, new, controller, &h, counters, grant)?;
        }
        if self.play.cleanup_spells.contains(&id) && self.permanents.get(new).is_some() {
            // CR 307.5a, 603.7, 514.3a. The current controller must sacrifice
            // exactly this incarnation. Re-entering creates a different object.
            let delayed=serde_json::from_value::<AbilityAST>(serde_json::json!({
                "kind":"TRIGGERED","abilityId":"timing.cleanup",
                "trigger":{"mode":"PHASE_STEP","step":"CLEANUP","whose":{"ref":"ACTIVE_PLAYER"}},
                "effect":[{"op":"SACRIFICE","player":{"players":"ALL_PLAYERS"},
                "selector":{"zones":["BATTLEFIELD"],"pred":"SAME_AS","ref":"SELF"},"count":{"LITERAL":1}}]
            })).map_err(|e|failure(format!("cleanup trigger: {e}")))?;
            let AbilityAST::Triggered(t) = delayed else {
                return Err(failure("invalid cleanup trigger".into()));
            };
            self.play.hooks.flow.delayed.register(
                new,
                entry.controller,
                t,
                Default::default(),
                true,
            );
        }
        self.pop_entry(id);
        Ok(true)
    }
    fn merge_with(
        &mut self,
        c: &mut ChoiceContext<'_>,
        spell: ObjectId,
        target: ObjectId,
    ) -> Result<(), Interrupt> {
        self.merge_spell(c, spell, target)
    }
}

fn spell_zone(to: SpellDestination) -> ZoneKind {
    match to {
        SpellDestination::Graveyard => ZoneKind::Graveyard,
        SpellDestination::Exile => ZoneKind::Exile,
        SpellDestination::Hand => ZoneKind::Hand,
        SpellDestination::ShuffleIntoLibrary => ZoneKind::Library,
    }
}

impl World {
    // CR 716.3d, 721.3d. Only the successful final route grants permission or shuffles.
    fn after_spell_move(
        &mut self,
        entry: &StackEntry,
        to: SpellDestination,
        new: ObjectId,
        resolved: bool,
    ) -> Result<(), Interrupt> {
        let zone = self.zones.object(new).map(|r| r.zone);
        if resolved
            && to == SpellDestination::Exile
            && matches!(entry.kind,EntryKind::Spell(ref s) if s.adventure)
            && zone == Some(ZoneId::Exile)
        {
            self.play
                .exiled
                .insert(new, (entry.controller, 0, "ADVENTURE".into()));
        }
        if to == SpellDestination::ShuffleIntoLibrary && zone == Some(ZoneId::Library(entry.owner))
        {
            crate::effects::EffectHost::shuffle_library(self, entry.owner)?;
        }
        Ok(())
    }
}
