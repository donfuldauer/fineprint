// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! LIVING_METAL in a match (REQ-DSL-014, CR 702.161a). Black-box, synthetic cards.

#[path = "spec_api_casting_leads_support.rs"]
mod support;

use fineprint_dsl::expr::ValueExpressionAST;
use serde_json::json;
use support::*;

const WAGON: &str = "test.wagon";

/// REQ-DSL-014, CR 702.161a: the permanent is a creature during its controller's turn only.
#[test]
fn req_dsl_014_living_metal_makes_a_creature_on_your_turn() {
    let mut wagon = card(
        WAGON,
        "Artifact",
        &[],
        "{0}",
        json!([keyword("metal", "LIVING_METAL", json!({}))]),
    );
    wagon.faces[0].power = Some(ValueExpressionAST::Literal(2));
    wagon.faces[0].toughness = Some(ValueExpressionAST::Literal(2));
    let wagon = wagon.seal().unwrap();
    let mut t = game(vec![wagon]);
    let it = field(&mut t, WAGON);
    let types = |t: &Table| {
        let view = t.view();
        let list = view["zones"]["battlefield"].as_array().unwrap().clone();
        let found = list.iter().find(|o| o["cardDefId"] == WAGON).unwrap();
        found["evaluatedCharacteristics"]["cardTypes"].clone()
    };
    assert!(it.get() > 0);
    let turn = t.view()["turnInfo"]["turnNumber"].as_u64().unwrap();
    assert_eq!(types(&t), json!(["ARTIFACT", "CREATURE"]));
    until(&mut t, turn + 1, "PRECOMBAT_MAIN", None, P2);
    assert_eq!(types(&t), json!(["ARTIFACT"]));
    until(&mut t, turn + 2, "PRECOMBAT_MAIN", None, P1);
    assert_eq!(types(&t), json!(["ARTIFACT", "CREATURE"]));
}
