// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! CR 106.7. Resolve references to what lands could produce. A directed
//! cycle cannot create a type without a producer somewhere on the path.

use super::*;
use crate::interp::InterpEnv;
use fineprint_dsl::effect::{Instruction, InstructionMode};
use fineprint_dsl::expr::{PlayerSelectorAST, ReferenceAST};
use fineprint_dsl::mana::ManaSymbol;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Lands {
    Own,
    Opposing,
    Basic,
    Gate,
    /// One land, whoever controls it.
    Only(ObjectId),
}

/// Registration uses exactly the same validation as the live menu.
/// A color-only mode set omits C. No mode may change the source filter.
fn output_set(a: &ActivatedAbilityAST) -> Option<(Lands, &[InstructionMode])> {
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
    if !matches!(modes.len(), 5 | 6)
        || !matches!(
            a.cost.as_slice(),
            [CostAST::TapSource] | [CostAST::TapSource, CostAST::PayLife { .. }]
        )
    {
        return None;
    }
    let mut group = None;
    for (mode, symbol) in modes.iter().zip(["W", "U", "B", "R", "G", "C"]) {
        let [Instruction::NativeEffect(call)] = mode.effect.as_slice() else {
            return None;
        };
        if mode.targets.is_some()
            || mode.id != symbol
            || call.id != "native.mana.add"
            || call.version != 1
            || call.params.len() != 2
            || call.layers.is_some()
            || call.rule_kinds.is_some()
        {
            return None;
        }
        let (key, expected) = if symbol == "C" {
            ("mana", "{C}")
        } else {
            ("chosenColor", symbol)
        };
        if call.params.get(key)?.as_str()? != expected {
            return None;
        }
        let scope = match call.params.get("onlyProducedBy")?.as_str()? {
            "LAND_YOU_CONTROL" => Lands::Own,
            "LAND_OPPONENT_CONTROLS" => Lands::Opposing,
            "BASIC_LAND_YOU_CONTROL" => Lands::Basic,
            "GATE_YOU_CONTROL" => Lands::Gate,
            _ => return None,
        };
        if group.replace(scope).is_some_and(|old| old != scope) {
            return None;
        }
    }
    Some((group?, modes))
}

impl World {
    pub(super) fn land_output_set(a: &ActivatedAbilityAST) -> bool {
        output_set(a).is_some()
    }

    /// Bind at resolution. Keep WUBRGC order for replay, including a
    /// singleton (automatic) or empty set (no output and no prompt).
    pub(in crate::api::host) fn restricted_outputs(
        &self,
        player: PlayerId,
        a: &ActivatedAbilityAST,
    ) -> Option<Vec<InstructionMode>> {
        let Some((scope, modes)) = output_set(a) else {
            return self.leader_outputs(player, a);
        };
        let available = self.land_types(player, scope, modes.len() == 5);
        let mut choices = Vec::new();
        for (mode, ty) in modes.iter().zip(ManaType::ALL) {
            if available.contains(&ty) {
                let mut clean = mode.clone();
                let [Instruction::NativeEffect(n)] = clean.effect.as_mut_slice() else {
                    return None;
                };
                n.params.remove("onlyProducedBy");
                choices.push(clean);
            }
        }
        Some(choices)
    }

    /// CR 106.7. How many lands of the opponents of `player` could produce colorless mana.
    pub(in crate::api::host) fn opposing_colorless_lands(&self, player: PlayerId) -> i64 {
        let could = |&id: &ObjectId| {
            self.live_controller(id)
                .is_some_and(|p| self.opponents(player, p))
                && self
                    .land_types(player, Lands::Only(id), false)
                    .contains(&ManaType::Colorless)
        };
        let n = self.permanents.ids().iter().filter(|id| could(id)).count();
        i64::try_from(n).unwrap_or(i64::MAX)
    }

    /// CR 106.7. Whether the land `id` could produce mana of that type.
    pub(in crate::api::host) fn land_could_produce(&self, id: ObjectId, mana: ManaType) -> bool {
        self.live_controller(id)
            .is_some_and(|p| self.land_types(p, Lands::Only(id), false).contains(&mana))
    }

    // Costs, timing restrictions and existing tap status are deliberately
    // ignored. The live layer result accounts for gains, losses, type and
    // control changes. Every player/scope/color-mask tuple is visited once.
    fn land_types(&self, player: PlayerId, scope: Lands, colors_only: bool) -> BTreeSet<ManaType> {
        let mut result = BTreeSet::new();
        let mut seen = BTreeSet::new();
        let mut pending = vec![(player, scope, colors_only)];
        let ids = self.permanents.ids();
        let live = self.evaluated_permanents(&ids);
        while let Some(next) = pending.pop() {
            if !seen.insert(next) {
                continue;
            }
            let (p, scope, colors) = next;
            for &id in &ids {
                if self
                    .permanents
                    .get(id)
                    .is_none_or(|o| o.status().phased_out)
                {
                    continue;
                }
                let Some(view) = live.get(&id) else { continue };
                let Some(owner) = view.controller else {
                    continue;
                };
                let c = &view.characteristics;
                if !c.card_types.contains("Land")
                    || !match scope {
                        Lands::Own => owner == p,
                        Lands::Opposing => self.opponents(p, owner),
                        Lands::Gate => owner == p && c.subtypes.contains("Gate"),
                        Lands::Basic => owner == p && c.supertypes.contains("Basic"),
                        Lands::Only(one) => id == one,
                    }
                {
                    continue;
                }
                let mut outputs = BTreeSet::new();
                for ty in self.intrinsic_types(id, Some(view)) {
                    let mana = match ty {
                        "Plains" => ManaType::White,
                        "Island" => ManaType::Blue,
                        "Swamp" => ManaType::Black,
                        "Mountain" => ManaType::Red,
                        "Forest" => ManaType::Green,
                        _ => continue,
                    };
                    outputs.insert(mana);
                }
                for a in self.activated_abilities(id, Some(view)) {
                    if !self.matches_stored_color(id, &a) {
                        continue;
                    }
                    if let Some((group, choices)) = output_set(&a) {
                        pending.push((owner, group, colors || choices.len() == 5));
                    } else if let Some(choices) = self
                        .color_outputs(owner, id, &a)
                        .or_else(|| self.leader_outputs(owner, &a))
                    {
                        for mode in choices {
                            self.possible_mana(owner, id, &mode.effect, &mut outputs);
                        }
                    } else {
                        self.possible_mana(owner, id, &a.effect, &mut outputs);
                    }
                }
                for a in &c.abilities {
                    if let AbilityAST::Triggered(t) = a {
                        self.possible_mana(owner, id, &t.effect, &mut outputs);
                    }
                }
                if colors {
                    outputs.remove(&ManaType::Colorless);
                }
                result.extend(outputs);
            }
        }
        result
    }

    fn possible_mana(
        &self,
        player: PlayerId,
        source: ObjectId,
        effects: &[Instruction],
        types: &mut BTreeSet<ManaType>,
    ) {
        for op in effects {
            match op {
                Instruction::NativeEffect(n)
                    if n.id == "native.mana.add" || n.id == "native.mana.reveal_top" =>
                {
                    if let Some(output) = n.mana_production() {
                        types.extend(output.symbols.symbols().iter().filter_map(|s| match s {
                            ManaSymbol::Colored(c) => Some(ManaType::from_color(*c)),
                            ManaSymbol::Colorless => Some(ManaType::Colorless),
                            _ => None,
                        }));
                    }
                }
                Instruction::ChooseMode { modes, .. } => {
                    for m in modes {
                        self.possible_mana(player, source, &m.effect, types);
                    }
                }
                Instruction::May { body, .. } => self.possible_mana(player, source, body, types),
                Instruction::Repeat { times, body, .. } => {
                    let ctx = self.linked_context(player, source);
                    if crate::interp::eval_value(self, &ctx, times).is_ok_and(|n| n > 0) {
                        self.possible_mana(player, source, body, types);
                    }
                }
                _ => {}
            }
        }
    }
}
