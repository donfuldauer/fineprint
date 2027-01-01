// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Cards conjured into exile face down (REQ-FMT-004). Synthetic cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use fineprint_dsl::ability::StepId;
use fineprint_dsl::effect::Instruction;
use serde_json::{Value, json};

fn op(v: Value) -> Instruction {
    serde_json::from_value(v).unwrap()
}

fn live(w: &mut World) {
    w.rebuild_statics().unwrap();
    w.refresh_rules().unwrap();
}

/// A world in the first main phase of P1's turn, and P1's permanent.
fn main_phase() -> (World, ObjectId) {
    let (mut w, source) = world(3, 1);
    w.game.set_active_player(Some(P1)).unwrap();
    w.game.set_turn_number(1);
    w.begin_turn(P1).unwrap();
    w.begin_phase(Phase::PrecombatMain).unwrap();
    w.game
        .stamp_object(source, crate::layers::StampReason::EntersZone)
        .unwrap();
    live(&mut w);
    (w, source)
}

fn run_as(w: &mut World, ctx: &crate::interp::EvalContext, step: Value) {
    w.instruction(&mut ChoiceContext::auto_default(), ctx, &op(step))
        .unwrap();
}

fn run(w: &mut World, source: ObjectId, step: Value) {
    run_as(w, &super::environment::context(P1, source), step);
}

fn me() -> Value {
    json!({"ref":"CONTROLLER"})
}

fn bound() -> Value {
    json!({"ref":"BOUND","var":"$m"})
}

/// REQ-FMT-004. CR 406.3. No player may look at a card that is conjured into exile face down. The
/// instructions after it still find the card, and the ability that it gains works there.
#[test]
fn req_fmt_004_conjured_into_exile_face_down() {
    for (zone, hidden) in [("EXILE_FACE_DOWN", true), ("EXILE", false)] {
        let (mut w, source) = main_phase();
        w.format = Arc::new(crate::format::digital_1::preset());
        let mut def = defs().remove(0);
        def.card_def_id = "test.page".into();
        def.faces[0].abilities = vec![];
        Arc::make_mut(&mut w.catalog).insert("test.page".into(), def.seal().unwrap());
        let count = json!({"COUNT":{"zones":["EXILE"],"pred":"SAME_AS","ref":"SELF"}});
        let left = json!({"ATTR":{"ref":"SELF","attr":{"COUNTERS":"egg"}}});
        let hatch = json!({"kind":"TRIGGERED","abilityId":"test.hatch","functionsIn":["EXILE"],
            "trigger":{"mode":"PHASE_STEP","step":"UPKEEP","whose":me()},
            "interveningIf":{"pred":"COMPARE","cmp":"GE","lhs":count,"rhs":{"LITERAL":1}},
            "effect":[
                {"op":"REMOVE_COUNTERS","objects":{"ref":"SELF"},"kind":"egg","count":{"LITERAL":1}},
                {"op":"IF","cond":{"pred":"COMPARE","cmp":"EQ","lhs":left,"rhs":{"LITERAL":0}},
                    "then":[{"op":"MOVE","toZone":"BATTLEFIELD",
                        "objects":{"zones":["EXILE"],"pred":"SAME_AS","ref":"SELF"}}]}]});
        let book = json!({"op":"NATIVE_EFFECT","id":"native.digital","version":1,"params":{
            "kind":"CONJURE_FROM_BOOK","spellbook":"book","pool":["test.page"],"random":true,
            "zone":zone}});
        let gains = json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"PERMANENT"},
            "effects":[{"type":"CHAR","layer":"6","affected":bound(),
                "modification":{"op":"ADD_ABILITY","ability":hatch}}]});
        let eggs = json!({"op":"PUT_COUNTERS","objects":bound(),"kind":"egg",
            "count":{"LITERAL":1}});
        run(
            &mut w,
            source,
            json!({"op":"FOLLOW_MOVE","bind":"$m","body":[book, eggs, gains]}),
        );
        live(&mut w);
        let [id] = w.zones.contents(ZoneId::Exile)[..] else {
            panic!("one card is exiled")
        };
        let record = *w.zones.object(id).unwrap();
        assert_eq!(record.face_down, hidden);
        for viewer in [P1, P2] {
            let known = w.play.knowledge.can_identify(&w.zones, viewer, id);
            assert_eq!(known, Ok(!hidden));
        }
        w.play.waiting.clear();
        w.game.set_turn_number(3);
        w.begin_turn(P1).unwrap();
        w.phase_triggers(StepId::Upkeep);
        assert_eq!(w.play.waiting.len(), 1, "{zone}");
        let choices = &mut ChoiceContext::auto_default();
        w.place_triggers(&[P1, P2], choices).unwrap();
        w.resolve_top(choices).unwrap();
        // The last counter is gone, so the card enters face up.
        assert!(w.zones.contents(ZoneId::Exile).is_empty());
        let hatched = (w.zones.contents(ZoneId::Battlefield).into_iter())
            .filter_map(|id| w.zones.object(id))
            .find(|o| o.card == record.card)
            .unwrap();
        assert!(!hatched.face_down);
    }
}
