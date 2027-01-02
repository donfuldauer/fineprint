// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! `MANA_RULE` `PRODUCE_INSTEAD`: a permanent that is tapped for at least so much mana produces
//! something else (CR 106.12, 614.1a; REQ-CAST-004, REQ-DSL-014). Previews of a payment and the
//! activation itself read the same rule.

use super::*;
use crate::mana::ManaType;

const PRODUCE_INSTEAD: &str = "PRODUCE_INSTEAD";
/// "It produces twice as much of that mana instead": `{objects, factor}`.
const MULTIPLY_OUTPUT: &str = "MULTIPLY_OUTPUT";
/// The parameter of a `PRODUCE_INSTEAD` rule that is about all mana that the objects or their
/// abilities add, not only about tapping them for mana.
const ANY_ABILITY: &str = "anyAbility";
/// The most mana one production can grow to through multiplication (R12).
const MAX_MULTIPLIED: usize = 4096;
/// The most mana that a rule can put in the place of what a permanent makes (R12).
const MAX_OUTPUT: usize = 16;

/// With more rules than this on one permanent, they apply in their own order (R12).
const MAX_ORDERED: usize = 6;
/// The value of `mana` for a color that the player chooses.
const CHOSEN: &str = "CHOSEN";

/// The rules that apply to one permanent, in their order.
#[derive(Clone, Default)]
pub(in crate::api::host) struct OutputLaw(Vec<Terms>, Vec<usize>);

/// What one `PRODUCE_INSTEAD` rule does to a production of at least `least` mana.
#[derive(Clone, PartialEq)]
struct Terms {
    least: usize,
    /// What it can produce. The player who taps the permanent picks one.
    outputs: Vec<Vec<ManaType>>,
    /// The amount stays; only its type is that of the output.
    same_amount: bool,
    /// Only the colored mana changes.
    only_colored: bool,
    /// Only mana of this type changes.
    from: Option<ManaType>,
}

impl Terms {
    /// The productions that this rule makes of `units`; none if it doesn't apply.
    fn replace(&self, units: &[ManaType]) -> Vec<Vec<ManaType>> {
        let applies = units.len() >= self.least
            && (!self.only_colored || units.iter().any(|t| *t != ManaType::Colorless))
            && self.from.is_none_or(|from| units.contains(&from));
        let outputs = self.outputs.iter().filter(|_| applies);
        outputs
            .map(|output| match (self.same_amount, output.as_slice()) {
                (true, [new]) => units
                    .iter()
                    .map(|old| match old {
                        ManaType::Colorless if self.only_colored => *old,
                        _ if self.from.is_some_and(|from| *old != from) => *old,
                        _ => *new,
                    })
                    .collect(),
                _ => output.clone(),
            })
            .collect()
    }
}

impl OutputLaw {
    /// Whether the player who taps the permanent can have something to choose.
    pub(super) fn chooses(&self) -> bool {
        self.0.len() > 1 || self.0.iter().any(|terms| terms.outputs.len() > 1)
    }

    /// What is produced instead of `units` if the player makes the first choices.
    pub(in crate::api::host) fn apply(&self, units: Vec<ManaType>) -> Vec<ManaType> {
        self.options(units).swap_remove(0)
    }

    /// CR 614.5, 616.1. The distinct productions that `units` can become, at least one: each rule
    /// applies at most once, in an order that the player chooses.
    pub(super) fn options(&self, units: Vec<ManaType>) -> Vec<Vec<ManaType>> {
        let mut found: Vec<Vec<ManaType>> = vec![];
        if self.0.len() > MAX_ORDERED {
            let mut units = units;
            for terms in &self.0 {
                if let Some(new) = terms.replace(&units).into_iter().next() {
                    units = new;
                }
            }
            found.push(units);
        } else {
            let mut seen = std::collections::BTreeSet::new();
            let mut open = vec![(0_usize, units)];
            while let Some((used, units)) = open.pop() {
                let letters: String = units.iter().map(|t| letter(*t)).collect();
                if !seen.insert((used, letters)) {
                    continue;
                }
                let mut next = vec![];
                for (i, terms) in self.0.iter().enumerate() {
                    if used & (1 << i) == 0 {
                        let new = terms.replace(&units).into_iter();
                        next.extend(new.map(|units| (used | (1 << i), units)));
                    }
                }
                if next.is_empty() {
                    if !found.contains(&units) {
                        found.push(units);
                    }
                } else {
                    open.extend(next.into_iter().rev());
                }
            }
        }
        // CR 616.1. The player who taps the permanent prefers to multiply last.
        for units in &mut found {
            for factor in &self.1 {
                if units.len().saturating_mul(*factor) <= MAX_MULTIPLIED {
                    *units = units.repeat(*factor);
                }
            }
        }
        found
    }
}

pub(super) fn letter(mana: ManaType) -> char {
    match mana {
        ManaType::White => 'W',
        ManaType::Blue => 'U',
        ManaType::Black => 'B',
        ManaType::Red => 'R',
        ManaType::Green => 'G',
        ManaType::Colorless => 'C',
    }
}

/// `units` as mana symbols.
pub(super) fn label(units: &[ManaType]) -> String {
    units
        .iter()
        .map(|t| format!("{{{}}}", letter(*t)))
        .collect()
}

/// The factor of a well-formed `MULTIPLY_OUTPUT` rule.
fn factor(rule: &RuleModification) -> Option<usize> {
    let n = rule.params.get("factor")?.as_u64()?;
    usize::try_from(n).ok().filter(|n| (2..=16).contains(n))
}

/// The types of mana that `mana` names, as {R}{R} or {C}.
fn mana_types(mana: &str) -> Option<Vec<ManaType>> {
    let mana: fineprint_dsl::mana::ManaCostDSL = mana.parse().ok()?;
    let types = mana.symbols().iter().map(|s| match s {
        ManaSymbol::Colored(c) => Some(ManaType::from_color(*c)),
        ManaSymbol::Colorless => Some(ManaType::Colorless),
        _ => None,
    });
    types.collect()
}

/// The least amount and the output that a well-formed rule states.
fn terms(rule: &RuleModification) -> Option<Terms> {
    let flag = |key: &str| match rule.params.get(key) {
        None => Some(false),
        Some(v) => v.as_bool().filter(|v| *v),
    };
    let same_amount = flag("sameAmount")?;
    let only_colored = flag("onlyColored")?;
    if only_colored && !same_amount {
        return None;
    }
    let from = match rule.params.get("from") {
        None => None,
        // One type of mana in the place of another, unit by unit.
        Some(raw) if same_amount && !only_colored => match mana_types(raw.as_str()?)?.as_slice() {
            [one] => Some(*one),
            _ => return None,
        },
        Some(_) => return None,
    };
    let least = match rule.params.get("atLeast") {
        None if same_amount => 1,
        least => least?.as_u64()?,
    };
    let least = usize::try_from(least).ok().filter(|n| *n > 0)?;
    let mana = rule.params.get("mana")?.as_str()?;
    if mana == CHOSEN {
        // Without `sameAmount` it is one mana of that color, whatever the amount was.
        return Some(Terms {
            least,
            outputs: crate::mana::ManaType::ALL
                .into_iter()
                .filter(|t| *t != ManaType::Colorless)
                .map(|t| vec![t])
                .collect(),
            same_amount,
            only_colored,
            from,
        });
    }
    let output = mana_types(mana)?;
    let most = if same_amount { 1 } else { MAX_OUTPUT };
    (!output.is_empty() && output.len() <= most).then_some(Terms {
        least,
        outputs: vec![output],
        same_amount,
        only_colored,
        from,
    })
}

/// REQ-ING-008. What keeps a rule about the output of permanents from being carried out.
pub(in crate::api::host) fn output_law_fault(rule: &RuleModification) -> Option<String> {
    let action = rule.params.get("action")?.as_str()?;
    if rule.kind != RuleKind::ManaRule || ![PRODUCE_INSTEAD, MULTIPLY_OUTPUT].contains(&action) {
        return None;
    }
    let instead = action == PRODUCE_INSTEAD;
    let known = |key: &str| {
        matches!(key, "action" | "objects")
            || if instead {
                matches!(
                    key,
                    "atLeast" | "mana" | "sameAmount" | "onlyColored" | "from" | ANY_ABILITY
                )
            } else {
                key == "factor"
            }
    };
    let sound = rule.cost.is_none()
        && rule.params.keys().all(|key| known(key))
        && rule
            .params
            .get("objects")
            .is_some_and(|raw| serde_json::from_value::<ObjectSelectorAST>(raw.clone()).is_ok())
        && if instead {
            terms(rule).is_some_and(|terms| {
                // Mana that a spell or a trigger adds is never asked about.
                rule.params
                    .get(ANY_ABILITY)
                    .is_none_or(|v| *v == true && terms.outputs.len() == 1)
            })
        } else {
            factor(rule).is_some()
        };
    (!sound).then(|| {
        let needs = if instead {
            "mana (or CHOSEN) and atLeast (1 or more) or sameAmount with one mana (and onlyColored \
             or from)"
        } else {
            "a factor from 2 to 16"
        };
        format!("MANA_RULE {action}: it needs objects, {needs}, and nothing else")
    })
}

impl World {
    /// The rules for the output of the permanent `id` when its own ability taps it for mana. Read
    /// before the costs of that ability are paid, while the permanent is what it was.
    pub(in crate::api::host) fn output_law(&self, id: ObjectId, taps: bool) -> OutputLaw {
        let mut rules = self
            .play
            .rules
            .entries(RuleKind::ManaRule)
            .iter()
            .filter(|e| taps || e.modification.params.contains_key(ANY_ABILITY))
            .filter(|e| matches!(e.action(), Some(PRODUCE_INSTEAD | MULTIPLY_OUTPUT)))
            .peekable();
        if rules.peek().is_none() {
            return OutputLaw::default();
        }
        let Some(view) = self.object(id).or_else(|| self.lki(id).filter(|_| !taps)) else {
            return OutputLaw::default();
        };
        let rules: Vec<_> = rules.filter(|e| self.covers(e, &view)).collect();
        let of = |action| {
            rules
                .iter()
                .filter(move |e| e.action() == Some(action))
                .map(|e| &e.modification)
        };
        let mut instead: Vec<Terms> = vec![];
        for terms in of(PRODUCE_INSTEAD).filter_map(terms) {
            // A second rule that sets the same type changes nothing.
            if !terms.same_amount || !instead.contains(&terms) {
                instead.push(terms);
            }
        }
        OutputLaw(instead, of(MULTIPLY_OUTPUT).filter_map(factor).collect())
    }
}
