// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Spec tests: `engine_info` of the public engine API (REQ-ARCH-000, REQ-API-002).
//! Black-box: written from the FP-077 brief only.
//!
//! SRS 1.2: rules parity (a property of the engine binary) and card coverage (a property of
//! the card database) are reported separately; card coverage is never assumed.

#[path = "spec_api_support.rs"]
mod support;

use fineprint_core::api::{
    CardDatabaseArtifact, EngineInfo, IRulesEngine, ParityLevel, ParityReport, RulesEngine,
};
use fineprint_core::format::RULES_BASELINE;
use fineprint_dsl::card::{DSL_VERSION, SupportStatus};
use support::*;

fn identity(i: &EngineInfo) -> String {
    format!(
        "{}|{}|{}|{}|{:?}|{:?}",
        i.engine_version,
        i.rules_baseline,
        i.dsl_schema_version,
        i.prng_algorithm_id,
        i.extensions,
        i.rules_parity
    )
}

/// REQ-ARCH-000: the engine identity fields carry the published constants.
#[test]
fn engine_info_identity_fields() {
    let e = RulesEngine::new();
    let i = e.engine_info();
    assert!(!i.engine_version.is_empty());
    assert_eq!(i.rules_baseline, RULES_BASELINE);
    assert_eq!(i.rules_baseline, "CR-2026-11-06");
    assert_eq!(i.dsl_schema_version, DSL_VERSION);
    assert_eq!(i.dsl_schema_version, "1.0");
    assert_eq!(i.prng_algorithm_id, fineprint_base::prng::ALGORITHM_ID);
    assert_eq!(i.prng_algorithm_id, "PCG64-DXSM");
    let parity: &ParityReport = &i.rules_parity;
    assert_eq!(parity.baseline, RULES_BASELINE);
    assert!(matches!(
        parity.level,
        ParityLevel::Partial | ParityLevel::Full
    ));
    // Extensions are identifiers; none is empty.
    assert!(i.extensions.iter().all(|x| !x.is_empty()));
}

/// REQ-ARCH-000: the same value on every call, on a fresh engine and on `Default`, and through
/// the trait object.
#[test]
fn engine_info_is_stable() {
    let a = RulesEngine::new();
    let b = RulesEngine::default();
    let boxed: Box<dyn IRulesEngine> = Box::new(RulesEngine::new());
    let first = identity(&a.engine_info());
    for _ in 0..5 {
        assert_eq!(identity(&a.engine_info()), first);
    }
    assert_eq!(identity(&b.engine_info()), first);
    assert_eq!(identity(&boxed.engine_info()), first);
    assert_eq!(
        format!("{:?}", a.engine_info().card_coverage),
        format!("{:?}", b.engine_info().card_coverage)
    );
}

/// REQ-ARCH-000: card coverage is never assumed: a fresh engine reports no cards and no
/// database.
#[test]
fn fresh_engine_assumes_no_coverage() {
    let c = RulesEngine::new().engine_info().card_coverage;
    assert!(!c.database_loaded);
    assert_eq!(
        [
            c.cards_total,
            c.verified,
            c.auto_parsed,
            c.partial,
            c.unsupported
        ],
        [0, 0, 0, 0, 0]
    );
}

/// REQ-ARCH-000, REQ-API-002: registering cards and running matches change card coverage
/// (resp. nothing) but never rules parity or the identity fields.
#[test]
fn coverage_moves_parity_does_not() {
    let mut e = RulesEngine::new();
    let before = identity(&e.engine_info());
    let cov0 = format!("{:?}", e.engine_info().card_coverage);
    let _ = e.register_card_definitions(library());
    let cov1 = format!("{:?}", e.engine_info().card_coverage);
    assert_ne!(cov0, cov1, "coverage reflects the registered cards");
    assert_eq!(identity(&e.engine_info()), before);
    let v = restatus(
        &def(RED_3_1),
        "test.api_info_verified",
        SupportStatus::Verified,
    );
    let refused = e.register_card_definitions(vec![v]);
    assert_eq!(refused.rejected.len(), 1);
    assert_eq!(e.engine_info().card_coverage.verified, 0);
    let _ = e.register_card_database(CardDatabaseArtifact::InMemory {
        database_version: "test.db@info".to_string(),
        cards: Vec::new(),
    });
    assert!(e.engine_info().card_coverage.database_loaded);
    assert_eq!(identity(&e.engine_info()), before);
    let s = e.create_match(cfg(), 1).expect("create");
    let cov2 = format!("{:?}", e.engine_info().card_coverage);
    let _ = run_steps(&mut e, s, 5);
    assert_eq!(identity(&e.engine_info()), before);
    assert_eq!(format!("{:?}", e.engine_info().card_coverage), cov2);
}
