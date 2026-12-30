// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-DSL-014, REQ-CAST-002, REQ-NFR-006. AURA_SWAP is one exchange between the battlefield and
//! the hand (CR 701.12a, 701.12d, 701.12e, 702.65a, 702.65b, #388): printed and granted, nothing
//! moves if either half can't be completed, and then no hidden card is shown. Black-box, with
//! synthetic cards.

#[path = "spec_api_384_support.rs"]
mod support;

use fineprint_core::choice::{ChoicePayload, ChoiceResponse as R};
use fineprint_dsl::card::CardDefinitionDSL;
use serde_json::{Value, json};
use support::*;

const HERO: &str = "test.hero";
const WORN: &str = "test.worn";
const HELD: &str = "test.held";
const GEAR: &str = "test.gear";

fn enchant(kind: &str) -> Value {
    json!({"kind": "KEYWORD", "abilityId": "enchant", "keyword": "ENCHANT",
        "params": {"object": of_type(kind)}})
}
fn swap() -> Value {
    json!({"kind": "KEYWORD", "abilityId": "k", "keyword": "AURA_SWAP",
        "params": {"cost": {"cost": "PAY_MANA", "mana": "{0}"}}})
}
fn aura(name: &str, abilities: Value) -> CardDefinitionDSL {
    card(name, "Enchantment", &["Aura"], "{0}", abilities)
}
/// "Put the Aura cards of your library into your hand."
fn fetch(id: &str) -> Value {
    let mine = json!({"zones": ["LIBRARY"], "op": "AND", "conditions": [
        has_subtype("Aura"), {"pred": "OWNED_BY", "player": you()}]});
    button(id, &[], json!([move_to(mine, "HAND")]))
}
/// Player 1 has a hero that wears `worn`, and holds `held`.
fn game(worn: Value, held: Value, more: Vec<CardDefinitionDSL>, buttons: Vec<Value>) -> Game {
    let mut cards = vec![
        card(HERO, "Creature", &["Hero"], "{0}", json!([])),
        aura(WORN, worn),
        aura(HELD, held),
    ];
    cards.extend(more);
    let mut all = vec![deploy("hero", "Hero"), fetch("fetch")];
    all.extend(buttons);
    let mut g = Game::new(2, cards, all);
    g.press("hero", &["PLAYER_1", "PLAYER_1"]);
    g.press("fetch", &[]);
    g.take(WORN, None, &[HERO]);
    g.settle();
    assert_eq!(g.permanent(WORN)["attachedTo"], g.wire(HERO).as_str());
    assert_eq!(g.held("hands", 1, HELD), 1);
    g
}
/// Resolves the exchange. The cards offered in hand, all of which are answered, if it asks.
fn exchange(g: &mut Game) -> usize {
    let mut asked = 0;
    for _ in 0..20 {
        if g.has_priority() && g.stack().is_empty() {
            return asked;
        }
        let q = g.t.request();
        if let ChoicePayload::SelectObjectsFromZone { candidates } = &q.payload {
            assert!(q.hidden, "the cards are in a hand");
            assert_eq!(q.chooser, P1);
            asked = candidates.len();
            g.answer(R::SubmitObjectSelection {
                objects: candidates.clone(),
            });
        } else {
            g.step();
        }
    }
    panic!("the exchange doesn't end: {:?}", g.t.request())
}
/// Uses the ability `id` of the worn Aura and resolves it.
fn use_it(g: &mut Game, id: &str) -> usize {
    g.take(WORN, Some(id), &[]);
    exchange(g)
}
/// Nothing has moved, and player 2 knows no more of the hand than before.
fn unmoved(g: &Game, seen: usize, why: &str) {
    assert_eq!(
        g.permanent(WORN)["attachedTo"],
        g.wire(HERO).as_str(),
        "{why}"
    );
    assert_eq!(g.held("hands", 1, HELD), 1, "{why}");
    assert_eq!(g.held("hands", 1, WORN), 0, "{why}");
    assert!(g.permanents(HELD).is_empty(), "{why}");
    assert_eq!(g.t.seen_in_hand(P2, P1, HELD), seen, "{why}: shown");
}
fn exchanged(g: &Game) {
    assert_eq!(g.permanent(HELD)["attachedTo"], g.wire(HERO).as_str());
    assert!(g.permanents(WORN).is_empty());
    assert_eq!(g.held("hands", 1, WORN), 1);
    assert_eq!(g.held("hands", 1, HELD), 0);
}

/// REQ-DSL-014, CR 701.12a, 702.65a. A printed instance: both cards change places at once.
#[test]
fn req_dsl_014_aura_swap_exchanges_both_cards() {
    let own = json!([enchant("Creature"), swap()]);
    let mut g = game(own, json!([enchant("Creature")]), vec![], vec![]);
    assert_eq!(use_it(&mut g, "k.k0"), 1);
    exchanged(&g);
}

/// REQ-DSL-014, CR 613.1f, 702.65a. An instance that another object grants.
#[test]
fn req_dsl_014_granted_aura_swap_exchanges_both_cards() {
    let grant = char_effect(
        "6",
        kin("Aura"),
        json!({"op": "ADD_KEYWORD", "keyword": "AURA_SWAP",
            "params": {"cost": {"cost": "PAY_MANA", "mana": "{0}"}}}),
    );
    let gear = card(
        GEAR,
        "Artifact",
        &["Clue"],
        "{0}",
        json!([{"kind": "STATIC", "abilityId": "s", "effects": [grant]}]),
    );
    let plain = json!([enchant("Creature")]);
    let mut g = game(
        plain.clone(),
        plain,
        vec![gear],
        vec![deploy("gear", "Clue")],
    );
    g.press("gear", &["PLAYER_1", "PLAYER_1"]);
    let id = g.id(WORN);
    let q = g.t.request();
    let ChoicePayload::PriorityAction { actions, .. } = &q.payload else {
        panic!("no priority: {q:?}")
    };
    let offered: Vec<_> = actions
        .iter()
        .filter_map(|a| match a {
            R::Activate { object, ability_id } if *object == id => Some(ability_id.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(offered.len(), 1, "{offered:?}");
    assert_eq!(use_it(&mut g, &offered[0]), 1);
    exchanged(&g);
}

/// REQ-DSL-014, REQ-NFR-006, CR 701.12a, 702.65b. The card in hand can't enchant the same object:
/// nothing moves and nothing is asked or shown.
#[test]
fn req_dsl_014_aura_swap_needs_a_card_that_fits_the_host() {
    let own = json!([enchant("Creature"), swap()]);
    let mut g = game(own, json!([enchant("Land")]), vec![], vec![]);
    let seen = g.t.seen_in_hand(P2, P1, HELD);
    assert_eq!(use_it(&mut g, "k.k0"), 0);
    unmoved(&g, seen, "no card fits");
}

/// REQ-DSL-014, REQ-NFR-006, CR 701.12a, 701.12d, 702.65b. The Aura can't get to the hand of the
/// player: another effect sends it elsewhere, so the card chosen from the hand stays hidden there.
#[test]
fn req_dsl_014_aura_swap_undoes_a_replaced_half() {
    let elsewhere = json!({"kind": "REPLACEMENT", "abilityId": "r", "match": {
        "event": "ZONE_CHANGE", "affected": itself(), "filters": {"to": "HAND"}},
        "replaceWith": [{"op": "MODIFY_EVENT", "set": {"to": "EXILE"}}]});
    let own = json!([enchant("Creature"), swap(), elsewhere]);
    let mut g = game(own, json!([enchant("Creature")]), vec![], vec![]);
    let seen = g.t.seen_in_hand(P2, P1, HELD);
    assert_eq!(use_it(&mut g, "k.k0"), 1, "the choice is hidden");
    unmoved(&g, seen, "the Aura would be exiled");
}

/// REQ-DSL-014, REQ-NFR-006, CR 701.12a, 702.65b. The Aura has left the battlefield before the
/// ability resolves: the card in hand stays there and nothing is asked.
#[test]
fn req_dsl_014_aura_swap_needs_the_aura_on_the_battlefield() {
    let own = json!([enchant("Creature"), swap()]);
    let raze = button(
        "raze",
        &[],
        json!([{"op": "DESTROY", "objects": kin("Aura")}]),
    );
    let mut g = game(own, json!([enchant("Creature")]), vec![], vec![raze]);
    let seen = g.t.seen_in_hand(P2, P1, HELD);
    g.take(WORN, Some("k.k0"), &[]);
    g.press("raze", &[]);
    assert_eq!(exchange(&mut g), 0);
    assert_eq!(g.held("graveyards", 1, WORN), 1);
    assert_eq!(g.held("hands", 1, HELD), 1);
    assert!(g.permanents(HELD).is_empty());
    assert_eq!(g.t.seen_in_hand(P2, P1, HELD), seen);
}

/// REQ-DSL-014, CR 701.12d, 702.65b. The player controls the Aura and doesn't own it, so it would
/// go to the hand of its owner, and nothing moves.
#[test]
fn req_dsl_014_aura_swap_needs_an_aura_of_the_player() {
    let own = json!([enchant("Creature"), swap()]);
    let mut g = game(
        own,
        json!([enchant("Creature")]),
        vec![],
        vec![
            button(
                "raze",
                &[],
                json!([{"op": "DESTROY", "objects": kin("Aura")}]),
            ),
            button(
                "take",
                &[],
                json!([{
                "op": "MOVE", "toZone": "BATTLEFIELD", "underControlOf": you(),
                "objects": {"zones": ["HAND", "LIBRARY"], "op": "AND", "conditions": [
                    {"pred": "HAS_NAME", "value": {"name": WORN}},
                    {"pred": "OWNED_BY", "player": {"ref": "EACH_OPPONENT"}}]}}]),
            ),
        ],
    );
    g.press("raze", &[]);
    g.press("take", &[]);
    assert_eq!(g.permanent(WORN)["attachedTo"], g.wire(HERO).as_str());
    let seen = g.t.seen_in_hand(P2, P1, HELD);
    assert_eq!(use_it(&mut g, "k.k0"), 0);
    unmoved(&g, seen, "not the owner");
    assert_eq!(g.held("hands", 2, WORN), 0);
}
