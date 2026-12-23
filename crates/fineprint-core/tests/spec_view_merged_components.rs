// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Redaction of the components of a merged permanent (REQ-CORE-004, REQ-NET-001).
#[path = "spec_api_support.rs"]
mod support;
use fineprint_base::ids::PlayerId;
use fineprint_core::api::{IRulesEngine, MatchSessionId, RulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse, ChoiceType};
use fineprint_core::view::Viewer;
use fineprint_dsl::card::CardDefinitionDSL;
use serde_json::{Value, json};
use support::*;

const P1: PlayerId = PlayerId::new(1);
const P2: PlayerId = PlayerId::new(2);
const UNDER: &str = "test.under";
const OVER: &str = "test.over";
const ROOM: &str = include_str!("../../../tests/fixtures/cards/layouts/split_hall.json");

fn copy(base: &str, id: &str) -> CardDefinitionDSL {
    let mut d = def(base);
    for face in &mut d.faces {
        face.name = id.into();
    }
    d.card_def_id = id.into();
    d.seal().unwrap()
}

/// How player 1 merges `test.over` with the manifested `test.under`.
#[derive(Clone, Copy, PartialEq)]
enum Merge {
    No,
    Over,
    Under,
}

/// Player 1 manifests `test.under` and merges. Returns the session, stopped at priority, and
/// everything player 2 was told on the way.
fn run(under: &str, merge: Merge) -> (RulesEngine, MatchSessionId, String) {
    let mut script = vec![json!({"op":"MANIFEST","objects":{"zones":["HAND"],
        "pred":"HAS_SUPERTYPE","value":{"name":"Legendary"}}})];
    if merge != Merge::No {
        script.push(
            json!({"op":"MUTATE_MERGE","objects":{"zones":["HAND"],"pred":"IS_CREATURE"},
            "onto":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}}),
        );
    }
    let mut spell = copy(GREEN_2_2, "test.merge_instant");
    let f = &mut spell.faces[0];
    f.card_types = vec!["Instant".into()];
    f.subtypes.clear();
    f.power = None;
    f.toughness = None;
    f.mana_cost = Some(fineprint_dsl::mana::ManaCostDSL::parse("{0}").unwrap());
    f.abilities = vec![
        serde_json::from_value(json!({"kind":"SPELL","abilityId":"run","effect":script})).unwrap(),
    ];
    let spell = spell.seal().unwrap();
    let id = spell.card_def_id.clone();
    let mut below = copy(under, UNDER);
    for face in &mut below.faces {
        face.supertypes = vec!["Legendary".into()];
    }
    let mut e = RulesEngine::new();
    let report =
        e.register_card_definitions(vec![spell, below.seal().unwrap(), copy(RED_3_1, OVER)]);
    assert!(report.rejected.is_empty(), "{report:?}");
    let faults = e.get_card_support_report();
    assert!(faults.iter().all(|r| r.faults.is_empty()), "{faults:?}");
    let mut c = cfg();
    c.format.starting_hand_size = 6;
    c.format.deck.max_copies = 6;
    c.starting_player = Some(P1);
    c.decks = vec![deck(&[(&id, 4), (UNDER, 1), (OVER, 1)]), deck(&[(&id, 6)])];
    let s = start(&mut e, c, 78);
    let mut told = String::new();
    let mut cast = false;
    for _ in 0..80 {
        let q = pending(&e, s).unwrap();
        let v = e.get_omniscient_state(s).unwrap();
        if cast && v.zones.stack.is_empty() && q.choice_type == ChoiceType::PriorityAction {
            return (e, s, told);
        }
        let mut answer = scripted_answer(&q);
        if !cast
            && q.chooser == P1
            && let ChoicePayload::PriorityAction { actions, .. } = &q.payload
            && let Some(x) = actions
                .iter()
                .find(|a| matches!(a, ChoiceResponse::InitiateCast { .. }))
        {
            answer = x.clone();
            cast = true;
        } else if merge == Merge::Over && q.validate(&ChoiceResponse::Yes).is_ok() {
            answer = ChoiceResponse::Yes;
        }
        respond(&mut e, s, q.chooser, q.request_id, answer).unwrap();
        told += &json!(e.get_domain_events(s, Viewer::Player(P2)).unwrap()).to_string();
    }
    panic!("the spell never resolved");
}

fn permanent(e: &RulesEngine, s: MatchSessionId, viewer: Viewer) -> Value {
    let v = e.get_player_view(s, viewer).unwrap();
    assert_eq!(v.zones.battlefield.len(), 1);
    json!(v.zones.battlefield[0])
}

/// REQ-CORE-004, CR 708.5, CR 731.2a, CR 731.2e: covering a face-down permanent with a face-up
/// card identifies only that card, to everyone.
#[test]
fn req_core_004_view_hides_a_face_down_component_below_a_face_up_one() {
    for under in [GREEN_2_2, ROOM] {
        let (e, s, told) = run(under, Merge::Over);
        for viewer in [Viewer::Player(P1), Viewer::Player(P2), Viewer::Spectator] {
            let entry = permanent(&e, s, viewer);
            assert_eq!(entry["status"]["faceDown"], false, "{entry}");
            assert_eq!(entry["cardDefId"], OVER, "{entry}");
            assert_eq!(entry["evaluatedCharacteristics"]["name"], OVER, "{entry}");
            assert!(!entry.to_string().contains(UNDER), "{entry}");
        }
        assert!(!told.contains(UNDER), "{told}");
        let whole = json!(e.get_omniscient_state(s).unwrap().zones.battlefield[0]);
        let shown = permanent(&e, s, Viewer::Player(P2));
        for key in ["cardId", "cardDefId", "definitionHash", "supportStatus"] {
            assert!(!shown[key].is_null(), "{shown}");
            assert_eq!(shown[key], whole[key]);
        }
    }
}

/// REQ-CORE-004, CR 708.5, CR 731.2e: the permanent stays hidden from everyone but its
/// controller while its topmost component is face down.
#[test]
fn req_core_004_view_hides_a_permanent_with_a_face_down_top() {
    for merge in [Merge::No, Merge::Under] {
        let (e, s, told) = run(GREEN_2_2, merge);
        for viewer in [Viewer::Player(P2), Viewer::Spectator] {
            let entry = permanent(&e, s, viewer);
            assert_eq!(entry["status"]["faceDown"], true, "{entry}");
            for key in ["cardId", "cardDefId", "definitionHash", "supportStatus"] {
                assert!(entry[key].is_null(), "{entry}");
            }
        }
        assert_eq!(permanent(&e, s, Viewer::Player(P1))["cardDefId"], UNDER);
        assert!(!told.contains(UNDER), "{told}");
    }
}
