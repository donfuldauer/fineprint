// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Destroying many creatures with one instruction (REQ-NFR-009, REQ-EVENT-001, REQ-CORE-006;
//! CR 614.6, 614.8, 701.8a, 701.19a, 702.12b). The events of one batch share the search for
//! replacement abilities, so these tests also mix events with different answers. Public API only;
//! synthetic cards only; no assertion on time (R7).

#[path = "spec_api_work_limit_support.rs"]
mod support;

use support::*;

const SWEEP: &str = "test.sweep";

fn sweep(before: &[Value]) -> CardDefinitionDSL {
    let mut effect = before.to_vec();
    effect.push(json!({"op": "DESTROY", "objects": of_type("Creature")}));
    effect.push(gain(1));
    spell_of(SWEEP, "Sorcery", "{0}", json!({ "effect": effect }))
}

/// Battlefield creatures with exactly this power.
fn of_power(n: i64) -> Value {
    within(
        "BATTLEFIELD",
        both(&[json!({"pred": "IS_CREATURE"}), power("EQ", lit(n))]),
    )
}

/// "If `affected` would be put into a graveyard from the battlefield, `op` instead."
fn dying(id: &str, affected: Value, op: Value) -> Value {
    json!({"kind": "REPLACEMENT", "abilityId": id,
        "match": {"event": "ZONE_CHANGE", "affected": affected,
            "filters": {"from": "BATTLEFIELD", "to": "GRAVEYARD"}},
        "replaceWith": [op]})
}

/// An artifact: "If a creature `affected` would die, exile it instead."
fn exiler(affected: Value) -> CardDefinitionDSL {
    let to_exile = json!({"op": "MODIFY_EVENT", "set": {"to": "EXILE"}});
    let rule = dying("exile", affected, to_exile);
    card("test.exiler", "Artifact", &[], "{0}", json!([rule]))
}

fn cast_sweep(l: &mut Live) {
    let spell = in_hand(&mut l.t, SWEEP);
    pool(&mut l.t, vec![]);
    cast(&mut l.t, spell, "NORMAL");
    finish(&mut l.t);
    l.resolve();
}

/// How many objects of definition `id` the zone `zone` of the view holds, whoever owns them.
fn count(t: &Table, zone: &str, id: &str) -> usize {
    fn walk(v: &Value, id: &str) -> usize {
        match v {
            Value::Object(m) => {
                usize::from(m.get("cardDefId").is_some_and(|d| d == id))
                    + m.values().map(|v| walk(v, id)).sum::<usize>()
            }
            Value::Array(a) => a.iter().map(|v| walk(v, id)).sum(),
            _ => 0,
        }
    }
    walk(&t.view()["zones"][zone], id)
}

/// REQ-NFR-009, REQ-EVENT-001, CR 701.8a: one instruction destroys as many creatures as one
/// resolution makes (4096) and a card. All die at once, the card's ability triggers once, the rest
/// of the spell is carried out and the match goes on.
#[test]
fn req_nfr_009_one_instruction_destroys_thousands_of_creatures() {
    let dies = json!({"kind": "DIES", "subject": itself()});
    let mourner = with_power(
        card(
            "test.mourner",
            "Creature",
            &[],
            "{0}",
            json!([triggered("dies", dies, json!([gain(2)]))]),
        ),
        1,
    );
    let mut l = Live::new(game(vec![
        plain("{X}", json!([bodies(squared())])),
        mourner,
        sweep(&[]),
    ]));
    field(&mut l.t, "test.mourner");
    l.cast(SPELL, Some(64), 64);
    l.both_pass();
    assert_eq!(battlefield(&l.t, "test."), (1, 4096));
    cast_sweep(&mut l);
    assert_eq!(battlefield(&l.t, "test."), (0, 0));
    assert_eq!(count(&l.t, "graveyards", "test.mourner"), 1);
    assert_eq!((l.t.life(1), l.faults), (23, 0));
    assert!(has_priority(&l.t));
}

/// REQ-EVENT-001, CR 614.6, 614.8, 701.19a, 702.12b: creatures of one batch with different
/// answers. A regenerated creature and an indestructible one stay, wherever they are in the
/// batch, although an ability would exile each creature that dies; the others are exiled.
#[test]
fn req_event_001_each_creature_of_a_batch_gets_its_own_replacement() {
    let sturdy = with_power(
        card(
            "test.sturdy",
            "Creature",
            &[],
            "{0}",
            json!([keyword("kw", "INDESTRUCTIBLE", Value::Null)]),
        ),
        1,
    );
    let regrow = json!({"op": "REGENERATE", "objects": of_power(3)});
    let mut l = Live::new(game(vec![
        creature("test.body", 1),
        creature("test.regrown", 3),
        sturdy,
        exiler(of_type("Creature")),
        sweep(&[regrow]),
    ]));
    field(&mut l.t, "test.exiler");
    for id in ["test.regrown", "test.body", "test.sturdy"] {
        field(&mut l.t, id);
    }
    for _ in 0..12 {
        field(&mut l.t, "test.body");
    }
    for id in ["test.regrown", "test.body", "test.body", "test.regrown"] {
        field(&mut l.t, id);
    }
    cast_sweep(&mut l);
    let here = |id| count(&l.t, "battlefield", id);
    assert_eq!(
        [
            here("test.regrown"),
            here("test.sturdy"),
            here("test.exiler"),
            here("test.body")
        ],
        [3, 1, 1, 0]
    );
    assert_eq!(count(&l.t, "exile", "test.body"), 15);
    assert_eq!(count(&l.t, "graveyards", "test.body"), 0);
    assert_eq!((l.t.life(1), l.faults), (21, 0));
}

/// REQ-EVENT-001, CR 614.6: what happens instead of one creature's death removes the ability
/// that exiles the others. A creature judged before that is exiled; the ones judged after it go
/// to the graveyard.
#[test]
fn req_event_001_a_changed_board_is_searched_again() {
    let artifacts = json!({"op": "MOVE", "objects": of_type("Artifact"), "toZone": "EXILE"});
    let body = json!({"op": "INSTEAD", "instructions": [artifacts]});
    let breaker = with_power(
        card(
            "test.breaker",
            "Creature",
            &[],
            "{0}",
            json!([dying("break", itself(), body)]),
        ),
        5,
    );
    let mut l = Live::new(game(vec![
        creature("test.early", 1),
        breaker,
        creature("test.late", 1),
        exiler(of_power(1)),
        sweep(&[]),
    ]));
    field(&mut l.t, "test.exiler");
    for id in [
        "test.early",
        "test.early",
        "test.breaker",
        "test.late",
        "test.late",
        "test.late",
    ] {
        field(&mut l.t, id);
    }
    cast_sweep(&mut l);
    assert_eq!(count(&l.t, "battlefield", "test.breaker"), 1);
    assert_eq!(count(&l.t, "exile", "test.exiler"), 1);
    assert_eq!(count(&l.t, "exile", "test.early"), 2);
    assert_eq!(count(&l.t, "graveyards", "test.late"), 3);
    assert_eq!(count(&l.t, "exile", "test.late"), 0);
    assert_eq!((l.t.life(1), l.faults), (21, 0));
}
