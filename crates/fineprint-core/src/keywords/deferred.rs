// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The deferred keywords (REQ-DSL-014, SRS 14.7): CR 702 keyword abilities that have no macro
//! because they belong to variants or products outside two-player constructed play. See
//! `docs/DECISIONS.md`, "#76 FP-074".

/// A keyword ability that is documented as deferred (REQ-DSL-014).
///
/// A keyword in [`DEFERRED_KEYWORDS`] has no macro and makes any card that uses it UNSUPPORTED
/// (SRS 14.7, REQ-ING-005).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeferredKeyword {
    /// Upper-case snake keyword id, as in the rules vocabulary.
    pub id: &'static str,
    /// The heading name as the CR spells it.
    pub name: &'static str,
    /// The heading rule of the keyword (CR 702.N).
    pub cr_ref: &'static str,
    /// The CR rules that justify the deferral.
    pub cr_rules: &'static [&'static str],
    /// Why the keyword is deferred.
    pub reason: &'static str,
    /// The milestone that may take it up.
    pub milestone: &'static str,
}

/// The deferred keywords, ascending by id. None has a macro: each is the UNSUPPORTED binding of
/// SRS 14.7 and REQ-ING-005.
pub const DEFERRED_KEYWORDS: &[DeferredKeyword] = &[
    // CR 702.106a, CR 315.1.
    DeferredKeyword {
        id: "HIDDEN_AGENDA",
        name: "Hidden Agenda",
        cr_ref: "702.106",
        cr_rules: &["702.106a"],
        reason: "conspiracy cards only; CR 315.1: conspiracy cards are not used in constructed play",
        milestone: "M3 (variants, #137 FP-135)",
    },
    // CR 702.124a.
    DeferredKeyword {
        id: "PARTNER",
        name: "Partner",
        cr_ref: "702.124",
        cr_rules: &["702.124a"],
        reason: "modifies Commander deck construction (702.124a), not a two-player constructed rule",
        milestone: "M2 (Commander, #127 FP-125)",
    },
    // CR 702.159a, CR 718.1.
    DeferredKeyword {
        id: "VISIT",
        name: "Visit",
        cr_ref: "702.159",
        cr_rules: &["702.159a", "718.1"],
        reason: "found on Attraction cards only (702.159a, 718.1)",
        milestone: "M3 (variants, #139 FP-137)",
    },
];

/// The deferred keyword with id `id`, if any (REQ-DSL-014). A hit means the keyword has no macro
/// and a card using it is UNSUPPORTED (SRS 14.7, REQ-ING-005).
#[must_use]
pub fn deferred_keyword(id: &str) -> Option<&'static DeferredKeyword> {
    DEFERRED_KEYWORDS.iter().find(|d| d.id == id)
}
