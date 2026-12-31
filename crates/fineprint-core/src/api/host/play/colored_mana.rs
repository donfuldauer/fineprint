// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! CR 105.4, 106.1b, 605.3b. Resolve the choice of color using the
//! public objects present after payment. An empty set adds no mana.

use super::*;
use crate::interp::{InterpEnv, select_objects};
use fineprint_dsl::effect::{Instruction, InstructionMode};
use fineprint_dsl::expr::{
    ObjectSelectorAST, PlayerAttr, PlayerSelectorAST, ReferenceAST, ValueExpressionAST, WordRef,
};
use fineprint_dsl::mana::Color;

enum SourceColors {
    Among {
        selector: ObjectSelectorAST,
        each: bool,
    },
    Devotion,
}

// Only the five complete color branches constitute a dynamic choice.
// Check the common selector and the color actually paid by each branch.
fn palette(a: &ActivatedAbilityAST) -> Option<(SourceColors, &[InstructionMode])> {
    let [
        Instruction::ChooseMode {
            random: None,
            hidden: None,
            chooser: PlayerSelectorAST::Ref(ReferenceAST::Controller),
            min: 1,
            max: 1,
            modes,
        },
    ] = a.effect.as_slice()
    else {
        return None;
    };
    if modes.len() != 5
        || !matches!(
            a.cost.as_slice(),
            [CostAST::TapSource]
                | [CostAST::PayMana { .. }, CostAST::TapSource]
                | [CostAST::TapSource, CostAST::PayLife { .. }]
        )
    {
        return None;
    }
    let mut scope = None;
    for ((mode, color), word) in modes
        .iter()
        .zip(Color::ALL)
        .zip(["white", "blue", "black", "red", "green"])
    {
        let (body, devotion) = match mode.effect.as_slice() {
            [
                Instruction::Repeat {
                    with_x: None,
                    times:
                        ValueExpressionAST::PlayerAttr {
                            reference: ReferenceAST::Controller,
                            attr: PlayerAttr::Devotion(words),
                        },
                    body,
                },
            ] if matches!(words.as_slice(),[WordRef::Name(name)] if name==word) => {
                (body.as_slice(), true)
            }
            // The same amount of any one color, for each opponent attacked this turn (CR 508.6).
            [
                Instruction::Repeat {
                    with_x: None,
                    times: ValueExpressionAST::Memory(key),
                    body,
                },
            ] if key == "controller.attackedOpponents" => (body.as_slice(), true),
            effect => (effect, false),
        };
        let [Instruction::NativeEffect(call)] = body else {
            return None;
        };
        if mode.targets.is_some()
            || mode.id != color.letter().to_string()
            || call.id != "native.mana.add"
            || call.version != 1
            || call.layers.is_some()
            || call.rule_kinds.is_some()
            || call.params.len() != if devotion { 1 } else { 2 }
            || call.params.get("chosenColor")?.as_str()? != mode.id
        {
            return None;
        }
        let current = if devotion {
            None
        } else if let Some(raw) = call.params.get("eachColorAmong") {
            Some((true, raw))
        } else {
            Some((false, call.params.get("colorAmong")?))
        };
        if scope
            .replace(current)
            .is_some_and(|previous| previous != current)
        {
            return None;
        }
    }
    let filter = match scope? {
        None => SourceColors::Devotion,
        Some((each, raw)) => {
            let selector = serde_json::from_value(raw.clone()).ok()?;
            let ObjectSelectorAST::Filter(f) = &selector else {
                return None;
            };
            if !matches!(
                f.zones.as_deref(),
                Some([Zone::Battlefield] | [Zone::Graveyard] | [Zone::Exile])
            ) || f.count.is_some()
                || f.ordering.is_some()
                || f.predicate.is_none()
            {
                return None;
            }
            SourceColors::Among { selector, each }
        }
    };
    Some((filter, modes))
}

impl World {
    pub(super) fn color_output_set(a: &ActivatedAbilityAST) -> bool {
        palette(a).is_some()
    }

    pub(super) fn color_outputs(
        &self,
        player: PlayerId,
        id: ObjectId,
        a: &ActivatedAbilityAST,
    ) -> Option<Vec<InstructionMode>> {
        let (scope, modes) = palette(a)?;
        let SourceColors::Among { selector, each } = scope else {
            let ctx = self.linked_context(player, id);
            let mut choices = modes.to_vec();
            for mode in &mut choices {
                let [Instruction::Repeat { times, .. }] = mode.effect.as_mut_slice() else {
                    return None;
                };
                *times =
                    ValueExpressionAST::Literal(crate::interp::eval_value(self, &ctx, times).ok()?);
            }
            return Some(choices);
        };
        let ctx = self.linked_context(player, id);
        let colors = select_objects(self, &ctx, &selector)
            .ok()?
            .items
            .into_iter()
            .filter_map(|o| self.object(o))
            .fold(0u8, |mask, view| mask | view.characteristics.colors.bits());
        let mut choices: Vec<InstructionMode> = Vec::new();
        for (mode, color) in modes.iter().zip(Color::ALL) {
            if crate::objects::color_mask(color).bits() & colors == 0 {
                continue;
            }
            let mut clean = mode.clone();
            let [Instruction::NativeEffect(call)] = clean.effect.as_mut_slice() else {
                return None;
            };
            call.params
                .remove(if each { "eachColorAmong" } else { "colorAmong" });
            if each && let Some(output) = choices.first_mut() {
                output.effect.extend(clean.effect);
            } else {
                choices.push(clean);
            }
        }
        Some(choices)
    }

    pub(in crate::api::host) fn bound_mana_modes(
        &self,
        player: PlayerId,
        id: ObjectId,
        a: &ActivatedAbilityAST,
    ) -> Option<Vec<InstructionMode>> {
        self.color_outputs(player, id, a)
            .or_else(|| self.restricted_outputs(player, Some(id), a))
    }

    // A tap can itself change the color set. Use a private post-tap
    // view for previews. Re-evaluate after the actual activation cost.
    pub(in crate::api::host) fn preview_mana_modes(
        &self,
        player: PlayerId,
        id: ObjectId,
        a: &ActivatedAbilityAST,
    ) -> Option<Vec<InstructionMode>> {
        if Self::color_output_set(a) && self.permanents.get(id).is_some_and(|o| !o.status().tapped)
        {
            let mut after = self.clone();
            after.permanents.set_tapped(id, true).ok()?;
            return after.color_outputs(player, id, a);
        }
        self.bound_mana_modes(player, id, a)
    }

    pub(in crate::api::host) fn mode_units(
        &self,
        p: PlayerId,
        id: ObjectId,
        mode: &InstructionMode,
    ) -> Option<Vec<ManaType>> {
        if let [
            Instruction::Repeat {
                times,
                body,
                with_x: None,
            },
        ] = mode.effect.as_slice()
        {
            return self
                .counted_units(p, id, times, &Self::fixed_units(body).ok()?)
                .map(|(units, _)| units);
        }
        Self::fixed_units(Self::mode_mana(&mode.effect)).ok()
    }
}
