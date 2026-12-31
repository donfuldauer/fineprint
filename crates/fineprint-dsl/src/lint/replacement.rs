// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! `FPL-TIER-HINT` (REQ-ING-009, REQ-DSL-009): a replacement's `tierHint` must be consistent
//! with CR 616.1b–d. All three tiers are about how an object enters the battlefield, so a hint
//! needs an `ENTERS` matcher and at least one operation that modifies the entry. An absent hint
//! is never a finding (the effect then sits in tier 616.1e), and `isSelfReplacement` (616.1a) is
//! independent of the hint (CR-043).

use super::walk::CardFacts;
use super::{Lint, LintId, Severity, push};
use crate::ability::{AbilityAST, EventKind, FilterValue, ReplacementOp, TierHint};
use crate::card::CardDefinitionDSL;

/// Checks every typed REPLACEMENT ability with a `tierHint`.
pub(super) fn check(_def: &CardDefinitionDSL, facts: &CardFacts<'_>, out: &mut Vec<Lint>) {
    for a in &facts.abilities {
        let AbilityAST::Replacement(r) = a.typed else {
            continue;
        };
        let Some(hint) = r.tier_hint else { continue };
        // CR 616.1b, CR 616.1c, CR 616.1d: each tier modifies how an object enters the
        // battlefield.
        if r.matcher.event != EventKind::Enters {
            push(
                out,
                LintId::TIER_HINT,
                Severity::Error,
                a.location(),
                format!(
                    "tierHint {hint} needs a replacement of the ENTERS event, found {} \
                     (CR 616.1b-d)",
                    r.matcher.event
                ),
            );
        }
        if entry_tier(&r.replace_with) != Some(hint) {
            push(
                out,
                LintId::TIER_HINT,
                Severity::Error,
                a.location(),
                format!("tierHint {hint} does not match the entry modification (CR 616.1b-d)"),
            );
        }
    }
}

/// CR 616.1b–d: classify the earliest applicable modification across the whole effect.
fn entry_tier(ops: &[ReplacementOp]) -> Option<TierHint> {
    let mut tier = None;
    for op in ops {
        if matches!(op, ReplacementOp::CopyEntry { .. }) {
            tier = Some(TierHint::CopyEtb);
        }
        let ReplacementOp::ModifyEvent { set } = op else {
            continue;
        };
        if matches!(set.get("controller"), Some(FilterValue::Name(v)) if v == "CONTROLLER" || v == "CHOSEN_OPPONENT")
        {
            return Some(TierHint::ControlEtb);
        }
        if matches!(set.get("copyFrom"), Some(FilterValue::Name(v)) if v=="SOURCE" || v=="ATTACHED_TO")
        {
            tier = Some(TierHint::CopyEtb);
        } else if set.get("backFace") == Some(&FilterValue::Bool(true)) {
            tier.get_or_insert(TierHint::BackFaceEtb);
        }
    }
    tier
}
