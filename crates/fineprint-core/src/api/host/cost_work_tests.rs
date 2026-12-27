// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! How much a payment looks at when a creature gives the others power (REQ-CAST-001,
//! REQ-CORE-006; CR 601.2h, 602.2b; docs/DECISIONS.md, "#448"). Counted in scratch boards, never
//! in time. Synthetic definitions only.
use super::host_tests::world;
use super::*;
use crate::api::test_support::{P1, defs};
use crate::casting::BOARDS;
use crate::choice::{ChoicePayload, ChoiceResponse, ChoiceSession, Status};
use serde_json::{Value, json};

/// Puts a permanent of player 1 with these abilities onto the battlefield: a creature with
/// `power`, or else an artifact.
fn put(w: &mut World, power: Option<i64>, abilities: Value) -> ObjectId {
    let card = w.game.issue_card_id().expect("card");
    let mut d = defs().remove(0);
    let face = &mut d.faces[0];
    let number = |n: i64| serde_json::from_value(json!({"LITERAL": n})).expect("number");
    (face.power, face.toughness) = (power.map(number), power.map(number));
    if power.is_none() {
        (face.card_types, face.subtypes) = (vec!["Artifact".into()], vec![]);
    }
    face.abilities = serde_json::from_value(abilities).expect("abilities");
    Arc::make_mut(&mut w.defs).insert(card, d);
    let to = MoveRequest::new(ZoneKind::Battlefield);
    let id = w.zones.create_object(&mut w.ids, card, P1, to);
    let id = id.expect("object");
    w.permanents.enter(id, P1, 0).expect("enters");
    let entered = crate::layers::StampReason::EntersZone;
    w.game.stamp_object(id, entered).expect("stamp");
    id
}

/// "Sacrifice `count` creatures", or creatures with power 3 or more.
fn sacrifice(count: i64, strong: bool) -> Value {
    let power = json!({"pred": "POWER", "cmp": "GE", "value": {"LITERAL": 3}});
    let mut conditions = vec![json!({"pred": "IS_CREATURE"})];
    conditions.extend(strong.then_some(power));
    json!({"cost": "SACRIFICE", "count": {"LITERAL": count},
        "selector": {"zones": ["BATTLEFIELD"], "op": "AND", "conditions": conditions}})
}

/// Pays `cost` for an ability with the default of every question, on a board with creatures of
/// these `powers` and one that gives the others +1/+1, entered before or after them. Returns how
/// many questions there were and how many scratch boards all of them took.
fn work(cost: &[Value], powers: &[i64], first: bool) -> (usize, u32) {
    let (mut w, _) = world(0, 0);
    let ability = json!([{"kind": "ACTIVATED", "abilityId": "go", "cost": cost, "effect": [
        {"op": "GAIN_LIFE", "player": {"ref": "CONTROLLER"}, "amount": {"LITERAL": 1}}]}]);
    let source = put(&mut w, None, ability);
    let others = json!({"zones": ["BATTLEFIELD"], "op": "AND", "conditions": [
        {"pred": "IS_CREATURE"},
        {"op": "NOT", "condition": {"pred": "SAME_AS", "ref": "SELF"}}]});
    let boost = json!([{"kind": "STATIC", "abilityId": "b", "effects": [{"type": "CHAR",
        "layer": "7c", "affected": others,
        "modification": {"op": "MODIFY_PT", "power": 1, "toughness": 1}}]}]);
    if first {
        put(&mut w, Some(2), boost.clone());
    }
    for power in powers {
        put(&mut w, Some(*power), json!([]));
    }
    if !first {
        put(&mut w, Some(2), boost);
    }
    w.game.set_active_player(Some(P1)).expect("player");
    w.game.set_turn_number(3);
    w.begin_turn(P1).expect("turn");
    w.begin_phase(Phase::PrecombatMain).expect("phase");
    w.play.rules = w.live_rules().expect("rules");
    let action = ChoiceResponse::Activate {
        object: source,
        ability_id: "go".into(),
    };
    assert!(w.priority_actions(P1).contains(&action), "offered");
    BOARDS.set(0);
    let run = move |w: &mut World, c: &mut ChoiceContext<'_>| w.take_action(P1, &action, c);
    let mut session = ChoiceSession::start(w, run).expect("starts");
    let mut questions = 0;
    while let Some(q) = session.pending().cloned() {
        let picks = matches!(q.payload, ChoicePayload::SelectObjectsFromZone { .. });
        questions += usize::from(picks);
        session
            .submit(q.request_id, q.default_on_timeout)
            .expect("accepted");
    }
    let boards = BOARDS.get();
    let Status::Done { state, .. } = session.status() else {
        panic!("{:?}", session.status());
    };
    assert_eq!(state.play.stack.len(), 1, "the ability was activated");
    (questions, boards)
}

/// REQ-CAST-001, REQ-CORE-006, CR 601.2h, 602.2b: a question doesn't look at every object on
/// scratch boards because one creature gives the others power.
#[test]
fn req_core_006_long_payment_with_a_booster_takes_few_scratch_boards() {
    let cost = [vec![sacrifice(1, false); 10], vec![sacrifice(1, true)]].concat();
    let powers: Vec<i64> = (1..30).map(|i| if i % 5 == 0 { 5 } else { 2 }).collect();
    for (first, most) in [(true, 100), (false, 800)] {
        let (questions, boards) = work(&cost, &powers, first);
        assert_eq!(questions, 11);
        assert!((1..=most).contains(&boards), "{first}: {boards}");
    }
}

/// REQ-CAST-001, REQ-CORE-006, CR 601.2h, 602.2b: once the booster is gone, no scratch board is
/// needed to see that no creature has power 3 any more.
#[test]
fn req_core_006_what_is_left_after_the_booster_takes_few_scratch_boards() {
    let cost = [sacrifice(2, false), sacrifice(2, false), sacrifice(1, true)];
    for (first, most) in [(true, 1000), (false, 400)] {
        let (questions, boards) = work(&cost, &[2; 9], first);
        assert_eq!(questions, 3);
        assert!((1..=most).contains(&boards), "{first}: {boards}");
    }
}
