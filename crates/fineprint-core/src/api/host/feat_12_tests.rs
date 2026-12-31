// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Questions about past events and events that nothing told of before: counters, crews, attacks,
//! damage, votes, scrying, mutations, losing players and goaded creatures (REQ-DSL-003,
//! REQ-EVENT-002). Synthetic cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::api::IRulesEngine;
use crate::effects::VoteChoice;
use crate::interp::{EvalContext, InterpEnv, Referent, eval_value};
use crate::permanent::AttachTarget;
use crate::resolve::{EntryKind, StackEntry};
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

/// A triggered ability on `event` that gains 1 life.
fn watcher(event: Value) -> Value {
    json!([{"kind":"TRIGGERED","abilityId":"test.watch","trigger":{"mode":"EVENT","event":event},
        "effect":[{"op":"GAIN_LIFE","player":me(),"amount":{"LITERAL":1}}]}])
}

/// How often the abilities trigger in what `f` does.
fn hears(w: &mut World, f: impl FnOnce(&mut World)) -> usize {
    let before = w.play.waiting.len();
    f(w);
    w.play.waiting.len() - before
}

fn bound(w: &World, var: &str) -> Option<EventField> {
    w.play.waiting.last()?.0.bindings.get(var).cloned()
}

fn value(w: &World, source: ObjectId, v: Value) -> i64 {
    let v: ValueExpressionAST = serde_json::from_value(v).unwrap();
    eval_value(w, &super::environment::context(P1, source), &v).unwrap()
}

/// The number of permanents that `test` holds for.
fn count(w: &World, source: ObjectId, mut test: Value) -> i64 {
    test["zones"] = json!(["BATTLEFIELD"]);
    value(w, source, json!({"COUNT":test}))
}

fn holds_for(w: &World, player: PlayerId, test: Value) -> bool {
    let test: PredicateAST = serde_json::from_value(test).unwrap();
    crate::interp::eval_predicate_player(w, &EvalContext::new(P1), &test, player).unwrap()
}

fn no_predicate(v: Value) {
    assert!(
        serde_json::from_value::<PredicateAST>(v.clone()).is_err(),
        "{v}"
    );
}

/// Gets +3/+3 as long as `condition` holds.
fn boost(condition: Value) -> Value {
    json!([{"kind":"STATIC","abilityId":"test.boost","condition":condition,
        "effects":[{"type":"CHAR","layer":"7c","affected":{"ref":"SELF"},
            "modification":{"op":"MODIFY_PT","power":3,"toughness":3}}]}])
}

fn put_counters(objects: Value, kind: &str, n: i64) -> Value {
    json!({"op":"PUT_COUNTERS","objects":objects,"kind":kind,"count":{"LITERAL":n}})
}

fn itself() -> Value {
    json!({"ref":"SELF"})
}

/// REQ-DSL-003, REQ-EVENT-002. CR 122.6, 608.2i. The counters put on an object this turn, also on
/// one that has left, and the first of them.
#[test]
fn req_dsl_003_counters_put_this_turn() {
    let (mut w, source) = main_phase();
    let test = json!({"pred":"COUNTERS_PUT_THIS_TURN","kind":"+1/+1","by":me()});
    let mut abilities = watcher(json!({"kind":"COUNTERS_PUT","subject":itself(),
        "filters":{"kind":"+1/+1","firstThisTurn":true}}));
    let own = json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[
        {"pred":"SAME_AS","ref":"SELF"}, test]});
    let some = json!({"pred":"COMPARE","cmp":"GE","lhs":{"COUNT":own},"rhs":{"LITERAL":1}});
    let more = boost(some)[0].clone();
    abilities.as_array_mut().unwrap().push(more);
    assert!(!refused("Creature", abilities.clone()));
    set(&mut w, source, abilities);
    let base = power(&w, source).unwrap();
    let step = |kind| put_counters(itself(), kind, 2);
    assert_eq!(hears(&mut w, |w| run(w, source, step("charge"))), 0);
    assert_eq!(count(&w, source, test.clone()), 0);
    assert_eq!(hears(&mut w, |w| run(w, source, step("+1/+1"))), 1);
    assert_eq!(count(&w, source, test.clone()), 1);
    assert_eq!(power(&w, source), Some(base + 5));
    assert_eq!(hears(&mut w, |w| run(w, source, step("+1/+1"))), 0);
    let total = |more: Value| json!({"HISTORY":{"COUNTERS_PUT_THIS_TURN":more}});
    assert_eq!(value(&w, source, total(json!({}))), 6);
    let foes = json!({"kind":"+1/+1","by":{"ref":"EACH_OPPONENT"}});
    assert_eq!(value(&w, source, total(foes)), 0);

    let other = put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
    run(&mut w, other, put_counters(itself(), "+1/+1", 1));
    run(&mut w, other, json!({"op":"DESTROY","objects":itself()}));
    let artifacts = json!({"where":{"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}}});
    assert_eq!(value(&w, source, total(artifacts)), 1);
    w.begin_turn(P2).unwrap();
    assert_eq!(value(&w, source, total(json!({}))), 0);

    no_predicate(json!({"pred":"COUNTERS_PUT_THIS_TURN","by":"CONTROLLER"}));
    let misplaced = watcher(json!({"kind":"DIES","filters":{"firstThisTurn":true}}));
    assert!(refused("Creature", misplaced));
}

/// REQ-EVENT-002, REQ-DSL-006. CR 603.2. One ability for either of two events.
#[test]
fn req_event_002_one_trigger_for_either_event() {
    let (mut w, source) = main_phase();
    let event = json!({"kind":"LIFE_GAINED","orKinds":["LIFE_LOST"],"subject":me()});
    let read: fineprint_dsl::ability::EventMatcher = serde_json::from_value(event.clone()).unwrap();
    assert_eq!(serde_json::to_value(read).unwrap(), event);
    assert!(!refused("Creature", watcher(event.clone())));
    set(&mut w, source, watcher(event));
    for (op, player, want) in [
        ("GAIN_LIFE", "CONTROLLER", 1),
        ("LOSE_LIFE", "CONTROLLER", 1),
        ("LOSE_LIFE", "EACH_OPPONENT", 0),
    ] {
        let step = json!({"op":op,"player":{"ref":player},"amount":{"LITERAL":1}});
        assert_eq!(hears(&mut w, |w| run(w, source, step)), want, "{op}");
    }
    for (kinds, filters) in [
        (json!(["DIES"]), None),
        (json!([]), None),
        (json!(["LIFE_GAINED"]), None),
        (
            json!(["LIFE_LOST"]),
            Some(json!({"firstGainThisTurn":true})),
        ),
    ] {
        let mut event = json!({"kind":"LIFE_GAINED","orKinds":kinds});
        if let Some(filters) = filters {
            event["filters"] = filters;
        }
        assert!(refused("Creature", watcher(event)));
    }
}

/// REQ-DSL-003. CR 725.1. The monarch as a player and as a property of a player.
#[test]
fn req_dsl_003_the_player_with_a_designation() {
    let (mut w, source) = main_phase();
    let monarch = json!({"ref":"DESIGNATED_PLAYER","kind":"monarch"});
    let step = json!({"op":"LOSE_LIFE","player":monarch,"amount":{"LITERAL":2}});
    round_trip(&step);
    let test = json!({"pred":"HAS_DESIGNATION","kind":"monarch"});
    run(&mut w, source, step.clone());
    assert!(!holds_for(&w, P2, test.clone()));
    crate::designations::become_monarch(&mut w, P2);
    run(&mut w, source, step);
    assert_eq!((life(&w, P1), life(&w, P2)), (20, 18));
    assert!(holds_for(&w, P2, test.clone()) && !holds_for(&w, P1, test));
    unreadable(
        json!({"op":"LOSE_LIFE","player":{"ref":"DESIGNATED_PLAYER","kind":"day"},
        "amount":{"LITERAL":2}}),
    );
}

/// REQ-EVENT-002. CR 701.38. After a vote: the opponents who voted alike, and the others.
#[test]
fn req_event_002_players_finished_voting() {
    let (mut w, source) = main_phase();
    let event = json!({"kind":"VOTED","subject":me(),
        "bind":{"sameVote":"$same","otherVote":"$other"}});
    assert!(!refused("Creature", watcher(event.clone())));
    set(&mut w, source, watcher(event));
    let mode = |name: &str| VoteChoice::Mode(name.into());
    let (none, foe) = (vec![], vec![P2]);
    for (vote, same, other) in [("a", &foe, &none), ("b", &none, &foe)] {
        let votes = [(P1, mode("a")), (P2, mode(vote))];
        assert_eq!(hears(&mut w, |w| w.detect_vote(&votes).unwrap()), 1);
        assert_eq!(bound(&w, "$same"), Some(EventField::Players(same.clone())));
        assert_eq!(
            bound(&w, "$other"),
            Some(EventField::Players(other.clone()))
        );
    }
    let vote = json!({"op":"VOTE","voters":{"players":"ALL_PLAYERS"},"store":"test.vote",
        "choice":{"chooser":me(),"kind":"OBJECTS","min":{"LITERAL":0},"max":{"LITERAL":1},
            "candidates":{"SELECTOR":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}}}});
    let mut open = w.clone();
    assert!(hears(&mut open, |w| run(w, source, vote.clone())) <= 1);
    let wrong = json!({"kind":"VOTED","subject":itself()});
    assert!(refused("Creature", watcher(wrong)));
}

/// REQ-EVENT-002. CR 701.50f, 702.140d. Connived, and how often a permanent has mutated.
#[test]
fn req_event_002_connived_and_number_of_mutations() {
    use crate::effects::{KeywordAction, StateHost};
    let (mut w, source) = main_phase();
    let mut abilities = watcher(json!({"kind":"CONNIVED",
        "subject":{"pred":"CONTROLLED_BY","player":me()},"bind":{"object":"$triggerSubject"}}));
    abilities[0]["effect"][0]["amount"] = json!({"MEMORY":"source.mutations"});
    assert!(!refused("Creature", abilities.clone()));
    set(&mut w, source, abilities);
    let connived = KeywordAction::Connived {
        object: source,
        controller: P1,
    };
    assert_eq!(
        hears(&mut w, |w| w.note_keyword_action(connived).unwrap()),
        1
    );
    let number = json!({"MEMORY":"source.mutations"});
    assert_eq!(value(&w, source, number.clone()), 0);
    for n in 1..=2 {
        w.note_keyword_action(KeywordAction::Mutated { object: source })
            .unwrap();
        assert_eq!(value(&w, source, number.clone()), n);
    }
    w.begin_turn(P2).unwrap();
    assert_eq!(value(&w, source, number), 2);
}

/// REQ-EVENT-002, REQ-DSL-003. CR 701.22, 701.25. How many cards were looked at, and how often a
/// player scried or surveilled this turn.
#[test]
fn req_event_002_scry_amount_and_history() {
    let (mut w, source) = main_phase();
    let mut abilities = watcher(json!({"kind":"SCRY","subject":me(),
        "bind":{"amount":"$eventAmount"}}));
    let looked = |action: Value| {
        let mut query = json!({"player":me()});
        if !action.is_null() {
            query["action"] = action;
        }
        json!({"HISTORY":{"SCRIED_OR_SURVEILLED_THIS_TURN":query}})
    };
    let once = json!({"pred":"COMPARE","cmp":"GE","lhs":looked(Value::Null),"rhs":{"LITERAL":1}});
    let more = boost(once)[0].clone();
    abilities.as_array_mut().unwrap().push(more);
    assert!(!refused("Creature", abilities.clone()));
    set(&mut w, source, abilities);
    let base = power(&w, source).unwrap();
    let key = "action.scry.looked";
    let two: Vec<Referent> = w.library(P1)[..2]
        .iter()
        .map(|id| Referent::Object(*id))
        .collect();
    let mut ctx = super::environment::context(P1, source);
    ctx.linked.insert(key.into(), two);
    let close = json!({"op":"PUT_ON_TOP_OR_BOTTOM","player":me(),
        "objects":{"zones":["LIBRARY"],"pred":"SAME_AS","ref":"REMEMBERED","key":key}});
    assert_eq!(hears(&mut w, |w| run_as(w, &ctx, close)), 1);
    assert_eq!(
        bound(&w, "$eventAmount"),
        Some(EventField::Value(FilterValue::Int(2)))
    );
    for (action, n) in [(Value::Null, 1), (json!("SCRY"), 1), (json!("SURVEIL"), 0)] {
        assert_eq!(value(&w, source, looked(action)), n);
    }
    assert_eq!(power(&w, source), Some(base + 3));
    assert!(serde_json::from_value::<ValueExpressionAST>(looked(json!("LOOK"))).is_err());
}

/// REQ-DSL-003. CR 508.1, 608.2i. Attacks of a player's last turn, for the creature and for the
/// player who was attacked.
#[test]
fn req_dsl_003_attacks_of_the_last_turn() {
    let (mut w, source) = main_phase();
    let other = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    let attacked = json!({"pred":"HAS_DESIGNATION","kind":"attackedLastTurn"});
    let abilities = boost(attacked.clone());
    assert!(!refused("Creature", abilities.clone()));
    set(&mut w, source, abilities);
    let base = power(&w, source).unwrap();
    let by = json!({"pred":"ATTACKED_LAST_TURN","defender":{"ref":"EACH_OPPONENT"}});
    w.play.attack_history.insert((source, P1, Some(P2)));
    assert!(!holds_for(&w, P1, by.clone()));
    w.begin_turn(P2).unwrap();
    for (player, id) in [(P2, other), (P1, source)] {
        assert_eq!(count(&w, source, attacked.clone()), 1, "{id:?}");
        assert!(holds_for(&w, P1, by.clone()) && !holds_for(&w, P2, by.clone()));
        assert_eq!(power(&w, source), Some(base + 3));
        w.begin_turn(if player == P2 { P1 } else { P2 }).unwrap();
    }
    // The turn that just ended was P1's, and nothing attacked in it.
    assert_eq!(count(&w, source, attacked), 0);
    assert!(!holds_for(&w, P1, by));
    no_predicate(json!({"pred":"ATTACKED_LAST_TURN"}));
}

/// REQ-DSL-003. CR 302.6. A permanent under the same control since the turn began, and the number
/// of lands played this turn.
#[test]
fn req_dsl_003_controlled_since_the_turn_began() {
    let (mut w, source) = main_phase();
    let test = json!({"pred":"CONTROLLED_SINCE_TURN_BEGAN"});
    let before = count(&w, source, test.clone());
    let new = put(&mut w, P1, ZoneKind::Hand, "Artifact");
    w.move_card(
        new,
        ZoneKind::Battlefield,
        Some(P1),
        crate::events::ZoneChangeCause::Other,
    )
    .unwrap();
    assert_eq!(count(&w, source, test.clone()), before);
    w.begin_turn(P2).unwrap();
    assert_eq!(count(&w, source, test), before + 1);
    let played = json!({"MEMORY":"controller.landsPlayed"});
    assert_eq!(value(&w, source, played.clone()), 0);
    w.play.lands.insert(P1, 2);
    assert_eq!(value(&w, source, played), 2);
    no_predicate(json!({"pred":"CONTROLLED_SINCE_TURN_BEGAN","player":me()}));
}

/// REQ-EVENT-002. CR 508.1f. Who tapped a permanent, and whether to declare it as an attacker.
#[test]
fn req_event_002_who_tapped_a_permanent() {
    let (mut w, source) = main_phase();
    let other = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    let step = json!({"op":"TAP_OR_UNTAP","action":"TAP",
        "objects":{"zones":["BATTLEFIELD"],"pred":"CONTROLLED_BY","player":{"ref":"EACH_OPPONENT"}}});
    for (filters, by_effect, to_attack) in [
        (
            json!({"byPlayer":{"pred":"SAME_AS","ref":"CONTROLLER"}}),
            1,
            0,
        ),
        (json!({"declaringAttack":false}), 1, 0),
        (json!({"declaringAttack":true}), 0, 1),
    ] {
        let mut w = w.clone();
        let event = json!({"kind":"TAPPED","filters":filters,
            "subject":{"pred":"CONTROLLED_BY","player":{"ref":"EACH_OPPONENT"}}});
        assert!(!refused("Creature", watcher(event.clone())));
        set(&mut w, source, watcher(event));
        let mut attack = w.clone();
        assert_eq!(hears(&mut w, |w| run(w, source, step.clone())), by_effect);
        let tap = |w: &mut World| crate::combat::AttackState::tap_creature(w, other).unwrap();
        assert_eq!(hears(&mut attack, tap), to_attack);
    }
    let wrong = watcher(json!({"kind":"UNTAPPED","filters":{"declaringAttack":false}}));
    assert!(refused("Creature", wrong));
}

/// REQ-DSL-003, REQ-EVENT-002. CR 702.122, 702.171. The creatures that crewed a permanent this
/// turn, and its first crew ability to resolve.
#[test]
fn req_dsl_003_creatures_that_crewed_this_turn() {
    let (mut w, source) = main_phase();
    let crew = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let event = json!({"kind":"RESOLVED","subject":itself(),
        "filters":{"keyword":"CREW","firstThisTurn":true}});
    let test = json!({"pred":"CREWED_THIS_TURN","ref":"SELF"});
    let mut abilities = watcher(event);
    let all = json!({"zones":["BATTLEFIELD"],"pred":"CREWED_THIS_TURN","ref":"SELF"});
    abilities[0]["effect"][0]["amount"] = json!({"COUNT":all});
    assert!(!refused("Creature", abilities.clone()));
    set(&mut w, source, abilities);
    assert_eq!(count(&w, source, test.clone()), 0);
    w.record_crew(source, &[crew]).unwrap();
    assert_eq!(count(&w, source, test.clone()), 1);
    assert_eq!(count(&w, crew, test.clone()), 0);
    for want in [1, 0] {
        let event = TriggerEvent::new(vec![EventKind::Resolved])
            .with_object(Some(source), Some(source))
            .with_player(P1)
            .with_field(
                "keyword",
                EventField::Value(FilterValue::Name("CREW".into())),
            );
        let event = w.first_crew(source, event);
        assert_eq!(hears(&mut w, |w| w.detect_events(&[event]).unwrap()), want);
    }
    w.begin_turn(P2).unwrap();
    assert_eq!(count(&w, source, test), 0);
    no_predicate(json!({"pred":"CREWED_THIS_TURN","ref":"CONTROLLER"}));
    let bare = watcher(json!({"kind":"RESOLVED","filters":{"firstThisTurn":true}}));
    assert!(refused("Creature", bare));
}

/// REQ-EVENT-002, REQ-DSL-003. CR 120.1, 603.10a, 608.2i. What the permanent that the source is
/// attached to has damaged dies, and what has dealt damage at all.
#[test]
fn req_event_002_damage_by_the_attached_permanent() {
    let (mut w, source) = main_phase();
    let host = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let prey = [(); 2].map(|()| put(&mut w, P2, ZoneKind::Battlefield, "Creature"));
    let event = |by: Value| {
        json!({"kind":"DIES","subject":{"pred":"IS_CREATURE"},
            "filters":{"damagedBySourceThisTurn":by}})
    };
    let mut abilities = watcher(event(json!("ATTACHED")));
    let dealt = json!({"pred":"HAS_DESIGNATION","kind":"dealtDamage"});
    let more = boost(json!({"op":"NOT","condition":dealt}))[0].clone();
    abilities.as_array_mut().unwrap().push(more);
    assert!(!refused("Creature", abilities.clone()));
    assert!(refused("Creature", watcher(event(json!("NOBODY")))));
    set(&mut w, source, abilities);
    w.permanents
        .attach(source, AttachTarget::Permanent(host))
        .unwrap();
    let mut ctx = super::environment::context(P1, host);
    ctx.bindings
        .insert("$prey".into(), vec![Referent::Object(prey[0])]);
    let marked = json!({"ref":"BOUND","var":"$prey"});
    let boosted = power(&w, source).unwrap();
    run_as(
        &mut w,
        &ctx,
        json!({"op":"DEAL_DAMAGE","source":itself(),"recipients":marked,"amount":{"LITERAL":1}}),
    );
    assert_eq!(count(&w, source, dealt.clone()), 1);
    let combat = json!({"pred":"HAS_DESIGNATION","kind":"dealtCombatDamage"});
    assert_eq!(count(&w, source, combat), 0);
    assert_eq!(power(&w, source), Some(boosted));
    let all = json!({"op":"DESTROY","objects":{"zones":["BATTLEFIELD"],
        "op":"AND","conditions":[{"pred":"IS_CREATURE"},
            {"op":"NOT","condition":{"pred":"SAME_AS","ref":"SELF"}}]}});
    // The host and both others die at once; one of them was damaged by the host.
    assert_eq!(hears(&mut w, |w| run(w, source, all)), 1);
    w.begin_turn(P2).unwrap();
    assert_eq!(count(&w, source, dealt), 0);
}

/// REQ-DSL-003. CR 120.1, 608.2i. Damage of other turns than this one.
#[test]
fn req_dsl_003_damage_of_earlier_turns() {
    let (mut w, source) = main_phase();
    let damage = |turns: Value| {
        let mut query = json!({"recipient":{"pred":"SAME_AS","ref":"CONTROLLER"}});
        if !turns.is_null() {
            query["turns"] = turns;
        }
        json!({"HISTORY":{"DAMAGE_THIS_TURN":query}})
    };
    let hit = json!({"op":"DEAL_DAMAGE","source":itself(),"recipients":me(),
        "amount":{"LITERAL":1}});
    let ask = |w: &World| {
        [
            Value::Null,
            json!("LAST_TURN"),
            json!("SINCE_YOUR_LAST_TURN"),
        ]
        .map(|turns| value(w, source, damage(turns)))
    };
    run(&mut w, source, hit.clone());
    assert_eq!(ask(&w), [1, 0, 1]);
    w.begin_turn(P2).unwrap();
    run(&mut w, source, hit.clone());
    run(&mut w, source, hit);
    assert_eq!(ask(&w), [2, 1, 2]);
    w.begin_turn(P1).unwrap();
    assert_eq!(ask(&w), [0, 2, 2]);
    assert!(serde_json::from_value::<ValueExpressionAST>(damage(json!("ALL"))).is_err());
}

/// REQ-DSL-003. CR 701.15b. Goaded by any player; a static ability can't ask for it.
#[test]
fn req_dsl_003_goaded_creatures() {
    let (mut w, source) = main_phase();
    let test = json!({"pred":"HAS_DESIGNATION","kind":"GOADED"});
    set(&mut w, source, json!([]));
    assert_eq!(count(&w, source, test.clone()), 0);
    run(&mut w, source, json!({"op":"GOAD","objects":itself()}));
    assert_eq!(count(&w, source, test.clone()), 1);
    let goaded = json!({"kind":"DIES","subject":test});
    assert!(!refused("Creature", watcher(goaded)));
    assert!(refused("Creature", boost(test)));
}

/// REQ-EVENT-002. CR 603.10f. A player loses the game.
#[test]
fn req_event_002_a_player_loses() {
    let (mut w, source) = main_phase();
    let event = |who: Value| json!({"kind":"PLAYER_LOST","subject":who,"bind":{"player":"$loser"}});
    let foe = event(json!({"ref":"EACH_OPPONENT"}));
    assert!(!refused("Creature", watcher(foe.clone())));
    assert!(refused("Creature", watcher(event(itself()))));
    set(&mut w, source, watcher(foe));
    w.game
        .player_mut(P2)
        .unwrap()
        .set_designation(LOST_THE_GAME, crate::state::DesignationValue::Flag);
    assert_eq!(hears(&mut w, |w| w.departures().unwrap()), 1);
    assert_eq!(bound(&w, "$loser"), Some(EventField::Player(P2)));
    assert_eq!(hears(&mut w, |w| w.departures().unwrap()), 0);
}

/// REQ-EVENT-002. CR 115.1. An object becomes a target for the first time in a turn, whoever
/// aims at it.
#[test]
fn req_event_002_first_time_a_target_this_turn() {
    let (mut w, source) = main_phase();
    let event = json!({"kind":"BECAME_TARGET","subject":itself(),"filters":{"firstThisTurn":true}});
    assert!(!refused("Creature", watcher(event.clone())));
    set(&mut w, source, watcher(event));
    for (player, want) in [(P2, 1), (P1, 0), (P2, 0)] {
        let aim = |w: &mut World| {
            w.targeted_set(player, source, [source].into()).unwrap();
        };
        assert_eq!(hears(&mut w, aim), want);
    }
    w.begin_turn(P2).unwrap();
    let aim = |w: &mut World| w.targeted_set(P1, source, [source].into()).unwrap();
    assert_eq!(hears(&mut w, aim), 1);
}

/// REQ-DSL-003. CR 608.2i. The greatest number of one opponent.
#[test]
fn req_dsl_003_history_for_each_opponent() {
    let (mut w, source) = main_phase();
    let entered = json!({"HISTORY":{"PERMANENTS_ENTERED_THIS_TURN":{"per":"OPPONENT"}}});
    let died = json!({"HISTORY":{"ZONE_CHANGES_THIS_TURN":{"from":"BATTLEFIELD","to":"GRAVEYARD",
        "per":"OPPONENT"}}});
    let mut abilities = watcher(json!({"kind":"DIES"}));
    abilities[0]["effect"][0]["amount"] = entered.clone();
    assert!(!refused("Creature", abilities.clone()));
    set(&mut w, source, abilities);
    let cards = [P1, P2, P2].map(|p| (p, put(&mut w, p, ZoneKind::Hand, "Artifact")));
    for (p, id) in cards {
        w.move_card(
            id,
            ZoneKind::Battlefield,
            Some(p),
            crate::events::ZoneChangeCause::Other,
        )
        .unwrap();
    }
    assert_eq!(value(&w, source, entered), 2);
    assert_eq!(value(&w, source, died.clone()), 0);
    let all = json!({"op":"DESTROY","objects":{"zones":["BATTLEFIELD"],
        "pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}}});
    run(&mut w, source, all);
    assert_eq!(value(&w, source, died), 2);
    let wrong = json!({"HISTORY":{"PERMANENTS_ENTERED_THIS_TURN":{"per":"PLAYER"}}});
    assert!(serde_json::from_value::<ValueExpressionAST>(wrong).is_err());
}

/// REQ-DSL-010. CR 113.9, 701.6a. The permanent whose ability is countered is destroyed.
#[test]
fn req_dsl_010_source_of_a_countered_ability() {
    let (mut w, source) = main_phase();
    let foe = put(&mut w, P2, ZoneKind::Battlefield, "Artifact");
    w.play.stack.push(StackEntry {
        id: ObjectId::new(901),
        controller: P2,
        owner: P2,
        source: Some(foe),
        kind: EntryKind::Activated,
        has_intervening_if: false,
        instructions: vec![],
        targets: vec![],
    });
    let step = json!({"op":"COUNTER_SPELL","abilities":"ONLY","rememberSources":"countered",
        "objects":{"zones":["STACK"],"pred":"CONTROLLED_BY","player":{"ref":"EACH_OPPONENT"}}});
    round_trip(&step);
    run(&mut w, source, step.clone());
    assert!(w.play.stack.is_empty() && w.zones.object(foe).is_some());
    let destroy = json!({"op":"DESTROY","objects":{"ref":"REMEMBERED","key":"countered"}});
    run(&mut w, source, destroy);
    assert!(w.zones.object(foe).is_none() && w.zones.object(source).is_some());
    let mut spells = step;
    spells.as_object_mut().unwrap().remove("abilities");
    unreadable(spells);
}
