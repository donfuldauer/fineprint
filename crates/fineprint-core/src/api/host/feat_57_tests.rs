// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Defending players, past attacks and blocks, former attachments, damage of the whole game, abilities
//! named by their id, groups of permanents whose damage goes elsewhere, and rules for the next
//! entries (REQ-DSL-003, REQ-DSL-015, REQ-EVENT-001). Synthetic cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::api::IRulesEngine;
use crate::choice::ChoiceTarget;
use crate::combat::{AttackState, Declaration};
use crate::effects::EffectHost;
use crate::events::{DamageTarget, GameEvent};
use crate::interp::{EvalContext, InterpEnv};
use crate::permanent::{AttachTarget, AttackTarget};
use fineprint_dsl::ability::TargetSlotAST;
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

fn creature() -> Value {
    json!({"pred":"IS_CREATURE"})
}

/// An activated ability with `effect` on one target of `selector`.
fn aimed(selector: Value, effect: Value) -> Value {
    json!([{"kind":"ACTIVATED","abilityId":"test.aimed","cost":[{"cost":"PAY_MANA","mana":"{0}"}],
        "targets":[{"slot":0,"min":1,"max":1,"selector":selector}],"effect":[effect]}])
}

fn target() -> Value {
    json!({"ref":"TARGET","slot":0})
}

fn hit(w: &mut World, source: ObjectId, target: DamageTarget, amount: i64) {
    let source_controller = w.live_controller(source);
    let event = GameEvent::Damage {
        source: Some(source),
        source_controller,
        target,
        amount,
        combat: false,
    };
    w.emit(
        &mut ChoiceContext::auto_default(),
        EventBatch::from_events(vec![event]),
    )
    .unwrap();
}

fn attack(w: &mut World, id: ObjectId, at: AttackTarget) {
    AttackState::set_attacking(w, id, at);
}

fn creatures() -> Value {
    json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"})
}

fn it() -> Value {
    json!({"ref":"BOUND","var":"$it"})
}

/// The context of `source` with `$it` for `id`.
fn about(source: ObjectId, id: ObjectId) -> EvalContext {
    let mut ctx = super::environment::context(P1, source);
    let it = vec![crate::interp::Referent::Object(id)];
    ctx.bindings.insert("$it".into(), it);
    ctx
}

/// Whether `id` meets `test`, which may name `it`.
fn fits(w: &World, ctx: &EvalContext, id: ObjectId, test: &Value) -> bool {
    let test: PredicateAST = serde_json::from_value(test.clone()).unwrap();
    let view = InterpEnv::object(w, id).or_else(|| w.departed(id)).unwrap();
    crate::interp::eval_predicate_object(w, ctx, &test, &view).unwrap()
}

/// Whether P1 can attack P2 with exactly these creatures.
fn attacks(w: &World, attackers: &[ObjectId]) -> bool {
    let mut w = w.clone();
    let rules = w.live_rules().unwrap();
    w.play.combat.prepare(rules, P2);
    let target = AttackTarget::Player(P2);
    let declaration: Declaration = attackers.iter().map(|&id| (id, target)).collect();
    crate::combat::check_declaration(&w, &declaration).is_ok()
}

fn lasting(rule: Value) -> Value {
    json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},
        "effects":[rule]})
}

fn spell(steps: Value) -> Value {
    json!([{"kind":"SPELL","abilityId":"test.spell","effect":steps}])
}

fn native(id: &str, params: Value) -> Value {
    json!({"op":"NATIVE_EFFECT","id":id,"version":1,"params":params})
}

/// A static ability that raises the source by 1/1 while `condition` holds.
fn bonus_if(condition: Value) -> Value {
    let mut out = change(
        "7c",
        json!({"ref":"SELF"}),
        json!({"op":"MODIFY_PT","power":1,"toughness":1}),
    );
    out[0]["condition"] = condition;
    out
}

/// REQ-DSL-003. CR 508.5. The players whom creatures attack, for an ability of any source.
#[test]
fn req_dsl_003_defending_players_and_the_one_of_an_attacker() {
    let group = json!({"players":"DEFENDING_PLAYERS"});
    let loses = |player: Value| json!({"op":"LOSE_LIFE","player":player,"amount":{"LITERAL":2}});
    let one = json!({"ref":"DEFENDING_PLAYER_OF","of":it()});
    round_trip(&loses(group.clone()));
    round_trip(&loses(one.clone()));
    assert!(!refused("Sorcery", spell(json!([loses(group.clone())]))));
    let (mut w, source) = main_phase();
    let bear = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    w.begin_phase(Phase::Combat).unwrap();
    run(&mut w, source, loses(group.clone()));
    assert_eq!(life(&w, P2), 20);
    attack(&mut w, bear, AttackTarget::Player(P2));
    run(&mut w, source, loses(group));
    run_as(&mut w, &about(source, bear), loses(one));
    assert_eq!((life(&w, P1), life(&w, P2)), (20, 16));
}

/// REQ-DSL-003. CR 509.1. Only blocks of the present combat phase.
#[test]
fn req_dsl_003_blocked_this_combat() {
    let any = json!({"pred":"BLOCK_PAIR_THIS_TURN","role":"BLOCKED"});
    let mut now = any.clone();
    now["thisCombat"] = json!(true);
    let (mut w, source) = main_phase();
    let bear = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    let abilities = aimed(
        json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[creature(), now.clone()]}),
        json!({"op":"DESTROY","objects":target()}),
    );
    assert!(!refused("Artifact", abilities));
    let pair = [source, bear].map(|id| InterpEnv::object(&w, id).unwrap());
    let [attacker, blocker] = pair;
    w.play.block_pairs.push((attacker.clone(), blocker.clone()));
    w.begin_phase(Phase::Combat).unwrap();
    assert!(holds(&w, source, bear, &any) && !holds(&w, source, bear, &now));
    w.play.block_pairs.push((attacker, blocker));
    assert!(holds(&w, source, bear, &now));
}

/// REQ-DSL-003. CR 508.1b. Whom a creature attacked this turn, and in the last combat.
#[test]
fn req_dsl_003_player_attacked_by_a_creature() {
    let now = json!({"pred":"ATTACKED_BY","ref":"SELF"});
    let last = json!({"pred":"ATTACKED_BY","ref":"SELF","lastCombat":true});
    let ability = |test: &Value| {
        aimed(
            json!({"op":"AND","conditions":[{"pred":"IS_PLAYER"},
                {"op":"NOT","condition":test}]}),
            gain(json!({"LITERAL":1})),
        )
    };
    assert!(!refused("Creature", ability(&now)));
    let (mut w, source) = main_phase();
    let mut both = ability(&now);
    let more = ability(&last)[0].clone();
    both.as_array_mut().unwrap().push(more);
    both[1]["abilityId"] = json!("test.more");
    set(&mut w, source, both);
    w.record_attacks_now(&Declaration::from([(source, AttackTarget::Player(P2))]));
    for test in [&now, &last] {
        assert!(holds_for(&w, source, P2, test) && !holds_for(&w, source, P1, test));
    }
    w.count_step(crate::events::Step::DeclareAttackers);
    assert!(!holds_for(&w, source, P2, &last));
}

/// REQ-DSL-003. CR 608.2h. What was attached to an object that has left the battlefield.
#[test]
fn req_dsl_003_former_attachments() {
    let was = json!({"pred":"WAS_ATTACHED_TO","ref":"BOUND","var":"$it"});
    let had = json!({"pred":"HAD_ATTACHED","matches":{"pred":"HAS_CARD_TYPE",
        "value":{"name":"Artifact"}}});
    let (mut w, source) = main_phase();
    let [host, other] = [0, 1].map(|_| put(&mut w, P1, ZoneKind::Battlefield, "Creature"));
    let [gear, loose] = [0, 1].map(|_| put(&mut w, P1, ZoneKind::Battlefield, "Artifact"));
    w.permanents
        .attach(gear, AttachTarget::Permanent(host))
        .unwrap();
    live(&mut w);
    let ctx = about(source, host);
    let check = |w: &World| {
        assert!(fits(w, &ctx, gear, &was) && !fits(w, &ctx, loose, &was));
        assert!(fits(w, &ctx, host, &had) && !fits(w, &ctx, other, &had));
    };
    check(&w);
    run_as(&mut w, &ctx, json!({"op":"DESTROY","objects":it()}));
    live(&mut w);
    assert!(w.permanents.get(host).is_none());
    check(&w);
}

/// REQ-DSL-003. CR 120.1, 608.2i. Damage dealt in any turn of the game by described objects.
#[test]
fn req_dsl_003_damaged_this_game_by_described_objects() {
    let test = |by: &str, combat: Value| {
        let mut out = json!({"pred":"DAMAGED_THIS_GAME","by":{"pred":"HAS_CARD_TYPE",
            "value":{"name":by}}});
        if !combat.is_null() {
            out["combat"] = combat;
        }
        out
    };
    let (mut w, source) = main_phase();
    let bear = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    hit(&mut w, bear, DamageTarget::Player(P2), 1);
    let turn = w.game.turn().turn_number();
    w.game.set_turn_number(turn + 2);
    let is = |p, by, combat| holds_for(&w, source, p, &test(by, combat));
    assert!(is(P2, "Creature", Value::Null) && is(P2, "Creature", json!(false)));
    assert!(!is(P2, "Creature", json!(true)) && !is(P2, "Artifact", Value::Null));
    assert!(!is(P1, "Creature", Value::Null));
}

/// REQ-DSL-003. CR 113.1a. Objects with a certain ability, known by its id.
#[test]
fn req_dsl_003_objects_with_an_ability_id() {
    let test = json!({"pred":"HAS_ABILITY_ID","id":"test.aimed"});
    let (mut w, source) = main_phase();
    let [with, without] = [0, 1].map(|_| put(&mut w, P1, ZoneKind::Battlefield, "Creature"));
    let destroy = json!({"op":"DESTROY","objects":target()});
    set(&mut w, with, aimed(creatures(), destroy));
    assert!(holds(&w, source, with, &test) && !holds(&w, source, without, &test));
}

/// REQ-DSL-003. CR 601.2i. The spells cast since the beginning of the controller's last turn.
#[test]
fn req_dsl_003_spells_cast_since_the_last_turn() {
    let count = json!({"HISTORY":{"SPELLS_CAST_SINCE_YOUR_LAST_TURN":{
        "player":{"ref":"EACH_OPPONENT"},"where":creature()}}});
    let (mut w, source) = main_phase();
    set(&mut w, source, aimed(creatures(), gain(count.clone())));
    let [bear, rock] = ["Creature", "Artifact"].map(|kind| put(&mut w, P2, ZoneKind::Stack, kind));
    assert_eq!(value(&w, source, count.clone()), 0);
    w.record_late_cast(P2, bear);
    w.record_late_cast(P2, rock);
    w.record_late_cast(P1, source);
    assert_eq!(value(&w, source, count), 1);
}

/// REQ-DSL-003. CR 702.143a. The controller's turns since the source was foretold.
#[test]
fn req_dsl_003_turns_since_foretold() {
    let n = json!({"MEMORY":"source.turnsSinceForetold"});
    let (mut w, source) = main_phase();
    set(&mut w, source, aimed(creatures(), gain(n.clone())));
    assert_eq!(value(&w, source, n.clone()), 0);
    w.record_foretold(source);
    assert_eq!(value(&w, source, n.clone()), 0);
    for p in [P2, P1] {
        w.execute_one(GameEvent::TurnBegins { player: p }).unwrap();
    }
    assert_eq!(value(&w, source, n), 1);
}

/// REQ-LAYER-003. CR 702.16n. Protection from a card type that spares the Aura that gives it.
#[test]
fn req_layer_003_aura_protection_from_a_card_type() {
    let give = |kind: &str| {
        change(
            "6",
            json!({"ref":"ENCHANTED"}),
            json!({"op":"AURA_PROTECTION","cardType":kind}),
        )
    };
    let (mut w, _) = main_phase();
    let host = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let aura = put(&mut w, P1, ZoneKind::Battlefield, "Enchantment");
    face(&mut w, aura).subtypes = vec!["Aura".into()];
    let on = AttachTarget::Permanent(host);
    w.permanents.attach(aura, on).unwrap();
    set(&mut w, aura, give("Enchantment"));
    let view = InterpEnv::object(&w, host).unwrap();
    assert!(view.keywords.contains("PROTECTION"));
    assert!(w.attachment_rules_allow(aura, on));
    let other = put(&mut w, P1, ZoneKind::Battlefield, "Enchantment");
    face(&mut w, other).subtypes = vec!["Aura".into()];
    live(&mut w);
    assert!(!w.attachment_rules_allow(other, on));
}

/// REQ-EVENT-002. CR 603.2c, 508.5. One trigger for each player who is attacked.
#[test]
fn req_event_002_one_trigger_for_each_defending_player() {
    let trigger = |kind: &str| {
        json!([{"kind":"TRIGGERED","abilityId":"test.attack","trigger":{"mode":"EVENT",
            "event":{"kind":kind,"batch":"ONE_OR_MORE","batchBy":"DEFENDING_PLAYER",
                "subject":creatures()}},
            "effect":[{"op":"LOSE_LIFE","player":{"ref":"THAT_PLAYER"},"amount":{"LITERAL":1}}]}])
    };
    assert!(!refused("Enchantment", trigger("ATTACKS")));
    assert!(refused("Enchantment", trigger("BLOCKS")));
}

/// REQ-TURN-002. CR 508.1d. A requirement to attack one of some players, not their permanents.
#[test]
fn req_turn_002_required_to_attack_a_described_player() {
    let must = |life: i64| {
        rule(
            json!({"type":"RULE","kind":"ATTACK_REQUIREMENT","attackers":creatures(),
            "attackTarget":{"attackedPlayer":{"pred":"COMPARE","cmp":"GE",
                "lhs":{"PLAYER_ATTR":{"ref":"THAT_PLAYER","attr":"LIFE"}},
                "rhs":{"LITERAL":life}}}}),
        )
    };
    assert!(!refused("Enchantment", must(5)));
    let mut unread = must(5);
    unread[0]["effects"][0]["attackTarget"]["attackedPlayer"]["lhs"] = json!({"UNKNOWN":1});
    assert!(refused("Enchantment", unread));
    let (mut w, source) = main_phase();
    let bear = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    w.permanents.set_tapped(source, true).unwrap();
    w.play.turns.insert(P1, 99);
    set(&mut w, source, must(21));
    assert!(attacks(&w, &[]) && attacks(&w, &[bear]));
    set(&mut w, source, must(5));
    assert!(!attacks(&w, &[]) && attacks(&w, &[bear]));
}

/// REQ-DSL-005. CR 601.2c. A second target that the first blocked, or that shares one of two types.
#[test]
fn req_dsl_005_targets_related_to_the_earlier_one() {
    let slot = |previous: Value| {
        json!({"slot":1,"min":1,"max":1,"previous":previous,
            "selector":{"zones":["BATTLEFIELD"]}})
    };
    let shares = json!({"shares":"ARTIFACT_OR_CREATURE","different":true});
    let blocked = json!({"blockedByIt":true});
    let (mut w, _) = main_phase();
    let [a, b] = [P1, P2].map(|p| put(&mut w, p, ZoneKind::Battlefield, "Creature"));
    let land = put(&mut w, P1, ZoneKind::Battlefield, "Land");
    let pair = [a, b].map(|id| InterpEnv::object(&w, id).unwrap());
    let [attacker, blocker] = pair;
    w.play.block_pairs.push((attacker, blocker));
    let all = [a, b, land].map(ChoiceTarget::Object);
    let follows = |previous: &Value, first: ObjectId, second: ObjectId| {
        let slot: TargetSlotAST = serde_json::from_value(slot(previous.clone())).unwrap();
        assert_eq!(serde_json::to_value(&slot).unwrap()["previous"], *previous);
        let request = crate::choice::TargetSlot {
            min: 1,
            max: 1,
            legal: all.to_vec(),
            current: vec![],
            groups: w.target_partitions(&slot, &all),
            previous: slot.previous,
            distinct_groups: false,
            constraint: None,
        }
        .constrain();
        let [first, second] = [first, second].map(ChoiceTarget::Object);
        request.follows(Some(&[first]), &[second])
    };
    assert!(follows(&shares, a, b) && !follows(&shares, a, land) && !follows(&shares, a, a));
    assert!(follows(&blocked, b, a) && !follows(&blocked, a, b));
    for wrong in [
        json!({"blockedByIt":false}),
        json!({"blockedByIt":true,"different":true}),
    ] {
        assert!(serde_json::from_value::<TargetSlotAST>(slot(wrong)).is_err());
    }
}

/// REQ-DSL-015. CR 118.3, 205.3m. The creatures that pay have one creature type in common.
#[test]
fn req_dsl_015_cost_paid_by_creatures_of_one_type() {
    let ability = json!([{"kind":"ACTIVATED","abilityId":"test.act","cost":[{"cost":"SACRIFICE",
        "selector":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"},
        "count":{"LITERAL":2},"group":"SHARED_CREATURE_TYPE"}],
        "effect":[gain(json!({"LITERAL":1}))]}]);
    assert!(!refused("Artifact", ability.clone()));
    for (types, payable) in [(["Elf", "Elf"], true), (["Elf", "Goblin"], false)] {
        let (mut w, source) = main_phase();
        face(&mut w, source).subtypes = vec![];
        set(&mut w, source, ability.clone());
        for name in types {
            let id = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
            // The type of artifact that all of them have doesn't count.
            face(&mut w, id).card_types = vec!["Artifact".into(), "Creature".into()];
            face(&mut w, id).subtypes = vec![name.into(), "Equipment".into()];
        }
        live(&mut w);
        let wanted = crate::choice::ChoiceResponse::Activate {
            object: source,
            ability_id: "test.act".into(),
        };
        assert_eq!(
            w.priority_actions(P1).contains(&wanted),
            payable,
            "{types:?}"
        );
    }
}

/// REQ-DSL-010. CR 611.2a. The next combat phase can be that of the turn in progress.
#[test]
fn req_dsl_010_through_the_next_combat_phase() {
    let duration = |more: Value| {
        let mut d = json!({"kind":"UNTIL_END_OF_NEXT_TURN_OF","player":me()});
        for (key, value) in more.as_object().unwrap() {
            d[key] = value.clone();
        }
        json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":d,"effects":[
            {"type":"RULE","kind":"MAX_HAND_SIZE","set":2,"players":me()}]})
    };
    round_trip(&duration(json!({"endsWithCombat":true,"orThisTurn":true})));
    unreadable(duration(json!({"orThisTurn":true})));
    unreadable(duration(json!({"endsWithCombat":true,"orThisTurn":false})));
    let (mut w, _) = main_phase();
    assert!(w.combat_ahead(P1) && !w.combat_ahead(P2));
    w.begin_phase(Phase::Combat).unwrap();
    assert!(!w.combat_ahead(P1));
}

/// REQ-EVENT-001. CR 614.9, 611.2c. Damage to a group that is read again for each damage.
#[test]
fn req_event_001_damage_to_a_live_group_redirected() {
    let yours = json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[creature(),
        {"pred":"CONTROLLED_BY","player":me()}]});
    let step = json!({"op":"REDIRECT_DAMAGE","from":yours,"to":it(),
        "duration":{"kind":"UNTIL_END_OF_TURN"},"liveGroup":true});
    round_trip(&step);
    let (mut w, source) = main_phase();
    let shield = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    face(&mut w, shield).toughness = Some(ValueExpressionAST::Literal(9));
    live(&mut w);
    run_as(&mut w, &about(source, shield), step);
    // It has come later.
    let late = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let theirs = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    hit(&mut w, source, DamageTarget::Object(late), 1);
    hit(&mut w, source, DamageTarget::Object(theirs), 1);
    let marked = |id| w.events.markers().damage(id);
    assert_eq!((marked(shield), marked(late), marked(theirs)), (1, 0, 1));
}

/// REQ-DSL-014. CR 702.45a. Bushido with a number that an expression gives.
#[test]
fn req_dsl_014_bushido_with_an_expression() {
    let bushido = |params: Value| json!([{"kind":"KEYWORD","abilityId":"test.b","keyword":"BUSHIDO","params":params}]);
    let attackers = json!({"COUNT":{"zones":["BATTLEFIELD"],"pred":"ATTACKING"}});
    assert!(!refused("Creature", bushido(json!({"value":attackers}))));
    assert!(!refused("Creature", bushido(json!({"n":1}))));
    for wrong in [
        json!({}),
        json!({"n":1,"value":attackers}),
        json!({"value":"X"}),
    ] {
        assert!(refused("Creature", bushido(wrong)));
    }
}

/// REQ-DSL-015. CR 508.4. A creature on the battlefield starts to attack what others attack.
#[test]
fn req_dsl_015_creature_becomes_attacking() {
    let step = |more: Value| {
        let mut params = json!({"objects":{"ref":"SELF"}});
        for (key, value) in more.as_object().unwrap() {
            params[key] = value.clone();
        }
        native("native.combat.become_attacking", params)
    };
    let only = step(json!({"onlyAttacked":true}));
    let (mut w, source) = main_phase();
    let bear = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let at = |w: &World| w.permanents.attack_target(source);
    run(&mut w, source, step(json!({})));
    assert_eq!(at(&w), None, "outside combat");
    w.begin_phase(Phase::Combat).unwrap();
    run(&mut w, source, only.clone());
    assert_eq!(at(&w), None, "nothing is attacked");
    let mut free = w.clone();
    run(&mut free, source, step(json!({})));
    assert_eq!(at(&free), Some(AttackTarget::Player(P2)));
    attack(&mut w, bear, AttackTarget::Player(P2));
    run(&mut w, source, only);
    assert_eq!(at(&w), Some(AttackTarget::Player(P2)));
}

/// REQ-TURN-002. CR 510.1b. An unblocked attacker assigns its damage to a creature instead.
#[test]
fn req_turn_002_unblocked_attacker_assigns_to_a_creature() {
    let ability = rule(json!({"type":"RULE","kind":"DAMAGE_ASSIGNMENT",
        "assignment":"MAY_TO_CREATURE","objects":{"ref":"SELF"}}));
    assert!(!refused("Creature", ability.clone()));
    let (mut w, source) = main_phase();
    set(&mut w, source, ability);
    let theirs = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    w.begin_phase(Phase::Combat).unwrap();
    attack(&mut w, source, AttackTarget::Player(P2));
    let deal = |w: &World, aimed: bool| {
        let mut session = crate::choice::ChoiceSession::start(w.clone(), |w, c| {
            w.combat_step(crate::events::Step::CombatDamage, P1, c)
        })
        .unwrap();
        while let Some(q) = session.pending().cloned() {
            let objects = if aimed { vec![theirs] } else { vec![] };
            let answer = crate::choice::ChoiceResponse::SubmitObjectSelection { objects };
            session.submit(q.request_id, answer).unwrap();
        }
        let crate::choice::Status::Done { state, .. } = session.status() else {
            panic!("unfinished");
        };
        life(state, P2)
    };
    assert_eq!(deal(&w, true), 20);
    assert!(deal(&w, false) < 20);
}

/// REQ-CORE-007. CR 607.2d. Names chosen one after another are all kept.
#[test]
fn req_core_007_second_and_third_chosen_name() {
    let store = |key: &str| {
        native(
            "native.choice.store",
            json!({"choice":{"chooser":me(),"kind":"CARD_NAME"},"store":key}),
        )
    };
    let (mut w, source) = main_phase();
    let bear = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let named = |key: &str| json!({"pred":"HAS_NAME","value":{"textToken":key}});
    let own = face(&mut w, bear).name.clone();
    let test = named("chosenName3");
    assert!(serde_json::from_value::<PredicateAST>(test.clone()).is_ok());
    assert!(!holds(&w, source, bear, &test));
    // The names are those of the registered cards.
    let known = defs().remove(0);
    w.catalog = Arc::new([(known.card_def_id.clone(), known)].into());
    run(&mut w, source, store("chosenName3"));
    let kept = |w: &World| {
        let memory = w.memories.get(source).unwrap();
        memory.choice("chosenName3").is_some()
    };
    assert!(kept(&w));
    let name = crate::memory::ChoiceValue::CardName(own);
    let memory = w.memories.get_mut_or_default(source);
    memory.set_choice("chosenName3", name);
    assert!(holds(&w, source, bear, &test));
}

/// REQ-CAST-001. CR 115.1, 702.5a. A condition for the choice of what an Aura spell enchants.
#[test]
fn req_cast_001_condition_for_the_choice_of_an_aura() {
    let enchant = |also: Value| {
        json!([{"kind":"KEYWORD","abilityId":"test.e","keyword":"ENCHANT",
            "params":{"object":creatures(),"onlyAsChosen":also}}])
    };
    let (mut w, _) = main_phase();
    let aura = put(&mut w, P1, ZoneKind::Hand, "Enchantment");
    face(&mut w, aura).subtypes = vec!["Aura".into()];
    set(&mut w, aura, enchant(json!({"pred":"TAPPED"})));
    let slots = World::enchant_slots(face(&mut w, aura)).unwrap();
    let tapped = Some(serde_json::from_value(json!({"pred":"TAPPED"})).unwrap());
    assert_eq!(slots[0].only_as_chosen, tapped);
}

/// REQ-EVENT-001. CR 614.1c. Creatures of other players enter under the controller's control.
#[test]
fn req_event_001_entries_under_the_controllers_control() {
    let enter = |objects: Value| {
        lasting(json!({"type":"RULE","kind":"ZONE_RULE",
            "action":"ENTER_UNDER_YOUR_CONTROL","objects":objects}))
    };
    let theirs = json!({"op":"AND","conditions":[creature(),
        {"pred":"CONTROLLED_BY","player":{"ref":"EACH_OPPONENT"}}]});
    assert!(!refused("Sorcery", spell(json!([enter(theirs.clone())]))));
    assert!(refused("Sorcery", spell(json!([enter(creatures())]))));
    let (mut w, source) = main_phase();
    run(&mut w, source, enter(theirs));
    let id = put(&mut w, P2, ZoneKind::Hand, "Creature");
    let card = w.zones.object(id).unwrap().card;
    let mut ctx = super::environment::context(P2, id);
    ctx.bindings = about(source, id).bindings;
    let step = json!({"op":"MOVE","objects":it(),"toZone":"BATTLEFIELD"});
    run_as(&mut w, &ctx, step);
    let new = w.zones.object_of_card(card).unwrap();
    assert_eq!(w.live_controller(new), Some(P1));
}

/// REQ-ING-008. Members of the wrong kind are refused, and a condition works in a static ability.
#[test]
fn req_ing_008_malformed_shapes_of_combat_and_history() {
    let own = json!({"pred":"HAS_ABILITY_ID","id":"test.change"});
    let selected = json!({"pred":"CONTROLS","player":me(),
        "selector":{"zones":["BATTLEFIELD"],"pred":"HAD_ATTACHED","matches":creature()}});
    assert!(!refused("Creature", bonus_if(selected)));
    for wrong in [
        json!({"pred":"BLOCK_PAIR_THIS_TURN","role":"BLOCKED","thisCombat":false}),
        json!({"pred":"ATTACKED_BY"}),
        json!({"pred":"ATTACKED_BY","ref":"SELF","lastCombat":1}),
        json!({"pred":"WAS_ATTACHED_TO"}),
        json!({"pred":"HAD_ATTACHED"}),
        json!({"pred":"DAMAGED_THIS_GAME"}),
        json!({"pred":"DAMAGED_THIS_GAME","by":creature(),"combat":"yes"}),
        json!({"pred":"HAS_ABILITY_ID"}),
        json!({"pred":"HAS_ABILITY_ID","id":"a","other":1}),
    ] {
        assert!(
            serde_json::from_value::<PredicateAST>(wrong.clone()).is_err(),
            "{wrong}"
        );
    }
    let test: PredicateAST = serde_json::from_value(own.clone()).unwrap();
    assert_eq!(serde_json::to_value(test).unwrap(), own);
    unreadable(
        json!({"op":"REDIRECT_DAMAGE","from":me(),"to":{"ref":"SELF"},
        "duration":{"kind":"UNTIL_END_OF_TURN"},"liveGroup":false}),
    );
}
