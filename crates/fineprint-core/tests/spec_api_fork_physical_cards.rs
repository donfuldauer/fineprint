// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! A determinized fork keeps the cards that are not objects of their own usable: components of
//! merged and melded permanents, supplementary decks and the viewer's sideboard (REQ-API-004).
#[path = "spec_api_support.rs"]
mod support;
use fineprint_base::ids::PlayerId;
use fineprint_core::api::{ForkOptions, IRulesEngine, MatchSessionId, RulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse, ChoiceType};
use fineprint_core::fork::UnknownCardPrior;
use fineprint_core::format::preset;
use fineprint_core::view::Viewer;
use fineprint_dsl::card::CardDefinitionDSL;
use serde_json::json;
use std::collections::BTreeMap;
use support::*;

const P1: PlayerId = PlayerId::new(1);
const P2: PlayerId = PlayerId::new(2);

fn copy(base: &str, id: String) -> CardDefinitionDSL {
    let mut d = def(base);
    d.faces[0].name = id.clone();
    d.card_def_id = id;
    d.seal().unwrap()
}

/// A free instant with this effect.
fn instant(script: &serde_json::Value) -> CardDefinitionDSL {
    let mut d = copy(GREEN_2_2, "test.fork_instant".into());
    let f = &mut d.faces[0];
    f.card_types = vec!["Instant".into()];
    f.power = None;
    f.toughness = None;
    f.mana_cost = Some(fineprint_dsl::mana::ManaCostDSL::parse("{0}").unwrap());
    f.abilities = vec![
        serde_json::from_value(json!({"kind":"SPELL","abilityId":"run","effect":script})).unwrap(),
    ];
    d.seal().unwrap()
}

fn fork(e: &mut RulesEngine, s: MatchSessionId, viewer: PlayerId, salt: u64) -> MatchSessionId {
    e.fork_match(
        s,
        ForkOptions {
            determinize_for: Some(viewer),
            fork_salt: Some(salt),
            ..Default::default()
        },
    )
    .expect("fork")
}

/// Player 1 casts one instant. Stops at `stop`, or at priority with an empty stack.
fn cast(e: &mut RulesEngine, s: MatchSessionId, stop: Option<ChoiceType>) {
    let mut cast = false;
    for _ in 0..80 {
        let q = pending(e, s).unwrap();
        let v = e.get_omniscient_state(s).unwrap();
        if cast
            && match stop {
                Some(kind) => q.choice_type == kind,
                None => v.zones.stack.is_empty() && q.choice_type == ChoiceType::PriorityAction,
            }
        {
            return;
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
        } else if q.validate(&ChoiceResponse::Yes).is_ok() {
            answer = ChoiceResponse::Yes;
        }
        respond(e, s, q.chooser, q.request_id, answer).unwrap();
    }
    panic!("the spell never resolved");
}

fn composite(meld: bool, viewer: PlayerId) {
    let mut e = RulesEngine::new();
    let creature = json!({"zones":["HAND"],"pred":"IS_CREATURE"});
    let board = json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"});
    let (script, parts) = if meld {
        (
            json!([{"op":"MOVE","objects":creature,"toZone":"BATTLEFIELD"},
                   {"op":"MELD","objects":board}]),
            [
                def(include_str!(
                    "../../../tests/fixtures/cards/layouts/pair_one.json"
                )),
                def(include_str!(
                    "../../../tests/fixtures/cards/layouts/pair_two.json"
                )),
            ],
        )
    } else {
        (
            json!([{"op":"MOVE","objects":{"zones":["HAND"],"pred":"IS_CREATURE",
                    "count":{"LITERAL":1}},"toZone":"BATTLEFIELD"},
                   {"op":"MUTATE_MERGE","objects":creature,"onto":board}]),
            [def(GREEN_2_2), def(RED_3_1)],
        )
    };
    let mut cards = vec![instant(&script)];
    cards.extend(parts);
    let ids: Vec<_> = cards.iter().map(|c| c.card_def_id.clone()).collect();
    assert!(e.register_card_definitions(cards).rejected.is_empty());
    let mut c = cfg();
    c.format.starting_hand_size = 6;
    c.format.deck.max_copies = 6;
    c.format.deck_lists_open = true;
    c.starting_player = Some(P1);
    c.decks = vec![
        deck(&[(&ids[0], 4), (&ids[1], 1), (&ids[2], 1)]),
        deck(&[(&ids[0], 6)]),
    ];
    let s = start(&mut e, c, 78);
    cast(&mut e, s, None);
    let board = |e: &RulesEngine, s| {
        e.get_player_view(s, Viewer::Player(viewer))
            .unwrap()
            .zones
            .battlefield
    };
    let before = board(&e, s);
    assert_eq!(before.len(), 1, "one composite permanent");
    assert!(before[0].evaluated_characteristics.is_some());
    let child = fork(&mut e, s, viewer, 0);
    assert_eq!(board(&e, child), before);
}

/// REQ-API-004, CR 731.2a: a public merged permanent keeps its characteristics.
#[test]
fn req_api_004_merged_permanent_keeps_its_components() {
    composite(false, P1);
    composite(false, P2);
}

/// REQ-API-004, CR 712.4: so does a melded one.
#[test]
fn req_api_004_melded_permanent_keeps_its_components() {
    composite(true, P1);
    composite(true, P2);
}

fn first_command_card(e: &mut RulesEngine, s: MatchSessionId) -> String {
    for _ in 0..200 {
        let v = e.get_omniscient_state(s).unwrap();
        if let Some(o) = v.zones.command.first() {
            return o.card_def_id.clone().expect("the card has a definition");
        }
        step(e, s);
    }
    panic!("no supplementary card was turned up")
}

fn supplementary_deck(format: &str, base: &str, copies: usize, open: bool) {
    let mut e = RulesEngine::new();
    let cards: Vec<_> = (0..10)
        .map(|i| copy(base, format!("test.supp_{i}")))
        .collect();
    let names: Vec<String> = cards.iter().map(|d| d.card_def_id.clone()).collect();
    assert!(e.register_card_definitions(library()).rejected.is_empty());
    assert!(e.register_card_definitions(cards).rejected.is_empty());
    let mut c = cfg();
    c.format = preset(format).unwrap();
    c.format.deck.min_main = 20;
    c.format.deck.max_copies = 60;
    c.format.deck_lists_open = open;
    let mut d = deck(&[(ID_GREEN_2_2, 40), (ID_RED_3_1, 20)]);
    for _ in 0..copies {
        d.command_zone.extend(names.clone());
    }
    let mut other = d.clone();
    if format == "raid-boss" {
        other.command_zone.clear();
    }
    c.decks = vec![d, other];
    c.starting_player = Some(P1);
    let s = start(&mut e, c, 5);
    let prior = |name: &str| BTreeMap::from([(name.to_owned(), 200)]);
    let mut shown = std::collections::BTreeSet::new();
    for salt in 0..12 {
        let mut list = prior(ID_BLUE_1_3);
        list.extend(prior(&names[3]));
        let child = e
            .fork_match(
                s,
                ForkOptions {
                    determinize_for: Some(P2),
                    fork_salt: Some(salt),
                    unknown_card_prior: UnknownCardPrior {
                        lists: if open {
                            BTreeMap::new()
                        } else {
                            BTreeMap::from([(P1, list)])
                        },
                    },
                },
            )
            .expect("fork");
        // The host's supplementary estimate never fills an ordinary zone.
        let v = e.get_omniscient_state(child).unwrap();
        for zone in [&v.zones.hands["PLAYER_1"], &v.zones.libraries["PLAYER_1"]] {
            assert!(
                zone.iter()
                    .all(|o| !names.contains(o.card_def_id.as_ref().unwrap()))
            );
        }
        shown.insert(first_command_card(&mut e, child));
    }
    if open {
        assert!(shown.len() > 1, "the fork reveals the parent's order");
    } else {
        assert_eq!(shown, [names[3].clone()].into());
    }
    first_command_card(&mut e, s);
}

/// REQ-API-004, CR 901.4: the next plane is a sample of the list or of the host's prior.
#[test]
fn req_api_004_planar_deck_is_resampled() {
    let base = include_str!("../../../tests/fixtures/cards/layouts/plane_empty.json");
    supplementary_deck("world-tour", base, 1, true);
    supplementary_deck("world-tour", base, 1, false);
}

/// REQ-API-004, CR 904.4: so is the next scheme.
#[test]
fn req_api_004_scheme_deck_is_resampled() {
    let base = include_str!("../../../tests/fixtures/cards/layouts/scheme_ongoing.json");
    supplementary_deck("raid-boss", base, 2, true);
    supplementary_deck("raid-boss", base, 2, false);
}

/// REQ-API-004, CR 718.2: a fork while an assembled device waits for its choice resumes, and the
/// device that enters is a sampled one of the right pile.
#[test]
fn req_api_004_unfinished_assembly_resumes_in_the_fork() {
    let script = json!([{"op":"NATIVE_EFFECT","id":"native.action.assemble_a_device",
        "version":1,"params":{}}]);
    let spell = instant(&script);
    let mut cards: Vec<_> = (0..15)
        .map(|i| {
            let mut d = copy(GREEN_2_2, format!("test.device_{i:02}"));
            let f = &mut d.faces[0];
            f.card_types = vec!["Artifact".into()];
            f.subtypes = vec!["Device".into()];
            f.power = None;
            f.toughness = None;
            d.seal().unwrap()
        })
        .collect();
    cards.extend((0..10).map(|i| {
        copy(
            include_str!("../../../tests/fixtures/cards/layouts/visit_every_roll.json"),
            format!("test.venue_{i:02}"),
        )
    }));
    let mut d = deck(&[(&spell.card_def_id, 60)]);
    d.command_zone = cards.iter().map(|c| c.card_def_id.clone()).collect();
    cards.push(spell);
    let mut e = RulesEngine::new();
    let report = e.register_card_definitions(cards);
    assert!(report.rejected.is_empty(), "{report:?}");
    let mut c = cfg();
    c.format = preset("carnival").unwrap();
    c.format.deck.max_copies = 60;
    c.format.deck_lists_open = true;
    c.decks = vec![d.clone(), d];
    c.starting_player = Some(P1);
    for seed in 0..4 {
        let s = start(&mut e, c.clone(), seed);
        cast(&mut e, s, Some(ChoiceType::ChooseOptionOrValue));
        let q = pending(&e, s).unwrap();
        for viewer in [P1, P2] {
            let child = fork(&mut e, s, viewer, 3);
            let resumed = pending(&e, child).unwrap();
            assert_eq!(resumed.payload, q.payload);
            step(&mut e, child);
            let zones = e.get_omniscient_state(child).unwrap().zones;
            assert_eq!(zones.battlefield.len(), 1);
            let name = zones.battlefield[0].card_def_id.as_ref().unwrap();
            assert!(name.starts_with("test.device_"), "{name}");
        }
    }
}

/// REQ-API-004, CR 902.3: the viewer's own persona still enters after a fork during setup.
/// An opponent's stays unavailable while deck lists are closed.
#[test]
fn req_api_004_own_sideboard_survives_a_setup_fork() {
    let persona = def(include_str!(
        "../../../tests/fixtures/cards/layouts/persona_bonus.json"
    ));
    let mut companion = copy(BLUE_1_3, "test.fork_companion".into());
    companion.faces[0].abilities = vec![
        serde_json::from_value(json!({
            "kind":"KEYWORD","abilityId":"dual","keyword":"COMPANION",
            "params":{"condition":"test.condition.even_mana_values"}
        }))
        .unwrap(),
    ];
    let companion = companion.seal().unwrap();
    let names = [persona.card_def_id.clone(), companion.card_def_id.clone()];
    let mut all = library();
    all.extend([persona, companion]);
    for open in [true, false] {
        let mut e = RulesEngine::new();
        assert!(e.register_card_definitions(all.clone()).rejected.is_empty());
        let mut c = cfg();
        c.format = preset("persona").unwrap();
        c.format.deck_lists_open = open;
        c.format.deck.min_main = 20;
        c.format.deck.max_copies = 60;
        let mut d = deck(&[(ID_GREEN_2_2, 60)]);
        d.sideboard = deck(&[(&names[0], 1), (&names[1], 1)]).main;
        let mut o = deck(&[(ID_GREEN_2_2, 60)]);
        o.sideboard = deck(&[(&names[0], 1)]).main;
        c.decks = vec![d, o];
        c.starting_player = Some(P1);
        let s = start(&mut e, c, 5);
        let q = pending(&e, s).unwrap();
        assert_eq!((q.chooser, q.choice_type), (P1, ChoiceType::PregameAction));
        let child = e
            .fork_match(
                s,
                ForkOptions {
                    determinize_for: Some(P1),
                    unknown_card_prior: UnknownCardPrior {
                        lists: BTreeMap::from([(P2, BTreeMap::from([(ID_GREEN_2_2.into(), 60)]))]),
                    },
                    ..Default::default()
                },
            )
            .expect("fork");
        let mut counts = vec![];
        for session in [s, child] {
            run_until(&mut e, session, |q| {
                q.choice_type == ChoiceType::MulliganDecision
            });
            let v = e.get_omniscient_state(session).unwrap();
            let command = |p: &str| v.zones.command.iter().filter(|o| o.owner_id == p).count();
            counts.push((
                command("PLAYER_1"),
                v.zones.hands["PLAYER_1"].len(),
                command("PLAYER_2"),
            ));
        }
        assert_eq!(counts[0], (1, 8, 1));
        assert_eq!(counts[1], (1, 8, usize::from(open)));
    }
}
