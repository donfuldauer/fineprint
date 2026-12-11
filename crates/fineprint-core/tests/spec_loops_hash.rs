// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Spec tests for the rules-relevant loop hash (REQ-LOOP-001 item 1, REQ-NFR-006,
//! REQ-CORE-001): sensitivity to every rules-relevant part, exclusion of the monotonic
//! bookkeeping (`/ids/*`, absolute timestamps), relative timestamp order, incremental equals
//! full recompute, and invalid host component names. Black-box: written from the work-item
//! brief only.

#[path = "spec_loops_support.rs"]
mod support;

use std::collections::BTreeMap;

use fineprint_base::hash::Digest;
use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_core::layers::{CounterHolder, StampReason};
use fineprint_core::loops::{
    LoopComponents, LoopDetector, LoopError, LoopVerdict, rules_relevant_hash,
};
use fineprint_core::state::{DesignationValue, GameState};
use support::*;

fn base_components() -> LoopComponents {
    comps(&[("alpha", &[1, 2]), ("beta", &[3])])
}

/// REQ-LOOP-001 item 1, REQ-NFR-006: each single rules-relevant change moves the hash, and
/// every changed variant hashes differently from every other.
#[test]
fn every_rules_relevant_change_moves_the_hash_req_loop_001_req_nfr_006() {
    let g0 = base_state();
    let c0 = base_components();
    let h0 = lh(&g0, &c0);

    let mut variants: BTreeMap<&str, Digest> = BTreeMap::new();
    let mut put = |label: &'static str, g: &GameState, c: &LoopComponents| {
        let h = lh(g, c);
        assert_ne!(h, h0, "{label} must change the loop hash");
        assert!(
            variants.insert(label, h).is_none(),
            "duplicate label {label}"
        );
    };

    let mut g = base_state();
    g.player_mut(p1()).unwrap().set_life(19);
    put("life", &g, &c0);

    let mut g = base_state();
    g.player_mut(p2()).unwrap().set_counter("test.counter_a", 1);
    put("player counter", &g, &c0);

    let mut g = base_state();
    g.player_mut(p1())
        .unwrap()
        .set_designation("test.mark", DesignationValue::Flag);
    put("designation", &g, &c0);

    let mut g = base_state();
    g.set_turn_number(2);
    put("turn number", &g, &c0);

    let mut g = base_state();
    g.set_active_player(Some(p2())).unwrap();
    put("active player", &g, &c0);

    let mut g = base_state();
    g.set_priority_player(Some(p2())).unwrap();
    put("priority player", &g, &c0);

    let mut g = base_state();
    g.set_turn_order(vec![p2(), p1()]).unwrap();
    put("turn order", &g, &c0);

    let mut g = base_state();
    let _ = g.prng_mut().next_u64();
    put("prng advanced", &g, &c0);

    put(
        "component payload",
        &g0,
        &comps(&[("alpha", &[1, 3]), ("beta", &[3])]),
    );
    put(
        "component renamed",
        &g0,
        &comps(&[("alphb", &[1, 2]), ("beta", &[3])]),
    );
    put(
        "component added",
        &g0,
        &comps(&[("alpha", &[1, 2]), ("beta", &[3]), ("gamma", &[])]),
    );
    put("component removed", &g0, &comps(&[("alpha", &[1, 2])]));
    put("all components removed", &g0, &comps(&[]));
    assert_eq!(variants.len(), 13);
}

/// REQ-LOOP-001 item 1, REQ-NFR-006: name and payload are framed, so moving bytes between a
/// component's name and its payload changes the hash; an empty payload is not an absent
/// component.
#[test]
fn component_name_and_payload_are_framed_req_loop_001_req_nfr_006() {
    let g = base_state();
    assert_ne!(
        lh(&g, &comps(&[("ab", b"c")])),
        lh(&g, &comps(&[("a", b"bc")]))
    );
    assert_ne!(lh(&g, &comps(&[("a", b"")])), lh(&g, &comps(&[])));
    assert_ne!(
        lh(&g, &comps(&[("a", b"x"), ("b", b"y")])),
        lh(&g, &comps(&[("a", b"y"), ("b", b"x")]))
    );
}

/// REQ-LOOP-001 item 1, REQ-NFR-006, REQ-CORE-001: the same inputs hash identically, and an
/// equal state reached along a different path hashes identically.
#[test]
fn same_state_same_hash_any_path_req_loop_001_req_nfr_006_req_core_001() {
    let g0 = base_state();
    let c0 = base_components();
    assert_eq!(lh(&g0, &c0), lh(&g0, &c0));
    assert_eq!(lh(&g0, &c0), lh(&g0.clone(), &c0.clone()));

    let mut g = base_state();
    g.player_mut(p1()).unwrap().set_life(3);
    g.player_mut(p1()).unwrap().set_counter("test.counter_a", 4);
    g.player_mut(p2())
        .unwrap()
        .set_designation("test.mark", DesignationValue::Int(1));
    g.set_turn_number(9);
    g.set_active_player(Some(p2())).unwrap();
    g.set_priority_player(None).unwrap();
    g.set_turn_order(vec![p2(), p1()]).unwrap();
    // ... and back again.
    g.player_mut(p1()).unwrap().set_life(20);
    g.player_mut(p1()).unwrap().set_counter("test.counter_a", 0);
    let _ = g.player_mut(p2()).unwrap().clear_designation("test.mark");
    g.set_turn_number(1);
    g.set_active_player(Some(p1())).unwrap();
    g.set_priority_player(Some(p1())).unwrap();
    g.set_turn_order(vec![p1(), p2()]).unwrap();
    assert_eq!(g, g0, "the path really ends at an equal state");

    let mut c = LoopComponents::new();
    c.insert("beta".to_owned(), vec![9]);
    c.insert("zeta".to_owned(), vec![1]);
    c.insert("alpha".to_owned(), vec![1, 2]);
    c.insert("beta".to_owned(), vec![3]);
    c.remove("zeta");
    assert_eq!(lh(&g, &c), lh(&g0, &c0));

    // Same PRNG position reached by two separately seeded states.
    let mut a = base_state();
    let mut b = base_state();
    let _ = a.prng_mut().next_u64();
    let _ = b.prng_mut().next_u64();
    assert_eq!(lh(&a, &c0), lh(&b, &c0));
    // Different seeds are different PRNG states.
    let mut other = GameState::new(8, 2, 20).unwrap();
    other.set_turn_number(1);
    other.set_active_player(Some(p1())).unwrap();
    other.set_priority_player(Some(p1())).unwrap();
    assert_ne!(lh(&other, &c0), lh(&g0, &c0));
}

/// REQ-LOOP-001 item 1: issuing any id or timestamp (monotonic bookkeeping, SRS 12.1 item 1)
/// leaves the loop hash unchanged while the full `state_hash` (which covers `/ids/*`) moves.
#[test]
fn id_and_timestamp_generators_are_excluded_req_loop_001() {
    type Issue = fn(&mut GameState);
    let issuers: [(&str, Issue); 6] = [
        ("card", |g| {
            g.issue_card_id().unwrap();
        }),
        ("object", |g| {
            g.issue_object_id().unwrap();
        }),
        ("ability instance", |g| {
            g.issue_ability_instance_id().unwrap();
        }),
        ("effect", |g| {
            g.issue_effect_id().unwrap();
        }),
        ("timestamp", |g| {
            g.issue_timestamp().unwrap();
        }),
        ("link", |g| {
            g.issue_link_id().unwrap();
        }),
    ];
    let c = base_components();
    for (label, issue) in issuers {
        let before = base_state();
        let mut after = base_state();
        issue(&mut after);
        assert_eq!(
            lh(&before, &c),
            lh(&after, &c),
            "issuing a {label} id must not change the loop hash"
        );
        assert_ne!(
            before.state_hash(),
            after.state_hash(),
            "issuing a {label} id changes the full state hash"
        );
        // The incremental path agrees.
        let mut d = LoopDetector::default();
        assert_eq!(
            d.hash_of(&before, &c).unwrap(),
            d.hash_of(&after, &c).unwrap()
        );
    }
    // All of them at once, many times.
    let before = base_state();
    let mut after = base_state();
    for _ in 0..17 {
        for (_, issue) in issuers {
            issue(&mut after);
        }
    }
    assert_eq!(lh(&before, &c), lh(&after, &c));
    assert_ne!(before.state_hash(), after.state_hash());
}

fn obj(n: u64) -> ObjectId {
    ObjectId::new(n)
}

/// Stamps `order` in sequence after `shift` unrelated timestamps.
fn stamped(shift: usize, order: &[u64]) -> GameState {
    let mut g = base_state();
    for _ in 0..shift {
        g.issue_timestamp().unwrap();
    }
    for &o in order {
        g.stamp_object(obj(o), StampReason::EntersZone).unwrap();
    }
    g
}

/// REQ-LOOP-001 item 1 (SRS 12.1 item 1: "includes relative timestamp order"): shifting every
/// absolute timestamp keeps the loop hash; swapping the relative order changes it.
#[test]
fn relative_timestamp_order_kept_absolute_values_dropped_req_loop_001() {
    let c = base_components();
    let ab = stamped(0, &[10, 11]);
    let ab_shift = stamped(5, &[10, 11]);
    let ba = stamped(0, &[11, 10]);
    let ba_shift = stamped(3, &[11, 10]);
    assert_ne!(
        ab.timestamps().object_timestamp(obj(10)),
        ab_shift.timestamps().object_timestamp(obj(10)),
        "the absolute timestamps really differ"
    );
    assert_eq!(lh(&ab, &c), lh(&ab_shift, &c));
    assert_ne!(ab.state_hash(), ab_shift.state_hash());
    assert_eq!(lh(&ba, &c), lh(&ba_shift, &c));
    assert_ne!(lh(&ab, &c), lh(&ba, &c), "A-then-B differs from B-then-A");
    // Having stamped objects at all is rules-relevant.
    assert_ne!(lh(&ab, &c), lh(&base_state(), &c));

    // Three objects: every permutation is a distinct order; shifting with gaps between stamps
    // keeps it.
    let perms: [[u64; 3]; 6] = [
        [1, 2, 3],
        [1, 3, 2],
        [2, 1, 3],
        [2, 3, 1],
        [3, 1, 2],
        [3, 2, 1],
    ];
    let mut seen: BTreeMap<String, [u64; 3]> = BTreeMap::new();
    for p in perms {
        let plain = stamped(0, &p);
        let mut gapped = base_state();
        for (i, &o) in p.iter().enumerate() {
            for _ in 0..(i * 2 + 1) {
                gapped.issue_timestamp().unwrap();
            }
            gapped.stamp_object(obj(o), StampReason::Attached).unwrap();
        }
        let h = lh(&plain, &c);
        assert_eq!(h, lh(&gapped, &c), "gaps must not matter for {p:?}");
        assert!(seen.insert(h.to_hex(), p).is_none(), "{p:?} collides");
    }

    // Re-stamping both in the same relative order after other bookkeeping: same loop hash.
    let mut again = stamped(0, &[10, 11]);
    again.issue_effect_id().unwrap();
    again
        .stamp_object(obj(10), StampReason::EntersZone)
        .unwrap();
    again
        .stamp_object(obj(11), StampReason::EntersZone)
        .unwrap();
    assert_eq!(lh(&again, &c), lh(&ab, &c));
    assert_ne!(again.state_hash(), ab.state_hash());

    // Counter timestamps (CR 613.7c ledger entries) follow the same rule.
    let mut k1 = stamped(0, &[10]);
    k1.stamp_counters(CounterHolder::Player(PlayerId::new(1)), "test.counter_a")
        .unwrap();
    let mut k2 = stamped(4, &[10]);
    k2.issue_timestamp().unwrap();
    k2.stamp_counters(CounterHolder::Player(PlayerId::new(1)), "test.counter_a")
        .unwrap();
    assert_eq!(lh(&k1, &c), lh(&k2, &c));
}

/// REQ-LOOP-001 item 1, REQ-NFR-006: over a seeded 600-step walk that adds, changes and removes
/// components, mutates life, counters, designations, turn, players, PRNG and timestamps, and
/// jumps back to earlier snapshots, `hash_of` (incremental) always equals
/// `rules_relevant_hash` (full recompute).
#[test]
fn incremental_equals_full_recompute_req_loop_001_req_nfr_006() {
    for seed in [1_u64, 2, 0xdead_beef] {
        let seq = run_incremental_walk(seed, 600);
        assert_eq!(seq.len(), 600);
        // The walk really moves the hash around.
        let distinct: std::collections::BTreeSet<&String> = seq.iter().collect();
        assert!(
            distinct.len() > 50,
            "only {} distinct hashes",
            distinct.len()
        );
    }
}

/// REQ-LOOP-001 item 1, REQ-NFR-006: one detector alternating between two unrelated states
/// (no shared history) still equals the full recompute each time.
#[test]
fn incremental_alternating_states_req_loop_001_req_nfr_006() {
    let mut d = LoopDetector::default();
    let mut a = base_state();
    let mut b = GameState::new(99, 3, 5).unwrap();
    let mut ca = comps(&[("c0", b"a")]);
    let mut cb = comps(&[("c1", b"b"), ("c2", b"")]);
    for i in 0..60_u64 {
        if i % 3 == 0 {
            a.player_mut(p1()).unwrap().set_life(i as i64);
            ca.insert(format!("c{}", i % 5), i.to_le_bytes().to_vec());
        } else {
            b.set_turn_number(i);
            cb.remove(&format!("c{}", i % 4));
        }
        assert_eq!(d.hash_of(&a, &ca).unwrap(), lh(&a, &ca));
        assert_eq!(d.hash_of(&b, &cb).unwrap(), lh(&b, &cb));
    }
}

/// REQ-LOOP-001 item 1: `hash_of` records nothing; `observe` after `hash_of` with the same
/// inputs leaves the same digest, and a second `observe` reports exactly that digest.
#[test]
fn hash_of_records_nothing_and_observe_agrees_req_loop_001() {
    let g = base_state();
    let c = base_components();
    let mut d = LoopDetector::default();
    let h = d.hash_of(&g, &c).unwrap();
    assert_eq!(d.steps(), 0);
    assert_eq!(d.visited_len(), 0);
    let _ = d.hash_of(&g, &c).unwrap();
    assert_eq!(d.steps(), 0);
    assert_eq!(obs(&mut d, &g, &c), LoopVerdict::Continue);
    assert_eq!(d.hash_of(&g, &c).unwrap(), h);
    assert_eq!(d.steps(), 1);
    match obs(&mut d, &g, &c) {
        LoopVerdict::MandatoryLoop(draw) => {
            assert_eq!(draw.hash, h);
            assert_eq!(draw.hash, lh(&g, &c));
        }
        other => panic!("expected a repeat, got {other:?}"),
    }
}

fn is_invalid_name<T: std::fmt::Debug>(r: Result<T, LoopError>) -> bool {
    matches!(r, Err(LoopError::InvalidComponentName(_)))
}

/// REQ-LOOP-001 item 1, R12: an empty component name or one containing '/' is an `Err`, never a
/// panic, from every entry point, and leaves the detector window unchanged.
#[test]
fn invalid_component_names_are_errors_req_loop_001() {
    let g = base_state();
    let good = toy(0);
    for bad_name in ["", "a/b", "/", "toy/counter", "x/"] {
        let mut bad = base_components();
        bad.insert(bad_name.to_owned(), vec![1]);
        assert!(
            is_invalid_name(rules_relevant_hash(&g, &bad)),
            "{bad_name:?}"
        );
        let mut d = LoopDetector::default();
        assert_eq!(obs(&mut d, &g, &good), LoopVerdict::Continue);
        assert!(is_invalid_name(d.hash_of(&g, &bad)), "{bad_name:?}");
        assert!(is_invalid_name(d.observe(&g, &bad)), "{bad_name:?}");
        assert_eq!(d.steps(), 1);
        assert_eq!(d.visited_len(), 1);
        // The window still holds the good state.
        match obs(&mut d, &g, &good) {
            LoopVerdict::MandatoryLoop(draw) => {
                assert_eq!(draw.first_seen_step, 0);
                assert_eq!(draw.repeated_at_step, 1);
            }
            other => panic!("window changed: {other:?}"),
        }
    }
}

/// R12, REQ-LOOP-001 item 1: bounded random byte names never panic; the result is an `Err`
/// exactly when the name is empty or contains '/', and the error leaves the detector unchanged.
#[test]
fn random_component_names_never_panic_req_loop_001() {
    let g = base_state();
    let mut rng = Lcg::new(77);
    let mut d = LoopDetector::default();
    let mut recorded = 0_u64;
    for _ in 0..2_000 {
        let len = rng.below(6) as usize;
        let bytes: Vec<u8> = (0..len)
            .map(|_| match rng.below(4) {
                0 => b'/',
                1 => (rng.next_u64() & 0xff) as u8,
                _ => b'a' + (rng.below(3) as u8),
            })
            .collect();
        let name = String::from_utf8_lossy(&bytes).into_owned();
        let mut c = LoopComponents::new();
        c.insert(name.clone(), bytes.clone());
        let invalid = name.is_empty() || name.contains('/');
        let full = rules_relevant_hash(&g, &c);
        assert_eq!(full.is_err(), invalid, "{name:?}");
        if invalid {
            assert!(is_invalid_name(full));
            assert!(is_invalid_name(d.hash_of(&g, &c)));
            assert!(is_invalid_name(d.observe(&g, &c)));
        } else {
            assert_eq!(d.hash_of(&g, &c).unwrap(), full.unwrap());
            if let LoopVerdict::Continue = d.observe(&g, &c).unwrap() {
                recorded += 1;
            }
        }
        assert_eq!(d.steps(), recorded);
    }
}

/// REQ-LOOP-001 item 1: `LoopError` implements `Display` and `std::error::Error`.
#[test]
fn loop_error_displays_req_loop_001() {
    let errs: Vec<Box<dyn std::error::Error>> = vec![
        Box::new(LoopError::ZeroBudget),
        Box::new(LoopError::InvalidComponentName("a/b".to_owned())),
        Box::new(LoopError::ChosenOutOfRange { chosen: 3, len: 2 }),
    ];
    for e in errs {
        assert!(!e.to_string().is_empty());
    }
}
