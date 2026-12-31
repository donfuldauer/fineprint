// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Numbers of players, tests of static conditions and sizes, abilities that stay, and small rules
//! (REQ-DSL-015).
//! Synthetic cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::api::IRulesEngine;
use crate::interp::{EvalContext, InterpEnv, eval_value};
use fineprint_dsl::effect::Instruction;
use fineprint_dsl::expr::ValueExpressionAST;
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

fn value(w: &World, source: ObjectId, v: Value) -> i64 {
    let v: ValueExpressionAST = serde_json::from_value(v).unwrap();
    eval_value(w, &super::environment::context(P1, source), &v).unwrap()
}

fn power(w: &World, id: ObjectId) -> Option<i64> {
    InterpEnv::object(w, id).unwrap().power
}

fn me() -> Value {
    json!({"ref":"CONTROLLER"})
}

fn itself() -> Value {
    json!({"ref":"SELF"})
}

fn affected() -> Value {
    json!({"ref":"AFFECTED"})
}

fn mine() -> Value {
    json!({"zones":["BATTLEFIELD"],"pred":"CONTROLLED_BY","player":me()})
}

fn change(layer: &str, affected: Value, modification: Value) -> Value {
    json!([{"kind":"STATIC","abilityId":"test.change","effects":[{"type":"CHAR","layer":layer,
        "affected":affected,"modification":modification}]}])
}

/// Gets +X/+0.
fn grows(x: Value) -> Value {
    change(
        "7c",
        itself(),
        json!({"op":"MODIFY_PT","power":x,"toughness":0}),
    )
}

/// Gets +3/+0 as long as `lhs` is at least `least`.
fn grows_if(lhs: Value, least: i64) -> Value {
    let mut ability = grows(json!({"LITERAL":3}));
    ability[0]["condition"] =
        json!({"pred":"COMPARE","cmp":"GE","lhs":lhs,"rhs":{"LITERAL":least}});
    ability
}

fn memory(key: &str) -> Value {
    json!({ "MEMORY": key })
}

fn players(test: Value) -> Value {
    json!({"COUNT":{"op":"AND","conditions":[{"pred":"IS_PLAYER"}, test]}})
}

/// REQ-DSL-015. CR 102.1. The players with a property are counted, on resolution, in a size and in
/// a condition.
#[test]
fn req_dsl_015_count_of_players() {
    let (mut w, source) = main_phase();
    let opponent = json!({"pred":"SAME_AS","ref":"EACH_OPPONENT"});
    let life = json!({"PLAYER_ATTR":{"ref":"AFFECTED","attr":"LIFE"}});
    let hurt = players(json!({"pred":"COMPARE","cmp":"LT","lhs":life,
        "rhs":memory("affected.startingLife")}));
    let everybody = json!({"COUNT":{"pred":"IS_PLAYER"}});
    assert_eq!(value(&w, source, everybody.clone()), 2);
    assert_eq!(value(&w, source, players(opponent.clone())), 1);
    assert_eq!(value(&w, source, hurt.clone()), 0);
    round_trip(&json!({"op":"GAIN_LIFE","player":me(),"amount":hurt.clone()}));
    for abilities in [grows(hurt.clone()), grows_if(everybody, 2)] {
        assert!(!refused("Creature", abilities));
    }
    let bear = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    set(&mut w, bear, grows(hurt.clone()));
    assert_eq!(power(&w, bear), Some(2));
    let loss = json!({"op":"LOSE_LIFE","player":{"ref":"EACH_OPPONENT"},"amount":{"LITERAL":1}});
    run(&mut w, source, loss);
    live(&mut w);
    assert_eq!(value(&w, source, hurt.clone()), 1);
    assert_eq!(power(&w, bear), Some(3));
    set(&mut w, bear, grows_if(hurt, 1));
    assert_eq!(power(&w, bear), Some(5));
}

/// REQ-DSL-015. The facts about the match and the turn that static abilities read.
#[test]
fn req_dsl_015_facts_for_static_abilities() {
    let (mut w, source) = main_phase();
    let bear = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    for (key, now) in [
        ("game.playersLost", 0),
        ("controller.unlockedDoors", 0),
        ("controller.diceRolledThisTurn", 0),
        ("controller.energyLostThisTurn", 0),
        ("opponent.minCreatures", 0),
        ("turn.controllerActive", 1),
    ] {
        let sized = grows(memory(key));
        assert!(!refused("Creature", sized.clone()), "{key}");
        set(&mut w, bear, sized);
        assert_eq!(power(&w, bear), Some(2 + now), "{key}");
    }
    let least = memory("opponent.minCreatures");
    let before = value(&w, source, least.clone());
    put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    assert_eq!(value(&w, source, least), before + 1);
}

/// REQ-DSL-015. CR 706.1, 107.14. Dice rolled and energy paid this turn.
#[test]
fn req_dsl_015_dice_and_energy_of_the_turn() {
    let (mut w, source) = main_phase();
    let bear = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    set(&mut w, bear, grows(memory("controller.diceRolledThisTurn")));
    let roll = json!({"op":"RANDOM_TRIAL","player":me(),"action":"ROLL_DIE","sides":6,
        "modifier":{"LITERAL":0},"body":[{"op":"GAIN_LIFE","player":me(),"amount":{"LITERAL":1}}]});
    run(&mut w, source, roll);
    live(&mut w);
    assert_eq!(power(&w, bear), Some(3));
    let energy = crate::casting::CostResource::Energy;
    crate::casting::CostHost::adjust_resource(&mut w, P1, source, energy, 3).unwrap();
    crate::casting::CostHost::adjust_resource(&mut w, P1, source, energy, -2).unwrap();
    let lost = memory("controller.energyLostThisTurn");
    assert_eq!(value(&w, source, lost), 2);
}

/// REQ-LAYER-001. CR 605.1, 613.1f. Creatures lose every ability but the mana abilities.
#[test]
fn req_layer_001_mana_abilities_stay() {
    let (mut w, source) = main_phase();
    let bear = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    set(
        &mut w,
        bear,
        json!([{"kind":"KEYWORD","abilityId":"test.k","keyword":"FLYING"},
            {"kind":"ACTIVATED","abilityId":"test.m","isManaAbility":true,
                "cost":[{"cost":"TAP_SOURCE"}],"effect":[{"op":"NATIVE_EFFECT",
                    "id":"native.mana.add","version":1,"params":{"mana":"{G}"}}]}]),
    );
    let lose = |params: Value| {
        let creatures = json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"});
        change("6", creatures, params)
    };
    let kept = lose(json!({"op":"REMOVE_ALL_ABILITIES","exceptManaAbilities":true}));
    assert!(!refused("Enchantment", kept.clone()));
    assert_eq!(
        InterpEnv::object(&w, bear)
            .unwrap()
            .characteristics
            .abilities
            .len(),
        2
    );
    set(&mut w, source, kept);
    assert_eq!(
        InterpEnv::object(&w, bear)
            .unwrap()
            .characteristics
            .abilities
            .len(),
        1
    );
}

/// REQ-LAYER-001. CR 201.2, 613.4c. A size for each object, compared with the object itself.
#[test]
fn req_layer_001_sizes_by_the_affected_object() {
    let (mut w, source) = main_phase();
    let [one, twin, odd] = [0, 1, 2].map(|_| put(&mut w, P1, ZoneKind::Battlefield, "Creature"));
    for (id, name) in [(one, "test.twin"), (twin, "test.twin"), (odd, "test.odd")] {
        face(&mut w, id).name = name.into();
    }
    let others = json!({"COUNT":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[
        {"pred":"IS_CREATURE"},
        {"op":"NOT","condition":{"pred":"SAME_AS","ref":"AFFECTED"}},
        {"pred":"SHARES","attr":"NAME","with":affected()}]}});
    let bonus = change(
        "7c",
        json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}),
        json!({"op":"MODIFY_PT","power":others,"toughness":0}),
    );
    assert!(!refused("Enchantment", bonus.clone()));
    set(&mut w, source, bonus);
    assert_eq!(
        [one, twin, odd].map(|id| power(&w, id)),
        [Some(3), Some(3), Some(2)]
    );
}

/// REQ-LAYER-001. CR 208.1, 613.4c. The greatest power among cards in graveyards.
#[test]
fn req_layer_001_power_of_cards_in_graveyards() {
    let (mut w, _) = main_phase();
    let bear = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    put(&mut w, P2, ZoneKind::Graveyard, "Creature");
    let most = json!({"AGGREGATE":{"op":"MAX","attr":"POWER",
        "selector":{"zones":["GRAVEYARD"],"pred":"IS_CREATURE"}}});
    assert!(!refused("Creature", grows(most.clone())));
    set(&mut w, bear, grows(most));
    assert_eq!(power(&w, bear), Some(4));
}

/// REQ-LAYER-001. CR 613.1b, 726.3. The monarch controls the permanent, and a rule can keep players
/// from becoming the monarch.
#[test]
fn req_layer_001_control_and_ban_of_the_monarch() {
    let (mut w, source) = main_phase();
    let bear = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let owned = change(
        "2",
        itself(),
        json!({"op":"SET_CONTROLLER","player":{"ref":"DESIGNATED_PLAYER","kind":"monarch"}}),
    );
    assert!(!refused("Creature", owned.clone()));
    set(&mut w, bear, owned);
    let controller = |w: &World| InterpEnv::object(w, bear).unwrap().controller;
    assert_eq!(controller(&w), Some(P1));
    let ban = rule(
        json!({"type":"RULE","kind":"PROHIBITION","action":"BECOME_MONARCH",
        "players":{"players":"ALL_PLAYERS"}}),
    );
    assert!(!refused("Enchantment", ban.clone()));
    set(&mut w, source, ban);
    assert!(!crate::designations::become_monarch(&mut w, P2));
    set(&mut w, source, json!([]));
    assert!(crate::designations::become_monarch(&mut w, P2));
    live(&mut w);
    assert_eq!(controller(&w), Some(P2));
}

/// REQ-DSL-015. CR 201.2, 708.8. Permanents without a name, and static tests of cards in exile and
/// of counters put this turn.
#[test]
fn req_dsl_015_designations_and_conditions() {
    let (mut w, source) = main_phase();
    let bear = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let of = |kind: &str| {
        json!({"COUNT":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[
            {"pred":"IS_CREATURE"},{"pred":"HAS_DESIGNATION","kind":kind}]}})
    };
    let before = value(&w, source, of("NAMELESS"));
    face(&mut w, bear).name = String::new();
    live(&mut w);
    assert_eq!(value(&w, source, of("NAMELESS")), before + 1);
    assert_eq!(value(&w, source, of("TURNED_FACE_UP_THIS_TURN")), 0);
    let exiled = json!({"COUNT":{"zones":["EXILE"],"op":"AND","conditions":[
        {"pred":"OWNED_BY","player":me()},{"pred":"HAS_CARD_TYPE","value":{"name":"Creature"}}]}});
    assert!(!refused("Creature", grows_if(exiled.clone(), 1)));
    set(&mut w, bear, grows_if(exiled, 1));
    assert_eq!(power(&w, bear), Some(2));
    put(&mut w, P1, ZoneKind::Exile, "Creature");
    assert_eq!(power(&w, bear), Some(5));
    let named = json!({"COUNT":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[
        {"pred":"CONTROLLED_BY","player":me()},{"pred":"HAS_NAME","value":{"name":"test.crown"}}]}});
    let mut becomes = change("4", itself(), json!({"op":"ADD_TYPES","subtypes":["Elf"]}));
    becomes[0]["condition"] = json!({"pred":"COMPARE","cmp":"GE","lhs":named,"rhs":{"LITERAL":1}});
    assert!(!refused("Creature", becomes));
}

/// REQ-DSL-015. CR 115.1. A spell is found by what it targets.
#[test]
fn req_dsl_015_spells_by_their_targets() {
    let (mut w, source) = main_phase();
    put(&mut w, P1, ZoneKind::Stack, "Sorcery");
    let aimed = json!({"COUNT":{"zones":["STACK"],"pred":"TARGETS","matches":{"op":"OR",
        "conditions":[{"pred":"IS_CREATURE"},{"pred":"IS_PLAYER"}]}}});
    round_trip(&json!({"op":"GAIN_LIFE","player":me(),"amount":aimed.clone()}));
    assert_eq!(value(&w, source, aimed), 0);
}

/// REQ-CAST-002. CR 602.5. An ability that can't be activated during combat, and ninjutsu given to
/// cards in hand.
#[test]
fn req_cast_002_not_during_combat_and_ninjutsu_in_hand() {
    let act = json!([{"kind":"ACTIVATED","abilityId":"test.act","timing":"NOT_DURING_COMBAT",
        "cost":[{"cost":"PAY_MANA","mana":"{0}"}],
        "effect":[{"op":"GAIN_LIFE","player":me(),"amount":{"LITERAL":1}}]}]);
    assert!(!refused("Artifact", act));
    let (mut w, source) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Hand, "Creature");
    let hand = json!({"zones":["HAND"],"pred":"OWNED_BY","player":me()});
    let given = change(
        "6",
        hand,
        json!({"op":"ADD_KEYWORD","keyword":"NINJUTSU",
            "params":{"cost":{"cost":"PAY_MANA","mana":"{1}"}}}),
    );
    assert!(!refused("Enchantment", given.clone()));
    set(&mut w, source, given);
    assert!(!w.granted_keywords(card, &["NINJUTSU"]).is_empty());
}

/// REQ-DSL-015. Malformed shapes are refused.
#[test]
fn req_dsl_015_malformed_shapes_are_refused() {
    unreadable(json!({"op":"GAIN_LIFE","player":me(),
        "amount":{"COUNT":{"zones":["STACK"],"pred":"TARGETS"}}}));
    let secret = json!({"PLAYER_ATTR":{"ref":"SELF","attr":"LIFE"}});
    let compared = players(json!({"pred":"COMPARE","cmp":"GE","lhs":secret,"rhs":{"LITERAL":1}}));
    for abilities in [
        grows(compared),
        change(
            "6",
            mine(),
            json!({"op":"REMOVE_ALL_ABILITIES","exceptManaAbilities":7}),
        ),
        change("2", itself(), json!({"op":"SET_CONTROLLER","player":me()})),
        change(
            "7c",
            itself(),
            json!({"op":"SET_CONTROLLER",
            "player":{"ref":"DESIGNATED_PLAYER","kind":"monarch"}}),
        ),
        rule(json!({"type":"RULE","kind":"PROHIBITION","action":"BECOME_MONARCH"})),
        rule(json!({"type":"RULE","kind":"EVASION","attackers":itself(),"blockedByAll":2})),
    ] {
        assert!(refused("Creature", abilities.clone()), "{abilities}");
    }
}
