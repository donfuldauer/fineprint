// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Spec tests: `register_card_definitions` / `register_card_database` of the public engine API
//! (REQ-API-002, REQ-ARCH-000, R11). Black-box: written from the FP-077 brief only.
//!
//! Card coverage is a property of the registered database and is never assumed: every
//! accepted definition is counted by its status. A client cannot declare VERIFIED (REQ-ING-008).

#[path = "spec_api_support.rs"]
mod support;

use fineprint_core::api::{
    ApiError, CardDatabaseArtifact, CoverageReport, IRulesEngine, RulesEngine,
};
use fineprint_core::format::TimeoutPolicy;
use fineprint_dsl::card::{CardDefinitionDSL, SupportStatus};
use support::*;

fn counts(c: &CoverageReport) -> [u64; 5] {
    [
        c.cards_total,
        c.verified,
        c.auto_parsed,
        c.partial,
        c.unsupported,
    ]
}

fn statuses() -> Vec<CardDefinitionDSL> {
    let base = def(BLUE_1_3);
    vec![
        restatus(&base, "test.api_r_verified", SupportStatus::Verified),
        restatus(&base, "test.api_r_auto", SupportStatus::AutoParsed),
        restatus(&base, "test.api_r_partial", SupportStatus::Partial),
        restatus(&base, "test.api_r_unsupported", SupportStatus::Unsupported),
        restatus(&base, "test.api_r_verified_2", SupportStatus::Verified),
    ]
}

/// REQ-API-002: valid definitions are accepted by id; the coverage counts follow each
/// definition's support status; `database_loaded` stays false for loose definitions.
#[test]
fn valid_definitions_are_accepted_and_counted() {
    let mut e = RulesEngine::new();
    let lib = library();
    let n = lib.len() as u64;
    let rep = e.register_card_definitions(lib.clone());
    assert!(rep.rejected.is_empty(), "{:?}", rep.rejected);
    let mut ids: Vec<String> = lib.iter().map(|d| d.card_def_id.clone()).collect();
    let mut got = rep.accepted.clone();
    ids.sort();
    got.sort();
    assert_eq!(got, ids);
    // The fixtures are all AUTO_PARSED.
    assert!(
        lib.iter()
            .all(|d| d.support_status == SupportStatus::AutoParsed)
    );
    assert_eq!(counts(&rep.coverage), [n, 0, n, 0, 0]);
    assert!(!rep.coverage.database_loaded);
    assert_eq!(counts(&e.engine_info().card_coverage), [n, 0, n, 0, 0]);

    let rep = e.register_card_definitions(statuses());
    assert_eq!(rep.rejected.len(), 2);
    assert_eq!(rep.rejected[0].card_def_id, "test.api_r_verified");
    assert_eq!(rep.rejected[1].card_def_id, "test.api_r_verified_2");
    assert_eq!(rep.accepted.len(), 3);
    assert_eq!(counts(&rep.coverage), [n + 3, 0, n + 1, 1, 1]);
    assert!(!rep.coverage.database_loaded);
    let info = e.engine_info().card_coverage;
    assert_eq!(counts(&info), counts(&rep.coverage));
    assert_eq!(
        info.cards_total,
        info.verified + info.auto_parsed + info.partial + info.unsupported
    );
}

/// REQ-API-002, R11: a definition whose hash does not match (declared hash edited, or content
/// edited after hashing) is rejected with its id, is not counted, and is not usable by
/// create_match (`UnknownCard`).
#[test]
fn tampered_definitions_are_rejected_and_unusable() {
    let base = restatus(
        &def(GREEN_2_2),
        "test.api_tamper",
        SupportStatus::AutoParsed,
    );
    for bad in [tampered_hash(&base), tampered_content(&base)] {
        let mut e = new_engine();
        let before = counts(&e.engine_info().card_coverage);
        let rep = e.register_card_definitions(vec![bad]);
        assert!(rep.accepted.is_empty(), "{:?}", rep.accepted);
        assert_eq!(rep.rejected.len(), 1);
        assert_eq!(rep.rejected[0].card_def_id, "test.api_tamper");
        assert_eq!(
            counts(&rep.coverage),
            before,
            "a rejected card is not counted"
        );
        let d = deck(&[("test.api_tamper", 2), (ID_RED_3_1, 2), (ID_BLUE_1_3, 2)]);
        let r = e.create_match(
            config_with(
                tiny_format(TimeoutPolicy::AutoPass),
                vec![d, deck(&SEAT1_DECK)],
            ),
            1,
        );
        match r {
            Err(ApiError::UnknownCard(id)) => assert_eq!(id, "test.api_tamper"),
            other => panic!("expected UnknownCard, got {other:?}"),
        }
    }
}

/// REQ-API-002: a batch mixing valid and tampered definitions accepts the valid ones only.
#[test]
fn mixed_batch() {
    let mut e = RulesEngine::new();
    let good = restatus(
        &def(RED_3_1),
        "test.api_mix_good",
        SupportStatus::AutoParsed,
    );
    let bad = tampered_hash(&restatus(
        &def(RED_3_1),
        "test.api_mix_bad",
        SupportStatus::Verified,
    ));
    let rep = e.register_card_definitions(vec![bad, good]);
    assert_eq!(rep.accepted, vec!["test.api_mix_good".to_string()]);
    assert_eq!(rep.rejected.len(), 1);
    assert_eq!(rep.rejected[0].card_def_id, "test.api_mix_bad");
    assert_eq!(
        counts(&rep.coverage),
        [1, 0, 1, 0, 0],
        "no VERIFIED from a bad definition"
    );
}

/// REQ-API-002: registering the same definition twice is idempotent.
#[test]
fn same_definition_twice_is_idempotent() {
    let mut e = new_engine();
    let first = counts(&e.engine_info().card_coverage);
    let rep = e.register_card_definitions(library());
    assert!(rep.rejected.is_empty(), "{:?}", rep.rejected);
    assert_eq!(counts(&rep.coverage), first);
    // Twice in one batch, too.
    let d = restatus(&def(GREEN_4_4), "test.api_twice", SupportStatus::AutoParsed);
    let rep = e.register_card_definitions(vec![d.clone(), d]);
    assert!(rep.rejected.is_empty(), "{:?}", rep.rejected);
    assert_eq!(rep.coverage.cards_total, first[0] + 1);
    assert_eq!(rep.coverage.verified, 0);
    assert_eq!(rep.coverage.auto_parsed, first[2] + 1);
    // And the cards still play.
    let s = start(e.as_mut(), cfg(), 1);
    assert!(pending(e.as_ref(), s).is_some());
}

/// REQ-API-002: a different definition under an already registered id is rejected and the
/// registered one stays in force.
#[test]
fn different_definition_under_existing_id_is_rejected() {
    let mut e = new_engine();
    let before = counts(&e.engine_info().card_coverage);
    let mut changed = def(GREEN_2_2);
    changed.digital_only = !changed.digital_only;
    let changed = changed.seal().expect("seal");
    changed.verify_hash().expect("valid hash");
    let rep = e.register_card_definitions(vec![changed]);
    assert!(rep.accepted.is_empty(), "{:?}", rep.accepted);
    assert_eq!(rep.rejected.len(), 1);
    assert_eq!(rep.rejected[0].card_def_id, ID_GREEN_2_2);
    assert_eq!(counts(&rep.coverage), before);
    // The original definition still validates (not digital-only, still playable).
    assert!(
        e.validate_deck(&deck(&SEAT0_DECK), &tiny_format(TimeoutPolicy::AutoPass))
            .valid
    );
}

/// REQ-API-002, REQ-ARCH-000: `database_loaded` becomes true only through
/// register_card_database; the artifact's cards are accepted and counted by status; an empty
/// artifact is accepted without panic.
#[test]
fn register_card_database() {
    // Empty artifact on a fresh engine.
    let mut e = RulesEngine::new();
    assert!(!e.engine_info().card_coverage.database_loaded);
    let rep = e.register_card_database(CardDatabaseArtifact::InMemory {
        database_version: "test.db@1".to_string(),
        cards: Vec::new(),
    });
    assert!(rep.accepted.is_empty() && rep.rejected.is_empty());
    assert!(rep.coverage.database_loaded);
    assert_eq!(counts(&rep.coverage), [0, 0, 0, 0, 0]);

    // A real artifact.
    let mut e = RulesEngine::new();
    let rep = e.register_card_definitions(library());
    assert!(!rep.coverage.database_loaded);
    let mut cards = statuses();
    cards.push(tampered_hash(&restatus(
        &def(GREEN_2_2),
        "test.api_db_bad",
        SupportStatus::Verified,
    )));
    let rep = e.register_card_database(CardDatabaseArtifact::InMemory {
        database_version: "test.db@2".to_string(),
        cards,
    });
    assert!(rep.coverage.database_loaded);
    assert_eq!(rep.accepted.len(), 3);
    assert_eq!(rep.rejected.len(), 3);
    assert_eq!(rep.rejected[0].card_def_id, "test.api_r_verified");
    assert_eq!(rep.rejected[1].card_def_id, "test.api_r_verified_2");
    assert_eq!(rep.rejected[2].card_def_id, "test.api_db_bad");
    assert_eq!(rep.coverage.verified, 0, "no VERIFIED by declaration");
    assert_eq!(rep.coverage.partial, 1);
    assert_eq!(rep.coverage.unsupported, 1);
    assert!(e.engine_info().card_coverage.database_loaded);
    // Loose definitions afterwards keep the database flag.
    let rep = e.register_card_definitions(Vec::new());
    assert!(rep.coverage.database_loaded);
}

/// REQ-API-002, R12: registering many re-sealed definitions with literal-seeded statuses and
/// occasional tampering never panics and always counts accepted definitions by status.
#[test]
fn property_registration_counts() {
    let mut rng = Rng::new(0x00A1_0E61);
    let base = def(WHITE_1_1);
    let all = [
        SupportStatus::Verified,
        SupportStatus::AutoParsed,
        SupportStatus::Partial,
        SupportStatus::Unsupported,
    ];
    let mut e = RulesEngine::new();
    let mut want = [0u64; 5];
    for i in 0..60u32 {
        let status = all[rng.below(4) as usize];
        let d = restatus(&base, &format!("test.api_p_{i:03}"), status);
        let tamper = rng.below(4) == 0;
        let d = if tamper { tampered_hash(&d) } else { d };
        let rep = e.register_card_definitions(vec![d]);
        if tamper || status == SupportStatus::Verified {
            assert_eq!(rep.rejected.len(), 1);
        } else {
            assert_eq!(rep.accepted.len(), 1);
            want[0] += 1;
            want[1 + all.iter().position(|s| *s == status).unwrap_or(0)] += 1;
        }
        assert_eq!(counts(&rep.coverage), want, "after {i}");
    }
}

/// REQ-ARCH-000: registration changes card coverage, never rules parity.
#[test]
fn registration_never_changes_rules_parity() {
    let mut e = RulesEngine::new();
    let parity = format!("{:?}", e.engine_info().rules_parity);
    let _ = e.register_card_definitions(library());
    let _ = e.register_card_definitions(statuses());
    let _ = e.register_card_database(CardDatabaseArtifact::InMemory {
        database_version: "test.db@3".to_string(),
        cards: Vec::new(),
    });
    assert_eq!(format!("{:?}", e.engine_info().rules_parity), parity);
    let _unused: &dyn IRulesEngine = &e;
}
