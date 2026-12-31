// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! A specialized card that becomes what it was before (REQ-FMT-004). Synthetic cards only (R5).
use super::super::test_support::{P1, defs};
use super::host_tests::world;
use super::*;
use crate::api::engine::IRulesEngine;
use crate::interp::{EvalContext, InterpEnv};
use fineprint_dsl::effect::Instruction;
use serde_json::{Value, json};

fn op(v: Value) -> Instruction {
    serde_json::from_value(v).unwrap()
}

/// Whether a card of this type with `abilities` is refused, when it is read, registered or tried out.
fn refused(card_type: &str, abilities: Value) -> bool {
    let mut def = serde_json::to_value(defs().remove(0)).unwrap();
    def["cardDefId"] = json!("test.refused");
    def["faces"][0]["abilities"] = abilities;
    let Ok(mut def) = serde_json::from_value::<CardDefinitionDSL>(def) else {
        return true;
    };
    if card_type != "Creature" {
        let f = &mut def.faces[0];
        f.card_types = vec![card_type.into()];
        f.subtypes = vec![];
        (f.power, f.toughness) = (None, None);
    }
    let Ok(def) = def.seal() else {
        return true;
    };
    let mut engine = crate::api::RulesEngine::new();
    let report = engine.register_card_definitions(vec![def]);
    !report.rejected.is_empty() || !engine.get_card_support_report().remove(0).faults.is_empty()
}

fn run_as(w: &mut World, ctx: &EvalContext, step: Value) {
    w.instruction(&mut ChoiceContext::auto_default(), ctx, &op(step))
        .unwrap();
}

fn run(w: &mut World, source: ObjectId, step: Value) {
    run_as(w, &super::environment::context(P1, source), step);
}

fn native(id: &str, params: Value) -> Value {
    json!({"op":"NATIVE_EFFECT","id":id,"version":1,"params":params})
}

fn digital(params: Value) -> Value {
    native("native.digital", params)
}

/// A digital game with two versions in its catalog, and a permanent with its card.
fn versions() -> (World, ObjectId, CardId) {
    let (mut w, source) = world(3, 1);
    w.format = Arc::new(crate::format::digital_1::preset());
    let card = w.zones.object(source).unwrap().card;
    for key in ["one", "two"] {
        let mut def = w.defs[&card].clone();
        def.card_def_id = key.into();
        Arc::make_mut(&mut w.catalog).insert(key.into(), def.seal().unwrap());
    }
    (w, source, card)
}

fn specialize(key: &str) -> Value {
    digital(json!({"kind":"SPECIALIZE","objects":{"ref":"SELF"},"variants":{"W":key}}))
}

fn unspecialize(objects: Value) -> Value {
    digital(json!({"kind":"UNSPECIALIZE","objects":objects}))
}

/// REQ-FMT-004. The former definition comes back once, with the perpetual changes, and the card can
/// specialize again.
#[test]
fn req_fmt_004_unspecialize() {
    let (mut w, source, card) = versions();
    let before = w.defs[&card].card_def_id.clone();
    let own = json!({"ref":"SELF"});
    let life = |w: &World| w.game.player(P1).unwrap().life();
    let start = life(&w);
    // What follows happens only for a card that unspecializes this way.
    let noted = |objects: Value| {
        json!({"op":"FOLLOW_MOVE","bind":"$back","body":[unspecialize(objects),
            {"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},
                "amount":{"COUNT":{"ref":"BOUND","var":"$back"}}}]})
    };
    run(&mut w, source, noted(own.clone()));
    assert_eq!(life(&w), start);
    run(&mut w, source, specialize("one"));
    assert_eq!(w.defs[&card].card_def_id, "one");
    run(
        &mut w,
        source,
        digital(json!({"kind":"PERPETUAL","objects":own,"power":2,"toughness":2})),
    );
    let power = InterpEnv::object(&w, source).unwrap().power;
    run(&mut w, source, noted(own.clone()));
    assert_eq!(life(&w), start + 1);
    assert_eq!(w.defs[&card].card_def_id, before);
    assert_eq!(InterpEnv::object(&w, source).unwrap().power, power);
    run(&mut w, source, noted(own));
    assert_eq!(life(&w), start + 1);
    run(&mut w, source, specialize("two"));
    assert_eq!(w.defs[&card].card_def_id, "two");
}

/// REQ-ING-008. The action is read on a card, and a malformed one is refused.
#[test]
fn req_ing_008_unspecialize_on_a_card() {
    let dies = |action: Value| {
        json!([{"kind":"TRIGGERED","abilityId":"test.dies","functionsIn":["BATTLEFIELD"],
            "trigger":{"mode":"EVENT","event":{"kind":"DIES","subject":{"ref":"SELF"},
                "bind":{"objectAfter":"$card"}}},
            "effect":[{"op":"FOLLOW_MOVE","bind":"$back","body":[action,
                {"op":"MOVE","objects":{"ref":"BOUND","var":"$back"},"toZone":"BATTLEFIELD",
                    "tapped":true}]}]}])
    };
    let card = json!({"ref":"BOUND","var":"$card"});
    assert!(!refused("Creature", dies(unspecialize(card))));
    assert!(refused(
        "Creature",
        dies(digital(json!({"kind":"UNSPECIALIZE"})))
    ));
}
