// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Keyword replacement and prevention abilities in live matches (REQ-DSL-014, REQ-EVENT-001).

#[path = "spec_api_hand_support.rs"]
mod hand;

use fineprint_dsl::card::CardDefinitionDSL;
use hand::*;
use serde_json::{Value, json};

fn kw(name: &str, params: Value) -> Value {
    let mut k = json!({"kind": "KEYWORD", "abilityId": "kw", "keyword": name});
    if !params.is_null() {
        k["params"] = params;
    }
    k
}

/// The same keyword as a second instance with its own ability id.
fn again(mut keyword: Value) -> Value {
    keyword["abilityId"] = json!("kw2");
    keyword
}

fn creature(id: &str, abilities: Value) -> CardDefinitionDSL {
    card(id, "Creature", &[], "{0}", abilities)
}

fn creatures() -> Value {
    json!({"zones": ["BATTLEFIELD"], "pred": "IS_CREATURE"})
}

/// `n` damage from this spell to each creature.
fn hit(n: i64) -> Value {
    json!({"op": "DEAL_DAMAGE", "source": {"ref": "SELF"}, "recipients": creatures(),
        "amount": {"LITERAL": n}})
}

/// Whether a 2/2 with `abilities` survives the resolution of `effect`.
fn survives(abilities: Value, effect: Value) -> bool {
    let mut t = Table::new(
        &[
            (creature("test.k", abilities), 1),
            (sorcery("test.hit", Value::Null, effect, &[]), 1),
        ],
        2,
        0,
    );
    t.act("test.k", None);
    t.act("test.hit", None);
    t.count("battlefield", "test.k") == 1
}

// REQ-DSL-014, REQ-EVENT-001. CR 702.64a, 702.64b, 702.64c, 615.7.
#[test]
fn req_dsl_014_absorb_prevents_n_from_each_damage_event() {
    let absorb = kw("ABSORB", json!({"n": 1}));
    assert!(!survives(json!([]), json!([hit(2)])), "control");
    assert!(survives(json!([absorb]), json!([hit(2)])), "702.64a");
    assert!(!survives(json!([absorb]), json!([hit(3)])), "702.64a");
    // CR 702.64b. The same source at another time.
    assert!(survives(json!([absorb]), json!([hit(1), hit(2)])));
    assert!(!survives(json!([absorb]), json!([hit(2), hit(2)])));
    // CR 702.64c.
    let twice = json!([absorb, again(absorb.clone())]);
    assert!(survives(twice.clone(), json!([hit(3)])));
    assert!(!survives(twice, json!([hit(4)])));
}
