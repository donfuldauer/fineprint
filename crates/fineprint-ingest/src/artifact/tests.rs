// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

use super::*;
use crate::import::normalize::normalize_card;
use fineprint_dsl::card::{Legality, SupportStatus};
use serde_json::json;

const ID: &str = "00000000-0000-0000-0000-000000000100";
const OTHER: &str = "00000000-0000-0000-0000-000000000101";

fn raw(id: &str, text: &str) -> serde_json::Value {
    json!({"oracle_id":id,"name":"Synthetic Sample","set":"demo","layout":"normal","type_line":"Creature","mana_cost":"{2}","power":"2","toughness":"2","oracle_text":text,"legalities":{"modern":"legal"}})
}

fn sample() -> Build {
    let records = [
        normalize_card(&raw(OTHER, "")).unwrap(),
        normalize_card(&raw(ID, "")).unwrap(),
    ];
    status::build(
        &records,
        &Grammar::new(
            RulesVocabulary::bundled().unwrap(),
            &TokenizerConfig::default(),
        ),
        &Overrides::default(),
        &BTreeMap::new(),
    )
    .unwrap()
}

// REQ-ING-014, REQ-ING-013. The root depends on the sorted definitions only.
#[test]
fn byte_stable_and_bound() {
    let build = sample();
    let sets = Printings::from([(ID.into(), ["test".into()].into())]);
    let bytes = encode(&build, &sets).unwrap();
    let db = CompiledDatabase::decode(&bytes).unwrap();
    assert_eq!(db.cards()[0].card_def_id, ID);
    assert_eq!(bytes, encode(&build, &sets).unwrap());
    assert_eq!(db.manifest().counts.auto_parsed, 2);
    assert_eq!(
        db.manifest().coverage.by_format["open-duel"][&Legality::Legal].auto_parsed,
        2
    );
    assert_eq!(db.manifest().coverage.by_set["test"].auto_parsed, 1);
    assert_eq!(
        db.manifest().vocabulary,
        *RulesVocabulary::bundled().unwrap()
    );
    let other = encode(&build, &Printings::new()).unwrap();
    assert_ne!(bytes, other);
    assert_eq!(
        db.manifest().root,
        CompiledDatabase::decode(&other).unwrap().manifest().root
    );
    let signed = encode_signed(&build, &sets, |d| Ok(d.to_vec())).unwrap();
    assert!(CompiledDatabase::decode(&signed).is_err());
    assert!(CompiledDatabase::decode_signed(&signed, |_, _| false).is_err());
    assert!(CompiledDatabase::decode_signed(&bytes, |_, _| true).is_err());
    assert_eq!(
        db,
        CompiledDatabase::decode_signed(&signed, |d, s| d == s).unwrap()
    );
    assert!(encode_signed(&build, &sets, |_| Err("signing failed".into())).is_err());
    assert!(encode_signed(&build, &sets, |_| Ok(vec![0; 8193])).is_err());
}

// REQ-ING-013. Distinct cards per pattern, deterministic ties and retained raw gaps.
#[test]
fn gaps_ranked_once_per_card() {
    let mut build = sample();
    for (key, d) in &mut build.definitions {
        let mut gaps = vec!["f0a1: Missing 7".to_owned(), "f0a2: missing 12".to_owned()];
        if key == ID {
            gaps.push("f0a3: Another".into());
        }
        d.support_status = SupportStatus::Partial;
        d.known_gaps = Some(gaps);
        *d = d.clone().seal().unwrap();
    }
    let db = CompiledDatabase::decode(&encode(&build, &Printings::new()).unwrap()).unwrap();
    let report = &db.manifest().coverage;
    assert_eq!(report.partial_cards[ID].len(), 3);
    assert_eq!(
        report.residue,
        [("missing #".to_owned(), 2), ("another".to_owned(), 1)]
    );
}

// REQ-ING-014, R12. Check structural validation even when the sender
// recomputes the outer digest. Every random slice must terminate safely.
#[test]
fn malformed_inputs() {
    let mut build = sample();
    let bytes = encode(&build, &Printings::new()).unwrap();
    for i in [0, 1, 4, 5, 36, 37, 38, 41, 44, bytes.len() - 1] {
        assert!(CompiledDatabase::decode(&bytes[..i]).is_err());
        let mut bad = bytes.clone();
        bad[i] ^= 1;
        assert!(CompiledDatabase::decode(&bad).is_err());
    }
    let mut seed = 42u64;
    for n in 0..512 {
        let mut data = vec![0u8; n];
        for byte in &mut data {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            *byte = seed.to_le_bytes()[7];
        }
        assert!(CompiledDatabase::decode(&data).is_err());
        let mut framed = bytes[..41].to_vec();
        framed[5..37].copy_from_slice(sha256(&data).as_bytes());
        framed.extend(data);
        assert!(CompiledDatabase::decode(&framed).is_err());
    }
    let db = CompiledDatabase::decode(&bytes).unwrap();
    let mut forged = bytes.clone();
    let pos = forged
        .windows(64)
        .position(|s| s == db.manifest().root.as_bytes())
        .unwrap();
    forged[pos] = if forged[pos] == b'1' { b'0' } else { b'1' };
    let sum = sha256(&forged[41..]);
    forged[5..37].copy_from_slice(sum.as_bytes());
    assert!(CompiledDatabase::decode(&forged).is_err());
    let mut long = bytes.clone();
    long.extend([0; 4]);
    let sum = sha256(&long[41..]);
    long[5..37].copy_from_slice(sum.as_bytes());
    assert!(CompiledDatabase::decode(&long).is_err());
    assert!(
        encode(
            &build,
            &Printings::from([("absent".into(), Default::default())])
        )
        .is_err()
    );
    build.behavioral_tests.insert(ID.into(), vec![vec![0xff]]);
    assert!(encode(&build, &Printings::new()).is_err());
    build.behavioral_tests.clear();
    let mut d = build.definitions.remove(ID).unwrap();
    d.support_status = SupportStatus::Verified;
    build.definitions.insert(ID.into(), d.seal().unwrap());
    assert!(encode(&build, &Printings::new()).is_err());
}

// REQ-ING-000, REQ-ING-013, REQ-ING-014. Exercise the actual cache-to-file command.
#[test]
fn offline_build() {
    let dir = std::env::temp_dir().join(format!("fpdb-cli-{}", std::process::id()));
    std::fs::create_dir_all(dir.join(SCRYFALL_DIR)).unwrap();
    let src = dir.join(SCRYFALL_DIR).join(ORACLE_CARDS_FILE);
    let out = dir.join("sample.fpdb");
    let report = dir.join("report.json");
    std::fs::write(src, json!([raw(ID, ""), raw(OTHER, "")]).to_string()).unwrap();
    std::fs::write(dir.join(SCRYFALL_DIR).join(crate::import::RULINGS_FILE),
        json!([{"oracle_id":ID,"source":"synthetic","published_at":"2026-11-06","comment":"Check power."}]).to_string()).unwrap();
    let mut args: Vec<OsString> = vec![
        "--cache".into(),
        dir.clone().into(),
        "--out".into(),
        out.clone().into(),
        "--report".into(),
        report.clone().into(),
    ];
    let mut stdout = Vec::new();
    assert_eq!(run_build(&args, &mut stdout, &mut vec![]), 0);
    assert!(!String::from_utf8(stdout).unwrap().contains("Synthetic"));
    let bytes = std::fs::read(&out).unwrap();
    let summary: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&report).unwrap()).unwrap();
    assert_eq!(summary["smokeTestsPassed"], 2);
    assert_eq!(summary["rulingCandidates"].as_array().unwrap().len(), 1);
    assert_eq!(summary["coverage"]["bySet"]["demo"]["autoParsed"], 2);
    let atomic = dir.join("catalog.json");
    let mut extras = args.clone();
    extras.extend(["--spellbooks".into(), atomic.clone().into()]);
    assert!(run(&extras).is_err());
    std::fs::write(&atomic, "[]").unwrap();
    assert!(run(&extras).is_err());
    let fixture = br#"{"data":{}}"#;
    std::fs::write(&atomic, fixture).unwrap();
    run(&extras).unwrap();
    let metadata: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&report).unwrap()).unwrap();
    assert_eq!(
        metadata["sources"]["spellbooks"]["sha256"],
        sha256(fixture).to_hex()
    );
    assert_eq!(metadata["sources"]["spellbooks"]["pools"], 0);
    assert_eq!(std::fs::read(&out).unwrap(), bytes);
    extras[3] = atomic.into();
    assert!(run(&extras).is_err());
    args.extend(["--previous".into(), out.clone().into()]);
    run(&args).unwrap();
    assert_eq!(std::fs::read(&out).unwrap(), bytes);
    args[5] = out.into();
    assert!(run(&args).is_err());
    assert_eq!(run_build(&[], &mut vec![], &mut vec![]), 2);
    for bad in [["--out", "--foo"], ["--unknown", "x"]] {
        assert!(options(&bad.map(OsString::from)).is_err());
    }
    assert!(options(&["--out".into()]).is_err());
    std::fs::remove_dir_all(dir).unwrap();
}

// REQ-API-002, REQ-ARCH-000, REQ-ING-013/014. The trait object accepts
// complete synthetic files and reports exactly what the writer measured.
#[test]
fn compiled_registration() {
    use fineprint_core::api::{CardDatabaseArtifact, IRulesEngine, RulesEngine};
    let mut build = sample();
    let sets = Printings::from([(ID.into(), ["demo".into()].into())]);
    let bytes = encode(&build, &sets).unwrap();
    let mut engine = RulesEngine::new();
    let api: &mut dyn IRulesEngine = &mut engine;
    assert!(CardDatabaseArtifact::from_bytes(&bytes[..bytes.len() - 1]).is_err());
    assert!(!api.engine_info().card_coverage.database_loaded);
    let artifact = CardDatabaseArtifact::from_bytes(&bytes).unwrap();
    assert_eq!(artifact.cards().len(), 2);
    let report = api.register_card_database(artifact);
    assert!(report.rejected.is_empty(), "{report:?}");
    assert_eq!(report.accepted, [ID, OTHER]);
    assert!(report.coverage.database_loaded);
    let db = CompiledDatabase::decode(&bytes).unwrap();
    assert_eq!(
        report.coverage.auto_parsed,
        db.manifest().counts.auto_parsed
    );
    assert_eq!(report.coverage.details, db.manifest().coverage);
    assert_eq!(api.engine_info().card_coverage, report.coverage);
    let signed = encode_signed(&build, &sets, |d| Ok(d.to_vec())).unwrap();
    let again = api.register_card_database(
        CardDatabaseArtifact::from_signed_bytes(&signed, |d, s| d == s).unwrap(),
    );
    assert_eq!(again, report);
    build.definitions.remove(OTHER);
    let conflicting = api.register_card_database(
        CardDatabaseArtifact::from_bytes(&encode(&build, &sets).unwrap()).unwrap(),
    );
    assert!(conflicting.accepted.is_empty());
    assert_eq!(conflicting.rejected.len(), 1);
    assert_eq!(api.engine_info().card_coverage, report.coverage);
}

// REQ-ING-008, REQ-ING-014, REQ-API-002. Even a valid checksum and fresh
// verification hash cannot substitute for passing the original behavior.
#[test]
fn reexecutes_behavioral_tests_atomically() {
    use fineprint_core::{
        api::{CardDatabaseArtifact, IRulesEngine, RulesEngine},
        support::{CardOverride, Change},
    };
    let mut build = sample();
    let mut engine = RulesEngine::new();
    let base = &build.definitions[ID];
    let test = serde_json::to_vec(&json!({
        "pzlVersion":1,"title":"subject characteristics","requirements":["REQ-ING-010"],"cr":[],
        "format":"testformat","rulesBaseline":fineprint_core::format::RULES_BASELINE,
        "cardDatabase":{"version":"1","definitionHashes":{(ID):base.definition_hash}},
        "prngSeed":1,"players":[{"id":"p1","life":20},{"id":"p2","life":20}],
        "battlefield":[{"id":"o","owner":"p1","card":ID}],"stack":[],
        "turn":{"number":1,"activePlayer":"p1","phase":"PRECOMBAT_MAIN","step":"MAIN"},
        "priority":"p1","script":[],
        "assertions":[{"kind":"characteristics","object":"o","expect":{"power":2}}]
    }))
    .unwrap();
    engine.register_card_definitions(vec![base.clone()]);
    let submission = CardOverride {
        source_id: ID.into(),
        rules_text_hash: base.source.rules_text_hash.clone(),
        override_source: None,
        change: Change::TestsOnly,
        tests: vec![test.clone()],
    };
    assert_eq!(
        engine
            .register_card_overrides(vec![submission.clone()])
            .coverage
            .verified,
        1
    );
    build
        .definitions
        .insert(ID.into(), engine.card_definition(ID).unwrap().clone());
    build.behavioral_tests.insert(ID.into(), vec![test]);
    let sets = Printings::from([(ID.into(), ["demo".into()].into())]);
    let mut loaded = RulesEngine::new();
    let db = CardDatabaseArtifact::from_bytes(&encode(&build, &sets).unwrap()).unwrap();
    let report = loaded.register_card_database(db);
    assert_eq!(report.coverage.verified, 1, "{report:?}");
    let revoked = loaded.register_card_overrides(vec![CardOverride {
        tests: vec![],
        ..submission
    }]);
    assert_eq!(revoked.coverage.verified, 0);
    assert_eq!(revoked.coverage.details.by_set["demo"].auto_parsed, 1);
    build
        .behavioral_tests
        .insert(ID.into(), vec![b"{}".to_vec()]);
    let db = CardDatabaseArtifact::from_bytes(&encode(&build, &sets).unwrap()).unwrap();
    let mut fresh = RulesEngine::new();
    let report = fresh.register_card_database(db);
    assert_eq!(report.rejected.len(), 1);
    assert_eq!(report.accepted.len(), 0);
    assert_eq!(report.coverage.cards_total, 0);
    assert!(!report.coverage.database_loaded);
}

// REQ-ING-007/012. Stale and current client definitions must survive a round trip.
#[test]
fn client_definition_and_stale_marker() {
    use fineprint_core::{
        api::{CardDatabaseArtifact, IRulesEngine, RulesEngine},
        support::{CardOverride, Change},
    };
    let mut build = sample();
    let mut engine = RulesEngine::new();
    let d = &build.definitions[ID];
    engine.register_card_definitions(vec![d.clone()]);
    engine.register_card_overrides(vec![CardOverride {
        source_id: ID.into(),
        rules_text_hash: d.source.rules_text_hash.clone(),
        override_source: Some("local".into()),
        change: Change::Definition(Box::new(d.clone())),
        tests: vec![],
    }]);
    let mut changed = d.clone();
    changed.source.rules_text_hash = "0".repeat(64);
    for stale in [false, true] {
        if stale {
            engine.register_card_definitions(vec![changed.clone().seal().unwrap()]);
            build.changes.insert(
                ID.into(),
                status::ChangeDiff {
                    previous_hash: build.definitions[ID].source.rules_text_hash.clone(),
                    current_hash: changed.source.rules_text_hash.clone(),
                    face_hashes: vec![],
                    fields: vec![],
                    stale_override: true,
                },
            );
        }
        build
            .definitions
            .insert(ID.into(), engine.card_definition(ID).unwrap().clone());
        let mut loaded = RulesEngine::new();
        let bytes = encode(&build, &Printings::new()).unwrap();
        let report =
            loaded.register_card_database(CardDatabaseArtifact::from_bytes(&bytes).unwrap());
        assert!(report.rejected.is_empty(), "{report:?}");
        assert_eq!(loaded.card_definition(ID), engine.card_definition(ID));
        assert_eq!(loaded.get_card_support_report()[0].stale, stale);
    }
}

// REQ-ING-013/014. Tokens live in the record stream and the token index,
// independently of the predefined-token vocabulary.
#[test]
fn token_index_native_counts_and_bad_keys() {
    use fineprint_dsl::card::{CardDefinitionDSL, LayoutBehavior};
    let mut b = sample();
    let mut land = CardDefinitionDSL::from_json(include_bytes!(
        "../../../../tests/fixtures/cards/lands/mana_land_green.json"
    ))
    .unwrap();
    land.source.rules_baseline = fineprint_core::format::RULES_BASELINE.into();
    b.definitions
        .insert(land.card_def_id.clone(), land.seal().unwrap());
    let mut token = b.definitions.remove(OTHER).unwrap();
    token.layout = LayoutBehavior::Token;
    b.definitions.insert(OTHER.into(), token.seal().unwrap());
    let bytes = encode(&b, &Printings::new()).unwrap();
    let db = CompiledDatabase::decode(&bytes).unwrap();
    assert_eq!(db.manifest().tokens, [OTHER]);
    assert_eq!(db.manifest().coverage.native_cards, 1);
    assert_eq!(db.manifest().coverage.native_effects, 1);
    let mut invalid = b.definitions.remove(OTHER).unwrap();
    invalid.source.rules_baseline = "wrong".into();
    b.definitions.insert(OTHER.into(), invalid.seal().unwrap());
    assert!(encode(&b, &Printings::new()).is_err());
    let moved = b.definitions.remove(OTHER).unwrap();
    b.definitions.insert("wrong".into(), moved);
    assert!(encode(&b, &Printings::new()).is_err());
}

// REQ-ING-014, REQ-ING-013. The atomic rename replaces a symbolic link itself, so a report
// linked to the database cannot overwrite it and is not a path conflict.
#[cfg(unix)]
#[test]
fn symlinked_report_is_replaced() {
    let dir = std::env::temp_dir().join(format!("fpdb-report-link-{}", std::process::id()));
    std::fs::create_dir_all(dir.join(SCRYFALL_DIR)).unwrap();
    let src = dir.join(SCRYFALL_DIR).join(ORACLE_CARDS_FILE);
    std::fs::write(src, json!([raw(ID, "")]).to_string()).unwrap();
    let (out, report) = (dir.join("sample.fpdb"), dir.join("report.json"));
    std::fs::write(&out, "old").unwrap();
    std::os::unix::fs::symlink(&out, &report).unwrap();
    let args: Vec<OsString> = vec![
        "--cache".into(),
        dir.clone().into(),
        "--out".into(),
        out.clone().into(),
        "--report".into(),
        report.clone().into(),
    ];
    let mut stderr = Vec::new();
    let code = run_build(&args, &mut vec![], &mut stderr);
    assert_eq!(code, 0, "{}", String::from_utf8_lossy(&stderr));
    assert!(CompiledDatabase::decode(&std::fs::read(&out).unwrap()).is_ok());
    assert!(!report.symlink_metadata().unwrap().is_symlink());
    let summary: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&report).unwrap()).unwrap();
    assert_eq!(summary["smokeTestsPassed"], 1);
    std::fs::remove_dir_all(dir).unwrap();
}

// REQ-ING-014. A failing scenario must not mask failures in another partition.
#[test]
fn smoke_workers_check_every_job_in_definition_order() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let jobs = (0..100).collect::<Vec<usize>>();
    let visits = jobs
        .iter()
        .map(|_| AtomicUsize::default())
        .collect::<Vec<_>>();
    let run = |workers| {
        check_ordered(&jobs, workers, |&i| {
            visits[i].fetch_add(1, Ordering::Relaxed);
            if i % 10 == 0 {
                Err(format!("case {i}"))
            } else {
                Ok(())
            }
        })
        .unwrap_err()
    };
    let serial = run(1);
    assert_eq!(run(4), serial);
    assert_eq!(run(3), serial);
    assert!(serial.contains("10 failure(s) in 100"));
    assert!(serial.ends_with("case 60 | case 70"));
    assert!(visits.iter().all(|n| n.load(Ordering::Relaxed) == 3));
    assert_eq!(check_ordered(&jobs, 10, |_| Ok(())), Ok(100));
    assert_eq!(check_ordered::<usize>(&[], 0, |_| unreachable!()), Ok(0));
    assert_eq!(verify_generated(&sample(), 4), Ok(2));
}
