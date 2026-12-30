// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Registration refuses a replacement with a filter that its event's reader would drop, and a match
//! reads the replacement that SOLVED holds (REQ-ING-008, REQ-EVENT-001, REQ-DSL-014; issue #406;
//! CR 702.169b). Public API only; synthetic cards only.

#[path = "spec_api_registration_support.rs"]
mod support;

use fineprint_core::state::DesignationValue;
use support::*;

const CASE: &str = "test.case";

fn set(fields: Value) -> Value {
    json!([{"op": "MODIFY_EVENT", "set": fields}])
}
fn filtered(event: &str, affected: Value, with: Value, filters: Value) -> Value {
    let mut r = replacing("r", event, affected, with);
    r["match"]["filters"] = filters;
    r
}
fn exiled() -> Value {
    set(json!({"to": "EXILE"}))
}
fn charged() -> Value {
    set(json!({"counterKind": "charge", "counterCount": 1}))
}
fn doubled() -> Value {
    set(json!({"multiply": 2}))
}

/// REQ-ING-008, REQ-EVENT-001: a filter that nothing reads, or a value that its reader can't use.
#[test]
fn req_ing_008_filters_without_a_reader_are_refused() {
    let skip = json!([{"op": "SKIP"}]);
    let rows = [
        (
            "unheardOf",
            filtered(
                "ZONE_CHANGE",
                itself(),
                exiled(),
                json!({"unheardOf": true}),
            ),
        ),
        (
            "resolving",
            filtered(
                "ZONE_CHANGE",
                itself(),
                exiled(),
                json!({"resolving": "YES"}),
            ),
        ),
        (
            "opposingDiscard",
            filtered(
                "ZONE_CHANGE",
                creatures(),
                exiled(),
                json!({"opposingDiscard": true}),
            ),
        ),
        (
            "unheardOf",
            filtered("DRAWN", you(), skip.clone(), json!({"unheardOf": 1})),
        ),
        (
            "player",
            filtered("DRAWN", you(), skip, json!({"player": "SOMEBODY"})),
        ),
        (
            "unheardOf",
            filtered("COUNTERS_PUT", itself(), doubled(), json!({"unheardOf": 1})),
        ),
        (
            "kind",
            filtered("COUNTERS_PUT", itself(), doubled(), json!({"kind": 3})),
        ),
        (
            "player",
            filtered(
                "COUNTERS_PUT",
                itself(),
                doubled(),
                json!({"player": "CONTROLLER"}),
            ),
        ),
        (
            "unheardOf",
            filtered("ENTERS", itself(), charged(), json!({"unheardOf": true})),
        ),
        (
            "ofChoice",
            filtered(
                "ENTERS",
                creatures(),
                charged(),
                json!({"ofChoice": "chosenName"}),
            ),
        ),
        (
            "exileCopied",
            filtered("ENTERS", itself(), charged(), json!({"exileCopied": true})),
        ),
        (
            "exceptFirstDraw",
            filtered(
                "DRAWN",
                you(),
                set(json!({"drawExtra": 1})),
                json!({"exceptFirstDraw": true}),
            ),
        ),
    ];
    each_case(
        rows.map(|(key, a)| (a.to_string(), (key, a))),
        |(key, a)| {
            let named = format!("the filter {key}");
            refused(&thing(json!([a])), &["REPLACEMENT ability r", &named]);
        },
    );
}

/// REQ-ING-008: control. The filters that a match reads.
#[test]
fn req_ing_008_control_read_filters_are_accepted() {
    let skip = json!([{"op": "SKIP"}]);
    let mine = json!({"pred": "SAME_AS", "ref": "CONTROLLER"});
    let rows = [
        filtered(
            "ZONE_CHANGE",
            itself(),
            exiled(),
            json!({"from": "BATTLEFIELD", "to": "GRAVEYARD"}),
        ),
        filtered(
            "ZONE_CHANGE",
            itself(),
            exiled(),
            json!({"to": "GRAVEYARD", "resolving": true}),
        ),
        filtered(
            "ZONE_CHANGE",
            creatures(),
            exiled(),
            json!({"damagedBySourceThisTurn": true}),
        ),
        filtered(
            "DRAWN",
            you(),
            skip,
            json!({"player": "CONTROLLER", "exceptFirstDraw": true}),
        ),
        filtered(
            "COUNTERS_PUT",
            itself(),
            doubled(),
            json!({"kind": "charge", "byPlayer": mine}),
        ),
        filtered(
            "COUNTERS_PUT",
            you(),
            doubled(),
            json!({"player": "CONTROLLER"}),
        ),
        filtered(
            "ENTERS",
            itself(),
            charged(),
            json!({"caster": "CONTROLLER", "fromCasterHand": true}),
        ),
        filtered(
            "ENTERS",
            creatures(),
            charged(),
            json!({"ofChoice": "chosenType", "from": "ANY"}),
        ),
        replacing("r", "DRAWN", you(), set(json!({"drawExtra": 1}))),
    ];
    each_case(rows.map(|a| (a.to_string(), a)), |a| {
        accepted(&thing(json!([a])));
    });
}

fn case(held: Value) -> CardDefinitionDSL {
    thing_of(
        CASE,
        json!([keyword("case", "SOLVED", json!({"ability": held}))]),
    )
}
fn thing_of(id: &str, abilities: Value) -> CardDefinitionDSL {
    card(id, "Enchantment", &[], "{0}", abilities)
}
/// A match with the case on the battlefield, restored from a save.
fn opened(held: Value, solved: bool, more: CardDefinitionDSL) -> Live {
    let definition = case(held);
    accepted(&definition);
    let spell = more.card_def_id.clone();
    let mut l = open(&[definition, more]);
    l.play(CASE);
    // A save keeps only the definitions that the match uses.
    in_hand(&mut l.t, &spell);
    if solved {
        let it = find(&l.t, "battlefield", CASE).unwrap();
        l.arrange(SandboxCommand::MutatePermanent {
            object: it,
            mutations: vec![PermanentMutation::SetDesignation {
                key: "solved".into(),
                value: DesignationValue::Flag,
            }],
        });
    }
    l.restored()
}

/// REQ-ING-008, REQ-EVENT-001, REQ-DSL-014; CR 702.169b: what SOLVED holds replaces a gain of life, a
/// draw and a move exactly while the permanent is solved.
#[test]
fn req_dsl_014_a_replacement_inside_solved_applies_while_solved() {
    const SPELL: &str = "test.spell";
    for solved in [false, true] {
        let held = replacing("held", "LIFE_GAINED", you(), doubled());
        let mut l = opened(held, solved, ritual(SPELL, json!([gain(3)])));
        l.play(SPELL);
        assert_eq!(l.life().0, if solved { 26 } else { 23 });

        let instead = json!([{"op": "INSTEAD", "instructions": [gain(1)]}]);
        let held = replacing("held", "DRAWN", you(), instead);
        let draw = json!([{"op": "DRAW", "player": you(), "count": lit(2)}]);
        let mut l = opened(held, solved, ritual(SPELL, draw));
        let hand = l.t.count("hands", FILLER);
        l.play(SPELL);
        let drawn = l.t.count("hands", FILLER) - hand;
        let wanted = if solved { (22, 0) } else { (20, 2) };
        assert_eq!((l.life().0, drawn), wanted);
        assert_eq!(l.counted(), (0, 0));
    }
}
