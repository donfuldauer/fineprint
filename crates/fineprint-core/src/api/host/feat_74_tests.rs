// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Additional costs of nested casts, offers that do something, targets of abilities, phasing until a
//! roll, and what an entry or a cost leaves to be read (REQ-DSL-010, REQ-CAST-001). Synthetic cards
//! only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::api::IRulesEngine;
use crate::casting::{CastKind, CastRequest, CastState, PayState, Proposal};
use crate::choice::ChoiceTarget;
use crate::interp::{EvalContext, InterpEnv};
use crate::memory::ChoiceValue;
use crate::resolve::{EntryKind, StackEntry, TargetRecord};
use fineprint_dsl::effect::Instruction;
use fineprint_dsl::expr::ValueExpressionAST;
use serde_json::{Value, json};

fn op(v: Value) -> Instruction {
    serde_json::from_value(v).unwrap()
}

fn round_trip(v: &Value) {
    assert_eq!(serde_json::to_value(op(v.clone())).unwrap(), *v);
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

fn face(w: &mut World, id: ObjectId) -> &mut fineprint_dsl::card::CardFaceDSL {
    let card = w.zones.object(id).unwrap().card;
    &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0]
}

fn live(w: &mut World) {
    w.rebuild_statics().unwrap();
    w.refresh_rules().unwrap();
}

fn set(w: &mut World, id: ObjectId, abilities: Value) {
    face(w, id).abilities = serde_json::from_value(abilities).unwrap();
    live(w);
}

fn rule(rule: Value) -> Value {
    json!([{"kind":"STATIC","abilityId":"test.rule","effects":[rule]}])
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

/// A new card without abilities: a 2/2 creature, or a card of another type without a size.
fn put(w: &mut World, owner: PlayerId, zone: ZoneKind, card_type: &str) -> ObjectId {
    let card = w.game.issue_card_id().unwrap();
    let mut def = defs().remove(0);
    let f = &mut def.faces[0];
    f.card_types = vec![card_type.into()];
    f.subtypes = vec![];
    f.abilities = vec![];
    f.mana_cost = None;
    let size = (card_type == "Creature").then_some(ValueExpressionAST::Literal(2));
    (f.power, f.toughness) = (size.clone(), size);
    Arc::make_mut(&mut w.defs).insert(card, def);
    let id = w
        .zones
        .create_object(&mut w.ids, card, owner, MoveRequest::new(zone))
        .unwrap();
    if zone == ZoneKind::Battlefield {
        w.permanents.enter(id, owner, 0).unwrap();
        w.game
            .stamp_object(id, crate::layers::StampReason::EntersZone)
            .unwrap();
    }
    live(w);
    id
}

fn run_as(w: &mut World, ctx: &EvalContext, step: Value) {
    w.instruction(&mut ChoiceContext::auto_default(), ctx, &op(step))
        .unwrap();
}

fn run(w: &mut World, source: ObjectId, step: Value) {
    run_as(w, &super::environment::context(P1, source), step);
}

fn life(w: &World, p: PlayerId) -> i64 {
    w.game.player(p).unwrap().life()
}

fn me() -> Value {
    json!({"ref":"CONTROLLER"})
}

fn gain(amount: Value) -> Value {
    json!({"op":"GAIN_LIFE","player":me(),"amount":amount})
}

fn spell(steps: Value) -> Value {
    json!([{"kind":"SPELL","abilityId":"test.spell","effect":steps}])
}

/// A spell of `p` on the stack.
fn on_stack(w: &mut World, p: PlayerId, card_type: &str) -> ObjectId {
    let held = put(w, p, ZoneKind::Hand, card_type);
    let req = CastRequest {
        caster: p,
        object: held,
        kind: CastKind::Spell {
            face_index: 0,
            cast_mode: "NORMAL".into(),
        },
    };
    let spell = w.put_on_stack(&req);
    w.finish_entry(&req, spell, &Proposal::default()).unwrap();
    spell
}

/// Whether P1 may make an offered payment now.
fn payable(w: &World) -> bool {
    let mut w = w.clone();
    live(&mut w);
    !w.offered_payments(P1).is_empty()
}

fn does(cost: Value, effect: Value) -> Value {
    json!([{"kind":"ACTIVATED","abilityId":"test.does","cost":cost,"effect":effect}])
}

fn a_target(selector: Value) -> Value {
    json!([{"slot":0,"min":1,"max":1,"selector":selector}])
}

fn creatures() -> Value {
    json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"})
}

fn holds(w: &World, source: ObjectId, id: ObjectId, test: &Value) -> bool {
    let test = serde_json::from_value(test.clone()).unwrap();
    let view = InterpEnv::object(w, id).unwrap();
    let ctx = super::environment::context(P1, source);
    crate::interp::eval_predicate_object(w, &ctx, &test, &view).unwrap()
}

/// An activated ability of `source` on the stack that targets `target`.
fn aimed(w: &mut World, source: ObjectId, target: ObjectId) {
    w.play.stack.push(StackEntry {
        id: ObjectId::new(901),
        controller: P2,
        owner: P2,
        source: Some(source),
        kind: EntryKind::Activated,
        has_intervening_if: false,
        instructions: vec![],
        targets: vec![TargetRecord {
            slot: 0,
            target: ChoiceTarget::Object(target),
        }],
    });
}

/// REQ-DSL-003. CR 115.1, 113.7a. An object that an ability from such a source targets.
#[test]
fn req_dsl_003_targeted_by_an_ability() {
    let test = json!({"pred":"TARGETED_BY","matches":{"pred":"IS_CREATURE"}});
    let mut ability = does(
        json!([{"cost":"TAP_SOURCE"}]),
        json!([gain(json!({"LITERAL":1}))]),
    );
    ability[0]["targets"] = a_target(json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[
        {"pred":"IS_CREATURE"},{"op":"NOT","condition":test}]}));
    assert!(!refused("Creature", ability));
    let (mut w, source) = main_phase();
    let foe = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    let machine = put(&mut w, P2, ZoneKind::Battlefield, "Artifact");
    assert!(!holds(&w, source, source, &test));
    let mut other = w.clone();
    aimed(&mut other, machine, source);
    assert!(!holds(&other, source, source, &test));
    aimed(&mut w, foe, source);
    assert!(holds(&w, source, source, &test));
    assert!(!holds(&w, source, foe, &test));
}

/// REQ-CAST-001. CR 115.1. An object that only what can target nothing but a subtype can't target.
#[test]
fn req_cast_001_only_targets_a_subtype() {
    let law = json!({"type":"RULE","kind":"TARGETING_RULE","keyword":"OTHER","onlyTargets":"Wall",
        "objects":{"ref":"SELF"}});
    assert!(!refused("Creature", rule(law)));
    let wall = json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[{"pred":"IS_CREATURE"},
        {"pred":"HAS_SUBTYPE","value":{"name":"Wall"}}]});
    let (mut w, _) = main_phase();
    let held = put(&mut w, P1, ZoneKind::Hand, "Sorcery");
    let req = CastRequest {
        caster: P1,
        object: held,
        kind: CastKind::Spell {
            face_index: 0,
            cast_mode: "NORMAL".into(),
        },
    };
    let mut aims = |selector: Value| {
        let mut cast = spell(json!([gain(json!({"LITERAL":1}))]));
        cast[0]["targets"] = a_target(selector);
        set(&mut w, held, cast);
        w.targets_only(&req, "Wall")
    };
    assert!(aims(wall));
    assert!(!aims(creatures()));
}

/// REQ-DSL-010. CR 702.26. A permanent stays phased out until its player rolls low for venues.
#[test]
fn req_dsl_010_phased_out_until_a_visit_roll() {
    let step = json!({"op":"PHASE_OUT","objects":{"ref":"TARGET","slot":0},"untilVisitRoll":3});
    round_trip(&step);
    let mut cast = spell(json!([step]));
    cast[0]["targets"] = a_target(creatures());
    assert!(!refused("Sorcery", cast));
    let (mut w, source) = main_phase();
    let foe = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    run(
        &mut w,
        source,
        json!({"op":"PHASE_OUT","untilVisitRoll":3,"objects":{"zones":["BATTLEFIELD"],
            "pred":"CONTROLLED_BY","player":{"ref":"EACH_OPPONENT"}}}),
    );
    let gone = |w: &World| w.permanents.get(foe).unwrap().status().phased_out;
    assert!(gone(&w));
    w.phase_in_rolled(P1, 4).unwrap();
    w.phase_in_rolled(P2, 1).unwrap();
    w.phase_in_freed(source).unwrap();
    assert!(gone(&w));
    w.phase_in_rolled(P1, 3).unwrap();
    assert!(!gone(&w));
}

/// REQ-LAYER-005. CR 702.22b. Only the "bands with other" abilities go.
#[test]
fn req_layer_005_loses_bands_with_other() {
    let loses = json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},
        "effects":[{"type":"CHAR","layer":"6","affected":{"ref":"SELF"},
            "modification":{"op":"REMOVE_KEYWORD","keyword":"BANDING","param":"bandsWithOther"}}]});
    assert!(!refused(
        "Creature",
        does(json!([{"cost":"TAP_SOURCE"}]), json!([loses.clone()]))
    ));
    let (mut w, source) = main_phase();
    let band = |id: &str, params: Value| json!({"kind":"KEYWORD","abilityId":id,"keyword":"BANDING","params":params});
    let quality = json!({"bandsWithOther":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}});
    set(
        &mut w,
        source,
        json!([band("test.plain", json!({})), band("test.other", quality)]),
    );
    run(&mut w, source, loses);
    live(&mut w);
    let left = w.combat_object(source).unwrap().characteristics.abilities;
    let ids: Vec<_> = left.iter().map(|a| a.base().ability_id.as_str()).collect();
    assert_eq!(ids, ["test.plain"]);
}

/// REQ-CAST-001. CR 601.2h, 607.2d. The creature type that the objects of a cost share is kept.
#[test]
fn req_cast_001_shared_type_is_remembered() {
    let (mut w, source) = main_phase();
    for name in ["Elf", "Goblin", "Elf"] {
        let id = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
        face(&mut w, id).subtypes = vec![name.into()];
    }
    set(
        &mut w,
        source,
        spell(json!([{"op":"DESTROY","objects":{"zones":["BATTLEFIELD"],
        "pred":"HAS_SUBTYPE","value":{"textToken":"chosenType"}}}])),
    );
    let cost = serde_json::from_value(json!({"cost":"BEHOLD","exile":false,
        "selector":{"zones":["HAND","BATTLEFIELD"],"op":"AND","conditions":[{"pred":"IS_CREATURE"},
            {"op":"NOT","condition":{"pred":"SAME_AS","ref":"SELF"}}]},
        "count":{"LITERAL":2},"group":"SHARED_CREATURE_TYPE"}))
    .unwrap();
    let cast = on_stack(&mut w, P1, "Sorcery");
    w.pay_cost_item_with_choices(&mut ChoiceContext::auto_default(), P1, cast, &cost)
        .unwrap()
        .unwrap();
    let kept = w.memories.get(cast).and_then(|m| m.choice("chosenType"));
    assert_eq!(kept, Some(&ChoiceValue::CreatureType("Elf".into())));
}

/// REQ-CAST-001. CR 607.2d. The rest of the spell reads that type.
#[test]
fn req_cast_001_shared_type_is_read() {
    let abilities = json!([{"kind":"STATIC","abilityId":"test.cost","functionsIn":["STACK"],
        "effects":[{"type":"RULE","kind":"ADDITIONAL_COST_REQUIRE","keyword":"ADDITIONAL.test.cost",
            "optional":true,"cost":[{"cost":"BEHOLD","exile":false,"count":{"LITERAL":2},
                "selector":{"zones":["HAND","BATTLEFIELD"],"pred":"IS_CREATURE"},
                "group":"SHARED_CREATURE_TYPE"}]}]},
        {"kind":"SPELL","abilityId":"test.spell","effect":[{"op":"IF","cond":{"op":"AND",
            "conditions":[{"pred":"COMPARE","cmp":"GE","rhs":{"LITERAL":1},
                "lhs":{"MEMORY":"costPaid.ADDITIONAL.test.cost"}},
                {"pred":"COMPARE","cmp":"GE","rhs":{"LITERAL":1},"lhs":{"COUNT":{
                    "zones":["BATTLEFIELD"],"pred":"HAS_SUBTYPE",
                    "value":{"textToken":"chosenType"}}}}]},
            "then":[gain(json!({"LITERAL":1}))]}]}]);
    assert!(!refused("Sorcery", abilities));
}

/// REQ-EVENT-001. CR 614.12, 111.7. A token that exiles itself instead of entering never enters.
#[test]
fn req_event_001_unpaid_entry_is_an_exile() {
    let unpaid = json!([{"kind":"REPLACEMENT","abilityId":"test.unpaid",
        "functionsIn":["HAND","LIBRARY","GRAVEYARD","STACK","EXILE","COMMAND"],
        "condition":{"pred":"COMPARE","cmp":"EQ",
            "lhs":{"HISTORY":{"MANA_SPENT_TO_CAST":{"ref":"SELF"}}},"rhs":{"LITERAL":0}},
        "match":{"event":"ZONE_CHANGE","affected":{"ref":"SELF"},"filters":{"to":"BATTLEFIELD"}},
        "replaceWith":[{"op":"MODIFY_EVENT","set":{"to":"EXILE"}}]}]);
    assert!(!refused("Creature", unpaid.clone()));
    let (mut w, source) = main_phase();
    let copy = json!({"op":"CREATE_COPY_TOKEN","of":{"ref":"SELF"}});
    let before = w.permanents.ids().len();
    run(&mut w, source, copy.clone());
    assert_eq!(w.permanents.ids().len(), before + 1);
    set(&mut w, source, unpaid.clone());
    run(&mut w, source, copy);
    assert_eq!(w.permanents.ids().len(), before + 1);
    let buried = put(&mut w, P1, ZoneKind::Graveyard, "Creature");
    let card = w.zones.object(buried).unwrap().card;
    set(&mut w, buried, unpaid);
    let back = json!({"op":"MOVE","toZone":"BATTLEFIELD","objects":{"zones":["GRAVEYARD"],
        "pred":"OWNED_BY","player":me()}});
    run(&mut w, source, back);
    let now = w.zones.object_of_card(card).unwrap();
    assert_eq!(w.zones.object(now).unwrap().zone.kind(), ZoneKind::Exile);
}

/// REQ-CAST-001. CR 601.2f, 608.2g. A card cast during a resolution for its cost and more.
#[test]
fn req_cast_001_nested_cast_with_an_additional_cost() {
    let cast = json!({"op":"CAST_FROM","objects":{"ref":"TARGET","slot":0},
        "additionalCost":[{"cost":"PAY_MANA","mana":"{2}"}]});
    round_trip(&cast);
    let mut whole = spell(json!([{"op":"FOLLOW_MOVE","bind":"$new",
        "body":[cast, gain(json!({"LITERAL":1}))]}]));
    whole[0]["targets"] = a_target(json!({"zones":["GRAVEYARD"],"op":"AND","conditions":[
        {"pred":"HAS_CARD_TYPE","value":{"name":"Instant"}},
        {"pred":"OWNED_BY","player":me()}]}));
    assert!(!refused("Sorcery", whole));
}

/// REQ-DSL-010. CR 116.2. An offer that does something as it is paid, any number of times.
#[test]
fn req_dsl_010_offer_with_an_effect() {
    let offer = json!({"type":"RULE","kind":"ZONE_RULE","action":"MAY_PAY","name":"more",
        "players":me(),"again":true,"then":[gain(json!({"LITERAL":2}))],
        "costs":[{"cost":"PAY_LIFE","amount":{"LITERAL":1}}]});
    let step = json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},
        "effects":[offer]});
    assert!(!refused("Sorcery", spell(json!([step.clone()]))));
    let (mut w, source) = main_phase();
    run(&mut w, source, step);
    live(&mut w);
    let start = life(&w, P1);
    for n in 1..=2 {
        assert!(payable(&w));
        let (_, route) = w.offered_payments(P1).remove(0);
        let paid = route.offer.unwrap();
        w.payment_made(&mut ChoiceContext::auto_default(), P1, &paid)
            .unwrap();
        assert_eq!(life(&w, P1), start + 2 * n);
    }
}

/// REQ-ING-008. The other shapes of this module are read, registered and tried out.
#[test]
fn req_ing_008_shapes_are_accepted() {
    let spent = json!([{"kind":"STATIC","abilityId":"test.split",
        "condition":{"pred":"COMPARE","cmp":"GE","rhs":{"LITERAL":1},"lhs":{"COUNT":{
            "zones":["STACK"],"op":"AND","conditions":[{"pred":"CONTROLLED_BY","player":me()},
                {"pred":"HAS_DESIGNATION","kind":"artifactManaSpent"}]}}},
        "effects":[{"type":"RULE","kind":"PROHIBITION","action":"CAST",
            "players":{"players":"ALL_PLAYERS"}}]}]);
    assert!(!refused("Creature", spent));
    let warped = json!([{"kind":"STATIC","abilityId":"test.choose","functionsIn":["STACK"],
        "effects":[{"type":"RULE","kind":"ADDITIONAL_COST_REQUIRE",
            "keyword":"ADDITIONAL.test.choose","optional":false,
            "cost":[{"cost":"BEHOLD","exile":false,"selector":{"zones":["BATTLEFIELD","EXILE"],
                "op":"OR","conditions":[{"op":"AND","conditions":[{"pred":"IS_CREATURE"},
                    {"pred":"CONTROLLED_BY","player":me()}]},
                    {"op":"AND","conditions":[{"pred":"HAS_DESIGNATION","kind":"WARPED"},
                        {"pred":"IS_CREATURE"},{"pred":"OWNED_BY","player":me()}]}]}}]}]},
        {"kind":"SPELL","abilityId":"test.hit","effect":[
            gain(json!({"MEMORY":"cost.object.beheld.power"}))]}]);
    assert!(!refused("Instant", warped));
    let all = does(
        json!([{"cost":"TAP_SOURCE"},{"cost":"SACRIFICE","count":{"LITERAL":1},"selector":{"ref":"SELF"}}]),
        json!([{"op":"MOVE","objects":{"ref":"BOUND","var":"$costSacrificedAll"},"toZone":"EXILE"}]),
    );
    assert!(!refused("Artifact", all));
}

/// REQ-ING-008. Shapes that a match can't carry out are refused.
#[test]
fn req_ing_008_malformed_shapes() {
    for step in [
        json!({"op":"PHASE_OUT","objects":creatures(),"untilVisitRoll":0}),
        json!({"op":"PHASE_OUT","objects":creatures(),"untilVisitRoll":6}),
        json!({"op":"PHASE_OUT","objects":creatures(),"untilVisitRoll":2,"until":"SOURCE_LEAVES"}),
        json!({"op":"CAST_FROM","objects":creatures(),"additionalCost":1}),
        json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},
            "effects":[{"type":"CHAR","layer":"6","affected":creatures(),"modification":{
                "op":"REMOVE_KEYWORD","keyword":"FLYING","param":"bandsWithOther"}}]}),
        json!({"op":"DESTROY","objects":{"zones":["BATTLEFIELD"],"pred":"TARGETED_BY"}}),
    ] {
        assert!(refused("Sorcery", spell(json!([step]))), "{step}");
    }
    for law in [
        json!({"kind":"TARGETING_RULE","keyword":"OTHER","onlyTargets":1,"objects":{"ref":"SELF"}}),
        json!({"kind":"ZONE_RULE","action":"MAY_PAY","name":"x","players":me(),"then":1,
            "costs":[{"cost":"PAY_LIFE","amount":{"LITERAL":1}}]}),
    ] {
        let mut law = law;
        law["type"] = "RULE".into();
        assert!(refused("Creature", rule(law.clone())), "{law}");
    }
}
