// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! No-leak tests of the supplementary decks of a determinized fork (REQ-API-004, CR 901.4).
use super::*;
use crate::api::test_support::*;

const SEED: u64 = 11;

fn plane(index: usize) -> String {
    format!("test.plane_{index:02}")
}

/// A match in which both players have the planes 0 to 9, at the first priority.
fn tour(open: bool) -> (RulesEngine, MatchSessionId) {
    let base = CardDefinitionDSL::from_json(include_bytes!(
        "../../../../../tests/fixtures/cards/layouts/plane_empty.json"
    ))
    .unwrap();
    let mut e = engine();
    let planes = (0..12).map(|i| {
        let mut d = base.clone();
        d.card_def_id = plane(i);
        d.faces[0].name = plane(i);
        d.seal().unwrap()
    });
    let report = e.register_card_definitions(planes.collect());
    assert!(report.rejected.is_empty(), "{report:?}");
    let mut cfg = config(TimeoutPolicy::AutoPass);
    cfg.format = crate::format::world_tour::preset();
    cfg.format.deck_lists_open = open;
    cfg.format.deck.min_main = 20;
    cfg.format.deck.max_copies = 60;
    for deck in &mut cfg.decks {
        deck.main[0].count = 60;
        deck.command_zone = (0..10).map(plane).collect();
    }
    cfg.starting_player = Some(P1);
    let id = e.create_match(cfg, SEED).unwrap();
    let at_boundary = |s: &Session| {
        let q = s.chunk.as_ref().and_then(Chunk::pending);
        q.is_some_and(|q| boundary(&s.live, q))
    };
    while !at_boundary(e.session(id).unwrap()) {
        play(&mut e, id, 1);
    }
    (e, id)
}

fn options(viewer: PlayerId, salt: u64, planes: std::ops::Range<usize>) -> ForkOptions {
    let mut list = BTreeMap::from([(BLUE.to_owned(), 200)]);
    list.extend(planes.map(|i| (plane(i), 1)));
    ForkOptions {
        determinize_for: Some(viewer),
        fork_salt: Some(salt),
        unknown_card_prior: UnknownCardPrior {
            lists: BTreeMap::from([(P1, list.clone()), (P2, list)]),
        },
    }
}

fn names(e: &RulesEngine, id: MatchSessionId, owner: PlayerId) -> Vec<Option<String>> {
    let w = &e.session(id).unwrap().live;
    w.play.variants.decks[&owner]
        .iter()
        .map(|c| w.defs.get(c).map(|d| d.card_def_id.clone()))
        .collect()
}

/// Reorders the hidden part of every deck, which no viewer can see.
fn scramble(e: &mut RulesEngine, id: MatchSessionId) {
    let w = &mut e.session_mut(id).unwrap().live;
    let seen = w.play.variants.seen.clone();
    for deck in w.play.variants.decks.values_mut() {
        let first = deck.iter().take_while(|c| seen.contains(c)).count();
        deck[first..].reverse();
    }
}

#[test]
fn req_api_004_hidden_deck_order_does_not_leak() {
    for open in [false, true] {
        for viewer in [P1, P2] {
            let (mut e, id) = tour(open);
            let before = names(&e, id, P2);
            let a = e.fork_match(id, options(viewer, 7, 0..12)).unwrap();
            scramble(&mut e, id);
            assert_ne!(names(&e, id, P2), before);
            let b = e.fork_match(id, options(viewer, 7, 0..12)).unwrap();
            for owner in [P1, P2] {
                assert_eq!(names(&e, a, owner), names(&e, b, owner));
                assert_eq!(
                    e.session(a).unwrap().live.play.variants.decks[&owner],
                    e.session(b).unwrap().live.play.variants.decks[&owner]
                );
            }
            // The key covers the state hash and every definition of the sampled root.
            assert_eq!(e.serialize_state(a).unwrap(), e.serialize_state(b).unwrap());
            let c = e.fork_match(id, options(viewer, 8, 0..12)).unwrap();
            assert_ne!(names(&e, a, viewer), names(&e, c, viewer));
        }
    }
}

#[test]
fn req_api_004_closed_deck_identities_do_not_leak() {
    // The parents differ in every hidden identity of the opponent's deck.
    let (mut e, id) = tour(false);
    let a = e.fork_match(id, options(P1, 7, 0..12)).unwrap();
    let missing = e.fork_match(id, options(P1, 7, 0..3)).unwrap();
    let replacement = e.cards[&plane(11)].clone();
    let w = &mut e.session_mut(id).unwrap().live;
    for card in w.play.variants.decks[&P2].clone() {
        Arc::make_mut(&mut w.defs).insert(card, replacement.clone());
    }
    let b = e.fork_match(id, options(P1, 7, 0..12)).unwrap();
    assert_eq!(e.serialize_state(a).unwrap(), e.serialize_state(b).unwrap());
    assert!(names(&e, a, P2).iter().all(Option::is_some));
    // A prior that does not cover the deck leaves it unavailable, never the true cards.
    let c = e.fork_match(id, options(P1, 7, 0..3)).unwrap();
    assert_eq!(
        e.serialize_state(missing).unwrap(),
        e.serialize_state(c).unwrap()
    );
    assert!(names(&e, c, P2).iter().all(Option::is_none));
}

#[test]
fn req_api_004_public_bottom_card_keeps_its_place() {
    for open in [false, true] {
        for viewer in [P1, P2] {
            let (mut e, id) = tour(open);
            let w = &mut e.session_mut(id).unwrap().live;
            let shown = w.play.variants.planar().expect("the starting plane").0;
            let card = w.zones.object(shown).unwrap().card;
            let name = w.defs[&card].card_def_id.clone();
            w.travel(false).unwrap();
            let mut own = names(&e, id, viewer);
            for salt in 0..6 {
                let child = e.fork_match(id, options(viewer, salt, 0..12)).unwrap();
                let deck = names(&e, child, P1);
                assert_eq!(deck[0].as_ref(), Some(&name));
                assert_eq!(deck.iter().filter(|n| n.as_ref() == Some(&name)).count(), 1);
                let mut sampled = names(&e, child, viewer);
                sampled.sort_unstable();
                own.sort_unstable();
                assert_eq!(sampled, own, "the viewer's own list");
            }
        }
    }
}

/// An unfinished action is replayed from its start, so a card it already turned up stays on
/// top of its own pile (CR 718.2) while the hidden cards take the sampled order.
#[test]
fn req_api_004_unfinished_action_replays_the_same_card() {
    let (e, id) = tour(true);
    let mut anchor = e.session(id).unwrap().live.clone();
    let deck = anchor.play.variants.decks[&P2].clone();
    for &card in deck.iter().skip(1).step_by(2) {
        let def = Arc::make_mut(&mut anchor.defs).get_mut(&card).unwrap();
        def.faces[0].subtypes.push("Device".into());
    }
    // The top card is a device. The action turned up the top card of the other pile.
    let card = deck[deck.len() - 2];
    let mut live = anchor.clone();
    live.play
        .variants
        .decks
        .get_mut(&P2)
        .unwrap()
        .retain(|&c| c != card);
    let context = ForkContext {
        deck_lists_open: true,
        ..ForkContext::default()
    };
    let mut world = live.clone();
    let decks = sample(
        &mut world,
        &live,
        P1,
        &Lists::new(),
        &context,
        &BTreeSet::new(),
    );
    decks.apply(&mut anchor);
    let sampled = &world.play.variants.decks[&P2];
    let replayed = &anchor.play.variants.decks[&P2];
    // Four hidden cards of the first pile, the replayed card, then five devices.
    assert_eq!(replayed[4], card);
    assert_eq!(replayed[..4], sampled[..4]);
    assert_eq!(replayed[5..], sampled[4..]);
    let kinds: Vec<_> = sampled.iter().map(|&c| pile(&world, c)).collect();
    assert_eq!(kinds, [0, 0, 0, 0, 1, 1, 1, 1, 1]);
}
