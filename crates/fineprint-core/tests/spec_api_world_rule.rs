// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-SBA-001: the world rule keeps the permanent that has had the supertype for the shortest
//! time (CR 704.5k), in a live match.
#[path = "spec_api_board_support.rs"]
mod board;
use board::*;
use fineprint_dsl::card::CardDefinitionDSL;
use serde_json::{Value, json};

fn world(id: &str, abilities: Vec<Value>) -> CardDefinitionDSL {
    let mut c = card(id, &["Enchantment"], None, abilities);
    c.faces[0].supertypes = vec!["World".into()];
    c.seal().unwrap()
}

/// REQ-SBA-001, CR 704.5k: each new world permanent replaces the previous one.
#[test]
fn req_sba_001_newest_world_permanent_stays() {
    let mut g = Game::new(vec![
        world("test.world_a", vec![]),
        world("test.world_b", vec![]),
        world("test.world_c", vec![]),
    ]);
    for id in ["test.world_a", "test.world_b", "test.world_c"] {
        g.cast(id);
        assert_eq!(g.board_ids(), [id]);
    }
}

/// REQ-SBA-001, CR 704.5k, 205.4b: the time counts from gaining the supertype, not from
/// entering the battlefield.
#[test]
fn req_sba_001_older_permanent_that_becomes_world_later_stays() {
    let lever = card(
        "test.lever",
        &["Artifact"],
        None,
        vec![act(
            "pull",
            free(),
            json!([{"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"PERMANENT"},"effects":[
                {"type":"CHAR","layer":"4","affected":creatures(),
                 "modification":{"op":"ADD_TYPES","supertypes":["World"]}}]}]),
        )],
    );
    let mut g = Game::new(vec![bear(), lever, world("test.world_a", vec![])]);
    g.cast("test.ref_bear");
    g.cast("test.lever");
    g.cast("test.world_a");
    assert_eq!(
        g.board_ids(),
        ["test.lever", "test.ref_bear", "test.world_a"]
    );
    g.activate("pull");
    assert_eq!(g.board_ids(), ["test.lever", "test.ref_bear"]);
}

/// REQ-SBA-001, CR 704.5k: permanents that gain the supertype together tie, so all go.
#[test]
fn req_sba_001_simultaneous_world_permanents_all_go() {
    let lever = card(
        "test.lever",
        &["Artifact"],
        None,
        vec![act(
            "pull",
            free(),
            json!([{"op":"MOVE","objects":{"zones":["HAND"],"pred":"HAS_SUPERTYPE",
                "value":{"name":"World"}},"toZone":"BATTLEFIELD"}]),
        )],
    );
    let mut g = Game::new(vec![
        lever,
        world("test.world_a", vec![]),
        world("test.world_b", vec![]),
    ]);
    g.cast("test.lever");
    g.activate("pull");
    assert_eq!(g.board_ids(), ["test.lever"]);
    let graveyard = g.view()["zones"]["graveyards"].to_string();
    assert!(graveyard.contains("test.world_a") && graveyard.contains("test.world_b"));
}

/// REQ-SBA-001, CR 704.5k: permanents one ability puts onto the battlefield one after the other
/// do not tie, although no state-based actions are checked between them.
#[test]
fn req_sba_001_world_permanents_in_sequence_do_not_tie() {
    let put = |ty: &str| {
        json!({"op":"MOVE","objects":{"zones":["HAND"],"pred":"HAS_CARD_TYPE",
            "value":{"name":ty}},"toZone":"BATTLEFIELD"})
    };
    let lever = card(
        "test.lever",
        &["Artifact"],
        None,
        vec![act(
            "pull",
            free(),
            json!([put("Enchantment"), put("Artifact")]),
        )],
    );
    let mut second = world("test.world_b", vec![]);
    second.faces[0].card_types = vec!["Artifact".into()];
    let mut g = Game::new(vec![
        lever,
        world("test.world_a", vec![]),
        second.seal().unwrap(),
    ]);
    g.cast("test.lever");
    g.activate("pull");
    assert_eq!(g.board_ids(), ["test.lever", "test.world_b"]);
}
