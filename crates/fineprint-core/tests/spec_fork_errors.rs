// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Errors of the determinized fork (REQ-API-004). Black-box, from the FP-083 brief only
//! (deliverable 7; S2, S5). Every reachable `ForkError` variant, exact payloads, `Display`, the
//! parent unchanged on every error, no list needed for an owner without unknown slots, and the
//! plain fork never failing.

#[path = "spec_fork_support.rs"]
mod support;

use support::*;

/// P1: own library of 2 unknown cards (defs 1, 2) and a hand card (def 3). P2: 3 hand cards
/// (defs 4, 4, 5), a public graveyard card (def 4), a library card (def 6).
fn world() -> ForkComponents {
    let mut b = Builder::new(51, 2);
    b.lib(1, P1);
    b.lib(2, P1);
    b.hand_card(3, P1);
    for d in [4, 4, 5] {
        b.hand_card(d, P2);
    }
    b.gy(4, P2, false);
    b.lib(6, P2);
    b.finish()
}

fn expect_err(c: &ForkComponents, r: &ForkRequest, ctx: &ForkContext, want: &ForkError) {
    let before = c.clone();
    let got = fork_components(c, r, ctx);
    assert_eq!(got.as_ref().err(), Some(want), "got {got:?}");
    assert!(!want.to_string().is_empty(), "Display is non-empty");
    let _: &dyn std::error::Error = want;
    assert_eq!(*c, before, "the parent is unchanged on error");
}

/// REQ-API-004 (S2): `determinize_for` naming a player not in the parent is `UnknownPlayer`.
#[test]
fn req_api_004_error_unknown_player() {
    let c = world();
    let ctx = consistent_ctx(&c, Mode::Open, &mut Gen::new(1));
    for n in [0u64, 3, 99, u64::MAX] {
        let p = pid(n);
        expect_err(&c, &req(p, 1), &ctx, &ForkError::UnknownPlayer(p));
    }
}

/// REQ-API-004 (S5): an exact list that is needed but missing is `MissingDeckList(owner)`: an
/// opponent with open lists, and P's own list in either mode.
#[test]
fn req_api_004_error_missing_deck_list() {
    let c = world();
    let mut ctx = consistent_ctx(&c, Mode::Open, &mut Gen::new(1));
    ctx.deck_lists.remove(&P2);
    expect_err(&c, &req(P1, 1), &ctx, &ForkError::MissingDeckList(P2));
    for mode in MODES {
        let mut ctx = consistent_ctx(&c, mode, &mut Gen::new(1));
        ctx.deck_lists.remove(&P1);
        expect_err(&c, &req(P1, 1), &ctx, &ForkError::MissingDeckList(P1));
    }
}

/// REQ-API-004 (S5): closed lists without a prior for an opponent with unknown slots is
/// `MissingPrior(owner)`.
#[test]
fn req_api_004_error_missing_prior() {
    let c = world();
    let mut ctx = consistent_ctx(&c, Mode::Closed, &mut Gen::new(1));
    ctx.prior.lists.remove(&P2);
    expect_err(&c, &req(P1, 1), &ctx, &ForkError::MissingPrior(P2));
}

/// REQ-API-004 (S5): a cardDefId of a consulted list absent from the catalog is
/// `UnknownCardDef(id)` (exact list, prior, and P's own list).
#[test]
fn req_api_004_error_unknown_card_def() {
    let c = world();
    let ghost = alien_id(3);
    let mut ctx = consistent_ctx(&c, Mode::Open, &mut Gen::new(1));
    ctx.deck_lists
        .get_mut(&P2)
        .expect("list")
        .insert(ghost.clone(), 2);
    expect_err(
        &c,
        &req(P1, 1),
        &ctx,
        &ForkError::UnknownCardDef(ghost.clone()),
    );
    let mut ctx = consistent_ctx(&c, Mode::Closed, &mut Gen::new(1));
    ctx.prior
        .lists
        .get_mut(&P2)
        .expect("prior")
        .insert(ghost.clone(), 1);
    expect_err(
        &c,
        &req(P1, 1),
        &ctx,
        &ForkError::UnknownCardDef(ghost.clone()),
    );
    let mut ctx = consistent_ctx(&c, Mode::Closed, &mut Gen::new(1));
    ctx.catalog.remove(&def_id(1));
    expect_err(&c, &req(P1, 1), &ctx, &ForkError::UnknownCardDef(def_id(1)));
}

/// REQ-API-004 (S5): an exact list with fewer copies of a def than P identifies is
/// `DeckListMismatch(owner)` (opponent with open lists; P's own list).
#[test]
fn req_api_004_error_deck_list_mismatch() {
    let c = world();
    let mut ctx = consistent_ctx(&c, Mode::Open, &mut Gen::new(1));
    // P1 identifies one def-4 card of P2 (the public graveyard card).
    ctx.deck_lists.insert(P2, list(&[(5, 4), (6, 4)]));
    expect_err(&c, &req(P1, 1), &ctx, &ForkError::DeckListMismatch(P2));
    let mut ctx = consistent_ctx(&c, Mode::Closed, &mut Gen::new(1));
    // P1 identifies its own def-3 hand card.
    ctx.deck_lists.insert(P1, list(&[(1, 3), (2, 3)]));
    expect_err(&c, &req(P1, 1), &ctx, &ForkError::DeckListMismatch(P1));
}

/// REQ-API-004 (S5): a pool smaller than the unknown slots is `PoolTooSmall` with exact numbers.
#[test]
fn req_api_004_error_pool_too_small_exact_numbers() {
    let c = world();
    // P2 has 4 unknown slots for P1 (3 hand cards, 1 library card).
    let mut ctx = consistent_ctx(&c, Mode::Open, &mut Gen::new(1));
    ctx.deck_lists.insert(P2, list(&[(4, 2), (5, 1)])); // 3 - 1 identified = 2
    expect_err(
        &c,
        &req(P1, 1),
        &ctx,
        &ForkError::PoolTooSmall {
            owner: P2,
            needed: 4,
            available: 2,
        },
    );
    let mut ctx = consistent_ctx(&c, Mode::Closed, &mut Gen::new(1));
    ctx.prior.lists.insert(P2, list(&[(4, 1), (7, 2)])); // clamped: 0 + 2
    expect_err(
        &c,
        &req(P1, 1),
        &ctx,
        &ForkError::PoolTooSmall {
            owner: P2,
            needed: 4,
            available: 2,
        },
    );
    let mut ctx = consistent_ctx(&c, Mode::Closed, &mut Gen::new(1));
    ctx.deck_lists.insert(P1, list(&[(1, 1), (3, 1)])); // own: 2 - 1 identified = 1
    expect_err(
        &c,
        &req(P1, 1),
        &ctx,
        &ForkError::PoolTooSmall {
            owner: P1,
            needed: 2,
            available: 1,
        },
    );
}

/// REQ-API-004 (S5): an owner with no unknown slots needs no list and no prior; a world with
/// nothing unknown forks with an empty context.
#[test]
fn req_api_004_no_list_needed_without_unknown_slots() {
    let mut b = Builder::new(52, 2);
    b.hand_card(1, P1);
    b.bf(2, P2, P2, false);
    b.gy(3, P2, false);
    let c = b.finish();
    for ctx in [
        ForkContext::default(),
        ForkContext {
            deck_lists_open: true,
            ..ForkContext::default()
        },
    ] {
        let f = fork_components(&c, &req(P1, 4), &ctx).expect("no list needed");
        assert!(check_fork(&c, &f, P1, &ctx).is_empty());
    }
    // P2 has unknown slots, P1 none: only P2's list is needed.
    let mut b = Builder::new(53, 2);
    b.hand_card(1, P1);
    b.hand_card(2, P2);
    let c = b.finish();
    let ctx = ForkContext {
        deck_lists_open: true,
        deck_lists: [(P2, list(&[(2, 1)]))].into_iter().collect(),
        prior: UnknownCardPrior::default(),
        catalog: catalog_map(),
    };
    fork_components(&c, &req(P1, 4), &ctx).expect("P1's list is not consulted");
    let ctx = ForkContext {
        deck_lists_open: false,
        deck_lists: Default::default(),
        prior: UnknownCardPrior {
            lists: [(P2, list(&[(9, 1)]))].into_iter().collect(),
        },
        catalog: catalog_map(),
    };
    fork_components(&c, &req(P1, 4), &ctx).expect("P1's own list is not consulted");
}

/// REQ-API-004 (S1): the plain fork never errors, even with a bogus context and any salt.
#[test]
fn req_api_004_plain_fork_never_errors() {
    let c = world();
    let bogus = ForkContext {
        deck_lists_open: true,
        deck_lists: [(pid(77), list(&[(1, 1)]))].into_iter().collect(),
        prior: UnknownCardPrior {
            lists: [(P2, [(alien_id(1), 9)].into_iter().collect())]
                .into_iter()
                .collect(),
        },
        catalog: Default::default(),
    };
    for salt in [0u64, 1, u64::MAX] {
        let r = ForkRequest {
            determinize_for: None,
            fork_salt: salt,
        };
        assert_eq!(fork_components(&c, &r, &bogus), Ok(c.clone()));
    }
}
