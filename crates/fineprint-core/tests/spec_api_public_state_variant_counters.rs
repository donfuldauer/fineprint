// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-DSL-014, issue #509: a counter whose keyword is a variant, such as "hexproof from red",
//! works like the printed keyword (CR 122.1b, 702.11d). Synthetic cards only.

#[path = "spec_api_definition_error_support.rs"]
mod support;

use fineprint_dsl::card::ColorBitmask;
use support::*;

const BODY: &str = "test.body";
const RED: &str = "test.red_bolt";
const PLAIN: &str = "test.plain_bolt";
const KIND: &str = "hexproof from red";

/// A free instant that destroys target creature, red by its color indicator if `red`.
fn bolt(id: &str, red: bool) -> CardDefinitionDSL {
    let ability =
        json!({"targets": [target(0, of_type("Creature"))], "effect": [destroy_target()]});
    let mut c = spell_of(id, "Instant", "{0}", ability);
    if red {
        c.faces[0].color_indicator = Some(ColorBitmask::RED);
        c = c.seal().unwrap();
    }
    c
}
/// Player 2's creature with these abilities and these counters, and both spells in player 1's
/// hand.
fn table(abilities: Value, counters: &[&str]) -> (Live, ObjectId, [ObjectId; 2]) {
    let mut l = open(&[bear(BODY, abilities), bolt(RED, true), bolt(PLAIN, false)]);
    let body = put(&mut l.t, BODY, ZoneId::Battlefield, P2);
    for kind in counters {
        count(&mut l, body, kind, 1);
    }
    let spells = [RED, PLAIN].map(|id| in_hand(&mut l.t, id));
    (l, body, spells)
}
fn count(l: &mut Live, object: ObjectId, kind: &str, amount: i64) {
    let kind = kind.into();
    l.arrange(SandboxCommand::MutatePermanent {
        object,
        mutations: vec![PermanentMutation::SetCounter { kind, amount }],
    });
}
/// Whether each of the spells can be cast: the creature is the only possible target.
fn castable(l: &Live, spells: [ObjectId; 2]) -> [bool; 2] {
    let all = actions(&l.t);
    spells.map(|it| all.iter().any(|a| about(a) == Some(it)))
}

/// REQ-DSL-014, CR 122.1b, 702.11d: red spells of an opponent can't target the creature as long
/// as it has the counter; other spells can. The printed keyword does the same.
#[test]
fn req_dsl_014_hexproof_from_red_counter_protects_from_red() {
    let red = json!({"pred": "HAS_COLOR", "value": {"name": "red"}});
    let printed = json!([keyword("hex", "HEXPROOF", json!({"from": [red]}))]);
    let (l, _, spells) = table(json!([]), &[]);
    assert_eq!(castable(&l, spells), [true, true], "control");
    let (l, _, spells) = table(printed, &[]);
    assert_eq!(castable(&l, spells), [false, true], "printed");

    let (mut l, body, spells) = table(json!([]), &[KIND]);
    assert_eq!(castable(&l, spells), [false, true], "with the counter");
    assert_eq!(castable(&l.restored(), spells), [false, true], "restored");
    count(&mut l, body, KIND, 0);
    assert_eq!(castable(&l, spells), [true, true], "without it");
    count(&mut l, body, KIND, 2);
    l.begin(PLAIN);
    l.resolve();
    assert!(l.t.objects("battlefield", BODY).is_empty(), "destroyed");
}

/// REQ-DSL-014, CR 122.1b: the plain counter protects from both, another color from neither, and
/// a counter that isn't a keyword does nothing.
#[test]
fn req_dsl_014_other_counters_protect_from_what_they_say() {
    for (kind, expected) in [
        ("hexproof", [false, false]),
        ("hexproof from blue", [true, true]),
        ("hexproof from red and from blue", [false, true]),
        ("hexproof from instants", [false, false]),
        ("charge", [true, true]),
    ] {
        let (l, _, spells) = table(json!([]), &[kind]);
        assert_eq!(castable(&l, spells), expected, "{kind}");
    }
}
