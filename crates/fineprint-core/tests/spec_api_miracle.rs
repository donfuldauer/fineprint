// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! MIRACLE and other triggers that function in a hand (REQ-DSL-014, CR 702.94).

#[path = "spec_api_hand_support.rs"]
mod hand;

use fineprint_base::ids::PlayerId;
use fineprint_core::api::{ApiError, ForkOptions, IRulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse};
use fineprint_core::fork::UnknownCardPrior;
use fineprint_core::view::Viewer;
use hand::support::{cfg, deck, pending, respond, scripted_answer, start};
use hand::*;
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn miracle_card() -> fineprint_dsl::card::CardDefinitionDSL {
    let gain = json!([{"op": "GAIN_LIFE", "player": {"ref": "CONTROLLER"},
        "amount": {"LITERAL": 3}}]);
    let miracle = json!({"kind": "KEYWORD", "abilityId": "m", "keyword": "MIRACLE",
        "params": {"cost": {"cost": "PAY_MANA", "mana": "{0}"}}});
    let mut spell = sorcery("test.miracle", Value::Null, gain, &[miracle]);
    spell.faces[0].mana_cost = Some(fineprint_dsl::mana::ManaCostDSL::parse("{5}").unwrap());
    spell.seal().unwrap()
}
fn miracle_table() -> Table {
    Table::new(&[(miracle_card(), 10)], 2, 7)
}
fn second_hand(t: &Table, viewer: PlayerId) -> String {
    t.hand_view(viewer)["zones"]["hands"]["PLAYER_2"].to_string()
}

/// REQ-DSL-014, CR 702.94a. Only the first card drawn in a turn can be revealed, and only the
/// player who drew it is asked. The revealed card can be cast for its miracle cost.
#[test]
fn first_draw_of_the_turn_offers_miracle() {
    let mut t = miracle_table();
    assert!(t.asked.iter().all(|(_, cr, _)| cr != "CR 702.94a"));
    while t.request().reason.cr != "CR 702.94a" {
        t.step();
    }
    let q = t.request();
    assert_eq!(q.chooser, P2);
    assert!(q.hidden);
    assert_eq!(q.default_on_timeout, ChoiceResponse::No);
    t.answer(ChoiceResponse::Yes);
    assert!(second_hand(&t, P1).contains("test.miracle"));
    t.advance_to(2, "MAIN");
    assert_eq!(t.life(2), 23);
    assert_eq!(t.view()["players"][1]["handCount"], 3);
}

/// REQ-DSL-014, CR 702.94a. A declined reveal triggers nothing and shows nothing.
#[test]
fn declined_miracle_reveal_stays_hidden() {
    let mut t = miracle_table();
    t.accept = false;
    t.advance_to(2, "MAIN");
    let offers = t.asked.iter().filter(|(_, cr, _)| cr == "CR 702.94a");
    assert_eq!(offers.count(), 1);
    assert_eq!(t.life(2), 20);
    assert_eq!(t.view()["players"][1]["handCount"], 4);
    assert!(!second_hand(&t, P1).contains("test.miracle"));
}

/// REQ-DSL-014, CR 702.94a. The second card drawn in a turn is no miracle.
#[test]
fn second_draw_of_the_turn_offers_no_miracle() {
    let miracle = json!({"kind": "KEYWORD", "abilityId": "m", "keyword": "MIRACLE",
        "params": {"cost": {"cost": "PAY_MANA", "mana": "{0}"}}});
    let draw = json!([{"op": "DRAW", "player": {"ref": "CONTROLLER"}, "count": {"LITERAL": 2}}]);
    let mut t = Table::new(
        &[(sorcery("test.draw", Value::Null, draw, &[miracle]), 10)],
        2,
        9,
    );
    t.accept = false;
    t.act("test.draw", None);
    assert_eq!(t.count("hands", "test.draw"), 2);
    let offers = t.asked.iter().filter(|(_, cr, _)| cr == "CR 702.94a");
    assert_eq!(offers.count(), 1);
}

/// REQ-DSL-003, CR 113.6. A trigger that functions in a hand sees its own card being drawn,
/// but not the opening hands (CR 103.5).
#[test]
fn trigger_that_functions_in_hand_sees_the_draw() {
    let drawn = json!({"kind": "TRIGGERED", "abilityId": "drawn", "functionsIn": ["HAND"],
        "trigger": {"mode": "EVENT", "event": {"kind": "DRAWN", "subject": {"ref": "SELF"}}},
        "effect": [{"op": "GAIN_LIFE", "player": {"ref": "CONTROLLER"},
            "amount": {"LITERAL": 1}}]});
    let c = card("test.drawn", "Creature", &[], "{5}", json!([drawn]));
    let mut t = Table::new(&[(c, 10)], 2, 7);
    t.advance_to(2, "MAIN");
    assert_eq!((t.life(1), t.life(2)), (20, 21));
}

/// A match of two decks with miracle and other cards, at player 2's first draw of turn 2, and
/// everything player 1 was told on the way there and up to the main phase, with every reveal
/// declined. The flag tells whether player 2 drew a miracle card.
fn mixed_match(seed: u64) -> (bool, Vec<String>) {
    let mut e = fineprint_core::api::RulesEngine::new();
    let pad = card("test.pad", "Creature", &[], "{5}", json!([]));
    let report = e.register_card_definitions(vec![miracle_card(), pad]);
    assert!(report.rejected.is_empty(), "{report:?}");
    let mut config = cfg();
    config.format.banlist_ref = None;
    config.format.deck.min_main = 1;
    config.format.deck.max_copies = 100;
    config.format.deck.max_main = Some(100);
    config.format.starting_hand_size = 3;
    config.starting_player = Some(P1);
    config.decks = vec![deck(&[("test.miracle", 5), ("test.pad", 5)]); 2];
    let id = start(&mut e, config, seed);
    let (mut asked, mut drew, mut told) = (0, false, vec![]);
    for _ in 0..100 {
        let q = pending(&e, id).unwrap();
        let view = json!(e.get_player_view(id, Viewer::Player(P1)).unwrap());
        let info = &view["turnInfo"];
        if info["turnNumber"] == 2 {
            told.push(
                json!([
                    view["stateVersion"],
                    info["step"],
                    info["phase"],
                    view["zones"]["hands"]["PLAYER_2"],
                    e.get_domain_events(id, Viewer::Player(P1)).unwrap()
                ])
                .to_string(),
            );
            if info["phase"].as_str().unwrap().contains("MAIN") {
                assert_eq!(asked, 1, "seed {seed}");
                return (drew, told);
            }
        }
        let mut answer = scripted_answer(&q);
        if q.reason.cr == "CR 702.94a" {
            asked += 1;
            assert!(q.hidden);
            drew = q.validate(&ChoiceResponse::Yes).is_ok();
            assert_eq!(format!("{q:?}").contains("test.miracle"), drew);
            if !drew {
                // Only No is a legal answer for a card without the ability.
                let refused = respond(&mut e, id, q.chooser, q.request_id, ChoiceResponse::Yes);
                assert!(
                    matches!(refused, Err(ApiError::IllegalResponse(_))),
                    "{refused:?}"
                );
            }
            answer = ChoiceResponse::No;
        }
        respond(&mut e, id, q.chooser, q.request_id, answer).unwrap();
    }
    panic!("turn 2 not reached")
}

/// REQ-CORE-004, CR 702.94a. Whether the question is asked does not depend on the hidden card,
/// so an opponent cannot tell a declined miracle from any other card.
#[test]
fn req_core_004_declined_reveal_does_not_tell_what_was_drawn() {
    let runs: Vec<_> = (1..9).map(mixed_match).collect();
    assert!(runs.iter().any(|r| r.0) && runs.iter().any(|r| !r.0));
    assert!(runs.iter().all(|r| r.1 == runs[0].1), "{runs:#?}");
}

fn forks(t: &mut Table, viewer: PlayerId, prior: &[(&str, u32)]) {
    let list: BTreeMap<_, _> = prior.iter().map(|&(k, n)| (k.to_owned(), n)).collect();
    let other = if viewer == P1 { P2 } else { P1 };
    for salt in 0..16 {
        let options = ForkOptions {
            determinize_for: Some(viewer),
            fork_salt: Some(salt),
            unknown_card_prior: UnknownCardPrior {
                lists: BTreeMap::from([(other, list.clone())]),
            },
        };
        let child = t.engine.fork_match(t.session, options).unwrap();
        let (real, fork) = (t.request(), pending(&t.engine, child).unwrap());
        assert_eq!(fork.chooser, real.chooser);
        assert_eq!(fork.reason, real.reason);
        respond(
            &mut t.engine,
            child,
            fork.chooser,
            fork.request_id,
            ChoiceResponse::No,
        )
        .unwrap();
    }
}

/// REQ-API-004, CR 702.94a. A fork for the opponent stops at the same question, whatever card
/// the sample gives the player who drew, even if the prior has no miracle card.
#[test]
fn req_api_004_fork_at_the_hidden_reveal_question() {
    let pad = card("test.pad", "Creature", &[], "{5}", json!([]));
    let mut t = Table::new(&[(miracle_card(), 4), (pad, 6)], 2, 7);
    while t.request().reason.cr != "CR 702.94a" {
        t.step();
    }
    assert_eq!(t.request().chooser, P2);
    forks(&mut t, P1, &[("test.miracle", 4), ("test.pad", 6)]);
    forks(&mut t, P1, &[("test.pad", 10)]);
}

/// REQ-API-004, CR 702.94a. A card already revealed is public, so a fork later in the same
/// resolution keeps the reveal and its trigger.
#[test]
fn req_api_004_fork_keeps_an_accepted_reveal() {
    let gain = json!({"op": "GAIN_LIFE", "player": {"ref": "CONTROLLER"},
        "amount": {"LITERAL": 1}});
    let draw = json!([
        {"op": "DRAW", "player": {"ref": "CONTROLLER"}, "count": {"LITERAL": 1}},
        {"op": "CHOOSE_MODE", "chooser": {"ref": "CONTROLLER"}, "min": 1, "max": 1, "modes": [
            {"id": "a", "effect": [gain]}, {"id": "b", "effect": [gain]}]}]);
    let miracle = json!({"kind": "KEYWORD", "abilityId": "m", "keyword": "MIRACLE",
        "params": {"cost": {"cost": "PAY_MANA", "mana": "{0}"}}});
    let draw = sorcery("test.draw", Value::Null, draw, &[miracle]);
    let mut t = Table::new(&[(draw, 10)], 2, 7);
    t.begin("test.draw", None);
    while t.request().reason.cr != "CR 702.94a" {
        t.step();
    }
    t.answer(ChoiceResponse::Yes);
    let q = t.request();
    assert_eq!(q.chooser, P1, "{q:?}");
    assert!(
        matches!(q.payload, ChoicePayload::ChooseModes { .. }),
        "{q:?}"
    );
    let options = ForkOptions {
        determinize_for: Some(P2),
        fork_salt: Some(1),
        unknown_card_prior: UnknownCardPrior {
            lists: BTreeMap::from([(P1, BTreeMap::from([("test.draw".to_owned(), 10)]))]),
        },
    };
    let child = t.engine.fork_match(t.session, options).unwrap();
    for id in [t.session, child] {
        t.session = id;
        t.answer(ChoiceResponse::SelectModes { modes: vec![0] });
        for _ in 0..12 {
            t.step();
        }
        // One from the spell and one from the card cast for its miracle cost.
        assert_eq!(t.life(1), 22);
    }
}
