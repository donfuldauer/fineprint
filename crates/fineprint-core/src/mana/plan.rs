// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The payment planner: which units of a pool pay a mana component (REQ-CAST-001; CR 107.4a-c,
//! 107.4h, 118.3a, 118.5, 601.2h). The tie-break is documented on the [`mana`](super) module.

use core::cmp::Reverse;

use super::{ManaComponent, ManaPool, ManaRider, ManaType, ManaUnit, SpendPurpose};

/// The units of a pool that pay a cost (REQ-CAST-001).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PaymentPlan {
    /// Indices into the pool's units of the units to spend, ascending.
    pub spent: Vec<usize>,
    /// For each spent unit that carries riders: its index and its riders (CR 106.6, 106.6a),
    /// ascending by index.
    pub riders_fired: Vec<(usize, Vec<ManaRider>)>,
}

/// The demand slots: the six types (W, U, B, R, G, colorless), then `{S}`, then generic.
const SNOW: usize = 6;
const GENERIC: usize = 7;

/// Mana of a type that the rules let any mana stand for, also mana that can't pay generic costs.
const ANY: usize = 8;
/// What is left to pay in each slot.
type Demand = [u64; 9];

/// The purpose tag before the most units of the generic part that are colored mana of which no two
/// have the same color.
const DISTINCT: &str = "distinct-colors:";

/// The tag for `n` units of the generic part that colored mana pays, no two of the same color.
pub(crate) fn distinct_colors_tag(n: u64) -> String {
    format!("{DISTINCT}{n}")
}

/// The purpose tag before the one type of mana, as a letter, that isn't spent only as though it were
/// colorless.
const AS_COLORLESS: &str = "spend-only:colorless:";

/// The tag for mana that is spent only as though it were colorless, unless it is of the type
/// `letter`.
pub(crate) fn as_colorless_tag(letter: char) -> String {
    format!("{AS_COLORLESS}{letter}")
}

/// CR 609.4b. The type as which a unit of the type `kind` is spent for `purpose`.
fn spent_as(kind: ManaType, purpose: &SpendPurpose) -> ManaType {
    let own = "WUBRGC".chars().nth(kind.index());
    let mut rules = purpose
        .tags
        .iter()
        .filter_map(|tag| tag.strip_prefix(AS_COLORLESS));
    if rules.any(|exempt| exempt.chars().next() != own) {
        ManaType::Colorless
    } else {
        kind
    }
}

/// Per-type counts of the units still available: `[nonsnow, snow]` per mana type. The strict ones
/// can't pay generic mana.
#[derive(Clone, Copy, Debug, Default)]
struct Counts {
    nonsnow: [u64; 6],
    snow: [u64; 6],
    strict: [u64; 6],
    strict_snow: [u64; 6],
}

fn is_strict(unit: &ManaUnit) -> bool {
    unit.riders.iter().any(|r| r.id == super::NOT_GENERIC)
}

impl Counts {
    /// The counter of `unit`'s type and snow-ness (`index()` is always below 6).
    fn bucket(&mut self, unit: &ManaUnit) -> Option<&mut u64> {
        let side = match (is_strict(unit), unit.source_is_snow) {
            (false, false) => &mut self.nonsnow,
            (false, true) => &mut self.snow,
            (true, false) => &mut self.strict,
            (true, true) => &mut self.strict_snow,
        };
        side.get_mut(unit.mana_type.index())
    }

    fn add(&mut self, unit: &ManaUnit) {
        if let Some(b) = self.bucket(unit) {
            *b = b.saturating_add(1);
        }
    }

    fn remove(&mut self, unit: &ManaUnit) {
        if let Some(b) = self.bucket(unit) {
            *b = b.saturating_sub(1);
        }
    }
}

/// Whether `demand` can be paid by the units counted in `counts` (CR 107.4a-c, 107.4h).
///
/// Exact. Of each type the strict nonsnow units pay its symbols first, because nothing else but
/// [`ANY`] takes them. The rest of the symbols divides over the other three classes, so that for
/// every set of the slots that remain enough units are left over that can pay one of them.
fn feasible(demand: &Demand, counts: &Counts) -> bool {
    let of = |list: &[u64], t: usize| list.get(t).copied().unwrap_or(0);
    // What is left at least: only for `{S}`, only for generic, for either alone, and in all.
    let (mut snow_only, mut generic_only, mut one_only) = (0u64, 0u64, 0u64);
    let (mut left, mut idle) = (0u64, 0u64);
    for t in 0..6 {
        let d = of(demand, t);
        let strict = of(&counts.strict, t);
        let k = d.saturating_sub(strict);
        let (xs, ns) = (of(&counts.strict_snow, t), of(&counts.nonsnow, t));
        let one = xs.saturating_add(ns);
        let have = one.saturating_add(of(&counts.snow, t));
        if k > have {
            return false;
        }
        idle = idle.saturating_add(strict.saturating_sub(d));
        left = left.saturating_add(have - k);
        snow_only = snow_only.saturating_add(xs.saturating_sub(k));
        generic_only = generic_only.saturating_add(ns.saturating_sub(k));
        one_only = one_only.saturating_add(one.saturating_sub(k));
    }
    let (s, g) = (of(demand, SNOW), of(demand, GENERIC));
    let both = s.saturating_add(g);
    both <= left
        && both.saturating_add(of(demand, ANY)) <= left.saturating_add(idle)
        && snow_only.saturating_add(g) <= left
        && generic_only.saturating_add(s) <= left
        && one_only.saturating_add(both) <= left.saturating_mul(2)
}

/// The slots a unit can pay, in the planner's preference order: its own type, `{S}` (snow
/// sources only), generic, what any type pays.
fn slots(unit: &ManaUnit) -> impl Iterator<Item = usize> {
    let own = unit.mana_type.index();
    let snow = unit.source_is_snow.then_some(SNOW);
    core::iter::once(own)
        .chain(snow)
        .chain((!is_strict(unit)).then_some(GENERIC))
        .chain(core::iter::once(ANY))
}

/// Normalize payable slots once for both the planner and auto-tap
/// pruning. Return no demand when the merged amount would overflow.
pub(super) fn payment_demand(cost: &ManaComponent, purpose: &SpendPurpose) -> Option<[u64; 8]> {
    let mut demand: [u64; 8] = [
        cost.white,
        cost.blue,
        cost.black,
        cost.red,
        cost.green,
        cost.colorless,
        cost.snow,
        cost.generic,
    ];
    // CR 118.14, 609.4b. Only the planner's requirements are
    // interchangeable. Cost locking and substitutions saw the original
    // symbols. Snow still requires a snow source, and spending records
    // the units' actual types, restrictions and riders.
    let flexible = if purpose.tags.contains("spend-as:any-type") {
        6
    } else if purpose.tags.contains("spend-as:any-color") {
        5
    } else {
        0
    };
    if flexible > 0 {
        let mut generic = cost.generic;
        for symbol in demand.iter_mut().take(flexible) {
            generic = generic.checked_add(*symbol)?;
            *symbol = 0;
        }
        demand[GENERIC] = generic;
    }
    // Only so many symbols of each kind, those of the mana cost of the spell.
    for (at, letter) in "WUBRGC".char_indices() {
        let tags = purpose.tags.iter();
        let free = tags
            .filter_map(|tag| {
                tag.strip_prefix(FREE_SYMBOLS)?
                    .strip_prefix(letter)?
                    .parse()
                    .ok()
            })
            .max()
            .unwrap_or(0);
        if let Some(symbol) = demand.get_mut(at) {
            let moved = free.min(*symbol);
            *symbol -= moved;
            demand[GENERIC] = demand[GENERIC].checked_add(moved)?;
        }
    }
    Some(demand)
}

/// CR 609.4b. The start of a tag that lets mana of any type pay for some symbols of one kind: the
/// letter of the symbol and their number follow.
pub(crate) const FREE_SYMBOLS: &str = "spend-as:any-type-for:";

/// The most ways to divide the colored symbols among the types that can pay for them.
const MAX_RECOLORED: usize = 4096;

/// The types whose mana can be spent as another one, by the tags `spend-as:mana:S>T` of `purpose`
/// (CR 609.4b), as pairs of slots. `T` is `*` for any color.
fn substitutes(purpose: &SpendPurpose) -> Vec<(usize, usize)> {
    // CR 107.4h. `S` is mana of any type from a snow source.
    let slot = |c: char| "WUBRGCS".find(c);
    let mut out = Vec::new();
    for tag in &purpose.tags {
        let Some((from, to)) = tag
            .strip_prefix("spend-as:mana:")
            .and_then(|rest| rest.split_once('>'))
        else {
            continue;
        };
        let Some(from) = from.chars().next().and_then(slot) else {
            continue;
        };
        for t in 0..6 {
            let named = to.chars().next().and_then(slot) == Some(t);
            if t != from && (named || to == "*" && t < 5) {
                out.push((from, t));
            }
        }
    }
    out
}

/// The demands that pay the same symbols with other types, the plain one first. Each symbol is
/// replaced at most once: mana that counts as a color doesn't count as what that color could be.
fn recolored(demand: Demand, purpose: &SpendPurpose) -> Vec<Demand> {
    let mut all = vec![Demand::default()];
    let pairs = substitutes(purpose);
    if pairs.is_empty() {
        return vec![demand];
    }
    for (slot, &n) in demand.iter().enumerate() {
        let others = pairs.iter().filter(|(_, to)| *to == slot);
        let others: Vec<usize> = others.map(|(from, _)| *from).collect();
        // What is left of `n` goes to each other type in turn, and the rest to its own.
        let mut parts: Vec<(Demand, u64)> = all.into_iter().map(|d| (d, n)).collect();
        for from in others {
            let mut next = Vec::new();
            for (base, left) in parts {
                for k in 0..=left {
                    if next.len() >= MAX_RECOLORED {
                        break;
                    }
                    let mut d = base;
                    if let Some(x) = d.get_mut(from) {
                        *x = x.saturating_add(k);
                    }
                    next.push((d, left - k));
                }
            }
            parts = next;
        }
        all = parts
            .into_iter()
            .map(|(mut d, left)| {
                if let Some(x) = d.get_mut(slot) {
                    *x = x.saturating_add(left);
                }
                d
            })
            .collect();
    }
    all
}

/// CR 107.3. `demand` with the generic part that needs different colors written as those colors, in
/// every way; `demand` itself if `purpose` names none.
fn distinct_colors(demand: Demand, purpose: &SpendPurpose) -> Vec<Demand> {
    let tags = purpose.tags.iter();
    let Some(n) = tags
        .filter_map(|tag| tag.strip_prefix(DISTINCT)?.parse::<u64>().ok())
        .max()
    else {
        return vec![demand];
    };
    let n = n.min(demand.get(GENERIC).copied().unwrap_or(0));
    (0u8..32)
        .filter(|set| u64::from(set.count_ones()) == n)
        .map(|set| {
            let mut out = demand;
            for (t, d) in out.iter_mut().enumerate() {
                if t < 5 && set & (1 << t) != 0 {
                    *d = d.saturating_add(1);
                } else if t == GENERIC {
                    *d = d.saturating_sub(n);
                }
            }
            out
        })
        .collect()
}

/// `demand` for a test of which units are of use: a type that can be spent as another one is
/// wanted where that one is.
pub(super) fn useful_demand(mut demand: [u64; 8], purpose: &SpendPurpose) -> [u64; 8] {
    let plain = demand;
    for (from, to) in substitutes(purpose) {
        let extra = plain.get(to).copied().unwrap_or(0);
        if let Some(x) = demand.get_mut(from) {
            *x = x.saturating_add(extra);
        }
    }
    // Mana that is spent as colorless is wanted where colorless mana is.
    let colorless = ManaType::Colorless.index();
    for kind in ManaType::ALL {
        if kind != ManaType::Colorless && spent_as(kind, purpose) == ManaType::Colorless {
            let extra = plain.get(colorless).copied().unwrap_or(0);
            if let Some(x) = demand.get_mut(kind.index()) {
                *x = x.saturating_add(extra);
            }
        }
    }
    demand
}

/// Plans the payment of `cost` from `pool` for `purpose` (REQ-CAST-001; CR 601.2h, 118.3a).
///
/// Colored symbols need a unit of exactly that color (CR 107.4a), `{C}` a colorless unit
/// (CR 107.4c), `{S}` a unit from a snow source (CR 107.4h), and generic mana any unit
/// (CR 107.4b); only units allowed for `purpose` are used (CR 106.6). Returns a complete plan
/// whenever one exists and `None` otherwise (partial payments are not allowed, CR 601.2h). `{0}`
/// gives the empty plan (CR 118.5). The choice among valid plans follows the tie-break on the
/// [`mana`](super) module: most restrictions first, then lowest index.
#[must_use]
pub fn plan_payment(
    pool: &ManaPool,
    cost: &ManaComponent,
    purpose: &SpendPurpose,
) -> Option<PaymentPlan> {
    let mut units = pool.units().to_vec();
    for unit in &mut units {
        unit.mana_type = spent_as(unit.mana_type, purpose);
    }
    let merged = payment_demand(cost, purpose)?;
    let mut demand = Demand::default();
    for (slot, n) in demand.iter_mut().zip(merged) {
        *slot = n;
    }
    // What any type can pay is no generic mana.
    demand[ANY] = demand[GENERIC].saturating_sub(cost.generic);
    demand[GENERIC] = cost.generic;
    // CR 106.6: only allowed units take part, in the tie-break order.
    let mut order: Vec<usize> = (0..units.len())
        .filter(|&i| units.get(i).is_some_and(|u| u.allowed_for(purpose)))
        .collect();
    order.sort_by_key(|&i| (Reverse(units.get(i).map_or(0, |u| u.restrictions.len())), i));
    let mut counts = Counts::default();
    for &i in &order {
        if let Some(u) = units.get(i) {
            counts.add(u);
        }
    }
    // CR 601.2h: no partial payment.
    let mut demand = recolored(demand, purpose)
        .into_iter()
        .flat_map(|demand| distinct_colors(demand, purpose))
        .find(|demand| feasible(demand, &counts))?;
    let mut spent = Vec::new();
    for &i in &order {
        if demand.iter().all(|d| *d == 0) {
            break;
        }
        let Some(unit) = units.get(i) else { continue };
        counts.remove(unit);
        for slot in slots(unit) {
            let Some(d) = demand.get_mut(slot) else {
                continue;
            };
            if *d == 0 {
                continue;
            }
            *d -= 1;
            if feasible(&demand, &counts) {
                spent.push(i);
                break;
            }
            if let Some(d) = demand.get_mut(slot) {
                *d += 1;
            }
        }
    }
    // The feasibility invariant guarantees the demand is met; check it anyway.
    if demand.iter().any(|d| *d != 0) {
        return None;
    }
    spent.sort_unstable();
    let riders_fired = spent
        .iter()
        .filter_map(|&i| {
            units
                .get(i)
                .filter(|u| !u.riders.is_empty())
                .map(|u| (i, u.riders.clone()))
        })
        .collect();
    Some(PaymentPlan {
        spent,
        riders_fired,
    })
}

/// CR 118.3a: removes exactly the planned units from `pool` and returns them, in ascending index
/// order. Excess mana stays in the pool (CR 106.4a). Indices that are out of range or repeated
/// are ignored.
pub fn spend(pool: &mut ManaPool, plan: &PaymentPlan) -> Vec<ManaUnit> {
    pool.take(&plan.spent)
}
