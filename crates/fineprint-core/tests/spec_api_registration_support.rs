// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Shared part of the `spec_api_registration_*` tests: what registration and an override say about a
//! definition (REQ-ING-007, REQ-ING-008, REQ-ING-010a). Included with `#[path]`; on its own it is an
//! empty test target. Synthetic cards only.

// Each test file uses its own part of this file.
#![allow(dead_code, unused_imports)]

#[path = "spec_api_definition_error_support.rs"]
mod live;

use fineprint_core::support::{CardOverride, Change};
pub use fineprint_dsl::card::{FaceKind, LayoutBehavior, SupportStatus};
pub use live::*;

/// The status and the faults that registration gives `d`.
pub fn judged(d: &CardDefinitionDSL) -> (SupportStatus, Vec<String>) {
    let (engine, faults) = register(std::slice::from_ref(d));
    let status = engine.card_definition(&d.card_def_id).unwrap();
    (status.support_status, faults)
}
/// Whether the override of a card without abilities by `d` is accepted.
fn overrides(d: &CardDefinitionDSL) -> bool {
    let old = card(&d.card_def_id, "Artifact", &[], "{0}", json!([]));
    let (mut engine, _) = register(std::slice::from_ref(&old));
    let report = engine.register_card_overrides(vec![CardOverride {
        source_id: d.card_def_id.clone(),
        rules_text_hash: old.source.rules_text_hash.clone(),
        override_source: None,
        change: Change::Definition(Box::new(d.clone())),
        tests: vec![],
    }]);
    assert_eq!(report.accepted.len() + report.rejected.len(), 1);
    report.rejected.is_empty()
}
/// Registration has nothing to say against `d`, and it can be an override.
#[track_caller]
pub fn accepted(d: &CardDefinitionDSL) {
    assert_eq!(judged(d), (SupportStatus::AutoParsed, vec![]));
    assert!(overrides(d), "the override is refused");
}
/// `d` is UNSUPPORTED with a fault that contains all of `parts`, and it can't be an override.
#[track_caller]
pub fn refused(d: &CardDefinitionDSL, parts: &[&str]) {
    let (status, faults) = judged(d);
    assert!(
        status == SupportStatus::Unsupported
            && faults.iter().any(|f| parts.iter().all(|p| f.contains(p))),
        "wanted UNSUPPORTED and {parts:?}, got {status:?} {faults:?}"
    );
    assert!(!overrides(d), "the override is accepted");
}
pub fn creatures() -> Value {
    json!({"zones": ["BATTLEFIELD"], "pred": "IS_CREATURE"})
}
/// One characteristic effect.
pub fn part(layer: &str, affected: Value, modification: Value) -> Value {
    json!({"type": "CHAR", "layer": layer, "affected": affected, "modification": modification})
}
pub fn stat(id: &str, part: Value) -> Value {
    json!({"kind": "STATIC", "abilityId": id, "effects": [part]})
}
/// A part that gives `affected` the ability.
pub fn grant(affected: Value, ability: Value) -> Value {
    part(
        "6",
        affected,
        json!({"op": "ADD_ABILITY", "ability": ability}),
    )
}
