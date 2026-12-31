// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Designations and numbers about past events, named players for a few instructions, and rules
//! about loyalty abilities, damage, life, draws and votes (REQ-DSL-003, REQ-DSL-015).
//! Synthetic cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::api::IRulesEngine;
use crate::combat::{AttackState, Declaration};
use crate::events::{DamageTarget, GameEvent};
use crate::interp::{EvalContext, InterpEnv};
use crate::permanent::AttackTarget;
use crate::triggers::{EventField, TriggerEvent};
use fineprint_dsl::ability::{EventKind, FilterValue};
use fineprint_dsl::effect::Instruction;
use fineprint_dsl::expr::{PredicateAST, ValueExpressionAST};
use serde_json::{Value, json};

fn op(v: Value) -> Instruction {
    serde_json::from_value(v).unwrap()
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

fn power(w: &World, id: ObjectId) -> Option<i64> {
    InterpEnv::object(w, id).unwrap().power
}

fn me() -> Value {
    json!({"ref":"CONTROLLER"})
}

fn gain(amount: Value) -> Value {
    json!({"op":"GAIN_LIFE","player":me(),"amount":amount})
}

fn change(layer: &str, affected: Value, modification: Value) -> Value {
    json!([{"kind":"STATIC","abilityId":"test.change","effects":[{"type":"CHAR","layer":layer,
        "affected":affected,"modification":modification}]}])
}

fn keyword(affected: Value, name: &str, params: Value) -> Value {
    let mut m = json!({"op":"ADD_KEYWORD","keyword":name});
    if !params.is_null() {
        m["params"] = params;
    }
    change("6", affected, m)
}

fn value(w: &World, source: ObjectId, v: Value) -> i64 {
    let v: ValueExpressionAST = serde_json::from_value(v).unwrap();
    crate::interp::eval_value(w, &super::environment::context(P1, source), &v).unwrap()
}

fn holds(w: &World, source: ObjectId, id: ObjectId, test: &Value) -> bool {
    let test: PredicateAST = serde_json::from_value(test.clone()).unwrap();
    let ctx = super::environment::context(P1, source);
    let view = InterpEnv::object(w, id).unwrap();
    crate::interp::eval_predicate_object(w, &ctx, &test, &view).unwrap()
}

fn holds_for(w: &World, source: ObjectId, p: PlayerId, test: &Value) -> bool {
    let test: PredicateAST = serde_json::from_value(test.clone()).unwrap();
    let ctx = super::environment::context(P1, source);
    crate::interp::eval_predicate_player(w, &ctx, &test, p).unwrap()
}

fn is(kind: &str) -> Value {
    json!({"pred":"HAS_DESIGNATION","kind":kind})
}

fn all(tests: Value) -> Value {
    json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":tests})
}

fn creature() -> Value {
    json!({"pred":"IS_CREATURE"})
}

/// An activated ability with `effect` on one target of `selector`.
fn aimed(selector: Value, effect: Value) -> Value {
    json!([{"kind":"ACTIVATED","abilityId":"test.aimed","cost":[{"cost":"PAY_MANA","mana":"{0}"}],
        "targets":[{"slot":0,"min":1,"max":1,"selector":selector}],"effect":[effect]}])
}

/// A trigger at the end step that gains `amount` life.
fn at_end(amount: Value) -> Value {
    json!([{"kind":"TRIGGERED","abilityId":"test.end",
        "trigger":{"mode":"PHASE_STEP","step":"END","whose":me()},"effect":[gain(amount)]}])
}

fn target() -> Value {
    json!({"ref":"TARGET","slot":0})
}

fn hit(w: &mut World, source: ObjectId, target: DamageTarget, amount: i64) {
    let source_controller = w.live_controller(source);
    w.execute_one(GameEvent::Damage {
        source: Some(source),
        source_controller,
        target,
        amount,
        combat: false,
    })
    .unwrap();
}

fn attack(w: &mut World, id: ObjectId, at: AttackTarget) {
    AttackState::set_attacking(w, id, at);
}

fn poison(w: &World, p: PlayerId) -> i64 {
    w.game.player(p).unwrap().counter("poison")
}

fn everyone() -> Value {
    json!({"players":"ALL_PLAYERS"})
}

/// REQ-DSL-003. CR 121.1, 608.2i. A card drawn this turn, in the hand of its player.
#[test]
fn req_dsl_003_card_drawn_this_turn() {
    let (mut w, source) = main_phase();
    let old = w.zones.contents(ZoneId::Hand(P1));
    run(
        &mut w,
        source,
        json!({"op":"DRAW","player":me(),"count":{"LITERAL":1}}),
    );
    let new: Vec<_> = (w.zones.contents(ZoneId::Hand(P1)).into_iter())
        .filter(|id| !old.contains(id))
        .collect();
    let [new] = new[..] else {
        panic!("one card");
    };
    assert!(holds(&w, source, new, &is("DRAWN_THIS_TURN")));
    assert!(!holds(&w, source, old[0], &is("DRAWN_THIS_TURN")));
    w.game.set_turn_number(5);
    assert!(!holds(&w, source, new, &is("DRAWN_THIS_TURN")));
}

/// REQ-DSL-003. CR 601.2i. Only a creature whose spell the controller cast this turn.
#[test]
fn req_dsl_003_creature_that_you_cast_this_turn() {
    let (mut w, source) = main_phase();
    let test = is("CAST_BY_YOU_THIS_TURN");
    let destroy = json!({"op":"DESTROY","objects":target()});
    let ability = aimed(all(json!([creature(), test])), destroy);
    assert!(!refused("Artifact", ability));
    let spell = put(&mut w, P1, ZoneKind::Stack, "Creature");
    let view = InterpEnv::object(&w, spell).unwrap();
    assert!(!holds(&w, source, spell, &test));
    w.play.cast.push((P1, view));
    assert!(holds(&w, source, spell, &test));
    assert!(!holds(&w, source, source, &test));
}

/// REQ-DSL-003. CR 120.1, 700.4. Creatures that the source damaged, and that then died.
#[test]
fn req_dsl_003_died_after_damage_by_the_source() {
    let (mut w, source) = main_phase();
    let [marked, other] = [0, 1].map(|_| put(&mut w, P2, ZoneKind::Battlefield, "Creature"));
    hit(&mut w, source, DamageTarget::Object(marked), 1);
    let dead = [marked, other].map(|id| {
        let cause = crate::events::ZoneChangeCause::Destroy;
        w.move_card(id, ZoneKind::Graveyard, None, cause).unwrap()
    });
    let test = is("DIED_DAMAGED_BY_SOURCE_THIS_TURN");
    assert_eq!(dead.map(|id| holds(&w, source, id, &test)), [true, false]);
}

/// REQ-DSL-003. CR 120.1, 608.2i. Whom the source has dealt damage to in any turn of the game.
#[test]
fn req_dsl_003_damaged_by_the_source_this_game() {
    let (mut w, source) = main_phase();
    let test = is("DAMAGED_BY_SOURCE_THIS_GAME");
    let player = json!({"op":"AND","conditions":[{"pred":"IS_PLAYER"}, test]});
    let burn = json!({"op":"DEAL_DAMAGE","source":{"ref":"SELF"},"recipients":target(),
        "amount":{"LITERAL":1}});
    assert!(!refused("Creature", aimed(player, burn)));
    hit(&mut w, source, DamageTarget::Player(P2), 2);
    w.game.set_turn_number(4);
    assert!(holds_for(&w, source, P2, &test));
    assert!(!holds_for(&w, source, P1, &test));
}

/// REQ-DSL-003. CR 508.1b, 702.22c. The company of the attacking source.
#[test]
fn req_dsl_003_attackers_beside_the_source() {
    let (mut w, source) = main_phase();
    let [beside, away] = [0, 1].map(|_| put(&mut w, P1, ZoneKind::Battlefield, "Creature"));
    let host = put(&mut w, P2, ZoneKind::Battlefield, "Luminary");
    w.begin_phase(Phase::Combat).unwrap();
    attack(&mut w, source, AttackTarget::Player(P2));
    attack(&mut w, beside, AttackTarget::Player(P2));
    attack(&mut w, away, AttackTarget::Permanent(host));
    let same = is("ATTACKS_SAME_AS_SOURCE");
    assert!(holds(&w, source, beside, &same) && !holds(&w, source, away, &same));
    w.play.combat.bands.push([source, beside].into());
    let banded = is("BANDED_WITH_SOURCE");
    assert_eq!(
        [source, beside, away].map(|id| holds(&w, source, id, &banded)),
        [false, true, false]
    );
}

/// REQ-DSL-003. CR 702.154a. A creature that enlisted another one, until the combat ends.
#[test]
fn req_dsl_003_enlisted_this_combat() {
    let (mut w, source) = main_phase();
    let test = is("enlistedThisCombat");
    let roles = &mut w.play.combat_declarations;
    roles.insert("enlistedThisCombat".into(), [source].into());
    assert!(holds(&w, source, source, &test));
    w.finish_combat();
    assert!(!holds(&w, source, source, &test));
}

/// REQ-DSL-003. CR 508.1, 509.1. Attacked or blocked between two upkeep steps of a player.
#[test]
fn req_dsl_003_attacked_since_the_last_upkeep() {
    let (mut w, source) = main_phase();
    let test = is("ATTACKED_OR_BLOCKED_SINCE_YOUR_LAST_UPKEEP");
    let bear = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let mut ability = at_end(json!({"LITERAL":1}));
    ability[0]["condition"] = test.clone();
    set(&mut w, source, ability);
    w.queue_attack_triggers(&Declaration::from([(bear, AttackTarget::Player(P2))]));
    assert!(!holds(&w, source, bear, &test));
    for want in [true, false] {
        w.begin_step(Step::Upkeep).unwrap();
        assert_eq!(holds(&w, source, bear, &test), want);
    }
}

/// REQ-LAYER-001. CR 508.1, 613.4c. A bonus for each time the creature has attacked this turn.
#[test]
fn req_layer_001_bonus_for_each_attack_this_turn() {
    let (mut w, source) = main_phase();
    let times = json!({"ATTR":{"ref":"AFFECTED","attr":"ATTACKS_THIS_TURN"}});
    let bonus = change(
        "7c",
        all(json!([creature(), {"pred":"CONTROLLED_BY","player":me()}])),
        json!({"op":"MODIFY_PT","power":times,"toughness":0}),
    );
    assert!(!refused("Enchantment", bonus.clone()));
    let [one, two] = [0, 1].map(|_| put(&mut w, P1, ZoneKind::Battlefield, "Creature"));
    set(&mut w, source, bonus);
    for _ in 0..2 {
        w.queue_attack_triggers(&Declaration::from([(one, AttackTarget::Player(P2))]));
    }
    assert_eq!((power(&w, one), power(&w, two)), (Some(4), Some(2)));
}

/// REQ-DSL-003. CR 500.1. What the players had as the turn began.
#[test]
fn req_dsl_003_numbers_as_the_turn_began() {
    let (mut w, source) = main_phase();
    let hand = json!({"MEMORY":"controller.handAtTurnStart"});
    let lands = json!({"MEMORY":"activePlayer.untappedLandsAtTurnStart"});
    let both = json!({"MATH":{"op":"ADD","lhs":hand,"rhs":lands}});
    assert!(!refused("Artifact", at_end(both.clone())));
    let land = put(&mut w, P1, ZoneKind::Battlefield, "Land");
    set(&mut w, source, at_end(both));
    let held = w.zones.contents(ZoneId::Hand(P1)).len() as i64;
    w.begin_turn(P1).unwrap();
    run(
        &mut w,
        source,
        json!({"op":"TAP_OR_UNTAP","objects":{"zones":["BATTLEFIELD"],"pred":"IS_LAND"},
            "action":"TAP"}),
    );
    put(&mut w, P1, ZoneKind::Hand, "Land");
    assert!(w.permanents.get(land).is_some());
    assert_eq!(value(&w, source, hand), held);
    assert_eq!(value(&w, source, lands), 1);
}

/// REQ-DSL-003. CR 706.3. How often a player rolled one number this turn.
#[test]
fn req_dsl_003_rolled_a_number_this_turn() {
    let (mut w, source) = main_phase();
    let six = json!({"MEMORY":"controller.rolledThisTurn.6"});
    assert!(!refused("Artifact", at_end(six.clone())));
    assert!(refused(
        "Artifact",
        at_end(json!({"MEMORY":"controller.rolledThisTurn.six"}))
    ));
    set(&mut w, source, at_end(six.clone()));
    for (p, n) in [(P1, 6), (P1, 5), (P2, 6)] {
        let mut event = TriggerEvent::new(vec![EventKind::RolledDie])
            .with_player(p)
            .with_field("result", EventField::Value(FilterValue::Int(n)));
        w.count_die(&mut event);
    }
    assert_eq!(value(&w, source, six), 1);
}

/// REQ-DSL-003. CR 602.2. Activated abilities of cards in graveyards this turn.
#[test]
fn req_dsl_003_abilities_activated_in_a_graveyard() {
    let (mut w, source) = main_phase();
    let count = json!({"MEMORY":"controller.graveyardAbilitiesThisTurn"});
    assert!(!refused("Artifact", at_end(count.clone())));
    set(&mut w, source, at_end(count.clone()));
    let buried = put(&mut w, P1, ZoneKind::Graveyard, "Creature");
    w.record_ability_use(P1, buried);
    w.record_ability_use(P1, source);
    w.record_ability_use(P2, buried);
    assert_eq!(value(&w, source, count), 1);
}

/// REQ-CAST-002. CR 601.2f, 602.2b. The first activated ability of a described object costs less.
#[test]
fn req_cast_002_first_activation_of_described_objects() {
    let (mut w, source) = main_phase();
    set(
        &mut w,
        source,
        rule(
            json!({"type":"RULE","kind":"COST_REDUCTION","genericAmount":{"LITERAL":2},"activationOnly":true,
            "activationOrdinal":1,"players":me(),"objects":all(json!([
                {"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}}]))}),
        ),
    );
    let [relic, bear] =
        ["Artifact", "Creature"].map(|kind| put(&mut w, P1, ZoneKind::Battlefield, kind));
    let ability = json!([{"kind":"ACTIVATED","abilityId":"test.paid",
        "cost":[{"cost":"PAY_MANA","mana":"{2}"}],"effect":[gain(json!({"LITERAL":1}))]}]);
    for id in [relic, bear] {
        set(&mut w, id, ability.clone());
    }
    let free = |w: &World, object| {
        let ability_id = "test.paid".into();
        let action = crate::choice::ChoiceResponse::Activate { object, ability_id };
        w.priority_actions(P1).contains(&action)
    };
    assert_eq!([relic, bear].map(|id| free(&w, id)), [true, false]);
    w.record_ability_use(P1, bear);
    w.record_ability_use(P2, relic);
    assert!(free(&w, relic));
    w.record_ability_use(P1, relic);
    assert!(!free(&w, relic));
}

/// REQ-LAYER-001. CR 608.2i, 613.4c. A bonus for each creature that entered this turn.
#[test]
fn req_layer_001_bonus_for_each_entry_this_turn() {
    let entered = json!({"HISTORY":{"PERMANENTS_ENTERED_THIS_TURN":{"where":{"op":"AND",
        "conditions":[creature(), {"pred":"CONTROLLED_BY","player":me()}]}}}});
    let bonus = change(
        "7c",
        all(json!([creature(), {"pred":"CONTROLLED_BY","player":me()}])),
        json!({"op":"MODIFY_PT","power":entered,"toughness":entered}),
    );
    assert!(!refused("Enchantment", bonus.clone()));
    let (mut w, source) = main_phase();
    let bear = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    set(&mut w, source, bonus);
    let view = InterpEnv::object(&w, bear).unwrap();
    w.play.entered.push(view);
    w.refresh_counts().unwrap();
    assert_eq!(power(&w, bear), Some(3));
}

/// REQ-DSL-015. CR 724.1. Another player than the controller of the effect gets control.
#[test]
fn req_dsl_015_control_of_a_player_for_another_player() {
    let (mut w, source) = main_phase();
    let step = json!({"op":"NATIVE_EFFECT","id":"native.turn.control_player","version":1,
        "params":{"player":me(),"controller":{"ref":"EACH_OPPONENT"}}});
    round_trip(&step);
    run(&mut w, source, step);
    w.play.control.begin_team_turn(&[P1]);
    assert_eq!(w.play.control.controller_of(P1), P2);
}

/// REQ-DSL-015. CR 508.7a. The effect names the player that the creatures attack from now on.
#[test]
fn req_dsl_015_attackers_sent_to_a_named_player() {
    let (mut w, source) = main_phase();
    let host = put(&mut w, P2, ZoneKind::Battlefield, "Luminary");
    let bear = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    w.begin_phase(Phase::Combat).unwrap();
    attack(&mut w, bear, AttackTarget::Permanent(host));
    let step = |to: Value| {
        json!({"op":"NATIVE_EFFECT","id":"native.combat.reselect_attack","version":1,
            "params":{"objects":{"zones":["BATTLEFIELD"],"pred":"ATTACKING"},"to":to}})
    };
    // A creature can't attack its own controller.
    run(&mut w, source, step(me()));
    let at = |w: &World| w.permanents.attack_target(bear);
    assert_eq!(at(&w), Some(AttackTarget::Permanent(host)));
    run(&mut w, source, step(json!({"ref":"EACH_OPPONENT"})));
    assert_eq!(at(&w), Some(AttackTarget::Player(P2)));
}

/// REQ-DSL-010. CR 701.47a. Another player amasses the number that the effect works out.
#[test]
fn req_dsl_010_another_player_amasses() {
    let (mut w, source) = main_phase();
    let step = json!({"op":"AMASS","player":{"ref":"EACH_OPPONENT"},"n":{"LITERAL":2}});
    round_trip(&step);
    unreadable(json!({"op":"AMASS","player":2,"n":{"LITERAL":2}}));
    run(&mut w, source, step);
    let armies: Vec<_> = (w.zones.contents(ZoneId::Battlefield).into_iter())
        .filter_map(|id| InterpEnv::object(&w, id))
        .filter(|o| o.characteristics.subtypes.contains("Army"))
        .map(|o| (o.controller, o.power))
        .collect();
    assert_eq!(armies, [(Some(P2), Some(2))]);
}

/// REQ-CAST-001. CR 606.3. A resolved effect lets loyalty abilities be activated two more times.
#[test]
fn req_cast_001_more_loyalty_activations() {
    let more = |n: Value| {
        json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},
            "effects":[{"type":"RULE","kind":"TIMING_PERMISSION","action":"LOYALTY_MORE","n":n,
                "players":me(),"objects":{"ref":"SELF"}}]})
    };
    let ability = |n: Value| {
        json!([{"kind":"ACTIVATED","abilityId":"test.more","isLoyalty":true,
            "cost":[{"cost":"LOYALTY","delta":{"LITERAL":1}}],"effect":[more(n)]}])
    };
    assert!(refused("Luminary", ability(json!(0))));
    let (mut w, _) = main_phase();
    let host = put(&mut w, P1, ZoneKind::Battlefield, "Luminary");
    set(&mut w, host, ability(json!(2)));
    w.play.loyalty.insert(host);
    w.play.chronicle.loyalty_uses.insert(host, 1);
    assert!(w.loyalty_spent(P1, host));
    run(&mut w, host, more(json!(2)));
    live(&mut w);
    assert!(!w.loyalty_spent(P1, host));
    w.play.chronicle.loyalty_uses.insert(host, 3);
    assert!(w.loyalty_spent(P1, host));
}

/// REQ-EVENT-001. CR 702.90b, 609.4. Damage to a player as though its source had infect.
#[test]
fn req_event_001_damage_as_though_by_infect() {
    let law = json!({"type":"RULE","kind":"DAMAGE_RULE","action":"AS_INFECT","players":me()});
    assert!(!refused("Enchantment", rule(law.clone())));
    let mut wrong = law.clone();
    wrong["objects"] = json!({"ref":"SELF"});
    assert!(refused("Enchantment", rule(wrong)));
    let (mut w, source) = main_phase();
    set(&mut w, source, rule(law));
    let burn = json!({"op":"DEAL_DAMAGE","source":{"ref":"SELF"},"recipients":everyone(),
        "amount":{"LITERAL":3}});
    run(&mut w, source, burn);
    assert_eq!((life(&w, P1), poison(&w, P1)), (20, 3));
    assert_eq!((life(&w, P2), poison(&w, P2)), (17, 0));
}

/// REQ-DSL-003. CR 109.5. A test of the player who controls the object.
#[test]
fn req_dsl_003_predicate_about_the_controller() {
    let (mut w, source) = main_phase();
    let mine = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let theirs = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    put(&mut w, P2, ZoneKind::Graveyard, "Creature");
    let test = json!({"pred":"CONTROLLER_MATCHES","matches":{"pred":"COMPARE","cmp":"GE",
        "lhs":{"PLAYER_ATTR":{"ref":"AFFECTED","attr":"GRAVEYARD_SIZE"}},"rhs":{"LITERAL":1}}});
    let read: PredicateAST = serde_json::from_value(test.clone()).unwrap();
    assert_eq!(serde_json::to_value(&read).unwrap(), test);
    let destroy = json!({"op":"DESTROY","objects":target()});
    let owner = json!({"pred":"CONTROLLER_MATCHES","matches":{"pred":"IS_PLAYER"}});
    assert!(!refused(
        "Artifact",
        aimed(all(json!([creature(), owner])), destroy)
    ));
    assert!(holds(&w, source, theirs, &test) && !holds(&w, source, mine, &test));
}

fn life_change(event: &str, affected: Value, filters: Value, by: i64) -> Value {
    json!([{"kind":"REPLACEMENT","abilityId":"test.life",
        "match":{"event":event,"affected":affected,"filters":filters},
        "replaceWith":[{"op":"MODIFY_EVENT","set":{"multiply":by}}]}])
}

/// REQ-EVENT-001. CR 119.9, 614.1a. A gain that a player's own spell or ability causes is turned.
#[test]
fn req_event_001_gain_by_the_players_own_effect() {
    let own = |v: Value| life_change("LIFE_GAINED", everyone(), json!({"byController":v}), -1);
    assert!(!refused("Enchantment", own(json!(true))));
    assert!(refused("Enchantment", own(json!(false))));
    let (mut w, source) = main_phase();
    set(&mut w, source, own(json!(true)));
    let both = json!({"op":"GAIN_LIFE","player":everyone(),"amount":{"LITERAL":2}});
    let mut ctx = super::environment::context(P1, source);
    ctx.controller = P1;
    w.play.hooks.current = Some(ctx.clone());
    run_as(&mut w, &ctx, both);
    assert_eq!((life(&w, P1), life(&w, P2)), (18, 22));
}

/// REQ-EVENT-001. CR 303.4, 614.1a. The enchanted player loses twice as much life.
#[test]
fn req_event_001_life_of_the_enchanted_player() {
    let (mut w, _) = main_phase();
    let curse = put(&mut w, P1, ZoneKind::Battlefield, "Enchantment");
    let change = life_change("LIFE_LOST", json!({"ref":"ENCHANTED"}), json!({}), 2);
    set(&mut w, curse, change);
    let host = crate::permanent::AttachTarget::Player(P2);
    w.permanents.attach(curse, host).unwrap();
    let lose = json!({"op":"LOSE_LIFE","player":everyone(),"amount":{"LITERAL":3}});
    run(&mut w, curse, lose);
    assert_eq!((life(&w, P1), life(&w, P2)), (17, 14));
}

/// REQ-TURN-001. CR 504.1. A draw in the draw step of each opponent, without a trigger.
#[test]
fn req_turn_001_draw_in_the_draw_step_of_opponents() {
    let law = json!({"type":"RULE","kind":"DRAW_RULE","action":"OPPONENTS_DRAW_STEP",
        "players":me()});
    assert!(!refused("Enchantment", rule(law.clone())));
    let mut wrong = law.clone();
    wrong["count"] = json!(2);
    assert!(refused("Enchantment", rule(wrong)));
    let (mut w, source) = main_phase();
    set(&mut w, source, rule(law));
    for (active, more) in [(P1, 0), (P2, 1)] {
        w.game.set_active_player(Some(active)).unwrap();
        let before = w.zones.contents(ZoneId::Hand(P1)).len();
        w.draw_along(active, &mut ChoiceContext::auto_default())
            .unwrap();
        assert_eq!(w.zones.contents(ZoneId::Hand(P1)).len(), before + more);
    }
}

/// REQ-CORE-004. CR 701.20a. The players of the rule reveal each card that they draw.
#[test]
fn req_core_004_every_drawn_card_is_revealed() {
    let law = |who: Value| {
        rule(json!({"type":"RULE","kind":"ZONE_RULE","action":"REVEAL_DRAWS","players":who}))
    };
    assert!(!refused("Enchantment", law(everyone())));
    let (mut w, source) = main_phase();
    set(&mut w, source, law(me()));
    let draw = json!({"op":"DRAW","player":everyone(),"count":{"LITERAL":1}});
    let old = [P1, P2].map(|p| w.zones.contents(ZoneId::Hand(p)));
    run(&mut w, source, draw);
    let known = |p, seen_by, old: &[ObjectId]| {
        let hand = w.zones.contents(ZoneId::Hand(p));
        let new = hand.into_iter().find(|id| !old.contains(id)).unwrap();
        w.play.knowledge.can_identify(&w.zones, seen_by, new) == Ok(true)
    };
    assert!(known(P1, P2, &old[0]));
    assert!(!known(P2, P1, &old[1]));
}

/// REQ-DSL-010. CR 701.38a. The controller of the rule chooses the votes of its players.
#[test]
fn req_dsl_010_one_player_chooses_every_vote() {
    let law = json!({"type":"RULE","kind":"ZONE_RULE","action":"CHOOSE_VOTES",
        "players":everyone()});
    let (mut w, source) = main_phase();
    let chooser = |w: &World, p| crate::effects::FlowHost::vote_chooser(w, p);
    assert_eq!(chooser(&w, P2), P2);
    run(
        &mut w,
        source,
        json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},
            "effects":[law]}),
    );
    live(&mut w);
    assert_eq!((chooser(&w, P1), chooser(&w, P2)), (P1, P1));
}

/// REQ-DSL-014. CR 702.155b. An entering Saga that an effect gives read ahead.
#[test]
fn req_dsl_014_read_ahead_given_to_sagas() {
    let (mut w, source) = main_phase();
    let saga = put(&mut w, P1, ZoneKind::Battlefield, "Enchantment");
    face(&mut w, saga).subtypes = vec!["Saga".into()];
    live(&mut w);
    let sagas = all(json!([{"pred":"HAS_SUBTYPE","value":{"name":"Saga"}}]));
    let given = keyword(sagas, "READ_AHEAD", Value::Null);
    assert!(!refused("Enchantment", given.clone()));
    assert!(!w.given_read_ahead(saga));
    set(&mut w, source, given);
    assert!(w.given_read_ahead(saga) && !w.given_read_ahead(source));
}

/// REQ-DSL-010. CR 500.5a, 611.2a. Until the end of combat on the controller's next turn.
#[test]
fn req_dsl_010_until_combat_ends_on_the_next_turn() {
    use crate::effects::{ExpiryHook, TurnEvent, hook_expires};
    let duration = json!({"kind":"UNTIL_END_OF_NEXT_TURN_OF","player":me(),"endsWithCombat":true});
    let step = json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":duration,"effects":[
        {"type":"RULE","kind":"MAX_HAND_SIZE","set":2,"players":me()}]});
    round_trip(&step);
    let mut wrong = step.clone();
    wrong["duration"]["endsWithCombat"] = json!(false);
    unreadable(wrong);
    let hook = ExpiryHook::CombatOfNextTurnOf {
        player: P1,
        after_turn: 3,
    };
    let ends = |p, turn| TurnEvent::PlayerCombatEnds {
        active: vec![p],
        turn,
    };
    assert!(!hook_expires(&hook, &ends(P1, 3)) && !hook_expires(&hook, &ends(P2, 4)));
    assert!(hook_expires(&hook, &ends(P1, 5)));
    let cleanup = TurnEvent::PlayerCleanup {
        active: vec![P1],
        turn: 5,
    };
    assert!(hook_expires(&hook, &cleanup));
}
