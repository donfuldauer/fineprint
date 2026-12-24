// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! A subgame ends into a parent spell whose next instruction can't be carried out (REQ-API-002,
//! REQ-CAST-002, REQ-NET-004, CR 730.5). The call that ends the subgame succeeds: the instruction
//! is left out with one public fault, and the parent match goes on.
//!
//! These calls failed before #412, and the tests showed that a failed call changes nothing. No
//! definition was found that still makes them fail. That property is now covered where a call still
//! fails late, by `Live::refused` in `spec_api_definition_error_answers.rs`: the refused answer
//! leaves the save, the state hash, the view, the events and the question as they were.
#[path = "spec_api_support.rs"]
mod support;
use fineprint_core::api::{IRulesEngine, MatchSessionId, RulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse, PendingChoiceRequest};
use fineprint_core::view::{EngineDomainEvent, Viewer};
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::json;
use support::*;

/// A match suspended in a subgame whose parent spell cannot finish: it names a
/// token that has no definition as soon as the subgame is over.
fn doomed_subgame() -> (RulesEngine, MatchSessionId) {
    let mut spell = def(GREEN_2_2);
    spell.card_def_id = "test.doomed_subgame".into();
    let f = &mut spell.faces[0];
    f.card_types = vec!["Instant".into()];
    f.power = None;
    f.toughness = None;
    f.mana_cost = Some(ManaCostDSL::parse("{0}").unwrap());
    f.abilities = vec![
        serde_json::from_value(json!({"kind":"SPELL","abilityId":"inner","effect":[
            {"op":"NATIVE_EFFECT","id":"native.subgame.start","version":1,"params":{}},
            {"op":"IF",
             "cond":{"pred":"COMPARE","cmp":"GE","lhs":{"COUNT":{"zones":["HAND"]}},
                "rhs":{"LITERAL":5}},
             "then":[{"op":"CREATE_TOKEN","count":{"LITERAL":1},"tokenDef":"test.missing"}]}
        ]}))
        .unwrap(),
    ];
    let mut e = RulesEngine::new();
    let r = e.register_card_definitions(vec![spell.seal().unwrap()]);
    assert!(r.rejected.is_empty(), "{r:?}");
    let mut c = cfg();
    c.format.format_id = "subgame".into();
    c.format.starting_hand_size = 7;
    c.format.deck.max_copies = 24;
    c.format.deck.max_main = Some(24);
    c.decks = vec![deck(&[("test.doomed_subgame", 12)]); 2];
    let id = start(&mut e, c, 7);
    // One cast only: the condition needs the rest of the hand.
    let mut done = false;
    for _ in 0..50 {
        let q = pending(&e, id).unwrap();
        if in_subgame(&q) {
            return (e, id);
        }
        let mut a = scripted_answer(&q);
        if !done
            && let ChoicePayload::PriorityAction { actions, .. } = &q.payload
            && let Some(cast) = actions
                .iter()
                .find(|a| matches!(a, ChoiceResponse::InitiateCast { .. }))
        {
            a = cast.clone();
            done = true;
        }
        respond(&mut e, id, q.chooser, q.request_id, a).unwrap();
    }
    panic!("no subgame started");
}

fn in_subgame(q: &PendingChoiceRequest) -> bool {
    q.reason.cr.starts_with("Subgame 1 ")
}

/// The kinds of the public faults of the last call; no viewer is told a detail.
fn faults(e: &RulesEngine, id: MatchSessionId) -> Vec<String> {
    let q = pending(e, id).unwrap();
    let seen = [Viewer::Player(q.chooser), Viewer::Spectator].map(|v| {
        let events = e.get_domain_events(id, v).unwrap();
        assert!(!json!(events).to_string().contains("test.missing"));
        let kinds = events.into_iter().filter_map(|e| match e {
            EngineDomainEvent::EngineFault { kind, details } => {
                assert_eq!(details, None);
                Some(kind)
            }
            _ => None,
        });
        kinds.collect::<Vec<_>>()
    });
    assert_eq!(seen[0], seen[1]);
    seen[0].clone()
}

/// The subgame is over, the parent spell has finished without a token and with one fault, and the
/// parent match goes on into later turns without another.
fn assert_parent_goes_on(e: &mut RulesEngine, id: MatchSessionId) {
    assert!(!in_subgame(&pending(e, id).unwrap()));
    assert_eq!(faults(e, id), ["DEFINITION_ERROR"]);
    let v = json!(e.get_omniscient_state(id).unwrap());
    assert_eq!(v["zones"]["battlefield"], json!([]));
    assert_eq!(v["zones"]["stack"], json!([]));
    let gone: usize = v["zones"]["graveyards"]
        .as_object()
        .unwrap()
        .values()
        .map(|g| g.as_array().unwrap().len())
        .sum();
    assert_eq!(gone, 1, "the spell has resolved");
    let turn = |e: &RulesEngine| {
        let v = json!(e.get_omniscient_state(id).unwrap());
        v["turnInfo"]["turnNumber"].as_u64().unwrap()
    };
    let end = turn(e) + 2;
    for _ in 0..200 {
        if turn(e) == end {
            return;
        }
        let q = pending(e, id).unwrap();
        respond(e, id, q.chooser, q.request_id, scripted_answer(&q)).unwrap();
        assert_eq!(faults(e, id), Vec::<String>::new());
    }
    panic!("the parent match does not go on");
}

/// REQ-API-002, REQ-CAST-002, REQ-NET-004, CR 730.5: the last answer of the subgame is accepted.
#[test]
fn req_api_002_the_answer_that_ends_the_subgame_succeeds() {
    let (mut e, id) = doomed_subgame();
    for _ in 0..300 {
        let q = pending(&e, id).unwrap();
        if !in_subgame(&q) {
            assert_parent_goes_on(&mut e, id);
            return;
        }
        respond(&mut e, id, q.chooser, q.request_id, scripted_answer(&q)).unwrap();
    }
    panic!("the subgame did not end");
}

/// REQ-API-002, REQ-CAST-002, REQ-NET-004, CR 104.3a, 730.5: so is a concession that ends the
/// subgame.
#[test]
fn req_api_002_the_concession_that_ends_the_subgame_succeeds() {
    let (mut e, id) = doomed_subgame();
    let q = pending(&e, id).unwrap();
    e.concede(id, q.chooser).unwrap();
    assert_parent_goes_on(&mut e, id);
}
