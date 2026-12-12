// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! THE PRESERVATION PROPERTY TEST (REQ-API-004; REQ-CORE-004): "Everything the player knows is
//! identical in the fork". Black-box, from the FP-083 brief only (deliverable 1; S3, S4, S5,
//! S6, S8).
//!
//! Over 200 deterministic random worlds, for every player P, three salts and both list modes
//! (open lists; closed lists with a prior), `fork_components` with `determinize_for = P` must
//! succeed on a consistent context and keep: the ObjectId set, every record (zone, owner,
//! controller, face-down flag, CardId), the id generator; every non-library zone's order;
//! every library as a permutation with P's position entries in place; `Knowledge::project`
//! for P; P's KnownTo membership; the definition, permanent and memory data of every object P
//! identifies; `project_view` for P (ignoring `state_hash`). Unknown slots take identities from
//! the pool of S5.

#[path = "spec_fork_support.rs"]
mod support;

use fineprint_base::ids::ObjectId;
use fineprint_core::zones::{ZoneId, ZoneKind};
use support::*;

#[derive(Default)]
struct Tally {
    worlds: u64,
    forks: u64,
    known_to_only: u64,
    unknown_slots: u64,
    errors: Vec<String>,
    f: Features,
}

/// Counts objects P identifies only through its stored KnownTo (not an implicit entitlement).
fn count_known_to_only(c: &ForkComponents, p: fineprint_base::ids::PlayerId) -> u64 {
    let mut n = 0;
    for id in c.zones.all_object_ids() {
        let r = *c.zones.object(id).expect("object");
        let public = r.zone.kind().is_public() && !r.face_down;
        let own_hand = r.zone == ZoneId::Hand(p);
        let own_fd = r.face_down
            && matches!(r.zone.kind(), ZoneKind::Battlefield | ZoneKind::Stack)
            && r.controller == p;
        if !public && !own_hand && !own_fd && identifies(c, p, id) {
            n += 1;
        }
    }
    n
}

fn run(seeds: std::ops::RangeInclusive<u64>, t: &mut Tally) {
    for seed in seeds {
        let b = random_world(seed, None, &mut t.f);
        let parent = b.finish();
        let before = parent.clone();
        t.worlds += 1;
        let mut g = Gen::new(seed.wrapping_mul(31).wrapping_add(7));
        for p in parent.zones.players() {
            t.known_to_only += count_known_to_only(&parent, p);
            t.unknown_slots += unknown_slots(&parent, p)
                .values()
                .map(|v| v.len() as u64)
                .sum::<u64>();
            for mode in MODES {
                let ctx = consistent_ctx(&parent, mode, &mut g);
                for salt in SALTS {
                    let out = fork_components(&parent, &req(p, salt), &ctx);
                    let f = match out {
                        Ok(f) => f,
                        Err(e) => {
                            // S5: none of the listed error conditions holds for a consistent
                            // context, so the fork must succeed. Collected, asserted at the end
                            // so the S4 checks still run on every other world.
                            t.errors
                                .push(format!("seed {seed} P {p:?} {mode:?} salt {salt}: {e:?}"));
                            continue;
                        }
                    };
                    let bad = check_fork(&parent, &f, p, &ctx);
                    assert!(
                        bad.is_empty(),
                        "seed {seed} P {p:?} {mode:?} salt {salt}: {bad:#?}"
                    );
                    t.forks += 1;
                }
            }
        }
        assert_eq!(parent, before, "seed {seed}: the parent is only borrowed");
    }
}

fn coverage(t: &Tally) {
    assert!(t.worlds >= 50);
    assert!(
        t.errors.is_empty(),
        "{} of {} forks with a consistent context failed (S5 lists no such error); first: {:#?}",
        t.errors.len(),
        t.forks + t.errors.len() as u64,
        &t.errors[..t.errors.len().min(5)]
    );
    assert!(
        t.known_to_only > 0,
        "some cards identified only via KnownTo"
    );
    assert!(t.unknown_slots > 0);
    let f = t.f;
    for (name, v) in [
        ("revealed_opp_hand", f.revealed_opp_hand),
        ("set_known_library", f.set_known_library),
        ("position_known_own", f.position_known_own),
        ("position_known_opp", f.position_known_opp),
        ("face_down_bf", f.face_down_bf),
        ("face_down_exile", f.face_down_exile),
        ("face_down_gy", f.face_down_gy),
        ("face_down_stack", f.face_down_stack),
        ("grant_look", f.grant_look),
        ("moves", f.moves),
        ("empty_library", f.empty_library),
        ("one_card_library", f.one_card_library),
    ] {
        assert!(v > 0, "feature {name} exercised");
    }
}

/// REQ-API-004, REQ-CORE-004: preservation property, worlds 1-50 (S3, S4, S5, S6, S8).
#[test]
fn req_api_004_preservation_property_worlds_001_050() {
    let mut t = Tally::default();
    run(1..=50, &mut t);
    coverage(&t);
}

/// REQ-API-004, REQ-CORE-004: preservation property, worlds 51-100.
#[test]
fn req_api_004_preservation_property_worlds_051_100() {
    let mut t = Tally::default();
    run(51..=100, &mut t);
    coverage(&t);
}

/// REQ-API-004, REQ-CORE-004: preservation property, worlds 101-150.
#[test]
fn req_api_004_preservation_property_worlds_101_150() {
    let mut t = Tally::default();
    run(101..=150, &mut t);
    coverage(&t);
}

/// REQ-API-004, REQ-CORE-004: preservation property, worlds 151-200.
#[test]
fn req_api_004_preservation_property_worlds_151_200() {
    let mut t = Tally::default();
    run(151..=200, &mut t);
    coverage(&t);
}

/// A hand-built three-player world with every knowledge path the brief names.
fn showcase() -> (Builder, Vec<ObjectId>) {
    let mut b = Builder::new(42, 3);
    // P1's library: top two position-known to P1, one set-known to P1 (positions shuffled away).
    let l1: Vec<ObjectId> = (1..=5).map(|d| b.lib(d, P1)).collect();
    // P2's library: P1 knows the top; P3 knows index 1; a set-known card for P1.
    let l2: Vec<ObjectId> = [5, 6, 7, 8, 6, 5].iter().map(|&d| b.lib(d, P2)).collect();
    // P3's library: unknown to P1 entirely.
    for d in [9, 10, 11, 9] {
        b.lib(d, P3);
    }
    let h1 = b.hand_card(1, P1);
    let h2a = b.hand_card(7, P2);
    let h2b = b.hand_card(8, P2);
    let h2c = b.hand_card(5, P2);
    let h3 = b.hand_card(10, P3);
    let fd_mine = b.bf(2, P1, P1, true);
    let fd_theirs = b.bf(6, P2, P2, true);
    let fd_stolen = b.bf(7, P2, P1, true);
    let fd_ex = b.exile(9, P3, true);
    let fd_ex_seen = b.exile(11, P3, true);
    let fd_gy = b.gy(6, P2, true);
    let pub_gy = b.gy(5, P2, false);
    // Knowledge.
    b.set_pos(P1, P1, l1[2]);
    b.shuffle(P1); // l1[2] is now only set-known to P1.
    b.set_pos(P1, P1, l1[0]);
    b.set_pos(P1, P1, l1[1]);
    b.set_pos(P1, P2, l2[3]);
    b.shuffle(P2); // l2[3] set-known to P1.
    b.set_pos(P1, P2, l2[0]);
    b.set_pos(P3, P2, l2[1]);
    b.add_known(h2a, P1); // revealed to P1 only.
    b.apply(Op::RevealAll(h2b));
    b.apply(Op::GrantLook(fd_ex_seen, P1));
    b.add_known(fd_gy, P1);
    let _ = (h1, h3, fd_mine, fd_theirs, fd_stolen, fd_ex, pub_gy, h2c);
    (
        b,
        vec![
            l1[0], l1[1], l1[2], l2[0], l2[3], h2a, h2b, fd_mine, fd_stolen, fd_ex_seen, fd_gy,
            pub_gy,
        ],
    )
}

/// REQ-API-004, REQ-CORE-004: in a hand-built world with revealed opponent hand cards,
/// set-known library cards, position-known tops for several viewers, face-down permanents
/// controlled and not controlled by P, face-down exile with and without a look, and a face-down
/// graveyard card known via KnownTo, every object P identifies keeps its definition, zone and
/// (outside libraries, or at a known position) its index, over many salts and both modes.
#[test]
fn req_api_004_preservation_showcase_world() {
    let (b, known) = showcase();
    let parent = b.finish();
    let mut g = Gen::new(9);
    for &id in &known {
        assert!(identifies(&parent, P1, id), "premise: P1 identifies {id:?}");
    }
    let slots = unknown_slots(&parent, P1);
    assert!(slots.contains_key(&P2) && slots.contains_key(&P3) && slots.contains_key(&P1));
    for mode in MODES {
        let ctx = consistent_ctx(&parent, mode, &mut g);
        for salt in 0..40u64 {
            let f = fork(&parent, P1, salt, &ctx);
            let bad = check_fork(&parent, &f, P1, &ctx);
            assert!(bad.is_empty(), "{mode:?} salt {salt}: {bad:#?}");
            for &id in &known {
                assert_eq!(
                    def_of(&f, id),
                    def_of(&parent, id),
                    "{id:?} keeps its definition"
                );
                assert_eq!(f.zones.object(id), parent.zones.object(id));
            }
            // The top two of P1's library and the top of P2's library stay put.
            let lp1 = parent.zones.contents(ZoneId::Library(P1));
            let lf1 = f.zones.contents(ZoneId::Library(P1));
            assert_eq!(&lf1[..2], &lp1[..2]);
            let lp2 = parent.zones.contents(ZoneId::Library(P2));
            let lf2 = f.zones.contents(ZoneId::Library(P2));
            assert_eq!(lf2[0], lp2[0]);
        }
    }
}

/// REQ-API-004, REQ-CORE-004: the fork for every OTHER player of the showcase world also keeps
/// everything that player knows (several viewers with position knowledge of the same library).
#[test]
fn req_api_004_preservation_showcase_every_viewer() {
    let (b, _) = showcase();
    let parent = b.finish();
    let mut g = Gen::new(10);
    for p in parent.zones.players() {
        for mode in MODES {
            let ctx = consistent_ctx(&parent, mode, &mut g);
            for salt in [1u64, 2, 3, 0xABCD] {
                let f = fork(&parent, p, salt, &ctx);
                let bad = check_fork(&parent, &f, p, &ctx);
                assert!(bad.is_empty(), "{p:?} {mode:?} salt {salt}: {bad:#?}");
            }
        }
    }
}

/// REQ-API-004, REQ-CORE-004 (S5, S8): a world whose LKI store holds a record of a card that is
/// now an unknown slot for P (a hand card exiled face down; a permanent returned to its owner's
/// hand) still forks with a consistent context: none of the S5 error conditions holds. The
/// result keeps every S4 obligation and is noninterfering with respect to that card's truth.
#[test]
fn req_api_004_lki_of_now_hidden_card_forks() {
    use fineprint_core::zones::MoveRequest;
    let mut b = Builder::new(61, 2);
    b.hand_card(1, P1);
    b.lib(2, P1);
    let h = b.hand_card(5, P2);
    b.hand_card(6, P2);
    let p = b.bf(7, P2, P2, false);
    b.lib(8, P2);
    let mut fd = MoveRequest::new(ZoneKind::Exile);
    fd.face_down = true;
    let ex = b
        .apply(Op::Move {
            id: h,
            req: fd,
            observers: Vec::new(),
        })
        .expect("moved");
    let back = b
        .apply(Op::Move {
            id: p,
            req: MoveRequest::new(ZoneKind::Hand),
            observers: Vec::new(),
        })
        .expect("moved");
    let x = b.finish();
    assert!(!x.lki.is_empty(), "premise: LKI captured");
    assert!(
        !identifies(&x, P1, ex),
        "premise: the exiled card is hidden from P1"
    );
    let back_known = identifies(&x, P1, back);
    for mode in MODES {
        let ctx = consistent_ctx(&x, mode, &mut Gen::new(3));
        for salt in [0u64, 1, 2] {
            let out = fork_components(&x, &req(P1, salt), &ctx);
            let f = out.unwrap_or_else(|e| {
                panic!("{mode:?} salt {salt}: {e:?} (back known: {back_known})")
            });
            let bad = check_fork(&x, &f, P1, &ctx);
            assert!(bad.is_empty(), "{bad:#?}");
            let mut y = x.clone();
            let card = y.zones.object(ex).expect("o").card;
            y.defs.insert(card, alien(4));
            assert_eq!(fork_components(&y, &req(P1, salt), &ctx), Ok(f));
        }
    }
}
