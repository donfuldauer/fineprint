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
        db.manifest().coverage.by_format["modern"][&Legality::Legal].auto_parsed,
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
    assert_eq!(summary["coverage"]["bySet"]["demo"]["autoParsed"], 2);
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
