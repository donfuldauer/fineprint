// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Triggers with several events and conditions, what an event tells about attachments, counters and
//! causes, lasting replacements, and small effects on the stack (REQ-EVENT-001, REQ-EVENT-002,
//! REQ-DSL-003, REQ-DSL-015). Synthetic cards only (R5).
use super::super::test_support::{P1, P2, defs};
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

fn everyone() -> Value {
    json!({"players":"ALL_PLAYERS"})
}

fn value(w: &World, source: ObjectId, raw: Value) -> i64 {
    let ast: ValueExpressionAST = serde_json::from_value(raw.clone()).unwrap();
    assert_eq!(serde_json::to_value(&ast).unwrap(), raw);
    let ctx = super::environment::context(P1, source);
    crate::interp::eval_value(w, &ctx, &ast).unwrap()
}

fn native(id: &str, params: Value) -> Value {
    json!({"op":"NATIVE_EFFECT","id":id,"version":1,"params":params})
}

/// A card with a triggered ability that carries out `effect`.
fn at_entry(effect: Value) -> Value {
    json!([{"kind":"TRIGGERED","abilityId":"test.enters",
        "trigger":{"mode":"EVENT","event":{"kind":"ENTERS","subject":{"ref":"SELF"}}},
        "effect":[effect]}])
}

fn activated(effect: Value) -> Value {
    json!([{"kind":"ACTIVATED","abilityId":"test.act","cost":[{"cost":"TAP_SOURCE"}],"effect":effect}])
}

fn trigger(event: Value, effect: Value) -> Value {
    json!([{"kind":"TRIGGERED","abilityId":"test.when",
        "trigger":{"mode":"EVENT","event":event},"effect":[effect]}])
}

fn replaces(event: &str, affected: Value, with: Value) -> Value {
    json!({"kind":"REPLACEMENT","abilityId":"test.instead",
        "match":{"event":event,"affected":affected},"replaceWith":with})
}

fn gain(n: i64) -> Value {
    json!({"op":"GAIN_LIFE","player":me(),"amount":{"LITERAL":n}})
}

fn itself() -> Value {
    json!({"ref":"SELF"})
}

fn bound(var: &str) -> Value {
    json!({"ref":"BOUND","var":var})
}

fn accept(card_type: &str, abilities: &Value) {
    assert!(!refused(card_type, abilities.clone()), "{abilities}");
}

fn until_end(effects: Value) -> Value {
    json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},
        "effects":effects})
}

fn lasting(action: &str, more: Value) -> Value {
    let mut law = json!({"type":"RULE","kind":"ZONE_RULE","action":action});
    for (key, v) in more.as_object().unwrap() {
        law[key] = v.clone();
    }
    until_end(json!([law]))
}

/// A context of P1 in which `$it` is `object`.
fn naming(source: ObjectId, object: ObjectId) -> EvalContext {
    let mut ctx = super::environment::context(P1, source);
    ctx.bindings
        .insert("$it".into(), vec![Referent::Object(object)]);
    ctx
}

fn zone(w: &World, card: CardId) -> ZoneId {
    let id = w.zones.object_of_card(card).unwrap();
    w.zones.object(id).unwrap().zone
}

fn card(w: &World, id: ObjectId) -> CardId {
    w.zones.object(id).unwrap().card
}

/// How many triggers wait after `f` that did not wait before.
fn hears(w: &mut World, f: impl FnOnce(&mut World)) -> usize {
    let before = w.play.waiting.len();
    f(w);
    w.play.waiting.len() - before
}

fn next_of_two() -> Value {
    json!({"op":"CREATE_DELAYED_TRIGGER","oneShot":true,"thisTurn":true,
        "trigger":{"mode":"EVENT","event":{"kind":"CAST","subject":me(),"bind":{"object":"$it"}}},
        "orTriggers":[{"mode":"EVENT","event":{"kind":"ACTIVATED","subject":me(),
            "filters":{"loyalty":true},"bind":{"stackAbility":"$it"}}}],
        "effect":[{"op":"COPY_SPELL_OR_ABILITY","objects":bound("$it"),"newTargets":true}]})
}

/// REQ-EVENT-002. CR 603.7b. The first of several events uses the delayed trigger up.
#[test]
fn req_event_002_one_delayed_trigger_for_several_events() {
    let step = next_of_two();
    assert_eq!(serde_json::to_value(op(step.clone())).unwrap(), step);
    accept("Creature", &at_entry(step));
    let when = |event: Value| json!({"mode":"EVENT","event":event});
    let either = json!({"op":"CREATE_DELAYED_TRIGGER","oneShot":true,
        "trigger":when(json!({"kind":"TAPPED","subject":itself()})),
        "orTriggers":[when(json!({"kind":"UNTAPPED","subject":itself()}))],
        "effect":[gain(1)]});
    let (mut w, source) = main_phase();
    w.permanents.set_tapped(source, false).unwrap();
    run(&mut w, source, either);
    let turn = |w: &mut World, action: &str| {
        let step = json!({"op":"TAP_OR_UNTAP","action":action,"objects":itself()});
        run(w, source, step);
    };
    assert_eq!(hears(&mut w, |w| turn(w, "TAP")), 1);
    assert_eq!(hears(&mut w, |w| turn(w, "UNTAP")), 0);
}

/// REQ-EVENT-002. CR 303.4, 603.2, 603.10a. What an event tells about attachments, causes, control
/// and numbers of counters.
#[test]
fn req_event_002_more_fields_of_events() {
    let others = json!({"op":"AND","conditions":[{"pred":"IS_CREATURE"},
        {"pred":"CONTROLLED_BY","player":me()}]});
    accept(
        "Enchantment",
        &trigger(
            json!({"kind":"ENTERS","subject":others,"filters":{"putByThisAbility":false}}),
            gain(1),
        ),
    );
    accept(
        "Creature",
        &trigger(
            json!({"kind":"ENTERS","subject":itself(),"bind":{"host":"$host"}}),
            json!({"op":"TAP_OR_UNTAP","action":"TAP","objects":bound("$host")}),
        ),
    );
    let count = json!({"COUNT":{"op":"AND","conditions":[
        {"pred":"SAME_AS","ref":"BOUND","var":"$held"},
        {"pred":"HAS_DESIGNATION","kind":"LAST_KNOWN"}]}});
    accept(
        "Enchantment",
        &trigger(
            json!({"kind":"DIES","subject":{"pred":"IS_CREATURE"},"bind":{"attachments":"$held"}}),
            json!({"op":"DRAW","player":me(),"count":count}),
        ),
    );
    let lost = trigger(
        json!({"kind":"CONTROL_CHANGED","subject":{"pred":"IS_CREATURE"},"filters":{"lost":true}}),
        gain(1),
    );
    accept("Enchantment", &lost);
    let same = json!({"op":"CHOOSE_FROM","each":true,"bind":"$kind",
        "choice":{"chooser":me(),"kind":"COUNTER_KIND","candidates":{"SELECTOR":bound("$put")}},
        "body":[{"op":"PUT_COUNTERS","objects":itself(),"kind":{"chosen":"$kind"},
            "count":{"MEMORY":"resolution.number.$kind"}}]});
    accept(
        "Creature",
        &trigger(
            json!({"kind":"COUNTERS_PUT","subject":{"pred":"IS_CREATURE"},
                "bind":{"kindNumbers":"$put"}}),
            same,
        ),
    );
}

/// REQ-EVENT-002. CR 508.4, 701.16a. Entering attacking and investigating are events.
#[test]
fn req_event_002_entered_attacking_and_investigated() {
    let mine = json!({"op":"AND","conditions":[{"pred":"IS_CREATURE"},
        {"pred":"CONTROLLED_BY","player":me()}]});
    accept(
        "Enchantment",
        &trigger(
            json!({"kind":"ATTACKS","orKinds":["ENTERED_ATTACKING"],"subject":mine}),
            gain(1),
        ),
    );
    let first = trigger(
        json!({"kind":"INVESTIGATED","subject":me(),"filters":{"firstThisTurn":true}}),
        json!({"op":"CREATE_PREDEFINED_TOKEN","kind":"Clue"}),
    );
    accept("Creature", &first);
    let (mut w, source) = main_phase();
    set(&mut w, source, first);
    let clue = json!({"op":"CREATE_PREDEFINED_TOKEN","kind":"Clue"});
    let mut counted = clue.clone();
    counted["count"] = json!({"LITERAL":1});
    assert_eq!(hears(&mut w, |w| run(w, source, counted)), 0);
    assert_eq!(hears(&mut w, |w| run(w, source, clue.clone())), 1);
    assert_eq!(hears(&mut w, |w| run(w, source, clue)), 0);
}

/// REQ-EVENT-002. CR 603.2. "Triggers only if" is asked only as the ability triggers.
#[test]
fn req_event_002_a_condition_of_the_trigger() {
    let mut ability = trigger(json!({"kind":"TAPPED","subject":itself()}), gain(1));
    ability[0]["condition"] = json!({"pred":"COMPARE","cmp":"GE",
        "lhs":{"PLAYER_ATTR":{"ref":"CONTROLLER","attr":"LIFE"}},"rhs":{"LITERAL":20}});
    accept("Creature", &ability);
    let tapped = |life: i64| {
        let (mut w, source) = main_phase();
        w.permanents.set_tapped(source, false).unwrap();
        set(&mut w, source, ability.clone());
        w.game.player_mut(P1).unwrap().set_life(life);
        let tap = json!({"op":"TAP_OR_UNTAP","action":"TAP","objects":itself()});
        hears(&mut w, |w| run(w, source, tap))
    };
    assert_eq!([tapped(20), tapped(19)], [1, 0]);
}

/// REQ-DSL-006. CR 603.3c, 700.2. None of the modes, or exactly two.
#[test]
fn req_dsl_006_no_mode_or_two() {
    let ability = |min: i64| {
        let mode = |n: usize| {
            json!({"id":format!("m{n}"),"targets":[{"slot":n,"min":1,"max":1,
                "selector":{"pred":"IS_PLAYER"}}],
                "effect":[{"op":"DRAW","player":{"ref":"TARGET","slot":n},"count":{"LITERAL":1}}]})
        };
        json!([{"kind":"TRIGGERED","abilityId":"test.two","effect":[],
            "trigger":{"mode":"EVENT","event":{"kind":"ENTERS","subject":itself()}},
            "modes":{"min":min,"max":2,"orNone":true,"differentTargets":true,
                "modes":[mode(0),mode(1)]}}])
    };
    accept("Creature", &ability(2));
    assert!(refused("Creature", ability(1)));
}

/// REQ-DSL-003. CR 122.1, 700.3, 120.1. What the turn tells: counters removed, piles and guesses, and
/// the most damage from one source to one recipient.
#[test]
fn req_dsl_003_more_history_of_the_turn() {
    let (mut w, source) = main_phase();
    let removed = json!({"MEMORY":"controller.countersRemovedThisTurn.oil"});
    let divided = json!({"MEMORY":"game.causesOfPilesAndGuessesThisTurn"});
    let lose = |n: &Value| json!({"op":"LOSE_LIFE","player":me(),"amount":n});
    set(
        &mut w,
        source,
        json!([
            at_entry(lose(&removed))[0],
            activated(json!([lose(&divided)]))[0]
        ]),
    );
    let counters = |name: &str, n: i64| {
        json!({"op":name,"objects":itself(),"kind":"oil",
        "count":{"LITERAL":n}})
    };
    run(&mut w, source, counters("PUT_COUNTERS", 3));
    run(&mut w, source, counters("REMOVE_COUNTERS", 2));
    assert_eq!(value(&w, source, removed), 2);
    assert_eq!(value(&w, source, divided.clone()), 0);
    accept("Creature", &at_entry(lose(&divided)));
    accept(
        "Creature",
        &at_entry(native("native.choice.divided", json!({}))),
    );
    let most = json!({"HISTORY":{"DAMAGE_THIS_TURN":{"per":"PAIR"}}});
    assert_eq!(value(&w, source, most.clone()), 0);
    accept("Creature", &at_entry(lose(&most)));
}

/// REQ-DSL-004. CR 105.2, 601.2i. A ban by the colors of the spell cast last this turn.
#[test]
fn req_dsl_004_colors_of_the_last_spell() {
    let ban = json!({"type":"RULE","kind":"PROHIBITION","action":"CAST",
        "players":everyone(),"objects":{"zones":["STACK"],"pred":"HAS_DESIGNATION",
        "kind":"SHARES_COLOR_WITH_LAST_SPELL_THIS_TURN"}});
    accept("Enchantment", &rule(ban));
}

/// REQ-DSL-015. CR 115.7d, 707.10. Abilities on the stack are copied, and targets chosen anew.
#[test]
fn req_dsl_015_the_other_objects_on_the_stack() {
    accept(
        "Creature",
        &at_entry(native(
            "native.copy.abilities",
            json!({"players":me(),"newTargets":true}),
        )),
    );
    accept(
        "Creature",
        &at_entry(native("native.stack.choose_new_targets", json!({}))),
    );
}

/// REQ-DSL-015. CR 608.2c, 701.21a. A permanent and a card in the graveyard change places at once.
#[test]
fn req_dsl_015_sacrifice_and_return_at_once() {
    let swap = |back: Value| {
        native(
            "native.zone.sacrifice_and_return",
            json!({"sacrifice":bound("$it"),"return":back}),
        )
    };
    let (mut w, source) = main_phase();
    let given = put(&mut w, P2, ZoneKind::Battlefield, "Artifact");
    let back = put(&mut w, P2, ZoneKind::Graveyard, "Artifact");
    let cards = [given, back].map(|id| card(&w, id));
    let mut ctx = naming(source, given);
    ctx.bindings
        .insert("$back".into(), vec![Referent::Object(back)]);
    run_as(&mut w, &ctx, swap(bound("$back")));
    assert_eq!(zone(&w, cards[0]), ZoneId::Graveyard(P2));
    assert_eq!(zone(&w, cards[1]), ZoneId::Battlefield);
}

/// REQ-TURN-001. CR 502.3. A permanent goes back to its owner's hand as its controller untaps.
#[test]
fn req_turn_001_returned_in_the_untap_step() {
    let step = native(
        "native.zone.return_in_untap_step",
        json!({"objects":itself()}),
    );
    accept("Artifact", &activated(json!([step.clone()])));
    let (mut w, source) = main_phase();
    run(&mut w, source, step);
    assert_eq!(w.untap_returns(P1), [source]);
    assert!(w.untap_returns(P2).is_empty());
}

/// REQ-EVENT-001. CR 614.6. "It" is the permanent that would be destroyed, and loses its counters.
#[test]
fn req_event_001_saved_by_its_counters() {
    let it = || bound("$replacedObject");
    let ability = json!([replaces(
        "DESTROYED",
        json!({"op":"AND","conditions":[{"pred":"IS_CREATURE"},
            {"pred":"HAS_COUNTER","kind":"+1/+1"},{"pred":"CONTROLLED_BY","player":me()}]}),
        json!([{"op":"INSTEAD","instructions":[
            {"op":"REMOVE_COUNTERS","objects":it(),"kind":"+1/+1","count":{"LITERAL":99}},
            native("native.damage.remove_all", json!({"objects":it()}))]}]),
    )]);
    accept("Creature", &ability);
    let (mut w, source) = main_phase();
    set(&mut w, source, ability);
    let bear = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let ctx = naming(source, bear);
    let grow = json!({"op":"PUT_COUNTERS","objects":bound("$it"),"kind":"+1/+1",
        "count":{"LITERAL":2}});
    run_as(&mut w, &ctx, grow);
    let destroy = json!({"op":"DESTROY","objects":bound("$it")});
    run_as(&mut w, &ctx, destroy.clone());
    assert!(w.permanents.get(bear).is_some());
    assert_eq!(w.events.markers().counter(bear, "+1/+1"), 0);
    run_as(&mut w, &ctx, destroy);
    assert!(w.permanents.get(bear).is_none());
}

/// REQ-EVENT-001. CR 611.2c, 614.1a. Replacements that a resolved effect makes for this turn.
#[test]
fn req_event_001_replacements_until_end_of_turn() {
    let creature = json!({"pred":"IS_CREATURE"});
    let shuffled = |more: Value| lasting("ENTER_TO_LIBRARY", more);
    for more in [
        json!({"objects":creature,"from":"EXILE"}),
        json!({"objects":creature,"castFrom":"EXILE"}),
    ] {
        accept("Creature", &at_entry(shuffled(more)));
    }
    let twice = replaces(
        "TOKEN_CREATED",
        me(),
        json!([{"op":"MODIFY_EVENT","set":{"multiply":2}}]),
    );
    accept(
        "Creature",
        &at_entry(lasting("TOKEN_CREATED", json!({"ability":twice}))),
    );
    let saved = replaces(
        "PLAYER_LOST",
        me(),
        json!([{"op":"INSTEAD","instructions":[gain(7)]}]),
    );
    let step = lasting("PLAYER_LOST", json!({"ability":saved,"uses":1}));
    accept("Creature", &at_entry(step.clone()));
    let (mut w, source) = main_phase();
    run(&mut w, source, step);
    for lost in [false, true] {
        w.game.player_mut(P1).unwrap().set_life(0);
        w.sba_pass(&mut ChoiceContext::auto_default()).unwrap();
        assert_eq!(w.has_lost(P1), lost);
    }
}

/// REQ-EVENT-001. CR 614.12a, 706.3. As many counters as the total of the dice rolled on entering.
#[test]
fn req_event_001_dice_as_it_enters() {
    let ability = |count: Value| {
        json!([replaces(
            "ENTERS",
            itself(),
            json!([
            {"op":"INSTEAD","instructions":[{"op":"RANDOM_TRIAL","player":me(),
                "action":"ROLL_DIE","sides":6,"count":count,"body":[{"op":"REMEMBER",
                    "key":"test.rolled","into":"MEMORY","value":{"MEMORY":"trial.total"}}]}]},
            {"op":"MODIFY_EVENT","set":{"counterKind":"+1/+1","counterCount":1,
                "counterMultiplier":"entry.rolled"}}])
        )])
    };
    accept("Creature", &ability(json!("X")));
    let (mut w, source) = main_phase();
    let hound = put(&mut w, P1, ZoneKind::Hand, "Creature");
    set(&mut w, hound, ability(json!({"LITERAL":2})));
    let own = card(&w, hound);
    let step = json!({"op":"MOVE","objects":bound("$it"),"toZone":"BATTLEFIELD"});
    let ctx = naming(source, hound);
    run_as(&mut w, &ctx, step);
    let hound = w.zones.object_of_card(own).unwrap();
    let grown = w.events.markers().counter(hound, "+1/+1");
    assert!((2..=12).contains(&grown), "{grown}");
    assert_eq!(grown, w.rolled_total(P1));
}

/// REQ-EVENT-001. CR 113.6p, 614.1a. An emblem replaces damage from the command zone.
#[test]
fn req_event_001_an_emblem_prevents_damage() {
    let mut shield = replaces("DAMAGE_DEALT", me(), json!([{"op":"PREVENT"}]));
    shield["match"]["filters"] = json!({"leaveDamage":1});
    shield["functionsIn"] = json!(["COMMAND"]);
    let make = json!({"op":"CREATE_EMBLEM","player":me(),"abilities":[shield]});
    accept("Creature", &at_entry(make.clone()));
    let (mut w, source) = main_phase();
    run(&mut w, source, make);
    let hit =
        json!({"op":"DEAL_DAMAGE","source":itself(),"recipients":me(),"amount":{"LITERAL":5}});
    run(&mut w, source, hit);
    assert_eq!(life(&w, P1), 19);
}

/// REQ-DSL-015. CR 614.1a, 701.23. Opponents search only the top cards of a library.
#[test]
fn req_dsl_015_searches_of_the_top_cards() {
    let law = |count: i64| {
        rule(
            json!({"type":"RULE","kind":"ZONE_RULE","action":"SEARCH_TOP",
            "players":{"ref":"EACH_OPPONENT"},"count":count}),
        )
    };
    accept("Creature", &law(4));
    let (mut w, source) = main_phase();
    set(&mut w, source, law(4));
    assert_eq!([P1, P2].map(|p| w.searched_top(p)), [None, Some(4)]);
}

/// REQ-ING-008. Shapes that nothing would read are refused.
#[test]
fn req_ing_008_malformed_shapes() {
    let mut wrong = next_of_two();
    wrong["orTriggers"] = json!([]);
    assert!(refused("Creature", at_entry(wrong)));
    let creature = json!({"pred":"IS_CREATURE"});
    for event in [
        json!({"kind":"DIES","subject":creature,"filters":{"putByThisAbility":true}}),
        json!({"kind":"CONTROL_CHANGED","subject":creature,"filters":{"lost":false}}),
        json!({"kind":"PROLIFERATED","subject":me(),"filters":{"firstThisTurn":true}}),
    ] {
        assert!(
            refused("Creature", trigger(event.clone(), gain(1))),
            "{event}"
        );
    }
    let steps = [
        native("native.copy.abilities", json!({"newTargets":true})),
        native("native.stack.choose_new_targets", json!({"players":me()})),
        native(
            "native.zone.sacrifice_and_return",
            json!({"sacrifice":itself()}),
        ),
        native("native.zone.return_in_untap_step", json!({})),
        native("native.choice.divided", json!({"players":me()})),
        lasting("ENTER_TO_LIBRARY", json!({"objects":creature})),
        lasting(
            "PLAYER_LOST",
            json!({"ability":replaces("PLAYER_LOST", me(),
                json!([{"op":"INSTEAD","instructions":[gain(7)]}])),"uses":2}),
        ),
    ];
    let accepted: Vec<_> = steps
        .into_iter()
        .filter(|step| !refused("Creature", at_entry(step.clone())))
        .collect();
    assert!(accepted.is_empty(), "{accepted:?}");
    let top = json!({"type":"RULE","kind":"ZONE_RULE","action":"SEARCH_TOP",
        "players":me(),"count":0});
    assert!(refused("Creature", rule(top)));
}
