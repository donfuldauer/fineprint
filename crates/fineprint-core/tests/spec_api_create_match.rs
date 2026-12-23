// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Spec tests: `create_match` and `validate_deck` of the public engine API (REQ-API-002).
//! Black-box: based on FP-077 and the multiplayer seat contract (CR-055).

#[path = "spec_api_support.rs"]
mod support;

use fineprint_core::api::{ApiError, IRulesEngine, RulesEngine};
use fineprint_core::format::{
    DeckSubmission, DeckValidationResult, FormatConfig, PolicyAction, TimeoutPolicy,
    validate_deck as reference_validate,
};
use fineprint_dsl::card::SupportStatus;
use support::*;

fn verdict(r: &DeckValidationResult) -> (bool, Vec<String>, Vec<String>) {
    (
        r.valid,
        r.errors
            .iter()
            .map(|i| i.code.as_str().to_string())
            .collect(),
        r.warnings
            .iter()
            .map(|i| i.code.as_str().to_string())
            .collect(),
    )
}

/// REQ-API-002: same config and seed give byte-identical state and an equal pending choice,
/// in one engine and across engines.
#[test]
fn create_match_is_deterministic() {
    let mut e1 = new_engine();
    let mut e2 = new_engine();
    for seed in [0u64, 1, 99, u64::MAX] {
        let a = start(e1.as_mut(), cfg(), seed);
        let b = start(e1.as_mut(), cfg(), seed);
        let c = start(e2.as_mut(), cfg(), seed);
        let ba = bytes(e1.as_ref(), a);
        assert_eq!(ba, bytes(e1.as_ref(), b), "seed {seed}: same engine");
        assert_eq!(ba, bytes(e2.as_ref(), c), "seed {seed}: fresh engine");
        assert_eq!(pending(e1.as_ref(), a), pending(e1.as_ref(), b));
        assert_eq!(pending(e1.as_ref(), a), pending(e2.as_ref(), c));
        assert!(pending(e1.as_ref(), a).is_some());
    }
}

/// REQ-API-002: session ids are distinct and the sessions are independent.
#[test]
fn sessions_are_independent() {
    let mut e = new_engine();
    let a = start(e.as_mut(), cfg(), 1);
    let b = start(e.as_mut(), cfg(), 1);
    assert_ne!(a, b);
    let before_b = bytes(e.as_ref(), b);
    let _ = run_steps(e.as_mut(), a, 3);
    assert_eq!(
        bytes(e.as_ref(), b),
        before_b,
        "driving one session leaves the other alone"
    );
}

/// REQ-API-002, REQ-FMT-001. CR-055 intersects the engine's 2–32 seat range
/// with the configured range. Rejected counts must leave initialization unchanged.
#[test]
fn unsupported_player_counts() {
    use fineprint_core::view::Viewer;

    let duel = tiny_format(TimeoutPolicy::AutoPass);
    let mut small = duel.clone();
    small.players.min = 1;
    small.players.max = 4;
    let mut multi = duel.clone();
    multi.players = fineprint_core::format::multiplayer().players;
    assert_eq!((multi.players.min, multi.players.max), (3, 32));
    let mut wide = small.clone();
    wide.players.max = 33;

    for (format, rejected, accepted) in [
        (duel, &[1, 3][..], &[2][..]),
        (small, &[0, 1, 5], &[2, 3, 4]),
        (multi, &[2], &[3]),
        (wide, &[33], &[32]),
    ] {
        format.check().expect("valid seat range");
        let config = |n| {
            let decks = [deck(&SEAT0_DECK), deck(&SEAT1_DECK)]
                .into_iter()
                .cycle()
                .take(n)
                .collect();
            config_with(format.clone(), decks)
        };
        let mut engine = new_engine();
        let mut control = new_engine();
        for &n in rejected {
            let result = engine.create_match(config(n), 1);
            assert!(
                matches!(result, Err(ApiError::UnsupportedPlayerCount)),
                "{n} seats for {:?}: {result:?}",
                format.players
            );
        }
        for &n in accepted {
            let id = start(engine.as_mut(), config(n), 1);
            let clean = start(control.as_mut(), config(n), 1);
            assert_eq!(bytes(engine.as_ref(), id), bytes(control.as_ref(), clean));
            let choice = pending(engine.as_ref(), id).expect("opening choice");
            assert_eq!(Some(choice.clone()), pending(control.as_ref(), clean));
            let view = engine
                .get_player_view(id, Viewer::Player(choice.chooser))
                .unwrap();
            assert_eq!(view.players.len(), n);
            for (index, player) in view.players.iter().enumerate() {
                assert_eq!(player.player_id, format!("PLAYER_{}", index + 1));
                assert!(player.in_game);
            }
            step(engine.as_mut(), id);
            assert!(pending(engine.as_ref(), id).is_some());
        }
    }
}

/// REQ-API-002: a deck naming an unregistered card gives `UnknownCard` with that id; on a
/// fresh engine with nothing registered every deck card is unknown.
#[test]
fn unknown_card_is_refused() {
    let mut e = new_engine();
    let bad = deck(&[(ID_GREEN_2_2, 2), (ID_RED_3_1, 2), (ID_UNREGISTERED, 2)]);
    for decks in [
        vec![bad.clone(), deck(&SEAT1_DECK)],
        vec![deck(&SEAT1_DECK), bad.clone()],
    ] {
        match e.create_match(config_with(tiny_format(TimeoutPolicy::AutoPass), decks), 1) {
            Err(ApiError::UnknownCard(id)) => assert_eq!(id, ID_UNREGISTERED),
            other => panic!("expected UnknownCard, got {other:?}"),
        }
    }
    let mut empty = RulesEngine::new();
    let r = empty.create_match(cfg(), 1);
    assert!(matches!(r, Err(ApiError::UnknownCard(_))), "{r:?}");
}

/// REQ-API-002: a format that fails its self-check gives `InvalidFormat`.
#[test]
fn invalid_format_is_refused() {
    let mut e = new_engine();
    let mut variants: Vec<FormatConfig> = Vec::new();
    let mut f = tiny_format(TimeoutPolicy::AutoPass);
    f.format_id = String::new();
    variants.push(f);
    let mut f = tiny_format(TimeoutPolicy::AutoPass);
    f.deck.max_copies = 0;
    variants.push(f);
    let mut f = tiny_format(TimeoutPolicy::AutoPass);
    f.deck.max_main = Some(1);
    variants.push(f);
    let mut f = tiny_format(TimeoutPolicy::AutoPass);
    f.banlist_ref = Some("not a ban list ref".to_string());
    variants.push(f);
    for f in variants {
        assert!(f.check().is_err());
        let r = e.create_match(
            config_with(f, vec![deck(&SEAT0_DECK), deck(&SEAT1_DECK)]),
            1,
        );
        assert!(matches!(r, Err(ApiError::InvalidFormat)), "{r:?}");
    }
}

/// REQ-API-002, REQ-ARCH-000 (CR 103.5): the format self-check passes any hand size, but a
/// match draws one card at a time, so a hand no library can fill is refused up front.
#[test]
fn starting_hand_larger_than_any_library_is_refused() {
    let limit = u32::try_from(fineprint_core::api::MAX_LIBRARY_CARDS).unwrap();
    for size in [limit + 1, u32::MAX] {
        let mut f = tiny_format(TimeoutPolicy::AutoPass);
        f.starting_hand_size = size;
        f.check().unwrap();
        let decks = vec![deck(&SEAT0_DECK), deck(&SEAT1_DECK)];
        let r = new_engine().create_match(config_with(f, decks), 1);
        assert!(matches!(r, Err(ApiError::InvalidFormat)), "{r:?}");
    }
}

/// REQ-API-002: a deck that violates the format (too small, too many copies, a sideboard over
/// the limit) gives `InvalidDeck` carrying the failed validation result, for either seat.
#[test]
fn invalid_deck_is_refused() {
    let mut e = new_engine();
    let small = deck(&[(ID_GREEN_2_2, 2), (ID_RED_3_1, 2)]);
    let copies = deck(&[(ID_GREEN_2_2, 5), (ID_RED_3_1, 1)]);
    let mut side = deck(&SEAT0_DECK);
    side.sideboard = deck(&[(ID_GREEN_4_4, 1)]).main;
    for bad in [small, copies, side] {
        for seat in 0..2 {
            let decks = if seat == 0 {
                vec![bad.clone(), deck(&SEAT1_DECK)]
            } else {
                vec![deck(&SEAT0_DECK), bad.clone()]
            };
            match e.create_match(config_with(tiny_format(TimeoutPolicy::AutoPass), decks), 1) {
                Err(ApiError::InvalidDeck(v)) => {
                    assert!(!v.valid);
                    assert!(!v.errors.is_empty());
                }
                other => panic!("expected InvalidDeck, got {other:?}"),
            }
        }
    }
}

/// REQ-API-002 (REQ-ING-008 card policy): a registered UNSUPPORTED card is rejected by the
/// casual policy, and a PARTIAL card by the tournament policy.
#[test]
fn card_policy_rejection_is_invalid_deck() {
    let mut e = new_engine();
    let base = def(GREEN_2_2);
    let unsupported = restatus(
        &base,
        "test.api_unsupported_card",
        SupportStatus::Unsupported,
    );
    let partial = restatus(&base, "test.api_partial_card", SupportStatus::Partial);
    let rep = e.register_card_definitions(vec![unsupported, partial]);
    assert_eq!(rep.accepted.len(), 2, "{:?}", rep.rejected);

    let with = |id: &str| deck(&[(ID_GREEN_2_2, 2), (ID_RED_3_1, 2), (id, 2)]);
    // Casual: unsupported rejected.
    let casual = tiny_format(TimeoutPolicy::AutoPass);
    assert_eq!(casual.card_policy.on_unsupported, PolicyAction::Reject);
    let d = with("test.api_unsupported_card");
    assert!(!e.validate_deck(&d, &casual).valid);
    let r = e.create_match(config_with(casual.clone(), vec![d, deck(&SEAT1_DECK)]), 1);
    assert!(matches!(r, Err(ApiError::InvalidDeck(_))), "{r:?}");
    // Casual: partial only warns.
    let d = with("test.api_partial_card");
    let v = e.validate_deck(&d, &casual);
    assert!(v.valid && !v.warnings.is_empty(), "{v:?}");
    // Tournament: partial rejected (and auto-parsed is below VERIFIED).
    let t = casual.clone().with_tournament_policy();
    let r = e.create_match(
        config_with(t.clone(), vec![d.clone(), deck(&SEAT1_DECK)]),
        1,
    );
    assert!(matches!(r, Err(ApiError::InvalidDeck(_))), "{r:?}");
    let r = e.create_match(
        config_with(t, vec![deck(&SEAT0_DECK), deck(&SEAT1_DECK)]),
        1,
    );
    assert!(
        matches!(r, Err(ApiError::InvalidDeck(_))),
        "AUTO_PARSED cards are below a VERIFIED minimum: {r:?}"
    );
}

/// REQ-API-002: `validate_deck` agrees with `fineprint_core::format::validate_deck` over the
/// registered definitions, for valid and invalid decks and formats, and never changes engine
/// state.
#[test]
fn validate_deck_agrees_with_the_format_validator() {
    let mut e = new_engine();
    let base = def(GREEN_2_2);
    let extra = vec![
        restatus(&base, "test.api_v_unsupported", SupportStatus::Unsupported),
        restatus(&base, "test.api_v_partial", SupportStatus::Partial),
        restatus(&base, "test.api_v_verified", SupportStatus::Verified),
    ];
    let rep = e.register_card_definitions(extra.clone());
    // REQ-ING-008. A declaration alone cannot put a VERIFIED card into the catalog.
    assert_eq!(rep.rejected.len(), 1);
    assert_eq!(rep.rejected[0].card_def_id, "test.api_v_verified");
    let mut all = library();
    all.extend(
        extra
            .into_iter()
            .filter(|d| d.support_status != SupportStatus::Verified),
    );
    let catalog = DefCatalog(all);
    let banlists = NoBanLists;

    let s = start(e.as_mut(), cfg(), 4);
    let state_before = bytes(e.as_ref(), s);

    let decks: Vec<DeckSubmission> = vec![
        deck(&SEAT0_DECK),
        deck(&SEAT1_DECK),
        deck(&LAND_DECK),
        deck(&[(ID_GREEN_2_2, 2)]),
        deck(&[(ID_GREEN_2_2, 6)]),
        deck(&[(ID_GREEN_2_2, 0), (ID_RED_3_1, 4), (ID_BLUE_1_3, 2)]),
        deck(&[(ID_UNREGISTERED, 3), (ID_RED_3_1, 3)]),
        deck(&[("test.api_v_unsupported", 3), (ID_RED_3_1, 3)]),
        deck(&[("test.api_v_partial", 3), (ID_RED_3_1, 3)]),
        deck(&[("test.api_v_verified", 4), (ID_RED_3_1, 2)]),
        deck(&[(ID_GREEN_2_2, 3), (ID_RED_3_1, 3), (ID_BLUE_1_3, 3)]),
    ];
    let mut formats = vec![
        tiny_format(TimeoutPolicy::AutoPass),
        tiny_format(TimeoutPolicy::GameLoss).with_tournament_policy(),
    ];
    let mut broken = tiny_format(TimeoutPolicy::AutoPass);
    broken.format_id = String::new();
    formats.push(broken);
    let mut valid_seen = false;
    let mut invalid_seen = false;
    for f in &formats {
        for d in &decks {
            let got = e.validate_deck(d, f);
            let want = reference_validate(d, f, &catalog, &banlists);
            assert_eq!(verdict(&got), verdict(&want), "deck {d:?}");
            valid_seen |= got.valid;
            invalid_seen |= !got.valid;
        }
    }
    assert!(valid_seen && invalid_seen);
    assert_eq!(
        bytes(e.as_ref(), s),
        state_before,
        "validate_deck is a pure read"
    );
}

/// A ban-list source with no lists (the tiny formats reference none).
struct NoBanLists;

impl fineprint_core::format::BanListSource for NoBanLists {
    fn ban_list(
        &self,
        _r: &fineprint_core::format::BanListRef,
    ) -> Option<&fineprint_core::format::BanList> {
        None
    }
}

/// REQ-API-002: a refused create_match creates nothing: the next successful session behaves
/// exactly like one on an engine that never saw the refused call.
#[test]
fn refused_create_match_leaves_no_trace() {
    let mut e1 = new_engine();
    let mut e2 = new_engine();
    let _ = e1.create_match(
        config_with(
            tiny_format(TimeoutPolicy::AutoPass),
            vec![deck(&SEAT0_DECK)],
        ),
        3,
    );
    let _ = e1.create_match(
        config_with(
            tiny_format(TimeoutPolicy::AutoPass),
            vec![deck(&[(ID_UNREGISTERED, 6)]), deck(&SEAT1_DECK)],
        ),
        3,
    );
    let a = start(e1.as_mut(), cfg(), 3);
    let b = start(e2.as_mut(), cfg(), 3);
    assert_eq!(bytes(e1.as_ref(), a), bytes(e2.as_ref(), b));
}

/// REQ-API-002: the error type is a standard error with a non-empty Display.
#[test]
fn api_error_is_a_std_error() {
    assert_std_error::<ApiError>();
    let mut e = new_engine();
    let err = e
        .create_match(config_with(tiny_format(TimeoutPolicy::AutoPass), vec![]), 0)
        .unwrap_err();
    assert!(!err.to_string().is_empty());
    let _unused: &dyn IRulesEngine = e.as_ref();
}
