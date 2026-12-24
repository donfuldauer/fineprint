// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Replay logs with inline tokens through the binding protocol (REQ-API-005, REQ-API-002;
//! issue #424). Black-box; synthetic cards.

use fineprint_bindings::Engine;
use fineprint_core::replay::ReplayLog;
use fineprint_dsl::card::CardDefinitionDSL;
use serde_json::{Value, json};

const MAKER: &str = "test.maker";

/// A free sorcery whose SPELL ability creates an inline creature token.
fn maker(power: i64) -> CardDefinitionDSL {
    let mut card: Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/cards/creatures/vanilla_green_2_2.json"
    ))
    .unwrap();
    card["cardDefId"] = json!(MAKER);
    let face = card["faces"][0].as_object_mut().unwrap();
    face.remove("power");
    face.remove("toughness");
    face.insert("cardTypes".into(), json!(["Sorcery"]));
    face.insert("manaCost".into(), json!("{0}"));
    face.insert(
        "abilities".into(),
        json!([{"kind": "SPELL", "abilityId": "run", "effect": [{"op": "CREATE_TOKEN",
            "count": {"LITERAL": 1},
            "inline": {"cardTypes": ["Creature"], "power": power, "toughness": 3}}]}]),
    );
    let card: CardDefinitionDSL = serde_json::from_value(card).unwrap();
    card.seal().unwrap()
}

/// The log of a two-seat match up to the resolution of the first maker spell.
fn recorded() -> (CardDefinitionDSL, ReplayLog) {
    let spell = maker(2);
    let mut engine = engine_with(&spell);
    let mut format = engine.call("getFormats", json!([])).unwrap()[0].clone();
    format["banlistRef"] = Value::Null;
    format["deck"]["minMain"] = json!(8);
    format["deck"]["maxCopies"] = json!(8);
    let deck = json!({"main": [{"cardDefId": MAKER, "count": 8}], "sideboard": []});
    let config = json!({"format": format, "decks": [deck, deck], "startingPlayer": null});
    let id = engine.call("createMatch", json!([config, 7])).unwrap();
    let mut cast = false;
    for _ in 0..20 {
        let q = engine.call("getPendingChoice", json!([id])).unwrap();
        let offered = q["payload"]["actions"]
            .as_array()
            .and_then(|actions| actions.iter().find(|a| a.get("initiateCast").is_some()))
            .filter(|_| !cast);
        cast |= offered.is_some();
        let response = offered.unwrap_or(&q["defaultOnTimeout"]);
        let answer = json!({"requestId": q["requestId"], "response": response});
        engine
            .call("submitAction", json!([id, q["chooser"], answer]))
            .unwrap();
        let state = engine.call("getOmniscientState", json!([id])).unwrap();
        if cast && state["zones"]["stack"] == json!([]) {
            let bytes = engine
                .export("exportReplayLog", id.as_u64().unwrap())
                .expect("export");
            return (spell, ReplayLog::decode(&bytes).unwrap());
        }
    }
    panic!("the spell did not resolve");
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
    result["session"]
        .as_u64()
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
