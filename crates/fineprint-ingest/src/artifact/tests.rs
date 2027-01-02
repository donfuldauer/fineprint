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
    // A suite that doesn't pass here costs the card its VERIFIED, and nobody the database.
    assert!(report.rejected.is_empty(), "{report:?}");
    assert_eq!(report.coverage.cards_total, 2);
    assert_eq!(report.coverage.verified, 0);
    assert!(report.coverage.database_loaded);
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
    assert_eq!(verify_generated(&sample(), 4, &Mutex::default()), Ok(2));
}

/// REQ-ING-010. A written reading that does something else than its card's smoke test expects
/// leaves that card unread. The rest of the database is built.
#[test]
fn a_failing_reading_costs_only_its_card() {
    let dir = std::env::temp_dir().join(format!("fpdb-readings-{}", std::process::id()));
    std::fs::create_dir_all(dir.join(SCRYFALL_DIR)).unwrap();
    let text = "Let this card be somewhere else.";
    let mut other = raw(OTHER, text);
    other["type_line"] = json!("Sorcery");
    for stat in ["power", "toughness"] {
        other.as_object_mut().unwrap().remove(stat);
    }
    std::fs::write(
        dir.join(SCRYFALL_DIR).join(ORACLE_CARDS_FILE),
        json!([raw(ID, ""), other]).to_string(),
    )
    .unwrap();
    let readings = dir.join("readings.json");
    let away = json!({"kind":"SPELL","abilityId":"@","effect":[{"op":"REPEAT","times":{"LITERAL":1},"body":[
            {"op":"MOVE","objects":{"ref":"SELF"},"toZone":"EXILE"}]}]});
    std::fs::write(
        &readings,
        json!({"version":1,"lines":[{"sourceId":OTHER,"face":0,"ability":0,
            "textHash":sha256(text.as_bytes()).to_hex(),"abilities":[away]}]})
        .to_string(),
    )
    .unwrap();
    let (out, report) = (dir.join("sample.fpdb"), dir.join("report.json"));
    let args: Vec<OsString> = vec![
        "--cache".into(),
        dir.clone().into(),
        "--out".into(),
        out.into(),
        "--report".into(),
        report.clone().into(),
        "--readings".into(),
        readings.into(),
    ];
    run(&args).unwrap();
    let summary: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&report).unwrap()).unwrap();
    // The card without its reading is left as text, so only the other one is tested.
    assert_eq!(summary["smokeTestsPassed"], 1);
    let problems = summary["readingProblems"].as_array().unwrap();
    assert_eq!(problems.len(), 1);
    assert!(problems[0].as_str().unwrap().starts_with(OTHER));
    std::fs::remove_dir_all(dir).unwrap();
}

mod stepwise {
    use super::*;
    use fineprint_base::hash::{Label, leaf_digest, node_digest};
    use fineprint_core::api::{
        CardDatabaseArtifact, IRulesEngine, RegistrationReport, RulesEngine,
        artifact::{CardUpdate, DatabaseImport, ImportStep, UpdateSummary},
    };

    use fineprint_core::support::{CardOverride, Change};

    /// Three definitions: one complete, one with unread text and one that fails its trial.
    fn database() -> Vec<u8> {
        let mut build = sample();
        let partial = build.definitions.get_mut(OTHER).unwrap();
        partial.support_status = SupportStatus::Partial;
        partial.known_gaps = Some(vec!["f0a0: unread".into()]);
        *partial = partial.clone().seal().unwrap();
        let mut faulty = build.definitions[ID].clone();
        faulty.card_def_id = "00000000-0000-0000-0000-000000000102".into();
        faulty.support_status = SupportStatus::Unsupported;
        faulty.faces[0].abilities = vec![
            serde_json::from_value(json!({"kind":"SPELL","abilityId":"run","effect":[
                {"op":"NATIVE_EFFECT","id":"native.test.absent","version":1,"params":{}}]}))
            .unwrap(),
        ];
        let faulty = faulty.seal().unwrap();
        build.definitions.insert(faulty.card_def_id.clone(), faulty);
        encode(
            &build,
            &Printings::from([(ID.into(), ["demo".into()].into())]),
        )
        .unwrap()
    }

    fn whole(bytes: &[u8]) -> (RulesEngine, RegistrationReport) {
        let mut engine = RulesEngine::new();
        let report =
            engine.register_card_database(CardDatabaseArtifact::from_bytes(bytes).unwrap());
        (engine, report)
    }

    /// The steps an import went through, the engine it filled, its report and its receipt.
    fn steps(
        bytes: &[u8],
        receipt: Option<&str>,
        budget: usize,
        threads: usize,
    ) -> (
        Vec<ImportStep>,
        RulesEngine,
        RegistrationReport,
        Option<String>,
    ) {
        let mut import = DatabaseImport::new(bytes.to_vec()).unwrap();
        import.use_threads(threads, |count, work| {
            std::thread::scope(|scope| {
                for _ in 0..count {
                    scope.spawn(work);
                }
            });
        });
        if let Some(receipt) = receipt {
            import.use_receipt(receipt);
        }
        let mut seen = vec![import.progress().step];
        while seen.last() != Some(&ImportStep::Done) {
            let p = import.advance(budget).unwrap();
            assert!(p.total == 0 || p.done <= p.total, "{p:?}");
            if seen.last() != Some(&p.step) {
                seen.push(p.step);
            }
        }
        assert_eq!(seen, import.progress().steps);
        let (database, receipt) = import.finish().unwrap();
        let mut engine = RulesEngine::new();
        let report = engine.register_card_database(database);
        (seen, engine, report, receipt)
    }

    fn same(a: &RulesEngine, b: &RulesEngine) {
        assert_eq!(
            json!(a.get_card_support_report()),
            json!(b.get_card_support_report())
        );
        assert_eq!(a.engine_info(), b.engine_info());
        for id in [ID, OTHER, "00000000-0000-0000-0000-000000000102"] {
            assert!(a.card_definition(id).is_some());
            assert_eq!(a.card_definition(id), b.card_definition(id));
        }
    }

    // REQ-ING-014, REQ-API-002. Neither the size of the parts, nor the number of threads, nor a
    // receipt changes what is registered.
    #[test]
    fn equals_registration_in_one_go() {
        let bytes = database();
        let (engine, report) = whole(&bytes);
        assert_eq!(report.accepted.len(), 3, "{report:?}");
        assert!(
            engine
                .get_card_support_report()
                .iter()
                .any(|e| !e.faults.is_empty())
        );
        let mut receipts = Vec::new();
        for (budget, threads) in [(1, 1), (2, 1), (1000, 1), (1, 3), (1000, 3)] {
            let (seen, other, r, receipt) = steps(&bytes, None, budget, threads);
            assert_eq!(seen.len(), 6);
            assert_eq!(json!(r), json!(report));
            same(&engine, &other);
            receipts.push(receipt.unwrap());
        }
        assert!(receipts.windows(2).all(|r| r[0] == r[1]));
        for (budget, threads) in [(1, 1), (1000, 3)] {
            let (seen, other, r, receipt) = steps(&bytes, Some(&receipts[0]), budget, threads);
            assert_eq!(seen.len(), 4);
            assert_eq!(json!(r), json!(report));
            same(&engine, &other);
            assert_eq!(receipt.as_ref(), Some(&receipts[0]));
        }
    }

    // REQ-ING-014, R12. A receipt counts only for the bytes and the engine it was made for, and
    // it never lets a damaged file pass.
    #[test]
    fn receipt_is_bound_to_file_and_engine() {
        let bytes = database();
        let receipt = steps(&bytes, None, 100, 1).3.unwrap();
        let other = encode(&sample(), &Printings::new()).unwrap();
        assert_eq!(steps(&other, Some(&receipt), 100, 1).0.len(), 6);
        let mut fields: serde_json::Value = serde_json::from_str(&receipt).unwrap();
        fields["engine"] = json!("another");
        for bad in [fields.to_string(), String::new(), "{}".into(), "[".into()] {
            assert_eq!(steps(&bytes, Some(&bad), 100, 1).0.len(), 6);
        }
        for i in [bytes.len() - 1, bytes.len() / 2, 60] {
            let mut damaged = bytes.clone();
            damaged[i] ^= 1;
            let mut import = DatabaseImport::new(damaged).unwrap();
            import.use_receipt(&receipt);
            let fault = loop {
                match import.advance(1) {
                    Ok(p) => assert_eq!(p.step, ImportStep::Verify),
                    Err(e) => break e,
                }
            };
            assert_eq!(fault.reason, "database digest or signature mismatch");
            assert!(import.advance(1).is_err());
            assert!(import.finish().is_none());
        }
        // Once the file is being read, a receipt comes too late.
        let mut import = DatabaseImport::new(bytes).unwrap();
        while import.progress().step == ImportStep::Verify {
            import.advance(100).unwrap();
        }
        import.use_receipt(&receipt);
        assert_eq!(import.progress().steps.len(), 6);
        assert!(import.finish().is_none());
    }

    // REQ-ING-008, REQ-ING-014. Behavioral tests run at every import, so there is no receipt.
    #[test]
    fn client_evidence_gets_no_receipt() {
        let mut build = sample();
        let d = build.definitions[ID].clone();
        let mut engine = RulesEngine::new();
        engine.register_card_definitions(vec![d.clone()]);
        engine.register_card_overrides(vec![CardOverride {
            source_id: ID.into(),
            rules_text_hash: d.source.rules_text_hash.clone(),
            override_source: Some("local".into()),
            change: Change::Definition(Box::new(d)),
            tests: vec![],
        }]);
        build
            .definitions
            .insert(ID.into(), engine.card_definition(ID).unwrap().clone());
        let bytes = encode(&build, &Printings::new()).unwrap();
        let (_, engine, report, receipt) = steps(&bytes, None, 1, 2);
        assert!(report.rejected.is_empty(), "{report:?}");
        assert_eq!(receipt, None);
        assert_eq!(
            engine.card_definition(ID),
            whole(&bytes).0.card_definition(ID)
        );
    }

    // REQ-ING-014. A database that contradicts registered definitions changes nothing.
    #[test]
    fn conflict_keeps_the_registered_cards() {
        let bytes = database();
        let mut import = DatabaseImport::new(bytes).unwrap();
        while import.advance(100).unwrap().step != ImportStep::Done {}
        let mut engine = RulesEngine::new();
        let mut d = sample().definitions[ID].clone();
        d.faces[0].name = "Another Sample".into();
        let d = d.seal().unwrap();
        engine.register_card_definitions(vec![d.clone()]);
        let report = engine.register_card_database(import.finish().unwrap().0);
        assert!(report.accepted.is_empty());
        assert_eq!(report.rejected.len(), 1);
        assert_eq!(engine.card_definition(ID), Some(&d));
        assert_eq!(engine.engine_info().card_coverage.cards_total, 1);
    }

    /// `bytes` with another manifest or record in the place of `from`, and a digest that fits.
    fn rewritten(bytes: &[u8], from: &str, to: &str) -> Vec<u8> {
        let mut input = &bytes[41..];
        let mut fields = Vec::new();
        while let Some((n, rest)) = input.split_first_chunk::<4>() {
            let (field, rest) = rest.split_at(u32::from_le_bytes(*n) as usize);
            fields.push(String::from_utf8(field.to_vec()).unwrap());
            input = rest;
        }
        let old: Vec<_> = (fields[1..].iter())
            .map(|f| (Label::name(&name(f)), leaf_digest(f.as_bytes())))
            .collect();
        let root = node_digest(&old).to_hex();
        assert!(fields.iter().any(|f| f.contains(from)), "{from}");
        fields.iter_mut().for_each(|f| *f = f.replace(from, to));
        let new: Vec<_> = (fields[1..].iter())
            .map(|f| (Label::name(&name(f)), leaf_digest(f.as_bytes())))
            .collect();
        fields[0] = fields[0].replace(&root, &node_digest(&new).to_hex());
        let mut out = bytes[..41].to_vec();
        for f in fields {
            out.extend(u32::try_from(f.len()).unwrap().to_le_bytes());
            out.extend(f.as_bytes());
        }
        let sum = sha256(&out[41..]);
        out[5..37].copy_from_slice(sum.as_bytes());
        out
    }

    fn name(record: &str) -> String {
        let value: serde_json::Value = serde_json::from_str(record).unwrap();
        value["cardDefId"].as_str().unwrap_or_default().to_owned()
    }

    // REQ-ING-014. Another version of the engine counts, names and dates things differently. That
    // concerns no definition, so the database opens as before.
    #[test]
    fn a_database_of_another_engine_version_opens() {
        let bytes = database();
        let (engine, _) = whole(&bytes);
        let newer = rewritten(
            &bytes,
            "\"vocabulary\":{",
            "\"another\":1,\"vocabulary\":{\"more\":[],",
        );
        let counted = rewritten(&bytes, "\"autoParsed\":", "\"autoParsed\":1");
        for bytes in [newer, counted] {
            let (_, other, report, receipt) = steps(&bytes, None, 100, 1);
            assert_eq!(report.accepted.len(), 3);
            assert!(receipt.is_some());
            same(&engine, &other);
            same(&engine, &whole(&bytes).0);
        }
    }

    // REQ-ING-008, REQ-ING-014. What this version can't read concerns one card. It keeps its name
    // for the decks that have it, never plays, and a receipt doesn't change that.
    #[test]
    fn a_card_of_another_version_is_set_aside_alone() {
        let bytes = database();
        let (engine, _) = whole(&bytes);
        let old = format!("\"cardDefId\":\"{ID}\",");
        let odd = rewritten(&bytes, &old, &format!("{old}\"aNewMember\":1,"));
        let receipt = steps(&odd, None, 1, 1).3;
        for receipt in [None, receipt.as_deref()] {
            let (_, other, report, again) = steps(&odd, receipt, 1, 2);
            assert_eq!(report.accepted.len(), 3);
            assert!(again.is_some());
            let card = other.card_definition(ID).unwrap();
            assert_eq!(card.support_status, SupportStatus::Unsupported);
            assert_eq!(
                card.faces[0].name,
                engine.card_definition(ID).unwrap().faces[0].name
            );
            assert!(card.faces.iter().all(|f| f.abilities.is_empty()));
            assert_eq!(card.known_gaps.as_ref().unwrap().len(), 1);
            assert_eq!(other.card_definition(OTHER), engine.card_definition(OTHER));
            assert_eq!(whole(&odd).0.card_definition(ID), Some(card));
        }
        // Without readable characteristics nothing can stand for the card.
        let gone = rewritten(&bytes, "\"digitalOnly\":false", "\"digitalOnly\":7");
        assert!(steps(&gone, None, 1, 1).2.accepted.is_empty());
        assert_eq!(
            CompiledDatabase::decode(&gone).unwrap().set_aside().len(),
            3
        );
        // A record that isn't even a named card is damage.
        let bytes = rewritten(&bytes, "\"cardDefId\"", "\"cardDefIt\"");
        let mut import = DatabaseImport::new(bytes).unwrap();
        assert!((0..100).any(|_| import.advance(100).is_err()));
    }

    /// The sample database with other names for some of its cards.
    fn renamed(names: &[(&str, &str)]) -> Vec<u8> {
        let mut build = sample();
        for (id, name) in names {
            let mut d = build.definitions[*id].clone();
            d.faces[0].name = (*name).into();
            build.definitions.insert((*id).into(), d.seal().unwrap());
        }
        encode(
            &build,
            &Printings::from([(ID.into(), ["test".into()].into())]),
        )
        .unwrap()
    }

    fn updated(
        bytes: &[u8],
        update: &[u8],
        receipt: Option<&str>,
    ) -> (DatabaseImport, UpdateSummary) {
        let mut import = DatabaseImport::new(bytes.to_vec()).unwrap();
        if let Some(receipt) = receipt {
            import.use_receipt(receipt);
        }
        let summary = import
            .use_update(&CardUpdate::read(update).unwrap())
            .unwrap();
        (import, summary)
    }

    // REQ-ING-017. One file serves every database it was made from, twice is once, and a newer
    // definition stays.
    #[test]
    fn an_update_replaces_only_what_it_knows() {
        let first = renamed(&[]);
        let second = renamed(&[(ID, "Second")]);
        let third = renamed(&[(ID, "Third"), (OTHER, "Other")]);
        let newer = renamed(&[(ID, "Newer")]);
        let update = CardUpdate::between(&third, &[&first, &second])
            .unwrap()
            .unwrap();
        assert!(update.len() < third.len());
        assert_eq!(CardUpdate::between(&third, &[&third]).unwrap(), None);
        let read = |bytes: &[u8]| CompiledDatabase::decode(bytes).unwrap();
        for old in [&first, &second] {
            let (import, summary) = updated(old, &update, None);
            assert_eq!((summary.replaced, summary.added, summary.kept), (2, 0, 0));
            let bytes = import.database().unwrap().to_vec();
            assert_eq!(read(&bytes), read(&third));
            let (again, summary) = updated(&bytes, &update, None);
            assert_eq!((summary.replaced, summary.current), (0, 2));
            assert_eq!(again.database(), Some(&bytes[..]));
        }
        let (import, summary) = updated(&newer, &update, None);
        assert_eq!((summary.replaced, summary.kept), (1, 1));
        let bytes = import.database().unwrap();
        assert_eq!(read(bytes).cards()[0].faces[0].name, "Newer");
        let mut small = sample();
        small.definitions.remove(OTHER);
        let small = encode(&small, &Printings::new()).unwrap();
        let (import, summary) = updated(&small, &update, None);
        assert_eq!((summary.replaced, summary.added), (1, 1));
        assert_eq!(read(import.database().unwrap()), read(&third));
    }

    // REQ-ING-017, REQ-ING-014. With a receipt only the changed cards are checked, and the engine
    // ends up the same as after a full import of the same bytes.
    #[test]
    fn a_receipt_outlives_an_update() {
        let bytes = database();
        let receipt = steps(&bytes, None, 100, 1).3.unwrap();
        let old = format!("\"cardDefId\":\"{ID}\",");
        let broken = rewritten(&bytes, &old, &format!("{old}\"aNewMember\":1,"));
        let broken_receipt = steps(&broken, None, 100, 1).3.unwrap();
        let new = renamed(&[(ID, "Second")]);
        let update = CardUpdate::between(&new, &[&bytes, &broken])
            .unwrap()
            .unwrap();
        for (old, receipt) in [(&bytes, &receipt), (&broken, &broken_receipt)] {
            let (mut import, _) = updated(old, &update, Some(receipt));
            let bytes = import.database().unwrap().to_vec();
            let mut tried = 0;
            loop {
                let p = import.advance(1).unwrap();
                match p.step {
                    ImportStep::Try => tried = p.total,
                    ImportStep::Done => break,
                    _ => {}
                }
            }
            assert!(import.database().is_none());
            assert!(tried < 3, "{tried}");
            let (db, short) = import.finish().unwrap();
            let mut engine = RulesEngine::new();
            engine.register_card_database(db);
            let (_, full, _, long) = steps(&bytes, None, 100, 1);
            assert_eq!(short, long);
            same(&engine, &full);
            let (seen, again, ..) = steps(&bytes, short.as_deref(), 100, 1);
            assert_eq!(seen.len(), 4);
            same(&engine, &again);
            assert_eq!(engine.card_definition(ID).unwrap().faces[0].name, "Second");
        }
    }

    // REQ-ING-017, R12. An update is as untrusted as a database.
    #[test]
    fn a_damaged_update_changes_nothing() {
        let bytes = renamed(&[]);
        let update = CardUpdate::between(&renamed(&[(ID, "Second")]), &[&bytes]);
        let update = update.unwrap().unwrap();
        for i in 0..update.len() {
            let mut bad = update.clone();
            bad[i] ^= 1;
            assert!(CardUpdate::read(&bad).is_err());
            assert!(CardUpdate::read(&update[..i]).is_err());
            // The digest alone doesn't make it one.
            let sum = sha256(&bad[37..]);
            bad[5..37].copy_from_slice(sum.as_bytes());
            let Ok(bad) = CardUpdate::read(&bad) else {
                continue;
            };
            let mut import = DatabaseImport::new(bytes.clone()).unwrap();
            import.use_update(&bad).unwrap();
            while import
                .advance(100)
                .is_ok_and(|p| p.step != ImportStep::Done)
            {}
        }
        assert!(CardUpdate::read(&bytes).is_err());
        assert!(DatabaseImport::new(update.clone()).is_err());
        let update = CardUpdate::read(&update).unwrap();
        let mut import = DatabaseImport::new(bytes.clone()).unwrap();
        import.advance(1).unwrap();
        assert!(import.use_update(&update).is_err());
        let mut damaged = bytes;
        *damaged.last_mut().unwrap() ^= 1;
        let mut import = DatabaseImport::new(damaged).unwrap();
        assert!(import.use_update(&update).is_err());
    }

    // REQ-ING-017. The command line.
    #[test]
    fn update_command() {
        let dir = std::env::temp_dir().join(format!("fpup-cli-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = |name: &str| dir.join(name).into_os_string();
        std::fs::write(path("a.fpdb"), renamed(&[])).unwrap();
        std::fs::write(path("b.fpdb"), renamed(&[(ID, "Second")])).unwrap();
        let run = |args: &[&str]| {
            let args: Vec<_> = (args.iter())
                .map(|a| {
                    if a.starts_with("--") {
                        a.into()
                    } else {
                        path(a)
                    }
                })
                .collect();
            crate::artifact::run_update(&args, &mut Vec::new(), &mut Vec::new())
        };
        let good = [
            "--new", "b.fpdb", "--old", "a.fpdb", "--old", "b.fpdb", "--out", "c.fpup",
        ];
        assert_eq!(run(&good), 0);
        let update = std::fs::read(path("c.fpup")).unwrap();
        assert_eq!(CardUpdate::read(&update).unwrap().len(), 1);
        for bad in [
            &good[..7],
            &good[..6],
            &["--new", "b.fpdb", "--out", "c.fpup"],
            &["--new", "b.fpdb", "--old", "b.fpdb", "--out", "c.fpup"],
            &["--new", "b.fpdb", "--old", "a.fpdb", "--out", "a.fpdb"],
            &["--new", "none.fpdb", "--old", "a.fpdb", "--out", "c.fpup"],
            &["--other", "b.fpdb"],
        ] {
            assert_eq!(run(bad), 2, "{bad:?}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
