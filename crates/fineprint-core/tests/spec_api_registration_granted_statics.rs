// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! A static ability that an effect grants applies its own effects from layer 6 on, with the timestamp
//! of CR 613.7a; one with an effect in an earlier layer is refused (REQ-ING-007, REQ-ING-008,
//! REQ-LAYER-001, REQ-LAYER-003, REQ-DSL-014; issue #459). Public API only; synthetic cards only.

#[path = "spec_api_registration_support.rs"]
mod support;

use support::*;

const BEAR: &str = "test.bear";
const OTHER: &str = "test.other";
const BLESSING: &str = "test.blessing";

fn sized(op: &str, n: i64) -> Value {
    json!({"op": op, "power": n, "toughness": n})
}
/// "This gets +n/+n."
fn bigger(id: &str, n: i64) -> Value {
    stat(id, part("7c", itself(), sized("MODIFY_PT", n)))
}
/// "This has base power and toughness n/n."
fn base(id: &str, n: i64) -> Value {
    stat(id, part("7b", itself(), sized("SET_BASE_PT", n)))
}
/// An artifact: "Creatures have `ability`."
fn lord(id: &str, ability: Value) -> CardDefinitionDSL {
    let own = stat("own", grant(creatures(), ability));
    card(id, "Artifact", &[], "{0}", json!([own]))
}
/// "Until end of turn, creatures gain `ability`."
fn blessing(id: &str, ability: Value) -> CardDefinitionDSL {
    let effect = json!({"op": "CREATE_CONTINUOUS_EFFECT", "effects": [grant(creatures(), ability)],
        "duration": {"kind": "UNTIL_END_OF_TURN"}});
    ritual(id, json!([effect]))
}
fn plain() -> CardDefinitionDSL {
    bear(BEAR, json!([]))
}

/// REQ-LAYER-001, REQ-DSL-014, CR 611.3a, 613.1f: the grant of a printed static ability applies while
/// its source is there.
#[test]
fn req_layer_001_granted_by_a_static_ability() {
    let artifacts = within("BATTLEFIELD", has_type("Artifact"));
    let destroy = json!([{"op": "DESTROY", "objects": artifacts}]);
    let source = lord(THING, bigger("inner", 1));
    accepted(&source);
    let mut l = open(&[plain(), source, ritual("test.destroy", destroy)]);
    l.play(BEAR);
    assert_eq!(l.power(BEAR), 2);
    l.play(THING);
    assert_eq!(l.power(BEAR), 3);
    assert_eq!(l.restored().power(BEAR), 3);
    l.play("test.destroy");
    assert_eq!((l.power(BEAR), l.counted()), (json!(2), (0, 0)));
}

/// REQ-LAYER-001, REQ-DSL-014: the grant of a resolved effect applies until that effect ends.
#[test]
fn req_layer_001_granted_by_a_resolved_effect() {
    let spell = blessing(BLESSING, bigger("inner", 1));
    accepted(&spell);
    let mut l = open(&[plain(), spell]);
    l.play(BEAR);
    l.play(BLESSING);
    assert_eq!(l.power(BEAR), 3);
    assert_eq!(l.restored().power(BEAR), 3);
    l.until(2, "PRECOMBAT_MAIN", P2, false);
    assert_eq!((l.power(BEAR), l.counted()), (json!(2), (0, 0)));
}

/// REQ-LAYER-001: two grants both apply, and a granted ability can grant.
#[test]
fn req_layer_001_two_grants_and_a_nested_one() {
    let mut l = open(&[
        plain(),
        lord(THING, bigger("inner", 1)),
        lord(OTHER, bigger("inner", 2)),
    ]);
    l.play(BEAR);
    l.play(THING);
    l.play(OTHER);
    assert_eq!((l.power(BEAR), l.counted()), (json!(5), (0, 0)));

    let nested = lord(THING, stat("middle", grant(itself(), bigger("inner", 1))));
    accepted(&nested);
    let mut l = open(&[plain(), nested]);
    l.play(BEAR);
    l.play(THING);
    assert_eq!((l.power(BEAR), l.counted()), (json!(3), (0, 0)));
}

/// REQ-LAYER-003, CR 613.7a: the effects of granted abilities are ordered by the timestamps of the
/// effects that grant them, in both orders of play.
#[test]
fn req_layer_003_timestamps_of_granted_abilities() {
    for (order, power) in [([THING, OTHER], 6), ([OTHER, THING], 4)] {
        let mut l = open(&[
            plain(),
            lord(THING, base("inner", 4)),
            lord(OTHER, base("inner", 6)),
        ]);
        l.play(BEAR);
        for id in order {
            l.play(id);
        }
        assert_eq!((l.power(BEAR), l.counted()), (json!(power), (0, 0)));
    }
    // A resolved effect before and after the static one.
    for (order, power) in [([THING, BLESSING], 7), ([BLESSING, THING], 4)] {
        let mut l = open(&[
            plain(),
            lord(THING, base("inner", 4)),
            blessing(BLESSING, base("inner", 7)),
        ]);
        l.play(BEAR);
        for id in order {
            l.play(id);
        }
        assert_eq!((l.power(BEAR), l.counted()), (json!(power), (0, 0)));
    }
}

/// REQ-ING-007, REQ-ING-008, REQ-LAYER-001, CR 613.1: an effect in a layer before the grant would be
/// ignored, so the definition is refused.
#[test]
fn req_ing_007_008_layer_001_a_grant_that_is_too_late_is_refused() {
    let early = [
        ("4", json!({"op": "ADD_TYPES", "cardTypes": ["Artifact"]})),
        ("5", json!({"op": "SET_COLORS", "colors": ["B"]})),
    ];
    for (layer, m) in early {
        let inner = stat("inner", part(layer, itself(), m));
        let why = format!("in layer {layer} of an ability granted in layer 6");
        for d in [
            lord(THING, inner.clone()),
            blessing(THING, inner.clone()),
            lord(THING, stat("middle", grant(itself(), inner.clone()))),
        ] {
            refused(&d, &["inner", &why]);
        }
        // Printed, the same ability is fine.
        accepted(&card(THING, "Artifact", &[], "{0}", json!([inner])));
    }
}

/// REQ-NFR-006, R12: abilities that creatures give each other through several grants multiply. The
/// rest above the bound is left out with a fault, and the match goes on.
#[test]
fn req_nfr_006_multiplying_grants_are_bounded() {
    let deep = (0..5).fold(bigger("inner", 1), |ability, n| {
        stat(&format!("level_{n}"), grant(creatures(), ability))
    });
    let mut l = open(&[plain(), lord(THING, deep)]);
    for _ in 0..4 {
        l.play(BEAR);
    }
    l.play(THING);
    assert!(l.counted().0 > 0, "nothing was left out");
    assert_eq!(l.restored().hash(), l.hash());
}
