// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Spec tests for the Room unlock mechanics of `fineprint_core::layouts::actions`
//! (REQ-OBJ-002). Black-box: written from the work-item brief only; every card is synthetic (R5).
//!
//! The unlock special action (CR 116.2m, 709.5e), lock and unlock effects (CR 709.5f, 709.5g),
//! the "unlock" and "fully unlock" triggers (CR 709.5h, 709.5i) and entering with the cast half
//! unlocked (CR 709.5d). F5: each half of a Room with both halves locked and both unlock costs
//! payable is separately offered and unlockable.

#[path = "spec_layouts_composite_support.rs"]
mod composite;

use composite::support::{cost, strings};
use composite::{
    bad_type, meld_a, room_costless_right, room_def, room_left, room_right, room_sample,
};
use fineprint_core::layouts::actions::{
    DoorChange, UNLOCK_LEFT, UNLOCK_RIGHT, UnlockError, UnlockTiming, UnlockTrigger, can_unlock,
    entry_unlock_triggers, lock_half, parse_unlock_kind, unlock_cost, unlock_half, unlock_kind,
    unlock_triggers, unlockable_halves,
};
use fineprint_core::layouts::{LayoutError, RoomDoors};
use fineprint_core::objects::SplitHalf::{self, Left, Right};
use fineprint_core::zones::ZoneKind;
use fineprint_dsl::card::{CardFaceDSL, LayoutBehavior};

/// Every precondition of the unlock special action holds (CR 116.2m, 709.5e).
const LEGAL: UnlockTiming = UnlockTiming {
    has_priority: true,
    stack_empty: true,
    main_phase: true,
    own_turn: true,
    controls_permanent: true,
};

const HALVES: [SplitHalf; 2] = [Left, Right];

fn doors(left: bool, right: bool) -> RoomDoors {
    RoomDoors {
        left_unlocked: left,
        right_unlocked: right,
    }
}

fn change(half: SplitHalf, doors: RoomDoors, changed: bool, fully_unlocked: bool) -> DoorChange {
    DoorChange {
        half,
        doors,
        changed,
        fully_unlocked,
    }
}

fn other(half: SplitHalf) -> SplitHalf {
    match half {
        Left => Right,
        Right => Left,
    }
}

/// A fixed-seed SplitMix64 generator (R3: no ambient randomness).
struct Gen(u64);

impl Gen {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn coin(&mut self) -> bool {
        self.next() & 1 == 1
    }

    fn below(&mut self, n: usize) -> usize {
        usize::try_from(self.next() % u64::try_from(n).expect("fits")).expect("fits")
    }
}

/// The brief's check order for `can_unlock` (CR 709.5e, 116.2m): the reference oracle.
fn expected_unlock(
    d: RoomDoors,
    half: SplitHalf,
    zone: ZoneKind,
    t: UnlockTiming,
) -> Result<(), UnlockError> {
    if zone != ZoneKind::Battlefield {
        return Err(UnlockError::NotOnBattlefield);
    }
    if d.is_unlocked(half) {
        return Err(UnlockError::NotLocked);
    }
    if !t.controls_permanent {
        return Err(UnlockError::NotController);
    }
    if !t.has_priority {
        return Err(UnlockError::NoPriority);
    }
    if !t.stack_empty {
        return Err(UnlockError::StackNotEmpty);
    }
    if !t.main_phase {
        return Err(UnlockError::NotMainPhase);
    }
    if !t.own_turn {
        return Err(UnlockError::NotOwnTurn);
    }
    Ok(())
}

fn all_timings() -> Vec<UnlockTiming> {
    let mut out = Vec::new();
    for bits in 0u8..32 {
        out.push(UnlockTiming {
            has_priority: bits & 1 != 0,
            stack_empty: bits & 2 != 0,
            main_phase: bits & 4 != 0,
            own_turn: bits & 8 != 0,
            controls_permanent: bits & 16 != 0,
        });
    }
    out
}

fn all_doors() -> [RoomDoors; 4] {
    [
        doors(false, false),
        doors(true, false),
        doors(false, true),
        doors(true, true),
    ]
}

// ---------------------------------------------------------------------------------------------
// F5: each half separately offered and unlockable
// ---------------------------------------------------------------------------------------------

/// REQ-OBJ-002 (F5): both halves locked, both payable, legal timing: both halves are offered,
/// Left before Right, and each can be unlocked (CR 116.2m, 709.5e).
#[test]
fn req_obj_002_f5_both_locked_halves_are_offered() {
    // CR 709.5e: pay the mana cost of a locked half.
    let offered = unlockable_halves(
        RoomDoors::LOCKED,
        ZoneKind::Battlefield,
        LEGAL,
        [true, true],
    );
    assert_eq!(offered, vec![Left, Right]);
    for half in HALVES {
        assert_eq!(
            can_unlock(RoomDoors::LOCKED, half, ZoneKind::Battlefield, LEGAL),
            Ok(())
        );
    }
}

/// REQ-OBJ-002 (F5): unlocking one half leaves only that half unlocked; unlocking the other
/// afterwards fully unlocks the Room, and FullyUnlocked triggers only on the second unlock. Both
/// orders (CR 709.5c, 709.5e, 709.5f, 709.5h, 709.5i).
#[test]
fn req_obj_002_f5_each_half_unlocks_in_both_orders() {
    for first in HALVES {
        let second = other(first);
        // CR 709.5f: give the permanent the appropriate unlocked designation.
        let c1 = unlock_half(RoomDoors::LOCKED, first);
        let only_first = RoomDoors::LOCKED.with_unlocked(first, true);
        assert_eq!(c1, change(first, only_first, true, false), "{first:?}");
        assert!(c1.doors.is_unlocked(first));
        assert!(!c1.doors.is_unlocked(second));
        // CR 709.5h: an "unlock" trigger for that half; the other half is still locked.
        assert_eq!(unlock_triggers(&c1), vec![UnlockTrigger::Unlocked(first)]);
        // Only the still-locked half is offered next (CR 709.5e).
        assert_eq!(
            unlockable_halves(c1.doors, ZoneKind::Battlefield, LEGAL, [true, true]),
            vec![second]
        );
        let c2 = unlock_half(c1.doors, second);
        assert_eq!(
            c2,
            change(second, doors(true, true), true, true),
            "{first:?}"
        );
        // CR 709.5i: has one designation and gets the other.
        assert_eq!(
            unlock_triggers(&c2),
            vec![
                UnlockTrigger::Unlocked(second),
                UnlockTrigger::FullyUnlocked
            ]
        );
        assert!(unlockable_halves(c2.doors, ZoneKind::Battlefield, LEGAL, [true, true]).is_empty());
    }
}

/// REQ-OBJ-002: an unlocked half is not offered; unlocking it again changes nothing and
/// triggers nothing (inference from CR 709.5f: no locked half to choose; DECISIONS.md).
#[test]
fn req_obj_002_unlocked_half_not_offered_and_reunlock_is_noop() {
    for half in HALVES {
        let d = RoomDoors::LOCKED.with_unlocked(half, true);
        // CR 709.5e: only a locked half has an unlock cost to pay.
        assert_eq!(
            unlockable_halves(d, ZoneKind::Battlefield, LEGAL, [true, true]),
            vec![other(half)]
        );
        assert_eq!(
            can_unlock(d, half, ZoneKind::Battlefield, LEGAL),
            Err(UnlockError::NotLocked)
        );
        let c = unlock_half(d, half);
        assert_eq!(c, change(half, d, false, false));
        assert!(unlock_triggers(&c).is_empty());
    }
    // Fully unlocked: re-unlocking either half is a no-op without FullyUnlocked.
    let full = doors(true, true);
    for half in HALVES {
        let c = unlock_half(full, half);
        assert_eq!(c, change(half, full, false, false));
        assert!(unlock_triggers(&c).is_empty());
    }
}

/// REQ-OBJ-002: an unpayable locked half is not offered (CR 709.5e: the player pays the unlock
/// cost).
#[test]
fn req_obj_002_unpayable_half_not_offered() {
    let bf = ZoneKind::Battlefield;
    let locked = RoomDoors::LOCKED;
    assert_eq!(
        unlockable_halves(locked, bf, LEGAL, [true, false]),
        vec![Left]
    );
    assert_eq!(
        unlockable_halves(locked, bf, LEGAL, [false, true]),
        vec![Right]
    );
    assert!(unlockable_halves(locked, bf, LEGAL, [false, false]).is_empty());
    // An unpayable locked half next to an unlocked one: nothing offered.
    assert!(unlockable_halves(doors(true, false), bf, LEGAL, [true, false]).is_empty());
    assert!(unlockable_halves(doors(false, true), bf, LEGAL, [false, true]).is_empty());
}

// ---------------------------------------------------------------------------------------------
// can_unlock: every error and its order
// ---------------------------------------------------------------------------------------------

/// REQ-OBJ-002: each single fault yields its own error (CR 116.2m, 709.5e: a locked half of a
/// permanent the player controls, with priority, the stack empty, in a main phase of their turn).
#[test]
fn req_obj_002_unlock_each_error() {
    let bf = ZoneKind::Battlefield;
    let l = RoomDoors::LOCKED;
    assert_eq!(
        can_unlock(l, Left, ZoneKind::Hand, LEGAL),
        Err(UnlockError::NotOnBattlefield)
    );
    assert_eq!(
        can_unlock(doors(true, false), Left, bf, LEGAL),
        Err(UnlockError::NotLocked)
    );
    let t = |f: fn(&mut UnlockTiming)| {
        let mut t = LEGAL;
        f(&mut t);
        t
    };
    assert_eq!(
        can_unlock(l, Left, bf, t(|t| t.controls_permanent = false)),
        Err(UnlockError::NotController)
    );
    assert_eq!(
        can_unlock(l, Right, bf, t(|t| t.has_priority = false)),
        Err(UnlockError::NoPriority)
    );
    assert_eq!(
        can_unlock(l, Left, bf, t(|t| t.stack_empty = false)),
        Err(UnlockError::StackNotEmpty)
    );
    assert_eq!(
        can_unlock(l, Right, bf, t(|t| t.main_phase = false)),
        Err(UnlockError::NotMainPhase)
    );
    assert_eq!(
        can_unlock(l, Left, bf, t(|t| t.own_turn = false)),
        Err(UnlockError::NotOwnTurn)
    );
}

/// REQ-OBJ-002: two simultaneous faults, one case per adjacent pair of the stated order, report
/// the earlier one (CR 709.5e, 116.2m).
#[test]
fn req_obj_002_unlock_error_order_adjacent_pairs() {
    let bf = ZoneKind::Battlefield;
    let l = RoomDoors::LOCKED;
    // NotOnBattlefield before NotLocked.
    assert_eq!(
        can_unlock(doors(true, false), Left, ZoneKind::Graveyard, LEGAL),
        Err(UnlockError::NotOnBattlefield)
    );
    // NotLocked before NotController.
    let t = UnlockTiming {
        controls_permanent: false,
        ..LEGAL
    };
    assert_eq!(
        can_unlock(doors(false, true), Right, bf, t),
        Err(UnlockError::NotLocked)
    );
    // NotController before NoPriority.
    let t = UnlockTiming {
        controls_permanent: false,
        has_priority: false,
        ..LEGAL
    };
    assert_eq!(can_unlock(l, Left, bf, t), Err(UnlockError::NotController));
    // NoPriority before StackNotEmpty.
    let t = UnlockTiming {
        has_priority: false,
        stack_empty: false,
        ..LEGAL
    };
    assert_eq!(can_unlock(l, Left, bf, t), Err(UnlockError::NoPriority));
    // StackNotEmpty before NotMainPhase.
    let t = UnlockTiming {
        stack_empty: false,
        main_phase: false,
        ..LEGAL
    };
    assert_eq!(can_unlock(l, Right, bf, t), Err(UnlockError::StackNotEmpty));
    // NotMainPhase before NotOwnTurn.
    let t = UnlockTiming {
        main_phase: false,
        own_turn: false,
        ..LEGAL
    };
    assert_eq!(can_unlock(l, Left, bf, t), Err(UnlockError::NotMainPhase));
    // Every fault at once: the first in the order.
    let none = UnlockTiming {
        has_priority: false,
        stack_empty: false,
        main_phase: false,
        own_turn: false,
        controls_permanent: false,
    };
    assert_eq!(
        can_unlock(doors(true, true), Left, ZoneKind::Exile, none),
        Err(UnlockError::NotOnBattlefield)
    );
}

/// REQ-OBJ-002: exhaustively over every zone, doors, half and timing, `can_unlock` returns the
/// first failing check in the stated order (CR 709.5e, 116.2m).
#[test]
fn req_obj_002_unlock_exhaustive_order() {
    for zone in ZoneKind::ALL {
        for d in all_doors() {
            for half in HALVES {
                for t in all_timings() {
                    assert_eq!(
                        can_unlock(d, half, zone, t),
                        expected_unlock(d, half, zone, t),
                        "{zone:?} {d:?} {half:?} {t:?}"
                    );
                }
            }
        }
    }
}

/// REQ-OBJ-002: off the battlefield nothing can be unlocked and nothing is offered
/// (CR 709.5c: the unlocked designations are a permanent's on the battlefield).
#[test]
fn req_obj_002_unlock_non_battlefield_zones_refused() {
    for zone in ZoneKind::ALL {
        if zone == ZoneKind::Battlefield {
            continue;
        }
        for half in HALVES {
            assert_eq!(
                can_unlock(RoomDoors::LOCKED, half, zone, LEGAL),
                Err(UnlockError::NotOnBattlefield),
                "{zone:?}"
            );
        }
        assert!(
            unlockable_halves(RoomDoors::LOCKED, zone, LEGAL, [true, true]).is_empty(),
            "{zone:?}"
        );
    }
}

// ---------------------------------------------------------------------------------------------
// registry kinds
// ---------------------------------------------------------------------------------------------

/// REQ-OBJ-002 (F5): the per-half special-action kinds and their exact inverse
/// (CR 116.2m).
#[test]
fn req_obj_002_unlock_kind_round_trip() {
    assert_eq!(UNLOCK_LEFT, "UNLOCK_LEFT");
    assert_eq!(UNLOCK_RIGHT, "UNLOCK_RIGHT");
    assert_eq!(unlock_kind(Left), UNLOCK_LEFT);
    assert_eq!(unlock_kind(Right), UNLOCK_RIGHT);
    assert_ne!(unlock_kind(Left), unlock_kind(Right));
    for half in HALVES {
        assert_eq!(parse_unlock_kind(unlock_kind(half)), Some(half));
    }
    for s in [
        "UNLOCK",
        "",
        "unlock_left",
        "Unlock_Right",
        "UNLOCK_LEFT ",
        " UNLOCK_RIGHT",
        "UNLOCK_BOTH",
        "UNLOCK_LEFTX",
        "LEFT",
        "RIGHT",
    ] {
        assert_eq!(parse_unlock_kind(s), None, "{s:?}");
    }
}

// ---------------------------------------------------------------------------------------------
// unlock costs
// ---------------------------------------------------------------------------------------------

/// REQ-OBJ-002: the unlock cost of each half is that half's own mana cost (CR 709.5e).
#[test]
fn req_obj_002_unlock_cost_per_half() {
    let room = room_sample();
    assert_eq!(unlock_cost(&room, Left), Ok(Some(cost("{1}{W}"))));
    assert_eq!(unlock_cost(&room, Right), Ok(Some(cost("{3}{U}{U}"))));
    assert_ne!(unlock_cost(&room, Left), unlock_cost(&room, Right));
    // A half printed without a mana cost has none.
    let costless = room_costless_right();
    assert_eq!(unlock_cost(&costless, Right), Ok(None));
    assert_eq!(unlock_cost(&costless, Left), Ok(Some(cost("{1}{W}"))));
    // Face order in the definition does not matter: faces are found by kind.
    let mut rev = room_sample();
    rev.faces.reverse();
    assert_eq!(unlock_cost(&rev, Left), Ok(Some(cost("{1}{W}"))));
    assert_eq!(unlock_cost(&rev, Right), Ok(Some(cost("{3}{U}{U}"))));
}

/// REQ-OBJ-002: `unlock_cost` fails as the Room selection does: LayoutMismatch, BadFaces, then
/// Object (CR 709.5, 709.5a).
#[test]
fn req_obj_002_unlock_cost_errors() {
    for half in HALVES {
        assert_eq!(
            unlock_cost(&meld_a(), half),
            Err(LayoutError::LayoutMismatch {
                expected: LayoutBehavior::Room,
                found: LayoutBehavior::Meld,
            })
        );
        let mut one_face = room_sample();
        one_face.faces.truncate(1);
        assert_eq!(
            unlock_cost(&one_face, half),
            Err(LayoutError::BadFaces {
                layout: LayoutBehavior::Room
            })
        );
        // CR 709.5a: one shared type line; differing type lines are malformed.
        let mismatched = room_def(
            room_left(),
            CardFaceDSL {
                subtypes: strings(&["Other"]),
                ..room_right()
            },
        );
        assert_eq!(
            unlock_cost(&mismatched, half),
            Err(LayoutError::BadFaces {
                layout: LayoutBehavior::Room
            })
        );
        // Both halves carry the same rejected type line.
        let bad = room_def(bad_type(room_left()), bad_type(room_right()));
        assert!(
            matches!(unlock_cost(&bad, half), Err(LayoutError::Object(_))),
            "{:?}",
            unlock_cost(&bad, half)
        );
    }
}

// ---------------------------------------------------------------------------------------------
// lock, triggers, entering
// ---------------------------------------------------------------------------------------------

/// REQ-OBJ-002: locking a half removes its designation without a trigger; unlocking it again
/// triggers the unlock and, completing both, the full unlock (CR 709.5g, 709.5f, 709.5h,
/// 709.5i).
#[test]
fn req_obj_002_lock_then_unlock() {
    for half in HALVES {
        // CR 709.5g: the permanent loses the appropriate unlocked designation.
        let locked = lock_half(doors(true, true), half);
        let expected = doors(true, true).with_unlocked(half, false);
        assert_eq!(locked, change(half, expected, true, false));
        assert!(
            unlock_triggers(&locked).is_empty(),
            "a lock yields no trigger"
        );
        let again = unlock_half(locked.doors, half);
        assert_eq!(again, change(half, doors(true, true), true, true));
        assert_eq!(
            unlock_triggers(&again),
            vec![UnlockTrigger::Unlocked(half), UnlockTrigger::FullyUnlocked]
        );
        // Locking a half that is already locked is a no-op (inference from CR 709.5g).
        let noop = lock_half(locked.doors, half);
        assert_eq!(noop, change(half, locked.doors, false, false));
        assert!(unlock_triggers(&noop).is_empty());
        // Locking the only unlocked half leaves both locked, no trigger.
        let one = RoomDoors::LOCKED.with_unlocked(half, true);
        let c = lock_half(one, half);
        assert_eq!(c, change(half, RoomDoors::LOCKED, true, false));
        assert!(unlock_triggers(&c).is_empty());
    }
}

/// REQ-OBJ-002: the triggers of a Room entering the battlefield: none, each half, and both
/// with FullyUnlocked (CR 709.5d, 709.5h, 709.5i).
#[test]
fn req_obj_002_entry_unlock_triggers() {
    use UnlockTrigger::{FullyUnlocked, Unlocked};
    // CR 709.5d: neither half cast: no designation, no trigger.
    assert!(entry_unlock_triggers(RoomDoors::on_enter(None)).is_empty());
    assert!(entry_unlock_triggers(RoomDoors::LOCKED).is_empty());
    // CR 709.5h: the designation given while entering triggers.
    assert_eq!(
        entry_unlock_triggers(RoomDoors::on_enter(Some(Left))),
        vec![Unlocked(Left)]
    );
    assert_eq!(
        entry_unlock_triggers(RoomDoors::on_enter(Some(Right))),
        vec![Unlocked(Right)]
    );
    // CR 709.5i: neither designation and gains both.
    assert_eq!(
        entry_unlock_triggers(doors(true, true)),
        vec![Unlocked(Left), Unlocked(Right), FullyUnlocked]
    );
}

// ---------------------------------------------------------------------------------------------
// properties
// ---------------------------------------------------------------------------------------------

/// REQ-OBJ-002: over a fixed-seed random run, `unlockable_halves` never offers an unlocked or
/// unpayable half, lists halves Left before Right without repeats, and offers exactly the
/// locked, payable halves `can_unlock` accepts (CR 709.5e).
#[test]
fn req_obj_002_unlockable_halves_property() {
    let mut g = Gen(0x0065_F0063);
    for _ in 0..10_000 {
        let d = doors(g.coin(), g.coin());
        let zone = ZoneKind::ALL[g.below(ZoneKind::ALL.len())];
        let t = UnlockTiming {
            has_priority: g.below(4) != 0,
            stack_empty: g.below(4) != 0,
            main_phase: g.below(4) != 0,
            own_turn: g.below(4) != 0,
            controls_permanent: g.below(4) != 0,
        };
        let payable = [g.coin(), g.coin()];
        let got = unlockable_halves(d, zone, t, payable);
        let mut expected = Vec::new();
        for (i, half) in HALVES.into_iter().enumerate() {
            if !d.is_unlocked(half) && payable[i] && can_unlock(d, half, zone, t).is_ok() {
                expected.push(half);
            }
        }
        assert_eq!(got, expected, "{d:?} {zone:?} {t:?} {payable:?}");
        for (i, half) in HALVES.into_iter().enumerate() {
            if got.contains(&half) {
                assert!(!d.is_unlocked(half));
                assert!(payable[i]);
            }
        }
        assert!(got.len() <= 2);
        if got.len() == 2 {
            assert_eq!(got, vec![Left, Right]);
        }
    }
}

/// REQ-OBJ-002: over every doors state and half, lock and unlock change only that half,
/// `changed` says whether it changed, and `fully_unlocked` is true exactly for an unlock that
/// completes both halves (CR 709.5f, 709.5g, 709.5i).
#[test]
fn req_obj_002_lock_unlock_invariants() {
    for d in all_doors() {
        for half in HALVES {
            let u = unlock_half(d, half);
            assert_eq!(u.half, half);
            assert!(u.doors.is_unlocked(half));
            assert_eq!(u.doors.is_unlocked(other(half)), d.is_unlocked(other(half)));
            assert_eq!(u.changed, !d.is_unlocked(half));
            assert_eq!(
                u.fully_unlocked,
                u.changed && u.doors.is_unlocked(Left) && u.doors.is_unlocked(Right)
            );
            let k = lock_half(d, half);
            assert_eq!(k.half, half);
            assert!(!k.doors.is_unlocked(half));
            assert_eq!(k.doors.is_unlocked(other(half)), d.is_unlocked(other(half)));
            assert_eq!(k.changed, d.is_unlocked(half));
            assert!(!k.fully_unlocked);
            assert!(unlock_triggers(&k).is_empty());
            let trig = unlock_triggers(&u);
            if u.changed {
                assert_eq!(trig.first(), Some(&UnlockTrigger::Unlocked(half)));
                assert_eq!(
                    trig.contains(&UnlockTrigger::FullyUnlocked),
                    u.fully_unlocked
                );
            } else {
                assert!(trig.is_empty());
            }
        }
    }
}

/// REQ-OBJ-002 (R12): `parse_unlock_kind` on arbitrary strings never panics and accepts only
/// the two exact kinds (CR 116.2m).
#[test]
fn req_obj_002_parse_unlock_kind_random_strings() {
    let mut g = Gen(0xF5_0065);
    let alphabet: Vec<char> = "UNLOCK_LEFTRIGHTunlock _\u{0}\u{FFFD}é".chars().collect();
    for i in 0..20_000 {
        let s: String = if i % 2 == 0 {
            let len = g.below(40);
            let bytes: Vec<u8> = (0..len).map(|_| (g.next() & 0xFF) as u8).collect();
            String::from_utf8_lossy(&bytes).into_owned()
        } else {
            let len = g.below(16);
            (0..len)
                .map(|_| alphabet[g.below(alphabet.len())])
                .collect()
        };
        let parsed = parse_unlock_kind(&s);
        match parsed {
            Some(Left) => assert_eq!(s, UNLOCK_LEFT),
            Some(Right) => assert_eq!(s, UNLOCK_RIGHT),
            None => assert!(s != UNLOCK_LEFT && s != UNLOCK_RIGHT, "{s:?}"),
        }
    }
}

/// REQ-OBJ-002 (R3): identical inputs give identical outputs (CR 709.5e, 709.5f).
#[test]
fn req_obj_002_unlock_determinism() {
    for d in all_doors() {
        for half in HALVES {
            assert_eq!(unlock_half(d, half), unlock_half(d, half));
            assert_eq!(lock_half(d, half), lock_half(d, half));
            let c = unlock_half(d, half);
            assert_eq!(unlock_triggers(&c), unlock_triggers(&c));
        }
        assert_eq!(
            unlockable_halves(d, ZoneKind::Battlefield, LEGAL, [true, true]),
            unlockable_halves(d, ZoneKind::Battlefield, LEGAL, [true, true])
        );
        assert_eq!(entry_unlock_triggers(d), entry_unlock_triggers(d));
    }
    let room = room_sample();
    assert_eq!(unlock_cost(&room, Left), unlock_cost(&room, Left));
}
