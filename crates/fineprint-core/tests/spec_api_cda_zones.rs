// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-LAYER-001, REQ-LAYER-002: characteristic-defining STATIC abilities function in every
//! zone (CR 604.3, 113.6a), in a live match.
#[path = "spec_api_board_support.rs"]
mod board;
use board::*;
use fineprint_dsl::card::CardDefinitionDSL;
use serde_json::{Value, json};

fn cda(effects: Value) -> CardDefinitionDSL {
    card(
        "test.cda",
        &["Creature"],
        Some((1, 1)),
        vec![json!({"kind":"STATIC","abilityId":"s","effects":effects})],
    )
}
fn black(is_cda: bool) -> Value {
    json!({"type":"CHAR","layer":"5","affected":{"ref":"SELF"},
        "modification":{"op":"SET_COLORS","colors":["B"]},"isCDA":is_cda})
}
fn elf() -> Value {
    json!({"type":"CHAR","layer":"4","affected":{"ref":"SELF"},
        "modification":{"op":"ADD_TYPES","subtypes":["Elf"]},"isCDA":true})
}
fn sized(zone: &str) -> Value {
    json!({"type":"CHAR","layer":"7a","affected":{"ref":"SELF"},"isCDA":true,
        "modification":{"op":"SET_BASE_PT",
            "power":{"COUNT":{"zones":[zone],"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}}},
            "toughness":3}})
}
fn is_black() -> Value {
    json!({"pred":"HAS_COLOR","value":{"name":"black"}})
}
fn is_elf() -> Value {
    json!({"pred":"HAS_SUBTYPE","value":{"name":"Elf"}})
}

/// How many cards in `zone` match `pred` when `def` is moved there from the hand.
fn count(def: CardDefinitionDSL, zone: &str, mut pred: Value) -> i64 {
    pred["zones"] = json!([zone]);
    let creature = json!({"zones":["HAND"],"pred":"IS_CREATURE"});
    let lever = card(
        "test.lever",
        &["Artifact"],
        None,
        vec![
            act(
                "count",
                free(),
                json!([{"op":"GAIN_LIFE","player":you(),"amount":{"COUNT":pred}}]),
            ),
            act(
                "move",
                free(),
                json!([{"op":"MOVE","objects":creature,"toZone":zone}]),
            ),
        ],
    );
    let mut g = Game::new(vec![def, lever]);
    g.cast("test.lever");
    if zone != "HAND" {
        g.activate("move");
    }
    let before = g.life();
    g.activate("count");
    g.life() - before + 1
}

/// REQ-LAYER-001, CR 604.3, 613.1d-e: colors and subtypes, once each, in every zone.
#[test]
fn req_layer_001_cda_colors_and_subtypes_in_every_zone() {
    let both = || cda(json!([elf(), black(true)]));
    for zone in ["BATTLEFIELD", "HAND", "GRAVEYARD", "EXILE"] {
        assert_eq!(count(both(), zone, is_black()), 1, "{zone}");
        assert_eq!(count(both(), zone, is_elf()), 1, "{zone}");
    }
}

/// REQ-LAYER-001, CR 113.6, 604.3a: the same ability without the CDA mark functions only on
/// the battlefield.
#[test]
fn req_layer_001_other_statics_stay_on_the_battlefield() {
    assert_eq!(
        count(cda(json!([black(false)])), "BATTLEFIELD", is_black()),
        1
    );
    assert_eq!(count(cda(json!([black(false)])), "HAND", is_black()), 0);
}

/// REQ-LAYER-001, CR 604.3, 613.4a, 109.5: a counted power is defined in the hand too, for the
/// owner, and follows the board.
#[test]
fn req_layer_001_cda_power_counts_in_hand_and_on_battlefield() {
    for (zone, held, played) in [("BATTLEFIELD", [0, 1], 2), ("GRAVEYARD", [0, 0], 0)] {
        let trinket = |id: &str| card(id, &["Artifact"], None, vec![]);
        let mut g = Game::new(vec![
            cda(json!([sized(zone)])),
            trinket("test.trinket_a"),
            trinket("test.trinket_b"),
        ]);
        let in_hand = |g: &Game| -> Value {
            let v = g.view();
            let hand = v["zones"]["hands"]["PLAYER_1"].as_array().unwrap();
            let own = hand.iter().find(|o| o["cardDefId"] == "test.cda").unwrap();
            own["evaluatedCharacteristics"].clone()
        };
        assert_eq!(in_hand(&g)["power"], held[0], "{zone}");
        assert_eq!(in_hand(&g)["toughness"], 3, "{zone}");
        g.cast("test.trinket_a");
        assert_eq!(in_hand(&g)["power"], held[1], "{zone}");
        g.cast("test.trinket_b");
        g.cast("test.cda");
        assert_eq!(g.power("test.cda"), played, "{zone}");
    }
}

/// REQ-LAYER-005, CR 604.3, 613.4a: evaluating the one card gives what the whole board gives.
#[test]
fn req_layer_005_cda_power_in_hand_by_single_object_evaluation() {
    let strong = json!({"pred":"POWER","cmp":"EQ","value":{"LITERAL":1}});
    for zone in ["HAND", "GRAVEYARD", "EXILE"] {
        let mut def = cda(json!([sized("BATTLEFIELD")]));
        def.faces[0].power = Some(serde_json::from_value(json!({"LITERAL":0})).unwrap());
        assert_eq!(
            count(def.seal().unwrap(), zone, strong.clone()),
            1,
            "{zone}"
        );
    }
}
