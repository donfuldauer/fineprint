// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Spec tests: the view decoders are untrusted-input parsers (R12; REQ-NET-002, REQ-CORE-004).
//! `from_json` / `from_msgpack` of `RedactedGameStateView` and `OmniscientGameState` never panic,
//! abort or hang on bounded deterministic random bytes, truncations, single-byte mutations,
//! 10,000-level nesting, huge claimed lengths, or an unknown extra field; they return `Err`
//! (or `Ok` only for well-formed input); `from_*(to_*(v)) == v`. Black-box: written from the
//! FP-078 brief only (requirement G). No timing is asserted (R7).

#[path = "spec_view_support.rs"]
mod support;

use std::panic::{AssertUnwindSafe, catch_unwind};

use fineprint_core::view::{OmniscientGameState, RedactedGameStateView, Viewer};
use fineprint_core::zones::ZoneKind;
use serde_json::{Value, json};
use support::*;

/// The four decoders under test, each returning whether it accepted the input (after
/// re-encoding an accepted value, which must not panic either).
fn decode_all(bytes: &[u8]) -> [bool; 4] {
    let text = String::from_utf8_lossy(bytes);
    let a = RedactedGameStateView::from_json(&text).map(|v| v.to_json().map(|_| ()));
    let b = RedactedGameStateView::from_msgpack(bytes).map(|v| v.to_msgpack().map(|_| ()));
    let c = OmniscientGameState::from_json(&text).map(|v| v.to_json().map(|_| ()));
    let d = OmniscientGameState::from_msgpack(bytes).map(|v| v.to_msgpack().map(|_| ()));
    [a.is_ok(), b.is_ok(), c.is_ok(), d.is_ok()]
}

/// Runs `decode_all` and turns a panic into a test failure naming the input.
fn no_panic(label: &str, bytes: &[u8]) -> [bool; 4] {
    match catch_unwind(AssertUnwindSafe(|| decode_all(bytes))) {
        Ok(r) => r,
        Err(_) => panic!(
            "{label}: a decoder panicked on {} bytes starting {:?}",
            bytes.len(),
            &bytes[..bytes.len().min(32)]
        ),
    }
}

/// A small world with one object in most zones and some knowledge, and its encodings.
fn samples() -> Vec<(String, Vec<u8>, Vec<u8>)> {
    let mut w = World::new(8);
    for d in [1usize, 2, 3] {
        w.put(d, P1, World::bottom(ZoneKind::Library));
        w.put(d + 6, P2, World::bottom(ZoneKind::Library));
    }
    let h = w.put(4, P1, World::at(ZoneKind::Hand));
    w.put(10, P2, World::at(ZoneKind::Hand));
    w.put(5, P1, World::at(ZoneKind::Battlefield));
    w.put(11, P2, World::face_down(ZoneKind::Battlefield, Some(P2)));
    w.put(6, P1, World::at(ZoneKind::Graveyard));
    w.put(12, P2, World::face_down(ZoneKind::Exile, None));
    w.remember(h);
    let top = w.library(P1)[0];
    w.k.set_position_known(&w.zones, P1, P1, 0, top)
        .expect("pos");
    let mut out = Vec::new();
    for v in [Viewer::Player(P1), Viewer::Spectator] {
        let view = w.view(v);
        out.push((
            format!("view {v:?}"),
            view.to_json().expect("json").into_bytes(),
            view.to_msgpack().expect("mp"),
        ));
    }
    let o = w.omni();
    out.push((
        "omniscient".to_string(),
        o.to_json().expect("json").into_bytes(),
        o.to_msgpack().expect("mp"),
    ));
    out
}

/// R12, REQ-NET-002: round trips: `from_*(to_*(v)) == v` for every viewer's view and the
/// omniscient state, JSON and MessagePack.
#[test]
fn view_round_trips_json_and_msgpack() {
    let mut paths = Paths::default();
    for seed in 0..10u64 {
        let w = random_world(seed, &mut paths);
        for v in w.viewers() {
            let _ = encodings(&w.view(v));
        }
        let _ = omni_json(&w.omni());
    }
}

/// R12: at least 2,000 bounded deterministic random inputs (lengths 0..=4096) per decoder:
/// half raw bytes, half JSON-alphabet text; none panics and none is accepted.
#[test]
fn view_decoders_reject_random_bytes() {
    let mut g = Gen::new(0xB17E5);
    const ALPHABET: &[u8] = b"{}[]:,\"0123456789-.eEtrufalsn \\matchIdstateVersionzonesOBJ_";
    for i in 0..2_000 {
        let len = g.below(4097);
        let bytes = if i % 2 == 0 {
            g.bytes(len)
        } else {
            (0..len)
                .map(|_| ALPHABET[g.below(ALPHABET.len())])
                .collect()
        };
        let r = no_panic(&format!("random input {i}"), &bytes);
        assert_eq!(r, [false; 4], "random input {i} was accepted");
    }
}

/// R12: every truncation of a valid encoded view (and omniscient state) is refused without a
/// panic; the full input is accepted.
#[test]
fn view_decoders_on_every_truncation() {
    for (label, json, mp) in samples() {
        for (kind, bytes) in [("json", &json), ("msgpack", &mp)] {
            for cut in 0..bytes.len() {
                let r = no_panic(&format!("{label} {kind} cut {cut}"), &bytes[..cut]);
                assert!(
                    !r.iter().any(|ok| *ok),
                    "{label} {kind}: prefix {cut} accepted"
                );
            }
        }
        assert!(
            RedactedGameStateView::from_json(std::str::from_utf8(&json).expect("utf8")).is_ok()
                || label == "omniscient"
        );
        assert!(RedactedGameStateView::from_msgpack(&mp).is_ok() || label == "omniscient");
        if label == "omniscient" {
            assert!(
                OmniscientGameState::from_json(std::str::from_utf8(&json).expect("utf8")).is_ok()
            );
            assert!(OmniscientGameState::from_msgpack(&mp).is_ok());
        }
    }
}

/// R12: single-byte mutations of valid encodings (every position, a deterministic random
/// replacement byte) never panic; accepted mutants re-encode without a panic.
#[test]
fn view_decoders_on_single_byte_mutations() {
    let mut g = Gen::new(0xF11D);
    for (label, json, mp) in samples() {
        for (kind, bytes) in [("json", &json), ("msgpack", &mp)] {
            for pos in 0..bytes.len() {
                let mut m = bytes.clone();
                let delta = 1 + g.below(255) as u8;
                m[pos] = m[pos].wrapping_add(delta);
                no_panic(&format!("{label} {kind} mutate {pos}"), &m);
            }
        }
    }
}

/// R12: JSON nested 10,000 levels deep (arrays, objects, and under a real key) and MessagePack
/// nested 10,000 levels deep (arrays and maps) are refused without a stack overflow.
#[test]
fn view_decoders_on_deep_nesting() {
    const DEPTH: usize = 10_000;
    let arrays = format!("{}{}", "[".repeat(DEPTH), "]".repeat(DEPTH));
    let objects = format!("{}1{}", "{\"a\":".repeat(DEPTH), "}".repeat(DEPTH));
    let under_key = format!("{{\"matchId\":{}{}}}", "[".repeat(DEPTH), "]".repeat(DEPTH));
    let under_zones = format!(
        "{{\"matchId\":\"m\",\"stateVersion\":0,\"zones\":{}{}}}",
        "{\"battlefield\":".repeat(DEPTH),
        "}".repeat(DEPTH)
    );
    for (label, s) in [
        ("json arrays", arrays),
        ("json objects", objects),
        ("json under matchId", under_key),
        ("json under zones", under_zones),
    ] {
        assert_eq!(no_panic(label, s.as_bytes()), [false; 4], "{label}");
    }
    let mut mp_arrays = vec![0x91u8; DEPTH];
    mp_arrays.push(0xc0);
    let mut mp_maps = Vec::new();
    for _ in 0..DEPTH {
        mp_maps.extend_from_slice(&[0x81, 0xa1, b'a']);
    }
    mp_maps.push(0xc0);
    let mut mp_root = vec![0x81, 0xa7];
    mp_root.extend_from_slice(b"matchId");
    mp_root.extend(std::iter::repeat_n(0x91u8, DEPTH));
    mp_root.push(0xc0);
    for (label, b) in [
        ("msgpack arrays", mp_arrays),
        ("msgpack maps", mp_maps),
        ("msgpack under matchId", mp_root),
    ] {
        assert_eq!(no_panic(label, &b), [false; 4], "{label}");
    }
}

/// R12: length fields that claim a huge size (array32 / map32 / str32 / bin32 of 0xFFFFFFFF,
/// at the root and under a key) and absurd JSON numbers or long strings are refused without a
/// panic or a huge allocation.
#[test]
fn view_decoders_on_huge_claimed_lengths() {
    let huge = [0xff, 0xff, 0xff, 0xff];
    let mut inputs: Vec<(String, Vec<u8>)> = Vec::new();
    for (name, marker) in [
        ("array32", 0xddu8),
        ("map32", 0xdf),
        ("str32", 0xdb),
        ("bin32", 0xc6),
    ] {
        let mut b = vec![marker];
        b.extend_from_slice(&huge);
        b.push(0xc0);
        inputs.push((format!("root {name}"), b.clone()));
        let mut k = vec![0x81, 0xa7];
        k.extend_from_slice(b"matchId");
        k.extend_from_slice(&b);
        inputs.push((format!("matchId {name}"), k));
    }
    // A valid view's first map/array header with its length replaced by a huge one.
    for (label, _, mp) in samples() {
        let mut b = mp.clone();
        b.splice(0..1, [0xdf, 0xff, 0xff, 0xff, 0xff]);
        inputs.push((format!("{label} huge root header"), b));
    }
    for (label, b) in &inputs {
        assert_eq!(no_panic(label, b), [false; 4], "{label}");
    }
    let big_string = format!("{{\"matchId\":\"{}\"}}", "x".repeat(200_000));
    for (label, s) in [
        (
            "huge integer",
            "{\"matchId\":\"m\",\"stateVersion\":99999999999999999999999999999}".to_string(),
        ),
        (
            "huge exponent",
            "{\"matchId\":\"m\",\"stateVersion\":1e999999999}".to_string(),
        ),
        (
            "negative version",
            "{\"matchId\":\"m\",\"stateVersion\":-1}".to_string(),
        ),
        ("long string", big_string),
    ] {
        assert_eq!(no_panic(label, s.as_bytes()), [false; 4], "{label}");
    }
}

/// R12: a valid view or omniscient state with an unknown extra field (JSON and MessagePack
/// named-map form) is decoded or refused without a panic; a type-confused field is refused.
#[test]
fn view_decoders_on_unknown_and_wrong_fields() {
    for (label, json, _) in samples() {
        let mut v: Value = serde_json::from_slice(&json).expect("valid json");
        v["zzUnknownField"] = json!({"nested": [1, 2, 3]});
        let text = serde_json::to_vec(&v).expect("json");
        no_panic(&format!("{label} extra field json"), &text);
        let mp = rmp_serde::to_vec_named(&v).expect("msgpack");
        no_panic(&format!("{label} extra field msgpack"), &mp);
        let mut t: Value = serde_json::from_slice(&json).expect("valid json");
        t["stateVersion"] = json!("not a number");
        let text = serde_json::to_vec(&t).expect("json");
        assert_eq!(
            no_panic(&format!("{label} type confusion"), &text),
            [false; 4]
        );
        let mut z: Value = serde_json::from_slice(&json).expect("valid json");
        z["zones"] = json!(null);
        no_panic(
            &format!("{label} null zones"),
            &serde_json::to_vec(&z).expect("json"),
        );
    }
}
