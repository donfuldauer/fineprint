// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-API-002: a departure that lets a match continue reports the events it executes
//! (CR 800.4a, CR 104.3a).

#[path = "spec_api_hand_support.rs"]
mod hand;
use hand::*;
use serde_json::{Value, json};

use fineprint_base::ids::PlayerId;
use fineprint_core::api::{IRulesEngine, RulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse};
use fineprint_core::events::Outcome;
use fineprint_core::view::Viewer;
use fineprint_core::zones::ZoneId;
use support::*;

fn run(casts: &[(u64, &str)]) -> (RulesEngine, fineprint_core::api::MatchSessionId) {
    let jail = card(
        "test.jail",
        "Artifact",
        &[],
        "{0}",
        json!([{
        "kind":"TRIGGERED","abilityId":"jail",
        "trigger":{"mode":"EVENT","event":{"kind":"ENTERS","subject":{"ref":"SELF"}}},
        "effect":[{"op":"EXILE_UNTIL","objects":of_type("Enchantment"),
            "duration":{"kind":"WHILE_SOURCE_ON_BATTLEFIELD"}}]}]),
    );
    let relic = card("test.relic", "Enchantment", &[], "{0}", json!([]));
    let mut e = RulesEngine::new();
    assert!(
        e.register_card_definitions(vec![jail, relic])
            .rejected
            .is_empty()
    );
    let mut f = fineprint_core::format::preset("multiplayer").unwrap();
    f.banlist_ref = None;
    f.deck.max_copies = 60;
    let decks = ["test.relic", "test.jail", "test.relic"].map(|n| deck(&[(n, 60)]));
    let mut c = config_with(f, decks.to_vec());
    c.starting_player = Some(PlayerId::new(3));
    let id = start(&mut e, c, 7);
    let mut casts = casts.iter().peekable();
    for _ in 0..400 {
        let q = pending(&e, id).unwrap();
        let mut answer = scripted_answer(&q);
        let v: Value = json!(e.get_player_view(id, Viewer::Spectator).unwrap());
        if let ChoicePayload::PriorityAction { actions, .. } = &q.payload
            && v["zones"]["stack"] == json!([])
        {
            let Some(&&(seat, _)) = casts.peek() else {
                break;
            };
            if q.chooser == PlayerId::new(seat)
                && let Some(a) = actions
                    .iter()
                    .find(|a| matches!(a, ChoiceResponse::InitiateCast { .. }))
            {
                answer = a.clone();
                casts.next();
            }
        }
        respond(&mut e, id, q.chooser, q.request_id, answer).unwrap();
    }
    assert!(casts.next().is_none());
    (e, id)
}

/// REQ-API-002 (CR 610.3): the exiled card's return is executed by the concession and is in
/// its events.
#[test]
fn concession_reports_the_return_it_executes() {
    let (mut e, id) = run(&[(3, "test.relic"), (2, "test.jail")]);
    let has = |e: &RulesEngine| {
        let v: Value = json!(e.get_player_view(id, Viewer::Spectator).unwrap());
        v["zones"]["battlefield"]
            .as_array()
            .unwrap()
            .iter()
            .any(|o| o["cardDefId"] == "test.relic")
    };
    assert!(!has(&e));
    let r = e.concede(id, PlayerId::new(2)).unwrap();
    assert!(has(&e), "control: the relic is back");
    assert!(
        r.events
            .iter()
            .any(|x| matches!(x.outcome, Outcome::ZoneChange(m)
            if m.from == ZoneId::Exile && m.to == ZoneId::Battlefield)),
        "return missing from StepResult.events: {:?}",
        r.events
    );
}

/// REQ-API-002 (CR 117.4, CR 800.4a): every other seat has passed, so the game moves on, and the
/// events it executes on the way are reported.
#[test]
fn concession_reports_steps_the_rerun_executes() {
    // Player 3 starts, so player 2 is the last to pass.
    let (mut e, id) = run(&[]);
    let mut moved = false;
    for _ in 0..40 {
        let q = pending(&e, id).unwrap();
        if q.chooser == PlayerId::new(2)
            && matches!(q.payload, ChoicePayload::PriorityAction { .. })
        {
            let before =
                json!(e.get_player_view(id, Viewer::Spectator).unwrap())["turnInfo"].clone();
            let r = e.concede(id, PlayerId::new(2)).unwrap();
            let after =
                json!(e.get_player_view(id, Viewer::Spectator).unwrap())["turnInfo"].clone();
            moved = before["phase"] != after["phase"] || before["step"] != after["step"];
            if moved {
                assert!(
                    !r.events.is_empty(),
                    "the game advanced but no executed event is reported"
                );
            }
            break;
        }
        respond(&mut e, id, q.chooser, q.request_id, scripted_answer(&q)).unwrap();
    }
    assert!(moved, "scenario did not advance");
}
