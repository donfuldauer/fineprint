// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Sampling of unknown identities (REQ-API-004; REQ-CORE-001, REQ-CORE-004). Black-box, from
//! the FP-083 brief only (deliverable 5; S5).
//!
//! Statistical bounds are deliberately loose (many standard deviations from the uniform
//! expectation) and every seed and salt is a literal, so the tests cannot flake.

#[path = "spec_fork_support.rs"]
mod support;

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::ids::ObjectId;
use support::*;

/// REQ-API-004 (S5): when |M| == k the multiset of the owner's unidentified cards equals M;
/// each sampled card's definition is `catalog[cardDefId]`.
#[test]
fn req_api_004_sampling_exact_pool_multiset_equality() {
    let mut b = Builder::new(1, 2);
    b.hand_card(1, P1);
    let mut unk: Vec<ObjectId> = [1, 1, 2, 3].iter().map(|&d| b.hand_card(d, P2)).collect();
    unk.extend([2, 4, 4].iter().map(|&d| b.lib(d, P2)));
    let x = b.finish();
    let ctx = consistent_ctx(&x, Mode::Open, &mut Gen::new(1));
    let expect = list(&[(1, 2), (2, 2), (3, 1), (4, 2)]);
    for salt in 0..50u64 {
        let f = fork(&x, P1, salt, &ctx);
        assert_eq!(multiset(&f, &unk), expect);
        for &id in &unk {
            let d = def_of(&f, id);
            assert_eq!(Some(d), ctx.catalog.get(&d.card_def_id));
        }
    }
}

/// REQ-API-004 (S5): when |M| > k the sample is a sub-multiset of M (copy bounds respected).
#[test]
fn req_api_004_sampling_sub_multiset_and_copy_bounds() {
    let mut b = Builder::new(2, 2);
    b.hand_card(1, P1);
    let unk: Vec<ObjectId> = [5, 5, 5, 6].iter().map(|&d| b.hand_card(d, P2)).collect();
    let x = b.finish();
    let mut ctx = consistent_ctx(&x, Mode::Closed, &mut Gen::new(1));
    let prior = list(&[(1, 1), (2, 3), (3, 2), (4, 2)]);
    ctx.prior.lists.insert(P2, prior.clone());
    let mut once = BTreeSet::new();
    for salt in 0..200u64 {
        let f = fork(&x, P1, salt, &ctx);
        let got = multiset(&f, &unk);
        assert!(is_sub_multiset(&got, &prior), "salt {salt}: {got:?}");
        assert!(got.get(&def_id(1)).copied().unwrap_or(0) <= 1);
        once.extend(got.into_keys());
    }
    assert_eq!(once.len(), 4, "every pool def is used at some salt");
}

/// REQ-API-004 (S5): sampling is partitioned by owner: P2's cards never get an identity from
/// P3's pool and vice versa (disjoint pools, open and closed lists).
#[test]
fn req_api_004_sampling_partitioned_by_owner() {
    let mut b = Builder::new(3, 3);
    b.hand_card(1, P1);
    let u2: Vec<ObjectId> = [2, 3, 2].iter().map(|&d| b.hand_card(d, P2)).collect();
    let u3: Vec<ObjectId> = [7, 8].iter().map(|&d| b.hand_card(d, P3)).collect();
    let l2: Vec<ObjectId> = [3, 2].iter().map(|&d| b.lib(d, P2)).collect();
    let l3: Vec<ObjectId> = [8, 9].iter().map(|&d| b.lib(d, P3)).collect();
    let x = b.finish();
    let open = consistent_ctx(&x, Mode::Open, &mut Gen::new(1));
    let mut closed = consistent_ctx(&x, Mode::Closed, &mut Gen::new(1));
    closed.prior.lists.insert(P2, list(&[(2, 4), (3, 4)]));
    closed
        .prior
        .lists
        .insert(P3, list(&[(7, 3), (8, 3), (9, 3)]));
    let p2: BTreeSet<String> = [2, 3].iter().map(|&i| def_id(i)).collect();
    let p3: BTreeSet<String> = [7, 8, 9].iter().map(|&i| def_id(i)).collect();
    for ctx in [&open, &closed] {
        for salt in 0..60u64 {
            let f = fork(&x, P1, salt, ctx);
            for &id in u2.iter().chain(&l2) {
                assert!(p2.contains(&def_id_of(&f, id)));
            }
            for &id in u3.iter().chain(&l3) {
                assert!(p3.contains(&def_id_of(&f, id)));
            }
            assert!(check_fork(&x, &f, P1, ctx).is_empty());
        }
    }
}

/// REQ-API-004 (S5): known copies are subtracted: a card P identifies in a graveyard, on the
/// battlefield, or revealed in a hand shrinks the pool (exact list), so with |M| == k those
/// copies never reappear among unknown slots.
#[test]
fn req_api_004_sampling_known_copies_subtracted() {
    let mut b = Builder::new(4, 2);
    b.hand_card(1, P1);
    b.gy(5, P2, false);
    b.bf(5, P2, P2, false);
    let rev = b.hand_card(6, P2);
    let unk: Vec<ObjectId> = [7, 5, 6].iter().map(|&d| b.hand_card(d, P2)).collect();
    b.add_known(rev, P1);
    let x = b.finish();
    let mut ctx = consistent_ctx(&x, Mode::Open, &mut Gen::new(1));
    ctx.deck_lists.insert(P2, list(&[(5, 3), (6, 2), (7, 1)]));
    for salt in 0..60u64 {
        let f = fork(&x, P1, salt, &ctx);
        assert_eq!(multiset(&f, &unk), list(&[(5, 1), (6, 1), (7, 1)]));
    }
    // Pool exactly the identified copies of def 5 plus others: def 5 never sampled.
    ctx.deck_lists.insert(P2, list(&[(5, 2), (6, 3), (7, 1)]));
    for salt in 0..60u64 {
        let f = fork(&x, P1, salt, &ctx);
        assert_eq!(multiset(&f, &unk), list(&[(6, 2), (7, 1)]));
    }
}

/// REQ-API-004 (S5): a prior is clamped at 0: identified copies beyond the prior's count are no
/// error, and that def is not sampled.
#[test]
fn req_api_004_sampling_prior_clamped_at_zero() {
    let mut b = Builder::new(5, 2);
    b.hand_card(1, P1);
    b.gy(5, P2, false);
    b.gy(5, P2, false);
    b.gy(5, P2, false);
    let unk: Vec<ObjectId> = [6, 6].iter().map(|&d| b.hand_card(d, P2)).collect();
    let x = b.finish();
    let mut ctx = consistent_ctx(&x, Mode::Closed, &mut Gen::new(1));
    ctx.prior.lists.insert(P2, list(&[(5, 1), (8, 1), (9, 1)]));
    for salt in 0..60u64 {
        let f = fork(&x, P1, salt, &ctx);
        let got = multiset(&f, &unk);
        assert!(!got.contains_key(&def_id(5)), "salt {salt}");
        assert!(is_sub_multiset(&got, &list(&[(8, 1), (9, 1)])));
        assert_eq!(got, list(&[(8, 1), (9, 1)]));
    }
}

/// REQ-API-004, REQ-CORE-001 (S5): distribution sanity. A pool {A:2, B:2} over 4 unknown hand
/// slots, 200 salts: every slot takes both values, each at a rate within [40, 160] of 200
/// (uniform expectation 100, sd about 7). A pool {A:3, B:3, C:2} over P's own 4 library slots: every
/// slot takes every value, each between 12 and 130 times (expectation 50-75).
#[test]
fn req_api_004_sampling_distribution_sanity() {
    let mut b = Builder::new(6, 2);
    b.hand_card(1, P1);
    let hand: Vec<ObjectId> = [1, 1, 2, 2].iter().map(|&d| b.hand_card(d, P2)).collect();
    // P1's own library is unknown to it and sampled from its exact list.
    for d in [3, 4, 5, 3] {
        b.lib(d, P1);
    }
    let x = b.finish();
    let mut ctx = consistent_ctx(&x, Mode::Closed, &mut Gen::new(1));
    ctx.prior.lists.insert(P2, list(&[(1, 2), (2, 2)]));
    let mut ctx_lib = consistent_ctx(&x, Mode::Closed, &mut Gen::new(1));
    // P1's own list is exact: pool [3:3, 4:3, 5:2] after its identified hand card.
    ctx_lib
        .deck_lists
        .insert(P1, list(&[(1, 1), (3, 3), (4, 3), (5, 2)]));
    let mut counts: BTreeMap<ObjectId, BTreeMap<String, u32>> = BTreeMap::new();
    let mut lcounts: BTreeMap<usize, BTreeMap<String, u32>> = BTreeMap::new();
    for salt in 0..200u64 {
        let f = fork(&x, P1, salt.wrapping_mul(0x9E37_79B9_7F4A_7C15), &ctx);
        for &id in &hand {
            *counts
                .entry(id)
                .or_default()
                .entry(def_id_of(&f, id))
                .or_insert(0) += 1;
        }
        let f = fork(&x, P1, salt, &ctx_lib);
        // Positions also move, so count per library INDEX.
        let l = f.zones.contents(fineprint_core::zones::ZoneId::Library(P1));
        for (i, &id) in l.iter().enumerate() {
            *lcounts
                .entry(i)
                .or_default()
                .entry(def_id_of(&f, id))
                .or_insert(0) += 1;
        }
    }
    for (id, m) in &counts {
        assert_eq!(m.len(), 2, "{id:?} takes both values: {m:?}");
        for (d, &n) in m {
            assert!((40..=160).contains(&n), "{id:?} {d}: {n} of 200");
        }
    }
    for (i, m) in &lcounts {
        assert_eq!(m.len(), 3, "library slot {i:?} takes every value: {m:?}");
        for (d, &n) in m {
            assert!((12..=130).contains(&n), "slot {i:?} {d}: {n} of 200");
        }
    }
}
