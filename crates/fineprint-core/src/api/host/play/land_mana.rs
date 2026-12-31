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
    let mut raised = None;
    for (mode, symbol) in modes.iter().zip(["W", "U", "B", "R", "G", "C"]) {
        let [Instruction::NativeEffect(call)] = mode.effect.as_slice() else {
            return None;
        };
        if mode.targets.is_some()
            || mode.id != symbol
            || call.id != "native.mana.add"
            || call.version != 1
            || call.params.len() != 2 + usize::from(call.params.contains_key(IF_COUNTER))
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
        let more = call.params.get(IF_COUNTER);
        if more.is_some_and(|raw| if_counter(raw).is_none())
            || raised.replace(more).is_some_and(|old| old != more)
        {
            return None;
        }
    }
    Some((group?, modes))
}

/// "If this has a counter of that kind on it, add that much of that type instead."
const IF_COUNTER: &str = "amountIfCounter";

/// The kind of counter and the amount of `{"kind":KIND,"amount":n}`.
fn if_counter(raw: &serde_json::Value) -> Option<(&str, i64)> {
    let fields = raw.as_object().filter(|fields| fields.len() == 2)?;
    let kind = fields
        .get("kind")?
        .as_str()
        .filter(|kind| !kind.is_empty())?;
    let amount = fields.get("amount")?.as_i64()?;
    (2..=100).contains(&amount).then_some((kind, amount))
}

/// What an ability with one output makes that its costs or the pool settle (member `made`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::api::host) enum Made {
    /// As much of each type as is unspent once the costs are paid.
    Unspent,
    /// One mana of a type that the land sacrificed for the cost could produce.
    SacrificedLand,
    /// One mana of a type that the land untapped for the cost could produce.
    UntappedLand,
    /// A chosen player adds one mana of any color of their choice.
    ChosenPlayersColor,
    /// First a counter of this kind is put on the source. Then one color, as much as there are.
    CounterThenColor(String),
    /// As much as the X of the cost: each of any color, or all of one color, and that much life.
    PaidX { each: bool, gain_life: bool },
    /// What was noted for the source; only for the last card linked by this name, if it has one.
    Noted { only_last: Option<String> },
}

impl Made {
    /// Reads `made` and its own members; `None` if one is missing, unknown or malformed.
    fn read(params: &BTreeMap<String, serde_json::Value>) -> Option<Made> {
        // `mana` stands for one unit of whatever is made.
        if params.get("mana")?.as_str()? != "{C}" {
            return None;
        }
        let mut left = params.len() - 2;
        let mut word = |key: &str| match params.get(key) {
            None => Some(None),
            Some(raw) => {
                left -= 1;
                let text = raw.as_str().filter(|text| !text.is_empty())?;
                Some(Some(text.to_owned()))
            }
        };
        let made = match params.get("made")?.as_str()? {
            "AS_UNSPENT" => Made::Unspent,
            "SACRIFICED_LAND" => Made::SacrificedLand,
            "UNTAPPED_LAND" => Made::UntappedLand,
            "CHOSEN_PLAYERS_COLOR" => Made::ChosenPlayersColor,
            "COLOR_FOR_EACH_COUNTER" => Made::CounterThenColor(word("putCounter")??),
            "X_OF_ANY_COLORS" => Made::PaidX {
                each: true,
                gain_life: false,
            },
            "X_OF_ONE_COLOR" => {
                let gain_life = match params.get("gainLife") {
                    None => false,
                    Some(raw) => {
                        left -= 1;
                        raw.as_bool().filter(|gains| *gains)?
                    }
                };
                Made::PaidX {
                    each: false,
                    gain_life,
                }
            }
            "AS_NOTED" => Made::Noted {
                only_last: word("onlyLastLinked")?,
            },
            _ => return None,
        };
        (left == 0).then_some(made)
    }

    /// Whether the player who adds the mana picks its color.
    fn any_color(&self) -> bool {
        matches!(
            self,
            Made::ChosenPlayersColor | Made::CounterThenColor(_) | Made::PaidX { .. }
        )
    }
}

/// CR 107.3a. `costs` with `x` in the place of their X, if exactly one item has an X that a mana
/// ability can announce: mana, or a number of objects to sacrifice.
pub(in crate::api::host) fn with_paid_x(costs: &[CostAST], x: u64) -> Option<Vec<CostAST>> {
    use fineprint_dsl::expr::ValueExpressionAST as V;
    use fineprint_dsl::mana::Variable;
    let mut out = costs.to_vec();
    let mut found = 0;
    for cost in &mut out {
        match cost {
            CostAST::PayMana { mana } => {
                let mut symbols = mana.symbols().to_vec();
                for symbol in &mut symbols {
                    if *symbol == ManaSymbol::Variable(Variable::X) {
                        *symbol = ManaSymbol::Generic(u32::try_from(x).ok()?);
                        found += 1;
                    }
                }
                *mana = fineprint_dsl::mana::ManaCostDSL::new(symbols).ok()?;
            }
            CostAST::Sacrifice {
                selector: ObjectSelectorAST::Filter(_),
                count,
            } if *count == V::X => {
                *count = V::Literal(i64::try_from(x).ok()?);
                found += 1;
            }
            _ => {}
        }
    }
    (found == 1).then_some(out)
}

/// Who else than the controller gets the mana of an ability with one output (member `recipient`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::api::host) enum Recipient {
    AllPlayers,
    ChosenPlayer,
}

/// An output of its own kind: the one instruction of an ability, with one more member.
pub(in crate::api::host) enum OwnOutput {
    Made(Made),
    For(Recipient, fineprint_dsl::effect::NativeEffectAST),
}

impl World {
    /// CR 605.3b. The output of `a` that `made` or `recipient` describes.
    pub(in crate::api::host) fn own_output(a: &ActivatedAbilityAST) -> Option<OwnOutput> {
        let [Instruction::NativeEffect(call)] = a.effect.as_slice() else {
            return None;
        };
        if call.id != "native.mana.add" || call.version != 1 {
            return None;
        }
        if call.params.contains_key("made") {
            let made = Made::read(&call.params)?;
            let single = |c: &&CostAST| {
                use fineprint_dsl::expr::ValueExpressionAST::Literal;
                match c {
                    CostAST::Sacrifice { count, .. } => {
                        made == Made::SacrificedLand && *count == Literal(1)
                    }
                    CostAST::UntapObjects { count, .. } => {
                        made == Made::UntappedLand && *count == Literal(1)
                    }
                    _ => false,
                }
            };
            let fits = match &made {
                Made::SacrificedLand | Made::UntappedLand => {
                    a.cost.iter().filter(single).count() == 1
                }
                Made::PaidX { .. } => with_paid_x(&a.cost, 1).is_some(),
                _ => true,
            };
            return fits.then_some(OwnOutput::Made(made));
        }
        let who = match call.params.get("recipient")?.as_str()? {
            "ALL_PLAYERS" => Recipient::AllPlayers,
            "CHOSEN_PLAYER" => Recipient::ChosenPlayer,
            _ => return None,
        };
        let mut plain = call.clone();
        plain.params.remove("recipient");
        Some(OwnOutput::For(who, plain))
    }

    /// CR 106.7. The lands that `player` controls, or all lands, and what each could produce.
    pub(in crate::api::host) fn lands_and_types(
        &self,
        player: Option<PlayerId>,
    ) -> BTreeMap<ObjectId, BTreeSet<ManaType>> {
        let ids = self.permanents.ids();
        ids.into_iter()
            .filter_map(|id| Some((id, self.live_controller(id)?)))
            .filter(|(_, controller)| player.is_none_or(|p| p == *controller))
            .filter(|(id, _)| {
                self.object(*id)
                    .is_some_and(|view| view.characteristics.card_types.contains("Land"))
            })
            .map(|(id, p)| (id, self.land_types(p, Lands::Only(id), false)))
            .collect()
    }

    pub(super) fn land_output_set(a: &ActivatedAbilityAST) -> bool {
        output_set(a).is_some()
    }

    /// Bind at resolution. Keep WUBRGC order for replay, including a
    /// singleton (automatic) or empty set (no output and no prompt).
    pub(in crate::api::host) fn restricted_outputs(
        &self,
        player: PlayerId,
        id: Option<ObjectId>,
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
                if let Some(raw) = n.params.remove(IF_COUNTER)
                    && let Some((kind, amount)) = if_counter(&raw)
                    && id.is_some_and(|id| self.events.markers().counter(id, kind) > 0)
                {
                    n.params.insert("amount".into(), amount.into());
                }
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
                    let free = n.params.contains_key("made")
                        && Made::read(&n.params).is_some_and(|made| made.any_color());
                    if free {
                        let colored = |t: &ManaType| *t != ManaType::Colorless;
                        types.extend(ManaType::ALL.into_iter().filter(colored));
                    } else if let Some(output) = n.mana_production() {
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
