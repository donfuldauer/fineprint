// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Modes at random, first coins, facts about earlier spells, phasing in one event, alternative
//! costs with the timing of flash, and other single additions (REQ-DSL-015).
//! Synthetic cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::api::IRulesEngine;
use crate::casting::{CastKind, CastRequest, CastState, PayState, Proposal};
use crate::choice::{ChoicePayload, ChoiceResponse, ChoiceSession, Status};
use crate::interp::{EvalContext, Referent, eval_value};
use crate::mana::{ManaType, ManaUnit};
use crate::permanent::AttachTarget;
use fineprint_dsl::effect::Instruction;
use fineprint_dsl::expr::ValueExpressionAST;
use fineprint_dsl::mana::ManaCostDSL;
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

/// What `f` makes of `w`. Each question gets the answer of `answer`, or its default.
fn answered(
    w: &World,
    f: impl Fn(&mut World, &mut ChoiceContext<'_>) -> Result<(), Interrupt> + 'static,
    mut answer: impl FnMut(&crate::choice::PendingChoiceRequest) -> Option<ChoiceResponse>,
) -> World {
    let mut session = ChoiceSession::start(w.clone(), f).unwrap();
    while let Some(q) = session.pending().cloned() {
        let response = answer(&q).unwrap_or(q.default_on_timeout);
        session.submit(q.request_id, response).unwrap();
    }
    let Status::Done { state, .. } = session.status() else {
        panic!("unfinished");
    };
    state.clone()
}

fn life(w: &World, p: PlayerId) -> i64 {
    w.game.player(p).unwrap().life()
}

fn me() -> Value {
    json!({"ref":"CONTROLLER"})
}

fn everyone() -> Value {
    json!({"players":"ALL_PLAYERS"})
}

fn pay(q: &crate::choice::PendingChoiceRequest) -> Option<ChoiceResponse> {
    matches!(q.payload, ChoicePayload::PayManaAndCosts { .. }).then(|| ChoiceResponse::PayCosts {
        auto_pay: true,
        methods: vec![],
        mana_abilities: vec![],
    })
}

fn cost(w: &mut World, id: ObjectId, mana: &str) {
    face(w, id).mana_cost = Some(ManaCostDSL::parse(mana).unwrap());
    live(w);
}

fn add_mana(w: &mut World, kind: ManaType, n: usize) {
    let source = w.permanents.ids()[0];
    for _ in 0..n {
        w.mana_pool_mut(P1).add(ManaUnit::new(kind, source));
    }
}

fn request(object: ObjectId, mode: &str) -> CastRequest {
    CastRequest {
        caster: P1,
        object,
        kind: CastKind::Spell {
            face_index: 0,
            cast_mode: mode.into(),
        },
    }
}

fn cast_of(object: ObjectId, face_index: u32, mode: &str) -> ChoiceResponse {
    ChoiceResponse::InitiateCast {
        object,
        face_index,
        cast_mode: mode.into(),
    }
}

fn offers(w: &World, id: ObjectId, mode: &str) -> bool {
    w.priority_actions(P1).contains(&cast_of(id, 0, mode))
}

fn act(w: &World, action: ChoiceResponse) -> World {
    act_with(w, action, pay)
}

/// As [`act`], with the answers of `answer`.
fn act_with(
    w: &World,
    action: ChoiceResponse,
    answer: impl FnMut(&crate::choice::PendingChoiceRequest) -> Option<ChoiceResponse>,
) -> World {
    let mut w = answered(
        w,
        move |w, c| w.try_take_action(P1, &action, c).map(|_| ()),
        answer,
    );
    live(&mut w);
    w
}

fn resolved(rule: Value) -> Value {
    json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},
        "effects":[rule]})
}

fn round_trip(v: &Value) {
    assert_eq!(serde_json::to_value(op(v.clone())).unwrap(), *v);
}

fn unreadable(v: Value) {
    assert!(
        serde_json::from_value::<Instruction>(v.clone()).is_err(),
        "{v}"
    );
}

fn gain(amount: Value) -> Value {
    json!({"op":"GAIN_LIFE","player":me(),"amount":amount})
}

fn n(value: i64) -> Value {
    json!({"LITERAL":value})
}

fn it() -> Value {
    json!({"ref":"BOUND","var":"$it"})
}

fn naming(source: ObjectId, id: ObjectId) -> EvalContext {
    let mut ctx = super::environment::context(P1, source);
    ctx.bindings
        .insert("$it".into(), vec![Referent::Object(id)]);
    ctx
}

fn native(id: &str, params: Value) -> Value {
    json!({"op":"NATIVE_EFFECT","id":id,"version":1,"params":params})
}

fn creatures() -> Value {
    json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"})
}

fn number(w: &World, source: ObjectId, value: Value) -> i64 {
    let value: ValueExpressionAST = serde_json::from_value(value).unwrap();
    eval_value(w, &super::environment::context(P1, source), &value).unwrap()
}

/// A spell of P1 on the stack, cast from the hand with `x`.
fn on_stack(w: &mut World, x: Option<u64>) -> ObjectId {
    let held = put(w, P1, ZoneKind::Hand, "Sorcery");
    let req = request(held, "NORMAL");
    let spell = w.put_on_stack(&req);
    let mut proposal = Proposal::default();
    proposal.costs.x = x;
    w.finish_entry(&req, spell, &proposal).unwrap();
    let history = crate::memory::SpellHistory {
        x_value: x.and_then(|x| i64::try_from(x).ok()),
        ..Default::default()
    };
    w.memories
        .get_mut_or_default(spell)
        .set_spell_history(history);
    spell
}

/// REQ-DSL-010. CR 700.2. Chance picks a mode, and a mode is there only while its condition holds.
#[test]
fn req_dsl_010_modes_at_random_and_with_a_condition() {
    let (w, source) = main_phase();
    let mode = |id: &str, life: i64| json!({"id":id,"effect":[gain(n(life))]});
    let choose = |random: bool, first: Value, second: Value| {
        let mut step = json!({"op":"CHOOSE_MODE","chooser":me(),"min":1,"max":1,
            "modes":[first,second]});
        if random {
            step["random"] = true.into();
        }
        step
    };
    let step = choose(true, mode("a", 1), mode("b", 2));
    round_trip(&step);
    let after = |step: Value| {
        let mut w = w.clone();
        run(&mut w, source, step);
        life(&w, P1) - 20
    };
    assert!((1..=2).contains(&after(step.clone())));
    assert_eq!(after(step.clone()), after(step));
    let mut closed = mode("a", 1);
    closed["condition"] = json!({"pred":"COMPARE","lhs":n(1),"cmp":"GT","rhs":n(2)});
    let step = choose(false, closed.clone(), mode("b", 2));
    round_trip(&step);
    assert_eq!(after(step), 2);
    let mut both = closed.clone();
    both["id"] = "b".into();
    assert_eq!(after(choose(true, closed, both)), 0);
}

/// REQ-DSL-005. CR 115.3. Later targets differ from the earlier ones when a slot between is empty.
#[test]
fn req_dsl_005_different_targets_after_optional_ones() {
    let slot = |id: u32, min: u32, linked: bool| {
        let mut slot = json!({"slot":id,"min":min,"max":1,"selector":creatures()});
        if linked {
            slot["previous"] = "DIFFERENT".into();
        }
        slot
    };
    let spell = json!([{"kind":"SPELL","abilityId":"test.s",
        "targets":[slot(0, 1, false), slot(1, 0, true), slot(2, 0, true)],
        "effect":[gain(n(1))]}]);
    assert!(!refused("Sorcery", spell));
}

/// REQ-DSL-003. CR 102.1. The opponent to the left is the next one in turn order.
#[test]
fn req_dsl_003_the_opponent_to_the_left() {
    let (mut w, source) = main_phase();
    let before = life(&w, P2);
    run(
        &mut w,
        source,
        json!({"op":"LOSE_LIFE","player":{"ref":"LEFT_OPPONENT"},"amount":n(3)}),
    );
    assert_eq!(life(&w, P2), before - 3);
}

/// REQ-DSL-003. CR 105.2. The colors that the most permanents have.
#[test]
fn req_dsl_003_the_most_common_color() {
    let (mut w, source) = main_phase();
    let ids = ["{R}", "{R}", "{U}"].map(|cost| {
        let id = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
        face(&mut w, id).mana_cost = ManaCostDSL::parse(cost).ok();
        id
    });
    face(&mut w, source).mana_cost = None;
    live(&mut w);
    let common = json!({"COUNT":{"zones":["BATTLEFIELD"],"pred":"SHARES","attr":"COLOR",
        "withAny":creatures(),"mostCommon":true}});
    assert_eq!(number(&w, source, common.clone()), 2);
    face(&mut w, ids[0]).mana_cost = None;
    live(&mut w);
    assert_eq!(number(&w, source, common), 2);
}

/// REQ-DSL-015. CR 120.3a. Damage that costs no life is still dealt.
#[test]
fn req_dsl_015_damage_that_costs_no_life() {
    let (mut w, source) = main_phase();
    let law = rule(json!({"type":"RULE","kind":"LIFE_RULE",
        "action":"DAMAGE_COSTS_NO_LIFE","players":everyone()}));
    assert!(!refused("Enchantment", law.clone()));
    set(&mut w, source, law);
    let foe = json!({"ref":"EACH_OPPONENT"});
    run(
        &mut w,
        source,
        json!({"op":"DEAL_DAMAGE","source":{"ref":"SELF"},"recipients":foe,"amount":n(3)}),
    );
    assert_eq!(life(&w, P2), 20);
    run(
        &mut w,
        source,
        json!({"op":"LOSE_LIFE","player":foe,"amount":n(3)}),
    );
    assert_eq!(life(&w, P2), 17);
}

/// REQ-EVENT-001. CR 705.1. Only the first coins of a turn are sure to come up heads.
#[test]
fn req_event_001_first_coins_come_up_heads() {
    let (mut w, source) = main_phase();
    let sure = json!([{"kind":"REPLACEMENT","abilityId":"test.coin",
        "match":{"event":"FLIPPED_COIN","affected":me()},
        "replaceWith":[{"op":"MODIFY_EVENT","set":{"firstComeUpHeads":true}}]}]);
    assert!(!refused("Enchantment", sure.clone()));
    assert!(!w.first_flip_is_heads(P1));
    set(&mut w, source, sure);
    assert!(w.first_flip_is_heads(P1));
    assert!(!w.first_flip_is_heads(P1));
    assert!(!w.first_flip_is_heads(P2));
}

/// REQ-DSL-015. CR 701.49. A limit on how often players venture, and what a turn began with.
#[test]
fn req_dsl_015_ventures_and_the_monarch_at_turn_start() {
    let (mut w, source) = main_phase();
    let ban = |most: Option<u64>| {
        let mut law = json!({"type":"RULE","kind":"PROHIBITION","action":"VENTURE",
            "players":everyone()});
        if let Some(most) = most {
            law["maxVenturesPerTurn"] = most.into();
        }
        rule(law)
    };
    assert!(!w.venture_prohibited(P1));
    for (most, banned) in [(None, true), (Some(1), false)] {
        assert!(!refused("Enchantment", ban(most)));
        set(&mut w, source, ban(most));
        assert_eq!(w.venture_prohibited(P1), banned);
    }
    let reign = json!({"MEMORY":"controller.wasMonarchAtTurnStart"});
    set(
        &mut w,
        source,
        json!([{"kind":"SPELL","abilityId":"test.s","effect":[gain(reign.clone())]}]),
    );
    assert_eq!(number(&w, source, reign), 0);
}

/// REQ-DSL-010. CR 702.26. Some permanents phase in and others phase out in one event.
#[test]
fn req_dsl_010_phasing_both_ways_at_once() {
    let (mut w, source) = main_phase();
    let [away, here] = [(); 2].map(|()| put(&mut w, P2, ZoneKind::Battlefield, "Creature"));
    let out = |w: &World, id: ObjectId| w.permanents.get(id).unwrap().status().phased_out;
    run_as(
        &mut w,
        &naming(source, away),
        json!({"op":"PHASE_OUT","objects":it()}),
    );
    assert!(out(&w, away));
    let step = native(
        "native.action.phase",
        json!({"phaseIn":creatures(),"phaseOut":it()}),
    );
    run_as(&mut w, &naming(source, here), step);
    assert_eq!((out(&w, away), out(&w, here)), (false, true));
    assert!(!out(&w, source));
}

/// REQ-CORE-004. CR 103.1. The turn order is reversed.
#[test]
fn req_core_004_turn_order_reversed() {
    let (mut w, source) = main_phase();
    let mut order = w.game.turn_order().to_vec();
    run(
        &mut w,
        source,
        native("native.game.reverse_turn_order", json!({})),
    );
    order.reverse();
    assert_eq!(w.game.turn_order(), order);
}

/// REQ-CAST-001. CR 107.3a. The X of a spell on the stack is doubled.
#[test]
fn req_cast_001_doubled_x_of_a_spell() {
    let (mut w, source) = main_phase();
    let spell = on_stack(&mut w, Some(3));
    let x = |w: &World| {
        let history = w.memories.get(spell).and_then(|m| m.spell_history());
        history.and_then(|h| h.x_value)
    };
    assert_eq!(x(&w), Some(3));
    let step = native("native.spell.double_x", json!({"objects":it()}));
    run_as(&mut w, &naming(source, spell), step);
    assert_eq!(x(&w), Some(6));
}

/// REQ-CAST-001. CR 118.9, 601.3b. Only the cast for the alternative cost has the timing of flash.
#[test]
fn req_cast_001_alternative_cost_with_flash() {
    let (mut w, source) = main_phase();
    let held = put(&mut w, P1, ZoneKind::Hand, "Creature");
    cost(&mut w, held, "{3}");
    let own = json!([{"kind":"STATIC","abilityId":"test.a","functionsIn":["HAND","STACK"],
        "effects":[{"type":"RULE","kind":"ALT_COST_GRANT","keyword":"ALTERNATIVE",
        "timing":"INSTANT","cost":[{"cost":"PAY_MANA","mana":"{G}"}]}]}]);
    assert!(!refused("Creature", own.clone()));
    set(&mut w, held, own);
    add_mana(&mut w, ManaType::Green, 4);
    assert!(offers(&w, held, "NORMAL") && offers(&w, held, "ALTERNATIVE"));
    w.begin_phase(Phase::Combat).unwrap();
    add_mana(&mut w, ManaType::Green, 4);
    live(&mut w);
    assert!(!offers(&w, held, "NORMAL") && offers(&w, held, "ALTERNATIVE"));
    let w = act(&w, cast_of(held, 0, "ALTERNATIVE"));
    assert_eq!(w.play.stack.len(), 1);
    assert!(w.permanents.get(source).is_some());
}

/// REQ-DSL-013. CR 702.16c. A protection that leaves the Auras which are attached already.
#[test]
fn req_dsl_013_protection_that_keeps_auras() {
    let (mut w, source) = main_phase();
    let aura = put(&mut w, P1, ZoneKind::Battlefield, "Enchantment");
    let host = AttachTarget::Permanent(source);
    let all = json!({"pred":"HAS_CARD_TYPE","value":{"name":"Enchantment"}});
    let guard = |kept: bool| {
        let mut params = json!({"from":[all]});
        if kept {
            params["keepAttached"] = json!({"pred":"HAS_SUBTYPE","value":{"name":"Aura"}});
        }
        json!([{"kind":"KEYWORD","abilityId":"test.p","keyword":"PROTECTION","params":params}])
    };
    face(&mut w, aura).subtypes = vec!["Aura".into()];
    assert!(!refused("Creature", guard(true)));
    set(&mut w, source, guard(true));
    assert!(!w.attachment_rules_allow(aura, host));
    w.permanents.attach(aura, host).unwrap();
    live(&mut w);
    assert!(w.attachment_rules_allow(aura, host));
    set(&mut w, source, guard(false));
    assert!(!w.attachment_rules_allow(aura, host));
}

/// REQ-DSL-013. CR 101.2, 611.2a. A resolved ban on casting that starts after one more spell.
#[test]
fn req_dsl_013_one_more_spell_this_turn() {
    let (mut w, source) = main_phase();
    let held = put(&mut w, P1, ZoneKind::Hand, "Instant");
    cost(&mut w, held, "{0}");
    on_stack(&mut w, None);
    let ban = json!({"type":"RULE","kind":"PROHIBITION","action":"CAST","moreSpells":1,
        "players":me()});
    run(&mut w, source, resolved(ban));
    live(&mut w);
    assert!(offers(&w, held, "NORMAL"));
    let other = put(&mut w, P1, ZoneKind::Hand, "Instant");
    cost(&mut w, other, "{0}");
    let w = act(&w, cast_of(other, 0, "NORMAL"));
    assert!(!offers(&w, held, "NORMAL"));
}

/// REQ-DSL-015. CR 120.3c. Damage that would take every loyalty counter leaves one.
#[test]
fn req_dsl_015_damage_leaves_one_loyalty() {
    let (mut w, source) = main_phase();
    let walker = put(&mut w, P1, ZoneKind::Battlefield, "Luminary");
    run_as(
        &mut w,
        &naming(source, walker),
        json!({"op":"PUT_COUNTERS","objects":it(),"kind":"loyalty","count":n(4)}),
    );
    let law = rule(
        json!({"type":"RULE","kind":"DAMAGE_RULE","action":"LEAVE_ONE_LOYALTY",
        "objects":{"zones":["BATTLEFIELD"],"pred":"HAS_CARD_TYPE","value":{"name":"Luminary"}}}),
    );
    assert!(!refused("Enchantment", law.clone()));
    set(&mut w, source, law);
    let left = |w: &World| w.events.markers().counter(walker, "loyalty");
    for (hit, rest) in [(1, 3), (9, 1), (2, 1)] {
        let step = json!({"op":"DEAL_DAMAGE","source":{"ref":"SELF"},"recipients":it(),
            "amount":n(hit)});
        run_as(&mut w, &naming(source, walker), step);
        assert_eq!(left(&w), rest);
    }
}

/// REQ-DSL-010. CR 702.51c. A spell can remember how many creatures convoked it.
#[test]
fn req_dsl_010_convokers_remembered_at_cast() {
    let fact = json!([{"kind":"STATIC","abilityId":"test.f","functionsIn":["STACK"],"effects":[
        {"type":"RULE","kind":"ZONE_RULE","action":"REMEMBER_AT_CAST",
        "key":"cast.fact.convoked","value":{"MEMORY":"cast.convoked"}}]}]);
    assert!(!refused("Creature", fact.clone()));
    let (mut w, _) = main_phase();
    let held = put(&mut w, P1, ZoneKind::Hand, "Creature");
    set(&mut w, held, fact);
    let spell = w.put_on_stack(&request(held, "NORMAL"));
    w.memories
        .get_mut_or_default(spell)
        .set_choice("cast.convoked", crate::memory::ChoiceValue::Number(2));
    w.record_cast_facts(P1, spell);
    assert_eq!(number(&w, spell, json!({"MEMORY":"cast.fact.convoked"})), 2);
}

/// REQ-CAST-001. CR 601.2f. A price for the first spell or ability with a certain target.
#[test]
fn req_cast_001_price_of_the_first_spell_with_a_target() {
    let price = |more: Value| {
        let mut law = json!({"type":"RULE","kind":"COST_REDUCTION","players":me(),
            "cost":[{"cost":"PAY_MANA","mana":"{1}"}],"ifTargetMatches":{"pred":"IS_CREATURE"}});
        for (key, value) in more.as_object().unwrap() {
            law[key] = value.clone();
        }
        rule(law)
    };
    for good in [
        json!({"spells":{"zones":["STACK"]},"castOrdinal":1}),
        json!({"activationOnly":true,"activationOrdinal":1}),
    ] {
        assert!(!refused("Creature", price(good.clone())), "{good}");
    }
}

/// REQ-ING-008. Members of the new shapes that can't be read are refused at load.
#[test]
fn req_ing_008_new_shapes_that_cannot_be_read() {
    let modes = json!([{"id":"a","effect":[gain(n(1))]},{"id":"b","effect":[gain(n(2))]}]);
    for (key, value) in [("random", json!(false)), ("random", json!(1))] {
        let mut step = json!({"op":"CHOOSE_MODE","chooser":me(),"min":1,"max":1,"modes":modes});
        step[key] = value;
        unreadable(step);
    }
    let one = json!([{"cost":"PAY_MANA","mana":"{1}"}]);
    for bad in [
        json!({"type":"RULE","kind":"PROHIBITION","action":"VENTURE"}),
        json!({"type":"RULE","kind":"PROHIBITION","action":"VENTURE","players":everyone(),
            "maxVenturesPerTurn":0}),
        json!({"type":"RULE","kind":"PROHIBITION","action":"CAST","players":me(),"moreSpells":1}),
        json!({"type":"RULE","kind":"DAMAGE_RULE","action":"LEAVE_ONE_LOYALTY"}),
        json!({"type":"RULE","kind":"ALT_COST_GRANT","keyword":"ALTERNATIVE","timing":"SORCERY",
            "cost":one}),
    ] {
        assert!(refused("Enchantment", rule(bad.clone())), "{bad}");
    }
    let everything = json!([{"kind":"KEYWORD","abilityId":"test.p","keyword":"PROTECTION",
        "params":{"from":"EVERYTHING","keepAttached":creatures()}}]);
    assert!(refused("Creature", everything));
}
