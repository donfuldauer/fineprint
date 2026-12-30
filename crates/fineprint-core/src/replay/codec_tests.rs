// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Unit tests of the `.fpreplay` codec (REQ-API-005, R12).

use std::collections::BTreeMap;

use fineprint_base::hash::sha256;
use fineprint_base::ids::{ObjectId, PlayerId};
use serde_json::{Value, json};

use super::codec::{DIGEST_LEN, validate};
use super::test_support::{P1, P2, recorded};
use super::{
    FORMAT_VERSION, MAGIC, MAX_ACTIONS, MAX_REPLAY_BYTES, ReplayAction, ReplayError, ReplayHeader,
    ReplayLog, format_hash,
};
use crate::choice::{ChoiceResponse, ChoiceTarget, ChoiceValue, RequestId};
use crate::format::{TimeoutPolicy, preset};

/// `body ++ sha256(body)`.
pub(super) fn seal(body: &[u8]) -> Vec<u8> {
    let mut out = body.to_vec();
    out.extend_from_slice(sha256(body).as_bytes());
    out
}

/// The body of valid encoded bytes.
pub(super) fn body_of(bytes: &[u8]) -> Vec<u8> {
    bytes[..bytes.len() - DIGEST_LEN].to_vec()
}

/// The body of `bytes` as a JSON tree.
fn tree(bytes: &[u8]) -> Value {
    rmp_serde::from_slice(&body_of(bytes)).expect("body decodes as a tree")
}

/// Sealed bytes of the JSON tree `v`, as MessagePack.
fn sealed_tree(v: &Value) -> Vec<u8> {
    seal(&rmp_serde::to_vec_named(v).expect("encodes"))
}

/// A hash of the right shape for checkpoint `i`.
fn hash(i: u64) -> String {
    format!("0x{:064x}", i)
}

/// Every `ChoiceResponse` variant, with non-trivial fields.
fn every_response() -> Vec<ChoiceResponse> {
    let o = ObjectId::new;
    vec![
        ChoiceResponse::PassPriority,
        ChoiceResponse::PlayLand {
            object: o(7),
            face_index: 1,
        },
        ChoiceResponse::InitiateCast {
            object: o(8),
            face_index: 0,
            cast_mode: "NORMAL".to_owned(),
        },
        ChoiceResponse::Activate {
            object: o(9),
            ability_id: "a1".to_owned(),
        },
        ChoiceResponse::SpecialAction {
            kind: "K".to_owned(),
            object: o(10),
        },
        ChoiceResponse::SelectModes { modes: vec![0, 2] },
        ChoiceResponse::ConfigureCosts {
            alternative: Some(1),
            additional: vec![0],
            x: Some(3),
            symbol_options: vec![1, 0],
            harmonize: Some(o(11)),
        },
        ChoiceResponse::ConfigureCosts {
            alternative: None,
            additional: Vec::new(),
            x: None,
            symbol_options: Vec::new(),
            harmonize: None,
        },
        ChoiceResponse::SelectTargets {
            targets: vec![
                vec![ChoiceTarget::Player(P2)],
                vec![ChoiceTarget::Object(o(12))],
            ],
        },
        ChoiceResponse::SubmitDivision {
            assignments: vec![(ChoiceTarget::Object(o(12)), 2)],
        },
        ChoiceResponse::PayCosts {
            auto_pay: false,
            methods: vec![(0, vec![o(1), o(2)])],
            mana_abilities: vec![(o(3), "m".to_owned())],
        },
        ChoiceResponse::DeclineOptionalPayment,
        ChoiceResponse::CancelAndRollback,
        ChoiceResponse::SubmitAttackers {
            attacks: vec![(o(4), ChoiceTarget::Player(P2))],
        },
        ChoiceResponse::SubmitBlockers {
            blocks: vec![(o(5), vec![o(4)])],
        },
        ChoiceResponse::OrderTriggers { order: vec![1, 0] },
        ChoiceResponse::Yes,
        ChoiceResponse::No,
        ChoiceResponse::SelectReplacement { index: 2 },
        ChoiceResponse::SubmitObjectSelection {
            objects: vec![o(1)],
        },
        ChoiceResponse::SubmitOrdering {
            top: vec![o(1)],
            bottom: vec![o(2)],
            graveyard: vec![o(3)],
        },
        ChoiceResponse::SubmitPlayer { player: P1 },
        ChoiceResponse::SubmitChoiceValue {
            value: ChoiceValue::Number(-4),
        },
        ChoiceResponse::SubmitChoiceValue {
            value: ChoiceValue::Text("t".to_owned()),
        },
        ChoiceResponse::SubmitCardName {
            name: "n".to_owned(),
        },
        ChoiceResponse::SubmitSet {
            objects: vec![o(6)],
        },
        ChoiceResponse::Accept,
        ChoiceResponse::Shorten { at_index: 3 },
        ChoiceResponse::KeepHand { bottom: vec![o(1)] },
        ChoiceResponse::TakeMulligan,
        ChoiceResponse::SubmitPregame {
            objects: vec![o(2)],
        },
    ]
}

/// A synthetic log with every action kind and every response variant.
pub(super) fn synthetic_log() -> ReplayLog {
    let format = preset("core-duel").expect("preset");
    let mut actions: Vec<ReplayAction> = every_response()
        .into_iter()
        .zip(0u64..)
        .map(|(response, i)| ReplayAction::Respond {
            player: if i % 2 == 0 { P1 } else { P2 },
            request_id: RequestId::new(i),
            response,
        })
        .collect();
    for until in [None, Some(crate::choice::ShortcutUntil::EndOfTurn)] {
        actions.push(ReplayAction::ProposeShortcut {
            player: P1,
            sequence: vec![(P1, ChoiceResponse::PassPriority)],
            until,
        });
    }
    actions.push(ReplayAction::Sandbox {
        request: serde_json::to_string(&crate::sandbox::SandboxRequest {
            command: crate::sandbox::SandboxCommand::MutatePlayer {
                player: P1,
                mutations: vec![crate::sandbox::PlayerMutation::SetLife(19)],
            },
            run_sba_and_triggers_after: false,
        })
        .unwrap(),
    });
    actions.push(ReplayAction::Timeout { player: P2 });
    actions.push(ReplayAction::Concede { player: P1 });
    let state_hashes = (0..=actions.len() as u64).map(hash).collect();
    let mut definition_hashes = BTreeMap::new();
    definition_hashes.insert("test.a".to_owned(), "ab".repeat(32));
    ReplayLog {
        header: ReplayHeader {
            engine_version: "0.0.0".to_owned(),
            rules_baseline: "R".to_owned(),
            dsl_schema_version: "2.0.0".to_owned(),
            prng_algorithm_id: "P".to_owned(),
            format_hash: format_hash(&format).expect("hash"),
            format,
            definition_hashes,
            sandboxed: false,
        },
        seed: u64::MAX,
        decks: Vec::new(),
        starting_player: None,
        actions,
        state_hashes,
        match_hashes_v1: Vec::new(),
        sandbox_latch_at: None,
        native_records: Vec::new(),
    }
}

/// REQ-API-005: a recorded log and a synthetic log with every action kind and every
/// `ChoiceResponse` variant round-trip exactly; encoding is deterministic.
#[test]
fn req_api_005_round_trip_and_determinism() {
    let (_, _, log) = recorded(12, 7);
    let bytes = log.encode().expect("encodes");
    assert_eq!(ReplayLog::decode(&bytes), Ok(log.clone()));
    assert_eq!(log.clone().encode().expect("encodes"), bytes);
    let synthetic = synthetic_log();
    let bytes = synthetic.encode().expect("encodes");
    assert_eq!(ReplayLog::decode(&bytes), Ok(synthetic.clone()));
    assert_eq!(synthetic.encode().expect("encodes"), bytes);
    let mut started = synthetic;
    started.starting_player = Some(P2);
    let bytes = started.encode().expect("encodes");
    assert_eq!(ReplayLog::decode(&bytes), Ok(started));
}

/// REQ-API-005: the body's member names and order, and the action wire spelling.
#[test]
fn req_api_005_wire_layout() {
    let bytes = synthetic_log().encode().expect("encodes");
    let mut de = rmp_serde::Deserializer::new(std::io::Cursor::new(body_of(&bytes)));
    // Read as an ordered list of (key, value) pairs through serde_json's Value per member.
    struct Keys(Vec<String>);
    impl<'de> serde::Deserialize<'de> for Keys {
        fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Keys, D::Error> {
            struct V;
            impl<'de> serde::de::Visitor<'de> for V {
                type Value = Keys;
                fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                    f.write_str("a map")
                }
                fn visit_map<A: serde::de::MapAccess<'de>>(
                    self,
                    mut m: A,
                ) -> Result<Keys, A::Error> {
                    let mut keys = Vec::new();
                    while let Some(k) = m.next_key::<String>()? {
                        m.next_value::<serde::de::IgnoredAny>()?;
                        keys.push(k);
                    }
                    Ok(Keys(keys))
                }
            }
            d.deserialize_map(V)
        }
    }
    let keys = <Keys as serde::Deserialize>::deserialize(&mut de).expect("map");
    assert_eq!(
        keys.0,
        [
            "magic",
            "formatVersion",
            "header",
            "seed",
            "decks",
            "startingPlayer",
            "actions",
            "stateHashes"
        ]
    );
    let t = tree(&bytes);
    assert_eq!(t["magic"], json!(MAGIC));
    assert_eq!(t["formatVersion"], json!(FORMAT_VERSION));
    assert_eq!(t["startingPlayer"], Value::Null);
    let header = t["header"].as_object().expect("header map");
    let mut names: Vec<&str> = header.keys().map(String::as_str).collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "definitionHashes",
            "dslSchemaVersion",
            "engineVersion",
            "format",
            "formatHash",
            "prngAlgorithmId",
            "rulesBaseline",
            "sandboxed"
        ]
    );
    assert_eq!(
        t["actions"][0],
        json!({"respond": {"player": 1, "requestId": 0, "response": "passPriority"}})
    );
    let n = t["actions"].as_array().expect("array").len();
    assert_eq!(
        t["actions"][n - 5],
        json!({"proposeShortcut":{"player":1,"sequence":[[1,"passPriority"]]}})
    );
    assert_eq!(
        t["actions"][n - 4],
        json!({"proposeShortcut":{"player":1,"sequence":[[1,"passPriority"]],
            "until":"END_OF_TURN"}})
    );
    assert!(t["actions"][n - 3]["sandbox"]["request"].is_string());
    assert_eq!(t["actions"][n - 2], json!({"timeout": {"player": 2}}));
    assert_eq!(t["actions"][n - 1], json!({"concede": {"player": 1}}));
    assert_eq!(
        t["actions"][1]["respond"]["response"],
        json!({"playLand": {"object": 7, "faceIndex": 1}})
    );
}

/// REQ-API-005, R12 check (a): input above `MAX_REPLAY_BYTES` is `TooLarge`, before anything
/// else.
#[test]
fn req_api_005_decode_too_large() {
    let bytes = vec![0u8; MAX_REPLAY_BYTES + 1];
    assert_eq!(
        ReplayLog::decode(&bytes),
        Err(ReplayError::TooLarge {
            len: MAX_REPLAY_BYTES + 1,
            max: MAX_REPLAY_BYTES
        })
    );
}

fn is_malformed(r: &Result<ReplayLog, ReplayError>) -> bool {
    matches!(r, Err(ReplayError::Malformed(_)))
}

/// REQ-API-005, R12 check (b): short input, a trailer mismatch, any single-byte flip, every
/// truncation and an appended byte are refused.
#[test]
fn req_api_005_decode_framing() {
    assert!(is_malformed(&ReplayLog::decode(&[])));
    assert!(is_malformed(&ReplayLog::decode(&[0u8; 32])));
    assert!(is_malformed(&ReplayLog::decode(&seal(&[]))));
    let (_, _, log) = recorded(3, 1);
    let bytes = log.encode().expect("encodes");
    for i in 0..bytes.len() {
        let mut b = bytes.clone();
        b[i] ^= 0x01;
        assert!(is_malformed(&ReplayLog::decode(&b)), "flip at {i}");
    }
    for len in 0..bytes.len() {
        assert!(
            ReplayLog::decode(&bytes[..len]).is_err(),
            "truncated to {len}"
        );
    }
    let mut longer = bytes.clone();
    longer.push(0);
    assert!(is_malformed(&ReplayLog::decode(&longer)));
}

/// REQ-API-005, R12 check (c): a body that is not a map, has no magic or another magic.
#[test]
fn req_api_005_decode_magic() {
    let bytes = synthetic_log().encode().expect("encodes");
    let t = tree(&bytes);
    // An array with the members positionally.
    let positional: Vec<Value> = t.as_object().expect("map").values().cloned().collect();
    assert!(is_malformed(&ReplayLog::decode(&sealed_tree(
        &Value::Array(positional)
    ))));
    assert!(is_malformed(&ReplayLog::decode(&sealed_tree(&json!(1)))));
    assert!(is_malformed(&ReplayLog::decode(&sealed_tree(&json!("x")))));
    let mut other = t.clone();
    other["magic"] = json!("fineprint.match-session");
    assert!(is_malformed(&ReplayLog::decode(&sealed_tree(&other))));
    let mut none = t.clone();
    none.as_object_mut().expect("map").remove("magic");
    assert!(is_malformed(&ReplayLog::decode(&sealed_tree(&none))));
    let mut wrong_type = t;
    wrong_type["magic"] = json!(5);
    assert!(is_malformed(&ReplayLog::decode(&sealed_tree(&wrong_type))));
}

/// REQ-API-005, R12 check (d): another format version is `UnsupportedVersion`, also when the
/// rest of the body has another schema.
#[test]
fn req_api_005_decode_version() {
    let bytes = synthetic_log().encode().expect("encodes");
    let mut t = tree(&bytes);
    t["formatVersion"] = json!(3);
    assert_eq!(
        ReplayLog::decode(&sealed_tree(&t)),
        Err(ReplayError::UnsupportedVersion(3))
    );
    let future = json!({"magic": MAGIC, "formatVersion": 3, "frames": [[1, 2], {"a": null}]});
    assert_eq!(
        ReplayLog::decode(&sealed_tree(&future)),
        Err(ReplayError::UnsupportedVersion(3))
    );
    let zero = json!({"magic": MAGIC, "formatVersion": 0});
    assert_eq!(
        ReplayLog::decode(&sealed_tree(&zero)),
        Err(ReplayError::UnsupportedVersion(0))
    );
    // A missing version passes the probe and fails the strict decode.
    let mut missing = tree(&bytes);
    missing
        .as_object_mut()
        .expect("map")
        .remove("formatVersion");
    assert!(is_malformed(&ReplayLog::decode(&sealed_tree(&missing))));
    let mut text = tree(&bytes);
    text["formatVersion"] = json!("1");
    assert!(is_malformed(&ReplayLog::decode(&sealed_tree(&text))));
}

/// REQ-API-005, R12 check (e): unknown, missing and wrongly typed members and trailing bytes.
#[test]
fn req_api_005_decode_schema() {
    let bytes = synthetic_log().encode().expect("encodes");
    let base = tree(&bytes);
    // The tree re-encoded (other member order) still decodes.
    assert_eq!(ReplayLog::decode(&sealed_tree(&base)), Ok(synthetic_log()));
    let mut cases: Vec<Value> = Vec::new();
    for member in [
        "header",
        "seed",
        "decks",
        "startingPlayer",
        "actions",
        "stateHashes",
    ] {
        let mut t = base.clone();
        t.as_object_mut().expect("map").remove(member);
        cases.push(t);
    }
    let mut t = base.clone();
    t["extra"] = json!(1);
    cases.push(t);
    let mut t = base.clone();
    t["header"]["extra"] = json!(1);
    cases.push(t);
    let mut t = base.clone();
    t["header"]
        .as_object_mut()
        .expect("map")
        .remove("sandboxed");
    cases.push(t);
    let mut t = base.clone();
    t["seed"] = json!("7");
    cases.push(t);
    let mut t = base.clone();
    t["seed"] = json!(-1);
    cases.push(t);
    let mut t = base.clone();
    t["actions"][0] = json!({"respond": {"player": 1, "requestId": 0}});
    cases.push(t);
    let mut t = base.clone();
    t["actions"][0] = json!({"jump": {"player": 1}});
    cases.push(t);
    let mut t = base.clone();
    t["actions"][0] = json!({"concede": {"player": 1, "x": 2}});
    cases.push(t);
    let mut t = base.clone();
    t["actions"][0]["respond"]["response"] = json!("flyAway");
    cases.push(t);
    let mut t = base.clone();
    t["actions"][7]["respond"]["response"]["configureCosts"]
        .as_object_mut()
        .expect("map")
        .remove("harmonize");
    cases.push(t);
    let mut t = base.clone();
    t["header"]["format"]["unknownRule"] = json!(true);
    cases.push(t);
    for (i, case) in cases.iter().enumerate() {
        assert!(
            is_malformed(&ReplayLog::decode(&sealed_tree(case))),
            "case {i}: {case}"
        );
    }
    // Trailing bytes after the value, re-sealed.
    let mut body = body_of(&bytes);
    body.push(0xc0);
    assert!(is_malformed(&ReplayLog::decode(&seal(&body))));
    // A float where an integer is expected.
    let mut body = rmp_serde::to_vec_named(&base).expect("encodes");
    let seed_at = body
        .windows(5)
        .position(|w| w == b"\xa4seed")
        .expect("seed key")
        + 5;
    assert_eq!(body[seed_at], 0xcf);
    let mut float = body[..seed_at].to_vec();
    float.push(0xcb);
    float.extend_from_slice(&1.5f64.to_be_bytes());
    float.extend_from_slice(&body.split_off(seed_at + 9));
    assert!(is_malformed(&ReplayLog::decode(&seal(&float))));
}

/// REQ-API-005, R12 check (f): the structural invariants, at decode and at encode.
#[test]
fn req_api_005_structural_invariants() {
    let good = synthetic_log();
    assert_eq!(validate(&good), Ok(()));
    let mut bad: Vec<ReplayLog> = Vec::new();
    let mut l = good.clone();
    l.state_hashes.pop();
    bad.push(l);
    let mut l = good.clone();
    l.state_hashes.push(hash(99));
    bad.push(l);
    for shape in [
        "0X".to_owned() + &"a".repeat(64),
        "0x".to_owned() + &"A".repeat(64),
        "0x".to_owned() + &"a".repeat(63),
        "0x".to_owned() + &"a".repeat(65),
        "a".repeat(66),
        "0x".to_owned() + &"g".repeat(64),
        String::new(),
    ] {
        let mut l = good.clone();
        l.state_hashes[3] = shape;
        bad.push(l);
    }
    for shape in [
        "sha256:".to_owned() + &"A".repeat(64),
        "sha256:".to_owned() + &"a".repeat(63),
        "sha-256:".to_owned() + &"a".repeat(64),
        "a".repeat(64),
    ] {
        let mut l = good.clone();
        l.header.format_hash = shape;
        bad.push(l);
    }
    let mut l = good.clone();
    l.header
        .definition_hashes
        .insert(String::new(), "x".to_owned());
    bad.push(l);
    let mut l = good.clone();
    l.header
        .definition_hashes
        .insert("test.b".to_owned(), String::new());
    bad.push(l);
    for (i, log) in bad.iter().enumerate() {
        assert!(
            matches!(log.encode(), Err(ReplayError::Malformed(_))),
            "encode {i}"
        );
        let bytes = sealed_tree(
            &serde_json::to_value(LogShape::from(log)).expect("tree of the invalid log"),
        );
        assert!(is_malformed(&ReplayLog::decode(&bytes)), "decode {i}");
    }
    // MAX_ACTIONS: checked before anything is serialised.
    let mut l = good.clone();
    l.actions = vec![ReplayAction::Concede { player: P1 }; MAX_ACTIONS + 1];
    l.state_hashes = vec![hash(0); MAX_ACTIONS + 2];
    assert!(matches!(l.encode(), Err(ReplayError::Malformed(_))));
    // A format hash that does not match its format is drift, not malformedness.
    let mut l = good;
    l.header.format_hash = format!("sha256:{}", "0".repeat(64));
    let bytes = l.encode().expect("encodes");
    assert_eq!(ReplayLog::decode(&bytes), Ok(l));
}

/// The JSON tree of an (invalid) log: the encoder's tree with the invalid parts patched in.
struct LogShape(Value);

impl From<&ReplayLog> for LogShape {
    fn from(log: &ReplayLog) -> LogShape {
        let mut valid = log.clone();
        valid.state_hashes = (0..=valid.actions.len() as u64).map(hash).collect();
        valid.header.format_hash = format!("sha256:{}", "0".repeat(64));
        valid.header.definition_hashes = BTreeMap::new();
        let mut t = tree(&valid.encode().expect("the patched log encodes"));
        t["stateHashes"] = json!(log.state_hashes);
        t["header"]["formatHash"] = json!(log.header.format_hash);
        t["header"]["definitionHashes"] = json!(log.header.definition_hashes);
        LogShape(t)
    }
}

impl serde::Serialize for LogShape {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(s)
    }
}

/// R12: a declared length of four billion elements (array, map, string, binary) in a few
/// bytes is an error, not an allocation.
#[test]
fn req_api_005_huge_declared_lengths() {
    let prefix = |member: &[u8]| -> Vec<u8> {
        let mut b = vec![0x83];
        b.extend_from_slice(b"\xa5magic");
        b.push(0xa0 | MAGIC.len() as u8);
        b.extend_from_slice(MAGIC.as_bytes());
        b.extend_from_slice(b"\xadformatVersion\x02");
        b.extend_from_slice(member);
        b
    };
    for tail in [
        &b"\xdd\xff\xff\xff\xff"[..],
        &b"\xdf\xff\xff\xff\xff"[..],
        &b"\xdb\xff\xff\xff\xff"[..],
        &b"\xc6\xff\xff\xff\xff"[..],
    ] {
        let mut body = prefix(b"\xa7actions");
        body.extend_from_slice(tail);
        body.extend_from_slice(&[0x90; 8]);
        assert!(is_malformed(&ReplayLog::decode(&seal(&body))));
        let mut nested = prefix(b"\xa6header");
        nested.extend_from_slice(tail);
        assert!(is_malformed(&ReplayLog::decode(&seal(&nested))));
    }
    // A huge declared string as the magic itself.
    let mut body = vec![0x81];
    body.extend_from_slice(b"\xa5magic\xdb\xff\xff\xff\xff");
    assert!(is_malformed(&ReplayLog::decode(&seal(&body))));
}

/// R12: deep nesting is refused without exhausting the stack, in an ignored member (the
/// probe) and in a typed one.
#[test]
fn req_api_005_deep_nesting() {
    for (member, open) in [
        (&b"\xa6header"[..], 0x91u8),
        (&b"\xa5other"[..], 0x91),
        (&b"\xa5other"[..], 0x81),
    ] {
        let mut body = vec![0x83];
        body.extend_from_slice(b"\xa5magic");
        body.push(0xa0 | MAGIC.len() as u8);
        body.extend_from_slice(MAGIC.as_bytes());
        body.extend_from_slice(b"\xadformatVersion\x02");
        body.extend_from_slice(member);
        for _ in 0..200_000 {
            body.push(open);
            if open == 0x81 {
                body.push(0x00);
            }
        }
        body.push(0xc0);
        assert!(is_malformed(&ReplayLog::decode(&seal(&body))));
    }
}

/// REQ-API-005: `format_hash` is `sha256:` + 64 lowercase hex, is stable, and changes with any
/// single field.
#[test]
fn req_api_005_format_hash() {
    let f = preset("core-duel").expect("preset");
    let h = format_hash(&f).expect("hash");
    assert!(h.starts_with("sha256:") && h.len() == 71, "{h}");
    assert!(
        h[7..]
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    );
    assert_eq!(format_hash(&f.clone()).expect("hash"), h);
    let canonical = fineprint_dsl::canonical::canonicalize(&serde_json::to_vec(&f).expect("json"))
        .expect("canonical");
    assert_eq!(h, format!("sha256:{}", sha256(&canonical).to_hex()));
    let mut g = f.clone();
    g.starting_life = 21;
    assert_ne!(format_hash(&g).expect("hash"), h);
    let mut g = f.clone();
    g.timeout_policy = TimeoutPolicy::GameLoss;
    assert_ne!(format_hash(&g).expect("hash"), h);
    let mut g = f;
    g.banlist_ref = None;
    assert_ne!(format_hash(&g).expect("hash"), h);
}

/// REQ-API-005: `final_state_hash` is the last checkpoint; the error texts name the problem.
#[test]
fn req_api_005_final_hash_and_display() {
    let log = synthetic_log();
    assert_eq!(
        log.final_state_hash(),
        log.state_hashes.last().expect("hash")
    );
    let mut empty = log;
    empty.state_hashes.clear();
    assert_eq!(empty.final_state_hash(), "");
    let texts = [
        ReplayError::Malformed("m".to_owned()).to_string(),
        ReplayError::TooLarge { len: 2, max: 1 }.to_string(),
        ReplayError::UnsupportedVersion(9).to_string(),
        ReplayError::NotRecorded.to_string(),
        ReplayError::MissingDefinition("test.x".to_owned()).to_string(),
        ReplayError::IndexOutOfRange { index: 4, len: 3 }.to_string(),
        ReplayError::DatabaseRejected(vec![crate::api::RegistrationIssue {
            card_def_id: "test.y".to_owned(),
            reason: "r".to_owned(),
        }])
        .to_string(),
        ReplayError::Api(crate::api::ApiError::UnknownSession).to_string(),
        ReplayError::ActionRejected {
            index: 5,
            error: crate::api::ApiError::GameOver,
        }
        .to_string(),
        ReplayError::Diverged {
            applied: 6,
            expected: "e".to_owned(),
            actual: "a".to_owned(),
        }
        .to_string(),
        ReplayError::Drift(super::DriftReport::default()).to_string(),
        ReplayError::CardDefinition("c".to_owned()).to_string(),
    ];
    for (text, needle) in texts.iter().zip([
        "m",
        "2",
        "9",
        "not recorded",
        "test.x",
        "4",
        "test.y",
        "unknown",
        "5",
        "6",
        "no drift",
        "c",
    ]) {
        assert!(text.contains(needle), "{text:?} lacks {needle:?}");
    }
    let err: &dyn std::error::Error = &ReplayError::NotRecorded;
    assert!(err.source().is_none());
    let _ = PlayerId::new(1);
}

// REQ-DSL-015, REQ-API-005. Real dispatch via a synthetic free instant.
#[test]
fn req_dsl_015_native_invocation_replay() {
    use super::test_support::{config, defs, scripted};
    use crate::api::{IRulesEngine, PlayerAction, RulesEngine};
    use crate::choice::ChoicePayload;
    use crate::native::{NativeError, NativeKey};
    let mut cards = defs();
    let face = &mut cards[0].faces[0];
    face.card_types = vec!["Instant".into()];
    face.mana_cost = Some(fineprint_dsl::mana::ManaCostDSL::parse("{0}").unwrap());
    face.abilities = vec![
        serde_json::from_value(json!({
            "kind":"SPELL","abilityId":"one_turn","effect":[
                {"op":"NATIVE_EFFECT","id":"native.turn.extra_turn","version":1,"params":{}}
            ]
        }))
        .unwrap(),
    ];
    cards[0] = cards[0].clone().seal().unwrap();
    let mut engine = super::ReplayRecorder::new(RulesEngine::new());
    assert!(
        engine
            .register_card_definitions(cards.clone())
            .rejected
            .is_empty()
    );
    assert_eq!(
        engine
            .engine()
            .card_definition(&cards[0].card_def_id)
            .unwrap()
            .support_status,
        fineprint_dsl::card::SupportStatus::AutoParsed
    );
    let mut conf = config(TimeoutPolicy::AutoPass);
    conf.format.allow_engine_undo = true;
    let id = engine.create_match(conf, 37).unwrap();
    let mut cast = false;
    for _ in 0..50 {
        let req = engine.get_pending_choice(id).unwrap().unwrap();
        let (p, mut action) = scripted(&engine, id).unwrap();
        let PlayerAction::Respond { response, .. } = &mut action;
        match req.payload {
            ChoicePayload::PriorityAction { actions, .. } if !cast && p == P1 => {
                if let Some(choice) = actions
                    .into_iter()
                    .find(|a| matches!(a, ChoiceResponse::InitiateCast { .. }))
                {
                    *response = choice;
                    cast = true;
                }
            }
            ChoicePayload::PayManaAndCosts { auto_pay, .. } => {
                *response = ChoiceResponse::PayCosts {
                    auto_pay,
                    methods: vec![],
                    mana_abilities: vec![],
                };
            }
            _ => {}
        }
        engine.submit_action(id, p, action).unwrap();
        if !engine
            .export_replay_log(id)
            .unwrap()
            .native_records
            .is_empty()
        {
            break;
        }
    }
    let log = engine.export_replay_log(id).unwrap();
    assert_eq!(log.native_records.len(), 1);
    assert_eq!(
        log.native_records[0].key,
        NativeKey::new("native.turn.extra_turn", 1)
    );
    let saved = engine.serialize_state(id).unwrap();
    let restored = engine.deserialize_state(&saved).unwrap();
    assert_eq!(engine.serialize_state(restored).unwrap(), saved);
    let bytes = log.encode().unwrap();
    let mut decoded = ReplayLog::decode(&bytes).unwrap();
    assert_eq!(decoded.encode().unwrap(), bytes);
    let replayed = super::load_replay_log(&mut RulesEngine::new(), &decoded, &cards, None).unwrap();
    assert_eq!(replayed.state_hash.as_deref(), Some(log.final_state_hash()));
    engine
        .execute_sandbox_command(
            id,
            &crate::sandbox::SandboxRequest {
                command: crate::sandbox::SandboxCommand::RewindToSnapshot { ticks: 1 },
                run_sba_and_triggers_after: false,
            },
        )
        .unwrap();
    let rewind = engine.export_replay_log(id).unwrap();
    assert_eq!(rewind.native_records, log.native_records);
    let reloaded = super::load_replay_log(&mut RulesEngine::new(), &rewind, &cards, None).unwrap();
    assert_eq!(
        reloaded.state_hash.as_deref(),
        Some(rewind.final_state_hash())
    );
    decoded.native_records[0].key = NativeKey::new("native.turn.extra_turn", 99);
    assert!(matches!(
        super::load_replay_log(&mut RulesEngine::new(), &decoded, &cards, Some(0)),
        Err(ReplayError::Native(NativeError::Unknown(_)))
    ));
    let mut wire = tree(&bytes);
    wire["nativeRecords"][0]["version"] = json!(99);
    assert!(matches!(
        ReplayLog::decode(&sealed_tree(&wire)),
        Err(ReplayError::Native(NativeError::Unknown(_)))
    ));
}

// REQ-ING-013. Exact 0.5% fails and a smaller share passes.
#[test]
fn req_ing_013_native_share() {
    use crate::api::artifact::Breakdown;
    let land = fineprint_dsl::card::CardDefinitionDSL::from_json(include_bytes!(
        "../../../../tests/fixtures/cards/lands/mana_land_green.json"
    ))
    .unwrap();
    let plain = super::test_support::defs().remove(0);
    for n in [200, 201] {
        let report = Breakdown::compute(
            std::iter::once(&land).chain(std::iter::repeat_n(&plain, n - 1)),
            &BTreeMap::new(),
        );
        let detail = report.native_usage.unwrap();
        assert_eq!(detail.definitions_scanned, n as u64);
        assert_eq!(detail.by_key["native.mana.add@1"], 1);
        assert_eq!(report.native_cards, 1);
        assert_eq!(detail.meets_target, n > 200);
    }
}

// REQ-API-005. Include the SHA-256 trailer in the inclusive output limit.
#[test]
fn req_api_005_encode_size_limit() {
    let log = synthetic_log();
    let bytes = log.encode().unwrap();
    let len = bytes.len();
    assert_eq!(super::codec::encode_bounded(&log, len).unwrap(), bytes);
    let max = len - 1;
    assert_eq!(
        super::codec::encode_bounded(&log, max),
        Err(ReplayError::TooLarge { len, max })
    );
}
