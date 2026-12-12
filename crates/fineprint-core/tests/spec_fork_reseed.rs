// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! PRNG reseeding of a determinized fork (REQ-API-004; REQ-CORE-001). Black-box, from the
//! FP-083 brief only (deliverable 3; S2).
//!
//! The SRS formula `SplitMix64(parentPrngState xor forkSalt)` is pinned bit-exactly by the brief:
//! `seed64 = hi64(state) ^ lo64(state) ^ hi64(increment) ^ lo64(increment) ^ forkSalt`; four
//! SplitMix64 outputs `o0..o3`; `initstate = (o0 << 64) | o1`, `initseq = (o2 << 64) | o3`;
//! NumPy srandom seeding (`increment = (initseq << 1) | 1`,
//! `state = (increment + initstate) * M128 + increment`). This file recomputes it by hand with
//! only the public `prng` API.

#[path = "spec_fork_support.rs"]
mod support;

use fineprint_base::prng::{Pcg64Dxsm, SplitMix64};
use support::*;

/// The standard 128-bit PCG multiplier used while seeding (NumPy `PCG64DXSM` srandom).
const M128: u128 = 0x2360_ed05_1fc6_5da4_4385_df64_9fcc_f645;

fn hi(v: u128) -> u64 {
    (v >> 64) as u64
}

fn lo(v: u128) -> u64 {
    (v & u128::from(u64::MAX)) as u64
}

/// The SRS fork formula by hand: the (state, increment) of the child.
fn by_hand(state: u128, increment: u128, salt: u64) -> (u64, (u128, u128), (u128, u128)) {
    let seed64 = hi(state) ^ lo(state) ^ hi(increment) ^ lo(increment) ^ salt;
    let mut sm = SplitMix64::new(seed64);
    let o: Vec<u64> = (0..4).map(|_| sm.next_u64()).collect();
    let initstate = (u128::from(o[0]) << 64) | u128::from(o[1]);
    let initseq = (u128::from(o[2]) << 64) | u128::from(o[3]);
    let inc = (initseq << 1) | 1;
    let st = inc
        .wrapping_add(initstate)
        .wrapping_mul(M128)
        .wrapping_add(inc);
    (seed64, (initstate, initseq), (st, inc))
}

/// A world in which P1 knows everything: own library fully position-known, P2's library fully
/// position-known to P1, P2's hand card revealed to P1, a face-down permanent P1 controls, a
/// face-down exiled card P1 may look at, public cards.
fn all_known_world(seed: u64) -> ForkComponents {
    let mut b = Builder::new(seed, 2);
    let l1: Vec<_> = [1, 2, 3].iter().map(|&d| b.lib(d, P1)).collect();
    let l2: Vec<_> = [4, 5].iter().map(|&d| b.lib(d, P2)).collect();
    b.hand_card(6, P1);
    let h2 = b.hand_card(7, P2);
    b.bf(8, P2, P1, true);
    let ex = b.exile(9, P2, true);
    b.gy(10, P2, false);
    b.bf(11, P2, P2, false);
    for id in l1 {
        b.set_pos(P1, P1, id);
    }
    for id in l2 {
        b.set_pos(P1, P2, id);
    }
    b.add_known(h2, P1);
    b.apply(Op::GrantLook(ex, P1));
    let c = b.finish();
    assert!(
        unknown_slots(&c, P1).is_empty(),
        "premise: nothing unknown to P1"
    );
    c
}

/// REQ-API-004, REQ-CORE-001 (S2): the hand-computed formula equals `fork_seed64` / `fork` /
/// `Pcg64Dxsm::new` for chosen raw (state, increment) pairs and salts.
#[test]
fn req_api_004_reseed_formula_by_hand() {
    let raws: [(u128, u128); 5] = [
        (0, 1),
        (1, 3),
        (u128::MAX, u128::MAX),
        (
            0x0123_4567_89ab_cdef_fedc_ba98_7654_3210,
            0xdead_beef_0000_0001_cafe_babe_1234_5679,
        ),
        (
            0x8000_0000_0000_0000_0000_0000_0000_0000,
            0x5555_5555_5555_5555_5555_5555_5555_5555,
        ),
    ];
    for (state, increment) in raws {
        let p = Pcg64Dxsm::from_raw(state, increment).expect("odd increment");
        for salt in [0u64, 1, 0x5EED, u64::MAX, 0x8000_0000_0000_0000] {
            let (seed64, (initstate, initseq), raw) = by_hand(state, increment, salt);
            assert_eq!(p.fork_seed64(salt), seed64);
            assert_eq!(p.fork(salt).raw(), raw);
            assert_eq!(Pcg64Dxsm::new(initstate, initseq).raw(), raw);
            assert_eq!(Pcg64Dxsm::from_u64_seed(seed64).raw(), raw);
        }
    }
}

/// REQ-API-004, REQ-CORE-001 (S2): a world with nothing unknown to P (no draw needed) ends with
/// the PRNG exactly `parent.prng().fork(salt)` and equal to the hand-computed formula; the rest of
/// the state is the parent's.
#[test]
fn req_api_004_reseed_nothing_unknown_exact() {
    for seed in [1u64, 2, 3, 0xFFFF] {
        let parent = all_known_world(seed);
        for mode in MODES {
            let ctx = consistent_ctx(&parent, mode, &mut Gen::new(seed));
            for salt in [0u64, 7, 0x0123_4567_89AB_CDEF, u64::MAX] {
                let f = fork(&parent, P1, salt, &ctx);
                let (st, inc) = parent.game.prng().raw();
                assert_eq!(f.game.prng().raw(), parent.game.prng().fork(salt).raw());
                assert_eq!(f.game.prng().raw(), by_hand(st, inc, salt).2);
                let mut rest = f.clone();
                *rest.game.prng_mut() = parent.game.prng().clone();
                assert_eq!(rest, parent, "nothing but the PRNG changes");
            }
        }
    }
}

/// REQ-API-004 (S2): a world whose only "free" library object is a single identified card (no
/// free pair, nothing unknown) needs no draw: the PRNG is exactly `fork(salt)`.
#[test]
fn req_api_004_reseed_single_free_identified_card() {
    let mut b = Builder::new(5, 2);
    let a = b.lib(1, P1);
    let c2 = b.lib(2, P1);
    b.set_pos(P1, P1, a); // index 0 known
    b.add_known(c2, P1); // index 1 free, but identified
    let parent = b.finish();
    assert!(unknown_slots(&parent, P1).is_empty());
    let ctx = consistent_ctx(&parent, Mode::Open, &mut Gen::new(1));
    for salt in [0u64, 1, 2, 3] {
        let f = fork(&parent, P1, salt, &ctx);
        assert_eq!(f.game.prng().raw(), parent.game.prng().fork(salt).raw());
        assert_eq!(f.zones, parent.zones);
    }
}

fn world_with_unknowns(seed: u64) -> ForkComponents {
    let mut b = Builder::new(seed, 2);
    for d in [1, 2, 3, 4, 5] {
        b.lib(d, P2);
    }
    for d in [6, 7] {
        b.hand_card(d, P2);
    }
    for d in [1, 8] {
        b.lib(d, P1);
    }
    b.hand_card(2, P1);
    b.finish()
}

/// REQ-API-004, REQ-CORE-001 (S2): with unknowns the fork's PRNG differs from the parent's (and
/// so from the plain fork's, which keeps the parent's), and the final PRNG is the forked child
/// advanced by the sampling draws (reachable from `parent.prng().fork(salt)` by stepping).
#[test]
fn req_api_004_reseed_with_unknowns() {
    let parent = world_with_unknowns(11);
    let ctx = consistent_ctx(&parent, Mode::Open, &mut Gen::new(1));
    let plain = fork_components(&parent, &ForkRequest::default(), &ctx).expect("plain");
    for salt in [0u64, 1, 0xBEEF, u64::MAX] {
        let f = fork(&parent, P1, salt, &ctx);
        assert_ne!(f.game.prng().raw(), parent.game.prng().raw());
        assert_ne!(f.game.prng().raw(), plain.game.prng().raw());
        let target = f.game.prng().raw();
        let mut child = parent.game.prng().fork(salt);
        let mut steps = 0u64;
        while child.raw() != target {
            child.next_u64();
            steps += 1;
            assert!(
                steps <= 4_000_000,
                "salt {salt}: final PRNG not reachable from the forked child"
            );
        }
    }
}

/// REQ-API-004, REQ-CORE-001 (S2): two parents differing only in PRNG raw state give different
/// forks; the same state with different salts gives different PRNG states.
#[test]
fn req_api_004_reseed_parent_state_and_salt_matter() {
    let a = world_with_unknowns(11);
    let mut b = a.clone();
    b.game.prng_mut().next_u64();
    assert_ne!(a.game.prng().raw(), b.game.prng().raw());
    let ctx = consistent_ctx(&a, Mode::Open, &mut Gen::new(1));
    for salt in [0u64, 5, u64::MAX] {
        let fa = fork(&a, P1, salt, &ctx);
        let fb = fork(&b, P1, salt, &ctx);
        assert_ne!(fa, fb);
        assert_ne!(fa.game.prng().raw(), fb.game.prng().raw());
    }
    let mut seen = std::collections::BTreeSet::new();
    for salt in 0..16u64 {
        assert!(seen.insert(fork(&a, P1, salt, &ctx).game.prng().raw()));
    }
    // A raw state built with from_raw.
    let mut c = a.clone();
    *c.game.prng_mut() = Pcg64Dxsm::from_raw(42, 43).expect("odd");
    let fc = fork(&c, P1, 9, &ctx);
    assert_ne!(
        fc.game.prng().raw(),
        fork(&a, P1, 9, &ctx).game.prng().raw()
    );
    let all = all_known_world(3);
    let mut d = all.clone();
    *d.game.prng_mut() = Pcg64Dxsm::from_raw(42, 43).expect("odd");
    let ctx2 = consistent_ctx(&d, Mode::Open, &mut Gen::new(1));
    assert_eq!(
        fork(&d, P1, 9, &ctx2).game.prng().raw(),
        by_hand(42, 43, 9).2
    );
}
