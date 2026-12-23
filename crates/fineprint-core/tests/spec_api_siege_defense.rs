// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-SBA-001: a Siege with no defense left stays on the battlefield while an ability of it
//! has triggered but not left the stack (CR 704.5v, 310.7), in a live match.
#[path = "spec_api_board_support.rs"]
mod board;
use board::*;
use fineprint_core::choice::ChoiceResponse;
use fineprint_dsl::card::CardDefinitionDSL;
use serde_json::{Value, json};

fn siege(effect: Value) -> CardDefinitionDSL {
    let mut c = card(
        "test.siege",
        &["Battle"],
        None,
        vec![json!({"kind":"TRIGGERED","abilityId":"last",
            "trigger":{"mode":"EVENT","event":{"kind":"COUNTERS_REMOVED","subject":{"ref":"SELF"},
                "filters":{"kind":"defense","remaining":0}}},
            "effect":effect})],
    );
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

/// Removes the last defense counter. Returns the zone of the Siege while its trigger is on the
/// stack, the zone after everything resolved, and the life gained by the trigger.
fn run(effect: Value) -> (Vec<String>, Vec<String>, i64) {
    let lever = card(
        "test.lever",
        &["Artifact"],
        None,
        vec![act(
            "pull",
            free(),
            json!([{"op":"REMOVE_COUNTERS","objects":{"zones":["BATTLEFIELD"],
                "pred":"HAS_CARD_TYPE","value":{"name":"Battle"}},
                "kind":"defense","count":{"LITERAL":1}}]),
        )],
    );
    let mut g = Game::new(vec![siege(effect), lever]);
    g.cast("test.lever");
    g.cast("test.siege");
    assert_eq!(zones(&g), ["battlefield"]);
    let before = g.life();
    let req = pending(&g.e, g.s).unwrap();
    let pull = request_action(&req, "pull");
    respond(&mut g.e, g.s, req.chooser, req.request_id, pull).unwrap();
    let ability = g.view()["zones"]["stack"][0]["objectId"].clone();
    let mut during = None;
    for _ in 0..12 {
        let top = g.view()["zones"]["stack"][0]["objectId"].clone();
        if !top.is_null() && top != ability {
            during = Some(zones(&g));
            break;
        }
        let req = pending(&g.e, g.s).unwrap();
        let answer = scripted_answer(&req);
        respond(&mut g.e, g.s, req.chooser, req.request_id, answer).unwrap();
    }
    g.idle();
    let gained = g.life() - (before - 1);
    (
        during.expect("the trigger is on the stack"),
        zones(&g),
        gained,
    )
}

fn request_action(req: &fineprint_core::choice::PendingChoiceRequest, id: &str) -> ChoiceResponse {
    let fineprint_core::choice::ChoicePayload::PriorityAction { actions, .. } = &req.payload else {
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

/// REQ-SBA-001, CR 704.5v, 310.7: the trigger still finds the Siege and can exile it.
#[test]
fn req_sba_001_siege_waits_for_its_own_trigger() {
    let exile = json!([{"op":"MOVE","objects":{"ref":"SELF"},"toZone":"EXILE"}, gain()]);
    let (during, after, gained) = run(exile);
    assert_eq!(during, ["battlefield"]);
    assert_eq!(after, ["exile"]);
    assert_eq!(gained, 10);
}

/// REQ-SBA-001, CR 704.5v: once the ability has left the stack the Siege is put into the
/// graveyard.
#[test]
fn req_sba_001_siege_goes_after_its_trigger_resolved() {
    let (during, after, gained) = run(json!([gain()]));
    assert_eq!(during, ["battlefield"]);
    assert_eq!(after, ["graveyards"]);
    assert_eq!(gained, 10);
}
