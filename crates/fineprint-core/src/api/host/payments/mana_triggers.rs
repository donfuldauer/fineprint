// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Immediate mana triggered by a tap-symbol mana activation (CR 106.12,
//! 605.1b, 605.4a). Preview and execution share the same subject matching,
//! output decoding and per-unit attribution.

use super::*;
use crate::mana::ManaType;
use fineprint_dsl::{
    ability::{EventSubject, FilterValue, Trigger, TriggeredAbilityAST},
    effect::{Instruction, InstructionMode},
    expr::PlayerSelectorAST,
};

/// After so many ways to choose triggered mana, an offer looks at no further choices (R12).
const MAX_CHOICES: usize = 32;

#[derive(Clone)]
struct Bonus {
    mode: InstructionMode,
    units: Vec<ManaType>,
    /// How many times the units are made, when that is counted as the trigger resolves.
    amount: Option<ValueExpressionAST>,
    /// What the mana can be spent on, if not on everything (CR 106.6).
    limit: Option<crate::mana::ManaRestriction>,
}

impl Bonus {
    /// CR 605.1b. "Its controller may add": nothing.
    fn nothing() -> Self {
        Self {
            mode: InstructionMode {
                id: "none".into(),
                condition: None,
                targets: None,
                effect: vec![],
            },
            units: vec![],
            amount: None,
            limit: None,
        }
    }
}

#[derive(Clone)]
pub(in crate::api::host) struct TapTrigger {
    source: ObjectId,
    snow: bool,
    origins: Vec<crate::mana::ManaRider>,
    requires_tap: bool,
    match_type: bool,
    options: Vec<Bonus>,
    controller: PlayerId,
    /// What the ability does after it made the mana.
    tail: Vec<Instruction>,
}

/// What a tap trigger may do after it made its mana: nothing that asks a player.
fn follows_mana(instruction: &Instruction) -> bool {
    match instruction {
        Instruction::DealDamage {
            divided, choice, ..
        } => divided.is_none() && choice.is_none(),
        Instruction::GainLife { .. } | Instruction::LoseLife { .. } => true,
        // "That land doesn't untap during its controller's next untap step."
        Instruction::CreateContinuousEffect {
            effects,
            duration: fineprint_dsl::effect::DurationAST::Permanent,
            lock_affected_set: None,
        } => matches!(effects.as_slice(), [StaticEffect::Rule(rule)]
            if stays_tapped(rule, &serde_json::json!({"ref":"BOUND","var":"$triggerSubject"}))),
        Instruction::NativeEffect(call) => {
            call.id == "native.digital" && call.params.get("kind").is_some_and(|v| v == "INTENSIFY")
        }
        _ => false,
    }
}

impl TapTrigger {
    fn decode(
        a: &TriggeredAbilityAST,
    ) -> Option<(&ObjectSelectorAST, bool, Vec<Bonus>, &[Instruction])> {
        let Trigger::Event(event) = &a.trigger else {
            return None;
        };
        let Some(EventSubject::Object(subject)) = &event.subject else {
            return None;
        };
        let empty = BTreeMap::new();
        let filters = event.filters.as_ref().unwrap_or(&empty);
        let match_type = filters.contains_key("matchProducedType");
        let own =
            filters.is_empty() && matches!(subject, ObjectSelectorAST::Ref(ReferenceAST::SelfRef));
        if a.base.is_mana_ability != Some(true)
            || a.base.condition.is_some()
            || a.base
                .functions_in
                .as_deref()
                .is_some_and(|zones| zones != [Zone::Battlefield])
            || a.targets.is_some()
            || a.limit.is_some()
            || a.intervening_if.is_some()
            || a.modes.is_some()
            // The matching type is chosen by what was produced, which "nothing" never is.
            || a.optional == Some(true) && (match_type || own)
            || event.kind != EventKind::Activated
            || event.bind.is_some()
            || event.batch.is_some()
            || event.batch_by.is_some()
            // Without "tapped", the trigger watches every mana ability of its subjects.
            || !own && !filters.contains_key("tappedForMana") && !match_type
            || !filters.iter().all(|(key, val)| {
                matches!(
                    key.as_str(),
                    "tappedForMana" | "matchProducedType" | "onlyChosenColor"
                ) && *val == FilterValue::Bool(true)
            })
        {
            return None;
        }
        let (first, tail) = a.effect.split_first()?;
        if !tail.iter().all(follows_mana) || a.optional == Some(true) && !tail.is_empty() {
            return None;
        }
        let options = match first {
            Instruction::ChooseMode {
                random: None,
                hidden: None,
                chooser: PlayerSelectorAST::Ref(ReferenceAST::ThatPlayer),
                min: 1,
                max: 1,
                modes,
            } if !own && !modes.is_empty() => modes.clone(),
            // With `matchProducedType`, "for {C}": the one output is also what was produced.
            Instruction::NativeEffect(_) => vec![InstructionMode {
                id: "fixed".into(),
                condition: None,
                targets: None,
                effect: vec![first.clone()],
            }],
            _ => return None,
        };
        let mut options = options
            .into_iter()
            .map(|mode| {
                if mode.targets.is_some() {
                    return None;
                }
                let mut normalized = mode.effect.clone();
                let mut amount = None;
                let mut limit = None;
                let single = normalized.len() == 1;
                for instruction in &mut normalized {
                    let Instruction::NativeEffect(call) = instruction else {
                        return None;
                    };
                    let player = call.params.remove("player");
                    if call.params.contains_key("spendOnly") {
                        limit = World::mana_restriction(call, true).ok()?;
                        call.params.remove("spendOnly");
                        if !single || limit.is_none() {
                            return None;
                        }
                    }
                    let pays_activator = if own {
                        player.is_none() || player == Some(serde_json::json!({"ref":"CONTROLLER"}))
                    } else {
                        player == Some(serde_json::json!({"ref":"THAT_PLAYER"}))
                    };
                    if call.id != "native.mana.add"
                        || call.version != 1
                        || call.layers.is_some()
                        || call.rule_kinds.is_some()
                        || !pays_activator
                        || !call
                            .params
                            .keys()
                            .all(|k| matches!(k.as_str(), "mana" | "chosenColor" | "amount"))
                    {
                        return None;
                    }
                    // CR 605.4a. A counted amount is read when the trigger resolves.
                    if call.params.get("amount").is_some_and(|n| !n.is_number()) {
                        if !single || match_type && (!tail.is_empty() || a.optional == Some(true)) {
                            return None;
                        }
                        let raw = call.params.remove("amount")?;
                        amount = Some(serde_json::from_value(raw).ok()?);
                    }
                }
                let units = World::fixed_units(&normalized).ok()?;
                if match_type && units.len() != 1 {
                    return None;
                }
                Some(Bonus {
                    mode,
                    units,
                    amount,
                    limit,
                })
            })
            .collect::<Option<Vec<_>>>()?;
        if a.optional == Some(true) {
            options.push(Bonus::nothing());
        }
        if match_type
            && options.len() != 1
            && ManaType::ALL.iter().any(|mana| {
                // A chosen color is never colorless.
                !(filters.contains_key("onlyChosenColor") && *mana == ManaType::Colorless)
                    && !options.iter().any(|o| o.units == [*mana])
            })
        {
            return None;
        }
        // One count for all types: the type of each unit is chosen by itself.
        if match_type && options.iter().any(|o| o.amount != options[0].amount) {
            return None;
        }
        Some((subject, match_type, options, tail))
    }

    fn eligible(&self, produced: &[ManaType]) -> impl Iterator<Item = &Bonus> {
        self.options.iter().filter(move |option| {
            !self.match_type || option.units.first().is_some_and(|t| produced.contains(t))
        })
    }

    fn credited(&self, bonus: &Bonus) -> impl Iterator<Item = ManaUnit> {
        bonus.units.iter().map(|&kind| {
            let mut unit = ManaUnit::new(kind, self.source);
            unit.riders.extend(self.origins.iter().cloned());
            unit.restrictions.extend(bonus.limit.iter().cloned());
            if self.snow { unit.snow() } else { unit }
        })
    }
}

impl World {
    pub(in crate::api::host) fn supports_mana_trigger(a: &TriggeredAbilityAST) -> bool {
        TapTrigger::decode(a).is_some()
    }

    /// Capture listeners before costs can move the tapped object or remove
    /// an attachment. Ordinary tap and stack activations never enter here.
    pub(in crate::api::host) fn mana_listeners(&self) -> Vec<(Vec<ObjectId>, TapTrigger)> {
        let has_listener =
            |id| {
                self.active_faces(id).into_iter().flat_map(|face| &face.abilities)
                .any(|a| matches!(a,AbilityAST::Triggered(t) if t.base.is_mana_ability==Some(true)))
            };
        if self.game.effects().is_empty()
            && self.play.injected.is_empty()
            && !self
                .play
                .hooks
                .flow
                .delayed
                .entries(0)
                .any(|r| r.ability.base.is_mana_ability == Some(true))
            && !self.permanents.ids().iter().copied().any(has_listener)
        {
            return Vec::new();
        }
        let mut rules = None;
        self.trigger_registrations()
            .into_iter()
            .filter_map(|reg| {
                let (sel, match_type, mut options, tail) = TapTrigger::decode(&reg.ability)?;
                // CR 607.2d. The color chosen as the source entered, if there is one.
                if matches!(&reg.ability.trigger, Trigger::Event(e)
                    if e.filters.as_ref().is_some_and(|f| f.contains_key("onlyChosenColor")))
                {
                    let chosen = match self.memories.get(reg.source)?.choice("chosenColor")? {
                        crate::memory::ChoiceValue::Color(name) => {
                            let named = |c: &fineprint_dsl::mana::Color| {
                                c.letter().to_string() == *name
                            };
                            let mut all = fineprint_dsl::mana::Color::ALL.into_iter();
                            ManaType::from_color(all.find(named)?)
                        }
                        _ => return None,
                    };
                    options.retain(|option| option.units == [chosen]);
                }
                // CR 603.2d, 605.4a. Mana triggers resolve immediately.
                // Prediction and payment must see the same repetitions.
                let copies = super::super::triggers::trigger_modifiers(
                    self,rules.get_or_insert_with(|| self.live_rules()).as_ref().ok()?,
                    &reg,&TriggerEvent::new(Vec::new()),None,
                )?.len();
                let mut context = self.linked_context(reg.controller, reg.source);
                let each = options.first().and_then(|o| o.amount.clone());
                for option in options.iter_mut().filter(|_| !match_type) {
                    if let Some(amount) = &option.amount {
                        option.units = self
                            .counted_units(reg.controller, reg.source, amount, &option.units)?
                            .0;
                    }
                }
                let ids = select_objects(self, &context, sel).ok()?.items;
                let trigger = TapTrigger {
                        source: reg.source,
                        snow: self.is_snow(reg.source),
                        origins: self.mana_origins(reg.source),
                        match_type,
                        requires_tap:matches!(&reg.ability.trigger,Trigger::Event(e) if e.filters.as_ref().is_some_and(|f|f.contains_key("tappedForMana"))),
                        options,
                        controller: reg.controller,
                        tail: tail.to_vec(),
                };
                let Some(each) = each.filter(|_| match_type) else {
                    return Some(vec![(ids, trigger, copies + 1)]);
                };
                // CR 605.4a. The count can be about the permanent that is tapped.
                let mut counted = vec![];
                for id in ids {
                    context
                        .bindings
                        .insert("$triggerSubject".into(), vec![Referent::Object(id)]);
                    let n = eval_value(self, &context, &each).ok()?.max(0);
                    let n = usize::try_from(n).ok()?.checked_mul(copies + 1)?;
                    if n > super::super::play::MAX_MANA_UNITS {
                        return None;
                    }
                    counted.push((vec![id], trigger.clone(), n));
                }
                Some(counted)
            })
            .flatten()
            .flat_map(|(ids,trigger,n)| std::iter::repeat_n((ids,trigger),n))
            .collect()
    }

    pub(super) fn mana_triggers(&self, id: ObjectId, taps: bool) -> Vec<TapTrigger> {
        self.mana_listeners()
            .into_iter()
            .filter_map(|(ids, trigger)| {
                (ids.contains(&id) && (!trigger.requires_tap || taps)).then_some(trigger)
            })
            .collect()
    }

    /// CR 608.2d. Don't auto-answer an unresolved color choice.
    pub(in crate::api::host) fn triggered_preview(
        listeners: &[(Vec<ObjectId>, TapTrigger)],
        id: ObjectId,
        taps: bool,
        produced: &[ManaType],
    ) -> Option<Vec<ManaUnit>> {
        let mut extra = Vec::new();
        for (ids, trigger) in listeners {
            if !ids.contains(&id) || trigger.requires_tap && !taps {
                continue;
            }
            let mut options = trigger.eligible(produced);
            let Some(only) = options.next() else {
                continue;
            };
            if options.next().is_some() {
                return None;
            }
            extra.extend(trigger.credited(only));
        }
        Some(extra)
    }

    /// Every way to choose the mana of the triggers of one activation: the modes to answer, one for
    /// each trigger with a choice, and the units. Of the ways that make the same mana only one is
    /// listed, and after [`MAX_CHOICES`] of them a trigger makes its first (R12).
    pub(super) fn triggered_choices(
        listeners: &[(Vec<ObjectId>, TapTrigger)],
        id: ObjectId,
        taps: bool,
        produced: &[ManaType],
    ) -> Vec<(Vec<u32>, Vec<ManaUnit>)> {
        let mut found = vec![(Vec::new(), Vec::new())];
        for (ids, trigger) in listeners {
            if !ids.contains(&id) || trigger.requires_tap && !taps {
                continue;
            }
            let options: Vec<_> = trigger.eligible(produced).collect();
            if options.is_empty() {
                continue;
            }
            let most = if found.len() < MAX_CHOICES {
                options.len()
            } else {
                1
            };
            let mut seen = std::collections::BTreeSet::new();
            let mut next = Vec::new();
            for (modes, units) in &found {
                for (mode, option) in (0_u32..).zip(options.iter().take(most)) {
                    let mut units: Vec<ManaUnit> = units.clone();
                    units.extend(trigger.credited(option));
                    let mut kinds: Vec<_> = units
                        .iter()
                        .map(|u| (u.mana_type.index(), u.source_is_snow))
                        .collect();
                    kinds.sort_unstable();
                    if seen.insert(kinds) {
                        let mut modes: Vec<u32> = modes.clone();
                        modes.extend((options.len() > 1).then_some(mode));
                        next.push((modes, units));
                    }
                }
            }
            found = next;
        }
        found
    }

    pub(super) fn add_triggered_mana(
        &mut self,
        ctx: &mut ChoiceContext<'_>,
        p: PlayerId,
        tapped: ObjectId,
        triggers: Vec<TapTrigger>,
        produced: &[ManaType],
    ) -> Result<(), Interrupt> {
        for trigger in triggers {
            let options: Vec<_> = trigger.eligible(produced).collect();
            let selected = match options.as_slice() {
                [] => continue,
                [one] => *one,
                _ => {
                    let labels = options.iter().map(|o| o.mode.clone()).collect::<Vec<_>>();
                    let selected = Self::choose_outputs(ctx, p, trigger.source, &labels, 1)?;
                    let [i] = selected.as_slice() else {
                        return Err(failure("invalid triggered mana choice".into()));
                    };
                    *options
                        .get(*i as usize)
                        .ok_or_else(|| failure("invalid triggered mana mode".into()))?
                }
            };
            for unit in trigger.credited(selected) {
                self.mana_pool_mut(p).add(unit);
            }
            for instruction in &selected.mode.effect {
                if let Instruction::NativeEffect(call) = instruction {
                    self.game
                        .record_native(crate::native::NativeRecord::from_ast(call));
                }
            }
            if !trigger.tail.is_empty() {
                let mut context = self.linked_context(trigger.controller, trigger.source);
                context.that_player = Some(p);
                context
                    .bindings
                    .insert("$triggerSubject".into(), vec![Referent::Object(tapped)]);
                for instruction in &trigger.tail {
                    self.instruction(ctx, &context, instruction)?;
                }
            }
        }
        Ok(())
    }
}
