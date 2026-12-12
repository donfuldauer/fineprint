// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! "Same salt -> same fork" (REQ-API-004; REQ-CORE-001, REQ-CORE-006). Black-box, from the
//! FP-083 brief only (deliverable 2; S9).

#[path = "spec_fork_support.rs"]
mod support;

use support::*;

fn worlds() -> Vec<ForkComponents> {
    let mut f = Features::default();
    (300..=330)
        .map(|s| random_world(s, None, &mut f).finish())
        .collect()
}

/// REQ-API-004, REQ-CORE-001: the same parent, request and context give an equal fork on 10
/// repetitions, for every player and both list modes.
#[test]
fn req_api_004_same_salt_same_fork_ten_repetitions() {
    let mut g = Gen::new(1);
    for parent in worlds() {
        for p in parent.zones.players() {
            for mode in MODES {
                let ctx = consistent_ctx(&parent, mode, &mut g);
                let salt = g.next_u64();
                let first = fork_components(&parent, &req(p, salt), &ctx);
                for _ in 0..10 {
                    assert_eq!(fork_components(&parent, &req(p, salt), &ctx), first);
                }
            }
        }
    }
}

/// REQ-API-004, REQ-CORE-006: forking a clone of the parent (and a clone of the context) gives
/// the same fork as forking the parent.
#[test]
fn req_api_004_same_salt_fork_of_clone_equal() {
    let mut g = Gen::new(2);
    for parent in worlds() {
        for p in parent.zones.players() {
            let ctx = consistent_ctx(&parent, Mode::Closed, &mut g);
            let salt = g.next_u64();
            let a = fork_components(&parent, &req(p, salt), &ctx);
            let twin = parent.clone();
            let ctx2 = ctx.clone();
            let b = fork_components(&twin, &req(p, salt), &ctx2);
            assert_eq!(a, b);
        }
    }
}

/// REQ-API-004, REQ-CORE-006: the fork does not depend on call order: forking other salts (and
/// other players) in between, or forking the fork, does not change a later fork with the
/// original salt.
#[test]
fn req_api_004_same_salt_independent_of_call_order() {
    let mut g = Gen::new(3);
    for parent in worlds() {
        let ps = parent.zones.players();
        let ctx = consistent_ctx(&parent, Mode::Open, &mut g);
        let p = ps[0];
        let salt = 0x1234_5678;
        let first = fork_components(&parent, &req(p, salt), &ctx);
        for other in [0u64, 1, 2, u64::MAX, 99] {
            for &q in &ps {
                let x = fork_components(&parent, &req(q, other), &ctx);
                if let Ok(x) = x {
                    let _ = fork_components(&x, &req(q, other ^ 1), &ctx);
                }
            }
            assert_eq!(fork_components(&parent, &req(p, salt), &ctx), first);
        }
    }
}

/// REQ-API-004 (S9): `ForkRequest::default()` is no determinization with salt 0.
#[test]
fn req_api_004_fork_request_default() {
    let d = ForkRequest::default();
    assert_eq!(d.determinize_for, None);
    assert_eq!(d.fork_salt, 0);
    assert_eq!(
        d,
        ForkRequest {
            determinize_for: None,
            fork_salt: 0
        }
    );
    assert_eq!(UnknownCardPrior::default().lists.len(), 0);
    let c = ForkContext::default();
    assert!(!c.deck_lists_open && c.deck_lists.is_empty() && c.catalog.is_empty());
}

/// REQ-API-004, REQ-CORE-001 (S9): different salts give different forked PRNG states and, with
/// at least two distinguishable unknown cards, different samples across a handful of salts.
#[test]
fn req_api_004_different_salts_differ() {
    let mut b = Builder::new(77, 2);
    for d in [1, 2, 3, 4] {
        b.lib(d, P2);
    }
    for d in [1, 2, 3] {
        b.hand_card(d, P2);
    }
    b.hand_card(5, P1);
    let parent = b.finish();
    let ctx = consistent_ctx(&parent, Mode::Open, &mut Gen::new(4));
    let forks: Vec<ForkComponents> = (0..8u64).map(|s| fork(&parent, P1, s, &ctx)).collect();
    let prngs: std::collections::BTreeSet<(u128, u128)> =
        forks.iter().map(|f| f.game.prng().raw()).collect();
    assert_eq!(
        prngs.len(),
        forks.len(),
        "every salt gives its own PRNG state"
    );
    let slots = unknown_slots(&parent, P1)[&P2].clone();
    let samples: std::collections::BTreeSet<Vec<String>> = forks
        .iter()
        .map(|f| {
            let mut v: Vec<String> = slots.iter().map(|&id| def_id_of(f, id)).collect();
            v.extend(
                f.zones
                    .contents(fineprint_core::zones::ZoneId::Library(P2))
                    .iter()
                    .map(|id| format!("{id:?}")),
            );
            v
        })
        .collect();
    assert!(samples.len() >= 2, "different salts give different samples");
}
