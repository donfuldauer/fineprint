// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Forks, saves and edits at the mulligans of a restarted game, and at the ordinary questions of
//! a match (REQ-API-004, REQ-API-003, REQ-CORE-001; CR 728.1, 728.4, 103.5, 514.1).
#[path = "spec_api_fork_inside_resolution_support.rs"]
mod inside;

use fineprint_core::api::{IRulesEngine, MatchSessionId, RulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse as R, ChoiceType};
use inside::hand::support::{bytes, cfg, deck, scripted_answer, start};
use inside::hand::{P1, P2, Table, card, sorcery};
use inside::*;
use serde_json::{Value, json};
use std::collections::BTreeSet;

// ---- A restart (CR 728.1, 728.4) ----

const RESTART: &str = "test.restart";

/// The match at mulligan question `at` of the restarted game. Player 1 mulligans once, so that
/// questions 0, 1 and 2 are a first hand, the opponent's hand and a second hand.
fn restarting(at: usize) -> Table {
    let effect = json!([native("restart_game", json!({})), gain(3)]);
    let cards = [
        (sorcery(RESTART, Value::Null, effect, &[]), 8),
        (sorcery("test.idle", Value::Null, json!([gain(1)]), &[]), 4),
    ];
    let mut t = Table::seeded(&cards, 2, 4, 3);
    t.begin(RESTART, None);
    let mut seen = 0;
    for _ in 0..12 {
        let q = t.request();
        if q.choice_type == ChoiceType::MulliganDecision {
            if seen == at {
                return t;
            }
            seen += 1;
        }
        let a = if q.chooser == P1 && q.validate(&R::TakeMulligan).is_ok() && seen == 1 {
            R::TakeMulligan
        } else {
            scripted_answer(&q)
        };
        t.answer(a);
    }
    panic!("mulligan question {at} is not asked");
}

/// Plays `s` to the first ordinary priority question: the new game has begun, and the restart
/// finished exactly once.
fn reaches_the_new_game(t: &mut Table, s: MatchSessionId, what: &str) {
    let own = std::mem::replace(&mut t.session, s);
    for _ in 0..12 {
        let q = t.request();
        if q.choice_type == ChoiceType::PriorityAction {
            let v = t.view();
            assert_eq!(t.stack_len(), 0, "{what}: the restart is over");
            assert_eq!(v["turnInfo"]["turnNumber"], 1, "{what}");
            assert_eq!(v["turnInfo"]["step"], "UPKEEP", "{what}");
            assert_eq!(v["turnInfo"]["activePlayerId"], "PLAYER_1", "{what}");
            assert_eq!(t.life(1), 23, "{what}: the rest of the effect ran once");
            t.advance_to(2, "MAIN");
            t.session = own;
            return;
        }
        t.answer(scripted_answer(&q));
    }
    panic!("{what}: no priority");
}

/// REQ-API-003 (CR 728.1, 103.5): an edit goes on with the restart or is refused, and never
/// damages the match.
#[test]
fn req_api_003_edit_at_a_mulligan_of_a_restart() {
    for at in 0..3 {
        for sba in [true, false] {
            let what = format!("question {at} sba={sba}");
            let mut t = restarting(at);
            let s = t.session;
            let before = state(&t, s);
            let q = t.request();
            let done = edit(&mut t, s, sba);
            let now = t.request();
            assert_eq!(now.payload, q.payload, "{what}: {done:?}");
            assert_eq!(now.chooser, q.chooser, "{what}");
            if done.is_err() {
                assert_eq!(state(&t, s), before, "{what}: refused");
            }
            reaches_the_new_game(&mut t, s, &what);
        }
    }
}

/// REQ-API-004, REQ-CORE-001 (CR 728.1, 103.5): so does a copy.
#[test]
fn req_api_004_copies_at_a_mulligan_of_a_restart() {
    let prior = [(RESTART, 60), ("test.idle", 60)];
    for at in 0..3 {
        let mut t = restarting(at);
        let s = t.session;
        let (before, q) = (bytes(&t.engine, s), t.request());
        let determinized = |viewer| fineprint_core::api::ForkOptions {
            determinize_for: Some(viewer),
            fork_salt: Some(1),
            unknown_card_prior: fineprint_core::fork::UnknownCardPrior {
                lists: [P1, P2]
                    .into_iter()
                    .filter(|p| *p != viewer)
                    .map(|p| (p, prior.map(|(k, n)| (k.to_owned(), n)).into()))
                    .collect(),
            },
        };
        let copies = [
            ("fork", t.engine.fork_match(s, Default::default())),
            ("fork for 1", t.engine.fork_match(s, determinized(P1))),
            ("fork for 2", t.engine.fork_match(s, determinized(P2))),
            ("restored", t.engine.deserialize_state(&before)),
        ];
        assert_eq!(bytes(&t.engine, s), before, "question {at}");
        for (way, copy) in copies {
            let what = format!("question {at} {way}");
            let copy = match copy {
                Ok(copy) => copy,
                Err(e) => {
                    assert!(!format!("{e:?}").contains("test."), "{what}: {e:?}");
                    continue;
                }
            };
            let now = question(&t, copy);
            assert_eq!(now.chooser, q.chooser, "{what}");
            assert_eq!(now.choice_type, q.choice_type, "{what}");
            assert_eq!(now.reason, q.reason, "{what}");
            // An edit of the copy is accepted or refused like one of the match.
            let unedited = state(&t, copy);
            if edit(&mut t, copy, true).is_err() {
                assert_eq!(state(&t, copy), unedited, "{what}");
            }
            reaches_the_new_game(&mut t, copy, &what);
        }
        reaches_the_new_game(&mut t, s, &format!("question {at} original"));
    }
}

// ---- Ordinary questions ----

const ONLY: &str = "test.runner";

/// Both decks hold one hasty creature only, so every sample of the hidden cards is alike.
fn ordinary() -> Table {
    let haste = json!([{"kind": "KEYWORD", "abilityId": "h", "keyword": "HASTE"}]);
    let only = card(ONLY, "Creature", &[], "{0}", haste);
    let mut engine = RulesEngine::new();
    let r = engine.register_card_definitions(vec![only]);
    assert!(r.rejected.is_empty(), "{r:?}");
    let mut config = cfg();
    config.format.deck.max_copies = 100;
    config.format.deck.max_main = Some(100);
    config.format.starting_hand_size = 8;
    config.starting_player = Some(P1);
    config.decks = vec![deck(&[(ONLY, 14)]); 2];
    let session = start(&mut engine, config, 7);
    Table {
        engine,
        session,
        asked: vec![],
        accept: true,
    }
}

/// Casts one creature in each own main phase, attacks with everything as player 1, and blocks once.
fn active_answer(t: &Table) -> R {
    let q = t.request();
    let view = t.view();
    match &q.payload {
        ChoicePayload::PriorityAction { actions, .. }
            if t.stack_len() == 0 && view["turnInfo"]["phase"] == "PRECOMBAT_MAIN" =>
        {
            let controller = format!("PLAYER_{}", q.chooser.get());
            let have = view["zones"]["battlefield"].as_array().unwrap().iter();
            let have = have.filter(|o| o["controllerId"] == controller).count() as u64;
            let turn = view["turnInfo"]["turnNumber"].as_u64().unwrap();
            let cast = actions.iter().find(|a| matches!(a, R::InitiateCast { .. }));
            match cast {
                Some(a) if have < turn.div_ceil(2) => a.clone(),
                _ => R::PassPriority,
            }
        }
        ChoicePayload::DeclareAttackers { attackers, .. } if q.chooser == P1 => {
            R::SubmitAttackers {
                attacks: attackers.iter().map(|(a, to)| (*a, to[0])).collect(),
            }
        }
        ChoicePayload::DeclareBlockers { blockers } => R::SubmitBlockers {
            blocks: blockers
                .iter()
                .take(1)
                .map(|(b, of, _)| (*b, vec![of[0]]))
                .collect(),
        },
        _ => scripted_answer(&q),
    }
}

/// What a question shows about the match, without the hidden cards.
fn summary(t: &Table) -> (Asked, Value, Value, usize) {
    let v = t.view();
    let life: Vec<_> = (1..=2).map(|p| t.life(p)).collect();
    let board = v["zones"]["battlefield"].as_array().unwrap().len();
    let s = t.session;
    (asked(t, s), v["turnInfo"].clone(), json!(life), board)
}

/// The next `most` questions, up to turn 4.
fn questions(t: &mut Table, s: MatchSessionId, most: usize) -> Vec<(Asked, Value, Value, usize)> {
    let own = std::mem::replace(&mut t.session, s);
    let mut out = vec![];
    while out.len() < most {
        out.push(summary(t));
        if t.view()["turnInfo"]["turnNumber"] == 4 {
            break;
        }
        let a = active_answer(t);
        t.answer(a);
    }
    t.session = own;
    out
}

/// REQ-API-004, REQ-API-003, REQ-CORE-001 (CR 103.5, 117.3, 508.1, 509.1, 514.1): a copy or an
/// edit at each question of three turns goes on like the untouched match.
#[test]
fn req_api_004_ordinary_questions_are_unchanged() {
    let mut whole = ordinary();
    let s = whole.session;
    let reference = questions(&mut whole, s, 200);
    assert_eq!(reference.last().unwrap().1["turnNumber"], 4);
    let kinds: BTreeSet<_> = reference.iter().map(|q| format!("{:?}", q.0.1)).collect();
    for kind in [
        "MulliganDecision",
        "PriorityAction",
        "DeclareAttackers",
        "DeclareBlockers",
    ] {
        assert!(kinds.contains(kind), "{kind} is not asked: {kinds:?}");
    }
    assert!(reference.iter().any(|q| q.0.2 == "CR 514.1"));
    let mut t = ordinary();
    // Every kind of question, the first time it is asked.
    let mut seen: Vec<String> = vec![];
    for (i, now) in reference.iter().enumerate().take(reference.len() - 1) {
        assert_eq!(&summary(&t), now, "question {i}");
        let key = format!("{:?} {} {}", now.0.1, now.0.2, t.stack_len());
        if !seen.contains(&key) {
            seen.push(key);
            for way in [
                Way::Fork,
                Way::Determinized(P1, 1),
                Way::Determinized(P2, 1),
                Way::Restored,
                Way::ForkEdited(true),
                Way::ForkEdited(false),
            ] {
                let s = way.apply(&mut t, &[(ONLY, 60)]);
                let mut rest = questions(&mut t, s, 25);
                if way.edits() {
                    // Later losses count from the edited total.
                    let lost = now.2[1].as_i64().unwrap() - EDITED_LIFE;
                    for q in &mut rest {
                        q.2[1] = json!(q.2[1].as_i64().unwrap() + lost);
                    }
                }
                assert_eq!(
                    rest,
                    reference[i..(i + 25).min(reference.len())],
                    "question {i} {way:?}: {now:?}"
                );
            }
        }
        let a = active_answer(&t);
        t.answer(a);
    }
}
