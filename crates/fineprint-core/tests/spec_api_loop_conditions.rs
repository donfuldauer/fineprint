// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-LOOP-001: an intervening "if" that reads remembered numbers can end a chain, so the chain is
//! not a mandatory loop (CR 104.4b, 603.4), through the public API.
#[path = "spec_api_support.rs"]
mod support;
use fineprint_base::ids::PlayerId;
use fineprint_core::api::{IRulesEngine, MatchSessionId, RulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse};
use fineprint_core::view::Viewer;
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Value, json};
use support::*;
const P1: PlayerId = PlayerId::new(1);
fn game(abilities: Vec<Value>) -> (RulesEngine, MatchSessionId) {
    let mut card = def(GREEN_2_2);
    card.card_def_id = "test.counted_chain".into();
    let f = &mut card.faces[0];
    f.card_types = vec!["Artifact".into()];
    f.subtypes.clear();
    f.power = None;
    f.toughness = None;
    f.mana_cost = Some(ManaCostDSL::parse("{0}").expect("cost"));
    f.abilities = abilities
        .into_iter()
        .map(|a| serde_json::from_value(a).expect("ability"))
        .collect();
    let card = card.seal().expect("seal");
    let mut config = cfg();
    config.starting_player = Some(P1);
    config.format.deck.max_copies = 6;
    config.decks = vec![deck(&[(&card.card_def_id, 6)]); 2];
    let mut e = RulesEngine::new();
    let report = e.register_card_definitions(vec![card]);
    assert!(report.rejected.is_empty(), "{report:?}");
    let s = start(&mut e, config, 78);
    (e, s)
}
fn life(e: &RulesEngine, s: MatchSessionId) -> i64 {
    json!(e.get_player_view(s, Viewer::Player(P1)).expect("view"))["players"][0]["life"]
        .as_i64()
        .expect("life")
}
fn trig(id: &str, event: Value, effect: Value) -> Value {
    json!({"kind":"TRIGGERED","abilityId":id,"functionsIn":["BATTLEFIELD"],
        "trigger":{"mode":"EVENT","event":event},"effect":effect})
}
/// Casts one copy and passes; `on_yes_no` answers a yes or no question. Ends when the stack empties.
fn run(
    e: &mut RulesEngine,
    s: MatchSessionId,
    mut on_yes_no: impl FnMut(&mut RulesEngine) -> ChoiceResponse,
) -> Option<String> {
    let mut cast = false;
    for _ in 0..300 {
        let req = pending(e, s).expect("decision");
        let view = e.get_player_view(s, Viewer::Player(P1)).expect("view");
        if cast
            && view.zones.stack.is_empty()
            && matches!(req.payload, ChoicePayload::PriorityAction { .. })
        {
            return None;
        }
        let mut answer = scripted_answer(&req);
        if req.validate(&ChoiceResponse::Yes).is_ok() {
            answer = on_yes_no(e);
        }
        if !cast
            && req.chooser == P1
            && let ChoicePayload::PriorityAction { actions, .. } = &req.payload
            && let Some(a) = actions
                .iter()
                .find(|a| matches!(a, ChoiceResponse::InitiateCast { .. }))
        {
            answer = a.clone();
            cast = true;
        }
        // The request may have been re-issued by a sandbox edit.
        let req = pending(e, s).expect("decision");
        let r = respond(e, s, req.chooser, req.request_id, answer).expect("legal");
        if let Some(o) = r.game_over {
            return Some(format!("{:?}", o.reason));
        }
    }
    panic!("no end")
}

/// "Life gained: lose 1" and "life lost, if `condition`: gain 1 and add `step` to n", with n
/// starting at `first` as this enters.
fn chain(first: i64, step: i64, condition: Value) -> (Option<String>, i64) {
    let you = json!({"ref":"CONTROLLER"});
    let gain = json!({"op":"GAIN_LIFE","player":you,"amount":{"LITERAL":1}});
    let mut back = trig(
        "back",
        json!({"kind":"LIFE_LOST","subject":{"players":"ALL_PLAYERS"}}),
        json!([
        gain, {"op":"REMEMBER","into":"MEMORY","key":"n","value":{"MATH":{"op":"ADD","lhs":{"MEMORY":"n"},"rhs":{"LITERAL":step}}}}]),
    );
    back["interveningIf"] = condition;
    let (mut e, s) = game(vec![
        trig(
            "enter",
            json!({"kind":"ENTERS","subject":{"ref":"SELF"}}),
            json!([
            {"op":"REMEMBER","into":"MEMORY","key":"n","value":{"LITERAL":first}}, gain]),
        ),
        trig(
            "forth",
            json!({"kind":"LIFE_GAINED","subject":{"players":"ALL_PLAYERS"}}),
            json!([{"op":"LOSE_LIFE","player":you,"amount":{"LITERAL":1}}]),
        ),
        back,
    ]);
    let over = run(&mut e, s, |_| ChoiceResponse::Yes);
    (over, life(&e, s))
}
fn compare(cmp: &str, limit: i64) -> Value {
    json!({"pred":"COMPARE","cmp":cmp,"lhs":{"MEMORY":"n"},"rhs":{"LITERAL":limit}})
}
/// The same chain, but "back" adds 1 to n and then gains 1 through `gate`, which nests the gain
/// in an instruction of the effect.
fn effect_chain(first: i64, gate: impl Fn(Value) -> Value) -> (Option<String>, i64) {
    let you = json!({"ref":"CONTROLLER"});
    let gain = json!({"op":"GAIN_LIFE","player":you,"amount":{"LITERAL":1}});
    let all = json!({"players":"ALL_PLAYERS"});
    let (mut e, s) = game(vec![
        trig(
            "enter",
            json!({"kind":"ENTERS","subject":{"ref":"SELF"}}),
            json!([
            {"op":"REMEMBER","into":"MEMORY","key":"n","value":{"LITERAL":first}}, gain]),
        ),
        trig(
            "forth",
            json!({"kind":"LIFE_GAINED","subject":all}),
            json!([{"op":"LOSE_LIFE","player":you,"amount":{"LITERAL":1}}]),
        ),
        trig(
            "back",
            json!({"kind":"LIFE_LOST","subject":all}),
            json!([
            {"op":"REMEMBER","into":"MEMORY","key":"n","value":{"MATH":{"op":"ADD","lhs":{"MEMORY":"n"},"rhs":{"LITERAL":1}}}},
            gate(gain)]),
        ),
    ]);
    let over = run(&mut e, s, |_| ChoiceResponse::Yes);
    (over, life(&e, s))
}
/// Control: the condition stops the chain before any position repeats.
#[test]
fn req_loop_001_short_chain_ends() {
    assert_eq!(chain(0, 1, compare("LT", 1)), (None, 20));
}
/// CR 104.4b, 603.4: counting up to the threshold, also inside a compound condition.
#[test]
fn req_loop_001_chain_counting_up_is_not_a_draw() {
    assert_eq!(chain(0, 1, compare("LT", 6)), (None, 20));
    let not = json!({"op":"NOT","condition":compare("GE", 3)});
    assert_eq!(chain(0, 1, not), (None, 20));
}
/// The same counting down, with the operands the other way round.
#[test]
fn req_loop_001_chain_counting_down_is_not_a_draw() {
    let left = json!({"pred":"COMPARE","cmp":"LT","lhs":{"LITERAL":0},"rhs":{"MEMORY":"n"}});
    assert_eq!(chain(6, -1, left), (None, 20));
}
/// CR 104.4b: a total that only grows does not hide an endless chain, whether the condition
/// reads it or not.
#[test]
fn req_loop_001_growing_total_does_not_hide_a_loop() {
    for condition in [
        compare("GE", 0),
        json!({"pred":"COMPARE","cmp":"GE","lhs":{"LITERAL":1},"rhs":{"LITERAL":0}}),
    ] {
        // It starts well above the threshold: the position repeats once that no longer matters.
        assert_eq!(chain(30, 1, condition).0.as_deref(), Some("Draw"));
    }
}
/// CR 104.4b, 608.2c: a condition inside the effect ends the chain, also in a nested body.
#[test]
fn req_loop_001_chain_ended_inside_the_effect_is_not_a_draw() {
    let when = |limit: i64| move |gain: Value| json!({"op":"IF","cond":compare("LT", limit),"then":[gain]});
    assert_eq!(effect_chain(0, when(1)), (None, 20));
    assert_eq!(effect_chain(0, when(6)), (None, 20));
    let nested = |gain: Value| json!({"op":"REPEAT","times":{"LITERAL":1},"body":[when(6)(gain)]});
    assert_eq!(effect_chain(0, nested), (None, 20));
    let otherwise = |gain: Value| {
        json!({"op":"IF","cond":{"pred":"COMPARE","cmp":"LT","lhs":{"LITERAL":1},"rhs":{"LITERAL":0}},
            "then":[gain],"else":[when(6)(gain.clone())]})
    };
    assert_eq!(effect_chain(0, otherwise), (None, 20));
}
/// CR 104.4b: a growing total read by such a condition does not hide an endless chain.
#[test]
fn req_loop_001_growing_total_inside_the_effect_does_not_hide_a_loop() {
    let gate = |gain: Value| json!({"op":"IF","cond":compare("GE", 0),"then":[gain]});
    assert_eq!(effect_chain(30, gate).0.as_deref(), Some("Draw"));
}
/// An "enter" trigger that runs `enter` and then gains 1, and a "forth" trigger that answers
/// every life gain with `forth` and then loses 1.
fn delayed_chain(enter: Vec<Value>, forth: Vec<Value>, back: Option<Value>) -> Vec<Value> {
    let you = json!({"ref":"CONTROLLER"});
    let mut enter = enter;
    enter.push(gain(1));
    let mut forth = forth;
    forth.push(json!({"op":"LOSE_LIFE","player":you,"amount":{"LITERAL":1}}));
    let mut abilities = vec![
        trig(
            "enter",
            json!({"kind":"ENTERS","subject":{"ref":"SELF"}}),
            json!(enter),
        ),
        trig(
            "forth",
            json!({"kind":"LIFE_GAINED","subject":{"players":"ALL_PLAYERS"}}),
            json!(forth),
        ),
    ];
    abilities.extend(back.map(|effect| {
        trig(
            "back",
            json!({"kind":"LIFE_LOST","subject":{"players":"ALL_PLAYERS"}}),
            effect,
        )
    }));
    abilities
}
fn gain(n: i64) -> Value {
    json!({"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":n}})
}
/// "The next time life is lost, `effect`" (no stated duration, CR 603.7b).
fn next_loss(effect: Value) -> Value {
    json!({"op":"CREATE_DELAYED_TRIGGER","oneShot":true,"effect":effect,
        "trigger":{"mode":"EVENT","event":{"kind":"LIFE_LOST","subject":{"players":"ALL_PLAYERS"}}}})
}
/// A delayed trigger that does not trigger during the chain.
fn at_end_step(one_shot: bool) -> Value {
    json!({"op":"CREATE_DELAYED_TRIGGER","oneShot":one_shot,"effect":[gain(1)],
        "trigger":{"mode":"PHASE_STEP","step":"END","whose":{"ref":"CONTROLLER"}}})
}
fn play(abilities: Vec<Value>) -> (Option<String>, i64) {
    let (mut e, s) = game(abilities);
    let over = run(&mut e, s, |_| ChoiceResponse::Yes);
    (over, life(&e, s))
}
/// REQ-LOOP-001, REQ-EVENT-002 (CR 104.4b, 603.7b): twelve one-shot delayed triggers, each
/// created by the one before it, are used up, so the chain ends by itself. The last one gains 5
/// where the others gain 1: the final life total shows that every link ran.
#[test]
fn req_loop_001_req_event_002_chain_of_delayed_triggers_is_not_a_draw() {
    let last = next_loss(json!([gain(5)]));
    let nested = (1..12).fold(last, |next, _| next_loss(json!([next, gain(1)])));
    assert_eq!(play(delayed_chain(vec![nested], vec![], None)), (None, 24));
}
/// REQ-LOOP-001, REQ-EVENT-002 (CR 104.4b, 603.7b): an endless chain that keeps registering a
/// delayed trigger that never triggers, with or without a stated duration, is still a draw.
#[test]
fn req_loop_001_req_event_002_registering_delayed_triggers_does_not_hide_a_loop() {
    for one_shot in [false, true] {
        // Eight a round, so the capped count is full after four rounds.
        let register = json!({"op":"REPEAT","times":{"LITERAL":8},"body":[at_end_step(one_shot)]});
        let back = json!([register, gain(1)]);
        let (over, _) = play(delayed_chain(vec![], vec![], Some(back)));
        assert_eq!(over.as_deref(), Some("Draw"), "one shot: {one_shot}");
    }
}
/// REQ-LOOP-001, REQ-EVENT-002 (CR 104.4b, 603.7b): an endless chain that passes through a new
/// one-shot delayed trigger each round is a draw: its registration number is not progress.
#[test]
fn req_loop_001_req_event_002_loop_through_new_delayed_triggers_is_a_draw() {
    let (over, _) = play(delayed_chain(
        vec![],
        vec![next_loss(json!([gain(1)]))],
        None,
    ));
    assert_eq!(over.as_deref(), Some("Draw"));
}
