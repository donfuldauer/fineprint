// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Free library positions in a determinized fork (REQ-API-004; REQ-CORE-004). Black-box, from
//! the FP-083 brief only (deliverable 6; S4, S6, S7 b).

#[path = "spec_fork_support.rs"]
mod support;

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::ids::ObjectId;
use fineprint_core::zones::ZoneId;
use support::*;

/// P2's library [a, b, c, d, e, f]; P1 knows index 0 (a) and index 4 (e); P1 knows the
/// identity of c (set knowledge: its position entry was cleared by a shuffle).
fn world() -> (ForkComponents, Vec<ObjectId>) {
    let mut b = Builder::new(31, 2);
    let lib: Vec<ObjectId> = [1, 2, 3, 4, 5, 6].iter().map(|&d| b.lib(d, P2)).collect();
    b.hand_card(7, P1);
    b.set_pos(P1, P2, lib[2]);
    b.shuffle(P2);
    b.set_pos(P1, P2, lib[0]);
    b.set_pos(P1, P2, lib[4]);
    (b.finish(), lib)
}

/// REQ-API-004, REQ-CORE-004 (S4, S6): a set-known library card stays in that library with its
/// definition but does not keep its parent index for every salt (>= 2 distinct indices over 100
/// salts), never landing on one of P's position-known indices; P's position entries and their
/// objects are unchanged; the library is a permutation of the same objects, same length.
#[test]
fn req_api_004_positions_set_known_card_moves_within_library() {
    let (x, lib) = world();
    assert!(identifies(&x, P1, lib[2]));
    let known = x.knowledge.position_known(&x.zones, P1, P2);
    assert_eq!(known.len(), 2);
    for mode in MODES {
        let ctx = consistent_ctx(&x, mode, &mut Gen::new(2));
        let mut idx = BTreeSet::new();
        for salt in 0..100u64 {
            let f = fork(&x, P1, salt, &ctx);
            let l = f.zones.contents(ZoneId::Library(P2));
            assert_eq!(l.len(), lib.len());
            let s: BTreeSet<_> = l.iter().copied().collect();
            assert_eq!(s, lib.iter().copied().collect::<BTreeSet<_>>());
            let i = l
                .iter()
                .position(|&o| o == lib[2])
                .expect("stays in the library");
            assert!(!known.contains_key(&i), "never on a known index");
            assert_eq!(def_of(&f, lib[2]), def_of(&x, lib[2]));
            idx.insert(i);
            assert_eq!(l[0], lib[0]);
            assert_eq!(l[4], lib[4]);
            assert_eq!(f.knowledge.position_known(&f.zones, P1, P2), known);
            assert!(check_fork(&x, &f, P1, &ctx).is_empty());
        }
        assert!(
            idx.len() >= 2,
            "{mode:?}: the set-known card's index is re-randomised"
        );
    }
}

/// REQ-API-004 (S6): unknown libraries (P's own and opponents') are permutations of the same
/// object set with unchanged lengths, and free positions do change across salts.
#[test]
fn req_api_004_positions_unknown_libraries_permuted() {
    let mut b = Builder::new(32, 3);
    for d in [1, 2, 3, 4] {
        b.lib(d, P1);
    }
    for d in [5, 6, 7] {
        b.lib(d, P2);
    }
    b.lib(8, P3);
    let x = b.finish();
    let ctx = consistent_ctx(&x, Mode::Open, &mut Gen::new(3));
    let mut orders: BTreeMap<ZoneId, BTreeSet<Vec<ObjectId>>> = BTreeMap::new();
    for salt in 0..60u64 {
        let f = fork(&x, P1, salt, &ctx);
        for p in [P1, P2, P3] {
            let z = ZoneId::Library(p);
            let a = x.zones.contents(z);
            let c = f.zones.contents(z);
            assert_eq!(a.len(), c.len());
            assert_eq!(
                a.iter().copied().collect::<BTreeSet<_>>(),
                c.iter().copied().collect::<BTreeSet<_>>()
            );
            orders.entry(z).or_default().insert(c);
        }
    }
    assert!(orders[&ZoneId::Library(P1)].len() >= 2);
    assert!(orders[&ZoneId::Library(P2)].len() >= 2);
    assert_eq!(orders[&ZoneId::Library(P3)].len(), 1);
}

/// REQ-API-004 (S6, S7 b): the fork does not depend on the parent order of the free library
/// objects: two parents with the same ObjectIds in different free orders give equal forks.
#[test]
fn req_api_004_positions_independent_of_parent_free_order() {
    let build = |order: Option<Vec<usize>>| -> ForkComponents {
        let mut b = Builder::new(33, 2);
        let ids: Vec<ObjectId> = [1, 2, 3, 4, 5, 6].iter().map(|&d| b.lib(d, P2)).collect();
        let mine: Vec<ObjectId> = [7, 8, 9].iter().map(|&d| b.lib(d, P1)).collect();
        b.hand_card(10, P2);
        b.hand_card(11, P1);
        let mut targets = BTreeMap::new();
        if let Some(o) = &order {
            // P2's library reordered except index 0 (known to P1 below).
            targets.insert(P2, o.iter().map(|&i| ids[i]).collect());
            targets.insert(P1, vec![mine[2], mine[0], mine[1]]);
        }
        let mut c = replay(33, 2, &b.recipe, targets);
        let top = c.zones.contents(ZoneId::Library(P2))[0];
        c.knowledge
            .set_position_known(&c.zones, P1, P2, 0, top)
            .expect("set_position_known");
        c
    };
    let x = build(None);
    for perm in [
        vec![0, 5, 4, 3, 2, 1],
        vec![0, 2, 1, 4, 3, 5],
        vec![0, 3, 5, 1, 2, 4],
    ] {
        let y = build(Some(perm));
        assert_ne!(x.zones, y.zones);
        assert_eq!(x.knowledge, y.knowledge);
        for mode in MODES {
            let ctx = consistent_ctx(&x, mode, &mut Gen::new(4));
            for salt in 0..20u64 {
                assert_eq!(
                    fork_components(&x, &req(P1, salt), &ctx),
                    fork_components(&y, &req(P1, salt), &ctx),
                    "{mode:?} salt {salt}"
                );
            }
        }
    }
}

/// REQ-API-004 (S4, S8): another viewer's surviving position entries are consistent with the
/// fork's library contents, and P's own entries are kept exactly.
#[test]
fn req_api_004_positions_other_viewers_consistent() {
    let mut b = Builder::new(34, 3);
    let lib: Vec<ObjectId> = [1, 2, 3, 4, 5].iter().map(|&d| b.lib(d, P2)).collect();
    b.set_pos(P1, P2, lib[0]);
    b.set_pos(P3, P2, lib[1]);
    b.set_pos(P3, P2, lib[3]);
    b.set_pos(P2, P2, lib[4]);
    let x = b.finish();
    for p in [P1, P2, P3] {
        let ctx = consistent_ctx(&x, Mode::Closed, &mut Gen::new(5));
        for salt in 0..30u64 {
            let f = fork(&x, p, salt, &ctx);
            assert!(positions_consistent(&f).is_empty(), "{p:?} salt {salt}");
            assert_eq!(
                f.knowledge.position_known(&f.zones, p, P2),
                x.knowledge.position_known(&x.zones, p, P2)
            );
        }
    }
}
