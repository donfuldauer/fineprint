// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! CR 601.2b, 601.2f. Announce costs in written order, then choose reduction halves separately.
use super::*;
use crate::casting::*;
use crate::choice::*;
use crate::interp::InterpEnv;
use crate::layers::CostStages;
use fineprint_dsl::ability::CostAST;
use fineprint_dsl::mana::{ManaSymbol, Variable};

fn options(symbol: ManaSymbol, reduction: bool) -> Vec<(SymbolChoice, String)> {
    use ManaSymbol::*;
    use SymbolChoice::*;
    let life = (Life, "Pay 2 life".to_owned());
    let mut choices = match symbol {
        Hybrid(a, b) | HybridPhyrexian(a, b) => vec![
            (First, Colored(a).to_string()),
            (Second, Colored(b).to_string()),
        ],
        GenericHybrid(n, c) => vec![
            (First, Generic(n).to_string()),
            (Second, Colored(c).to_string()),
        ],
        ColorlessHybrid(c) => vec![
            (First, Colorless.to_string()),
            (Second, Colored(c).to_string()),
        ],
        Phyrexian(c) if !reduction => vec![(First, Colored(c).to_string()), life.clone()],
        _ => vec![],
    };
    if !reduction && matches!(symbol, HybridPhyrexian(..)) {
        choices.push(life);
    }
    choices
}

fn symbols(nodes: &[CostAST]) -> impl Iterator<Item = ManaSymbol> + '_ {
    nodes
        .iter()
        .flat_map(|node| match node {
            CostAST::PayMana { mana } => mana.symbols(),
            _ => &[],
        })
        .copied()
}

pub(super) fn labels(nodes: &[CostAST], reduction: bool) -> Vec<Vec<String>> {
    symbols(nodes)
        .map(|s| options(s, reduction))
        .filter(|v| !v.is_empty())
        .map(|slot| slot.into_iter().map(|(_, label)| label).collect())
        .collect()
}

pub(super) fn mode_label(nodes: &[CostAST]) -> String {
    nodes
        .iter()
        .map(|n| match n {
            CostAST::PayMana { mana } => mana.to_string(),
            _ => n.name().into(),
        })
        .collect::<Vec<_>>()
        .join(" + ")
}

fn unpayable() -> CostBasis {
    CostBasis {
        mana: ManaPart::Unpayable,
        phyrexian_life: 0,
        other: vec![],
    }
}

// Consume exactly one answer per hybrid or Phyrexian symbol, across every
// PayMana node. A mana-less alternative never swallows the first additional cost.
pub(super) fn bases(
    nodes: Vec<CostAST>,
    x: Option<u64>,
    answers: &mut std::slice::Iter<'_, u32>,
) -> Vec<CostBasis> {
    let mut bases = vec![];
    let mut other = vec![];
    for node in nodes {
        let CostAST::PayMana { mana } = node else {
            other.push(node);
            continue;
        };
        let mut choices = vec![];
        for &symbol in mana.symbols() {
            let slot = options(symbol, false);
            if !slot.is_empty() {
                let Some(&(choice, _)) = answers.next().and_then(|&i| slot.get(i as usize)) else {
                    return vec![unpayable()];
                };
                choices.push(choice);
            }
        }
        bases.push(
            CostBasis::from_mana_cost(Some(&mana), x, &choices, vec![])
                .unwrap_or_else(|_| unpayable()),
        );
    }
    if !other.is_empty() {
        bases.push(CostBasis::free(other));
    }
    bases
}

// Budget untrusted proposal products like the mode legality probe. Try all
// final options first too, so long strings of identical hybrids can use either color.
pub(super) fn any_assignment(
    slots: &[Vec<String>],
    costs: usize,
    mut check: impl FnMut(&[u32]) -> bool,
) -> bool {
    let mut digits = vec![0; slots.len()];
    if check(&digits) {
        return true;
    }
    if slots.is_empty() {
        return false;
    }
    let last: Vec<_> = slots.iter().map(|s| s.len() as u32 - 1).collect();
    if check(&last) {
        return true;
    }
    // Identical choices in the announced mana cost are interchangeable.
    // Visit each multiset once, so e.g. fourteen identical hybrids take
    // fifteen probes instead of 16384. Reduction stages are order-sensitive.
    let mut previous = BTreeMap::new();
    let predecessor: Vec<_> = slots
        .iter()
        .take(costs)
        .enumerate()
        .map(|(i, slot)| previous.insert(slot, i))
        .collect();
    for _ in 0..4096 {
        let Some(i) = (0..digits.len()).rev().find(|&i| digits[i] < last[i]) else {
            break;
        };
        digits[i] += 1;
        for j in i + 1..digits.len() {
            digits[j] = predecessor
                .get(j)
                .copied()
                .flatten()
                .map_or(0, |k| digits[k]);
        }
        if digits == last {
            break;
        }
        if check(&digits) {
            return true;
        }
    }
    false
}

pub(super) fn reduction_labels(stages: &CostStages) -> Vec<Vec<String>> {
    stages
        .reductions
        .iter()
        .flat_map(|r| labels(r.modification.cost.as_deref().unwrap_or_default(), true))
        .collect()
}

pub(super) fn set_halves(order: &mut [ReductionStep], answers: &[u32]) {
    for (half, &index) in order
        .iter_mut()
        .flat_map(|s| &mut s.hybrid_halves)
        .zip(answers)
    {
        *half = if index == 0 {
            SymbolChoice::First
        } else {
            SymbolChoice::Second
        };
    }
}

pub(super) fn ask_symbols(
    ctx: &mut ChoiceContext<'_>,
    p: PlayerId,
    id: ObjectId,
    slots: Vec<Vec<String>>,
    cr: &str,
) -> Result<Vec<u32>, Interrupt> {
    Ok(ask_mana(ctx, p, id, slots, None, cr)?.0)
}

pub(super) fn ask_mana(
    ctx: &mut ChoiceContext<'_>,
    p: PlayerId,
    id: ObjectId,
    slots: Vec<Vec<String>>,
    x_range: Option<(u64, u64)>,
    cr: &str,
) -> Result<(Vec<u32>, Option<u64>), Interrupt> {
    if slots.is_empty() && x_range.is_none() {
        return Ok((vec![], None));
    }
    let request = PendingChoiceRequest {
        request_id: ctx.next_request_id(),
        chooser: p,
        choice_type: ChoiceType::ChooseCostsAndX,
        reason: ChoiceReason {
            cr: cr.into(),
            source: Some(id),
        },
        min: 1,
        max: 1,
        hidden: false,
        reveal_to: vec![],
        default_on_timeout: ChoiceResponse::ConfigureCosts {
            alternative: None,
            additional: vec![],
            x: x_range.map(|(min, _)| min),
            symbol_options: vec![0; slots.len()],
            harmonize: None,
        },
        options: ChoiceOptions::Validator(ValidatorContract {
            min: 1,
            max: 1,
            rule: ValidatorRule::Payload,
        }),
        payload: ChoicePayload::ChooseCostsAndX {
            alternative_costs: vec![],
            additional_costs: vec![],
            x_range,
            symbol_slots: slots,
            harmonize_candidates: vec![],
        },
    };
    let answer = ctx.ask(request.clone())?;
    request.validate(&answer).map_err(failure)?;
    let ChoiceResponse::ConfigureCosts {
        symbol_options, x, ..
    } = answer
    else {
        return Err(failure("expected mana choices".into()));
    };
    Ok((symbol_options, x))
}

impl World {
    pub(super) fn entwine_cost(&self, req: &CastRequest) -> Option<String> {
        let rule = self
            .additional_rules(req)
            .into_iter()
            .find(|r| r.params.get("allModes").is_some_and(|v| v == true))?;
        Some(format!(
            "Entwine (all modes) {}",
            mode_label(rule.cost.as_deref().unwrap_or_default())
        ))
    }

    pub(super) fn extra_nodes(
        &self,
        req: &CastRequest,
        modes: &[u32],
        costs: &CostChoice,
    ) -> Vec<CostAST> {
        let mut extra = vec![];
        let rules = self.additional_rules(req);
        for &i in &costs.additional {
            if let Some(r) = super::payments::additional_at(&rules, i as usize) {
                extra.extend(r.cost.iter().flatten().cloned());
            }
        }
        for r in rules {
            for _ in 0..super::payments::automatic_payments(&r, modes.len()) {
                extra.extend(r.cost.iter().flatten().cloned());
            }
        }
        if !modes.is_empty()
            && let Some(set) = self.script(req).modes
        {
            for &i in modes {
                if let Some(mode) = set.modes.get(i as usize) {
                    extra.extend(mode.cost.iter().flatten().cloned());
                }
            }
        }
        extra
    }

    pub(super) fn announced_bases(
        &self,
        req: &CastRequest,
        prop: &Proposal,
    ) -> (CostBasis, Vec<CostBasis>) {
        // Entwine allows all modes in addition to the ordinary choice.
        // A partial selection beyond the printed maximum is never enough.
        if prop.modes.len() > 1
            && let Some(set) = self.script(req).modes
            && prop.modes.len() > set.max as usize
            && prop.modes.len() != set.modes.len()
        {
            return (unpayable(), vec![]);
        }
        let nodes = self.cost_nodes(req, prop.costs.alternative);
        let mut answers = prop.costs.symbol_options.iter();
        let free = matches!(req.kind, CastKind::Ability { .. })
            || prop.costs.alternative.is_some()
            || self
                .play
                .nested_cost
                .as_ref()
                .is_some_and(|(id, _)| *id == req.object)
            || matches!(&req.kind,CastKind::Spell{cast_mode,..} if cast_mode=="CASCADE");
        let mut parts = bases(nodes, prop.costs.x, &mut answers).into_iter();
        let mut basis = parts.next().unwrap_or_else(|| {
            if free {
                CostBasis::free(vec![])
            } else {
                unpayable()
            }
        });
        if let Some(id) = prop.costs.harmonize
            && let ManaPart::Payable(mana) = &mut basis.mana
        {
            let power = self.object(id).and_then(|o| o.power).unwrap_or(0);
            mana.generic = mana.generic.saturating_sub(power.max(0) as u64);
        }
        if matches!(req.kind, CastKind::Spell { .. })
            && let ManaPart::Payable(mana) = &mut basis.mana
        {
            mana.generic = mana.generic.saturating_add(self.command_tax(req.object));
        }
        let mut extra: Vec<_> = parts.collect();
        extra.extend(bases(
            self.extra_nodes(req, &prop.modes, &prop.costs),
            prop.costs.x,
            &mut answers,
        ));
        if answers.next().is_some() {
            basis = unpayable();
        }
        (basis, extra)
    }

    pub(super) fn announced_spec(&self, req: &CastRequest, modes: &[u32]) -> CostSpec {
        if super::resolve::face_down_cast(req).is_some() {
            return CostSpec::default();
        }
        let mut spec = self.keyword_cost_spec(req);
        let all = CostChoice {
            additional: (0..spec.additional_costs.len() as u32).collect(),
            ..Default::default()
        };
        let has_x =
            |nodes: &[CostAST]| symbols(nodes).any(|s| s == ManaSymbol::Variable(Variable::X));
        if has_x(&self.extra_nodes(req, modes, &all))
            || (0..spec.alternative_costs.len().max(1))
                .any(|i| has_x(&self.cost_nodes(req, Some(i as u32))))
        {
            let mana = self.available_pool(req.caster, None).len() as u64;
            let discounts = self
                .spell_stages(req, req.object)
                .reductions
                .iter()
                .flat_map(|r| symbols(r.modification.cost.as_deref().unwrap_or_default()))
                .map(|s| match s {
                    ManaSymbol::Generic(n) | ManaSymbol::GenericHybrid(n, _) => u64::from(n),
                    _ => 1,
                })
                .fold(0u64, u64::saturating_add);
            spec.x_range = Some((
                0,
                mana.saturating_add(discounts)
                    .saturating_add(self.method_capacity(req)),
            ));
        }
        // CR 107.3b. A free or alternate cast replacing a printed X
        // cannot choose a positive value without an X in the substitute cost.
        if let CastKind::Spell { face_index, .. } = req.kind
            && self
                .face_at(req.object, face_index)
                .and_then(|f| f.mana_cost.as_ref())
                .is_some_and(|m| m.symbols().contains(&ManaSymbol::Variable(Variable::X)))
            && !(0..spec.alternative_costs.len().max(1))
                .any(|i| has_x(&self.cost_nodes(req, Some(i as u32))))
        {
            spec.x_range = Some((0, 0));
        }
        spec.symbol_slots = self.symbol_slots(req, modes, &CostChoice::default());
        spec
    }
}
