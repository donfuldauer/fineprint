// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Spec tests: `serialize_state` / `deserialize_state` of the public engine API
//! (REQ-API-002, R12). Black-box: written from the FP-077 brief only.
//!
//! A restored session behaves exactly like the original; corrupt payloads are refused with
//! `CorruptState` and never panic.

#[path = "spec_api_support.rs"]
mod support;

use fineprint_core::api::{ApiError, IRulesEngine, MatchSessionId};
use support::*;

/// The points at which the round trip is checked, as numbers of scripted steps after
/// create_match (`usize::MAX`: after game over).
const POINTS: [usize; 6] = [0, 1, 2, 5, 12, usize::MAX];

fn advance(e: &mut dyn IRulesEngine, s: MatchSessionId, n: usize) {
    if n == usize::MAX {
        let _ = run_to_end(e, s);
    } else {
        let rs = run_steps(e, s, n);
        assert_eq!(rs.len(), n, "the game lasts longer than {n} steps");
        assert!(rs.iter().all(|r| r.game_over.is_none()));
    }
}

fn assert_corrupt(e: &mut dyn IRulesEngine, payload: &[u8], what: &str) {
    match e.deserialize_state(payload) {
        Err(ApiError::CorruptState(_)) => {}
        other => panic!("{what}: expected CorruptState, got {other:?}"),
    }
}

/// REQ-API-002: at every point, restoring gives a new session id with the same pending choice
/// and the same bytes; driven by the same actions it produces identical step results and final
/// bytes; serialize(deserialize(serialize(x))) == serialize(x).
#[test]
fn restore_then_continue_is_equivalent() {
    for seed in [1u64, 2, 3] {
        for point in POINTS {
            let mut e = new_engine();
            let s = start(e.as_mut(), cfg(), seed);
            advance(e.as_mut(), s, point);
            let b = bytes(e.as_ref(), s);
            let r = e.deserialize_state(&b).expect("restore");
            assert_ne!(r, s, "a restored session gets a new id");
            assert_eq!(bytes(e.as_ref(), r), b, "serialize(deserialize(x)) == x");
            assert_eq!(pending(e.as_ref(), r), pending(e.as_ref(), s));
            if point == usize::MAX {
                assert!(pending(e.as_ref(), r).is_none());
                let ps = players(e.as_mut(), cfg, seed);
                assert_finished(e.as_mut(), r, ps);
                continue;
            }
            let a = run_to_end(e.as_mut(), s);
            let c = run_to_end(e.as_mut(), r);
            assert_eq!(fps(&a), fps(&c), "seed {seed} point {point}");
            assert_eq!(bytes(e.as_ref(), s), bytes(e.as_ref(), r));
        }
    }
}

/// REQ-API-002: a payload restores into a different engine instance too (no hidden per-engine
/// state), as long as the same cards are registered.
#[test]
fn restore_into_a_fresh_engine() {
    let mut e1 = new_engine();
    let s = start(e1.as_mut(), cfg(), 21);
    advance(e1.as_mut(), s, 4);
    let b = bytes(e1.as_ref(), s);
    let mut e2 = new_engine();
    let r = e2.deserialize_state(&b).expect("restore");
    assert_eq!(bytes(e2.as_ref(), r), b);
    assert_eq!(pending(e2.as_ref(), r), pending(e1.as_ref(), s));
    let a = run_to_end(e1.as_mut(), s);
    let c = run_to_end(e2.as_mut(), r);
    assert_eq!(fps(&a), fps(&c));
    assert_eq!(bytes(e1.as_ref(), s), bytes(e2.as_ref(), r));
}

/// REQ-API-002: restoring does not disturb the original session; two restores are independent.
#[test]
fn restores_are_independent() {
    let mut e = new_engine();
    let s = start(e.as_mut(), cfg(), 22);
    advance(e.as_mut(), s, 2);
    let b = bytes(e.as_ref(), s);
    let r1 = e.deserialize_state(&b).expect("restore");
    let r2 = e.deserialize_state(&b).expect("restore");
    assert!(r1 != r2 && r1 != s && r2 != s);
    let _ = run_steps(e.as_mut(), r1, 3);
    assert_eq!(bytes(e.as_ref(), s), b);
    assert_eq!(bytes(e.as_ref(), r2), b);
}

/// REQ-API-002, R12: the empty payload and every truncation of a short state are refused with
/// `CorruptState`, without panicking.
#[test]
fn truncations_are_corrupt() {
    let mut e = new_engine();
    let s = start(e.as_mut(), cfg(), 23);
    let b = bytes(e.as_ref(), s);
    assert!(!b.is_empty());
    assert_corrupt(e.as_mut(), &[], "empty");
    for len in 0..b.len() {
        assert_corrupt(e.as_mut(), &b[..len], &format!("truncated to {len}"));
    }
}

/// REQ-API-002, R12: a single flipped byte anywhere is refused with `CorruptState`.
#[test]
fn flipped_bytes_are_corrupt() {
    let mut e = new_engine();
    let s = start(e.as_mut(), cfg(), 24);
    advance(e.as_mut(), s, 3);
    let b = bytes(e.as_ref(), s);
    let mut rng = Rng::new(24);
    for i in 0..b.len() {
        let mut c = b.clone();
        let mask = 1u8 << rng.below(8);
        c[i] ^= mask;
        assert_corrupt(e.as_mut(), &c, &format!("byte {i} xor {mask:#04x}"));
        let mut d = b.clone();
        d[i] ^= 0xFF;
        assert_corrupt(e.as_mut(), &d, &format!("byte {i} inverted"));
    }
}

/// REQ-API-002, R12: 2000 literal-seeded random payloads (random lengths, and random edits of
/// a valid payload) are refused with `CorruptState` and never panic.
#[test]
fn random_bytes_are_corrupt() {
    let mut e = new_engine();
    let s = start(e.as_mut(), cfg(), 25);
    let valid = bytes(e.as_ref(), s);
    let mut rng = Rng::new(0x5747_E000);
    for i in 0..2_000u32 {
        let payload = match rng.below(3) {
            0 => {
                let n = rng.below(600) as usize;
                rng.bytes(n)
            }
            1 => {
                // A valid prefix followed by random bytes.
                let cut = rng.below(valid.len() as u64) as usize;
                let mut p = valid[..cut].to_vec();
                let n = 1 + rng.below(64) as usize;
                p.extend(rng.bytes(n));
                if p == valid {
                    continue;
                }
                p
            }
            _ => {
                // A valid payload with a few random byte edits.
                let mut p = valid.clone();
                for _ in 0..1 + rng.below(4) {
                    let at = rng.below(p.len() as u64) as usize;
                    p[at] = p[at].wrapping_add(1 + rng.below(255) as u8);
                }
                p
            }
        };
        assert_corrupt(e.as_mut(), &payload, &format!("iteration {i}"));
    }
    // The original session is untouched by all of it.
    assert_eq!(bytes(e.as_ref(), s), valid);
}

/// REQ-API-002: serialization is a pure read.
#[test]
fn serialize_is_pure() {
    let mut e = new_engine();
    let s = start(e.as_mut(), cfg(), 26);
    advance(e.as_mut(), s, 6);
    let a = bytes(e.as_ref(), s);
    let b = bytes(e.as_ref(), s);
    assert_eq!(a, b);
    let p1 = pending(e.as_ref(), s);
    let _ = bytes(e.as_ref(), s);
    assert_eq!(pending(e.as_ref(), s), p1);
}
