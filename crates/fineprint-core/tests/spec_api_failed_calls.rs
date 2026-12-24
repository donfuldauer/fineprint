// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! A call that returns an error after the engine began to advance changes nothing
//! (REQ-API-002; the failing resume follows a subgame, CR 730.5).
#[path = "spec_api_support.rs"]
mod support;
use fineprint_core::api::{ApiError, IRulesEngine, MatchSessionId, RulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse, PendingChoiceRequest};
use fineprint_core::view::Viewer;
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::json;
use support::*;

/// A match suspended in a subgame whose parent spell cannot finish: it names a
/// token that has no definition as soon as the subgame is over (an error of the definition, not a
/// work limit: docs/DECISIONS.md #409).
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

/// Everything a host can observe of the match.
fn observed(e: &RulesEngine, id: MatchSessionId) -> impl PartialEq + std::fmt::Debug + use<> {
    (
        pending(e, id),
        bytes(e, id),
        json!(e.get_player_view(id, Viewer::Spectator).unwrap()),
        json!(e.get_domain_events(id, Viewer::Spectator).unwrap()),
    )
}

/// REQ-API-002: the last answer of the subgame is refused as a whole, repeatedly.
#[test]
fn req_api_002_failed_submit_keeps_the_pending_request() {
    let (mut e, id) = doomed_subgame();
    for _ in 0..300 {
        let before = observed(&e, id);
        let q = pending(&e, id).unwrap();
        assert!(in_subgame(&q));
        let a = scripted_answer(&q);
        if let Err(error) = respond(&mut e, id, q.chooser, q.request_id, a.clone()) {
            assert!(matches!(error, ApiError::Internal(_)), "{error:?}");
            assert_eq!(observed(&e, id), before);
            let again = respond(&mut e, id, q.chooser, q.request_id, a);
            assert_eq!(again.unwrap_err(), error);
            assert_eq!(observed(&e, id), before);
            return;
        }
    }
    panic!("the subgame did not end");
}

/// REQ-API-002 (CR 104.3a): the same for a concession that ends the subgame, after which the
/// subgame can still go on.
#[test]
fn req_api_002_failed_concession_keeps_the_subgame() {
    let (mut e, id) = doomed_subgame();
    let before = observed(&e, id);
    let q = pending(&e, id).unwrap();
    let error = e.concede(id, q.chooser).unwrap_err();
    assert!(matches!(error, ApiError::Internal(_)), "{error:?}");
    assert_eq!(observed(&e, id), before);
    respond(&mut e, id, q.chooser, q.request_id, scripted_answer(&q)).unwrap();
    assert!(in_subgame(&pending(&e, id).unwrap()));
}
