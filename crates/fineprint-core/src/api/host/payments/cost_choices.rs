// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Costs whose parts depend on what else is announced: one of several additional costs, an X that
//! only an additional cost has, evidence for the targets, and mana of different colors for X
//! (CR 601.2b, 601.2c, 601.2f). Also mana that is equal to a mana cost (CR 106).

use super::*;
use crate::mana::ManaType;
use fineprint_dsl::ability::StaticEffect;
use serde_json::Value;

/// The member of optional additional costs of which exactly one is paid: the name that they share.
pub(super) const EXACTLY_ONE: &str = "exactlyOneOf";

/// The shared name of an additional cost of which exactly one has to be paid.
pub(super) fn one_of(rule: &RuleModification) -> Option<&str> {
    let name = rule.params.get(EXACTLY_ONE)?.as_str()?;
    (!name.is_empty()
        && rule.params.len() == 3
        && rule.params.get("optional").is_some_and(|v| *v == true)
        && rule.params.contains_key("keyword")
        && rule.fallback_cost.is_none()
        && rule.cost.as_ref().is_some_and(|c| !c.is_empty()))
    .then_some(name)
}

/// The least X that `rule` allows with the `chosen` additional costs, if it says anything of them.
fn least_with(rule: &RuleModification, chosen: &[&RuleModification]) -> Option<u64> {
    let name = rule.params.get(super::super::symbols::IF_ADDITIONAL)?;
    let paid = |r: &&RuleModification| r.params.get("keyword") == Some(name);
    chosen.iter().any(paid).then_some(())?;
    rule.params.get("xMin")?.as_u64()
}

/// The rules of `face` about its own X.
fn x_rules(face: &CardFaceDSL) -> impl Iterator<Item = &RuleModification> {
    let effects = face.abilities.iter().flat_map(|a| match a {
        AbilityAST::Static(a) => a.effects.as_slice(),
        _ => &[],
    });
    effects.filter_map(|e| match e {
        StaticEffect::Rule(rule) if super::super::symbols::states_x(rule) => Some(rule),
        _ => None,
    })
}

/// CR 107.3a, 106.6. The tag for "spend only colored mana on X, no more than one mana of each
/// color", if `face` says so and its mana cost or a paid kicker has the X.
pub(super) fn distinct_tag(face: &CardFaceDSL, x: Option<u64>, kicked: bool) -> Option<String> {
    let x = x.filter(|x| *x > 0)?;
    let limited = x_rules(face).any(|rule| {
        let only = rule.params.get("xOnly").and_then(Value::as_str);
        only == Some(super::super::symbols::EACH_COLOR_ONCE)
    });
    let printed = face.mana_cost.as_ref();
    let own = printed.is_some_and(|mana| super::super::symbols::mana_x_count(mana) > 0);
    (limited && (own || kicked)).then(|| crate::mana::distinct_colors_tag(x))
}

impl World {
    /// The tag of [`distinct_tag`] for a cost that is only proposed.
    pub(super) fn distinct_colors(&self, req: &CastRequest, costs: &CostChoice) -> Option<String> {
        costs.x.filter(|x| *x > 0)?;
        let CastKind::Spell {
            face_index,
            cast_mode,
        } = &req.kind
        else {
            return None;
        };
        let face = self.spell_face(req.object, *face_index, cast_mode)?;
        x_rules(face).next()?;
        let rules = self.additional_rules(req);
        let kicked = costs
            .additional
            .iter()
            .any(|&slot| additional_at(&rules, slot as usize).is_some_and(kicker_payment));
        distinct_tag(face, costs.x, kicked)
    }

    /// CR 601.2b, 601.2h. Whether the announced costs break a rule about them: not exactly one of
    /// the additional costs that share a name, or too small an X for a cost that is paid.
    pub(in crate::api::host) fn breaks_cost_law(
        &self,
        req: &CastRequest,
        costs: &CostChoice,
    ) -> bool {
        let CastKind::Spell {
            face_index,
            cast_mode,
        } = &req.kind
        else {
            return false;
        };
        let rules = self.additional_rules(req);
        let chosen: Vec<_> = costs
            .additional
            .iter()
            .filter_map(|&slot| additional_at(&rules, slot as usize))
            .collect();
        let picked = |name: &str| chosen.iter().filter(|r| one_of(r) == Some(name)).count();
        if rules
            .iter()
            .filter_map(one_of)
            .any(|name| picked(name) != 1)
        {
            return true;
        }
        let Some(face) = self.spell_face(req.object, *face_index, cast_mode) else {
            return false;
        };
        x_rules(face)
            .any(|rule| least_with(rule, &chosen).is_some_and(|least| costs.x.unwrap_or(0) < least))
    }

    /// CR 107.3a. The least X from `low` on that the spell allows with the `additional` costs.
    pub(super) fn least_x(&self, req: &CastRequest, additional: &[u32], low: u64) -> u64 {
        let CastKind::Spell {
            cast_mode,
            face_index,
        } = &req.kind
        else {
            return low;
        };
        let Some(face) = self.spell_face(req.object, *face_index, cast_mode) else {
            return low;
        };
        let rules = self.additional_rules(req);
        let chosen: Vec<_> = additional
            .iter()
            .filter_map(|&slot| additional_at(&rules, slot as usize))
            .collect();
        let needed = x_rules(face).filter_map(|rule| least_with(rule, &chosen));
        needed.fold(low, u64::max)
    }

    /// CR 601.2c, 601.2f, 701.59a. Fixes how much evidence is collected, if that is counted. The
    /// value can read the announced targets.
    pub(in crate::api::host) fn settle_evidence(
        &self,
        req: &CastRequest,
        prop: &Proposal,
        parts: &mut [CostBasis],
    ) {
        let counted = |node: &CostAST| {
            matches!(node, CostAST::CollectEvidence { n }
                if !matches!(n, ValueExpressionAST::Literal(_) | ValueExpressionAST::X))
        };
        let nodes = parts.iter_mut().flat_map(|part| &mut part.other);
        let mut ctx = None;
        for node in nodes.filter(|node| counted(node)) {
            let ctx = ctx.get_or_insert_with(|| {
                let mut ctx = self.linked_context(req.caster, req.object);
                let slots = self.script(req).select(&prop.modes).slots;
                for (slot, targets) in slots.iter().zip(&prop.targets) {
                    for target in targets {
                        let target = match target {
                            ChoiceTarget::Player(p) => Referent::Player(*p),
                            ChoiceTarget::Object(id) => Referent::Object(*id),
                        };
                        ctx.add_target(slot.slot as usize, target);
                    }
                }
                ctx
            });
            if let CostAST::CollectEvidence { n } = node {
                // Without its targets it is not known yet, and counts nothing.
                let value = eval_value(self, ctx, n).unwrap_or(0).max(0);
                *n = ValueExpressionAST::Literal(value);
            }
        }
    }

    /// CR 106, 107.4. Adds mana equal to the mana cost of an object. Its player chooses for each
    /// symbol with two halves. {X} is 0 there (CR 107.3).
    pub(in crate::api::host) fn add_mana_of_cost(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        params: &BTreeMap<String, Value>,
    ) -> Result<(), Interrupt> {
        let invalid = || failure("native.mana.add_cost_of: an object, and a player or none".into());
        let known = |key: &String| matches!(key.as_str(), "object" | "player");
        let raw = params.get("object").filter(|_| params.keys().all(known));
        let raw = raw.ok_or_else(invalid)?;
        let selector: ObjectSelectorAST =
            serde_json::from_value(raw.clone()).map_err(|_| invalid())?;
        let source = ctx.source.ok_or_else(invalid)?;
        let players = match params.get("player") {
            None => vec![ctx.controller],
            Some(raw) => {
                let sel = serde_json::from_value(raw.clone()).map_err(|_| invalid())?;
                let found = crate::interp::resolve_players(self, ctx, &sel);
                found.map_err(|_| invalid())?.items
            }
        };
        let objects = select_objects(self, ctx, &selector).map_err(|_| invalid())?;
        let costs: Vec<_> = objects
            .items
            .into_iter()
            .filter_map(|id| self.object(id).or_else(|| self.lki(id)))
            .filter_map(|view| view.characteristics.mana_cost)
            .collect();
        let snow = self.is_snow(source);
        let origins = self.mana_origins(source);
        for p in players {
            for symbol in costs.iter().flat_map(|cost| cost.symbols()) {
                let colored = |c: Color| (vec![ManaType::from_color(c)], c.letter().to_string());
                let plain = |n: u32| {
                    let n = usize::try_from(n).unwrap_or(0);
                    let units =
                        vec![ManaType::Colorless; n.min(super::super::play::MAX_MANA_UNITS)];
                    (units, format!("{{{n}}}"))
                };
                let mut ways = match *symbol {
                    ManaSymbol::Generic(n) => vec![plain(n)],
                    ManaSymbol::Colored(c) | ManaSymbol::LifePaid(c) => vec![colored(c)],
                    ManaSymbol::Colorless | ManaSymbol::Snow => vec![plain(1)],
                    ManaSymbol::Hybrid(a, b) | ManaSymbol::HybridLifePaid(a, b) => {
                        vec![colored(a), colored(b)]
                    }
                    ManaSymbol::GenericHybrid(n, c) => vec![plain(n), colored(c)],
                    ManaSymbol::ColorlessHybrid(c) => vec![plain(1), colored(c)],
                    ManaSymbol::Variable(_) => continue,
                };
                let index = if ways.len() > 1 {
                    let labels = ways.iter().map(|(_, label)| label.clone()).collect();
                    let picks = Self::payment_modes(choices, p, source, "CR 107.4e", labels, 1)?;
                    picks.first().map_or(0, |pick| *pick as usize)
                } else {
                    0
                };
                if index >= ways.len() {
                    return Err(invalid());
                }
                for mana in ways.swap_remove(index).0 {
                    let mut unit = ManaUnit::new(mana, source);
                    unit.riders.extend(origins.iter().cloned());
                    let unit = if snow { unit.snow() } else { unit };
                    self.mana_pool_mut(p).add(unit);
                }
            }
        }
        self.refresh_unspent()
    }
}
