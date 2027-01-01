// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Spec test: every keyword macro's CR reference is in the citation index (REQ-DSL-014,
//! REQ-DOC-001; SRS 14.7 "Each macro SHALL carry its CR reference, and SHALL be covered by the
//! citation CI"). Reads `docs/cr-citations.json` with `std::fs` (a test-time read of a
//! repository file, not a rules path). Not a replacement for `cargo xtask cr check`.

use std::path::PathBuf;

use std::collections::BTreeSet;

use fineprint_core::keywords::{ACTION_IDS, DEFERRED_KEYWORDS, KeywordRegistry};
use fineprint_dsl::vocab::RulesVocabulary;
use serde_json::Value;

/// The `citations` object of docs/cr-citations.json.
fn citations() -> serde_json::Map<String, Value> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("docs")
        .join("cr-citations.json");
    let bytes =
        std::fs::read(&path).unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()));
    let doc: Value = serde_json::from_slice(&bytes).expect("cr-citations.json is JSON");
    doc.get("citations")
        .and_then(Value::as_object)
        .cloned()
        .expect("a citations object")
}

/// REQ-DSL-014, REQ-DOC-001: every macro's cr_ref and every cr_rules entry is indexed.
#[test]
fn req_dsl_014_req_doc_001_every_macro_rule_is_indexed() {
    let index = citations();
    let mut missing = Vec::new();
    for m in KeywordRegistry::with_all().iter() {
        // A keyword of docs/EXT-DIGITAL.md: the CR doesn't have it.
        if m.cr_ref == fineprint_dsl::vocab::EXTENSION_REF {
            continue;
        }
        for r in std::iter::once(&m.cr_ref).chain(m.cr_rules.iter()) {
            if !index.contains_key(*r) {
                missing.push(format!("{}: {r}", m.id));
            }
        }
    }
    assert!(
        missing.is_empty(),
        "not in docs/cr-citations.json: {missing:?}"
    );
}

/// REQ-DSL-014, REQ-DOC-001: every deferred keyword's cr_ref and cr_rules entry is indexed
/// (CR 315.1, 702.106a, 702.124a, 702.159a, 718.1).
#[test]
fn req_dsl_014_req_doc_001_every_deferred_rule_is_indexed() {
    let index = citations();
    let mut missing = Vec::new();
    for d in DEFERRED_KEYWORDS {
        for r in std::iter::once(&d.cr_ref).chain(d.cr_rules.iter()) {
            if !index.contains_key(*r) {
                missing.push(format!("{}: {r}", d.id));
            }
        }
    }
    assert!(
        missing.is_empty(),
        "not in docs/cr-citations.json: {missing:?}"
    );
}

/// REQ-DSL-014, CR 701: the keyword action ids cover every vocabulary keywordAction.
#[test]
fn req_dsl_014_action_ids_cover_the_vocabulary_keyword_actions() {
    let vocab = RulesVocabulary::bundled().expect("bundled vocabulary");
    let want: BTreeSet<&str> = vocab
        .keyword_actions
        .iter()
        .map(|k| k.id.as_str())
        .collect();
    let have: BTreeSet<&str> = ACTION_IDS.iter().copied().collect();
    assert_eq!(
        have, want,
        "ACTION_IDS differs from vocabulary keywordActions"
    );
}
