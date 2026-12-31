// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Bots answer requests with few legal answers, and one refused card doesn't stop the others
//! (REQ-TEST-001, REQ-API-002, REQ-NFR-002). Synthetic cards.
use fineprint_bindings::Engine;
use fineprint_core::api::{IRulesEngine, RulesEngine};
use fineprint_dsl::card::CardDefinitionDSL;
use serde_json::{Value, json};

const N: usize = 12;

fn fighter(id: &str, rule: Value) -> CardDefinitionDSL {
    let mut card: Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/cards/creatures/vanilla_green_2_2.json"
    ))
    .unwrap();
    card["cardDefId"] = json!(id);
    let face = card["faces"][0].as_object_mut().unwrap();
    face.insert("name".into(), json!(id));
    face.insert("manaCost".into(), json!("{0}"));
    face.insert(
        "abilities".into(),
        json!([{"kind":"STATIC","abilityId":"must","effects":[rule]}]),
    );
    serde_json::from_value::<CardDefinitionDSL>(card)
        .unwrap()
        .seal()
        .unwrap()
}

/// Seat 1 (and seat 2) cast 12 free fighters. Returns at the first request `stop` with >= N rows.
fn table(rule: Value, stop: &str, list: &str) -> (Engine, Value, Value) {
    let card = fighter("test.forced", rule);
    let mut e = Engine::new();
    let r = e.call("registerCardDefinitions", json!([[card]])).unwrap();
    assert_eq!(r["rejected"], json!([]), "{r}");
    let mut f = e.call("getFormats", json!([])).unwrap()[0].clone();
    f["banlistRef"] = Value::Null;
    f["deck"]["minMain"] = json!(40);
    f["deck"]["maxCopies"] = json!(40);
    f["startingHandSize"] = json!(N);
    f["startingLife"] = json!(500);
    let deck = json!({"main":[{"cardDefId":"test.forced","count":40}],"sideboard":[]});
    let s = e
        .call(
            "createMatch",
            json!([{"format":f,"decks":[deck,deck],"startingPlayer":1}, 7]),
        )
        .unwrap();
    for _ in 0..3000 {
        let q = e.call("getPendingChoice", json!([s])).unwrap();
        let p = &q["payload"];
        if q["choiceType"] == stop && p[list].as_array().is_some_and(|a| a.len() >= N) {
            return (e, s, q);
        }
        let response = p["actions"]
            .as_array()
            .and_then(|a| a.iter().find(|a| a.get("initiateCast").is_some()))
            .cloned()
            .unwrap_or_else(|| {
                if stop == "DECLARE_BLOCKERS" && q["choiceType"] == "DECLARE_ATTACKERS" {
                    // One attacker.
                    let a = &p["attackers"][0];
                    let (id, t) = if a.is_array() {
                        (&a[0], &a[1][0])
                    } else {
                        (&a["id"], &a["targets"][0])
                    };
                    if !id.is_null() {
                        return json!({"submitAttackers":{"attacks":[[id, t]]}});
                    }
                }
                q["defaultOnTimeout"].clone()
            });
        e.call(
            "submitAction",
            json!([s, q["chooser"], {"requestId":q["requestId"],"response":response}]),
        )
        .unwrap_or_else(|m| panic!("{m}: {response} for {q}"));
    }
    panic!("no {stop}");
}

/// The timeout default proves that a legal answer exists.
fn check(method: &str, rule: Value, stop: &str, list: &str) {
    let (mut e, s, q) = table(rule, stop, list);
    let fork = e.call("forkMatch", json!([s])).unwrap();
    let step = e.call(method, json!([fork, 0]));
    e.call(
        "submitAction",
        json!([s, q["chooser"], {"requestId":q["requestId"],"response":q["defaultOnTimeout"]}]),
    )
    .expect("the default is legal");
    assert!(step.is_ok(), "{method} {stop}: {step:?}");
}
fn attack() -> Value {
    json!({"type":"RULE","kind":"ATTACK_REQUIREMENT","attackers":{"ref":"SELF"}})
}
fn block() -> Value {
    json!({"type":"RULE","kind":"BLOCK_REQUIREMENT","blockers":{"ref":"SELF"}})
}

#[test]
fn bot_step_forced_attack() {
    check("botStep", attack(), "DECLARE_ATTACKERS", "attackers");
}
#[test]
fn demo_bot_step_forced_block() {
    check("demoBotStep", block(), "DECLARE_BLOCKERS", "blockers");
}

#[test]
fn wrong_hash_is_rejected_per_card() {
    let good = fighter("test.good", attack());
    let mut bad = fighter("test.bad", attack());
    bad.definition_hash = good.definition_hash.clone();
    let native = RulesEngine::new().register_card_definitions(vec![good.clone(), bad.clone()]);
    assert_eq!(native.rejected.len(), 1);
    let r = Engine::new().call("registerCardDefinitions", json!([[good, bad]]));
    let r = r.expect("a report with one accepted and one rejected card");
    assert_eq!(r["accepted"], json!(["test.good"]));
    assert_eq!(r["rejected"][0]["cardDefId"], "test.bad");
    assert_eq!(r["rejected"].as_array().unwrap().len(), 1);
}

#[test]
fn another_version_is_rejected_per_card() {
    let good = fighter("test.good", attack());
    let mut bad = json!(fighter("test.bad", attack()));
    bad["dslVersion"] = json!("999.0.0");
    let r = Engine::new()
        .call("registerCardDefinitions", json!([[bad, good]]))
        .unwrap();
    assert_eq!(r["accepted"], json!(["test.good"]));
    assert_eq!(r["rejected"][0]["cardDefId"], "test.bad");
}

fn card(id: &str, ability: Value) -> CardDefinitionDSL {
    let mut card: Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/cards/creatures/vanilla_green_2_2.json"
    ))
    .unwrap();
    card["cardDefId"] = json!(id);
    card["faces"][0]["manaCost"] = json!("{0}");
    card["faces"][0]["abilities"] = json!([ability]);
    serde_json::from_value::<CardDefinitionDSL>(card)
        .unwrap()
        .seal()
        .unwrap()
}

#[test]
fn bots_find_a_number_that_a_target_has_to_match() {
    let enters = json!({"mode":"EVENT","event":{"kind":"ENTERS","subject":{"ref":"SELF"}}});
    let cards = [
        card(
            "test.lose",
            json!({"kind":"TRIGGERED","trigger":enters,"abilityId":"lose",
            "effect":[{"op":"LOSE_LIFE","player":{"ref":"EACH_OPPONENT"},"amount":"X"}]}),
        ),
        card(
            "test.aimed",
            json!({"kind":"TRIGGERED","trigger":enters,"abilityId":"aimed",
            "effect":[{"op":"DESTROY","objects":{"ref":"TARGET","slot":0}}],
            "targets":[{"slot":0,"min":1,"max":1,"selector":{"zones":["BATTLEFIELD"],"op":"AND",
            "conditions":[{"pred":"IS_CREATURE"},{"pred":"POWER","cmp":"EQ","value":"X"}]}}]}),
        ),
    ];
    let mut failures = vec![];
    for (method, seeds) in [("botStep", 6..7u64), ("demoBotStep", 24..25)] {
        for seed in seeds {
            let mut engine = Engine::new();
            let report = engine
                .call("registerCardDefinitions", json!([cards]))
                .unwrap();
            assert_eq!(report["rejected"], json!([]), "{report}");
            let mut format = engine
                .call("getFormats", json!([]))
                .unwrap()
                .as_array()
                .unwrap()
                .iter()
                .find(|f| f["id"] == "core-duel" || f["formatId"] == "core-duel")
                .expect("core-duel")
                .clone();
            format["banlistRef"] = Value::Null;
            format["deck"]["minMain"] = json!(2);
            format["startingHandSize"] = json!(5);
            let deck = json!({"main":[{"cardDefId":"test.lose","count":3},
                {"cardDefId":"test.aimed","count":3}],"sideboard":[]});
            let config = json!({"format":format,"decks":[deck,deck],"startingPlayer":null});

            let id = engine.call("createMatch", json!([config, seed])).unwrap();
            let mut done = false;
            for _ in 0..2000 {
                let q = engine.call("getPendingChoice", json!([id])).unwrap();
                if q.is_null() {
                    done = true;
                    break;
                }
                if let Err(e) = engine.call(method, json!([id, seed])) {
                    let again = engine.call(method, json!([id, seed])).is_ok();
                    failures.push(format!("{method} seed {seed}: {e}; a second call works: {again}; min {} max {} payload {}",
                        q["min"], q["max"], q["payload"]));
                    done = true;
                    break;
                }
            }
            assert!(done, "{method} seed {seed}: no end in 2000 steps");
        }
    }
    assert!(
        failures.is_empty(),
        "{} failures:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
