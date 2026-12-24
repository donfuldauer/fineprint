// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Replay logs with inline tokens through the binding protocol (REQ-API-005, REQ-API-002;
//! issue #424). Black-box; synthetic cards.

#[path = "../../fineprint-core/tests/spec_api_hand_support.rs"]
mod hand;

use fineprint_bindings::Engine;
use fineprint_core::api::IRulesEngine;
use fineprint_core::replay::ReplayLog;
use fineprint_dsl::card::CardDefinitionDSL;
use serde_json::{Value, json};

const MAKER: &str = "test.maker";

fn maker(power: i64) -> CardDefinitionDSL {
    hand::sorcery(
        MAKER,
        Value::Null,
        json!([{"op": "CREATE_TOKEN", "count": {"LITERAL": 1},
            "inline": {"cardTypes": ["Creature"], "power": power, "toughness": 3}}]),
        &[],
    )
}

fn recorded() -> (CardDefinitionDSL, ReplayLog) {
    let spell = maker(2);
    let mut table = hand::Table::new(&[(spell.clone(), 10)], 2, 4);
    table.act(MAKER, None);
    let log = table
        .engine
        .export_replay_log(table.session)
        .expect("export");
    (spell, log)
}

fn engine_with(def: &CardDefinitionDSL) -> Engine {
    let mut engine = Engine::new();
    let report = engine
        .call("registerCardDefinitions", json!([[def]]))
        .expect("register");
    assert_eq!(report["rejected"], json!([]), "{report}");
    engine
}

fn inline_ids(log: &ReplayLog) -> Vec<String> {
    log.header
        .definition_hashes
        .keys()
        .filter(|k| k.starts_with("inline."))
        .cloned()
        .collect()
}

fn session(result: &Value) -> u64 {
    let s = &result["session"];
    s.as_u64()
        .or_else(|| s.as_str().and_then(|s| s.parse().ok()))
        .unwrap_or_else(|| panic!("no session: {result}"))
}

fn assert_full(result: &Value, log: &ReplayLog) {
    assert_eq!(
        result["appliedActions"],
        json!(log.actions.len()),
        "{result}"
    );
    assert_eq!(
        result["stateHash"],
        json!(log.final_state_hash()),
        "{result}"
    );
    assert_eq!(result["unconfirmedDefinitions"], json!([]), "{result}");
    session(result);
}

/// p. REQ-API-005, REQ-API-002: load, export and load again through the bindings.
#[test]
fn p_req_api_005_bindings_load_and_export() {
    let (spell, log) = recorded();
    assert_eq!(inline_ids(&log).len(), 1);
    let bytes = log.encode().unwrap();
    let mut engine = engine_with(&spell);
    let result = engine.bytes("loadReplayLog", &bytes).expect("load");
    assert_full(&result, &log);
    let exported = engine
        .export("exportReplayLog", session(&result))
        .expect("export");
    assert_eq!(ReplayLog::decode(&exported).unwrap(), log);
    let again = engine_with(&spell)
        .load(&exported, None)
        .expect("load the export");
    assert_full(&again, &log);
}

/// p. REQ-API-005: `unconfirmedDefinitions` on prefix loads.
#[test]
fn p_req_api_005_bindings_prefix_load() {
    let (spell, log) = recorded();
    let bytes = log.encode().unwrap();
    let ids = json!(inline_ids(&log));
    let first = engine_with(&spell).load(&bytes, Some(0)).expect("load");
    assert_eq!(first["unconfirmedDefinitions"], ids, "{first}");
    assert_eq!(first["appliedActions"], json!(0));
    assert_eq!(first["stateHash"], json!(log.state_hashes[0]));
    session(&first);
    let all = engine_with(&spell)
        .load(&bytes, Some(log.actions.len()))
        .expect("load");
    assert_full(&all, &log);
}

/// p. REQ-API-005: a changed template is drift through the bindings.
#[test]
fn p_req_api_005_bindings_changed_template() {
    let (_, log) = recorded();
    let result = engine_with(&maker(4))
        .load(&log.encode().unwrap(), None)
        .expect("drift is a result");
    assert_eq!(result["session"], Value::Null, "{result}");
    assert_eq!(result["stateHash"], Value::Null, "{result}");
    assert_eq!(result["appliedActions"], json!(0), "{result}");
    assert_eq!(result["unconfirmedDefinitions"], json!([]), "{result}");
    let drift = result["drift"].to_string();
    assert!(drift.contains(MAKER), "{result}");
    assert!(!drift.contains("inline."), "{result}");
}
