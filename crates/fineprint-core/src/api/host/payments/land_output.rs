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
/// The most mana one production can grow to through multiplication (R12).
const MAX_MULTIPLIED: usize = 4096;
/// The most mana that a rule can put in the place of what a permanent makes (R12).
const MAX_OUTPUT: usize = 16;

/// The rules that apply to one permanent, in their order.
#[derive(Clone, Default)]
pub(in crate::api::host) struct OutputLaw(Vec<Terms>, Vec<usize>);

/// What one `PRODUCE_INSTEAD` rule does to a production of at least `least` mana.
#[derive(Clone)]
struct Terms {
    least: usize,
    output: Vec<ManaType>,
    /// The amount stays; only its type is `output`.
    same_amount: bool,
}

impl OutputLaw {
    /// CR 614.5. Each rule applies at most once to the production.
    pub(in crate::api::host) fn apply(&self, mut units: Vec<ManaType>) -> Vec<ManaType> {
        for terms in &self.0 {
            if units.len() < terms.least {
                continue;
            }
            if terms.same_amount {
                units = terms.output.repeat(units.len());
            } else {
                units.clone_from(&terms.output);
            }
        }
        // CR 616.1. The player who taps the permanent prefers to multiply last.
        for factor in &self.1 {
            if units.len().saturating_mul(*factor) <= MAX_MULTIPLIED {
                units = units.repeat(*factor);
            }
        }
        units
    }
}

/// The factor of a well-formed `MULTIPLY_OUTPUT` rule.
fn factor(rule: &RuleModification) -> Option<usize> {
    let n = rule.params.get("factor")?.as_u64()?;
    usize::try_from(n).ok().filter(|n| (2..=16).contains(n))
}

/// The least amount and the output that a well-formed rule states.
fn terms(rule: &RuleModification) -> Option<Terms> {
    let same_amount = match rule.params.get("sameAmount") {
        None => false,
        Some(v) => v.as_bool().filter(|v| *v)?,
    };
    let least = match rule.params.get("atLeast") {
        None if same_amount => 1,
        least => least?.as_u64()?,
    };
    let mana: fineprint_dsl::mana::ManaCostDSL = rule.params.get("mana")?.as_str()?.parse().ok()?;
    let output = mana
        .symbols()
        .iter()
        .map(|s| match s {
            ManaSymbol::Colored(c) => Some(ManaType::from_color(*c)),
            ManaSymbol::Colorless => Some(ManaType::Colorless),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    let least = usize::try_from(least).ok().filter(|n| *n > 0)?;
    let most = if same_amount { 1 } else { MAX_OUTPUT };
    (!output.is_empty() && output.len() <= most).then_some(Terms {
        least,
        output,
        same_amount,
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
                matches!(key, "atLeast" | "mana" | "sameAmount")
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
            terms(rule).is_some()
        } else {
            factor(rule).is_some()
        };
    (!sound).then(|| {
        let needs = if instead {
            "mana and atLeast (1 or more) or sameAmount with one mana"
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
            .filter(|e| taps && matches!(e.action(), Some(PRODUCE_INSTEAD | MULTIPLY_OUTPUT)))
            .peekable();
        if rules.peek().is_none() {
            return OutputLaw::default();
        }
        let Some(view) = self.object(id) else {
            return OutputLaw::default();
        };
        let rules: Vec<_> = rules.filter(|e| self.covers(e, &view)).collect();
        let of = |action| {
            rules
                .iter()
                .filter(move |e| e.action() == Some(action))
                .map(|e| &e.modification)
        };
        OutputLaw(
            of(PRODUCE_INSTEAD).filter_map(terms).collect(),
            of(MULTIPLY_OUTPUT).filter_map(factor).collect(),
        )
    }
}
