// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! CR 601.2b, 601.2f. Announce costs in written order, then choose reduction halves separately.
use super::*;
use crate::casting::*;
use crate::choice::*;
use crate::layers::CostStages;
use fineprint_dsl::ability::{CostAST, RuleModification};
use fineprint_dsl::expr::{Cmp, ObjectSelectorAST, PredicateAST, ValueExpressionAST as V, Zone};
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
            CostAST::Waterbend { mana, .. } => out.push(mana.symbols()),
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

/// CR 202.3e. Each X contributes the announced value independently.
pub(super) fn mana_x_count(mana: &fineprint_dsl::mana::ManaCostDSL) -> u64 {
    mana.symbols()
        .iter()
        .filter(|&&symbol| is_x(symbol))
        .count() as u64
}

/// CR 118.3a, 107.3b. Whether mana in `pool` could pay `cost`, whatever it can be spent on. An
/// {X} is 0, and no life is paid for a symbol.
pub(super) fn mana_pays(
    pool: &crate::mana::ManaPool,
    cost: &fineprint_dsl::mana::ManaCostDSL,
) -> bool {
    use ManaSymbol as S;
    fn part(color: fineprint_dsl::mana::Color) -> crate::casting::ManaComponent {
        use fineprint_dsl::mana::Color as C;
        let mut one = crate::casting::ManaComponent::default();
        *match color {
            C::White => &mut one.white,
            C::Blue => &mut one.blue,
            C::Black => &mut one.black,
            C::Red => &mut one.red,
            C::Green => &mut one.green,
        } = 1;
        one
    }
    fn generic(n: u32) -> crate::casting::ManaComponent {
        crate::casting::ManaComponent {
            generic: n.into(),
            ..Default::default()
        }
    }
    let mut totals = std::collections::BTreeSet::from([crate::casting::ManaComponent::default()]);
    for symbol in cost.symbols() {
        let ways = match *symbol {
            S::Generic(n) => vec![generic(n)],
            S::Colored(c) | S::LifePaid(c) => vec![part(c)],
            S::Hybrid(a, b) | S::HybridLifePaid(a, b) => vec![part(a), part(b)],
            S::GenericHybrid(n, c) => vec![generic(n), part(c)],
            S::Variable(_) => continue,
            S::Snow => vec![crate::casting::ManaComponent {
                snow: 1,
                ..Default::default()
            }],
            S::Colorless => vec![crate::casting::ManaComponent {
                colorless: 1,
                ..Default::default()
            }],
            S::ColorlessHybrid(c) => vec![
                crate::casting::ManaComponent {
                    colorless: 1,
                    ..Default::default()
                },
                part(c),
            ],
        };
        totals = (totals.iter())
            .flat_map(|total| {
                ways.iter().map(move |way| {
                    let mut sum = *total;
                    sum.add(way);
                    sum
                })
            })
            .collect();
    }
    let any = crate::mana::SpendPurpose::default();
    (totals.iter()).any(|total| crate::mana::plan_payment(pool, total, &any).is_some())
}

/// Whether this mana cost has an {X}.
pub(super) fn mana_has_x(mana: &fineprint_dsl::mana::ManaCostDSL) -> bool {
    mana.symbols().iter().copied().any(is_x)
}

// CR 606.4–6. A printed negative X announces a nonnegative
// magnitude and removes that many counters. A computed change
// that merely refers to some other X is not an announcement.
fn negative_loyalty_x(node: &CostAST) -> bool {
    matches!(node, CostAST::Loyalty {delta:V::Math {op:fineprint_dsl::expr::MathOp::Mul,lhs,rhs}}
        if matches!(lhs.as_ref(),V::Literal(-1)) && matches!(rhs.as_ref(),V::X))
}

// CR 107.3a, 601.2b. Paying exactly one card with mana value X
// constrains the announced value, not the number of cards. Only a direct
// equality or its conjunction with card qualities has this meaning.
fn mana_value_price(pred: &PredicateAST) -> bool {
    matches!(pred, PredicateAST::ManaValue { cmp: Cmp::Eq, value } if **value == V::X)
}

fn value_zone(cost: &CostAST) -> Option<Zone> {
    let (zone, selector) = match cost {
        CostAST::Discard {
            selector,
            count: V::Literal(1),
            ..
        } => (Zone::Hand, selector),
        CostAST::ExileFromZone {
            zone: zone @ (Zone::Hand | Zone::Graveyard),
            selector,
            count: Some(V::Literal(1)),
            ..
        } => (*zone, selector),
        CostAST::Sacrifice {
            selector,
            count: V::Literal(1),
        }
        | CostAST::Detach { object: selector } => (Zone::Battlefield, selector),
        _ => return None,
    };
    let ObjectSelectorAST::Filter(filter) = selector else {
        return None;
    };
    let pred = filter.predicate.as_deref()?;
    (mana_value_price(pred)
        || matches!(pred, PredicateAST::And(parts) if parts.iter().any(mana_value_price)))
    .then_some(zone)
}

// An X elsewhere in a selector or an embedded ability is unrelated.
fn counted_x(node: &CostAST) -> bool {
    negative_loyalty_x(node)
        || value_zone(node).is_some()
        || matches!(
            node,
            CostAST::PayLife { amount: V::X }
                | CostAST::Blight { amount: V::X }
                | CostAST::Mill { amount: V::X }
                | CostAST::PayEnergy { amount: V::X }
                | CostAST::RemoveSelectedCounters { amount: V::X, .. }
                | CostAST::RemoveCounters { amount: V::X, .. }
                | CostAST::PutCounters { amount: V::X, .. }
                | CostAST::Sacrifice { count: V::X, .. }
                | CostAST::Discard { count: V::X, .. }
                | CostAST::RevealMany { count: V::X, .. }
                | CostAST::TapObjects { count: V::X, .. }
                | CostAST::UntapObjects { count: V::X, .. }
                | CostAST::ExileFromZone {
                    count: Some(V::X),
                    ..
                }
        )
        || matches!(node, CostAST::Grouped { cost, .. }
            if matches!(cost.as_ref(), CostAST::ExileFromZone { min_total_mv: Some(V::X), .. }))
}

/// Whether a mana symbol or nonmana amount in these costs announces X.
pub(super) fn has_x(nodes: &[CostAST]) -> bool {
    symbols(nodes).any(is_x) || nodes.iter().any(counted_x)
}

// CR 601.2f. Bind the announced amount in the locked cost. Later mana
// activations must neither recompute it nor borrow it for their own costs.
fn lock_amounts(nodes: &mut [CostAST], x: Option<u64>) -> Option<()> {
    for node in nodes.iter_mut().filter(|n| counted_x(n)) {
        if value_zone(node).is_some() {
            let (CostAST::Discard { selector, .. }
            | CostAST::Sacrifice { selector, .. }
            | CostAST::Detach { object: selector }
            | CostAST::ExileFromZone { selector, .. }) = node
            else {
                return None;
            };
            let ObjectSelectorAST::Filter(filter) = selector else {
                return None;
            };
            let pred = filter.predicate.as_deref_mut()?;
            let tests = match pred {
                PredicateAST::And(parts) => parts.as_mut_slice(),
                single => std::slice::from_mut(single),
            };
            for test in tests {
                if mana_value_price(test)
                    && let PredicateAST::ManaValue { value, .. } = test
                {
                    **value = V::Literal(i64::try_from(x?).ok()?);
                }
            }
            continue;
        }
        if let CostAST::Loyalty { delta } = node {
            *delta = V::Literal(-i64::try_from(x?).ok()?);
            continue;
        }
        if let CostAST::Grouped { cost, .. } = node {
            let CostAST::ExileFromZone {
                min_total_mv: Some(total),
                ..
            } = cost.as_mut()
            else {
                return None;
            };
            *total = V::Literal(i64::try_from(x?).ok()?);
            continue;
        }
        let qty = match node {
            CostAST::PayLife { amount }
            | CostAST::Blight { amount }
            | CostAST::Mill { amount }
            | CostAST::PayEnergy { amount }
            | CostAST::RemoveSelectedCounters { amount, .. }
            | CostAST::RemoveCounters { amount, .. }
            | CostAST::PutCounters { amount, .. } => amount,
            CostAST::Sacrifice { count, .. }
            | CostAST::Discard { count, .. }
            | CostAST::RevealMany { count, .. }
            | CostAST::TapObjects { count, .. }
            | CostAST::UntapObjects { count, .. }
            | CostAST::ExileFromZone {
                count: Some(count), ..
            } => count,
            _ => return None,
        };
        *qty = V::Literal(i64::try_from(x?).ok()?);
    }
    Some(())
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

/// The mana of `nodes` together, at most.
pub(super) fn total_amount(nodes: &[CostAST]) -> u64 {
    symbols(nodes).map(amount).fold(0, u64::saturating_add)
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
            // CR 701.68a. A blight cost says nothing without its number.
            CostAST::Blight {
                amount: V::Literal(n),
            } => format!("Blight {n}"),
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
        CostAST::Waterbend { mana, .. }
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

/// What the rules of a spell or ability say about its X (see [`World::x_law`]).
#[derive(Default)]
pub(super) struct XLaw {
    pub(super) min: u64,
    pub(super) max: Option<u64>,
    /// The only values that X can have, ascending; empty for any value of the range.
    pub(super) values: Vec<u64>,
    /// The colors of the only mana that pays for X, one or two; empty for any mana.
    only: Vec<fineprint_dsl::mana::Color>,
}

/// What a rule can say about the payment of the spell or ability that states it.
const X_LAWS: [&str; 6] = [
    "xMin",
    "xMax",
    "xOnly",
    "manaOnlyFrom",
    "manaOnlyColor",
    X_OF_OPPONENT,
];
/// The member with the value that X has for the opponent [`OPPONENT`] whom the caster chooses.
const X_OF_OPPONENT: &str = "xOfOpponent";
/// The variable that names that opponent in the value.
const OPPONENT: &str = "$opponent";
/// The value of `xOnly` for colored mana of which no two are of the same color.
pub(super) const EACH_COLOR_ONCE: &str = "EACH_COLOR_ONCE";
/// The member with the keyword of the additional cost without which `xMin` says nothing.
pub(super) const IF_ADDITIONAL: &str = "ifAdditional";

/// The qualities of a source of mana that `manaOnlyFrom` can name.
const ONLY_FROM: [&str; 7] = [
    "snow",
    "treasure",
    "creature",
    "artifact",
    "desert",
    "cave",
    "basicLand",
];

/// Whether `rule` is about the X of the spell or ability that states it, and prohibits nothing.
pub(super) fn states_x(rule: &RuleModification) -> bool {
    rule.kind == fineprint_dsl::ability::RuleKind::Prohibition
        && X_LAWS.iter().any(|key| rule.params.contains_key(*key))
}

fn only_color(letter: &str) -> Option<fineprint_dsl::mana::Color> {
    use fineprint_dsl::mana::Color;
    Some(match letter {
        "W" => Color::White,
        "U" => Color::Blue,
        "B" => Color::Black,
        "R" => Color::Red,
        "G" => Color::Green,
        _ => return None,
    })
}

/// The one or two different colors that `letters` names.
fn only_colors(letters: &str) -> Option<Vec<fineprint_dsl::mana::Color>> {
    let mut split = letters.split("").filter(|letter| !letter.is_empty());
    let first = only_color(split.next()?)?;
    let Some(second) = split.next() else {
        return Some(vec![first]);
    };
    let second = only_color(second)?;
    (second != first && split.next().is_none()).then(|| vec![first, second])
}

/// REQ-ING-008. Why play would never read the rule about X that `rule` is.
pub(super) fn x_law_fault(rule: &RuleModification) -> Option<String> {
    // `xMax` of a TIMING_PERMISSION is another rule (`loyalty_window`).
    let timing = rule.kind == fineprint_dsl::ability::RuleKind::TimingPermission;
    if !X_LAWS
        .iter()
        .any(|key| rule.params.contains_key(*key) && !(timing && *key == "xMax"))
    {
        return None;
    }
    let text = |key: &str| rule.params.get(key).and_then(serde_json::Value::as_str);
    let scope = match text("action") {
        Some("CAST") => !rule.params.contains_key("ability"),
        Some("ACTIVATE") => text("ability").is_some() && !rule.params.contains_key("castMode"),
        _ => false,
    };
    let casts = text("action") == Some("CAST");
    let sound = scope
        && states_x(rule)
        && rule.cost.is_none()
        && rule.params.get("objects") == Some(&serde_json::json!({"ref":"SELF"}))
        && rule
            .params
            .get("xMin")
            .is_none_or(|v| v.as_u64().is_some_and(|n| n > 0))
        && rule
            .params
            .get("xMax")
            .is_none_or(|v| serde_json::from_value::<V>(v.clone()).is_ok())
        && rule.params.get(X_OF_OPPONENT).is_none_or(|v| {
            // CR 107.3. The text fixes X, so no other rule bounds it.
            casts
                && rule.params.len() == 3
                && v.to_string().contains(OPPONENT)
                && serde_json::from_value::<V>(v.clone()).is_ok()
        })
        && rule.params.get("xOnly").is_none_or(|v| {
            v.as_str()
                .is_some_and(|c| only_colors(c).is_some() || c == EACH_COLOR_ONCE && casts)
        })
        && rule.params.get(IF_ADDITIONAL).is_none_or(|v| {
            v.as_str().is_some_and(|k| !k.is_empty())
                && casts
                && rule.params.len() == 4
                && rule.params.contains_key("xMin")
        })
        && rule.params.get("castMode").is_none_or(|v| v.is_string())
        && rule.params.get("manaOnlyFrom").is_none_or(|v| {
            v.as_str().is_some_and(|q| ONLY_FROM.contains(&q))
                && rule
                    .params
                    .get("castMode")
                    .is_none_or(|m| m == "ALTERNATIVE")
        })
        && rule
            .params
            .get("manaOnlyColor")
            .is_none_or(|v| v == "CHOSEN" && !rule.params.contains_key("castMode"))
        && rule.params.keys().all(|key| {
            matches!(
                key.as_str(),
                "action" | "objects" | "ability" | "castMode" | IF_ADDITIONAL
            ) || X_LAWS.contains(&key.as_str())
        });
    (!sound).then(|| {
        "PROHIBITION xMin, xMax, xOfOpponent, xOnly, manaOnlyFrom, manaOnlyColor: they need the action CAST, \
         or ACTIVATE with `ability`, and the objects SELF"
            .into()
    })
}

impl World {
    pub(super) fn entwine_cost(&self, req: &CastRequest) -> Option<String> {
        let rule = self
            .additional_rules(req)
            .into_iter()
            .find(|r| r.params.get("allModes").is_some_and(|v| v == true))?;
        if rule.params.get("keyword").is_some_and(|v| v == "TEAMWORK") {
            let power = rule.params.get("minTotalPower")?.as_i64()?;
            return Some(format!(
                "Teamwork (both modes) — tap creatures with total power {power} or more"
            ));
        }
        if rule.params.contains_key("costInstance") {
            return Some(format!(
                "Additional cost (both modes) {}",
                mode_label(rule.cost.as_deref().unwrap_or_default())
            ));
        }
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
        let mut nodes = self.added_nodes(req, modes, costs);
        nodes.extend(self.increases_for_life(req));
        self.payable_with_life(req.caster, nodes)
    }

    fn added_nodes(&self, req: &CastRequest, modes: &[u32], costs: &CostChoice) -> Vec<CostAST> {
        let mut extra = vec![];
        let rules = self.additional_rules(req);
        // CR 118.8, 601.2h. "Any number" is one payment of a set,
        // so the object picker must forbid repeating a single object.
        let mut grouped = BTreeMap::<&str, usize>::new();
        for &i in &costs.additional {
            if let Some(r) = super::payments::additional_at(&rules, i as usize) {
                if r.params.contains_key("perObjectReduction")
                    && let Some(key) = r.params.get("keyword").and_then(|value| value.as_str())
                    && let Some(&index) = grouped.get(key)
                    && let Some(
                        CostAST::Sacrifice {
                            count: V::Literal(n),
                            ..
                        }
                        | CostAST::TapObjects {
                            count: V::Literal(n),
                            ..
                        }
                        | CostAST::ExileFromZone {
                            count: Some(V::Literal(n)),
                            ..
                        }
                        | CostAST::RemoveSelectedCounters {
                            amount: V::Literal(n),
                            ..
                        },
                    ) = extra.get_mut(index)
                {
                    *n += 1;
                    continue;
                }
                if r.params.contains_key("perObjectReduction")
                    && let Some(key) = r.params.get("keyword").and_then(|value| value.as_str())
                {
                    grouped.insert(key, extra.len());
                }
                extra.extend(r.cost.iter().flatten().cloned());
            }
        }
        for (index, r) in rules
            .iter()
            .filter(|r| super::payments::optional_payment(r))
            .enumerate()
        {
            if let Some(other) = &r.fallback_cost
                && !costs.additional.contains(&(index as u32))
            {
                extra.extend(other.iter().cloned());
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

    // CR 702.122a, 702.171a. Crew and saddle use a count placeholder:
    // the selected contributors set that count, not an announced X.
    fn counts_contributors(&self, req: &CastRequest) -> bool {
        matches!(&req.kind,CastKind::Ability{ability_id} if self.activation(req.object,ability_id)
            .as_ref().and_then(super::keywords_payments::threshold).is_some())
    }

    // CR 118.3, 601.2b. The payment procedure checks actual eligibility when
    // paying. Here bound the question by the resources present at announcement.
    fn count_capacity(&self, req: &CastRequest, node: &CostAST) -> u64 {
        let p = req.caster;
        if let Some(zone) = value_zone(node) {
            return self.payment_values(p, zone).max().unwrap_or(0);
        }
        match node {
            CostAST::PayLife { .. } => {
                self.resource(p, req.object, CostResource::Life).max(0) as u64
            }
            CostAST::PayEnergy { .. } => {
                self.resource(p, req.object, CostResource::Energy).max(0) as u64
            }
            CostAST::Loyalty { .. } => {
                self.resource(p, req.object, CostResource::Loyalty).max(0) as u64
            }
            CostAST::RemoveSelectedCounters { .. } => self.counter_capacity(p, req.object, node),
            CostAST::RemoveCounters { kind, .. } => {
                self.events.markers().counter(req.object, kind).max(0) as u64
            }
            CostAST::Mill { .. } => self.zones.contents(ZoneId::Library(p)).len() as u64,
            CostAST::Discard { .. } | CostAST::RevealMany { .. } => {
                self.zones.contents(ZoneId::Hand(p)).len() as u64
            }
            CostAST::TapObjects { .. }
            | CostAST::UntapObjects { .. }
            | CostAST::Sacrifice { .. } => self.permanents.ids().len() as u64,
            CostAST::ExileFromZone {
                zone: fineprint_dsl::expr::Zone::Graveyard,
                selector,
                ..
            } => {
                // CR 702.167b. Materials can be permanents too.
                let both = matches!(selector, ObjectSelectorAST::Filter(f)
                    if f.zones.as_ref().is_some_and(|z| z.contains(&Zone::Battlefield)));
                let there = if both { self.permanents.ids().len() } else { 0 };
                (self.zones.contents(ZoneId::Graveyard(p)).len() + there) as u64
            }
            CostAST::ExileFromZone {
                zone: fineprint_dsl::expr::Zone::Hand,
                ..
            } => self.zones.contents(ZoneId::Hand(p)).len() as u64,
            _ => super::undefined_x::MAX_CHOSEN_X,
        }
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
        // CR 107.3a, 601.2f. "Spend only black mana on X": X is that much black mana.
        let only = self.x_law(req).only;
        let mut answers = prop.costs.symbol_options.iter();
        // With two colors the player says how much of the first one pays for X.
        let first = match only.as_slice() {
            [_, _] if has_x(&nodes) => answers.next().copied().map(u64::from),
            _ => None,
        };
        let on_x = prop.costs.x.unwrap_or(0).saturating_mul(
            u64::try_from(symbols(&nodes).filter(|s| is_x(*s)).count()).unwrap_or(u64::MAX),
        );
        let free = matches!(req.kind, CastKind::Ability { .. })
            || prop.costs.alternative.is_some()
            || self
                .play
                .nested_cost
                .as_ref()
                .is_some_and(|(id, _)| *id == req.object)
            || matches!(&req.kind,CastKind::Spell{cast_mode,..} if matches!(cast_mode.as_str(), "CASCADE" | "WITHOUT_PAYING" | super::payments::PAYING_LIFE | super::payments::WATERBENDING));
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
        let first = first.unwrap_or(on_x).min(on_x);
        for (color, n) in only.into_iter().zip([first, on_x - first]) {
            use fineprint_dsl::mana::Color;
            let ManaPart::Payable(mana) = &mut basis.mana else {
                break;
            };
            let n = n.min(mana.generic);
            mana.generic -= n;
            let part = match color {
                Color::White => &mut mana.white,
                Color::Blue => &mut mana.blue,
                Color::Black => &mut mana.black,
                Color::Red => &mut mana.red,
                Color::Green => &mut mana.green,
            };
            *part = part.saturating_add(n);
        }
        let mut extra: Vec<_> = parts.collect();
        extra.extend(bases(
            self.extra_nodes(req, &prop.modes, &prop.costs),
            prop.costs.x,
            &mut answers,
        ));
        if self.breaks_cost_law(req, &prop.costs) {
            return (unpayable(), vec![]);
        }
        self.settle_evidence(req, prop, &mut extra);
        // CR 601.2f, 602.2b. Determine fractional life charges together.
        // Paying the first item cannot change the price of a later one.
        for part in std::iter::once(&mut basis).chain(extra.iter_mut()) {
            for node in &mut part.other {
                if let CostAST::PayLife { amount } = node
                    && let V::Math {
                        op:
                            fineprint_dsl::expr::MathOp::DivCeil | fineprint_dsl::expr::MathOp::DivFloor,
                        lhs,
                        rhs,
                    } = amount
                    && matches!(
                        lhs.as_ref(),
                        V::PlayerAttr {
                            reference: fineprint_dsl::expr::ReferenceAST::Controller,
                            attr: fineprint_dsl::expr::PlayerAttr::Life,
                        }
                    )
                    && matches!(rhs.as_ref(), V::Literal(1..))
                {
                    let context = self.linked_context(req.caster, req.object);
                    let Ok(life) = crate::interp::eval_value(self, &context, amount) else {
                        return (unpayable(), vec![]);
                    };
                    *amount = V::Literal(life.max(0));
                }
            }
        }
        let mut items = std::iter::once(&mut basis).chain(extra.iter_mut());
        if answers.next().is_some()
            || (!self.counts_contributors(req)
                && items.any(|part| lock_amounts(&mut part.other, prop.costs.x).is_none()))
        {
            basis = unpayable();
        }
        (basis, extra)
    }

    /// CR 107.3a, 601.2b. The question how much of the first of two colors pays for X, if a rule
    /// of the spell or ability of `req` names two.
    pub(super) fn x_split_slot(&self, req: &CastRequest, nodes: &[CostAST]) -> Option<Vec<String>> {
        let [first, _] = self.x_law(req).only[..] else {
            return None;
        };
        let most = self.x_capacity(req.caster, nodes).min(99);
        has_x(nodes).then(|| {
            (0..=most)
                .map(|n| format!("{n} {{{}}} on X", first.letter()))
                .collect()
        })
    }

    /// The most mana `p` can make now, plus the permanents that can be tapped for a waterbend
    /// item of `nodes` (CR 107.3a, 701.67a).
    pub(super) fn x_capacity(&self, p: PlayerId, nodes: &[CostAST]) -> u64 {
        let mut n = self.available_pool(p, None).len();
        if has_waterbend(nodes) {
            n += self
                .waterbend_tappers(p, crate::keywords::creatures_pay(nodes))
                .len();
        }
        n as u64
    }

    pub(super) fn announced_spec(&self, req: &CastRequest, modes: &[u32]) -> CostSpec {
        let mut spec = self.cost_announcement(req, modes);
        // CR 107.3f, 601.2b. No cost has the X that the targets or the division need.
        if spec.x_range.is_none() && self.needs_announced_x(req, modes) {
            spec.x_range = Some((0, super::undefined_x::MAX_CHOSEN_X));
        }
        if let Some((least, most)) = &mut spec.x_range {
            let law = self.x_law(req);
            *least = (*least).max(law.min);
            *most = law.max.map_or(*most, |n| (*most).min(n)).max(*least);
        }
        if let Some((id, bound)) = self.play.nested_x_limit
            && id == req.object
            && let Some((minimum, maximum)) = &mut spec.x_range
        {
            *maximum = (*maximum).min(bound).max(*minimum);
        }
        spec
    }

    /// The values, ascending, that `raw` has now for the opponents of the caster of `req`.
    fn x_of_opponents(&self, req: &CastRequest, raw: &serde_json::Value) -> Vec<u64> {
        let Ok(value) = serde_json::from_value::<V>(raw.clone()) else {
            return vec![];
        };
        let players = crate::interp::InterpEnv::players(self).into_iter();
        let foes = players.filter(|p| crate::interp::InterpEnv::opponents(self, req.caster, *p));
        let of = |p| {
            let mut ctx = super::environment::context(req.caster, req.object);
            let foe = vec![crate::interp::Referent::Player(p)];
            ctx.bindings.insert(OPPONENT.into(), foe);
            let n = crate::interp::eval_value(self, &ctx, &value).ok()?;
            u64::try_from(n).ok()
        };
        let values: std::collections::BTreeSet<u64> = foes.filter_map(of).collect();
        values.into_iter().collect()
    }

    /// CR 107.3a, 601.2b. What the rules of the spell or activated ability of `req` say about its
    /// X: the least and the greatest value, and the only colors of mana that may pay for it.
    pub(super) fn x_law(&self, req: &CastRequest) -> XLaw {
        let mut law = XLaw::default();
        let (abilities, ability, mode) = match &req.kind {
            CastKind::Spell {
                face_index,
                cast_mode,
            } => (
                self.spell_face(req.object, *face_index, cast_mode)
                    .map(|f| f.abilities.clone()),
                None,
                Some(cast_mode.as_str()),
            ),
            CastKind::Ability { ability_id } => (
                crate::interp::InterpEnv::object(self, req.object)
                    .or_else(|| crate::interp::InterpEnv::lki(self, req.object))
                    .map(|o| o.characteristics.abilities),
                Some(ability_id.as_str()),
                None,
            ),
        };
        for a in abilities.iter().flatten() {
            // CR 702.167a. "Craft with N or more": the X that counts the materials.
            if let fineprint_dsl::ability::AbilityAST::Keyword(k) = a
                && let Some(n) = k
                    .params
                    .as_ref()
                    .and_then(|p| p.get(crate::keywords::AT_LEAST))
                    .and_then(serde_json::Value::as_u64)
                && ability.is_some_and(|name| name == format!("{}.k0", k.base.ability_id))
            {
                law.min = law.min.max(n);
            }
            let fineprint_dsl::ability::AbilityAST::Static(a) = a else {
                continue;
            };
            for effect in &a.effects {
                let fineprint_dsl::ability::StaticEffect::Rule(rule) = effect else {
                    continue;
                };
                let text = |key: &str| rule.params.get(key).and_then(serde_json::Value::as_str);
                if !states_x(rule)
                    || rule.params.contains_key(IF_ADDITIONAL)
                    || text("ability") != ability
                    || text("castMode").is_some_and(|m| Some(m) != mode)
                {
                    continue;
                }
                if let Some(n) = rule.params.get("xMin").and_then(serde_json::Value::as_u64) {
                    law.min = law.min.max(n);
                }
                if let Some(raw) = rule.params.get("xMax") {
                    let ctx = super::environment::context(req.caster, req.object);
                    let n = serde_json::from_value(raw.clone())
                        .ok()
                        .and_then(|v: V| crate::interp::eval_value(self, &ctx, &v).ok())
                        .and_then(|n| u64::try_from(n).ok())
                        .unwrap_or(0);
                    law.max = Some(law.max.map_or(n, |old| old.min(n)));
                }
                if let Some(raw) = rule.params.get(X_OF_OPPONENT) {
                    law.values = self.x_of_opponents(req, raw);
                    law.min = law.values.first().copied().unwrap_or(0);
                    law.max = Some(law.values.last().copied().unwrap_or(0));
                }
                if law.only.is_empty() {
                    law.only = text("xOnly").and_then(only_colors).unwrap_or_default();
                }
                if text("xOnly") == Some(EACH_COLOR_ONCE) {
                    // CR 105.1. There are five colors.
                    law.max = Some(law.max.map_or(5, |old| old.min(5)));
                }
            }
        }
        law
    }

    /// CR 106.6, 601.2h. The tags for a payment that takes only certain mana, by the rules among
    /// `abilities` about the spell, or about its activated ability `ability`.
    pub(super) fn source_laws(
        &self,
        abilities: &[fineprint_dsl::ability::AbilityAST],
        ability: Option<&str>,
        id: ObjectId,
    ) -> Vec<String> {
        use fineprint_dsl::ability::{AbilityAST, StaticEffect};
        let rules = abilities.iter().flat_map(|a| match a {
            AbilityAST::Static(a) => a.effects.as_slice(),
            _ => &[],
        });
        let mut tags = vec![];
        for effect in rules {
            let StaticEffect::Rule(rule) = effect else {
                continue;
            };
            let text = |key: &str| rule.params.get(key).and_then(serde_json::Value::as_str);
            if !states_x(rule)
                || text("ability") != ability
                || text("castMode").is_some() && self.play.paying_alternative != Some(id)
            {
                continue;
            }
            tags.extend(text("manaOnlyFrom").map(|q| format!("{}{q}", crate::mana::ONLY_FROM)));
            if text("manaOnlyColor").is_some() {
                // CR 607.2d. Without a chosen color no mana fits.
                let chosen = self.memories.get(id).and_then(|m| m.choice("chosenColor"));
                let color = match chosen {
                    Some(crate::memory::ChoiceValue::Color(c)) => c.as_str(),
                    _ => "NONE",
                };
                tags.push(format!("{}{color}", crate::mana::ONLY_COLOR));
            }
        }
        tags
    }

    /// CR 106.6, 118.9. The tags of the rules among `abilities` about the mana for the alternative
    /// cost of the spell.
    pub(super) fn alternative_laws(
        &self,
        abilities: &[fineprint_dsl::ability::AbilityAST],
    ) -> Vec<String> {
        use fineprint_dsl::ability::{AbilityAST, StaticEffect};
        let rules = abilities.iter().flat_map(|a| match a {
            AbilityAST::Static(a) => a.effects.as_slice(),
            _ => &[],
        });
        let quality = |effect: &StaticEffect| match effect {
            StaticEffect::Rule(rule)
                if states_x(rule) && rule.params.get("castMode")? == "ALTERNATIVE" =>
            {
                let quality = rule.params.get("manaOnlyFrom")?.as_str()?;
                Some(format!("{}{quality}", crate::mana::ONLY_FROM))
            }
            _ => None,
        };
        rules.filter_map(quality).collect()
    }

    fn zone_of(&self, player: PlayerId, zone: Zone) -> Vec<ObjectId> {
        match zone {
            Zone::Hand => self.zones.contents(ZoneId::Hand(player)),
            Zone::Battlefield => {
                let mut ids = self.permanents.ids();
                ids.retain(|id| self.live_controller(*id) == Some(player));
                ids
            }
            _ => self.zones.contents(ZoneId::Graveyard(player)),
        }
    }

    fn payment_values(&self, player: PlayerId, zone: Zone) -> impl Iterator<Item = u64> + '_ {
        let ids = self.zone_of(player, zone);
        ids.into_iter().map(|id| CostHost::mana_value(self, id))
    }

    fn announcement_nodes(
        &self,
        req: &CastRequest,
        modes: &[u32],
        spec: &CostSpec,
    ) -> (Vec<CostAST>, CostChoice) {
        let all = CostChoice {
            additional: (0..spec.additional_costs.len() as u32).collect(),
            ..Default::default()
        };
        let mut nodes = self.extra_nodes(req, modes, &all);
        if !spec.additional_costs.is_empty() {
            nodes.extend(
                self.additional_rules(req)
                    .into_iter()
                    .flat_map(|r| r.fallback_cost.into_iter().flatten()),
            );
        }
        for i in 0..spec.alternative_costs.len().max(1) {
            nodes.extend(self.cost_nodes(req, Some(i as u32)));
        }
        (nodes, all)
    }

    // Equality filters are nonmonotone. If zero fails, only actual card
    // values can enable a payment. Check candidates on the normal payment
    // path, which also verifies ownership, card quality and shared costs.
    pub(super) fn card_price_values(
        &self,
        req: &CastRequest,
        modes: &[u32],
    ) -> std::collections::BTreeSet<u64> {
        if super::resolve::face_down_cast(req).is_some() {
            return Default::default();
        }
        self.announcement_nodes(req, modes, &self.keyword_cost_spec(req))
            .0
            .iter()
            .filter_map(value_zone)
            .flat_map(|zone| self.payment_values(req.caster, zone))
            .filter(|x| *x > 0)
            .collect()
    }

    /// CR 107.3a, 601.2b. The values of X for which the caster has the card or permanent that the
    /// one way to pay `req` names by "mana value X". `None` if no such price settles X: there is
    /// none, there is more than one way to pay, or a mana symbol announces X.
    pub(super) fn priced_x(
        &self,
        req: &CastRequest,
        modes: &[u32],
        spec: &CostSpec,
    ) -> Option<std::collections::BTreeSet<u64>> {
        if spec.alternative_costs.len() > 1 || !spec.additional_costs.is_empty() {
            return None;
        }
        let (nodes, _) = self.announcement_nodes(req, modes, spec);
        if symbols(&nodes).any(is_x) {
            return None;
        }
        let prices = nodes.iter().filter_map(|node| {
            let zone = value_zone(node)?;
            let (CostAST::Discard { selector, .. }
            | CostAST::ExileFromZone { selector, .. }
            | CostAST::Sacrifice { selector, .. }
            | CostAST::Detach { object: selector }) = node
            else {
                return None;
            };
            let mut ctx = super::environment::context(req.caster, req.object);
            let fits = self.zone_of(req.caster, zone).into_iter().filter(|&id| {
                // CR 601.2h. The spell itself is no card to pay with.
                let spell = id == req.object && matches!(req.kind, CastKind::Spell { .. });
                ctx.x = i64::try_from(CostHost::mana_value(self, id)).ok();
                !spell
                    && crate::interp::select_objects(self, &ctx, selector)
                        .is_ok_and(|found| found.items.contains(&id))
            });
            Some(
                fits.map(|id| CostHost::mana_value(self, id))
                    .collect::<std::collections::BTreeSet<_>>(),
            )
        });
        prices.reduce(|both, next| both.intersection(&next).copied().collect())
    }

    /// The announcement of the costs alone, with the X that one of them has.
    pub(super) fn cost_announcement(&self, req: &CastRequest, modes: &[u32]) -> CostSpec {
        if super::resolve::face_down_cast(req).is_some() {
            return CostSpec::default();
        }
        let mut spec = self.keyword_cost_spec(req);
        let (nodes, all) = self.announcement_nodes(req, modes, &spec);
        if symbols(&nodes).any(is_x) {
            let mana = self.x_capacity(req.caster, &nodes);
            let discounts = self
                .proposed_stages(req)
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
        if !self.counts_contributors(req)
            && let Some(max) = nodes
                .iter()
                .filter(|c| counted_x(c))
                .map(|c| {
                    let base = self.count_capacity(req, c);
                    if negative_loyalty_x(c) {
                        nodes.iter().fold(base, |total, item| match item {
                            CostAST::Loyalty {
                                delta: V::Literal(n),
                            } if *n > 0 => total.saturating_add(*n as u64),
                            _ => total,
                        })
                    } else {
                        base
                    }
                })
                .max()
        {
            // Several optional or alternative payments can share this request.
            // The selected combination alone determines the payable amount.
            spec.x_range = Some((0, spec.x_range.map_or(max, |(_, hi)| hi.max(max))));
        }
        // Only the values that something can be paid with.
        if let Some(values) = self.priced_x(req, modes, &spec)
            && let (Some(&least), Some(&most)) = (values.first(), values.last())
        {
            spec.x_range = Some((least, most));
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
