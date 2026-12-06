// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Spec tests for `NativeUsage` and `NativeUsageSummary` (REQ-DSL-015, SRS §14.8: "the coverage
//! report (REQ-ING-013) SHALL count native effects separately. The target is fewer than 0.5% of
//! sanctioned-legal cards"). Black-box: written from the work-item brief only. Synthetic keys
//! only (R5).
//!
//! The brief's "no overflow at `u64::MAX` inputs" cannot be driven through the public API:
//! `NativeUsageSummary` has no way to set its counters except `record`, one definition at a
//! time, so `u64::MAX` scanned definitions are unreachable. The saturating `merge` of
//! `NativeUsage` is driven by doubling.

mod spec_native_support;

use fineprint_core::native::{NativeUsage, NativeUsageSummary};
use spec_native_support::*;

fn k(n: u64) -> fineprint_core::native::NativeKey {
    key(&gen_id(n), 1)
}

fn one(n: u64) -> NativeUsage {
    usage_of(&[(k(n), 1)])
}

/// A summary of `scanned` definitions of which `with` hold one native each.
fn summary(with: u64, scanned: u64) -> NativeUsageSummary {
    assert!(with <= scanned);
    let mut s = NativeUsageSummary::default();
    for i in 0..scanned {
        if i < with {
            s.record(&one(0));
        } else {
            s.record(&NativeUsage::new());
        }
    }
    s
}

/// REQ-DSL-015: a new usage is empty.
#[test]
fn req_dsl_015_usage_new_is_empty() {
    for u in [NativeUsage::new(), NativeUsage::default()] {
        assert!(u.is_empty());
        assert_eq!(u.total(), 0);
        assert_eq!(u.distinct(), 0);
        assert_eq!(u.get(&k(1)), 0);
        assert!(pairs(&u).is_empty());
    }
}

/// REQ-DSL-015: `add` counts per key; `total`, `distinct` and `get` agree; `iter` is ascending by
/// key whatever the order of `add`.
#[test]
fn req_dsl_015_usage_add_get_total_distinct_iter() {
    let a1 = key("native.a", 1);
    let a2 = key("native.a", 2);
    let a10 = key("native.a", 10);
    let b1 = key("native.b", 1);
    let mut u = NativeUsage::new();
    for kk in [&b1, &a10, &a1, &b1, &a2, &a1, &b1] {
        u.add(kk.clone());
    }
    assert!(!u.is_empty());
    assert_eq!(u.get(&a1), 2);
    assert_eq!(u.get(&a2), 1);
    assert_eq!(u.get(&a10), 1);
    assert_eq!(u.get(&b1), 3);
    assert_eq!(u.get(&key("native.c", 1)), 0);
    assert_eq!(u.total(), 7);
    assert_eq!(u.distinct(), 4);
    assert_eq!(pairs(&u), vec![(a1, 2), (a2, 1), (a10, 1), (b1, 3)]);
}

/// REQ-DSL-015: the usage does not depend on the order of the `add` calls.
#[test]
fn req_dsl_015_usage_is_order_independent() {
    let keys = [k(3), k(1), k(2), k(1), k(3), k(3)];
    let mut forward = NativeUsage::new();
    for x in &keys {
        forward.add(x.clone());
    }
    let mut backward = NativeUsage::new();
    for x in keys.iter().rev() {
        backward.add(x.clone());
    }
    assert_eq!(forward, backward);
    assert_eq!(pairs(&forward), vec![(k(1), 2), (k(2), 1), (k(3), 3)]);
}

/// REQ-DSL-015: `merge` adds the counts per key.
#[test]
fn req_dsl_015_usage_merge_adds_counts() {
    let mut a = usage_of(&[(k(1), 2), (k(2), 1)]);
    let b = usage_of(&[(k(2), 4), (k(3), 1)]);
    a.merge(&b);
    assert_eq!(pairs(&a), vec![(k(1), 2), (k(2), 5), (k(3), 1)]);
    assert_eq!(a.total(), 8);
    assert_eq!(a.distinct(), 3);
    // `b` is untouched; merging an empty usage changes nothing.
    assert_eq!(pairs(&b), vec![(k(2), 4), (k(3), 1)]);
    let before = a.clone();
    a.merge(&NativeUsage::new());
    assert_eq!(a, before);
    let mut e = NativeUsage::new();
    e.merge(&before);
    assert_eq!(e, before);
}

fn random_usage(rng: &mut Lcg) -> NativeUsage {
    let mut u = NativeUsage::new();
    for _ in 0..rng.range(0, 12) {
        let n = rng.below(5);
        u.add(k(n));
    }
    u
}

/// REQ-DSL-015, REQ-CORE-006: `merge` is commutative and associative over generated usages
/// (seeded, 200 cases).
#[test]
fn req_dsl_015_usage_merge_is_commutative_and_associative() {
    for seed in 0..200u64 {
        let mut rng = Lcg::new(0x0DE5_0000 + seed);
        let (a, b, c) = (
            random_usage(&mut rng),
            random_usage(&mut rng),
            random_usage(&mut rng),
        );
        let mut ab = a.clone();
        ab.merge(&b);
        let mut ba = b.clone();
        ba.merge(&a);
        assert_eq!(ab, ba, "seed {seed}: commutative");
        let mut ab_c = ab.clone();
        ab_c.merge(&c);
        let mut bc = b.clone();
        bc.merge(&c);
        let mut a_bc = a.clone();
        a_bc.merge(&bc);
        assert_eq!(ab_c, a_bc, "seed {seed}: associative");
        assert_eq!(ab_c.total(), a.total() + b.total() + c.total());
    }
}

/// REQ-DSL-015: `merge` saturates at `u64::MAX` and never wraps or panics. The count is driven
/// to the maximum by doubling (a usage merged with a copy of itself).
#[test]
fn req_dsl_015_usage_merge_saturates() {
    let mut a = one(1);
    for _ in 0..64 {
        let copy = a.clone();
        a.merge(&copy);
    }
    assert_eq!(a.get(&k(1)), u64::MAX, "2^64 saturates to the maximum");
    assert_eq!(a.total(), u64::MAX);
    // Merging more keeps it at the maximum (no wrap to a small number).
    a.merge(&one(1));
    assert_eq!(a.get(&k(1)), u64::MAX);
    let copy = a.clone();
    a.merge(&copy);
    assert_eq!(a.get(&k(1)), u64::MAX);
    // Another key is unaffected.
    a.merge(&one(2));
    assert_eq!(a.get(&k(2)), 1);
    assert_eq!(a.get(&k(1)), u64::MAX);
    assert_eq!(a.distinct(), 2);
    // Just below the maximum is exact: 2^63 + 2^63 saturates, 2^62 + 2^62 does not.
    let mut b = one(1);
    for _ in 0..62 {
        let copy = b.clone();
        b.merge(&copy);
    }
    assert_eq!(b.get(&k(1)), 1u64 << 62);
}

/// REQ-DSL-015: an empty usage is counted as scanned only; a non-empty one as scanned and with a
/// native; the uses are the merge of every recorded usage.
#[test]
fn req_dsl_015_summary_record_counts() {
    let mut s = NativeUsageSummary::default();
    assert_eq!(s.definitions_scanned(), 0);
    assert_eq!(s.definitions_with_native(), 0);
    assert!(s.uses().is_empty());
    s.record(&NativeUsage::new());
    assert_eq!(
        (s.definitions_scanned(), s.definitions_with_native()),
        (1, 0)
    );
    s.record(&usage_of(&[(k(1), 3)]));
    assert_eq!(
        (s.definitions_scanned(), s.definitions_with_native()),
        (2, 1)
    );
    s.record(&usage_of(&[(k(1), 1), (k(2), 1)]));
    assert_eq!(
        (s.definitions_scanned(), s.definitions_with_native()),
        (3, 2)
    );
    s.record(&NativeUsage::new());
    assert_eq!(
        (s.definitions_scanned(), s.definitions_with_native()),
        (4, 2)
    );
    // A definition counts once however many natives it holds.
    assert_eq!(pairs(s.uses()), vec![(k(1), 4), (k(2), 1)]);
    assert_eq!(s.uses().total(), 5);
}

/// REQ-DSL-015, SRS §14.8: `meets_target` is `with * 200 < scanned` in integer arithmetic (the
/// target is fewer than 0.5%): the boundaries.
#[test]
fn req_dsl_015_summary_meets_target_boundaries() {
    assert!(
        NativeUsageSummary::default().meets_target(),
        "nothing scanned"
    );
    for (with, scanned, want) in [
        (0u64, 1u64, true),
        (0, 1000, true),
        (4, 1000, true),
        (5, 1000, false),
        (1, 200, false),
        (1, 201, true),
        (1, 1, false),
        (1, 2, false),
        (2, 400, false),
        (2, 401, true),
        (0, 200, true),
        (3, 600, false),
        (3, 601, true),
    ] {
        let s = summary(with, scanned);
        assert_eq!(s.definitions_scanned(), scanned);
        assert_eq!(s.definitions_with_native(), with);
        assert_eq!(s.meets_target(), want, "{with} of {scanned}");
        assert_eq!(
            s.meets_target(),
            with * 200 < scanned,
            "{with} of {scanned}: the formula"
        );
    }
}

/// REQ-DSL-015: over a sweep of small counts, `meets_target` is exactly the integer formula.
#[test]
fn req_dsl_015_summary_meets_target_matches_the_formula_over_a_sweep() {
    for scanned in (0..=420u64).step_by(7) {
        for with in 0..=scanned.min(4) {
            // Nothing scanned meets the target (the brief), though `0 < 0` is false.
            let want = scanned == 0 || with * 200 < scanned;
            assert_eq!(
                summary(with, scanned).meets_target(),
                want,
                "{with} of {scanned}"
            );
        }
    }
}

/// REQ-DSL-015, acceptance "Unknown `id@version` is rejected at definition load": the summary of
/// a mixed batch of `check_definition` results matches hand counts (rejected definitions are
/// not recorded).
#[test]
fn req_dsl_015_summary_of_a_mixed_batch_matches_hand_counts() {
    let r = def_registry();
    let defs = vec![
        def_of(vec![draw_instruction()]),
        def_of(vec![node("native.t.alpha", 1)]),
        def_of(vec![node("native.t.alpha", 1), node("native.t.beta", 2)]),
        def_of(vec![node("native.t.nothing", 1)]),
        def_of(vec![]),
        def_faces(&[
            vec![vec![node("native.t.alpha", 1)]],
            vec![vec![node("native.t.alpha", 1)]],
        ]),
    ];
    let mut summary = NativeUsageSummary::default();
    let mut rejected = 0u64;
    for d in &defs {
        match r.check_definition(d) {
            Ok(u) => summary.record(&u),
            Err(_) => rejected += 1,
        }
    }
    assert_eq!(rejected, 1);
    assert_eq!(summary.definitions_scanned(), 5);
    assert_eq!(summary.definitions_with_native(), 3);
    assert_eq!(
        pairs(summary.uses()),
        vec![(key("native.t.alpha", 1), 4), (key("native.t.beta", 2), 1)]
    );
    // 3 of 5 is far above half a percent.
    assert!(!summary.meets_target());
}
