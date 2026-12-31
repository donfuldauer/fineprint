// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Computed sizes, attachments, facts of a cast, payments, regeneration and entry forms
//! (REQ-DSL-010, REQ-DSL-015). Synthetic cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::api::IRulesEngine;
use crate::choice::{ChoiceSession, ChoiceValue, Status};
use crate::interp::{self, InterpEnv};
use crate::memory::ChoiceValue as Stored;
use crate::permanent::AttachTarget;
use fineprint_dsl::ability::AbilityAST;
use fineprint_dsl::effect::Instruction;
use fineprint_dsl::expr::ValueExpressionAST;
use serde_json::{Value, json};

fn op(v: Value) -> Instruction {
    serde_json::from_value(v).unwrap()
}

fn set(w: &mut World, id: ObjectId, abilities: Value) {
    let card = w.zones.object(id).unwrap().card;
    Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].abilities =
        serde_json::from_value(abilities).unwrap();
}

/// A world in the first main phase of P1's turn, and P1's 2/2 permanent.
fn main_phase() -> (World, ObjectId) {
    let (mut w, source) = world(3, 1);
    w.game.set_active_player(Some(P1)).unwrap();
    w.game.set_turn_number(2);
    w.game
        .stamp_object(source, crate::layers::StampReason::EntersZone)
        .unwrap();
    (w, source)
}

fn run(w: &mut World, source: ObjectId, step: Value) {
    let ctx = super::environment::context(P1, source);
    w.instruction(&mut ChoiceContext::auto_default(), &ctx, &op(step))
        .unwrap();
}

/// Another permanent of `p` of the given kind, without abilities.
fn permanent(w: &mut World, p: PlayerId, kind: &str, subtypes: &[&str]) -> ObjectId {
    let card = w.game.issue_card_id().unwrap();
    let mut def = defs().remove(0);
    def.card_def_id = format!("test.other{}", card.get());
    def.faces[0].card_types = vec![kind.into()];
    def.faces[0].subtypes = subtypes.iter().map(|s| (*s).into()).collect();
    def.faces[0].abilities = vec![];
    if kind != "Creature" {
        (def.faces[0].power, def.faces[0].toughness) = (None, None);
    }
    Arc::make_mut(&mut w.defs).insert(card, def);
    let id = w
        .zones
        .create_object(&mut w.ids, card, p, MoveRequest::new(ZoneKind::Battlefield))
        .unwrap();
    w.permanents.enter(id, p, 0).unwrap();
    w.game
        .stamp_object(id, crate::layers::StampReason::EntersZone)
        .unwrap();
    id
}

fn refresh(w: &mut World) {
    w.rebuild_statics().unwrap();
    w.refresh_rules().unwrap();
}

fn size(w: &World, id: ObjectId) -> (i64, i64) {
    let view = w.object(id).unwrap();
    (view.power.unwrap(), view.toughness.unwrap())
}

fn counters(w: &mut World, source: ObjectId, on: Value, kind: &str, n: i64) {
    run(
        w,
        source,
        json!({"op":"PUT_COUNTERS","objects":on,"kind":kind,"count":{"LITERAL":n}}),
    );
}

fn creatures() -> Value {
    json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"})
}

/// The definition with `ability` is refused, when it is read or when it is registered.
fn refused(ability: Value) -> bool {
    let mut def = serde_json::to_value(defs().remove(0)).unwrap();
    def["cardDefId"] = json!("test.refused");
    def["faces"][0]["abilities"] = json!([ability]);
    let Ok(def) = serde_json::from_value::<CardDefinitionDSL>(def) else {
        return true;
    };
    let Ok(def) = def.seal() else {
        return true;
    };
    let mut engine = crate::api::RulesEngine::new();
    let report = engine.register_card_definitions(vec![def]);
    !report.rejected.is_empty() || !engine.get_card_support_report().remove(0).faults.is_empty()
}

/// REQ-LAYER-003. CR 613.4b, 613.4c, 611.2d. The change reads each object's own counters. A static
/// ability follows them, and the effect of an instruction keeps the numbers that it began with.
#[test]
fn req_layer_003_size_from_each_affected_object() {
    let less = json!({"MATH":{"op":"MUL","lhs":{"LITERAL":-1},
        "rhs":{"ATTR":{"ref":"AFFECTED","attr":{"COUNTERS":"slime"}}}}});
    let change = json!({"type":"CHAR","layer":"7c","affected":creatures(),
        "modification":{"op":"MODIFY_PT","power":less,"toughness":less}});
    let (mut w, source) = main_phase();
    let other = permanent(&mut w, P2, "Creature", &[]);
    counters(&mut w, source, json!({"ref":"SELF"}), "slime", 1);
    let mut fixed = w.clone();
    set(
        &mut w,
        source,
        json!([{"kind":"STATIC","abilityId":"test.less","effects":[change]}]),
    );
    refresh(&mut w);
    assert_eq!((size(&w, source), size(&w, other)), ((1, 1), (2, 2)));
    counters(&mut w, other, json!({"ref":"SELF"}), "slime", 1);
    refresh(&mut w);
    assert_eq!(size(&w, other), (1, 1));
    run(
        &mut fixed,
        source,
        json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},
            "effects":[change]}),
    );
    counters(&mut fixed, source, json!({"ref":"SELF"}), "slime", 1);
    refresh(&mut fixed);
    assert_eq!(size(&fixed, source), (1, 1));
    assert_eq!(size(&fixed, other), (2, 2));
}

/// REQ-ING-008. AFFECTED has a meaning only in the numbers of a change of size.
#[test]
fn req_ing_008_affected_elsewhere_is_refused() {
    let read = json!({"ATTR":{"ref":"AFFECTED","attr":{"COUNTERS":"slime"}}});
    assert!(refused(json!({"kind":"ACTIVATED","abilityId":"test.a",
        "cost":[{"cost":"TAP_SOURCE"}],
        "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":read}]})));
    assert!(refused(
        json!({"kind":"STATIC","abilityId":"test.a","effects":[
        {"type":"CHAR","layer":"7c","affected":{"ref":"AFFECTED"},
            "modification":{"op":"MODIFY_PT","power":1,"toughness":1}}]})
    ));
}

/// REQ-LAYER-003. CR 613.4b, 611.2d. A computed base toughness is fixed as the effect begins.
#[test]
fn req_layer_003_computed_base_toughness() {
    let (mut w, source) = main_phase();
    permanent(&mut w, P1, "Creature", &[]);
    permanent(&mut w, P1, "Creature", &[]);
    run(
        &mut w,
        source,
        json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},
            "effects":[{"type":"CHAR","layer":"7b","affected":{"ref":"SELF"},
                "modification":{"op":"SET_BASE_TOUGHNESS","value":{"COUNT":creatures()}}}]}),
    );
    refresh(&mut w);
    assert_eq!(size(&w, source), (2, 3));
    permanent(&mut w, P1, "Creature", &[]);
    refresh(&mut w);
    assert_eq!(size(&w, source), (2, 3));
}

/// REQ-DSL-010. CR 301.5, 303.4. Both directions of an attachment, in a count and in a static
/// ability.
#[test]
fn req_dsl_010_attached_objects_and_their_hosts() {
    let (mut w, source) = main_phase();
    let other = permanent(&mut w, P2, "Creature", &[]);
    let aura = permanent(&mut w, P1, "Enchantment", &["Aura"]);
    let auras = json!({"zones":["BATTLEFIELD"],"pred":"HAS_SUBTYPE","value":{"name":"Aura"}});
    let host = json!({"zones":["BATTLEFIELD"],"pred":"HAS_ATTACHED","selector":auras});
    let held = json!({"zones":["BATTLEFIELD"],"pred":"ATTACHED_TO","to":creatures()});
    let count = |w: &World, selector: &Value| {
        let value: ValueExpressionAST = serde_json::from_value(json!({"COUNT":selector})).unwrap();
        interp::eval_value(w, &super::environment::context(P1, source), &value).unwrap()
    };
    set(
        &mut w,
        source,
        json!([{"kind":"STATIC","abilityId":"test.grow","effects":[
            {"type":"CHAR","layer":"7c","affected":host,
                "modification":{"op":"MODIFY_PT","power":1,"toughness":1}}]}]),
    );
    refresh(&mut w);
    assert_eq!((count(&w, &host), count(&w, &held)), (0, 0));
    assert_eq!(size(&w, other), (2, 2));
    w.permanents
        .attach(aura, AttachTarget::Permanent(other))
        .unwrap();
    refresh(&mut w);
    assert_eq!((count(&w, &host), count(&w, &held)), (1, 1));
    assert_eq!((size(&w, source), size(&w, other)), ((2, 2), (3, 3)));
}

fn at_cast(key: &str, value: Value) -> Value {
    json!({"kind":"STATIC","abilityId":"test.fact","functionsIn":["STACK"],"effects":[
        {"type":"RULE","kind":"ZONE_RULE","action":"REMEMBER_AT_CAST","key":key,"value":value}]})
}

/// REQ-DSL-010. CR 400.7d, 601.2i. The number is fixed as the spell is cast. The permanent that the
/// spell becomes keeps it, and a later object doesn't.
#[test]
fn req_dsl_010_fact_fixed_as_the_spell_is_cast() {
    let (mut w, source) = main_phase();
    let held = w.zones.contents(ZoneId::Hand(P1))[0];
    set(
        &mut w,
        held,
        json!([at_cast("cast.fact.creatures", json!({"COUNT":creatures()}))]),
    );
    let spell = w
        .zones
        .move_object(&mut w.ids, held, MoveRequest::new(ZoneKind::Stack))
        .unwrap()
        .new;
    let fact = |w: &World, id: ObjectId| {
        let value = ValueExpressionAST::Memory("cast.fact.creatures".into());
        interp::eval_value(w, &super::environment::context(P1, id), &value).unwrap()
    };
    assert_eq!(fact(&w, spell), 0);
    w.record_cast_facts(P1, spell);
    assert_eq!(fact(&w, spell), 1);
    run(
        &mut w,
        source,
        json!({"op":"DESTROY","objects":{"ref":"SELF"}}),
    );
    assert_eq!(fact(&w, spell), 1);
    let entered = w
        .move_card(
            spell,
            ZoneKind::Battlefield,
            Some(P1),
            ZoneChangeCause::Other,
        )
        .unwrap();
    assert_eq!(fact(&w, entered), 1);
    let back = w
        .move_card(entered, ZoneKind::Hand, None, ZoneChangeCause::Other)
        .unwrap();
    assert_eq!(fact(&w, back), 0);
}

/// REQ-ING-008. A fact has a key of its own, works on the stack and reveals nothing.
#[test]
fn req_ing_008_unsound_cast_facts_are_refused() {
    let one = json!({"LITERAL":1});
    let mut everywhere = at_cast("cast.fact.a", one.clone());
    everywhere.as_object_mut().unwrap().remove("functionsIn");
    let mut extra = at_cast("cast.fact.a", one.clone());
    extra["effects"][0]["surplus"] = json!(true);
    for bad in [
        at_cast("intensity", one.clone()),
        at_cast("cast.fact.", one),
        at_cast(
            "cast.fact.a",
            json!({"COUNT":{"zones":["HAND"],"pred":"IS_CREATURE"}}),
        ),
        everywhere,
        extra,
    ] {
        assert!(refused(bad.clone()), "{bad}");
    }
}

/// REQ-CAST-001. CR 608.2h. An ability knows the types and the size of the card that was discarded or
/// the creature that was tapped for it.
#[test]
fn req_cast_001_qualities_of_a_discarded_and_a_tapped_object() {
    for (verb, cost) in [
        (
            "discarded",
            json!({"cost":"DISCARD","selector":{"zones":["HAND"]},"count":{"LITERAL":1}}),
        ),
        (
            "tapped",
            json!({"cost":"TAP_OBJECTS","selector":creatures(),"count":{"LITERAL":1}}),
        ),
    ] {
        let (mut w, source) = main_phase();
        let key = |name: &str| format!("cost.object.{verb}.{name}");
        let gain = |name: &str| json!({"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"MEMORY":key(name)}});
        set(
            &mut w,
            source,
            json!([{"kind":"ACTIVATED","abilityId":"pay","cost":[cost],
                "effect":[gain("power"), gain("type.creature"), gain("type.zombie")]}]),
        );
        if verb == "tapped" {
            permanent(&mut w, P1, "Creature", &[]);
        }
        refresh(&mut w);
        let mut c = ChoiceContext::auto_default();
        let action = ChoiceResponse::Activate {
            object: source,
            ability_id: "pay".into(),
        };
        assert!(w.priority_actions(P1).contains(&action), "{verb}");
        w.perform(P1, &action, &mut c).unwrap();
        let paid = w.play.stack.last().unwrap().id;
        let stored = |name: &str| w.memories.get(paid).and_then(|m| m.choice(&key(name)));
        assert_eq!(stored("type.creature"), Some(&Stored::Number(1)), "{verb}");
        assert_eq!(stored("type.zombie"), None, "{verb}");
        w.resolve_top(&mut c).unwrap();
        assert_eq!(w.game.player(P1).unwrap().life(), 23, "{verb}");
    }
}

/// REQ-EVENT-001. CR 603.12, 614.8, 701.19a. The shield's triggered ability triggers once, when the
/// shield is used.
#[test]
fn req_event_001_when_it_regenerates_this_way() {
    let (mut w, source) = main_phase();
    run(
        &mut w,
        source,
        json!({"op":"REGENERATE","objects":{"ref":"SELF"},"then":[
            {"op":"PUT_COUNTERS","objects":{"ref":"SELF"},"kind":"+1/+1","count":{"LITERAL":1}}]}),
    );
    assert!(w.play.waiting.is_empty());
    run(
        &mut w,
        source,
        json!({"op":"DESTROY","objects":{"ref":"SELF"}}),
    );
    assert!(w.permanents.get(source).is_some());
    assert_eq!(w.play.waiting.len(), 1);
    assert!(w.replacements.regeneration_then.is_empty());
    let mut c = ChoiceContext::auto_default();
    assert_eq!(
        w.place_triggers(&[P1, P2], &mut c).unwrap().stacked.len(),
        1
    );
    w.resolve_host_top(&mut c).unwrap();
    assert_eq!(w.events.markers().counter(source, "+1/+1"), 1);
    run(
        &mut w,
        source,
        json!({"op":"DESTROY","objects":{"ref":"SELF"}}),
    );
    assert!(w.permanents.get(source).is_none());
    assert!(
        serde_json::from_value::<Instruction>(
            json!({"op":"REGENERATE","objects":{"ref":"SELF"},"then":[]})
        )
        .is_err()
    );
}

/// REQ-EVENT-001. CR 614.8, 701.19b, 701.19c. A printed ability regenerates each time, and not when
/// the effect that destroys forbids it.
#[test]
fn req_event_001_printed_regeneration() {
    let (mut w, source) = main_phase();
    set(
        &mut w,
        source,
        json!([{"kind":"REPLACEMENT","abilityId":"test.again",
            "match":{"event":"DESTROYED","affected":{"ref":"SELF"}},
            "replaceWith":[{"op":"INSTEAD","instructions":[
                {"op":"REGENERATE","objects":{"ref":"SELF"}}]}]}]),
    );
    for _ in 0..2 {
        w.permanents.set_tapped(source, false).unwrap();
        w.events.markers_mut().set_damage(source, 1);
        run(
            &mut w,
            source,
            json!({"op":"DESTROY","objects":{"ref":"SELF"}}),
        );
        assert!(w.permanents.get(source).unwrap().status().tapped);
        assert_eq!(w.events.markers().damage(source), 0);
    }
    run(
        &mut w,
        source,
        json!({"op":"DESTROY","objects":{"ref":"SELF"},"noRegeneration":true}),
    );
    assert!(w.permanents.get(source).is_none());
    assert!(w.replacements.no_regeneration.is_empty());
}

fn forms() -> Value {
    json!({"kind":"REPLACEMENT","abilityId":"test.form",
        "match":{"event":"ENTERS","affected":{"ref":"SELF"}},
        "replaceWith":[{"op":"ENTER_AS","forms":[
            {"id":"flier","except":{"power":1,"toughness":4},
                "grants":[{"kind":"KEYWORD","abilityId":"test.fly","keyword":"FLYING"}]},
            {"id":"wall","except":{"power":0,"toughness":6,"addSubtypes":["Wall"]}}]}]})
}

/// REQ-EVENT-001. CR 208.2b, 614.1c, 614.12a, 707.2. The chosen form belongs to the copiable values
/// of the permanent.
#[test]
fn req_event_001_enters_as_the_chosen_form() {
    for (form, want, flies) in [("flier", (1, 4), true), ("wall", (0, 6), false)] {
        let (mut w, _) = main_phase();
        let held = w.zones.contents(ZoneId::Hand(P1))[0];
        let card = w.zones.object(held).unwrap().card;
        set(&mut w, held, json!([forms()]));
        let mut session =
            ChoiceSession::start(w, move |w: &mut World, c: &mut ChoiceContext<'_>| {
                crate::effects::EffectHost::emit(
                    w,
                    c,
                    EventBatch::from_events(vec![GameEvent::ZoneChange {
                        object: held,
                        request: MoveRequest::new(ZoneKind::Battlefield),
                        cause: ZoneChangeCause::Other,
                    }]),
                )
                .map(|_| ())
            })
            .unwrap();
        let mut asked = 0;
        while let Some(request) = session.pending().cloned() {
            asked += 1;
            session
                .submit(
                    request.request_id,
                    ChoiceResponse::SubmitChoiceValue {
                        value: ChoiceValue::Text(form.into()),
                    },
                )
                .unwrap();
        }
        assert_eq!(asked, 1);
        let Status::Done { state, .. } = session.status() else {
            panic!("entered");
        };
        let mut w = state.clone();
        refresh(&mut w);
        let id = w.zones.object_of_card(card).unwrap();
        assert_eq!(size(&w, id), want);
        let view = w.object(id).unwrap();
        let keyword = |a: &AbilityAST| matches!(a, AbilityAST::Keyword(k) if k.keyword == "FLYING");
        assert_eq!(view.characteristics.abilities.iter().any(keyword), flies);
        let board = Board::of(&w);
        let env = GameEnvironment::new(&w.game, &board);
        let values = crate::layers::copiable_values(w.game.effects(), &env, id).unwrap();
        assert_eq!(
            values.characteristics.power,
            Some(ValueExpressionAST::Literal(want.0))
        );
    }
}

/// REQ-ING-008. A form changes something, has its own name and no replacement ability.
#[test]
fn req_ing_008_malformed_forms_are_refused() {
    let base = forms();
    assert!(serde_json::from_value::<AbilityAST>(base.clone()).is_ok());
    let list = "/replaceWith/0/forms";
    for (at, value) in [
        ("/match/affected", json!({"zones":["BATTLEFIELD"]})),
        ("/replaceWith/0/forms/1/id", json!("flier")),
        ("/replaceWith/0/forms/1/except", json!({"loyalty":3})),
        ("/replaceWith/0/forms/1/except", json!({})),
        ("/replaceWith/0/forms/0/grants/0", forms()),
        (list, json!([base.pointer(list).unwrap()[0]])),
    ] {
        let mut bad = base.clone();
        *bad.pointer_mut(at).unwrap() = value;
        assert!(serde_json::from_value::<AbilityAST>(bad).is_err(), "{at}");
    }
}
