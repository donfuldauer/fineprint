// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Created tokens enter with their intrinsic loyalty or defense counters and a protector
//! (REQ-SBA-001, REQ-SUB-001, REQ-OBJ-002, REQ-DSL-010, REQ-CORE-001; CR 306.5b, 310.4b),
//! through the public API.

#[path = "spec_api_siege_defeat_support.rs"]
mod support;
// The match of the catalog tokens registers a definition that is in no deck.
#[allow(clippy::duplicate_mod)]
#[path = "spec_api_support.rs"]
mod base;

use fineprint_base::ids::PlayerId;
use fineprint_core::api::{IRulesEngine, RulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse as R, PendingChoiceRequest};
use fineprint_dsl::card::{CardDefinitionDSL, LayoutBehavior};
use serde_json::{Value, json};
use support::*;

const P3: PlayerId = PlayerId::new(3);
const BATTLE: &str = "test.field";
const LUMINARY: &str = "test.guide";

// ---------------------------------------------------------------------------------------------
// Cards and effects.

/// A single-faced battle without a battle type (its protector is its controller).
fn plain_battle(id: &str, defense: u32) -> CardDefinitionDSL {
    battle(id, &[], Some(defense), "{0}", json!([]))
}

/// A single-faced Luminary.
fn luminary(id: &str, loyalty: u32) -> CardDefinitionDSL {
    let mut c = card(id, "Luminary", &[], "{0}", json!([]));
    c.faces[0].loyalty = Some(loyalty.into());
    c.seal().unwrap()
}

/// Doubles every counter put on a permanent.
fn doubler() -> CardDefinitionDSL {
    card(
        "test.doubler",
        "Enchantment",
        &[],
        "{0}",
        json!([{"kind": "REPLACEMENT", "abilityId": "double", "functionsIn": ["BATTLEFIELD"],
            "match": {"event": "COUNTERS_PUT", "affected": {"pred": "IS_CARD_OR_TOKEN"},
                "filters": {}},
            "replaceWith": [{"op": "MODIFY_EVENT", "set": {"multiply": 2}}]}]),
    )
}

/// The nontoken permanents of card type `kind`.
fn originals(kind: &str) -> Value {
    json!({"zones": ["BATTLEFIELD"], "op": "AND", "conditions": [
        {"pred": "HAS_CARD_TYPE", "value": {"name": kind}},
        {"op": "NOT", "condition": {"pred": "IS_TOKEN"}}]})
}
fn copy_of(kind: &str) -> Value {
    json!({"op": "CREATE_COPY_TOKEN", "of": originals(kind)})
}
fn copy_except(kind: &str, except: Value) -> Value {
    json!({"op": "CREATE_COPY_TOKEN", "of": originals(kind), "except": except})
}
fn remove(kind: &str, counter: &str, n: i64) -> Value {
    json!({"op": "REMOVE_COUNTERS", "objects": originals(kind), "kind": counter, "count": lit(n)})
}
fn put(kind: &str, counter: &str, n: i64) -> Value {
    json!({"op": "PUT_COUNTERS", "objects": originals(kind), "kind": counter, "count": lit(n)})
}

/// Player 1 has cast the console and each of `cast`; everyone holds the whole deck.
fn start(seats: usize, cards: Vec<CardDefinitionDSL>, cast: &[&str]) -> Table {
    let list: Vec<_> = cards.into_iter().map(|c| (c, 1)).collect();
    let mut t = table_of(&list, seats, 7);
    t.act(CONSOLE, None);
    for id in cast {
        t.act(id, None);
    }
    t
}

/// With three seats the first player draws on turn one, so one card is left to draw.
fn table_of(cards: &[(CardDefinitionDSL, u32)], seats: usize, seed: u64) -> Table {
    Table::seeded(cards, seats, u32::from(seats > 2), seed)
}

/// Activates a console ability and resolves everything; gives the questions asked.
fn run(t: &mut Table, ability: &str) -> Vec<PendingChoiceRequest> {
    t.begin(CONSOLE, Some(ability));
    settle(t, true)
}

/// [`run`], answering every protector question with `protector`.
fn run_choosing(t: &mut Table, ability: &str, protector: PlayerId) -> Vec<PendingChoiceRequest> {
    t.begin(CONSOLE, Some(ability));
    let mut asked = vec![];
    while let Some(q) = question(t) {
        if matches!(q.payload, ChoicePayload::ChoosePlayer { .. }) {
            submit(t, R::SubmitPlayer { player: protector });
        } else {
            submit(t, sensible(&q, true));
        }
        asked.push(q);
        assert!(asked.len() < 40, "endless questions: {asked:?}");
    }
    asked
}

fn player_questions(asked: &[PendingChoiceRequest]) -> Vec<(PlayerId, Vec<PlayerId>)> {
    asked
        .iter()
        .filter_map(|q| match &q.payload {
            ChoicePayload::ChoosePlayer { players } => Some((q.chooser, players.clone())),
            _ => None,
        })
        .collect()
}

fn board(t: &Table) -> Vec<Value> {
    t.view()["zones"]["battlefield"].as_array().unwrap().clone()
}
/// The permanents on the battlefield that are not in `before`.
fn newcomers(t: &Table, before: &[Value]) -> Vec<Value> {
    board(t)
        .into_iter()
        .filter(|o| !before.iter().any(|b| b["objectId"] == o["objectId"]))
        .collect()
}
/// The one permanent that `ability` created.
fn created(t: &mut Table, ability: &str) -> Value {
    let before = board(t);
    run(t, ability);
    let mut new = newcomers(t, &before);
    assert_eq!(new.len(), 1, "one token: {new:?}");
    new.remove(0)
}
/// The counters of the permanent with this definition.
fn counters_of(t: &Table, id: &str) -> Value {
    let all = board(t);
    let o = all.iter().find(|o| o["cardDefId"] == id);
    o.unwrap_or_else(|| panic!("no {id}: {all:?}"))["counters"].clone()
}
fn name(o: &Value) -> &str {
    o["evaluatedCharacteristics"]["name"].as_str().unwrap_or("")
}

// ---------------------------------------------------------------------------------------------
// Requirements 1 to 4.

/// REQ-SBA-001, REQ-SUB-001. CR 310.4b, 707.2, 707.6, 310.12a: the copy of a Siege with one
/// defense counter left enters with its printed three, survives state-based actions and gets a
/// protector chosen by its controller.
#[test]
fn req_sub_001_battle_copy_enters_with_printed_defense_and_a_protector() {
    let cards = vec![
        siege_front(SIEGE),
        console(&[
            deploy(),
            ("pull", json!([remove("Battle", "defense", 2)])),
            ("copy", json!([copy_of("Battle")])),
        ]),
    ];
    let mut t = start(3, cards, &[]);
    run(&mut t, "deploy");
    run(&mut t, "pull");
    assert_eq!(counters_of(&t, SIEGE), json!({"defense": 1}));
    let before = board(&t);
    let asked = run_choosing(&mut t, "copy", P3);
    let new = newcomers(&t, &before);
    assert_eq!(new.len(), 1, "the token stays: {new:?}");
    assert_eq!(new[0]["counters"], json!({"defense": 3}), "{}", new[0]);
    assert_eq!(new[0]["controllerId"], "PLAYER_1");
    assert_eq!(player_questions(&asked), [(P1, vec![P2, P3])]);
    assert_eq!(counters_of(&t, SIEGE), json!({"defense": 1}));
}

/// REQ-SBA-001, REQ-SUB-001. CR 306.5b, 707.2: the copy of a Luminary on one loyalty enters with
/// the printed four.
#[test]
fn req_sub_001_luminary_copy_enters_with_printed_loyalty() {
    let cards = vec![
        luminary(LUMINARY, 4),
        console(&[
            ("deploy", json!([put_from_hand(you(), "Luminary")])),
            ("pull", json!([remove("Luminary", "loyalty", 3)])),
            ("copy", json!([copy_of("Luminary")])),
        ]),
    ];
    let mut t = start(2, cards, &[]);
    run(&mut t, "deploy");
    run(&mut t, "pull");
    assert_eq!(counters_of(&t, LUMINARY), json!({"loyalty": 1}));
    let token = created(&mut t, "copy");
    assert_eq!(token["counters"], json!({"loyalty": 4}), "{token}");
}

/// REQ-SUB-001. CR 614.16: a counter doubler applies to the counters a copy token enters with.
#[test]
fn req_sub_001_doubler_applies_to_copy_token_entry_counters() {
    for (card_def, kind, counter) in [
        (luminary(LUMINARY, 3), "Luminary", "loyalty"),
        (plain_battle(BATTLE, 3), "Battle", "defense"),
    ] {
        let id = card_def.card_def_id.clone();
        let cards = vec![
            card_def,
            doubler(),
            console(&[
                ("deploy", json!([put_from_hand(you(), kind)])),
                ("copy", json!([copy_of(kind)])),
            ]),
        ];
        let mut t = start(2, cards, &[]);
        run(&mut t, "deploy");
        t.act("test.doubler", None);
        assert_eq!(counters_of(&t, &id), json!({counter: 3}));
        let token = created(&mut t, "copy");
        assert_eq!(token["counters"], json!({counter: 6}), "{token}");
    }
}

/// REQ-SBA-001. CR 310.12a: in a three-player game the controller of a Siege token is offered the
/// opponents only, and the answer is accepted.
#[test]
fn req_sba_001_siege_token_protector_is_chosen_among_opponents() {
    for protector in [P2, P3] {
        let cards = vec![
            siege_front(SIEGE),
            console(&[deploy(), ("copy", json!([copy_of("Battle")]))]),
        ];
        let mut t = start(3, cards, &[]);
        run(&mut t, "deploy");
        let before = board(&t);
        let asked = run_choosing(&mut t, "copy", protector);
        assert_eq!(player_questions(&asked), [(P1, vec![P2, P3])]);
        let new = newcomers(&t, &before);
        assert_eq!(new.len(), 1, "{new:?}");
        assert_eq!(new[0]["counters"], json!({"defense": 3}));
    }
}

// ---------------------------------------------------------------------------------------------
// Requirements 5 and 6.

/// An enchantment that gains 10 life when a token with at least `n` `counter` counters enters and
/// 1000 when a token with none of them enters.
fn entry_watcher(counter: &str, n: i64) -> CardDefinitionDSL {
    let watch = |id: &str, predicate: Value, gained: i64| {
        json!({"kind": "TRIGGERED", "abilityId": id, "trigger": {"mode": "EVENT",
            "event": {"kind": "ENTERS", "subject": {"zones": ["BATTLEFIELD"], "op": "AND",
                "conditions": [{"pred": "IS_TOKEN"}, predicate]}}},
            "effect": [gain(gained)]})
    };
    card(
        "test.watcher",
        "Enchantment",
        &[],
        "{0}",
        json!([
            watch(
                "full",
                json!({"pred": "HAS_COUNTER", "kind": counter, "cmp": "GE", "value": lit(n)}),
                10
            ),
            watch(
                "bare",
                json!({"op": "NOT", "condition": {"pred": "HAS_COUNTER", "kind": counter}}),
                1000
            ),
        ]),
    )
}

/// REQ-SBA-001. CR 603.6a, 603.6d: an enters trigger sees the counters already on the token.
#[test]
fn req_sba_001_enters_triggers_see_the_token_counters() {
    for (card_def, kind, counter) in [
        (luminary(LUMINARY, 3), "Luminary", "loyalty"),
        (plain_battle(BATTLE, 3), "Battle", "defense"),
    ] {
        let cards = vec![
            card_def,
            entry_watcher(counter, 3),
            console(&[
                ("deploy", json!([put_from_hand(you(), kind)])),
                ("copy", json!([copy_of(kind)])),
            ]),
        ];
        let mut t = start(2, cards, &["test.watcher"]);
        run(&mut t, "deploy");
        let life = t.life(1);
        run(&mut t, "copy");
        // The activation costs 1 life.
        assert_eq!(t.life(1), life - 1 + 10, "{kind}");
    }
}

/// REQ-CORE-001. Two copy tokens created by one instruction each get their own printed number.
#[test]
fn req_core_001_two_copy_tokens_at_once_each_get_their_counters() {
    let cards = vec![
        plain_battle(BATTLE, 3),
        plain_battle("test.other_field", 5),
        console(&[deploy(), ("copy", json!([copy_of("Battle")]))]),
    ];
    let mut t = start(2, cards, &[]);
    run(&mut t, "deploy");
    let before = board(&t);
    run(&mut t, "copy");
    let mut got: Vec<(String, Value)> = newcomers(&t, &before)
        .iter()
        .map(|o| (name(o).to_owned(), o["counters"].clone()))
        .collect();
    got.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        got,
        [
            (BATTLE.to_owned(), json!({"defense": 3})),
            ("test.other_field".to_owned(), json!({"defense": 5})),
        ]
    );
}

// ---------------------------------------------------------------------------------------------
// Requirement 7.

/// A double-faced card: `front`, and `back` as its back face.
fn two_faced(front: CardDefinitionDSL, back: CardDefinitionDSL) -> CardDefinitionDSL {
    double(front, back, LayoutBehavior::DfcNonmodal)
}

/// Deploys a `kind` card, applies `turn`, then copies the permanent of type `up` and gives the
/// token.
fn double_faced_copy(card_def: CardDefinitionDSL, kind: &str, turn: Value, up: &str) -> Value {
    let cards = vec![
        card_def,
        console(&[
            ("deploy", json!([put_from_hand(you(), kind)])),
            ("turn", turn),
            ("copy", json!([copy_of(up)])),
        ]),
    ];
    let mut t = start(2, cards, &[]);
    run(&mut t, "deploy");
    run(&mut t, "turn");
    created(&mut t, "copy")
}

/// REQ-OBJ-002. CR 707.8a, 306.5b: a copy of a permanent with its Luminary back face up enters
/// back face up with the back face's loyalty.
#[test]
fn req_obj_002_back_face_luminary_uses_back_loyalty() {
    let card_def = two_faced(
        card("test.two", "Creature", &[], "{0}", json!([])),
        luminary("test.back", 5),
    );
    let turn = json!([{"op": "TRANSFORM", "objects": originals("Creature")},
        put("Luminary", "loyalty", 1)]);
    let token = double_faced_copy(card_def, "Creature", turn, "Luminary");
    assert_eq!(name(&token), "test.back");
    assert_eq!(token["counters"], json!({"loyalty": 5}), "{token}");
}

/// REQ-OBJ-002. CR 707.8a, 310.4b: a back-face battle uses the back face's defense, not the
/// front face's loyalty.
#[test]
fn req_obj_002_back_face_battle_uses_back_defense() {
    let card_def = two_faced(luminary("test.two", 4), plain_battle("test.back", 2));
    let turn = json!([{"op": "TRANSFORM", "objects": originals("Luminary")},
        put("Battle", "defense", 1)]);
    let token = double_faced_copy(card_def, "Luminary", turn, "Battle");
    assert_eq!(name(&token), "test.back");
    assert_eq!(token["counters"], json!({"defense": 2}), "{token}");
}

/// REQ-OBJ-002. CR 707.8a: a back face that is neither a battle nor a Luminary gets no counters,
/// whatever the front face prints.
#[test]
fn req_obj_002_back_face_creature_gets_no_counters() {
    for (front, kind) in [
        (luminary("test.two", 4), "Luminary"),
        (plain_battle("test.two", 3), "Battle"),
    ] {
        let card_def = two_faced(front, card("test.back", "Creature", &[], "{0}", json!([])));
        let turn = json!([{"op": "TRANSFORM", "objects": originals(kind)}]);
        let token = double_faced_copy(card_def, kind, turn, "Creature");
        assert_eq!(name(&token), "test.back");
        assert_eq!(token["counters"], json!({}), "{token}");
    }
}

/// REQ-OBJ-002. CR 707.8a: with the front face up, the front face's number is used.
#[test]
fn req_obj_002_front_face_up_uses_front_number() {
    for (front, back, kind, expected) in [
        (
            plain_battle("test.two", 3),
            luminary("test.back", 5),
            "Battle",
            json!({"defense": 3}),
        ),
        (
            luminary("test.two", 4),
            plain_battle("test.back", 2),
            "Luminary",
            json!({"loyalty": 4}),
        ),
    ] {
        let token = double_faced_copy(two_faced(front, back), kind, json!([]), kind);
        assert_eq!(name(&token), "test.two");
        assert_eq!(token["counters"], expected, "{token}");
    }
}

// ---------------------------------------------------------------------------------------------
// Requirements 8 and 9. The DSL has no copy exception for loyalty or defense values, so "the copy
// has loyalty (defense) N" cannot be expressed; only the card types can be changed.

/// Deploys a `kind` card and runs `effect`; gives what it created.
fn exception_copy(card_def: CardDefinitionDSL, kind: &str, effect: Value) -> Vec<Value> {
    let cards = vec![
        card_def,
        console(&[
            ("deploy", json!([put_from_hand(you(), kind)])),
            ("copy", json!([effect])),
        ]),
    ];
    let mut t = start(3, cards, &[]);
    run(&mut t, "deploy");
    let before = board(&t);
    let asked = run(&mut t, "copy");
    assert!(player_questions(&asked).is_empty(), "{asked:?}");
    newcomers(&t, &before)
}

/// REQ-DSL-010. CR 707.9b: a battle or Luminary copied as something else gets no counters, and no
/// protector is asked for.
#[test]
fn req_dsl_010_copy_that_loses_the_type_gets_no_counters() {
    for (card_def, kind) in [
        (plain_battle(BATTLE, 3), "Battle"),
        (luminary(LUMINARY, 4), "Luminary"),
    ] {
        let effect = copy_except(kind, json!({"cardTypes": ["Artifact"], "subtypes": []}));
        let new = exception_copy(card_def, kind, effect);
        assert_eq!(new.len(), 1, "{new:?}");
        assert_eq!(new[0]["counters"], json!({}), "{}", new[0]);
    }
}

/// REQ-DSL-010. CR 707.9b, 310.4b, 306.5b: a type added to the copy keeps the printed number of
/// the type it had.
#[test]
fn req_dsl_010_copy_with_an_added_type_keeps_its_counters() {
    for (card_def, kind, added, expected) in [
        (
            plain_battle(BATTLE, 3),
            "Battle",
            "Artifact",
            json!({"defense": 3}),
        ),
        (
            luminary(LUMINARY, 4),
            "Luminary",
            "Artifact",
            json!({"loyalty": 4}),
        ),
    ] {
        let effect = copy_except(kind, json!({"addCardTypes": [added]}));
        let new = exception_copy(card_def, kind, effect);
        assert_eq!(new.len(), 1, "{new:?}");
        assert_eq!(new[0]["counters"], expected, "{}", new[0]);
    }
}

/// REQ-DSL-010. CR 707.9b: an artifact copied with the Battle or Luminary type added has no
/// printed number: the tokens enter with no such counter and leave as state-based actions.
#[test]
fn req_dsl_010_added_battle_type_has_no_printed_defense() {
    for (added, counter) in [("Battle", "defense"), ("Luminary", "loyalty")] {
        let cards = vec![
            card("test.thing", "Artifact", &[], "{0}", json!([])),
            entry_watcher(counter, 1),
            console(&[(
                "copy",
                json!([copy_except("Artifact", json!({"addCardTypes": [added]}))]),
            )]),
        ];
        let mut t = start(2, cards, &["test.watcher", "test.thing"]);
        // The console is an artifact too, so two copies are made.
        let (life, before) = (t.life(1), board(&t));
        run(&mut t, "copy");
        assert_eq!(t.life(1), life - 1 + 2000, "both bare tokens entered");
        assert!(newcomers(&t, &before).is_empty(), "{:?}", board(&t));
    }
}

/// REQ-OBJ-002. CR 708.2: a copy of a face-down battle or Luminary has no defense or loyalty
/// counters.
#[test]
fn req_obj_002_copy_of_face_down_original_gets_no_counters() {
    for (card_def, kind) in [
        (plain_battle(BATTLE, 3), "Battle"),
        (luminary(LUMINARY, 4), "Luminary"),
    ] {
        let hide = json!([{"op": "TURN_FACE_DOWN", "objects": originals(kind)}]);
        let token = double_faced_copy(card_def, kind, hide, "Creature");
        assert_eq!(token["counters"], json!({}), "{token}");
    }
}

// ---------------------------------------------------------------------------------------------
// Requirement 10.

/// A two-player match whose only deck card is `maker`; `token` is registered and in no deck.
fn table_with_unlisted(maker: CardDefinitionDSL, token: CardDefinitionDSL) -> Table {
    let mut engine = RulesEngine::new();
    let id = maker.card_def_id.clone();
    let report = engine.register_card_definitions(vec![maker, token]);
    assert!(report.rejected.is_empty(), "{report:?}");
    let mut config = base::cfg();
    config.format.banlist_ref = None;
    config.format.deck.min_main = 1;
    config.format.starting_hand_size = 1;
    config.starting_player = Some(P1);
    config.decks = vec![base::deck(&[(id.as_str(), 1)]); 2];
    let session = base::start(&mut engine, config, 7);
    let mut t = Table {
        engine,
        session,
        asked: vec![],
        accept: true,
    };
    t.advance_to(1, "MAIN");
    t
}

/// REQ-DSL-010. CR 111.3, 310.4b, 306.5b: a catalog token enters with its printed defense or
/// loyalty.
#[test]
fn req_dsl_010_catalog_token_enters_with_printed_number() {
    for (mut token_def, expected) in [
        (plain_battle("test.tok_field", 2), json!({"defense": 2})),
        (luminary("test.tok_guide", 2), json!({"loyalty": 2})),
    ] {
        token_def.layout = LayoutBehavior::Token;
        let token_def = token_def.seal().unwrap();
        let id = token_def.card_def_id.clone();
        let mut maker = console(&[(
            "make",
            json!([{"op": "CREATE_TOKEN", "tokenDef": id, "count": lit(2)}]),
        )]);
        maker.related_tokens = Some(vec![id.clone()]);
        // One token definition that is never in a deck.
        let maker = maker.seal().unwrap();
        let mut t = table_with_unlisted(maker, token_def);
        t.act(CONSOLE, None);
        let before = board(&t);
        run(&mut t, "make");
        let new = newcomers(&t, &before);
        assert_eq!(new.len(), 2, "{new:?}");
        for o in new {
            assert_eq!(o["counters"], expected, "{o}");
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Requirement 11.

/// REQ-CORE-001. The same seeded game with the same answers gives the same state and questions.
#[test]
fn req_core_001_token_entry_is_deterministic() {
    let game = || {
        let cards = [
            (siege_front(SIEGE), 1),
            (luminary(LUMINARY, 4), 1),
            (
                console(&[
                    deploy(),
                    ("guide", json!([put_from_hand(you(), "Luminary")])),
                    ("copy", json!([copy_of("Battle"), copy_of("Luminary")])),
                ]),
                1,
            ),
        ];
        let mut t = table_of(&cards, 3, 41);
        t.act(CONSOLE, None);
        run(&mut t, "deploy");
        run(&mut t, "guide");
        let asked = run_choosing(&mut t, "copy", P3);
        (t.view(), player_questions(&asked), board(&t).len())
    };
    let first = game();
    assert_eq!(
        first.2, 5,
        "console, two originals, two tokens: {}",
        first.0
    );
    assert_eq!(first, game());
}
