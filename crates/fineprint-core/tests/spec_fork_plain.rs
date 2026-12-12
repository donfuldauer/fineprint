// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The plain fork, `determinize_for = None` (REQ-API-004; REQ-CORE-006). Black-box, from the
//! FP-083 brief only (deliverable 8; S1): the result equals `parent.clone()` exactly (PRNG not
//! reseeded; context and salt ignored), and mutating the result leaves the parent unchanged.

#[path = "spec_fork_support.rs"]
mod support;

use fineprint_core::memory::ChoiceValue;
use fineprint_core::zones::{MoveRequest, ZoneId, ZoneKind};
use support::*;

/// REQ-API-004 (S1): over random worlds, any salt and any context (consistent, empty or
/// bogus), the plain fork equals the parent's clone, PRNG included.
#[test]
fn req_api_004_plain_fork_is_exact_clone() {
    let mut f = Features::default();
    for seed in 400..=460u64 {
        let parent = random_world(seed, None, &mut f).finish();
        let mut g = Gen::new(seed);
        let ctxs = [
            consistent_ctx(&parent, Mode::Open, &mut g),
            consistent_ctx(&parent, Mode::Closed, &mut g),
            ForkContext::default(),
        ];
        for ctx in &ctxs {
            for salt in [0u64, 1, seed, u64::MAX] {
                let r = ForkRequest {
                    determinize_for: None,
                    fork_salt: salt,
                };
                let out = fork_components(&parent, &r, ctx).expect("plain fork");
                assert_eq!(out, parent);
                assert_eq!(out.game.prng().raw(), parent.game.prng().raw());
            }
        }
        let out = fork_components(&parent, &ForkRequest::default(), &ForkContext::default())
            .expect("plain fork");
        assert_eq!(out, parent.clone());
    }
}

/// REQ-API-004, REQ-CORE-006 (S1): mutating the plain fork (moving an object, advancing the
/// PRNG, changing knowledge, memory, permanents and definitions) never changes the parent.
#[test]
fn req_api_004_plain_fork_mutation_independent() {
    let mut f = Features::default();
    let mut b = random_world(500, Some(2), &mut f);
    b.hand_card(1, P1);
    b.bf(2, P2, P2, false);
    let parent = b.finish();
    let snapshot = parent.clone();
    let mut out =
        fork_components(&parent, &ForkRequest::default(), &ForkContext::default()).expect("plain");
    let h = out.zones.contents(ZoneId::Hand(P1))[0];
    let moved = out
        .zones
        .move_object(&mut out.ids, h, MoveRequest::new(ZoneKind::Graveyard))
        .expect("move");
    out.game.prng_mut().next_u64();
    out.knowledge
        .reveal_to_all(&out.zones, moved.new)
        .expect("reveal");
    out.memories.get_mut_or_default(moved.new).set_choice(
        "test.choice",
        ChoiceValue::CardName("test.fork_memo_x".into()),
    );
    let bf = out.zones.contents(ZoneId::Battlefield)[0];
    out.permanents.set_tapped(bf, true).expect("tap");
    let card = out.zones.object(bf).expect("o").card;
    out.defs.insert(card, alien(2));
    assert_ne!(out, parent);
    assert_eq!(
        parent, snapshot,
        "the parent is unchanged by mutating the fork"
    );
    assert_eq!(
        parent.zones.contents(ZoneId::Hand(P1)),
        snapshot.zones.contents(ZoneId::Hand(P1))
    );
    // The same holds for a determinized fork.
    let ctx = consistent_ctx(&parent, Mode::Open, &mut Gen::new(1));
    let mut d = fork(&parent, P1, 7, &ctx);
    d.game.prng_mut().next_u64();
    let h = d.zones.contents(ZoneId::Hand(P1))[0];
    d.zones
        .move_object(&mut d.ids, h, MoveRequest::new(ZoneKind::Exile))
        .expect("move");
    assert_eq!(parent, snapshot);
}
