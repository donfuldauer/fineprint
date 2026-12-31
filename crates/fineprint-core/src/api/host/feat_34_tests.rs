// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! What happened this turn, static abilities that count beyond the battlefield, conditions of the
//! early layers, and who has to attack or declares it (REQ-DSL-003, REQ-LAYER-001, REQ-CORE-006).
//! Synthetic cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::api::IRulesEngine;
use crate::choice::{ChoiceResponse, ChoiceSession, Status};
use crate::combat::{AttackHost, Declaration};
use crate::interp::{EvalContext, InterpEnv, Referent};
use crate::permanent::AttackTarget;
use crate::triggers::TriggerEvent;
use fineprint_dsl::ability::{EventKind, RuleKind};
use fineprint_dsl::effect::Instruction;
use fineprint_dsl::expr::{PredicateAST, ValueExpressionAST};
use serde_json::{Value, json};

fn op(v: Value) -> Instruction {
    serde_json::from_value(v).unwrap()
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

fn power(w: &World, id: ObjectId) -> Option<i64> {
    InterpEnv::object(w, id).unwrap().power
}

fn me() -> Value {
    json!({"ref":"CONTROLLER"})
}

fn mine() -> Value {
    json!({"zones":["BATTLEFIELD"],"pred":"CONTROLLED_BY","player":me()})
}

fn gain(amount: Value) -> Value {
    json!({"op":"GAIN_LIFE","player":me(),"amount":amount})
}

fn change(layer: &str, affected: Value, modification: Value) -> Value {
    json!([{"kind":"STATIC","abilityId":"test.change","effects":[{"type":"CHAR","layer":layer,
        "affected":affected,"modification":modification}]}])
}

fn named(id: ObjectId) -> impl Fn(ObjectId) -> EvalContext {
    move |source| {
        let mut ctx = super::environment::context(P1, source);
        ctx.bindings
            .insert("$it".into(), vec![Referent::Object(id)]);
        ctx
    }
}

fn it() -> Value {
    json!({"ref":"BOUND","var":"$it"})
}

fn lit(n: i64) -> Value {
    json!({"LITERAL":n})
}

fn at_least(value: Value, n: i64) -> Value {
    json!({"pred":"COMPARE","cmp":"GE","lhs":value,"rhs":lit(n)})
}

fn creature() -> Value {
    json!({"pred":"HAS_CARD_TYPE","value":{"name":"Creature"}})
}

fn given_if(layer: &str, affected: Value, modification: Value, condition: Value) -> Value {
    let mut a = change(layer, affected, modification);
    a[0]["condition"] = condition;
    a
}

fn bonus(power: Value) -> Value {
    json!({"op":"MODIFY_PT","power":power,"toughness":0})
}

fn itself() -> Value {
    json!({"ref":"SELF"})
}

fn number(w: &World, source: ObjectId, v: Value) -> i64 {
    let v: ValueExpressionAST = serde_json::from_value(v).unwrap();
    let ctx = super::environment::context(P1, source);
    crate::interp::eval_value(w, &ctx, &v).unwrap()
}

fn holds(w: &World, source: ObjectId, id: ObjectId, test: &Value) -> bool {
    let test: PredicateAST = serde_json::from_value(test.clone()).unwrap();
    let ctx = super::environment::context(P1, source);
    let view = InterpEnv::object(w, id).unwrap();
    crate::interp::eval_predicate_object(w, &ctx, &test, &view).unwrap()
}

/// An activated ability with `effect` on one target of `selector`.
fn aimed(selector: &Value, effect: Value) -> Value {
    json!([{"kind":"ACTIVATED","abilityId":"test.aimed","cost":[{"cost":"PAY_MANA","mana":"{0}"}],
        "targets":[{"slot":0,"min":1,"max":1,"selector":selector}],"effect":[effect]}])
}

fn destroy() -> Value {
    json!({"op":"DESTROY","objects":{"ref":"TARGET","slot":0}})
}

/// REQ-DSL-003. CR 508.1b, 608.2i. Whom a creature or a player attacked this turn.
#[test]
fn req_dsl_003_attacked_a_player_this_turn() {
    let test = json!({"pred":"ATTACKED_THIS_TURN","defender":{"ref":"EACH_OPPONENT"}});
    let wanted = json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[creature(), test]});
    assert!(!refused("Artifact", aimed(&wanted, destroy())));
    let (mut w, source) = main_phase();
    let [one, two] = [0, 1].map(|_| put(&mut w, P1, ZoneKind::Battlefield, "Creature"));
    set(&mut w, source, aimed(&wanted, destroy()));
    w.record_attacks_now(&Declaration::from([(one, AttackTarget::Player(P2))]));
    assert!(holds(&w, source, one, &test) && !holds(&w, source, two, &test));
    let test: PredicateAST = serde_json::from_value(test).unwrap();
    let ctx = super::environment::context(P1, source);
    let attacked = |p| crate::interp::eval_predicate_player(&w, &ctx, &test, p).unwrap();
    assert!(attacked(P1) && !attacked(P2));
}

/// REQ-DSL-003. CR 303.4, 702.5. The hosts that an Aura could be put on.
#[test]
fn req_dsl_003_could_be_enchanted_by() {
    let (mut w, source) = main_phase();
    let aura = put(&mut w, P1, ZoneKind::Battlefield, "Enchantment");
    let bear = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let f = face(&mut w, aura);
    f.subtypes = vec!["Aura".into()];
    f.abilities = serde_json::from_value(json!([{"kind":"KEYWORD","abilityId":"test.enchant",
        "keyword":"ENCHANT","params":{"selector":creature()}}]))
    .unwrap();
    live(&mut w);
    let test: PredicateAST =
        serde_json::from_value(json!({"pred":"COULD_BE_ENCHANTED_BY","ref":"BOUND","var":"$it"}))
            .unwrap();
    let ctx = named(aura)(source);
    let could = |id| {
        let view = InterpEnv::object(&w, id).unwrap();
        crate::interp::eval_predicate_object(&w, &ctx, &test, &view).unwrap()
    };
    assert!(could(bear) && !could(aura));
}

/// REQ-LAYER-001. CR 613.4c. A bonus for each thing attached to the creature that gets it.
#[test]
fn req_layer_001_bonus_for_each_attachment_of_the_affected() {
    let attr = |attr: Value| json!({"ATTR":{"ref":"AFFECTED","attr":attr}});
    let gear = change("7c", mine(), bonus(attr(json!({"ATTACHED":"Equipment"}))));
    assert!(!refused("Enchantment", gear.clone()));
    let sum = attr(json!({"KEYWORD_SUM":"BUSHIDO"}));
    let sum = change("7c", mine(), bonus(sum));
    assert!(!refused("Enchantment", sum.clone()));
    let (mut w, source) = main_phase();
    let bear = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    set(
        &mut w,
        bear,
        json!([{"kind":"KEYWORD","abilityId":"test.k","keyword":"BUSHIDO","params":{"n":2}}]),
    );
    set(&mut w, source, sum);
    assert_eq!(power(&w, bear), Some(4));
    set(&mut w, source, gear);
    assert_eq!(power(&w, bear), Some(2));
}

/// REQ-LAYER-001. CR 611.3a. Conditions about libraries, cards in exile and declared attackers.
#[test]
fn req_layer_001_conditions_beyond_the_battlefield() {
    let foretold = json!({"zones":["EXILE"],"op":"AND","conditions":[
        {"pred":"OWNED_BY","player":me()},{"pred":"HAS_DESIGNATION","kind":"FORETOLD"}]});
    let tale = json!({"zones":["EXILE"],"op":"AND","conditions":[
        {"pred":"OWNED_BY","player":me()},{"pred":"HAS_ADVENTURE"}]});
    for condition in [
        json!({"pred":"COMPARE","cmp":"LE","lhs":{"MEMORY":"game.minLibrary"},"rhs":lit(20)}),
        at_least(json!({"COUNT":foretold}), 1),
        at_least(json!({"COUNT":tale}), 1),
        at_least(json!({"MEMORY":"controller.attackedWith.Bear"}), 3),
        at_least(json!({"MEMORY":"controller.attackedWithLeader"}), 1),
    ] {
        let a = given_if("7c", itself(), bonus(json!(1)), condition.clone());
        assert!(!refused("Creature", a), "{condition}");
    }
    let count = change("7c", itself(), bonus(json!({"COUNT":foretold})));
    assert!(!refused("Creature", count.clone()));
    let (mut w, source) = main_phase();
    set(&mut w, source, count);
    let before = power(&w, source).unwrap();
    let card = put(&mut w, P1, ZoneKind::Exile, "Creature");
    let turn = w.game.turn().turn_number();
    w.play.exiled.insert(card, (P1, turn, "FORETELL".into()));
    live(&mut w);
    assert_eq!(power(&w, source), Some(before + 1));
    let small =
        json!({"pred":"COMPARE","cmp":"LE","lhs":{"MEMORY":"game.minLibrary"},"rhs":lit(2)});
    set(
        &mut w,
        source,
        given_if("7c", itself(), bonus(json!(5)), small),
    );
    // Three cards in each library.
    assert_eq!(power(&w, source), Some(before));
    let top = w.zones.contents(ZoneId::Library(P2))[0];
    let away = MoveRequest::new(ZoneKind::Graveyard);
    w.zones.move_object(&mut w.ids, top, away).unwrap();
    live(&mut w);
    assert_eq!(power(&w, source), Some(before + 5));
}

/// REQ-LAYER-003. CR 611.3a, 613.6. Conditions of layer 4 that this effect can't undo.
#[test]
fn req_layer_003_counts_as_conditions_of_the_early_layers() {
    let zone = |zone: &str, tests: Value| json!({"zones":[zone],"op":"AND","conditions":tests});
    let own = json!({"pred":"OWNED_BY","player":me()});
    let grave = at_least(
        json!({"COUNT":zone("GRAVEYARD", json!([own, creature()]))}),
        2,
    );
    let borrowed = json!([{"pred":"CONTROLLED_BY","player":me()},{"op":"NOT","condition":own}]);
    let borrowed = at_least(json!({"COUNT":zone("BATTLEFIELD", borrowed)}), 3);
    let add = json!({"op":"ADD_TYPES","subtypes":["Bear"]});
    assert!(!refused(
        "Creature",
        given_if("4", itself(), add.clone(), grave.clone())
    ));
    let drop = json!({"op":"REMOVE_CARD_TYPES","cardTypes":["Creature"]});
    let unless = json!({"op":"NOT","condition":borrowed});
    assert!(!refused(
        "Creature",
        given_if("4", itself(), drop.clone(), unless)
    ));
    // It would take away what it counts.
    let own = json!([{"pred":"CONTROLLED_BY","player":me()}, creature()]);
    let own = at_least(json!({"COUNT":zone("BATTLEFIELD", own)}), 1);
    assert!(refused("Creature", given_if("4", itself(), drop, own)));
    let (mut w, source) = main_phase();
    set(&mut w, source, given_if("4", itself(), add, grave));
    let bear = |w: &World| {
        let view = InterpEnv::object(w, source).unwrap();
        view.characteristics.subtypes.contains("Bear")
    };
    face(&mut w, source).subtypes = vec![];
    live(&mut w);
    put(&mut w, P1, ZoneKind::Graveyard, "Creature");
    assert!(!bear(&w));
    put(&mut w, P1, ZoneKind::Graveyard, "Creature");
    assert!(bear(&w));
}

/// REQ-DSL-010. CR 606.3, 613.1f. Only the loyalty abilities of other permanents.
#[test]
fn req_dsl_010_only_loyalty_abilities_are_gained() {
    let given = |only: Value| {
        change(
            "6",
            itself(),
            json!({"op":"GAIN_ACTIVATIONS","cards":{"zones":["BATTLEFIELD"],"pred":"CONTROLLED_BY",
                "player":me()},"onlyLoyalty":only}),
        )
    };
    assert!(!refused("Artifact", given(json!(true))));
    assert!(refused("Artifact", given(json!(false))));
    let (mut w, source) = main_phase();
    let one = gain(lit(1));
    let card = put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
    set(
        &mut w,
        card,
        json!([{"kind":"ACTIVATED","abilityId":"test.a",
            "cost":[{"cost":"PAY_MANA","mana":"{0}"}],"effect":[one]},
            {"kind":"ACTIVATED","abilityId":"test.b","isLoyalty":true,
            "cost":[{"cost":"LOYALTY","delta":{"LITERAL":1}}],"effect":[one]}]),
    );
    set(&mut w, source, given(json!(true)));
    let gained = w.activated_abilities(source, None);
    assert_eq!(gained.len(), 1);
    assert_eq!(gained[0].is_loyalty, Some(true));
}

/// REQ-LAYER-003. CR 205.1a, 607.2d, 613.1d. Creatures are the chosen type, in a hand too.
#[test]
fn req_layer_003_creatures_are_the_chosen_type() {
    let chosen = |on: bool| json!({"op":"SET_TYPES","chosenSubtype":on});
    let cards = json!({"zones":["HAND"],"op":"AND","conditions":[
        {"pred":"IS_CREATURE"},{"pred":"OWNED_BY","player":me()}]});
    let creatures = json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[
        {"pred":"IS_CREATURE"},{"pred":"CONTROLLED_BY","player":me()}]});
    let mut a = change("4", creatures.clone(), chosen(true));
    let more = change("4", cards, chosen(true));
    let more = more[0]["effects"][0].clone();
    a[0]["effects"].as_array_mut().unwrap().push(more);
    let wrong = change("4", creatures, chosen(false));
    assert!(refused("Enchantment", wrong));
    let (mut w, source) = main_phase();
    let both = [ZoneKind::Hand, ZoneKind::Battlefield].map(|z| put(&mut w, P1, z, "Creature"));
    for id in both {
        face(&mut w, id).subtypes = vec!["Bear".into()];
    }
    set(&mut w, source, a);
    w.memories.get_mut_or_default(source).set_choice(
        "chosenType",
        crate::memory::ChoiceValue::CreatureType("Goblin".into()),
    );
    live(&mut w);
    for id in both {
        let types = InterpEnv::object(&w, id).unwrap().characteristics.subtypes;
        assert!(types.contains("Goblin") && !types.contains("Bear"));
    }
}

/// REQ-EVENT-002. CR 706.3. The third die of a turn.
#[test]
fn req_event_002_number_of_the_die_this_turn() {
    let ability = json!([{"kind":"TRIGGERED","abilityId":"test.die","trigger":{"mode":"EVENT",
        "event":{"kind":"ROLLED_DIE","subject":me(),"filters":{"turnOrdinal":3}}},
        "effect":[gain(lit(1))]}]);
    assert!(!refused("Artifact", ability.clone()));
    let (mut w, source) = main_phase();
    set(&mut w, source, ability);
    let mut numbers = Vec::new();
    for p in [P1, P2, P1, P1] {
        let mut event = TriggerEvent::new(vec![EventKind::RolledDie]).with_player(p);
        w.count_die(&mut event);
        numbers.push(w.play.chronicle.dice[&p]);
    }
    assert_eq!(numbers, [1, 1, 2, 3]);
}

/// REQ-DSL-003. CR 608.2i, 701.14a, 606.3. Deeds of this turn as designations.
#[test]
fn req_dsl_003_deeds_of_this_turn() {
    let (mut w, source) = main_phase();
    let bear = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let is = |kind: &str| json!({"pred":"HAS_DESIGNATION","kind":kind});
    let (fought, used) = (is("foughtThisTurn"), is("loyaltyActivatedThisTurn"));
    for test in [&fought, &used] {
        let wanted = json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[creature(), test]});
        assert!(!refused("Artifact", aimed(&wanted, destroy())), "{test}");
    }
    assert!(!holds(&w, source, bear, &fought) && !holds(&w, source, bear, &used));
    w.play.chronicle.fought.insert(bear);
    w.play.loyalty.insert(bear);
    assert!(holds(&w, source, bear, &fought) && holds(&w, source, bear, &used));
    let second = json!({"zones":["STACK"],"op":"AND","conditions":[
        {"pred":"IS_CREATURE"}, is("spellOfTurn.2")]});
    let counter = json!({"op":"COUNTER_SPELL","objects":{"ref":"TARGET","slot":0}});
    assert!(!refused("Artifact", aimed(&second, counter)));
}

fn forced(extra: Value) -> Value {
    let mut r = json!({"type":"RULE","kind":"ATTACK_REQUIREMENT",
        "players":{"players":"ALL_PLAYERS"}});
    for (k, v) in extra.as_object().unwrap() {
        r[k] = v.clone();
    }
    r
}

/// REQ-CORE-006. CR 508.1d. All attack if this one does; without it nobody has to.
#[test]
fn req_core_006_requirement_that_an_attacker_brings() {
    let all = json!({"attackers":mine(),"ifAttacking":itself()});
    assert!(!refused("Creature", rule(forced(all.clone()))));
    let (mut w, source) = main_phase();
    let bear = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let haste = json!({"kind":"KEYWORD","abilityId":"test.haste","keyword":"HASTE"});
    set(&mut w, bear, json!([haste]));
    w.permanents.set_tapped(source, false).unwrap();
    let mut a = rule(forced(all));
    a.as_array_mut().unwrap().push(haste);
    set(&mut w, source, a);
    w.begin_phase(Phase::Combat).unwrap();
    w.play.combat.rules = w.live_rules().unwrap();
    let check = |ids: &[ObjectId]| {
        let to = AttackTarget::Player(P2);
        let declared: Declaration = ids.iter().map(|&id| (id, to)).collect();
        crate::combat::attack::check_declaration(&w, &declared).is_ok()
    };
    assert!(check(&[]) && check(&[bear]) && check(&[source, bear]));
    assert!(!check(&[source]));
}

/// REQ-CORE-006. CR 508.1, 509.1. A resolved effect lets its controller declare for another player.
#[test]
fn req_core_006_another_player_declares() {
    for kind in ["ATTACK_REQUIREMENT", "BLOCK_REQUIREMENT"] {
        let mut r = forced(json!({"declaredBy":me()}));
        r["kind"] = json!(kind);
        assert!(!refused("Enchantment", rule(r.clone())), "{kind}");
        let (mut w, source) = main_phase();
        let attack = kind == "ATTACK_REQUIREMENT";
        let active = if attack { P2 } else { P1 };
        w.play.combat.active = Some(active);
        w.play.combat.defender = Some(P2);
        assert_eq!(w.declaring_player(attack), P2);
        set(&mut w, source, rule(r));
        w.play.combat.rules = w.live_rules().unwrap();
        assert_eq!(w.declaring_player(attack), P1);
        assert_eq!(AttackHost::attacking_player(&w), active);
    }
}

/// REQ-DSL-015. CR 508.1d, 611.2c. A requirement that waits for the turn of its player.
#[test]
fn req_dsl_015_requirement_of_the_next_turn() {
    let r = forced(json!({"attackers":mine()}));
    let step = json!({"op":"CREATE_CONTINUOUS_EFFECT","effects":[r],
        "duration":{"kind":"UNTIL_END_OF_NEXT_TURN_OF","player":me(),"fromTurnStart":true}});
    let (mut w, source) = main_phase();
    run(&mut w, source, step);
    let count = |w: &World| {
        let rules = w.live_rules().unwrap();
        rules.entries(RuleKind::AttackRequirement).len()
    };
    assert_eq!(count(&w), 0);
    w.game.set_turn_number(3);
    w.begin_turn(P1).unwrap();
    assert_eq!(count(&w), 1);
}

/// REQ-DSL-011. CR 122.1. A kind among the counters that a player has.
#[test]
fn req_dsl_011_kinds_of_counters_of_a_player() {
    let (mut w, source) = main_phase();
    let step = json!({"op":"CHOOSE_FROM","choice":{"chooser":me(),"kind":"COUNTER_KIND",
        "candidates":{"SELECTOR":me()}},"bind":"$kind","body":[gain(lit(2))]});
    run(&mut w, source, step.clone());
    let before = life(&w, P1);
    w.game.player_mut(P1).unwrap().set_counter("poison", 1);
    let ctx = super::environment::context(P1, source);
    assert_eq!(InterpEnv::player_counter_kinds(&w, P1), ["poison"]);
    let after = answered(
        &w,
        move |w, c| w.instruction(c, &ctx, &op(step.clone())),
        |_| None,
    );
    assert_eq!(life(&after, P1), before + 2);
}

/// REQ-DSL-003. CR 701.9. The cards that one player discarded this turn.
#[test]
fn req_dsl_003_cards_discarded_this_turn_by_a_player() {
    let (mut w, source) = main_phase();
    let count = |p: Value| json!({"HISTORY":{"CARDS_DISCARDED_THIS_TURN":{"player":p}}});
    assert!(!refused(
        "Artifact",
        aimed(
            &json!({"pred":"IS_PLAYER"}),
            gain(count(json!({"ref":"TARGET","slot":0})))
        )
    ));
    put(&mut w, P1, ZoneKind::Hand, "Land");
    let discard = json!({"op":"DISCARD","player":me(),"count":lit(1)});
    run(&mut w, source, discard);
    assert_eq!(number(&w, source, count(me())), 1);
    assert_eq!(number(&w, source, count(json!({"ref":"EACH_OPPONENT"}))), 0);
}

/// REQ-CAST-002. CR 115.7a. The new target has to be what the effect asks for.
#[test]
fn req_cast_002_new_target_must_match() {
    let change = json!({"op":"CHANGE_TARGETS","objects":{"ref":"TARGET","slot":0},
        "newTarget":{"pred":"IS_PLAYER"}});
    assert_eq!(serde_json::to_value(op(change.clone())).unwrap(), change);
    let spells = json!({"zones":["STACK"]});
    assert!(!refused("Artifact", aimed(&spells, change)));
    let bad = json!({"op":"CHANGE_TARGETS","objects":{"ref":"TARGET","slot":0},"newTarget":7});
    assert!(serde_json::from_value::<Instruction>(bad).is_err());
}

/// REQ-EVENT-001. CR 120.3, 609.4, 702.80a. A rule lets every source deal its damage as wither does.
#[test]
fn req_event_001_all_damage_withers() {
    let wither = json!({"type":"RULE","kind":"DAMAGE_RULE","action":"AS_WITHER"});
    assert!(!refused("Enchantment", rule(wither.clone())));
    let (mut w, source) = main_phase();
    set(&mut w, source, rule(wither.clone()));
    let bear = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let ctx = named(bear)(source);
    let hit = json!({"op":"DEAL_DAMAGE","source":itself(),"recipients":it(),"amount":lit(1)});
    run_as(&mut w, &ctx, hit);
    assert_eq!(InterpEnv::object(&w, bear).unwrap().counters["-1/-1"], 1);
    let mut more = wither;
    more["sources"] = mine();
    assert!(refused("Enchantment", rule(more)));
}

/// REQ-ING-008. Shapes that nothing would read are refused.
#[test]
fn req_ing_008_malformed_shapes_are_refused() {
    for extra in [
        json!({"attackers":mine(),"ifAttacking":7}),
        json!({"attackers":mine(),"ifAttacking":itself(),"goaded":true}),
        json!({"declaredBy":{"ref":"EACH_OPPONENT"}}),
        json!({"declaredBy":me(),"attackers":mine()}),
    ] {
        let a = rule(forced(extra.clone()));
        assert!(refused("Enchantment", a), "{extra}");
    }
    for test in [
        json!({"pred":"ATTACKED_THIS_TURN"}),
        json!({"pred":"ATTACKED_THIS_TURN","defender":me(),"includeControlledLuminaries":false}),
        json!({"pred":"COULD_BE_ENCHANTED_BY"}),
    ] {
        assert!(
            serde_json::from_value::<PredicateAST>(test.clone()).is_err(),
            "{test}"
        );
    }
}
