// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-ING-008, issue #501: a card that can't be in a deck, such as a token or a dungeon, is
//! refused with a deck issue that names the card, the section and the entry (CR 111.1, 309.2), so
//! that no match fails later. Synthetic cards only.

#[path = "spec_api_support.rs"]
mod support;

use fineprint_core::api::{ApiError, IRulesEngine, RulesEngine};
use fineprint_core::format::{
    BanList, BanListRef, BanListSource, CardCatalog, CardFacts, DeckIssue, DeckIssueCode,
    DeckSubmission, DeckValidationResult, FormatConfig, preset, validate_deck,
};
use fineprint_dsl::card::{CardDefinitionDSL, FaceKind, LayoutBehavior};
use std::collections::BTreeMap;
use support::*;

macro_rules! fixture {
    ($name:literal) => {
        def(include_str!(concat!(
            "../../../tests/fixtures/cards/",
            $name
        )))
    };
}

struct Cards(BTreeMap<String, CardDefinitionDSL>);
impl CardCatalog for Cards {
    fn card_facts(&self, id: &str) -> Option<CardFacts> {
        Some(CardFacts {
            support_status: self.0.get(id)?.support_status,
            digital_only: false,
            is_basic_land: id == LAND,
        })
    }
    fn definition(&self, id: &str) -> Option<&CardDefinitionDSL> {
        self.0.get(id)
    }
}
struct NoLists;
impl BanListSource for NoLists {
    fn ban_list(&self, _: &BanListRef) -> Option<&BanList> {
        None
    }
}

const LAND: &str = "test.basic_plains";

fn land() -> CardDefinitionDSL {
    fixture!("demo/basic_plains.json")
}
/// A card of each kind that stands outside a deck.
fn outsiders() -> Vec<CardDefinitionDSL> {
    let token = fixture!("demo/drone_token.json");
    let mut double = token.clone();
    double.card_def_id = "test.double_token".into();
    double.layout = LayoutBehavior::DfcToken;
    let mut back = double.faces[0].clone();
    back.face_kind = FaceKind::Back;
    double.faces.push(back);
    let mut emblem = token.clone();
    emblem.card_def_id = "test.emblem".into();
    emblem.faces[0].card_types = vec!["Emblem".into()];
    vec![
        token,
        double.seal().unwrap(),
        emblem.seal().unwrap(),
        fixture!("sba/sba_dungeon.json"),
        fixture!("layouts/visit_every_roll.json"),
        fixture!("layouts/persona_bonus.json"),
        fixture!("layouts/intrigue_bonus.json"),
        fixture!("layouts/plane_empty.json"),
        fixture!("layouts/scheme_once.json"),
    ]
}
fn format(id: &str) -> FormatConfig {
    let mut f = preset(id).unwrap();
    f.banlist_ref = None;
    f
}
/// 60 cards with `id` as the second entry of the main deck or of the sideboard.
fn with(id: &str, sideboard: bool) -> DeckSubmission {
    let mut d = deck(&[(LAND, 59), (id, 1)]);
    if sideboard {
        d = deck(&[(LAND, 60)]);
        d.sideboard = deck(&[(LAND, 1), (id, 1)]).main;
    }
    d
}
fn about<'a>(r: &'a DeckValidationResult, id: &str) -> Vec<&'a DeckIssue> {
    let named = |i: &&DeckIssue| i.card_def_id.as_deref() == Some(id);
    r.errors.iter().filter(named).collect()
}

/// REQ-ING-008, CR 111.1, 309.2: every such card is refused in both sections, by name.
#[test]
fn req_ing_008_cards_that_stand_outside_a_deck_are_deck_issues() {
    let cards = outsiders();
    let all = cards.iter().cloned().chain([land()]);
    let catalog = Cards(all.map(|c| (c.card_def_id.clone(), c)).collect());
    let f = format("core-duel");
    let plain = validate_deck(&deck(&[(LAND, 60)]), &f, &catalog, &NoLists);
    assert!(plain.valid, "control: {plain:?}");
    for card in &cards {
        let id = &card.card_def_id;
        for sideboard in [false, true] {
            let r = validate_deck(&with(id, sideboard), &f, &catalog, &NoLists);
            assert!(!r.valid, "{id}, sideboard {sideboard}: {r:?}");
            let named = about(&r, id);
            assert!(!named.is_empty(), "{id}, sideboard {sideboard}: {r:?}");
            assert!(named.iter().all(|i| i.code == DeckIssueCode::NotLegal));
        }
    }
    // The message says where the card is.
    for (id, sideboard, place) in [
        ("test.drone_token", false, "main deck (entry 2)"),
        ("test.drone_token", true, "sideboard (entry 2)"),
        ("test.sba_dungeon", false, "main deck (entry 2)"),
        ("test.sba_dungeon", true, "sideboard (entry 2)"),
    ] {
        let r = validate_deck(&with(id, sideboard), &f, &catalog, &NoLists);
        let named = about(&r, id);
        assert_eq!(named.len(), 1, "{r:?}");
        assert!(named[0].message.contains(place), "{:?}", named[0]);
    }
}

/// REQ-ING-008: the engine refuses these decks before the match, with the same issues, whichever
/// seed would have drawn the card. The match starts without the card.
#[test]
fn req_ing_008_no_match_starts_with_a_token_or_a_dungeon() {
    let mut e = RulesEngine::new();
    let cards = vec![
        land(),
        fixture!("demo/drone_token.json"),
        fixture!("sba/sba_dungeon.json"),
    ];
    assert!(e.register_card_definitions(cards).rejected.is_empty());
    let f = format("core-duel");
    for id in ["test.drone_token", "test.sba_dungeon"] {
        for sideboard in [false, true] {
            let d = with(id, sideboard);
            let expected = e.validate_deck(&d, &f);
            assert!(!expected.valid);
            for seed in [0, 10, 16] {
                let config = config_with(f.clone(), vec![d.clone(); 2]);
                match e.create_match(config, seed) {
                    Err(ApiError::InvalidDeck(r)) => assert_eq!(r, expected),
                    other => panic!("{id}, sideboard {sideboard}, seed {seed}: {other:?}"),
                }
            }
        }
    }
    let config = config_with(f, vec![deck(&[(LAND, 60)]); 2]);
    e.create_match(config, 10).expect("the control starts");
}

/// REQ-ING-008, CR 902.2: a persona stays legal in the sideboard of its own format, and only
/// there.
#[test]
fn req_ing_008_a_persona_stays_legal_where_it_is_submitted() {
    let persona = fixture!("layouts/persona_bonus.json");
    let id = persona.card_def_id.clone();
    let cards = [land(), persona].map(|c| (c.card_def_id.clone(), c));
    let catalog = Cards(cards.into());
    let f = format("persona");
    let mut d = deck(&[(LAND, 60)]);
    d.sideboard = deck(&[(&id, 1)]).main;
    let r = validate_deck(&d, &f, &catalog, &NoLists);
    assert!(r.valid, "{r:?}");
    let r = validate_deck(&with(&id, false), &f, &catalog, &NoLists);
    assert_eq!(about(&r, &id).len(), 1, "{r:?}");
}
