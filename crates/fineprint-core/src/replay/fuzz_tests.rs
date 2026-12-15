// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The bounded random-bytes run over `ReplayLog::decode` (REQ-API-005, R12).

use super::ReplayLog;
use super::codec_tests::{body_of, seal, synthetic_log};
use super::test_support::recorded;

/// A test-local xorshift64 generator (not the engine PRNG), fixed seed.
struct XorShift(u64);

impl XorShift {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    /// A value in `0..n` (`n > 0`).
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn byte(&mut self) -> u8 {
        (self.next() >> 56) as u8
    }
}

/// Decodes `bytes`; an `Ok` must survive `decode(encode(x)) == x`.
fn check(bytes: &[u8]) -> bool {
    match ReplayLog::decode(bytes) {
        Ok(log) => {
            let again = log.encode().expect("a decoded log encodes");
            assert_eq!(ReplayLog::decode(&again), Ok(log));
            true
        }
        Err(_) => false,
    }
}

/// One mutation of `base`: byte flips, a truncation, an insertion or a splice.
fn mutate(rng: &mut XorShift, base: &[u8]) -> Vec<u8> {
    let mut b = base.to_vec();
    match rng.below(4) {
        0 => {
            for _ in 0..=rng.below(4) {
                let i = rng.below(b.len());
                b[i] ^= 1 << rng.below(8);
            }
        }
        1 => b.truncate(rng.below(b.len())),
        2 => {
            let at = rng.below(b.len() + 1);
            for _ in 0..=rng.below(8) {
                b.insert(at, rng.byte());
            }
        }
        _ => {
            let from = rng.below(b.len());
            let len = rng.below(64).min(b.len() - from);
            let to = rng.below(b.len());
            let chunk = b[from..from + len].to_vec();
            let end = (to + len).min(b.len());
            b.splice(to..end, chunk);
        }
    }
    b
}

/// REQ-API-005, R12: 20,000 inputs (half random, half mutations of valid logs, a share
/// re-sealed so the body decoder is reached) never panic, and every accepted input
/// round-trips.
#[test]
fn req_api_005_decode_random_bytes_never_panics() {
    let mut rng = XorShift(0x5eed_f00d_cafe_b0a7);
    let (_, _, log) = recorded(4, 3);
    let bases = [
        log.encode().expect("encodes"),
        synthetic_log().encode().expect("encodes"),
    ];
    let mut accepted = 0usize;
    let mut total = 0usize;
    for _ in 0..10_000 {
        let len = rng.below(4096);
        let bytes: Vec<u8> = (0..len).map(|_| rng.byte()).collect();
        if check(&bytes) {
            accepted += 1;
        }
        // Random bodies with a valid trailer, opened as a map, to reach the body decoder.
        let mut body = bytes;
        if let Some(first) = body.first_mut() {
            *first = 0x80 | (*first & 0x0f);
        }
        if check(&seal(&body)) {
            accepted += 1;
        }
        total += 2;
    }
    for i in 0..10_000 {
        let base = &bases[i % bases.len()];
        let mutated = mutate(&mut rng, base);
        if check(&mutated) {
            accepted += 1;
        }
        // Re-sealed body mutations.
        let body = mutate(&mut rng, &body_of(base));
        if check(&seal(&body)) {
            accepted += 1;
        }
        total += 2;
    }
    assert!(total >= 20_000);
    // Unsealed random bytes and unsealed mutations never pass the trailer.
    assert!(accepted < total);
}
