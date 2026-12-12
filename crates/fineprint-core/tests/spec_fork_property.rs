// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! No panics (REQ-API-004; REQ-CORE-001, REQ-CORE-006). Black-box, from the FP-083 brief only
//! (deliverable 9; S9): a bounded sweep of random worlds (1 to 5 players, empty and one-card
//! libraries, zero unknown slots, face-down objects in exile, graveyards, the battlefield and
//! the stack, duplicate cardDefIds) with random requests (valid and unknown players, any salt)
//! and random contexts (valid, missing, short, inconsistent lists; partial catalogs; definitions
//! outside the catalog). The test passes iff every call returns `Ok` or `Err`; every `Ok` keeps
//! the S3 invariants and is deterministic.

#[path = "spec_fork_support.rs"]
mod support;

use std::collections::BTreeMap;

use fineprint_base::ids::PlayerId;
use support::*;

fn random_list(g: &mut Gen) -> BTreeMap<String, u32> {
    let mut m = BTreeMap::new();
    for _ in 0..g.range(0, 6) {
        let id = match g.below(8) {
            0 => alien_id(g.range(1, N_ALIEN)),
            _ => def_id(g.range(1, N_DEFS)),
        };
        *m.entry(id).or_insert(0) += g.range(0, 5) as u32;
    }
    m
}

fn random_ctx(c: &ForkComponents, g: &mut Gen) -> ForkContext {
    let mut ctx = consistent_ctx(c, if g.flip() { Mode::Open } else { Mode::Closed }, g);
    let ps: Vec<PlayerId> = c.zones.players();
    for &p in &ps {
        match g.below(6) {
            0 => {
                ctx.deck_lists.remove(&p);
            }
            1 => {
                ctx.deck_lists.insert(p, random_list(g));
            }
            2 => {
                ctx.prior.lists.remove(&p);
            }
            3 => {
                ctx.prior.lists.insert(p, random_list(g));
            }
            _ => {}
        }
    }
    if g.chance(1, 5) {
        let n = g.range(1, N_DEFS);
        ctx.catalog.remove(&def_id(n));
    }
    if g.chance(1, 6) {
        ctx.catalog.clear();
    }
    if g.chance(1, 8) {
        ctx.deck_lists.insert(pid(99), random_list(g));
    }
    ctx
}

/// REQ-API-004, REQ-CORE-006 (S9): bounded random sweep, every call returns Ok or Err (no
/// panic), Ok results keep S3 and are reproducible.
#[test]
fn req_api_004_no_panic_sweep() {
    let mut f = Features::default();
    let (mut ok, mut err) = (0u64, 0u64);
    for seed in 600..=780u64 {
        let mut g = Gen::new(seed.wrapping_mul(0xD1B5_4A32_D192_ED03));
        let n = g.range(1, 5);
        let mut b = random_world(seed, Some(n), &mut f);
        // Occasionally some definitions outside the catalog in hidden places.
        if g.chance(1, 3) {
            for id in b.c.zones.all_object_ids() {
                if g.chance(1, 4) {
                    let card = b.c.zones.object(id).expect("o").card;
                    b.c.defs.insert(card, alien(g.range(1, N_ALIEN)));
                }
            }
        }
        let c = b.finish();
        for _ in 0..12 {
            let ctx = random_ctx(&c, &mut g);
            let who = match g.below(5) {
                0 => None,
                1 => Some(pid(g.range(0, 8) as u64)),
                _ => Some(g.pick(&c.zones.players())),
            };
            let r = ForkRequest {
                determinize_for: who,
                fork_salt: g.next_u64(),
            };
            match fork_components(&c, &r, &ctx) {
                Ok(out) => {
                    ok += 1;
                    assert_eq!(out.zones.all_object_ids(), c.zones.all_object_ids());
                    for id in c.zones.all_object_ids() {
                        assert_eq!(out.zones.object(id), c.zones.object(id));
                    }
                    assert_eq!(out.ids, c.ids);
                    assert!(positions_consistent(&out).is_empty());
                    assert_eq!(fork_components(&c, &r, &ctx), Ok(out));
                }
                Err(e) => {
                    err += 1;
                    assert!(!e.to_string().is_empty());
                    assert_eq!(fork_components(&c, &r, &ctx), Err(e));
                }
            }
        }
    }
    assert!(
        ok > 0 && err > 0,
        "both outcomes exercised: ok {ok}, err {err}"
    );
    assert!(f.empty_library > 0 && f.one_card_library > 0);
}

/// REQ-API-004 (S9): a world with many players (8) and only hidden cards forks for each player.
#[test]
fn req_api_004_many_players() {
    let mut b = Builder::new(700, 8);
    for p in b.players() {
        let d = (p.get() as usize % N_DEFS) + 1;
        b.lib(d, p);
        b.lib(d, p);
        b.hand_card(d, p);
        b.exile(d, p, true);
    }
    let c = b.finish();
    let mut g = Gen::new(1);
    for p in c.zones.players() {
        for mode in MODES {
            let ctx = consistent_ctx(&c, mode, &mut g);
            let f = fork(&c, p, 5, &ctx);
            assert!(check_fork(&c, &f, p, &ctx).is_empty());
        }
    }
}
