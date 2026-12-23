// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-LAYER-002, REQ-CORE-002: counters apply at the time they were put on, in a live match
//! (CR 613.7c).
#[path = "spec_api_board_support.rs"]
mod board;
use board::*;
use serde_json::json;

/// Whether the creature flies after each step of `order`.
fn flies(order: &[&str]) -> Vec<bool> {
    let strip = card(
        "test.strip",
        &["Enchantment"],
        None,
        vec![
            json!({"kind":"STATIC","abilityId":"s","effects":[{"type":"CHAR","layer":"6",
            "affected":creatures(),"modification":{"op":"REMOVE_ALL_ABILITIES"}}]}),
        ],
    );
    let lever = card(
        "test.lever",
        &["Artifact"],
        None,
        vec![
            act(
                "put",
                free(),
                json!([{"op":"PUT_COUNTERS","objects":creatures(),"kind":"flying",
                "count":{"LITERAL":1}}]),
            ),
            act(
                "take",
                free(),
                json!([{"op":"REMOVE_COUNTERS","objects":creatures(),"kind":"flying",
                "count":{"LITERAL":1}}]),
            ),
        ],
    );
    let mut g = Game::new(vec![bear(), strip, lever]);
    g.cast("test.ref_bear");
    g.cast("test.lever");
    order
        .iter()
        .map(|&step| {
            if step == "strip" {
                g.cast("test.strip");
            } else {
                g.activate(step);
            }
            g.permanent("test.ref_bear")["evaluatedCharacteristics"]
                .to_string()
                .to_lowercase()
                .contains("flying")
        })
        .collect()
}

/// REQ-LAYER-002, CR 613.7c, 122.1b: a keyword counter put on after an ability-removing
/// effect began grants its keyword; one put on before does not.
#[test]
fn req_layer_002_keyword_counter_applies_at_its_own_time() {
    assert_eq!(flies(&["put", "strip"]), [true, false]);
    assert_eq!(flies(&["strip", "put"]), [false, true]);
}

/// REQ-LAYER-002, CR 613.7c: another counter of the kind gives all of them its timestamp, and
/// removing one leaves the timestamp of the rest.
#[test]
fn req_layer_002_later_counter_restamps_its_kind() {
    assert_eq!(
        flies(&["put", "strip", "put", "take", "take"]),
        [true, false, true, true, false]
    );
}
