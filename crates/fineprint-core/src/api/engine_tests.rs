// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Unit tests of the engine API (REQ-API-001, REQ-API-002, REQ-ARCH-000). Synthetic cards
//! only (R5).

use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_base::prng::ALGORITHM_ID;
use fineprint_dsl::card::{DSL_VERSION, Legality, SupportStatus};

use super::test_support::{
    BLACK, BLUE, GREEN, P1, P2, RED, WHITE, config, deck_of, defs, engine, format, mixed_deck,
    play, play_out, scripted, started, variant,
};
use super::{
    ApiError, CardDatabaseArtifact, GameOverReason, IRulesEngine, MAX_LIBRARY_CARDS, MatchConfig,
    MatchSessionId, ParityLevel, PlayerAction, PriorityYieldConfig, RulesEngine, Viewer,
    YieldPoint,
};
use crate::choice::{ChoiceResponse, ChoiceType, RequestId};
use crate::events::{GameEvent, Step};
use crate::format::{BanList, DeckIssueCode, PolicyAction, RULES_BASELINE, TimeoutPolicy};

/// The engine is a plain value a host can move between threads.
fn assert_send<T: Send>() {}

/// REQ-API-001: `RulesEngine` is `Send` and `Default`.
#[test]
fn req_api_001_engine_is_send_and_default() {
    assert_send::<RulesEngine>();
    let e = RulesEngine::default();
    assert_eq!(e.engine_info(), RulesEngine::new().engine_info());
    assert!(format!("{e:?}").contains("RulesEngine"));
}

// -------------------------------------------------------------------------------------------
// engine_info, registration, coverage (REQ-ARCH-000)
// -------------------------------------------------------------------------------------------

/// REQ-ARCH-000, REQ-API-002: the four replay-header values, parity and coverage reported
/// separately, stable across calls and engines.
#[test]
fn req_arch_000_engine_info_values_and_stability() {
    let e = RulesEngine::new();
    let info = e.engine_info();
    assert_eq!(info.engine_version, env!("CARGO_PKG_VERSION"));
    assert_eq!(info.rules_baseline, RULES_BASELINE);
    assert_eq!(info.dsl_schema_version, DSL_VERSION);
    assert_eq!(info.prng_algorithm_id, ALGORITHM_ID);
    assert!(info.extensions.is_empty());
    assert_eq!(info.rules_parity.level, ParityLevel::Partial);
    assert_eq!(info.rules_parity.baseline, RULES_BASELINE);
    assert!(!info.rules_parity.not_implemented.is_empty());
    assert!(!info.card_coverage.database_loaded);
    assert_eq!(info.card_coverage.cards_total, 0);
    assert_eq!(e.engine_info(), info);
    assert_eq!(RulesEngine::new().engine_info(), info);
    // Parity does not depend on the cards; coverage does.
    let loaded = engine().engine_info();
    assert_eq!(loaded.rules_parity, info.rules_parity);
    assert_ne!(loaded.card_coverage, info.card_coverage);
}

/// REQ-ARCH-000, R11: registration verifies hashes, refuses tampered, conflicting, empty-id
/// and bad-version definitions atomically, and reports coverage by support status.
#[test]
fn req_arch_000_registration_and_coverage() {
    let mut e = RulesEngine::new();
    let report = e.register_card_definitions(defs());
    assert_eq!(report.accepted, vec![GREEN, RED, BLUE, WHITE, BLACK]);
    assert!(report.rejected.is_empty());
    // Loose definitions count in the totals but are not a database (REQ-ARCH-000).
    assert!(!report.coverage.database_loaded);
    assert_eq!(report.coverage.cards_total, 5);
    assert_eq!(report.coverage.auto_parsed, 5);
    assert_eq!(report.coverage.verified, 0);

    // Tampered: the content changed but the hash did not.
    let mut tampered = variant("test.tampered", SupportStatus::AutoParsed);
    tampered.faces[0].name = "test.other".to_owned();
    // Conflicting: the same id as a registered card with another hash.
    let conflicting = {
        let mut d = defs().remove(0);
        d.digital_only = true;
        d.seal().expect("seals")
    };
    let mut empty = variant("test.x", SupportStatus::AutoParsed);
    empty.card_def_id = String::new();
    let mut bad_version = variant("test.bad_version", SupportStatus::AutoParsed);
    bad_version.dsl_version = "9.0".to_owned();
    let partial = variant("test.partial", SupportStatus::Partial);
    let unsupported = variant("test.unsupported", SupportStatus::Unsupported);
    let same_again = defs().remove(1);
    let before = e.engine_info();
    let report = e.register_card_definitions(vec![
        tampered,
        conflicting,
        empty,
        bad_version,
        partial,
        unsupported,
        same_again,
    ]);
    assert_eq!(
        report.accepted,
        vec!["test.partial", "test.unsupported", RED]
    );
    let refused: Vec<&str> = report
        .rejected
        .iter()
        .map(|r| r.card_def_id.as_str())
        .collect();
    assert_eq!(
        refused,
        vec!["test.tampered", GREEN, "", "test.bad_version"]
    );
    assert!(report.rejected.iter().all(|r| !r.reason.is_empty()));
    assert!(
        report.rejected[1]
            .reason
            .contains("different definitionHash")
    );
    let c = report.coverage;
    assert_eq!(
        (
            c.cards_total,
            c.auto_parsed,
            c.partial,
            c.unsupported,
            c.verified
        ),
        (7, 5, 1, 1, 0)
    );
    assert_eq!(e.engine_info().card_coverage, c);
    assert_eq!(e.engine_info().rules_parity, before.rules_parity);
    // The conflicting definition changed nothing: the registered one is not digital-only.
    let result = e.validate_deck(&deck_of(GREEN, 5), &format(TimeoutPolicy::AutoPass));
    assert!(result.valid, "{result:?}");
}

/// REQ-FMT-001, REQ-API-002, REQ-CORE-006. CR 103.2d and 123.2.
/// Sheets are catalog entries, never objects counted in a deck.
#[test]
fn req_fmt_001_sticker_sheet_pool_and_public_selection_replay() {
    use fineprint_dsl::card::{StatStickerDSL, StickerSheetDSL};
    let sheet = |n| {
        let mut d = variant(&format!("test.sheet{n}"), SupportStatus::AutoParsed);
        let names = [
            "First".into(),
            "Synthetic Marker".into(),
            format!("Index{n}"),
        ];
        let face = &mut d.faces[0];
        face.name = names.join(" ");
        face.card_types = vec!["Stickers".into()];
        face.power = None;
        face.toughness = None;
        face.mana_cost = None;
        face.subtypes.clear();
        face.abilities= ["FLYING","HASTE"].into_iter().map(|keyword|
            serde_json::from_value(serde_json::json!({"kind":"KEYWORD","abilityId":format!("test.{}",keyword.to_lowercase()),"keyword":keyword})).unwrap()
        ).collect();
        d.sticker_sheet = Some(StickerSheetDSL {
            names,
            art_count: 3,
            ability_split: 1,
            ability_costs: [2, 3],
            stats: [
                StatStickerDSL {
                    tickets: 2,
                    power: 2,
                    toughness: 4,
                },
                StatStickerDSL {
                    tickets: 4,
                    power: 6,
                    toughness: 6,
                },
            ],
        });
        d.seal().unwrap()
    };
    let mut e = engine();
    let mut bad = sheet(99);
    bad.sticker_sheet.as_mut().unwrap().ability_split = 2;
    let bad = bad.seal().unwrap();
    assert_eq!(e.register_card_definitions(vec![bad]).rejected.len(), 1);
    let sheets: Vec<_> = (0..10).map(sheet).collect();
    let ids: Vec<_> = sheets.iter().map(|d| d.card_def_id.clone()).collect();
    let report = e.register_card_definitions(sheets);
    assert!(report.rejected.is_empty(), "{report:?}");
    let mut cfg = config(TimeoutPolicy::AutoPass);
    assert!(!e.validate_deck(&deck_of(&ids[0], 5), &cfg.format).valid);
    let d = &mut cfg.decks[0];
    d.sticker_sheets = ids[..9].to_vec();
    assert!(!e.validate_deck(d, &cfg.format).valid);
    d.sticker_sheets.push(ids[0].clone());
    assert!(!e.validate_deck(d, &cfg.format).valid);
    d.sticker_sheets[9] = GREEN.to_string();
    assert!(!e.validate_deck(d, &cfg.format).valid);
    d.sticker_sheets = ids.clone();
    let result = e.validate_deck(d, &cfg.format);
    assert!(result.valid, "{result:?}");
    let game = e.create_match(cfg.clone(), 5).unwrap();
    let view = e.get_player_view(game, Viewer::Spectator).unwrap();
    assert_eq!(view.players[0].sticker_sheets, ids);
    let chosen = &view.players[0].chosen_sheets;
    assert_eq!(chosen.len(), 3);
    assert!(chosen.windows(2).all(|p| p[0] < p[1]));
    assert!(chosen.iter().all(|id| ids.contains(id)));
    assert!(view.players[1].chosen_sheets.is_empty());
    let bytes = e.serialize_state(game).unwrap();
    let replayed = e.deserialize_state(&bytes).unwrap();
    assert_eq!(
        e.get_player_view(replayed, Viewer::Player(P2))
            .unwrap()
            .players[0]
            .chosen_sheets,
        *chosen
    );
    cfg.format.deck.limited = true;
    assert!(!e.validate_deck(&cfg.decks[0], &cfg.format).valid);
    cfg.decks[0].sticker_sheets = vec![ids[1].clone(); 2];
    let limited = e.create_match(cfg, 5).unwrap();
    assert_eq!(
        e.get_omniscient_state(limited).unwrap().players[0].chosen_sheets,
        vec![ids[1].clone(); 2]
    );
}

/// REQ-API-002, REQ-ARCH-000: a database artifact registers its cards and marks the database
/// loaded even when it is empty.
#[test]
fn req_api_002_register_card_database() {
    let mut e = RulesEngine::new();
    let report = e.register_card_database(CardDatabaseArtifact::InMemory {
        database_version: "test-db-1".to_owned(),
        cards: Vec::new(),
    });
    assert!(report.accepted.is_empty());
    assert!(report.coverage.database_loaded);
    assert_eq!(report.coverage.cards_total, 0);
    let report = e.register_card_database(CardDatabaseArtifact::InMemory {
        database_version: "test-db-2".to_owned(),
        cards: defs(),
    });
    assert_eq!(report.accepted.len(), 5);
    assert_eq!(e.coverage().cards_total, 5);
}

// -------------------------------------------------------------------------------------------
// validate_deck (REQ-API-002)
// -------------------------------------------------------------------------------------------

/// REQ-API-002, REQ-ING-008: validate_deck delegates to format validation over the registered
/// definitions and the registered ban lists, and never mutates the engine.
#[test]
fn req_api_002_validate_deck() {
    let mut e = engine();
    let f = format(TimeoutPolicy::AutoPass);
    assert!(e.validate_deck(&deck_of(GREEN, 5), &f).valid);
    let small = e.validate_deck(&deck_of(GREEN, 4), &f);
    assert_eq!(small.errors[0].code, DeckIssueCode::MainTooSmall);
    let unknown = e.validate_deck(&deck_of("test.nothing", 5), &f);
    assert_eq!(unknown.errors[0].code, DeckIssueCode::UnknownCard);

    let mut banned = f.clone();
    banned.banlist_ref = Some("banlists/test@1".to_owned());
    let unavailable = e.validate_deck(&deck_of(GREEN, 5), &banned);
    assert_eq!(
        unavailable.errors[0].code,
        DeckIssueCode::BanListUnavailable
    );
    let list = |legality| BanList {
        name: "test".to_owned(),
        version: "1".to_owned(),
        entries: [(GREEN.to_owned(), legality)].into_iter().collect(),
    };
    e.register_ban_list(list(Legality::Legal));
    e.register_ban_list(list(Legality::Banned));
    let before = e.engine_info();
    let result = e.validate_deck(&deck_of(GREEN, 5), &banned);
    assert_eq!(result.errors.len(), 1);
    assert_eq!(result.errors[0].code, DeckIssueCode::Banned);
    assert!(e.validate_deck(&deck_of(RED, 5), &banned).valid);
    assert_eq!(e.engine_info(), before);

    // A basic land is exempt from the copy limit (read from the type line).
    let mut land = variant("test.basic_land", SupportStatus::AutoParsed);
    land.faces[0].supertypes = vec!["Basic".to_owned()];
    land.faces[0].card_types = vec!["Land".to_owned()];
    land.faces[0].power = None;
    land.faces[0].toughness = None;
    land.faces[0].mana_cost = None;
    let land = land.seal().expect("seals");
    assert!(e.register_card_definitions(vec![land]).rejected.is_empty());
    let mut strict = f.clone();
    strict.deck.max_copies = 1;
    assert!(
        e.validate_deck(&deck_of("test.basic_land", 5), &strict)
            .valid
    );
    assert!(!e.validate_deck(&deck_of(GREEN, 5), &strict).valid);
}

// -------------------------------------------------------------------------------------------
// create_match (REQ-API-002)
// -------------------------------------------------------------------------------------------

/// REQ-API-002, REQ-CORE-001: the same (config, seed) gives identical bytes and pending
/// choices; a different seed changes the shuffle.
#[test]
fn req_api_002_create_match_is_deterministic() {
    let mixed = MatchConfig {
        format: format(TimeoutPolicy::AutoPass),
        decks: vec![mixed_deck(), mixed_deck()],
        starting_player: Some(P1),
    };
    let mut a = engine();
    let mut b = engine();
    let ia = a.create_match(mixed.clone(), 7).expect("match");
    let ib = b.create_match(mixed.clone(), 7).expect("match");
    let ic = a.create_match(mixed.clone(), 7).expect("match");
    assert_eq!(ia, MatchSessionId(1));
    assert_eq!(ic, MatchSessionId(2));
    assert_eq!(
        a.serialize_state(ia).expect("save"),
        b.serialize_state(ib).expect("save")
    );
    assert_eq!(
        a.serialize_state(ia).expect("save"),
        a.serialize_state(ic).expect("save")
    );
    assert_eq!(a.get_pending_choice(ia), b.get_pending_choice(ib));
    assert_eq!(a.live_cards(ia, P1), b.live_cards(ib, P1));
    let (lib, hand) = a.live_cards(ia, P1);
    assert_eq!((lib.len(), hand.len()), (2, 3));
    // Over a few seeds, the shuffle differs from seed 7's at least once.
    let differs = (8..20).any(|seed| {
        let mut e = engine();
        let id = e.create_match(mixed.clone(), seed).expect("match");
        e.live_cards(id, P1) != a.live_cards(ia, P1)
    });
    assert!(differs);
}

/// REQ-API-002: the game start stops at the starting player's mulligan decision; an explicit
/// starting player is honoured; an unknown one is refused.
#[test]
fn req_api_002_create_match_first_decision() {
    let mut e = engine();
    let mut cfg = config(TimeoutPolicy::AutoPass);
    cfg.starting_player = Some(P2);
    let id = e.create_match(cfg.clone(), 1).expect("match");
    let pending = e.get_pending_choice(id).expect("session").expect("pending");
    assert_eq!(pending.choice_type, ChoiceType::MulliganDecision);
    assert_eq!(pending.chooser, P2);
    assert_eq!(pending.request_id, RequestId::new(0));
    assert_eq!(e.players(id), Ok(vec![P1, P2]));
    cfg.starting_player = Some(PlayerId::new(9));
    assert_eq!(e.create_match(cfg, 1), Err(ApiError::UnknownPlayer));
}

/// REQ-API-002, REQ-ING-008: format, player count, unknown cards and deck policy are checked
/// before any match is created.
#[test]
fn req_api_002_create_match_refusals() {
    let mut e = engine();
    let mut bad_format = config(TimeoutPolicy::AutoPass);
    bad_format.format.format_id = String::new();
    assert_eq!(e.create_match(bad_format, 1), Err(ApiError::InvalidFormat));

    let mut one = config(TimeoutPolicy::AutoPass);
    one.decks.pop();
    assert_eq!(
        e.create_match(one, 1),
        Err(ApiError::UnsupportedPlayerCount)
    );
    let mut three = config(TimeoutPolicy::AutoPass);
    three.decks.push(deck_of(GREEN, 5));
    assert_eq!(
        e.create_match(three.clone(), 1),
        Err(ApiError::UnsupportedPlayerCount)
    );
    three.format.players.max = 3;
    assert!(engine().create_match(three.clone(), 1).is_ok());
    three.format.players.seat_ranges = vec![Some(1)];
    assert_eq!(e.create_match(three, 1), Err(ApiError::InvalidFormat));
    let mut multiplayer_only = config(TimeoutPolicy::AutoPass);
    multiplayer_only.format.players.min = 3;
    multiplayer_only.format.players.max = 4;
    assert_eq!(
        e.create_match(multiplayer_only, 1),
        Err(ApiError::UnsupportedPlayerCount)
    );

    let mut unknown = config(TimeoutPolicy::AutoPass);
    unknown.decks[1] = deck_of("test.nothing", 5);
    assert_eq!(
        e.create_match(unknown, 1),
        Err(ApiError::UnknownCard("test.nothing".to_owned()))
    );

    // REQ-ING-008: an UNSUPPORTED card is rejected by the casual policy.
    let report = e.register_card_definitions(vec![
        variant("test.unsupported", SupportStatus::Unsupported),
        variant("test.partial", SupportStatus::Partial),
    ]);
    assert!(report.rejected.is_empty());
    let mut policy = config(TimeoutPolicy::AutoPass);
    policy.decks[0] = deck_of("test.unsupported", 5);
    match e.create_match(policy, 1) {
        Err(ApiError::InvalidDeck(r)) => {
            assert_eq!(r.errors[0].code, DeckIssueCode::UnsupportedCard);
        }
        other => panic!("expected InvalidDeck, got {other:?}"),
    }
    // A PARTIAL card under a rejecting policy.
    let mut partial = config(TimeoutPolicy::AutoPass);
    partial.format.card_policy.on_partial = PolicyAction::Reject;
    partial.decks[0] = deck_of("test.partial", 5);
    assert!(matches!(
        e.create_match(partial, 1),
        Err(ApiError::InvalidDeck(_))
    ));
    // An oversized library is refused.
    let mut huge = config(TimeoutPolicy::AutoPass);
    huge.format.deck.max_copies = u32::MAX;
    let too_many = u32::try_from(MAX_LIBRARY_CARDS + 1).expect("small");
    huge.decks[0] = deck_of(GREEN, too_many);
    match e.create_match(huge, 1) {
        Err(ApiError::InvalidDeck(r)) => {
            assert_eq!(r.errors[0].code, DeckIssueCode::MainTooLarge);
        }
        other => panic!("expected InvalidDeck, got {other:?}"),
    }
    // Nothing was created.
    assert_eq!(
        e.get_pending_choice(MatchSessionId(1)),
        Err(ApiError::UnknownSession)
    );
}

// -------------------------------------------------------------------------------------------
// A full game (REQ-API-001, REQ-API-002)
// -------------------------------------------------------------------------------------------

/// REQ-API-001, REQ-API-002: a complete two-player game between scripted players through the
/// trait alone: both keep, everybody passes, a player loses by drawing from an empty library.
/// Run twice: identical events and final bytes.
#[test]
fn req_api_001_full_scripted_game() {
    let run = || {
        let (mut e, id) = started(TimeoutPolicy::AutoPass, 42);
        let first = e.get_pending_choice(id).expect("s").expect("p").chooser;
        let results = play_out(&mut e, id);
        (e, id, first, results)
    };
    let (mut e1, id1, first, r1) = run();
    let (e2, id2, _, r2) = run();
    assert_eq!(r1, r2);
    assert_eq!(
        e1.serialize_state(id1).expect("save"),
        e2.serialize_state(id2).expect("save")
    );

    let last = r1.last().expect("results");
    let over = last.game_over.clone().expect("game over");
    assert!(last.pending.is_none());
    assert_eq!(over.reason, GameOverReason::StateBasedAction);
    assert_eq!(over.winners.len(), 1);
    assert_eq!(over.losers.len(), 1);
    assert_ne!(over.winners, over.losers);
    // Every result has exactly one of pending and game over.
    for r in &r1 {
        assert!(r.pending.is_some() != r.game_over.is_some());
    }
    // The starting player skips the first draw, so the other player draws from an empty
    // library first and loses.
    assert_eq!(over.winners, vec![first]);
    let events: Vec<&GameEvent> = r1
        .iter()
        .flat_map(|r| r.events.iter().map(|x| x.instance.event()))
        .collect();
    assert!(
        events
            .iter()
            .any(|ev| matches!(ev, GameEvent::TurnBegins { .. }))
    );
    assert!(events.iter().any(|ev| matches!(ev, GameEvent::Draw { .. })));
    assert!(events.iter().any(|ev| matches!(
        ev,
        GameEvent::StepBegins {
            step: Step::Cleanup
        }
    )));
    assert_eq!(e1.live_turn(id1), 6);
    // After the game: no pending choice, every action is refused.
    assert_eq!(e1.get_pending_choice(id1), Ok(None));
    assert_eq!(e1.game_over(id1), Ok(Some(over)));
    let action = PlayerAction::Respond {
        request_id: RequestId::new(0),
        response: ChoiceResponse::PassPriority,
    };
    assert_eq!(e1.submit_action(id1, P1, action), Err(ApiError::GameOver));
    assert_eq!(e1.concede(id1, P1), Err(ApiError::GameOver));
    assert_eq!(e1.submit_timeout(id1, P2), Err(ApiError::GameOver));
    assert!(scripted(&e1, id1).is_none());
}

/// REQ-API-002: a mulligan is taken, then the hand is kept with the London bottom.
#[test]
fn req_api_002_mulligan_then_keep() {
    let (mut e, id) = started(TimeoutPolicy::AutoPass, 3);
    let pending = e.get_pending_choice(id).expect("s").expect("p");
    let chooser = pending.chooser;
    let r = e
        .submit_action(
            id,
            chooser,
            PlayerAction::Respond {
                request_id: pending.request_id,
                response: ChoiceResponse::TakeMulligan,
            },
        )
        .expect("mulligan");
    // The other player decides before the mulligans are taken together: no event yet.
    assert!(r.events.is_empty());
    let next = r.pending.expect("pending");
    assert_eq!(next.request_id, RequestId::new(1));
    assert_ne!(next.chooser, chooser);
    // The other player keeps: the mulligan is taken (hand to library, shuffle, new hand), and
    // the mulliganing player decides again with one card to put on the bottom.
    let r = play(&mut e, id, 1).remove(0);
    assert!(!r.events.is_empty());
    let again = r.pending.expect("pending");
    assert_eq!(again.chooser, chooser);
    assert_eq!(again.min, 1);
    play_out(&mut e, id);
    assert!(e.game_over(id).expect("s").is_some());
}

// -------------------------------------------------------------------------------------------
// submit_action refusals (REQ-API-002, R12)
// -------------------------------------------------------------------------------------------

/// REQ-API-002, R12: a refused action leaves the session byte-for-byte unchanged: stale id,
/// wrong player, unknown player, illegal answer, unoffered action.
#[test]
fn req_api_002_rejected_actions_leave_the_session_unchanged() {
    let (mut e, id) = started(TimeoutPolicy::AutoPass, 5);
    play(&mut e, id, 2); // both keep: now a priority decision
    let pending = e.get_pending_choice(id).expect("s").expect("p");
    assert_eq!(pending.choice_type, ChoiceType::PriorityAction);
    let other = if pending.chooser == P1 { P2 } else { P1 };
    let before = e.serialize_state(id).expect("bytes");
    let respond = |request_id, response| PlayerAction::Respond {
        request_id,
        response,
    };
    let cases: Vec<(PlayerId, PlayerAction, ApiError)> = vec![
        (
            pending.chooser,
            respond(RequestId::new(0), ChoiceResponse::PassPriority),
            ApiError::StaleRequest,
        ),
        (
            pending.chooser,
            respond(RequestId::new(99), ChoiceResponse::PassPriority),
            ApiError::StaleRequest,
        ),
        (
            other,
            respond(pending.request_id, ChoiceResponse::PassPriority),
            ApiError::NotYourChoice,
        ),
        (
            PlayerId::new(7),
            respond(pending.request_id, ChoiceResponse::PassPriority),
            ApiError::UnknownPlayer,
        ),
    ];
    for (player, action, expected) in cases {
        assert_eq!(e.submit_action(id, player, action), Err(expected));
        assert_eq!(e.serialize_state(id).expect("bytes"), before);
    }
    for response in [ChoiceResponse::TakeMulligan, ChoiceResponse::Yes] {
        let r = e.submit_action(id, pending.chooser, respond(pending.request_id, response));
        assert!(matches!(r, Err(ApiError::IllegalResponse(_))), "{r:?}");
        assert_eq!(e.serialize_state(id).expect("bytes"), before);
    }
    let object = ObjectId::new(1);
    for response in [
        ChoiceResponse::PlayLand {
            object,
            face_index: 0,
        },
        ChoiceResponse::InitiateCast {
            object,
            face_index: 0,
            cast_mode: "NORMAL".to_owned(),
        },
        ChoiceResponse::Activate {
            object,
            ability_id: "a".to_owned(),
        },
        ChoiceResponse::SpecialAction {
            kind: "k".to_owned(),
            object,
        },
    ] {
        match e.submit_action(id, pending.chooser, respond(pending.request_id, response)) {
            Err(ApiError::IllegalResponse(m)) => assert!(!m.is_empty()),
            other => panic!("expected IllegalResponse, got {other:?}"),
        }
        assert_eq!(e.serialize_state(id).expect("bytes"), before);
    }
    assert_eq!(e.get_pending_choice(id), Ok(Some(pending)));
}

/// REQ-API-002, R12: an untrusted KEEP_HAND bottom that is not part of the hand is refused.
#[test]
fn req_api_002_illegal_mulligan_answer() {
    let (mut e, id) = started(TimeoutPolicy::AutoPass, 9);
    let pending = e.get_pending_choice(id).expect("s").expect("p");
    let before = e.serialize_state(id).expect("bytes");
    let r = e.submit_action(
        id,
        pending.chooser,
        PlayerAction::Respond {
            request_id: pending.request_id,
            response: ChoiceResponse::KeepHand {
                bottom: vec![ObjectId::new(999)],
            },
        },
    );
    assert!(matches!(r, Err(ApiError::IllegalResponse(_))), "{r:?}");
    assert_eq!(e.serialize_state(id).expect("bytes"), before);
}

/// REQ-API-002: every session method refuses an unknown session.
#[test]
fn req_api_002_unknown_session() {
    let mut e = engine();
    let s = MatchSessionId(5);
    let action = PlayerAction::Respond {
        request_id: RequestId::new(0),
        response: ChoiceResponse::PassPriority,
    };
    assert_eq!(
        e.submit_action(s, P1, action),
        Err(ApiError::UnknownSession)
    );
    assert_eq!(e.concede(s, P1), Err(ApiError::UnknownSession));
    assert_eq!(e.submit_timeout(s, P1), Err(ApiError::UnknownSession));
    assert_eq!(
        e.set_player_yields(s, P1, PriorityYieldConfig::default()),
        Err(ApiError::UnknownSession)
    );
    assert_eq!(e.get_pending_choice(s), Err(ApiError::UnknownSession));
    assert_eq!(e.serialize_state(s), Err(ApiError::UnknownSession));
    assert_eq!(e.players(s), Err(ApiError::UnknownSession));
    assert_eq!(e.player_yields(s, P1), Err(ApiError::UnknownSession));
    assert_eq!(e.game_over(s), Err(ApiError::UnknownSession));
}

/// REQ-API-002: get_pending_choice is a pure read.
#[test]
fn req_api_002_get_pending_choice_is_repeatable() {
    let (mut e, id) = started(TimeoutPolicy::AutoPass, 11);
    for _ in 0..4 {
        let a = e.get_pending_choice(id);
        let bytes = e.serialize_state(id);
        assert_eq!(e.get_pending_choice(id), a);
        assert_eq!(e.serialize_state(id), bytes);
        play(&mut e, id, 1);
    }
}

// -------------------------------------------------------------------------------------------
// concede, timeout, yields (REQ-API-002)
// -------------------------------------------------------------------------------------------

/// REQ-API-002, CR 104.3a: a player concedes while the other must decide (no pending choice of
/// their own); the other wins at once; a second concession and every later call is refused.
#[test]
fn req_api_002_concede() {
    let (mut e, id) = started(TimeoutPolicy::AutoPass, 13);
    let pending = e.get_pending_choice(id).expect("s").expect("p");
    let other = if pending.chooser == P1 { P2 } else { P1 };
    let r = e.concede(id, other).expect("concede");
    assert!(r.events.is_empty());
    assert!(r.pending.is_none());
    let over = r.game_over.expect("over");
    assert_eq!(over.reason, GameOverReason::Concede);
    assert_eq!(over.winners, vec![pending.chooser]);
    assert_eq!(over.losers, vec![other]);
    assert_eq!(e.concede(id, other), Err(ApiError::GameOver));
    assert_eq!(e.concede(id, pending.chooser), Err(ApiError::GameOver));
    assert_eq!(e.get_pending_choice(id), Ok(None));
    assert!(scripted(&e, id).is_none());

    // Mid-game, by the player who must decide; an unknown player is refused.
    let (mut e, id) = started(TimeoutPolicy::AutoPass, 13);
    play(&mut e, id, 7);
    assert_eq!(
        e.concede(id, PlayerId::new(3)),
        Err(ApiError::UnknownPlayer)
    );
    let pending = e.get_pending_choice(id).expect("s").expect("p");
    let r = e.concede(id, pending.chooser).expect("concede");
    assert_eq!(r.game_over.expect("over").losers, vec![pending.chooser]);
}

/// REQ-API-002: AUTO_PASS and AUTO_PASS_THEN_DEFAULT_CHOICE answer a mulligan with its default
/// and a priority with a pass; a player with nothing pending is refused.
#[test]
fn req_api_002_timeout_auto_pass() {
    for policy in [
        TimeoutPolicy::AutoPass,
        TimeoutPolicy::AutoPassThenDefaultChoice,
    ] {
        let (mut e, id) = started(policy, 17);
        let mulligan = e.get_pending_choice(id).expect("s").expect("p");
        let other = if mulligan.chooser == P1 { P2 } else { P1 };
        let before = e.serialize_state(id).expect("bytes");
        assert_eq!(e.submit_timeout(id, other), Err(ApiError::NoPendingChoice));
        assert_eq!(
            e.submit_timeout(id, PlayerId::new(5)),
            Err(ApiError::UnknownPlayer)
        );
        assert_eq!(e.serialize_state(id).expect("bytes"), before);
        // The default of a mulligan decision keeps the hand.
        let r = e.submit_timeout(id, mulligan.chooser).expect("timeout");
        let next = r.pending.expect("pending");
        assert_eq!(next.choice_type, ChoiceType::MulliganDecision);
        assert_eq!(next.chooser, other);
        // Same as answering with the default explicitly.
        let (mut e2, id2) = started(policy, 17);
        let explicit = e2
            .submit_action(
                id2,
                mulligan.chooser,
                PlayerAction::Respond {
                    request_id: mulligan.request_id,
                    response: mulligan.default_on_timeout.clone(),
                },
            )
            .expect("default");
        assert_eq!(explicit.pending.as_ref(), Some(&next));
        // A priority timeout passes.
        e.submit_timeout(id, other).expect("timeout");
        let priority = e.get_pending_choice(id).expect("s").expect("p");
        assert_eq!(priority.choice_type, ChoiceType::PriorityAction);
        let r = e.submit_timeout(id, priority.chooser).expect("timeout");
        let after = r.pending.expect("pending");
        assert_eq!(after.request_id.get(), priority.request_id.get() + 1);
        // Timing everybody out plays the game to its end.
        let mut guard = 0;
        while let Some(p) = e.get_pending_choice(id).expect("s") {
            e.submit_timeout(id, p.chooser).expect("timeout");
            guard += 1;
            assert!(guard < 10_000);
        }
        let over = e.game_over(id).expect("s").expect("over");
        assert_eq!(over.reason, GameOverReason::StateBasedAction);
    }
}

/// REQ-API-002: GAME_LOSS makes the timed-out player lose.
#[test]
fn req_api_002_timeout_game_loss() {
    let (mut e, id) = started(TimeoutPolicy::GameLoss, 19);
    let pending = e.get_pending_choice(id).expect("s").expect("p");
    let other = if pending.chooser == P1 { P2 } else { P1 };
    assert_eq!(e.submit_timeout(id, other), Err(ApiError::NoPendingChoice));
    let r = e.submit_timeout(id, pending.chooser).expect("timeout");
    let over = r.game_over.expect("over");
    assert_eq!(over.reason, GameOverReason::Timeout);
    assert_eq!(over.losers, vec![pending.chooser]);
    assert_eq!(over.winners, vec![other]);
    assert_eq!(e.submit_timeout(id, other), Err(ApiError::GameOver));
}

/// REQ-API-002: yields are stored per player and change nothing the engine does.
#[test]
fn req_api_002_yields_are_stored_but_inert() {
    let (mut plain, a) = started(TimeoutPolicy::AutoPass, 23);
    let (mut yielding, b) = started(TimeoutPolicy::AutoPass, 23);
    let y = PriorityYieldConfig {
        auto_pass_until: Some(YieldPoint::EndOfTurn),
    };
    yielding
        .set_player_yields(b, P1, y.clone())
        .expect("yields");
    assert_eq!(yielding.player_yields(b, P1), Ok(Some(y)));
    assert_eq!(yielding.player_yields(b, P2), Ok(None));
    assert_eq!(
        yielding.set_player_yields(b, PlayerId::new(4), PriorityYieldConfig::default()),
        Err(ApiError::UnknownPlayer)
    );
    assert_eq!(
        yielding.player_yields(b, PlayerId::new(4)),
        Err(ApiError::UnknownPlayer)
    );
    assert_eq!(plain.get_pending_choice(a), yielding.get_pending_choice(b));
    let ra = play_out(&mut plain, a);
    let rb = play_out(&mut yielding, b);
    // Every pass is still an explicit answer: the same results, step for step.
    assert_eq!(ra, rb);
}

/// REQ-API-002: the error type displays every variant and is a `std::error::Error`.
#[test]
fn req_api_002_error_display() {
    let invalid = engine().validate_deck(&deck_of(GREEN, 1), &format(TimeoutPolicy::AutoPass));
    let errors = [
        ApiError::UnknownSession,
        ApiError::UnknownPlayer,
        ApiError::UnknownCard("test.x".to_owned()),
        ApiError::InvalidFormat,
        ApiError::InvalidDeck(invalid),
        ApiError::UnsupportedPlayerCount,
        ApiError::NotYourChoice,
        ApiError::StaleRequest,
        ApiError::IllegalResponse("m".to_owned()),
        ApiError::GameOver,
        ApiError::NoPendingChoice,
        ApiError::CorruptState("m".to_owned()),
        ApiError::Internal("m".to_owned()),
    ];
    for err in errors {
        let e: &dyn std::error::Error = &err;
        assert!(!e.to_string().is_empty());
    }
}

// -------------------------------------------------------------------------------------------
// getPlayerView / getOmniscientState (REQ-NET-001, REQ-NET-002, REQ-CORE-004)
// -------------------------------------------------------------------------------------------

/// Every viewer of a two-player match.
const VIEWERS: [Viewer; 3] = [Viewer::Player(P1), Viewer::Player(P2), Viewer::Spectator];

/// REQ-NET-002, REQ-NET-001: unknown sessions and players are refused; a spectator is always
/// valid; the calls are pure (the serialized session is unchanged).
#[test]
fn req_net_002_view_errors_and_purity() {
    let (e, id) = started(TimeoutPolicy::AutoPass, 3);
    let unknown = MatchSessionId(99);
    assert_eq!(
        e.get_player_view(unknown, Viewer::Spectator),
        Err(ApiError::UnknownSession)
    );
    assert_eq!(
        e.get_omniscient_state(unknown),
        Err(ApiError::UnknownSession)
    );
    assert_eq!(
        e.get_player_view(id, Viewer::Player(PlayerId::new(3))),
        Err(ApiError::UnknownPlayer)
    );
    let before = e.serialize_state(id).expect("bytes");
    for viewer in VIEWERS {
        let v = e.get_player_view(id, viewer).expect("view");
        assert_eq!(v.match_id, format!("match-{}", id.0));
        assert_eq!(e.get_player_view(id, viewer).expect("view"), v);
    }
    let o = e.get_omniscient_state(id).expect("omniscient");
    assert_eq!(e.get_omniscient_state(id).expect("omniscient"), o);
    assert_eq!(e.serialize_state(id).expect("bytes"), before);
    assert_eq!(
        e.get_player_view(id, Viewer::Spectator)
            .expect("view")
            .viewer_id,
        None
    );
}

/// REQ-NET-001: stateVersion strictly increases across every accepted answer and the final
/// concession, and stateVersion and stateHash are equal for every viewer and the omniscient
/// state at the same moment; the hash changes as the game state changes; a restored session
/// reports the same version and hash.
#[test]
fn req_net_001_state_version_and_hash() {
    let (mut e, id) = started(TimeoutPolicy::AutoPass, 11);
    let mut last = e.get_omniscient_state(id).expect("o");
    assert_eq!(last.state_version, 0);
    let mut hashes = std::collections::BTreeSet::from([last.state_hash.clone()]);
    for _ in 0..40 {
        let Some((player, action)) = scripted(&e, id) else {
            break;
        };
        e.submit_action(id, player, action).expect("answer");
        let o = e.get_omniscient_state(id).expect("o");
        assert!(o.state_version > last.state_version);
        assert_eq!(o.state_version, last.state_version + 1);
        for viewer in VIEWERS {
            let v = e.get_player_view(id, viewer).expect("view");
            assert_eq!(v.state_version, o.state_version);
            assert_eq!(v.state_hash, o.state_hash);
        }
        hashes.insert(o.state_hash.clone());
        last = o;
    }
    assert!(hashes.len() > 1, "the hash follows the game state");
    let restored = {
        let bytes = e.serialize_state(id).expect("bytes");
        e.deserialize_state(&bytes).expect("restores")
    };
    let r = e.get_omniscient_state(restored).expect("o");
    assert_eq!(r.state_version, last.state_version);
    assert_eq!(r.state_hash, last.state_hash);
    e.concede(id, P1).expect("concede");
    let o = e.get_omniscient_state(id).expect("o");
    assert_eq!(o.state_version, last.state_version + 1);
    assert!(!o.players[0].in_game);
    assert_eq!(
        e.get_player_view(id, Viewer::Player(P2))
            .expect("view")
            .state_version,
        o.state_version
    );
}

/// The `cardDefId`s a view names anywhere (object entries, opponent slots, library knowledge).
fn named_defs(v: &serde_json::Value, out: &mut std::collections::BTreeSet<String>) {
    match v {
        serde_json::Value::Object(o) => {
            for (k, val) in o {
                match (k.as_str(), val) {
                    ("cardDefId", serde_json::Value::String(s)) => {
                        out.insert(s.clone());
                    }
                    ("knownContents", serde_json::Value::Array(a)) => {
                        out.extend(a.iter().filter_map(|s| s.as_str().map(str::to_owned)));
                    }
                    ("knownPositions", serde_json::Value::Object(m)) => {
                        out.extend(m.values().filter_map(|s| s.as_str().map(str::to_owned)));
                    }
                    _ => named_defs(val, out),
                }
            }
        }
        serde_json::Value::Array(a) => a.iter().for_each(|x| named_defs(x, out)),
        _ => {}
    }
}

/// REQ-CORE-004, REQ-NET-002: compares every view with the omniscient state: no hidden
/// object id or card id appears, every named definition is one the viewer may see (public
/// zones and, for a player, cards seen in their own hands including before a
/// mulligan), and the public counts agree.
fn assert_no_leak(
    e: &RulesEngine,
    id: MatchSessionId,
    seen: &mut std::collections::BTreeMap<String, std::collections::BTreeSet<String>>,
) {
    let omni = e.get_omniscient_state(id).expect("omniscient");
    let public: Vec<&crate::view::ObjectEntryView> = omni
        .zones
        .battlefield
        .iter()
        .chain(&omni.zones.stack)
        .chain(&omni.zones.exile)
        .chain(&omni.zones.command)
        .chain(omni.zones.graveyards.values().flatten())
        .filter(|o| !o.status.face_down)
        .collect();
    for viewer in VIEWERS {
        let v = e.get_player_view(id, viewer).expect("view");
        let json = v.to_json().expect("json");
        assert_eq!(v.state_hash, omni.state_hash);
        let own = match viewer {
            Viewer::Player(p) => Some(crate::view::player_wire(p)),
            Viewer::Spectator => None,
        };
        let mut allowed: std::collections::BTreeSet<String> = public
            .iter()
            .filter_map(|o| o.card_def_id.clone())
            .collect();
        if let Some(owner) = &own {
            let known = seen.entry(owner.clone()).or_default();
            known.extend(
                omni.zones.hands[owner]
                    .iter()
                    .filter_map(|o| o.card_def_id.clone()),
            );
            // The owner may still identify an earlier hand card in the library, but
            // only if that specific physical card actually remains there.
            for o in &omni.zones.libraries[owner] {
                if let Some(card) = &o.card_def_id
                    && known.contains(card)
                {
                    allowed.insert(card.clone());
                }
            }
        }
        for (owner, hand) in &omni.zones.hands {
            let hidden = own.as_ref() != Some(owner);
            for o in hand {
                if hidden {
                    assert!(
                        !json.contains(&format!("\"{}\"", o.object_id)),
                        "{viewer:?}"
                    );
                    let card = o.card_id.as_ref().expect("omniscient card id");
                    assert!(!json.contains(&format!("\"{card}\"")), "{viewer:?}");
                } else {
                    allowed.extend(o.card_def_id.clone());
                }
            }
            assert_eq!(v.zones.hands[owner].len(), hand.len());
        }
        for (owner, lib) in &omni.zones.libraries {
            for o in lib {
                assert!(
                    !json.contains(&format!("\"{}\"", o.object_id)),
                    "{viewer:?}"
                );
                let card = o.card_id.as_ref().expect("omniscient card id");
                assert!(!json.contains(&format!("\"{card}\"")), "{viewer:?}");
            }
            assert_eq!(v.zones.libraries[owner].count, lib.len() as u64);
        }
        let mut named = std::collections::BTreeSet::new();
        named_defs(&serde_json::from_str(&json).expect("json"), &mut named);
        assert!(
            named.is_subset(&allowed),
            "{viewer:?} names {:?} beyond {:?}",
            named,
            allowed
        );
        assert_eq!(v.players, omni.players);
        assert_eq!(
            crate::view::RedactedGameStateView::from_msgpack(&v.to_msgpack().expect("mp"))
                .expect("decodes"),
            v
        );
    }
}

/// REQ-CORE-004, REQ-NET-002 (leak property test over random games): through random seeds,
/// random mulligans and timeouts and games played to their end, no player's view and no
/// spectator view ever contains anything hidden from that viewer.
#[test]
fn req_core_004_leak_property_over_random_games() {
    let mut rng = fineprint_base::prng::SplitMix64::new(0x0078_1eac);
    let mut base = engine();
    let p2_defs: Vec<_> = (0..5)
        .map(|i| variant(&format!("test.leak_only_p2_{i}"), SupportStatus::AutoParsed))
        .collect();
    let p2_deck = crate::format::DeckSubmission {
        leader_colors: Default::default(),
        card_colors: Default::default(),
        sticker_sheets: Vec::new(),
        command_zone: Vec::new(),
        main: p2_defs
            .iter()
            .map(|d| crate::format::DeckEntry {
                card_def_id: d.card_def_id.clone(),
                count: 1,
            })
            .collect(),
        sideboard: Vec::new(),
    };
    assert!(base.register_card_definitions(p2_defs).rejected.is_empty());
    for game in 0..6 {
        let seed = rng.next_u64();
        let config = MatchConfig {
            format: format(TimeoutPolicy::AutoPass),
            decks: vec![mixed_deck(), p2_deck.clone()],
            starting_player: None,
        };
        let id = base.create_match(config, seed).expect("match");
        let mut seen = std::collections::BTreeMap::new();
        assert_no_leak(&base, id, &mut seen);
        let mut mulligans = 0;
        for _ in 0..400 {
            let Some((player, action)) = scripted(&base, id) else {
                break;
            };
            let pending = base
                .get_pending_choice(id)
                .expect("session")
                .expect("pending");
            let roll = rng.next_u64() % 8;
            if pending.choice_type == ChoiceType::MulliganDecision && roll < 3 && mulligans < 2 {
                mulligans += 1;
                let take = PlayerAction::Respond {
                    request_id: pending.request_id,
                    response: ChoiceResponse::TakeMulligan,
                };
                if base.submit_action(id, player, take).is_ok() {
                    assert_no_leak(&base, id, &mut seen);
                    continue;
                }
            }
            if roll == 7 {
                base.submit_timeout(id, pending.chooser).expect("timeout");
            } else {
                base.submit_action(id, player, action).expect("answer");
            }
            assert_no_leak(&base, id, &mut seen);
        }
        if base.get_pending_choice(id).expect("session").is_some() && game % 2 == 0 {
            base.concede(id, P2).expect("concede");
        }
        assert_no_leak(&base, id, &mut seen);
    }
}

/// REQ-NET-004, REQ-CORE-004: compare actual facade output to the object
/// identities in each viewer's hand projection, including a simultaneous redraw.
#[test]
fn req_net_004_facade_private_draws_and_choice_order() {
    use crate::view::{
        EngineDomainEvent as Event, HandEntryView, events_from_json, events_to_json,
    };
    let (mut engine, id) = started(TimeoutPolicy::AutoPass, 3);
    let check = |e: &RulesEngine| {
        let before = e.serialize_state(id).expect("save");
        for viewer in [Viewer::Player(P1), Viewer::Player(P2), Viewer::Spectator] {
            let view = e.get_player_view(id, viewer).expect("view");
            let events = e.get_domain_events(id, viewer).expect("events");
            let wire = events_to_json(&events).expect("encode");
            assert_eq!(events_from_json(&wire).expect("decode"), events);
            assert!(!wire.contains("test.vanilla"));
            let visible: Vec<_> = view
                .zones
                .hands
                .values()
                .flatten()
                .filter_map(|card| match card {
                    HandEntryView::Visible(obj) => Some(&obj.object_id),
                    HandEntryView::Hidden(_) => None,
                })
                .collect();
            let mut draws = 0;
            for event in &events {
                match event {
                    Event::CardsDrawn {
                        player_id,
                        object_ids,
                        ..
                    } => {
                        draws += 1;
                        assert_eq!(
                            object_ids.len(),
                            usize::from(Some(player_id) == view.viewer_id.as_ref())
                        );
                        assert!(object_ids.iter().all(|id| visible.contains(&id)));
                    }
                    Event::ZoneChanged {
                        object_id: Some(obj),
                        ..
                    } => assert!(visible.contains(&obj)),
                    _ => {}
                }
            }
            assert!(draws > 0);
            #[cfg(any(debug_assertions, feature = "rules-trace"))]
            assert!(matches!(events.last(), Some(Event::RulesTrace { .. })));
        }
        assert_eq!(before, e.serialize_state(id).expect("unchanged"));
    };
    check(&engine);
    let pending = engine
        .get_pending_choice(id)
        .expect("session")
        .expect("pending");
    let first = engine
        .submit_action(
            id,
            pending.chooser,
            PlayerAction::Respond {
                request_id: pending.request_id,
                response: ChoiceResponse::TakeMulligan,
            },
        )
        .expect("mulligan");
    assert!(matches!(
        first.domain_events.first(),
        Some(Event::ChoiceMade { .. })
    ));
    assert!(
        !first
            .domain_events
            .iter()
            .any(|e| matches!(e, Event::CardsDrawn { .. }))
    );
    let (actor, action) = scripted(&engine, id).expect("next");
    let redraw = engine.submit_action(id, actor, action).expect("keep");
    assert_eq!(
        redraw.domain_events,
        engine
            .get_domain_events(id, Viewer::Player(actor))
            .expect("events")
    );
    assert!(matches!(
        redraw.domain_events.first(),
        Some(Event::ChoiceMade { .. })
    ));
    assert_eq!(
        redraw
            .domain_events
            .iter()
            .filter(|e| matches!(e, Event::ChoiceMade { .. }))
            .count(),
        1
    );
    check(&engine);
    assert_eq!(
        engine.get_domain_events(id, Viewer::Player(PlayerId::new(77))),
        Err(ApiError::UnknownPlayer)
    );
    let end = engine.concede(id, P1).expect("concede");
    assert!(
        matches!(&end.domain_events[..],[Event::PlayerLeftGame{reason,..}] if reason=="CONCEDED")
    );
    assert!(engine.concede(id, P1).is_err());
    assert_eq!(
        engine
            .get_domain_events(id, Viewer::Spectator)
            .expect("last delta"),
        end.domain_events
    );
}

#[test]
fn req_fmt_001_003_api_002_turn_001_002_multiplayer() {
    let mut cfg = config(TimeoutPolicy::AutoPass);
    cfg.format.players.max = 4;
    cfg.format.players.attack_multiple_players = true;
    cfg.starting_player = Some(P1);
    cfg.decks.extend([deck_of(RED, 5), deck_of(GREEN, 5)]);
    let mut e = engine();
    for skips in [0, 4, 6] {
        let id = e.create_match(cfg.clone(), 42).expect("four seats");
        for _ in 0..skips {
            let q = e.get_pending_choice(id).unwrap().unwrap();
            e.submit_timeout(id, q.chooser).expect("pass");
        }
        let departed = e.get_pending_choice(id).unwrap().unwrap().chooser;
        let outcome = e.concede(id, departed).expect("leave");
        assert!(outcome.game_over.is_none());
        assert_ne!(outcome.pending.unwrap().chooser, departed);
        assert!(e.concede(id, departed).is_err());
        let bytes = e.serialize_state(id).unwrap();
        let saved = e.deserialize_state(&bytes).expect("restore after loss");
        assert_eq!(e.get_pending_choice(id), e.get_pending_choice(saved));
        let result = play_out(&mut e, id);
        assert_eq!(result, play_out(&mut e, saved));
        let over = result.last().unwrap().game_over.as_ref().unwrap();
        assert_eq!(over.winners.len(), 1);
        assert_eq!(over.losers.len(), 3);
    }
}

/// REQ-TURN-002, REQ-SBA-001. Exercise a complete four-seat game and both partners' views.
#[test]
fn req_turn_002_paired_team_turns_and_privacy() {
    let mut cfg = config(TimeoutPolicy::AutoPass);
    let mut f = crate::format::preset("paired-teams").unwrap();
    f.deck = cfg.format.deck;
    f.starting_hand_size = 3;
    f.timeout_policy = TimeoutPolicy::AutoPass;
    cfg.format = f;
    cfg.starting_player = Some(P2);
    cfg.decks.extend([deck_of(BLUE, 5), deck_of(WHITE, 5)]);
    let mut e = engine();
    let id = e.create_match(cfg, 42).unwrap();
    let p3 = PlayerId::new(3);
    let p4 = PlayerId::new(4);
    for p in [P1, P2, p3, p4, P1, P2, p3, p4] {
        let q = e.get_pending_choice(id).unwrap().unwrap();
        assert_eq!(q.chooser, p);
        e.submit_timeout(id, p).unwrap();
    }
    for v in [
        Viewer::Player(P1),
        Viewer::Player(P2),
        Viewer::Player(p3),
        Viewer::Player(p4),
        Viewer::Spectator,
    ] {
        let view = e.get_player_view(id, v).unwrap();
        for seat in [P1, P2, p3, p4] {
            let visible = matches!(v,Viewer::Player(p) if (p.get()<=2)==(seat.get()<=2));
            assert!(
                view.zones.hands[&crate::view::player_wire(seat)]
                    .iter()
                    .all(|h| matches!(h, crate::view::HandEntryView::Visible(_)) == visible)
            );
        }
        assert!(view.players.iter().all(|s| s.life == 30));
    }
    let saved = e.serialize_state(id).unwrap();
    let resume = e.deserialize_state(&saved).unwrap();
    let second = e.deserialize_state(&saved).unwrap();
    let over = e.concede(second, P2).unwrap().game_over.unwrap();
    assert_eq!((over.winners, over.losers), (vec![p3, p4], vec![P1, P2]));
    let mut drew = false;
    for _ in 0..130 {
        let view = e.get_player_view(id, Viewer::Spectator).unwrap();
        let hands = view
            .players
            .iter()
            .map(|s| s.hand_count)
            .collect::<Vec<_>>();
        if view.turn_info.turn_number == 1 {
            assert_eq!(hands, [3, 3, 3, 3]);
        }
        if view.turn_info.turn_number == 2 && hands[2] == 4 {
            assert_eq!(hands, [3, 3, 4, 4]);
            drew = true;
            break;
        }
        let q = e.get_pending_choice(id).unwrap().unwrap();
        e.submit_timeout(id, q.chooser).unwrap();
        e.submit_timeout(resume, q.chooser).unwrap();
    }
    assert!(drew);
    let result = play_out(&mut e, id);
    assert_eq!(result, play_out(&mut e, resume));
    assert_eq!(
        result
            .last()
            .unwrap()
            .game_over
            .as_ref()
            .unwrap()
            .winners
            .len(),
        2
    );
}

// REQ-FMT-003, REQ-NET-004. CR 904.2, 104.2c, 104.3a.
#[test]
fn req_fmt_003_raid_boss_departure_is_terminal() {
    let mut cfg = config(TimeoutPolicy::GameLoss);
    cfg.format.format_id = "raid-boss".into();
    cfg.format.players = crate::format::raid_boss::preset().players;
    cfg.decks.extend([deck_of(BLUE, 5), deck_of(WHITE, 5)]);
    let mut e = engine();
    for i in 0..10 {
        let mut def = fineprint_dsl::card::CardDefinitionDSL::from_json(include_bytes!(
            "../../../../tests/fixtures/cards/layouts/scheme_once.json"
        ))
        .unwrap();
        def.card_def_id = format!("test.scheme_depart_{i}");
        def.faces[0].name = format!("test.scheme_depart_{i}");
        cfg.decks[0]
            .command_zone
            .extend([def.card_def_id.clone(), def.card_def_id.clone()]);
        assert!(
            e.register_card_definitions(vec![def.seal().unwrap()])
                .rejected
                .is_empty()
        );
    }
    for timeout in [false, true] {
        let id = e.create_match(cfg.clone(), 42).unwrap();
        if !timeout {
            assert!(e.concede(id, P2).unwrap().game_over.is_none());
        }
        let result = if timeout {
            e.submit_timeout(id, P1)
        } else {
            e.concede(id, P1)
        }
        .unwrap();
        assert!(result.pending.is_none());
        let over = result.game_over.unwrap();
        assert_eq!(over.winners, [P2, PlayerId::new(3), PlayerId::new(4)]);
        assert_eq!(over.losers, [P1]);
        assert_eq!(
            over.reason,
            if timeout {
                GameOverReason::Timeout
            } else {
                GameOverReason::Concede
            }
        );
        let restored = e
            .deserialize_state(&e.serialize_state(id).unwrap())
            .unwrap();
        assert_eq!(e.game_over(restored).unwrap(), Some(over));
    }
}

// REQ-NET-004, REQ-FMT-003. CR 104.3c, 800.4a.
#[test]
fn req_net_004_multiplayer_departures_once() {
    use crate::view::EngineDomainEvent;
    let mut cfg = config(TimeoutPolicy::AutoPass);
    cfg.format.players.max = 4;
    cfg.starting_player = Some(P1);
    cfg.decks.extend([deck_of(BLUE, 5), deck_of(WHITE, 5)]);
    let mut e = engine();
    let id = e.create_match(cfg, 42).unwrap();
    let first = e.concede(id, P2).unwrap();
    let mut seen = std::collections::BTreeMap::new();
    let mut nonterminal_sba = false;
    let mut step = first;
    for _ in 0..1000 {
        let events = e.get_domain_events(id, Viewer::Spectator).unwrap();
        for event in events {
            if let EngineDomainEvent::PlayerLeftGame { player_id, reason } = event {
                assert!(
                    step.domain_events
                        .contains(&EngineDomainEvent::PlayerLeftGame {
                            player_id: player_id.clone(),
                            reason: reason.clone()
                        })
                );
                nonterminal_sba |= step.pending.is_some() && reason == "LOST_THE_GAME";
                assert!(seen.insert(player_id, reason).is_none());
            }
        }
        let Some(q) = step.pending else { break };
        step = e.submit_timeout(id, q.chooser).unwrap();
    }
    assert!(nonterminal_sba);
    assert_eq!(seen.len(), 3);
    assert_eq!(seen["PLAYER_2"], "CONCEDED");
}
