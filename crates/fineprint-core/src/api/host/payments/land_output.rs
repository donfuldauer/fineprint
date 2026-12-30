// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! `MANA_RULE` `PRODUCE_INSTEAD`: a permanent that is tapped for at least so much mana produces
//! something else (CR 106.12, 614.1a; REQ-CAST-004, REQ-DSL-014). Previews of a payment and the
//! activation itself read the same rule.

use super::*;
use crate::mana::ManaType;

const PRODUCE_INSTEAD: &str = "PRODUCE_INSTEAD";
/// The most mana that a rule can put in the place of what a permanent makes (R12).
const MAX_OUTPUT: usize = 16;

/// The rules that apply to one permanent, as `(least amount, new output)` in their order.
#[derive(Clone, Default)]
pub(in crate::api::host) struct OutputLaw(Vec<(usize, Vec<ManaType>)>);

impl OutputLaw {
    /// CR 614.5. Each rule applies at most once to the production.
    pub(in crate::api::host) fn apply(&self, mut units: Vec<ManaType>) -> Vec<ManaType> {
        for (least, output) in &self.0 {
            if units.len() >= *least {
                units.clone_from(output);
            }
        }
        units
    }
}

/// The least amount and the output that a well-formed rule states.
fn terms(rule: &RuleModification) -> Option<(usize, Vec<ManaType>)> {
    let least = rule.params.get("atLeast")?.as_u64()?;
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
    (!output.is_empty() && output.len() <= MAX_OUTPUT).then_some((least, output))
}

/// REQ-ING-008. What keeps a `PRODUCE_INSTEAD` rule from being carried out.
pub(in crate::api::host) fn output_law_fault(rule: &RuleModification) -> Option<String> {
    let ours = rule.kind == RuleKind::ManaRule
        && rule
            .params
            .get("action")
            .is_some_and(|v| v == PRODUCE_INSTEAD);
    let known = |key: &str| matches!(key, "action" | "objects" | "atLeast" | "mana");
    let sound = || {
        rule.cost.is_none()
            && rule.params.keys().all(|key| known(key))
            && rule
                .params
                .get("objects")
                .is_some_and(|raw| serde_json::from_value::<ObjectSelectorAST>(raw.clone()).is_ok())
            && terms(rule).is_some()
    };
    (ours && !sound()).then(|| {
        "MANA_RULE PRODUCE_INSTEAD: it needs objects, atLeast (1 or more) and mana, and nothing else"
            .into()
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
            .filter(|e| taps && e.action() == Some(PRODUCE_INSTEAD))
            .peekable();
        if rules.peek().is_none() {
            return OutputLaw::default();
        }
        let Some(view) = self.object(id) else {
            return OutputLaw::default();
        };
        OutputLaw(
            rules
                .filter(|e| self.covers(e, &view))
                .filter_map(|e| terms(&e.modification))
                .collect(),
        )
    }
}
