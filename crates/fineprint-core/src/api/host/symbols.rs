// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! CR 601.2b, 601.2f. Announce costs in written order, then choose reduction halves separately.
use super::*;
use crate::casting::*;
use crate::choice::*;
use crate::layers::CostStages;
use fineprint_dsl::ability::CostAST;
use fineprint_dsl::mana::{ManaCostDSL, ManaSymbol, Variable};

fn options(symbol: ManaSymbol, reduction: bool) -> Vec<(SymbolChoice, String)> {
    use ManaSymbol::*;
    use SymbolChoice::*;
    let life = (Life, "Pay 2 life".to_owned());
    let mut choices = match symbol {
        Hybrid(a, b) | HybridLifePaid(a, b) => vec![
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
        LifePaid(c) if !reduction => vec![(First, Colored(c).to_string()), life.clone()],
        _ => vec![],
    };
    if !reduction && matches!(symbol, HybridLifePaid(..)) {
        choices.push(life);
    }
    choices
}

// The symbols of every mana payment in written order: PAY_MANA items and, also inside COMPOSITE,
// waterbend items (CR 601.2b, 701.67a).
fn symbols(nodes: &[CostAST]) -> impl Iterator<Item = ManaSymbol> + '_ {
    fn visit<'a>(node: &'a CostAST, top: bool, out: &mut Vec<&'a [ManaSymbol]>) {
        match node {
            CostAST::PayMana { mana } if top => out.push(mana.symbols()),
            CostAST::Waterbend { mana } => out.push(mana.symbols()),
            CostAST::Composite { costs } => {
                costs.iter().for_each(|cost| visit(cost, false, out));
            }
            _ => {}
        }
    }
    let mut found = Vec::new();
    nodes.iter().for_each(|node| visit(node, true, &mut found));
    found.into_iter().flatten().copied()
}

fn is_x(symbol: ManaSymbol) -> bool {
    symbol == ManaSymbol::Variable(Variable::X)
}

/// Whether this mana cost has an {X}.
pub(super) fn mana_has_x(mana: &fineprint_dsl::mana::ManaCostDSL) -> bool {
    mana.symbols().iter().copied().any(is_x)
}

/// Whether an {X} in these costs has to be announced (CR 107.3a).
pub(super) fn has_x(nodes: &[CostAST]) -> bool {
    symbols(nodes).any(is_x)
}

/// Whether these costs contain a waterbend item, also inside COMPOSITE.
pub(super) fn has_waterbend(nodes: &[CostAST]) -> bool {
    nodes.iter().any(|node| match node {
        CostAST::Waterbend { .. } => true,
        CostAST::Composite { costs } => has_waterbend(costs),
        _ => false,
    })
}

/// The most mana a symbol of a cost reduction can take off.
pub(super) fn amount(symbol: ManaSymbol) -> u64 {
    match symbol {
        ManaSymbol::Generic(n) | ManaSymbol::GenericHybrid(n, _) => u64::from(n),
        _ => 1,
    }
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
        life_payment: 0,
        other: vec![],
    }
}

// The announced choices for one mana cost: one per hybrid or LifePaid symbol.
fn choices(
    mana: &ManaCostDSL,
    answers: &mut std::slice::Iter<'_, u32>,
) -> Option<Vec<SymbolChoice>> {
    let mut choices = vec![];
    for &symbol in mana.symbols() {
        let slot = options(symbol, false);
        if !slot.is_empty() {
            let &index = answers.next()?;
            choices.push(slot.get(index as usize)?.0);
        }
    }
    Some(choices)
}

// CR 601.2b, 701.67a. Replaces X and the hybrid and LifePaid symbols of every waterbend item in
// `node` with what was announced. Returns the life announced for LifePaid symbols.
fn announce_waterbend(
    node: &mut CostAST,
    x: Option<u64>,
    answers: &mut std::slice::Iter<'_, u32>,
) -> Option<u64> {
    match node {
        CostAST::Waterbend { mana }
            if mana
                .symbols()
                .iter()
                .any(|&s| is_x(s) || !options(s, false).is_empty()) =>
        {
            let choices = choices(mana, answers)?;
            let basis = CostBasis::from_mana_cost(Some(mana), x, &choices, vec![]).ok()?;
            let ManaPart::Payable(component) = basis.mana else {
                return None;
            };
            *mana = component.to_mana_cost().ok()?;
            Some(basis.life_payment)
        }
        CostAST::Composite { costs } => costs.iter_mut().try_fold(0u64, |life, cost| {
            Some(life.saturating_add(announce_waterbend(cost, x, answers)?))
        }),
        _ => Some(0),
    }
}

// Consume exactly one answer per hybrid or LifePaid symbol, across every
// PayMana node and waterbend item. A mana-less alternative never swallows the first additional cost.
pub(super) fn bases(
    nodes: Vec<CostAST>,
    x: Option<u64>,
    answers: &mut std::slice::Iter<'_, u32>,
) -> Vec<CostBasis> {
    let mut bases = vec![];
    let mut other = vec![];
    let mut other_life = 0u64;
    for mut node in nodes {
        let CostAST::PayMana { mana } = node else {
            let Some(life) = announce_waterbend(&mut node, x, answers) else {
                return vec![unpayable()];
            };
            other_life = other_life.saturating_add(life);
            other.push(node);
            continue;
        };
        let Some(choices) = choices(&mana, answers) else {
            return vec![unpayable()];
        };
        bases.push(
            CostBasis::from_mana_cost(Some(&mana), x, &choices, vec![])
                .unwrap_or_else(|_| unpayable()),
        );
    }
    if !other.is_empty() {
        bases.push(CostBasis {
            life_payment: other_life,
            ..CostBasis::free(other)
        });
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

    /// The most mana `p` can make now, plus the permanents that can be tapped for a waterbend
    /// item of `nodes` (CR 107.3a, 701.67a).
    pub(super) fn x_capacity(&self, p: PlayerId, nodes: &[CostAST]) -> u64 {
        let mut n = self.available_pool(p, None).len();
        if has_waterbend(nodes) {
            n += self.waterbend_tappers(p).len();
        }
        n as u64
    }

    pub(super) fn announced_spec(&self, req: &CastRequest, modes: &[u32]) -> CostSpec {
        let mut spec = self.cost_announcement(req, modes);
        // CR 107.3f, 601.2b. No cost has the X that the targets or the division need.
        if spec.x_range.is_none() && self.needs_announced_x(req, modes) {
            spec.x_range = Some((0, self.greatest_announced_x(req, modes)));
        }
        spec
    }

    /// The announcement of the costs alone, with the X that one of them has.
    pub(super) fn cost_announcement(&self, req: &CastRequest, modes: &[u32]) -> CostSpec {
        if super::resolve::face_down_cast(req).is_some() {
            return CostSpec::default();
        }
        let mut spec = self.keyword_cost_spec(req);
        let all = CostChoice {
            additional: (0..spec.additional_costs.len() as u32).collect(),
            ..Default::default()
        };
        let mut nodes = self.extra_nodes(req, modes, &all);
        for i in 0..spec.alternative_costs.len().max(1) {
            nodes.extend(self.cost_nodes(req, Some(i as u32)));
        }
        if has_x(&nodes) {
            let mana = self.x_capacity(req.caster, &nodes);
            let discounts = self
                .spell_stages(req, req.object)
                .reductions
                .iter()
                .flat_map(|r| symbols(r.modification.cost.as_deref().unwrap_or_default()))
                .map(amount)
                .fold(0u64, u64::saturating_add)
                .saturating_add(self.announced_discount(req, &spec, &all));
            spec.x_range = Some((
                0,
                mana.saturating_add(discounts)
                    .saturating_add(self.method_capacity(req)),
            ));
        }
        // CR 107.3b. A free or alternate cast replacing a printed X
        // cannot choose a positive value without an X in the substitute cost.
        if let CastKind::Spell {
            face_index,
            cast_mode,
        } = &req.kind
            && self
                .spell_face(req.object, *face_index, cast_mode)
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
