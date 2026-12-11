// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Malformed `.fpreplay` files never panic (REQ-API-005, R12): bounded fixed-seed fuzzing of
//! `ReplayLog::decode`, `load_replay_log` on whatever decodes, and `check_golden`. No
//! `catch_unwind`: a panic fails the test. Black-box.

#[path = "spec_replay_support.rs"]
mod support;

use fineprint_core::replay::{ReplayLog, check_golden, load_replay_log, record_scripted_game};
use serde_json::{Map, Value, json};
use support::*;

/// Decodes and, on `Ok`, checks the round-trip property. Returns the log when it decoded.
fn probe(bytes: &[u8]) -> Option<ReplayLog> {
    match ReplayLog::decode(bytes) {
        Ok(log) => {
            let enc = log.encode().expect("a decoded log encodes");
            assert_eq!(ReplayLog::decode(&enc).as_ref(), Ok(&log), "round trip");
            Some(log)
        }
        Err(_) => None,
    }
}

fn base_log() -> ReplayLog {
    play_short(77, 8).log
}

/// Reseals the first `n-32` bytes as a body (trailer recomputed), so the body decoder runs.
fn reseal(mutated: &[u8]) -> Vec<u8> {
    let body = if mutated.len() >= 32 {
        &mutated[..mutated.len() - 32]
    } else {
        mutated
    };
    seal_body(body.to_vec())
}

fn mutate(rng: &mut Rng, a: &[u8], b: &[u8]) -> Vec<u8> {
    let mut v = a.to_vec();
    match rng.below(8) {
        0 => {
            for _ in 0..=rng.below(4) {
                let i = rng.idx(v.len());
                v[i] ^= 1 << rng.below(8);
            }
        }
        1 => {
            let i = rng.idx(v.len());
            v[i] = (rng.next_u64() >> 11) as u8;
        }
        2 => {
            let n = rng.idx(v.len());
            v.truncate(n);
        }
        3 => {
            let i = rng.idx(v.len());
            let j = (i + 1 + rng.idx(64)).min(v.len());
            let chunk = v[i..j].to_vec();
            let at = rng.idx(v.len());
            for (k, c) in chunk.iter().enumerate() {
                v.insert(at + k, *c);
            }
        }
        4 => {
            let at = rng.idx(v.len() + 1);
            let n = 1 + rng.idx(16);
            let extra = rng.bytes(n);
            for (k, c) in extra.iter().enumerate() {
                v.insert(at + k, *c);
            }
        }
        5 => {
            let i = rng.idx(v.len());
            let j = rng.idx(b.len());
            let mut out = v[..i].to_vec();
            out.extend_from_slice(&b[j..]);
            v = out;
        }
        6 => {
            let i = rng.idx(v.len());
            let j = (i + 1 + rng.idx(32)).min(v.len());
            v.drain(i..j);
        }
        _ => {
            let n = 1 + rng.idx(8);
            v.extend_from_slice(&rng.bytes(n));
        }
    }
    v
}

fn random_leaf(rng: &mut Rng) -> Value {
    match rng.below(12) {
        0 => Value::Null,
        1 => json!(true),
        2 => json!(false),
        3 => json!(0),
        4 => json!(1),
        5 => json!(u64::MAX),
        6 => json!(i64::MIN),
        7 => json!(9_007_199_254_740_993u64),
        8 => json!("fineprint.replay"),
        9 => json!(format!("0x{}", "a".repeat(64))),
        10 => json!(""),
        _ => {
            let n = rng.idx(12);
            Value::String(String::from_utf8_lossy(&rng.bytes(n)).into_owned())
        }
    }
}

const KEYS: [&str; 20] = [
    "magic",
    "formatVersion",
    "header",
    "seed",
    "decks",
    "startingPlayer",
    "actions",
    "stateHashes",
    "engineVersion",
    "formatHash",
    "definitionHashes",
    "sandboxed",
    "respond",
    "concede",
    "timeout",
    "player",
    "requestId",
    "response",
    "main",
    "zzz",
];

fn random_tree(rng: &mut Rng, depth: u32) -> Value {
    if depth == 0 || rng.below(5) == 0 {
        return random_leaf(rng);
    }
    if rng.flip() {
        Value::Array(
            (0..rng.below(5))
                .map(|_| random_tree(rng, depth - 1))
                .collect(),
        )
    } else {
        let mut m = Map::new();
        for _ in 0..rng.below(7) {
            m.insert(
                KEYS[rng.idx(KEYS.len())].to_string(),
                random_tree(rng, depth - 1),
            );
        }
        Value::Object(m)
    }
}

/// Replaces a random subtree of `v` by a random tree or leaf.
fn tweak(rng: &mut Rng, v: &mut Value) {
    match v {
        Value::Object(m) if !m.is_empty() && rng.below(4) != 0 => {
            let keys: Vec<String> = m.keys().cloned().collect();
            let k = &keys[rng.idx(keys.len())];
            match rng.below(6) {
                0 => {
                    m.remove(k);
                }
                1 => {
                    let nk = KEYS[rng.idx(KEYS.len())].to_string();
                    let val = m.remove(k).unwrap();
                    m.insert(nk, val);
                }
                _ => tweak(rng, m.get_mut(k).unwrap()),
            }
        }
        Value::Array(a) if !a.is_empty() && rng.below(4) != 0 => {
            let i = rng.idx(a.len());
            match rng.below(5) {
                0 => {
                    a.remove(i);
                }
                1 => {
                    let c = a[i].clone();
                    a.push(c);
                }
                _ => tweak(rng, &mut a[i]),
            }
        }
        _ => *v = random_tree(rng, 2),
    }
}

/// REQ-API-005 (R12): random byte strings of length 0..8192 never panic.
#[test]
fn req_api_005_fuzz_random_bytes() {
    let mut rng = Rng::new(0xF00D_0001);
    let mut count = 0u32;
    for _ in 0..4_000 {
        let n = rng.idx(8192);
        let b = rng.bytes(n);
        assert!(probe(&b).is_none(), "random bytes are never a valid log");
        // With a valid trailer so the body decoder is reached.
        assert!(probe(&seal_body(b)).is_none());
        count += 2;
    }
    assert!(count >= 8_000);
}

/// REQ-API-005 (R12): byte-level mutations of a valid log, with and without re-sealing, never
/// panic; whatever loads is loadable without panic.
#[test]
fn req_api_005_fuzz_mutated_logs() {
    let a = base_log();
    let other = play_short(78, 5).log;
    let ea = a.encode().unwrap();
    let eb = other.encode().unwrap();
    let mut rng = Rng::new(0xF00D_0002);
    let lib = library();
    let mut decoded_ok = 0u32;
    let mut loaded = 0u32;
    for i in 0..12_000u32 {
        let m = mutate(&mut rng, &ea, &eb);
        probe(&m);
        let sealed = reseal(&m);
        if let Some(log) = probe(&sealed) {
            decoded_ok += 1;
            if i % 4 == 0 {
                let mut e = empty_engine();
                let _ = load_replay_log(&mut e, &log, &lib, None);
                let _ = load_replay_log(&mut e, &log, &lib, Some(rng.idx(12)));
                loaded += 1;
            }
        }
    }
    // The unmutated log must of course decode and load.
    assert!(probe(&ea).is_some());
    let _ = (decoded_ok, loaded);
}

/// REQ-API-005 (R12): value-level mutations of a valid body (re-sealed, so the body decoder
/// runs) never panic; logs that still decode load without panic, and some of them do decode.
#[test]
fn req_api_005_fuzz_value_level_mutations() {
    let a = base_log();
    let ea = a.encode().unwrap();
    let base = body_value(&ea);
    let mut rng = Rng::new(0xF00D_0003);
    let lib = library();
    let mut decoded_ok = 0u32;
    for _ in 0..8_000u32 {
        let mut v = base.clone();
        for _ in 0..=rng.below(3) {
            tweak(&mut rng, &mut v);
        }
        let Ok(body) = rmp_serde::to_vec_named(&v) else {
            continue;
        };
        if let Some(log) = probe(&seal_body(body)) {
            decoded_ok += 1;
            let mut e = empty_engine();
            let _ = load_replay_log(&mut e, &log, &lib, None);
            let mut e2 = empty_engine();
            let _ = load_replay_log(&mut e2, &log, &[], Some(1));
        }
    }
    // Targeted: a changed seed or starting player still decodes and loads without panic (it
    // diverges at the first checkpoint or replays).
    for seed in [0u64, 1, u64::MAX] {
        let mut v = base.clone();
        v["seed"] = json!(seed);
        let log = probe(&seal_value(&v)).expect("changed seed decodes");
        let mut e = empty_engine();
        let _ = load_replay_log(&mut e, &log, &lib, None);
        decoded_ok += 1;
    }
    for sp in [json!(0), json!(1), json!(2), json!(99), json!(u64::MAX)] {
        let mut v = base.clone();
        v["startingPlayer"] = sp;
        let log = probe(&seal_value(&v)).expect("changed starting player decodes");
        let mut e = empty_engine();
        let _ = load_replay_log(&mut e, &log, &lib, None);
    }
    assert!(decoded_ok > 0);
}

/// REQ-API-005 (R12): bodies built from random JSON trees (right and wrong keys, arrays, huge
/// numbers, nesting) never panic.
#[test]
fn req_api_005_fuzz_random_trees() {
    let mut rng = Rng::new(0xF00D_0004);
    for _ in 0..6_000u32 {
        let t = random_tree(&mut rng, 4);
        let Ok(body) = rmp_serde::to_vec_named(&t) else {
            continue;
        };
        probe(&seal_body(body));
    }
    // A top-level map with the right keys and random values.
    for _ in 0..3_000u32 {
        let mut m = Map::new();
        for k in [
            "magic",
            "formatVersion",
            "header",
            "seed",
            "decks",
            "startingPlayer",
            "actions",
            "stateHashes",
        ] {
            if rng.below(8) != 0 {
                let val = if k == "magic" && rng.below(4) != 0 {
                    json!("fineprint.replay")
                } else if k == "formatVersion" && rng.below(4) != 0 {
                    json!(1)
                } else {
                    random_tree(&mut rng, 3)
                };
                m.insert(k.to_string(), val);
            }
        }
        let body = rmp_serde::to_vec_named(&Value::Object(m)).unwrap();
        assert!(
            probe(&seal_body(body)).is_none(),
            "random members are not a log"
        );
    }
    // Nesting to depth 50 with a valid trailer, as a value and inside the header.
    let mut deep = json!(null);
    for _ in 0..50 {
        deep = json!([deep]);
    }
    assert!(probe(&seal_value(&deep)).is_none());
    let mut deep_map = json!(null);
    for _ in 0..50 {
        deep_map = json!({"a": deep_map});
    }
    assert!(probe(&seal_value(&deep_map)).is_none());
    let ea = base_log().encode().unwrap();
    for key in ["header", "decks", "actions", "stateHashes", "seed"] {
        let bytes = edited(&ea, |v| v[key] = deep.clone());
        assert!(probe(&bytes).is_none(), "deep {key}");
        let bytes = edited(&ea, |v| v[key] = deep_map.clone());
        assert!(probe(&bytes).is_none(), "deep map {key}");
    }
}

fn s(text: &str) -> Vec<u8> {
    // MessagePack fixstr (text shorter than 32 bytes).
    let mut v = vec![0xa0 | u8::try_from(text.len()).unwrap()];
    v.extend_from_slice(text.as_bytes());
    v
}

/// A map32/array32 header declaring `n` entries.
fn declared(kind: u8, n: u32) -> Vec<u8> {
    let mut v = vec![kind];
    v.extend_from_slice(&n.to_be_bytes());
    v
}

/// REQ-API-005 (R12): untrusted declared lengths never drive allocation; extreme nesting
/// returns an error instead of overflowing the stack.
#[test]
fn req_api_005_hostile_msgpack_shapes() {
    const HUGE: u32 = 4_000_000_000;
    // array32 / map32 at the top level, followed by a few bytes.
    for kind in [0xdd_u8, 0xdf] {
        let mut body = declared(kind, HUGE);
        body.extend_from_slice(&[1, 2, 3, 4]);
        assert!(probe(&seal_body(body)).is_none());
        let body = declared(kind, HUGE);
        assert!(probe(&seal_body(body)).is_none());
        // Inside valid members.
        for member in ["actions", "stateHashes", "decks", "header", "seed"] {
            let mut body = vec![0x83];
            body.extend(s("magic"));
            body.extend(s("fineprint.replay"));
            body.extend(s("formatVersion"));
            body.push(1);
            body.extend(s(member));
            body.extend(declared(kind, HUGE));
            body.extend_from_slice(&[0xc0, 0xc0]);
            assert!(probe(&seal_body(body)).is_none(), "{member} {kind:#x}");
        }
        // Huge declared str/bin lengths.
        let mut body = vec![0x81];
        body.extend(s("magic"));
        body.extend([0xdb, 0xee, 0x6b, 0x28, 0x00, b'a', b'b']);
        assert!(probe(&seal_body(body)).is_none());
    }
    // bin32 / str32 at the top.
    for kind in [0xc6_u8, 0xdb, 0xc4, 0xd9] {
        let mut body = declared(kind, HUGE);
        body.extend_from_slice(&[1, 2]);
        assert!(probe(&seal_body(body)).is_none());
    }
    // Nested 100,000 levels deep (arrays, maps), at the top and inside the header.
    let depth = 100_000usize;
    let mut arrays = vec![0x91u8; depth];
    arrays.push(0xc0);
    assert!(probe(&seal_body(arrays.clone())).is_none());
    let mut maps = Vec::new();
    for _ in 0..depth {
        maps.push(0x81);
        maps.extend(s("a"));
    }
    maps.push(0xc0);
    assert!(probe(&seal_body(maps.clone())).is_none());
    let mut deep_arrays_declared = Vec::new();
    for _ in 0..depth {
        deep_arrays_declared.extend(declared(0xdd, HUGE));
    }
    assert!(probe(&seal_body(deep_arrays_declared)).is_none());
    for nested in [arrays, maps] {
        let mut body = vec![0x83];
        body.extend(s("magic"));
        body.extend(s("fineprint.replay"));
        body.extend(s("formatVersion"));
        body.push(1);
        body.extend(s("header"));
        body.extend(nested);
        assert!(probe(&seal_body(body)).is_none());
    }
    // A plain big (but within the limit) body of zeros and of 0xff.
    assert!(probe(&seal_body(vec![0u8; 1 << 20])).is_none());
    assert!(probe(&seal_body(vec![0xff; 1 << 20])).is_none());
}

/// REQ-API-005 (R12): `check_golden` on random bytes and on mutations of a valid replay never
/// panics.
#[test]
fn req_api_005_fuzz_check_golden() {
    let cards: [&[u8]; 4] = [GREEN_2_2, RED_3_1, BLUE_1_3, WHITE_1_1];
    let valid = record_scripted_game(&cards, 3).expect("record");
    let other = valid[..valid.len() / 2].to_vec();
    assert!(check_golden(&valid, &cards, 1).is_ok());
    let mut rng = Rng::new(0xF00D_0005);
    for _ in 0..500u32 {
        let n = rng.idx(4096);
        let b = rng.bytes(n);
        assert!(check_golden(&b, &cards, 1).is_err());
        assert!(check_golden(&seal_body(b), &cards, 1).is_err());
    }
    for _ in 0..120u32 {
        let m = mutate(&mut rng, &valid, &other);
        let _ = check_golden(&m, &cards, 1);
        let _ = check_golden(&reseal(&m), &cards, 1);
    }
    // Value-level mutations of the golden replay, re-sealed.
    let base = body_value(&valid);
    for _ in 0..80u32 {
        let mut v = base.clone();
        tweak(&mut rng, &mut v);
        if let Ok(body) = rmp_serde::to_vec_named(&v) {
            let _ = check_golden(&seal_body(body), &cards, 1);
        }
    }
}
