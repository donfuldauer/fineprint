// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Spec test: every keyword macro's CR reference is in the citation index (REQ-DSL-014,
//! REQ-DOC-001; SRS 14.7 "Each macro SHALL carry its CR reference, and SHALL be covered by the
//! citation CI"). Reads `docs/cr-citations.json` with `std::fs` (a test-time read of a
//! repository file, not a rules path). Not a replacement for `cargo xtask cr check`.

use std::path::PathBuf;

use fineprint_core::keywords::KeywordRegistry;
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
    for m in KeywordRegistry::evergreen().iter() {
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
