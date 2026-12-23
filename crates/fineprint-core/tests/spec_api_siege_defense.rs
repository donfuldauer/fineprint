// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-SBA-001: a Siege with no defense left stays on the battlefield while an ability of it
//! has triggered but not left the stack (CR 704.5v, 310.7), in a live match. The Siege here prints
//! a "last counter" ability of its own, which triggers together with the intrinsic one (CR
//! 310.12b); the printed ability is watched alone after the abilities of the Siege were removed
//! and that one given back.
#[path = "spec_api_board_support.rs"]
mod board;
use board::*;
use fineprint_core::choice::{ChoicePayload, ChoiceResponse, PendingChoiceRequest};
use fineprint_dsl::card::CardDefinitionDSL;
use serde_json::{Value, json};

/// "When the last defense counter is removed from this permanent, ..."
fn last_counter(effect: Value) -> Value {
    json!({"kind":"TRIGGERED","abilityId":"last",
        "trigger":{"mode":"EVENT","event":{"kind":"COUNTERS_REMOVED","subject":{"ref":"SELF"},
            "filters":{"kind":"defense","remaining":0}}},
        "effect":effect})
}

/// A single-faced Siege with defense 1 that prints [`last_counter`].
fn siege(effect: Value) -> CardDefinitionDSL {
    let mut c = card("test.siege", &["Battle"], None, vec![last_counter(effect)]);
    c.faces[0].subtypes = vec!["Siege".into()];
    c.faces[0].defense = Some(1);
    c.seal().unwrap()
}

/// The zones other than the stack holding the Siege card.
fn zones(g: &Game) -> Vec<String> {
    let mut all = g.view()["zones"].as_object().unwrap().clone();
    all.remove("stack");
    all.retain(|_, cards| cards.to_string().contains("\"test.siege\""));
    all.keys().cloned().collect()
}

fn battles() -> Value {
    json!({"zones":["BATTLEFIELD"],"pred":"HAS_CARD_TYPE","value":{"name":"Battle"}})
}
/// "Until end of turn, `modification`" on battles, in layer 6.
fn change(modification: Value) -> Value {
    json!([{"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},"effects":[
        {"type":"CHAR","layer":"6","affected":battles(),"modification":modification}]}])
}

/// The Siege and a lever that removes its last counter ("pull"), removes the abilities of battles
/// ("mute") and gives battles the printed ability again ("grant").
fn game(effect: &Value) -> Game {
    let pull = json!([{"op":"REMOVE_COUNTERS","objects":battles(),"kind":"defense",
        "count":{"LITERAL":1}}]);
    let mute = change(json!({"op":"REMOVE_ALL_ABILITIES"}));
    let grant = change(json!({"op":"ADD_ABILITY","ability":last_counter(effect.clone())}));
    let lever = card(
        "test.lever",
        &["Artifact"],
        None,
        vec![
            act("pull", free(), pull),
            act("mute", free(), mute),
            act("grant", free(), grant),
        ],
    );
    let mut g = Game::new(vec![siege(effect.clone()), lever]);
    g.cast("test.lever");
    g.cast("test.siege");
    assert_eq!(zones(&g), ["battlefield"]);
    g
}

/// Activates "pull" and passes until it has resolved and its triggers are on the stack. Two
/// triggers are put there with the printed one on top if `printed_on_top` (CR 603.3b: their
/// controller orders them; the first one goes on first).
fn pull(g: &mut Game, printed_on_top: bool) {
    let action = request_action(&pending(&g.e, g.s).unwrap(), "pull");
    answer(g, action);
    let own = stack(g)[0].clone();
    for _ in 0..12 {
        let req = pending(&g.e, g.s).unwrap();
        if let ChoicePayload::OrderSimultaneousTriggers { triggers } = &req.payload {
            assert_eq!(req.chooser, P1);
            assert_eq!(triggers.len(), 2, "printed and intrinsic: {triggers:?}");
            let printed = triggers.iter().position(|t| t.ends_with("ability last"));
            let printed = printed.unwrap_or_else(|| panic!("{triggers:?}")) as u32;
            let order = if printed_on_top {
                vec![1 - printed, printed]
            } else {
                vec![printed, 1 - printed]
            };
            answer(g, ChoiceResponse::OrderTriggers { order });
        } else if stack(g).contains(&own) {
            answer(g, scripted_answer(&req));
        } else {
            return;
        }
    }
    panic!("\"pull\" does not resolve");
}

/// Resolves the top object of the stack. Returns the life gained by it.
fn resolve_one(g: &mut Game) -> i64 {
    let (life, left) = (g.life(), stack(g).len() - 1);
    while stack(g).len() > left {
        let req = pending(&g.e, g.s).unwrap();
        answer(g, scripted_answer(&req));
    }
    g.life() - life
}

/// Defeats a Siege whose only ability is the printed one: every ability, the intrinsic one
/// included, was removed and the printed one given back (CR 613.1f, in timestamp order). Returns
/// the zone of the Siege while its trigger is on the stack, the zone after everything resolved,
/// and the life gained by the trigger.
fn run(effect: &Value) -> (Vec<String>, Vec<String>, i64) {
    let mut g = game(effect);
    g.activate("mute");
    g.activate("grant");
    pull(&mut g, true);
    assert_eq!(stack(&g).len(), 1, "only the printed ability triggers");
    let during = zones(&g);
    let gained = resolve_one(&mut g);
    let after = zones(&g);
    g.idle();
    assert_eq!(zones(&g), after);
    (during, after, gained)
}

fn stack(g: &Game) -> Vec<Value> {
    let v = g.view();
    let all = v["zones"]["stack"].as_array().unwrap().iter();
    all.map(|o| o["objectId"].clone()).collect()
}

fn answer(g: &mut Game, response: ChoiceResponse) {
    let req = pending(&g.e, g.s).unwrap();
    respond(&mut g.e, g.s, req.chooser, req.request_id, response).unwrap();
}

fn request_action(req: &PendingChoiceRequest, id: &str) -> ChoiceResponse {
    let ChoicePayload::PriorityAction { actions, .. } = &req.payload else {
        panic!("{req:?}")
    };
    actions
        .iter()
        .find(|a| matches!(a, ChoiceResponse::Activate { ability_id, .. } if ability_id == id))
        .unwrap()
        .clone()
}

fn gain() -> Value {
    json!({"op":"GAIN_LIFE","player":you(),"amount":{"LITERAL":10}})
}
fn exile() -> Value {
    json!([{"op":"MOVE","objects":{"ref":"SELF"},"toZone":"EXILE"}, gain()])
}

/// REQ-SBA-001, CR 704.5v, 310.7: the trigger still finds the Siege and can exile it. The
/// intrinsic ability was removed, so the printed one alone does it.
#[test]
fn req_sba_001_siege_waits_for_its_own_trigger() {
    let (during, after, gained) = run(&exile());
    assert_eq!(during, ["battlefield"]);
    assert_eq!(after, ["exile"]);
    assert_eq!(gained, 10);
}

/// REQ-SBA-001, CR 310.12b, 603.3b, 704.5v: the printed and the intrinsic ability trigger
/// together, and the Siege stays while they are on the stack. The first one to resolve exiles it
/// in either order; the other one still resolves and moves nothing. A single-faced card is not
/// cast.
#[test]
fn req_sba_001_printed_and_intrinsic_triggers_in_both_orders() {
    for printed_on_top in [true, false] {
        let mut g = game(&exile());
        pull(&mut g, printed_on_top);
        assert_eq!(stack(&g).len(), 2);
        assert_eq!(zones(&g), ["battlefield"], "both are on the stack");
        let first = resolve_one(&mut g);
        assert_eq!(first, if printed_on_top { 10 } else { 0 });
        assert_eq!(zones(&g), ["exile"], "printed on top: {printed_on_top}");
        assert_eq!(first + resolve_one(&mut g), 10);
        assert_eq!(zones(&g), ["exile"], "printed on top: {printed_on_top}");
        g.idle();
        assert_eq!(zones(&g), ["exile"], "printed on top: {printed_on_top}");
    }
}

/// REQ-SBA-001, CR 704.5v: once the ability has left the stack the Siege is put into the
/// graveyard. The intrinsic ability, which would exile it, was removed.
#[test]
fn req_sba_001_siege_goes_after_its_trigger_resolved() {
    let (during, after, gained) = run(&json!([gain()]));
    assert_eq!(during, ["battlefield"]);
    assert_eq!(after, ["graveyards"]);
    assert_eq!(gained, 10);
}

/// REQ-SBA-001, CR 704.5v, 310.12b: a printed ability that moves nothing resolves first: the
/// Siege still waits for its intrinsic ability, which exiles it.
#[test]
fn req_sba_001_siege_waits_for_the_last_of_its_triggers() {
    let mut g = game(&json!([gain()]));
    pull(&mut g, true);
    assert_eq!(resolve_one(&mut g), 10);
    assert_eq!(zones(&g), ["battlefield"], "one ability is left");
    assert_eq!(resolve_one(&mut g), 0);
    assert_eq!(zones(&g), ["exile"]);
}
