// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-ZONE-001, REQ-CORE-002, REQ-CORE-004. A top card that a player plays with revealed, stops
//! being revealed and is revealed again is a new object (CR 401.6, #389). Black-box, with synthetic
//! cards.

#[path = "spec_api_casting_leads_support.rs"]
mod support;

use fineprint_core::zones::ZoneId;
use fineprint_dsl::card::CardDefinitionDSL;
use serde_json::{Value, json};
use support::*;

const LOOK: &str = "test.look_law";
const REVEAL: &str = "test.reveal_law";
const TOP: &str = "test.top_beast";
const NEXT: &str = "test.next_beast";

fn cards() -> Vec<CardDefinitionDSL> {
    let law = |id: &str, action: &str| {
        let rule = json!({"type": "RULE", "kind": "ZONE_RULE", "action": action,
            "zone": "LIBRARY", "players": you()});
        let abilities = json!([fixed("law", json!([rule]))]);
        card(id, "Enchantment", &[], "{0}", abilities)
    };
    vec![
        law(LOOK, "LOOK_AT_TOP"),
        law(REVEAL, "REVEAL_TOP"),
        card(TOP, "Creature", &[], "{0}", json!([])),
        card(NEXT, "Creature", &[], "{0}", json!([])),
        console(&[
            (
                "wreck",
                json!([{"op": "DESTROY", "objects": of_type("Enchantment")}]),
            ),
            (
                "mill",
                json!([{"op": "MILL", "player": you(), "count": lit(1)}]),
            ),
        ]),
    ]
}

/// The object and the definition of the real top card of player 1's library.
fn top(t: &Table) -> (Value, String) {
    let top = &t.view()["zones"]["libraries"]["PLAYER_1"][0];
    let id = top["objectId"].clone();
    assert!(!id.is_null(), "{top}");
    (id, top["cardDefId"].as_str().unwrap().to_owned())
}

/// REQ-ZONE-001, REQ-CORE-002, CR 401.6. The ability ends and another one begins: the same card is
/// a new object. A look by its owner alone reveals nothing, so there the object stays.
#[test]
fn req_zone_001_a_top_card_revealed_again_is_a_new_object() {
    for (law, new) in [(REVEAL, true), (LOOK, false)] {
        let mut t = game(cards());
        let c = field(&mut t, CONSOLE);
        on_top(&mut t, TOP);
        field(&mut t, law);
        let first = top(&t);
        field(&mut t, law);
        assert_eq!(top(&t), first, "{law}: it never stopped");
        activate(&mut t, c, "wreck");
        complete(&mut t);
        assert_eq!(top(&t), first, "{law}: nothing reveals it now");
        field(&mut t, law);
        let again = top(&t);
        assert_eq!(again.1, TOP);
        assert_eq!(again.0 != first.0, new, "{law}");
        assert_eq!(known_top(&t).as_deref(), Some(TOP), "{law}");
        assert_eq!(t.count("libraries", TOP), 1, "{law}");
    }
}

/// REQ-ZONE-001, REQ-NFR-006, CR 401.6. The same when another card covers it for a while, and in a
/// restored match.
#[test]
fn req_zone_001_a_covered_top_card_is_a_new_object_when_it_is_revealed_again() {
    let mut t = game(cards());
    let c = field(&mut t, CONSOLE);
    on_top(&mut t, TOP);
    field(&mut t, REVEAL);
    let first = top(&t);
    put(&mut t, NEXT, ZoneId::Library(P1), P1);
    assert_eq!(top(&t).1, NEXT);
    let root = t.session;
    let copy = t.restored();
    let mut after = Vec::new();
    for session in [root, copy] {
        t.session = session;
        activate(&mut t, c, "mill");
        complete(&mut t);
        let again = top(&t);
        assert_eq!(again.1, TOP);
        assert_ne!(again.0, first.0);
        after.push(again);
    }
    assert_eq!(after[0], after[1]);
}
