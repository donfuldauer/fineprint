// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-DSL-010: an optional draw is no option for a player who can't draw (CR 121.3, 121.3a, 608.2d),
//! through the public API.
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
    card.card_def_id = "test.may_draw".into();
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

/// "When this enters, you may have `drawer` draw a card. If you do, you gain 3 life.", with a
/// "`players` can't draw cards" rule if given. Whether the choice was offered, and P1's life.
fn offered(drawer: &str, prohibited: Option<&str>) -> (bool, i64) {
    let you = json!({"ref":"CONTROLLER"});
    let mut abilities = vec![trig(
        "enter",
        json!({"kind":"ENTERS","subject":{"ref":"SELF"}}),
        json!([
        {"op":"MAY","player":you,"body":[
            {"op":"DRAW","player":{"ref":drawer},"count":{"LITERAL":1}},
            {"op":"GAIN_LIFE","player":you,"amount":{"LITERAL":3}}]}]),
    )];
    if let Some(players) = prohibited {
        abilities.push(json!({"abilityId":"rule","kind":"STATIC","effects":[
            {"type":"RULE","kind":"DRAW_RULE","action":"CANT_DRAW","players":{"ref":players}}]}));
    }
    let (mut e, s) = game(abilities);
    let mut asked = false;
    run(&mut e, s, |_| {
        asked = true;
        ChoiceResponse::Yes
    });
    (asked, life(&e, s))
}
#[test]
fn req_dsl_010_optional_draw_is_offered_and_pays_off() {
    assert_eq!(offered("CONTROLLER", None), (true, 23));
}
/// CR 121.3, 608.2d.
#[test]
fn req_dsl_010_optional_draw_is_not_offered_when_draws_are_prohibited() {
    assert_eq!(offered("CONTROLLER", Some("CONTROLLER")), (false, 20));
}
/// CR 121.3a: the player who would draw counts, not the one who chooses.
#[test]
fn req_dsl_010_optional_draw_tests_the_drawing_player() {
    assert_eq!(offered("EACH_OPPONENT", Some("EACH_OPPONENT")), (false, 20));
    assert_eq!(offered("EACH_OPPONENT", Some("CONTROLLER")), (true, 23));
}
