// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! MIRACLE and other triggers that function in a hand (REQ-DSL-014, CR 702.94).

#[path = "spec_api_hand_support.rs"]
mod hand;

use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_core::api::{ApiError, ForkOptions, IRulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse};
use fineprint_core::events::{Phase, Step};
use fineprint_core::fork::UnknownCardPrior;
use fineprint_core::sandbox::SandboxCommand;
use fineprint_core::view::Viewer;
use fineprint_dsl::card::CardDefinitionDSL;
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

// ---------------------------------------------------------------------------------------------
// How long a card stays revealed in a hand (CR 701.20a). Player 2 has the card on turn 2.

const SHOWN: &str = "test.shown";
const OTHER: &str = "test.other";

/// "Each player puts the cards in their hand that match `cards` into their library."
fn hide(id: &str, kind: &str, cards: Value) -> CardDefinitionDSL {
    let mut cards = cards;
    cards["zones"] = json!(["HAND"]);
    let run = json!({"kind": "SPELL", "abilityId": "run",
        "effect": [{"op": "MOVE", "objects": cards, "toZone": "LIBRARY"}]});
    card(id, kind, &[], "{0}", json!([run]))
}
fn typed(name: &str) -> Value {
    json!({"pred": "HAS_CARD_TYPE", "value": {"name": name}})
}
fn subtyped(name: &str) -> Value {
    json!({"pred": "HAS_SUBTYPE", "value": {"name": name}})
}
fn free() -> Value {
    json!({"cost": "PAY_MANA", "mana": "{0}"})
}
fn keyword(id: &str) -> Value {
    let ability = json!({"kind": "ACTIVATED", "abilityId": "f", "cost": [free()],
        "effect": [{"op": "GAIN_LIFE", "player": {"ref": "CONTROLLER"},
            "amount": {"LITERAL": 3}}]});
    let params = match id {
        "FORECAST" => json!({"ability": ability}),
        _ => json!({"cost": free()}),
    };
    json!({"kind": "KEYWORD", "abilityId": "k", "keyword": id, "params": params})
}
/// The deck of every seat. `t.hide1` and `t.hide2` put other cards out of the hand unseen, and
/// `t.hideshown` the shown card. With `grant`, only `t.grant` gives the card its keyword.
fn window_deck(id: &str, grant: bool) -> Vec<(CardDefinitionDSL, u32)> {
    let kind = if id == "MIRACLE" {
        "Enchantment"
    } else {
        "Creature"
    };
    let subtype = if id == "MIRACLE" { "Shrine" } else { "Elf" };
    let printed = if grant {
        json!([])
    } else {
        json!([keyword(id)])
    };
    let haste = json!({"kind": "KEYWORD", "abilityId": "h", "keyword": "HASTE"});
    let mut elves = subtyped("Elf");
    elves["zones"] = json!(["HAND"]);
    let effect = json!([{"op": "CREATE_CONTINUOUS_EFFECT",
        "duration": {"kind": "UNTIL_END_OF_TURN"},
        "effects": [{"type": "CHAR", "layer": "6", "affected": elves,
            "modification": {"op": "ADD_ABILITY", "ability": keyword(id)}}]}]);
    let grant = json!([{"kind": "SPELL", "abilityId": "run", "effect": effect}]);
    vec![
        (card(SHOWN, kind, &[subtype], "{5}", printed), 1),
        (card(OTHER, "Creature", &["Bear"], "{5}", json!([])), 1),
        (card("t.land", "Land", &["Plains"], "", json!([])), 2),
        (card("t.beast", "Creature", &["Beast"], "{5}", json!([])), 2),
        (
            card("t.runner", "Creature", &["Goblin"], "{0}", json!([haste])),
            1,
        ),
        (card("t.rock", "Artifact", &[], "{5}", json!([])), 4),
        (hide("t.deck", "Sorcery", typed("Artifact")), 1),
        (hide("t.top", "Sorcery", typed("Enchantment")), 1),
        (hide("t.hide1", "Instant", typed("Land")), 1),
        (hide("t.hide2", "Instant", subtyped("Beast")), 1),
        (hide("t.hideshown", "Instant", subtyped(subtype)), 1),
        (card("t.grant", "Instant", &[], "{0}", grant), 1),
    ]
}
fn names(deck: &[(CardDefinitionDSL, u32)]) -> Vec<(&str, u32)> {
    deck.iter()
        .map(|(c, n)| (c.card_def_id.as_str(), *n))
        .collect()
}
fn everyone(seats: u64) -> impl Iterator<Item = PlayerId> {
    (1..=seats).map(PlayerId::new)
}
/// Steps until player 2 has priority in `step` of turn 2 with an empty stack.
fn at_step(t: &mut Table, step: &str) {
    for _ in 0..200 {
        let q = t.request();
        let info = t.view()["turnInfo"].clone();
        if matches!(q.payload, ChoicePayload::PriorityAction { .. })
            && q.chooser == P2
            && info["turnNumber"] == 2
            && info["step"] == step
            && t.stack_len() == 0
        {
            return;
        }
        if let ChoicePayload::DeclareAttackers { attackers, .. } = &q.payload
            && let Some(a) = attackers.first().filter(|_| q.chooser == P2)
        {
            t.answer(ChoiceResponse::SubmitAttackers {
                attacks: vec![(a.0, a.1[0])],
            });
        } else {
            t.step();
        }
    }
    panic!("{step} not reached: {}", t.view()["turnInfo"]);
}
/// Player 2 casts `card` and it resolves; what was on the stack stays there.
fn resolve_now(t: &mut Table, card: &str) {
    let below = t.stack_len();
    t.begin(card, None);
    while t.stack_len() > below
        || t.request().chooser != P2
        || !matches!(t.request().payload, ChoicePayload::PriorityAction { .. })
    {
        t.step();
    }
    assert_eq!(t.stack_len(), below, "{card}");
}
/// The card of player 2 is revealed for `id`: it is on the stack or has just been used.
fn open_window(id: &str, grant: bool, seats: u64) -> Table {
    // Player 1 draws on turn 1 of a multiplayer game.
    let library = u32::from(seats > 2);
    let mut t = Table::rewindable(&window_deck(id, grant), seats as usize, library);
    t.act("t.deck", None);
    if id == "MIRACLE" {
        t.act("t.top", None);
        while t.request().reason.cr != "CR 702.94a" {
            t.step();
        }
        assert_eq!(t.request().chooser, P2);
        t.answer(ChoiceResponse::Yes);
        t.accept = false;
    } else {
        at_step(&mut t, "UPKEEP");
        if id == "NINJUTSU" {
            while !t.view()["turnInfo"]["phase"].to_string().contains("MAIN") {
                t.step();
            }
            resolve_now(&mut t, "t.runner");
            at_step(&mut t, "DECLARE_BLOCKERS");
        }
        if grant {
            resolve_now(&mut t, "t.grant");
        }
        for p in everyone(seats).filter(|&p| p != P2) {
            assert_eq!(t.seen_in_hand(p, P2, SHOWN), 0, "{id}");
        }
        t.begin(SHOWN, Some("k.k0"));
    }
    assert_eq!((t.stack_len(), t.request().chooser), (1, P2), "{id}");
    t
}
/// Ends the window with the card still in the hand.
fn close_window(t: &mut Table, id: &str) {
    match id {
        // CR 702.57b. The draw step begins.
        "FORECAST" => at_step(t, "DRAW"),
        // CR 702.94b. The ability resolves and the card is not cast.
        "MIRACLE" => at_step(t, "DRAW"),
        // CR 702.49b. The ability leaves the stack without resolving.
        _ => t.sandbox(SandboxCommand::JumpToPhaseStep {
            phase: Phase::Combat,
            step: Some(Step::DeclareBlockers),
            clear_stack: true,
            clear_combat: false,
        }),
    }
    assert_eq!(t.stack_len(), 0);
}
fn assert_seen(t: &Table, seats: u64, name: &str, others: usize, when: &str) {
    for viewer in everyone(seats) {
        let expected = if viewer == P2 { 1 } else { others };
        let seen = t.seen_in_hand(viewer, P2, name);
        assert_eq!(seen, expected, "{when}: {name} seen by {viewer:?}");
    }
}
const WINDOWS: [(&str, bool); 5] = [
    ("FORECAST", false),
    ("FORECAST", true),
    ("MIRACLE", false),
    ("NINJUTSU", false),
    ("NINJUTSU", true),
];

/// REQ-CORE-004, REQ-ZONE-001, CR 701.20a, 702.49b, 702.57b, 702.94b. While the card stays
/// revealed, every seat identifies it although other cards leave the hand unseen. Then it is an
/// ordinary memory: known until the next unseen departure.
#[test]
fn req_core_004_revealed_card_is_known_for_its_window() {
    for (id, grant) in WINDOWS {
        for seats in [2, 3] {
            let mut t = open_window(id, grant, seats);
            assert_seen(&t, seats, SHOWN, 1, id);
            assert!(t.seen_in_hand(P2, P2, "t.land") > 0);
            resolve_now(&mut t, "t.hide1");
            assert_eq!(t.seen_in_hand(P2, P2, "t.land"), 0);
            assert_seen(&t, seats, SHOWN, 1, id);
            close_window(&mut t, id);
            assert_seen(&t, seats, SHOWN, 1, id);
            assert!(t.seen_in_hand(P2, P2, "t.beast") > 0);
            resolve_now(&mut t, "t.hide2");
            assert_eq!(t.seen_in_hand(P2, P2, "t.beast"), 0);
            assert_seen(&t, seats, SHOWN, 0, id);
        }
    }
}

/// REQ-CORE-004, CR 702.57b. The window of a forecast card is the step, not the ability.
#[test]
fn req_core_004_forecast_outlasts_its_ability() {
    let mut t = open_window("FORECAST", false, 3);
    while t.stack_len() > 0 || t.request().chooser != P2 {
        t.step();
    }
    assert_eq!(t.view()["turnInfo"]["step"], "UPKEEP");
    resolve_now(&mut t, "t.hide1");
    assert_seen(&t, 3, SHOWN, 1, "after it resolved");
}

/// REQ-CORE-004, REQ-ZONE-001, CR 701.20a. Everyone sees the revealed card leave the hand, so
/// nobody doubts another card they know there. After the window they do.
#[test]
fn req_zone_001_departure_of_the_revealed_card_is_seen() {
    for (id, grant) in WINDOWS {
        for closed in [false, true] {
            let mut t = open_window(id, grant, 3);
            let hand = t.view()["zones"]["hands"]["PLAYER_2"].clone();
            let other = hand.as_array().unwrap().iter();
            let other = other.clone().find(|o| o["cardDefId"] == OTHER).unwrap();
            let object = other["objectId"].as_str().unwrap()[4..].parse().unwrap();
            t.sandbox(SandboxCommand::RevealTo {
                object: ObjectId::new(object),
                viewers: everyone(3).collect(),
            });
            assert_seen(&t, 3, OTHER, 1, id);
            if closed {
                close_window(&mut t, id);
            }
            resolve_now(&mut t, "t.hideshown");
            assert_eq!(t.seen_in_hand(P2, P2, SHOWN), 0);
            assert_seen(&t, 3, OTHER, usize::from(!closed), id);
        }
    }
}

/// REQ-API-004, REQ-NFR-006, REQ-CORE-004, CR 701.20a. Forks for every seat, plain forks,
/// restored saves and rewound matches keep the window open, and it ends there as in the match.
#[test]
fn req_api_004_window_survives_forks_saves_and_rewinds() {
    for id in ["FORECAST", "MIRACLE", "NINJUTSU"] {
        let grant = false;
        let deck = window_deck(id, grant);
        let mut t = open_window(id, grant, 3);
        let root = t.session;
        let checkpoint = t.checkpoint();
        let mut copies = vec![t.restored(), t.fork(None, &[])];
        for session in &copies {
            t.session = *session;
            assert_eq!(t.checkpoint(), checkpoint, "{id}");
        }
        t.session = root;
        for viewer in everyone(3) {
            // A sample in which player 2 can play out the test.
            let needed = ["t.hide1", "t.land", "t.hide2", "t.beast"];
            let sample = (0..60).find_map(|salt| {
                t.session = t.salted_fork(Some(viewer), &names(&deck), salt);
                assert_seen(&t, 3, SHOWN, 1, id);
                let holds = needed.iter().all(|c| t.seen_in_hand(P2, P2, c) > 0);
                let session = t.session;
                t.session = root;
                holds.then_some(session)
            });
            copies.push(sample.expect("a sample with the cards"));
        }
        // Past the window and back into it.
        let version = |t: &Table| t.view()["stateVersion"].as_u64().unwrap();
        let start = version(&t);
        while version(&t) < start + 5 {
            t.step();
        }
        t.sandbox(SandboxCommand::RewindToSnapshot { ticks: 5 });
        assert_eq!(t.stack_len(), 1, "{id}");
        copies.push(root);
        for (n, session) in copies.into_iter().enumerate() {
            t.session = session;
            let when = format!("{id}, copy {n}");
            assert_seen(&t, 3, SHOWN, 1, &when);
            resolve_now(&mut t, "t.hide1");
            assert_seen(&t, 3, SHOWN, 1, &when);
            close_window(&mut t, id);
            assert_seen(&t, 3, SHOWN, 1, &when);
            resolve_now(&mut t, "t.hide2");
            assert_seen(&t, 3, SHOWN, 0, &when);
        }
    }
}

/// REQ-CORE-004, CR 701.20a, 702.57b. A rewind to before the activation takes the reveal back.
#[test]
fn req_core_004_rewind_before_the_reveal_hides_the_card() {
    let mut t = open_window("FORECAST", false, 3);
    let used = t.view()["stateVersion"].as_u64().unwrap();
    let mut ticks = 0;
    while t.stack_len() > 0 {
        ticks += 1;
        t.sandbox(SandboxCommand::RewindToSnapshot { ticks: 1 });
        assert!(ticks < 5, "from {used}");
    }
    assert_seen(&t, 3, SHOWN, 0, "rewound");
}
