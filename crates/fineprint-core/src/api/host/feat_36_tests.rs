// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Counters, copies, links, searches and the rules about them (REQ-LAYER-001, REQ-EVENT-001).
//! Synthetic cards only (R5).
use super::super::test_support::{P1, defs};
use super::host_tests::world;
use super::*;
use crate::api::IRulesEngine;
use crate::interp::{EvalContext, Referent};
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
    let mut def = match serde_json::from_value::<CardDefinitionDSL>(def) {
        Ok(def) => def,
        Err(why) => {
            eprintln!("refused: {why}");
            return true;
        }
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
    if !report.rejected.is_empty() {
        eprintln!("refused: {:?}", report.rejected);
        return true;
    }
    let faults = engine.get_card_support_report().remove(0).faults;
    if !faults.is_empty() {
        eprintln!("refused: {faults:?}");
    }
    !faults.is_empty()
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

fn counters(w: &World, id: ObjectId, kind: &str) -> i64 {
    w.events.markers().counter(id, kind)
}

fn count(w: &mut World, id: ObjectId, kind: &str, n: i64) {
    w.execute_one(GameEvent::AddCounters {
        target: crate::events::CounterTarget::Object(id),
        kind: kind.into(),
        amount: n,
    })
    .unwrap();
}

fn it() -> Value {
    json!({"ref":"BOUND","var":"$it"})
}

fn named(source: ObjectId, id: ObjectId) -> EvalContext {
    let mut ctx = super::environment::context(P1, source);
    ctx.bindings
        .insert("$it".into(), vec![Referent::Object(id)]);
    ctx
}

fn creatures() -> Value {
    json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"})
}

/// REQ-DSL-014. Rules that a match would pass over in silence are refused.
#[test]
fn req_dsl_014_malformed_rules_are_refused() {
    let keep = |objects: Value| {
        rule(json!({"type":"RULE","kind":"ZONE_RULE","action":"KEEP_COUNTERS","objects":objects}))
    };
    assert!(!refused("Creature", keep(json!({"ref":"SELF"}))));
    assert!(refused("Creature", keep(creatures())));
    let most = |limit: Value| {
        rule(
            json!({"type":"RULE","kind":"SBA_RULE","rule":"COUNTER_LIMIT",
            "objects":{"ref":"SELF"},"counterKind":"dream","limit":limit}),
        )
    };
    assert!(!refused("Creature", most(json!(7))));
    assert!(refused("Creature", most(json!("7"))));
    let search = |shares: &str| {
        json!({"op":"SEARCH_LIBRARY","player":me(),"selector":{"pred":"IS_LAND"},
            "count":{"LITERAL":2},"toZone":"HAND","shares":shares})
    };
    round_trip(&search("LAND_TYPE"));
    assert!(serde_json::from_value::<Instruction>(search("COLOR")).is_err());
}

/// REQ-ZONE-002. CR 122.2. Counters stay on a card that says so, except in a hidden zone.
#[test]
fn req_zone_002_counters_that_remain() {
    let (mut w, source) = main_phase();
    let keep = json!({"type":"RULE","kind":"ZONE_RULE","action":"KEEP_COUNTERS",
        "objects":{"ref":"SELF"}});
    set(&mut w, source, rule(keep));
    count(&mut w, source, "+1/+1", 2);
    let card = w.zones.object(source).unwrap().card;
    let go = |w: &mut World, id, zone: &str| {
        let ctx = named(id, id);
        run_as(w, &ctx, json!({"op":"MOVE","objects":it(),"toZone":zone}));
        w.zones.object_of_card(card).unwrap()
    };
    let exiled = go(&mut w, source, "EXILE");
    assert_eq!(counters(&w, exiled, "+1/+1"), 2);
    let back = go(&mut w, exiled, "BATTLEFIELD");
    assert_eq!(counters(&w, back, "+1/+1"), 2);
    let held = go(&mut w, back, "HAND");
    assert_eq!(counters(&w, held, "+1/+1"), 0);
}

/// REQ-SBA-001. CR 704.5r. No more than so many counters of one kind stay on a permanent.
#[test]
fn req_sba_001_counter_limit() {
    let (mut w, source) = main_phase();
    let most = json!({"type":"RULE","kind":"SBA_RULE","rule":"COUNTER_LIMIT",
        "objects":{"ref":"SELF"},"counterKind":"dream","limit":7});
    set(&mut w, source, rule(most));
    count(&mut w, source, "dream", 9);
    w.sba_pass(&mut ChoiceContext::auto_default()).unwrap();
    assert_eq!(counters(&w, source, "dream"), 7);
    assert!(w.sba_env.counter_limits.is_empty());
}

/// REQ-LAYER-005. `*` is the number of all counters on an object.
#[test]
fn req_layer_005_counters_of_all_kinds() {
    let (mut w, source) = main_phase();
    count(&mut w, source, "charge", 2);
    count(&mut w, source, "dream", 1);
    let before = life(&w, P1);
    let n = json!({"ATTR":{"ref":"SELF","attr":{"COUNTERS":"*"}}});
    run(
        &mut w,
        source,
        json!({"op":"GAIN_LIFE","player":me(),"amount":n}),
    );
    assert_eq!(life(&w, P1), before + 3);
}

/// REQ-DSL-010. CR 122.5. One counter of each kind that the other permanent lacks moves.
#[test]
fn req_dsl_010_moves_counters_of_lacking_kinds() {
    let (mut w, source) = main_phase();
    let other = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    count(&mut w, other, "charge", 2);
    count(&mut w, other, "dream", 2);
    count(&mut w, source, "dream", 1);
    let ctx = named(source, other);
    let call = |kinds: &str| {
        json!({"op":"NATIVE_EFFECT","id":"native.counters.move","version":1,"params":{
            "from":it(),"to":{"ref":"SELF"},"kinds":kinds,"store":"moved"}})
    };
    run_as(&mut w, &ctx, call("LACKING"));
    assert_eq!(counters(&w, source, "charge"), 1);
    assert_eq!(counters(&w, source, "dream"), 1);
    assert_eq!(counters(&w, other, "charge"), 1);
    // With the least answers one counter still moves.
    run_as(&mut w, &ctx, call("CHOSEN"));
    let left = counters(&w, other, "charge") + counters(&w, other, "dream");
    assert!(left < 3);
}

/// REQ-ZONE-001. CR 404.2. An effect lets a player put a graveyard in another order.
#[test]
fn req_zone_001_reorders_a_graveyard() {
    let (mut w, source) = main_phase();
    for _ in 0..3 {
        put(&mut w, P1, ZoneKind::Graveyard, "Creature");
    }
    let before = w.zones.contents(ZoneId::Graveyard(P1));
    let mut turned = before.clone();
    turned.reverse();
    w.zones.order_graveyard(P1, turned.clone()).unwrap();
    assert_eq!(w.zones.contents(ZoneId::Graveyard(P1)), turned);
    run(
        &mut w,
        source,
        json!({"op":"NATIVE_EFFECT","id":"native.zone.reorder_graveyard","version":1,"params":{}}),
    );
    assert_eq!(w.zones.contents(ZoneId::Graveyard(P1)).len(), 3);
}

/// REQ-EVENT-001. CR 614.1c. Others enter with one counter of each kind that the source has.
#[test]
fn req_event_001_entry_with_the_kinds_of_the_source() {
    let (mut w, source) = main_phase();
    count(&mut w, source, "charge", 3);
    count(&mut w, source, "dream", 1);
    set(
        &mut w,
        source,
        json!([{"kind":"REPLACEMENT","abilityId":"test.kinds",
            "match":{"event":"ENTERS","affected":{"op":"AND","conditions":[
                {"pred":"IS_CREATURE"},{"op":"NOT","condition":{"pred":"SAME_AS","ref":"SELF"}}]}},
            "replaceWith":[{"op":"MODIFY_EVENT","set":{"counterKindsFrom":"SOURCE"}}]}]),
    );
    let held = put(&mut w, P1, ZoneKind::Hand, "Creature");
    let card = w.zones.object(held).unwrap().card;
    let ctx = named(source, held);
    run_as(
        &mut w,
        &ctx,
        json!({"op":"MOVE","objects":it(),"toZone":"BATTLEFIELD"}),
    );
    let id = w.zones.object_of_card(card).unwrap();
    assert_eq!(counters(&w, id, "charge"), 1);
    assert_eq!(counters(&w, id, "dream"), 1);
}

/// REQ-ZONE-002. CR 205.3, 701.23b. The found cards have a land type in common.
#[test]
fn req_zone_002_search_for_cards_that_share_a_land_type() {
    let (mut w, source) = main_phase();
    let library = w.zones.contents(ZoneId::Library(P1));
    let mut lands = vec![];
    for name in ["Forest", "Island", "Forest"] {
        let id = put(&mut w, P1, ZoneKind::Library, "Land");
        face(&mut w, id).subtypes = vec![name.into()];
        lands.push(w.zones.object(id).unwrap().card);
    }
    live(&mut w);
    let step = json!({"op":"SEARCH_LIBRARY","player":me(),"selector":{"pred":"IS_LAND"},
        "count":{"LITERAL":2},"toZone":"HAND","shares":"LAND_TYPE"});
    run(&mut w, source, step);
    let zone = |w: &World, card| {
        let id = w.zones.object_of_card(card).unwrap();
        w.zones.object(id).unwrap().zone
    };
    let found = |w: &World, n: usize| zone(w, lands[n]) == ZoneId::Hand(P1);
    assert!(!(found(&w, 1) && (found(&w, 0) || found(&w, 2))));
    assert!(w.zones.contents(ZoneId::Library(P1)).len() >= library.len());
}
