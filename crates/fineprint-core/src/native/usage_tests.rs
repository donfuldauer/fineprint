// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Unit tests of `NativeUsage` and `NativeUsageSummary` (REQ-DSL-015, REQ-ING-013, R3).

use fineprint_base::prng::Pcg64Dxsm;

use super::{NativeKey, NativeUsage, NativeUsageSummary};

fn k(n: u64) -> NativeKey {
    NativeKey::new(format!("native.k{n}"), 1)
}

fn random_usage(rng: &mut Pcg64Dxsm) -> NativeUsage {
    let mut u = NativeUsage::new();
    for _ in 0..rng.next_bounded(6).unwrap() {
        u.add(k(rng.next_bounded(4).unwrap()));
    }
    u
}

#[test]
fn req_dsl_015_usage_counts() {
    // REQ-DSL-015: counts per key, total, distinct, ascending iteration.
    let mut u = NativeUsage::new();
    assert!(u.is_empty());
    u.add(k(2));
    u.add(k(1));
    u.add(k(2));
    assert_eq!(u.get(&k(2)), 2);
    assert_eq!(u.get(&k(3)), 0);
    assert_eq!(u.total(), 3);
    assert_eq!(u.distinct(), 2);
    assert!(!u.is_empty());
    assert_eq!(u.iter().collect::<Vec<_>>(), vec![(&k(1), 1), (&k(2), 2)]);
}

#[test]
fn req_dsl_015_usage_merge_commutative_associative() {
    // REQ-DSL-015: merge is commutative and associative (seeded random usages).
    let mut rng = Pcg64Dxsm::from_u64_seed(0x64_0001);
    for _ in 0..200 {
        let (a, b, c) = (
            random_usage(&mut rng),
            random_usage(&mut rng),
            random_usage(&mut rng),
        );
        let mut ab = a.clone();
        ab.merge(&b);
        let mut ba = b.clone();
        ba.merge(&a);
        assert_eq!(ab, ba);
        let mut ab_c = ab.clone();
        ab_c.merge(&c);
        let mut bc = b.clone();
        bc.merge(&c);
        let mut a_bc = a.clone();
        a_bc.merge(&bc);
        assert_eq!(ab_c, a_bc);
        assert_eq!(ab.total(), a.total() + b.total());
    }
}

#[test]
fn req_dsl_015_usage_saturates_at_u64_max() {
    // REQ-DSL-015, R3: no overflow.
    let mut big = NativeUsage::new();
    big.add(k(1));
    for _ in 0..64 {
        let copy = big.clone();
        big.merge(&copy);
    }
    assert_eq!(big.get(&k(1)), u64::MAX);
    big.add(k(1));
    big.add(k(2));
    assert_eq!(big.get(&k(1)), u64::MAX);
    assert_eq!(big.total(), u64::MAX);
}

fn summary(with: u64, without: u64) -> NativeUsageSummary {
    let mut s = NativeUsageSummary::default();
    let mut used = NativeUsage::new();
    used.add(k(1));
    for _ in 0..with {
        s.record(&used);
    }
    for _ in 0..without {
        s.record(&NativeUsage::new());
    }
    s
}

#[test]
fn req_dsl_015_summary_record_and_target_boundary() {
    // REQ-DSL-015 (SRS §14.8 "fewer than 0.5%"): with * 200 < scanned, integers only.
    let s = summary(3, 2);
    assert_eq!(s.definitions_scanned(), 5);
    assert_eq!(s.definitions_with_native(), 3);
    assert_eq!(s.uses().get(&k(1)), 3);
    assert!(
        NativeUsageSummary::default().meets_target(),
        "nothing scanned"
    );
    assert!(summary(0, 1).meets_target());
    assert!(summary(4, 996).meets_target(), "4 in 1000 = 0.4%");
    assert!(
        !summary(5, 995).meets_target(),
        "5 in 1000 = 0.5% is not fewer"
    );
    assert!(!summary(1, 199).meets_target(), "1 in 200 = 0.5%");
    assert!(summary(1, 200).meets_target(), "1 in 201 < 0.5%");
    assert!(!summary(1, 0).meets_target());
}

#[test]
fn req_dsl_015_summary_target_no_overflow_at_u64_max() {
    // REQ-DSL-015, R3: the comparison is done in u128.
    // Counting to u64::MAX through `record` is too slow: a test-only constructor sets the
    // counters.
    let mut s = NativeUsageSummary::with_counts(u64::MAX, u64::MAX / 200);
    assert!(s.meets_target());
    s = NativeUsageSummary::with_counts(u64::MAX, u64::MAX / 200 + 1);
    assert!(!s.meets_target());
    s = NativeUsageSummary::with_counts(u64::MAX, u64::MAX);
    assert!(!s.meets_target());
}
