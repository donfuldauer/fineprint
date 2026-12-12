// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! NONINTERFERENCE of the determinized fork (REQ-API-004; REQ-CORE-004, REQ-CORE-006).
//! Black-box, from the FP-083 brief only (deliverable 4; S7, S8).
//!
//! For parents X and Y equal in every component except (a) the definitions of the cards that are
//! unknown slots for P and/or (b) the parent order of free library objects, the forks for P
//! with the same request and context must compare equal over ALL components (or both give the
//! same error). The random worlds carry Memory, LKI (from moves), history events, face-down
//! permanents and other viewers' knowledge, so the equality covers them too (S8). A
//! deliberately leaky fork proves the checker detects a leak.
//!
//! Construction of Y: the recipe of X is replayed with a target order for every library in
//! which only objects at indices NO viewer has a position entry for are permuted (so the
//! knowledge component stays equal, which the test asserts as a premise); then every card
//! unknown to P gets a different synthetic definition (sometimes one outside the catalog and
//! every list).

#[path = "spec_fork_support.rs"]
mod support;

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_core::zones::ZoneId;
use support::*;

#[derive(Clone, Copy, Debug)]
struct Vary {
    defs: bool,
    order: bool,
}

const VARIANTS: [Vary; 3] = [
    Vary {
        defs: true,
        order: false,
    },
    Vary {
        defs: false,
        order: true,
    },
    Vary {
        defs: true,
        order: true,
    },
];

/// Builds the S7 partner Y of the world `b` for viewer `p`. Returns Y and whether anything
/// actually differs.
fn partner(b: &Builder, p: PlayerId, v: Vary, g: &mut Gen) -> (ForkComponents, bool) {
    let x = &b.c;
    let mut changed = false;
    let mut targets = BTreeMap::new();
    if v.order {
        for o in x.zones.players() {
            let lib = x.zones.contents(ZoneId::Library(o));
            let mut protected = BTreeSet::new();
            for viewer in x.zones.players() {
                protected.extend(x.knowledge.position_known(&x.zones, viewer, o).into_keys());
            }
            let free_idx: Vec<usize> = (0..lib.len()).filter(|i| !protected.contains(i)).collect();
            let mut free: Vec<ObjectId> = free_idx.iter().map(|&i| lib[i]).collect();
            if free.len() >= 2 {
                let orig = free.clone();
                g.shuffle(&mut free);
                if free == orig {
                    free.rotate_left(1);
                }
                changed = true;
            }
            let mut t = lib.clone();
            for (k, &i) in free_idx.iter().enumerate() {
                t[i] = free[k];
            }
            targets.insert(o, t);
        }
    }
    let mut y = if v.order {
        replay(b.seed, b.n_players, &b.recipe, targets)
    } else {
        x.clone()
    };
    if v.defs {
        for (_, ids) in unknown_slots(x, p) {
            for id in ids {
                let card = y.zones.object(id).expect("object").card;
                let cur = y.defs[&card].card_def_id.clone();
                let new = loop {
                    let d = if g.flip() {
                        alien(g.range(1, N_ALIEN))
                    } else {
                        synth(g.range(1, N_DEFS))
                    };
                    if d.card_def_id != cur {
                        break d;
                    }
                };
                y.defs.insert(card, new);
                changed = true;
            }
        }
    }
    // Premise: equal in every component except the varied ones.
    assert_eq!(y.game, x.game);
    assert_eq!(y.ids, x.ids);
    assert_eq!(y.permanents, x.permanents);
    assert_eq!(y.memories, x.memories);
    assert_eq!(y.lki, x.lki);
    assert_eq!(y.events, x.events);
    assert_eq!(
        y.knowledge, x.knowledge,
        "premise: knowledge unchanged by the reorder"
    );
    assert_eq!(y.zones.all_object_ids(), x.zones.all_object_ids());
    for id in x.zones.all_object_ids() {
        assert_eq!(y.zones.object(id), x.zones.object(id));
    }
    for z in all_zones(x) {
        if !matches!(z, ZoneId::Library(_)) {
            assert_eq!(y.zones.contents(z), x.zones.contents(z));
        }
    }
    for o in x.zones.players() {
        for viewer in x.zones.players() {
            assert_eq!(
                y.knowledge.position_known(&y.zones, viewer, o),
                x.knowledge.position_known(&x.zones, viewer, o)
            );
        }
    }
    let unknown: BTreeSet<_> = unknown_slots(x, p)
        .into_values()
        .flatten()
        .map(|id| x.zones.object(id).expect("o").card)
        .collect();
    for (card, d) in &x.defs {
        if !unknown.contains(card) {
            assert_eq!(
                y.defs.get(card),
                Some(d),
                "identified definitions unchanged"
            );
        }
    }
    (y, changed)
}

type ForkFn = fn(&ForkComponents, &ForkRequest, &ForkContext) -> Result<ForkComponents, ForkError>;

/// The real fork.
fn real(
    c: &ForkComponents,
    r: &ForkRequest,
    ctx: &ForkContext,
) -> Result<ForkComponents, ForkError> {
    fork_components(c, r, ctx)
}

/// MUTATION: a deliberately leaky fork that copies the parent's true definitions back into the
/// result (what a fork that forgot to resample would do).
fn leaky(
    c: &ForkComponents,
    r: &ForkRequest,
    ctx: &ForkContext,
) -> Result<ForkComponents, ForkError> {
    let mut f = fork_components(c, r, ctx)?;
    for (card, d) in &c.defs {
        f.defs.insert(*card, d.clone());
    }
    Ok(f)
}

/// The noninterference checker: forks of X and Y are equal (all components) or the same error.
fn ni_holds(
    f: ForkFn,
    x: &ForkComponents,
    y: &ForkComponents,
    r: &ForkRequest,
    ctx: &ForkContext,
) -> bool {
    f(x, r, ctx) == f(y, r, ctx)
}

#[derive(Default)]
struct Tally {
    pairs: u64,
    ok: u64,
    detected: u64,
    leak_candidates: u64,
    errors: Vec<String>,
}

fn run(seeds: std::ops::RangeInclusive<u64>, t: &mut Tally) {
    let mut feats = Features::default();
    for seed in seeds {
        let b = random_world(seed, None, &mut feats);
        let x = b.finish();
        let mut g = Gen::new(seed ^ 0xA11C_E000);
        for p in x.zones.players() {
            for mode in MODES {
                let ctx = consistent_ctx(&x, mode, &mut g);
                let r = req(p, g.next_u64());
                for v in VARIANTS {
                    let (y, changed) = partner(&b, p, v, &mut g);
                    let fx = fork_components(&x, &r, &ctx);
                    let fy = fork_components(&y, &r, &ctx);
                    assert_eq!(
                        fx, fy,
                        "seed {seed} P {p:?} {mode:?} {v:?}: S7 noninterference"
                    );
                    assert!(ni_holds(real, &x, &y, &r, &ctx));
                    t.pairs += 1;
                    match &fx {
                        Ok(_) => t.ok += 1,
                        Err(e) => {
                            if t.errors.len() < 5 {
                                t.errors
                                    .push(format!("seed {seed} P {p:?} {mode:?} {v:?}: {e:?}"));
                            }
                        }
                    }
                    if v.defs && changed && fx.is_ok() {
                        t.leak_candidates += 1;
                        if !ni_holds(leaky, &x, &y, &r, &ctx) {
                            t.detected += 1;
                        }
                    }
                }
            }
        }
    }
}

fn verdict(t: &Tally) {
    assert!(t.pairs > 0);
    assert!(t.leak_candidates > 0);
    assert_eq!(
        t.detected, t.leak_candidates,
        "MUTATION CHECK: the checker detects the leaky fork in every candidate pair"
    );
    assert_eq!(
        t.ok, t.pairs,
        "consistent contexts always fork (S5: no listed error condition holds); first errors: {:#?}",
        t.errors
    );
}

/// REQ-API-004, REQ-CORE-004: S7/S8 noninterference over random worlds 1001-1050, every P,
/// both list modes, three variants; mutation check included.
#[test]
fn req_api_004_noninterference_worlds_1001_1050() {
    let mut t = Tally::default();
    run(1001..=1050, &mut t);
    verdict(&t);
}

/// REQ-API-004, REQ-CORE-004: noninterference, worlds 1051-1100.
#[test]
fn req_api_004_noninterference_worlds_1051_1100() {
    let mut t = Tally::default();
    run(1051..=1100, &mut t);
    verdict(&t);
}

/// REQ-API-004, REQ-CORE-004: noninterference, worlds 1101-1150.
#[test]
fn req_api_004_noninterference_worlds_1101_1150() {
    let mut t = Tally::default();
    run(1101..=1150, &mut t);
    verdict(&t);
}

/// REQ-API-004, REQ-CORE-004: noninterference, worlds 1151-1200.
#[test]
fn req_api_004_noninterference_worlds_1151_1200() {
    let mut t = Tally::default();
    run(1151..=1200, &mut t);
    verdict(&t);
}

/// REQ-API-004 (S7 mutation): the leaky fork is detected on a hand-built pair, proving the
/// checker can see a leak of a hidden hand card's true definition.
#[test]
fn req_api_004_noninterference_mutation_check_detects_leak() {
    let mut b = Builder::new(8, 2);
    b.hand_card(1, P1);
    let h = b.hand_card(2, P2);
    b.hand_card(3, P2);
    let x = b.finish();
    let mut y = x.clone();
    let card = y.zones.object(h).expect("o").card;
    y.defs.insert(card, alien(1));
    let ctx = consistent_ctx(&x, Mode::Open, &mut Gen::new(1));
    let r = req(P1, 3);
    assert!(
        ni_holds(real, &x, &y, &r, &ctx),
        "the real fork does not leak"
    );
    assert!(
        !ni_holds(leaky, &x, &y, &r, &ctx),
        "the leaky fork is detected"
    );
}

/// REQ-API-004 (S7): a closed-list opponent's sampled identities come only from the prior: a
/// true identity absent from the prior never appears among the opponent's unknown slots.
#[test]
fn req_api_004_closed_list_truth_absent_from_prior_never_sampled() {
    let mut b = Builder::new(21, 2);
    for d in [1, 2] {
        b.lib(d, P1);
    }
    b.hand_card(3, P1);
    let opp: Vec<ObjectId> = [5, 5, 6].iter().map(|&d| b.hand_card(d, P2)).collect();
    for d in [6, 5] {
        b.lib(d, P2);
    }
    b.bf(7, P2, P2, true);
    let x = b.finish();
    let mut ctx = consistent_ctx(&x, Mode::Closed, &mut Gen::new(1));
    ctx.prior.lists.insert(P2, list(&[(1, 3), (2, 3)]));
    let slots = unknown_slots(&x, P1)[&P2].clone();
    assert_eq!(slots.len(), 6);
    let mut seen = BTreeSet::new();
    for salt in 0..60u64 {
        let f = fork(&x, P1, salt, &ctx);
        for &id in &slots {
            let d = def_id_of(&f, id);
            assert!(
                d == def_id(1) || d == def_id(2),
                "salt {salt}: {id:?} got {d}"
            );
            seen.insert(d);
        }
        for &id in &opp {
            assert_ne!(def_id_of(&f, id), def_id(5));
        }
        assert!(check_fork(&x, &f, P1, &ctx).is_empty());
    }
    assert_eq!(seen.len(), 2);
}

/// REQ-API-004 (S5, S7): with open lists the unknown pool is the deck list minus the cards P
/// identifies: a public graveyard card and a revealed hand card shrink it, and since the pool
/// size equals the number of unknown slots, the fork's unknown multiset equals it exactly.
#[test]
fn req_api_004_open_list_pool_is_list_minus_identified() {
    let mut b = Builder::new(22, 2);
    b.hand_card(4, P1);
    b.gy(1, P2, false);
    let rev = b.hand_card(2, P2);
    let hidden: Vec<ObjectId> = [2, 3, 1].iter().map(|&d| b.hand_card(d, P2)).collect();
    b.add_known(rev, P1);
    let x = b.finish();
    let mut ctx = consistent_ctx(&x, Mode::Open, &mut Gen::new(1));
    ctx.deck_lists.insert(P2, list(&[(1, 2), (2, 2), (3, 1)]));
    let expect = list(&[(1, 1), (2, 1), (3, 1)]);
    for salt in 0..40u64 {
        let f = fork(&x, P1, salt, &ctx);
        assert_eq!(multiset(&f, &hidden), expect, "salt {salt}");
        assert_eq!(def_id_of(&f, rev), def_id(2));
    }
}
