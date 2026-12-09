// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Unit tests of the Room unlock action (REQ-OBJ-002; CR 116.2m, 709.5c-709.5j). Synthetic data
//! only (R5).

use fineprint_dsl::card::{FaceKind, LayoutBehavior};

use super::test_support::{cost, def, face, room};
use super::*;
use crate::actions::{SpecialActionRegistry, SpecialTiming};
use crate::layouts::{LayoutError, RoomDoors};
use crate::objects::SplitHalf;
use crate::zones::ZoneKind;

use SplitHalf::{Left, Right};

const HALVES: [SplitHalf; 2] = [Left, Right];

const DOORS: [RoomDoors; 4] = [
    RoomDoors::LOCKED,
    RoomDoors {
        left_unlocked: true,
        right_unlocked: false,
    },
    RoomDoors {
        left_unlocked: false,
        right_unlocked: true,
    },
    RoomDoors {
        left_unlocked: true,
        right_unlocked: true,
    },
];

const LEGAL: UnlockTiming = UnlockTiming {
    has_priority: true,
    stack_empty: true,
    main_phase: true,
    own_turn: true,
    controls_permanent: true,
};

const BF: ZoneKind = ZoneKind::Battlefield;

fn other(h: SplitHalf) -> SplitHalf {
    match h {
        Left => Right,
        Right => Left,
    }
}

/// Every timing value (32 combinations).
fn timings() -> Vec<UnlockTiming> {
    (0u8..32)
        .map(|b| UnlockTiming {
            has_priority: b & 1 != 0,
            stack_empty: b & 2 != 0,
            main_phase: b & 4 != 0,
            own_turn: b & 8 != 0,
            controls_permanent: b & 16 != 0,
        })
        .collect()
}

// REQ-OBJ-002, CR 116.2m, 709.5e: F5, each half is a separate unlock; both locked and payable
// at a legal time offers both, left first.
#[test]
fn req_obj_002_unlockable_halves_both() {
    assert_eq!(
        unlockable_halves(RoomDoors::LOCKED, BF, LEGAL, [true, true]),
        vec![Left, Right]
    );
    assert_eq!(
        unlockable_halves(RoomDoors::LOCKED, BF, LEGAL, [true, false]),
        vec![Left]
    );
    assert_eq!(
        unlockable_halves(RoomDoors::LOCKED, BF, LEGAL, [false, true]),
        vec![Right]
    );
    // One unlocked: only the other.
    assert_eq!(
        unlockable_halves(DOORS[1], BF, LEGAL, [true, true]),
        vec![Right]
    );
    assert_eq!(
        unlockable_halves(DOORS[2], BF, LEGAL, [true, true]),
        vec![Left]
    );
    assert!(unlockable_halves(DOORS[3], BF, LEGAL, [true, true]).is_empty());
    // None payable.
    assert!(unlockable_halves(RoomDoors::LOCKED, BF, LEGAL, [false, false]).is_empty());
    // Illegal timing or zone.
    let mut t = LEGAL;
    t.stack_empty = false;
    assert!(unlockable_halves(RoomDoors::LOCKED, BF, t, [true, true]).is_empty());
    assert!(unlockable_halves(RoomDoors::LOCKED, ZoneKind::Hand, LEGAL, [true, true]).is_empty());
}

// REQ-OBJ-002, CR 116.2m, 709.5e: F5, the two halves map to two distinct registered kinds, so a
// host offers two distinct special-action responses.
#[test]
fn req_obj_002_unlock_kinds_registered_distinct() {
    let reg = SpecialActionRegistry::standard();
    let kinds: Vec<&str> = unlockable_halves(RoomDoors::LOCKED, BF, LEGAL, [true, true])
        .into_iter()
        .map(unlock_kind)
        .collect();
    assert_eq!(kinds, vec![UNLOCK_LEFT, UNLOCK_RIGHT]);
    for k in kinds {
        let row = reg.get(k).unwrap();
        assert_eq!(row.cr, "CR 116.2m");
        assert_eq!(row.timing, SpecialTiming::SorceryTiming);
    }
    assert!(reg.get("UNLOCK").is_some());
    assert_eq!(reg.kinds().len(), 13);
}

// REQ-OBJ-002, CR 116.2m: kind names and their exact inverse.
#[test]
fn req_obj_002_unlock_kind_round_trip() {
    assert_eq!(UNLOCK_LEFT, "UNLOCK_LEFT");
    assert_eq!(UNLOCK_RIGHT, "UNLOCK_RIGHT");
    for h in HALVES {
        assert_eq!(parse_unlock_kind(unlock_kind(h)), Some(h));
    }
    for s in [
        "UNLOCK",
        "",
        "unlock_left",
        "UNLOCK_LEFT ",
        "UNLOCK_BOTH",
        "LEFT",
    ] {
        assert_eq!(parse_unlock_kind(s), None, "{s:?}");
    }
}

// REQ-OBJ-002, R12: parse_unlock_kind on bounded arbitrary strings never panics and only the
// two kinds parse (fixed-seed generator).
#[test]
fn req_obj_002_parse_unlock_kind_random_strings() {
    let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let alphabet: Vec<char> = "UNLOCK_LEFTRIGHT lr\u{0}\u{e9}\u{1F600}".chars().collect();
    for _ in 0..4000 {
        let len = (next() % 14) as usize;
        let s: String = (0..len)
            .map(|_| alphabet[(next() % alphabet.len() as u64) as usize])
            .collect();
        match parse_unlock_kind(&s) {
            Some(h) => assert_eq!(unlock_kind(h), s),
            None => assert!(s != UNLOCK_LEFT && s != UNLOCK_RIGHT),
        }
    }
    // Arbitrary bytes as lossy UTF-8.
    for _ in 0..2000 {
        let len = (next() % 16) as usize;
        let bytes: Vec<u8> = (0..len).map(|_| next().to_le_bytes()[0]).collect();
        let s = String::from_utf8_lossy(&bytes);
        assert_eq!(parse_unlock_kind(&s), None);
    }
}

// REQ-OBJ-002, CR 709.5f, 709.5h, 709.5i: unlocking each half separately, in both orders;
// fully unlocked only on the second.
#[test]
fn req_obj_002_unlock_each_half_both_orders() {
    for first in HALVES {
        let second = other(first);
        let a = unlock_half(RoomDoors::LOCKED, first);
        assert!(a.changed);
        assert!(!a.fully_unlocked);
        assert_eq!(a.half, first);
        assert!(a.doors.is_unlocked(first));
        assert!(!a.doors.is_unlocked(second));
        assert_eq!(a.doors, RoomDoors::on_enter(Some(first)));
        assert_eq!(unlock_triggers(&a), vec![UnlockTrigger::Unlocked(first)]);
        let b = unlock_half(a.doors, second);
        assert!(b.changed);
        assert!(b.fully_unlocked);
        assert_eq!(b.doors, DOORS[3]);
        assert_eq!(
            unlock_triggers(&b),
            vec![
                UnlockTrigger::Unlocked(second),
                UnlockTrigger::FullyUnlocked
            ]
        );
    }
}

// REQ-OBJ-002, CR 709.5f, 709.5g (inference: nothing to choose): unlocking an unlocked half or
// locking a locked half changes nothing and triggers nothing.
#[test]
fn req_obj_002_unlock_lock_noops() {
    for d in DOORS {
        for h in HALVES {
            if d.is_unlocked(h) {
                let c = unlock_half(d, h);
                assert_eq!(
                    c,
                    DoorChange {
                        half: h,
                        doors: d,
                        changed: false,
                        fully_unlocked: false
                    }
                );
                assert!(unlock_triggers(&c).is_empty());
            } else {
                let c = lock_half(d, h);
                assert_eq!(
                    c,
                    DoorChange {
                        half: h,
                        doors: d,
                        changed: false,
                        fully_unlocked: false
                    }
                );
                assert!(unlock_triggers(&c).is_empty());
            }
        }
    }
}

// REQ-OBJ-002, CR 709.5g, 709.5f, 709.5h, 709.5i: locking removes exactly that designation and
// triggers nothing; unlocking again re-triggers, and a lock-then-unlock of one half of a fully
// unlocked Room fully unlocks it again.
#[test]
fn req_obj_002_lock_then_unlock() {
    for h in HALVES {
        let locked = lock_half(DOORS[3], h);
        assert!(locked.changed);
        assert!(!locked.fully_unlocked);
        assert!(!locked.doors.is_unlocked(h));
        assert!(locked.doors.is_unlocked(other(h)));
        assert!(unlock_triggers(&locked).is_empty());
        let again = unlock_half(locked.doors, h);
        assert!(again.fully_unlocked);
        assert_eq!(
            unlock_triggers(&again),
            vec![UnlockTrigger::Unlocked(h), UnlockTrigger::FullyUnlocked]
        );
        // Locking the only unlocked half leaves both locked.
        let single = lock_half(RoomDoors::on_enter(Some(h)), h);
        assert!(single.changed);
        assert_eq!(single.doors, RoomDoors::LOCKED);
        assert!(unlock_triggers(&single).is_empty());
    }
}

// REQ-OBJ-002, CR 709.5d, 709.5h, 709.5i: triggers on entering with zero, one or two doors.
#[test]
fn req_obj_002_entry_unlock_triggers() {
    assert!(entry_unlock_triggers(RoomDoors::on_enter(None)).is_empty());
    assert_eq!(
        entry_unlock_triggers(RoomDoors::on_enter(Some(Left))),
        vec![UnlockTrigger::Unlocked(Left)]
    );
    assert_eq!(
        entry_unlock_triggers(RoomDoors::on_enter(Some(Right))),
        vec![UnlockTrigger::Unlocked(Right)]
    );
    assert_eq!(
        entry_unlock_triggers(DOORS[3]),
        vec![
            UnlockTrigger::Unlocked(Left),
            UnlockTrigger::Unlocked(Right),
            UnlockTrigger::FullyUnlocked
        ]
    );
}

// REQ-OBJ-002, CR 116.2m, 709.5e: each error, and the order for every adjacent pair of
// simultaneous faults.
#[test]
fn req_obj_002_can_unlock_errors_and_order() {
    assert_eq!(can_unlock(RoomDoors::LOCKED, Left, BF, LEGAL), Ok(()));
    assert_eq!(can_unlock(RoomDoors::LOCKED, Right, BF, LEGAL), Ok(()));
    for zone in ZoneKind::ALL {
        if zone != BF {
            assert_eq!(
                can_unlock(RoomDoors::LOCKED, Left, zone, LEGAL),
                Err(UnlockError::NotOnBattlefield)
            );
        }
    }
    assert_eq!(
        can_unlock(DOORS[1], Left, BF, LEGAL),
        Err(UnlockError::NotLocked)
    );
    assert_eq!(
        can_unlock(DOORS[2], Right, BF, LEGAL),
        Err(UnlockError::NotLocked)
    );
    let with = |f: &dyn Fn(&mut UnlockTiming)| {
        let mut t = LEGAL;
        f(&mut t);
        t
    };
    let no_ctrl = with(&|t| t.controls_permanent = false);
    let no_prio = with(&|t| t.has_priority = false);
    let no_stack = with(&|t| t.stack_empty = false);
    let no_main = with(&|t| t.main_phase = false);
    let no_turn = with(&|t| t.own_turn = false);
    let l = RoomDoors::LOCKED;
    assert_eq!(
        can_unlock(l, Left, BF, no_ctrl),
        Err(UnlockError::NotController)
    );
    assert_eq!(
        can_unlock(l, Left, BF, no_prio),
        Err(UnlockError::NoPriority)
    );
    assert_eq!(
        can_unlock(l, Left, BF, no_stack),
        Err(UnlockError::StackNotEmpty)
    );
    assert_eq!(
        can_unlock(l, Left, BF, no_main),
        Err(UnlockError::NotMainPhase)
    );
    assert_eq!(
        can_unlock(l, Left, BF, no_turn),
        Err(UnlockError::NotOwnTurn)
    );
    // Adjacent pairs.
    assert_eq!(
        can_unlock(DOORS[1], Left, ZoneKind::Exile, LEGAL),
        Err(UnlockError::NotOnBattlefield)
    );
    assert_eq!(
        can_unlock(DOORS[1], Left, BF, no_ctrl),
        Err(UnlockError::NotLocked)
    );
    let ctrl_prio = with(&|t| {
        t.controls_permanent = false;
        t.has_priority = false;
    });
    assert_eq!(
        can_unlock(l, Left, BF, ctrl_prio),
        Err(UnlockError::NotController)
    );
    let prio_stack = with(&|t| {
        t.has_priority = false;
        t.stack_empty = false;
    });
    assert_eq!(
        can_unlock(l, Left, BF, prio_stack),
        Err(UnlockError::NoPriority)
    );
    let stack_main = with(&|t| {
        t.stack_empty = false;
        t.main_phase = false;
    });
    assert_eq!(
        can_unlock(l, Left, BF, stack_main),
        Err(UnlockError::StackNotEmpty)
    );
    let main_turn = with(&|t| {
        t.main_phase = false;
        t.own_turn = false;
    });
    assert_eq!(
        can_unlock(l, Left, BF, main_turn),
        Err(UnlockError::NotMainPhase)
    );
}

// REQ-OBJ-002, CR 116.2m, 709.5e: exhaustive, unlockable_halves never offers an unlocked or
// unpayable half and offers exactly the halves can_unlock accepts.
#[test]
fn req_obj_002_unlockable_halves_exhaustive() {
    for d in DOORS {
        for zone in ZoneKind::ALL {
            for t in timings() {
                for payable in [[false, false], [true, false], [false, true], [true, true]] {
                    let got = unlockable_halves(d, zone, t, payable);
                    let want: Vec<SplitHalf> = HALVES
                        .into_iter()
                        .enumerate()
                        .filter(|&(i, h)| payable[i] && can_unlock(d, h, zone, t).is_ok())
                        .map(|(_, h)| h)
                        .collect();
                    assert_eq!(got, want);
                    for h in &got {
                        assert!(!d.is_unlocked(*h));
                        let i = usize::from(*h == Right);
                        assert!(payable[i]);
                    }
                }
            }
        }
    }
}

// REQ-OBJ-002, CR 709.5e: each half's unlock cost is that half's own mana cost; errors as the
// Room selection.
#[test]
fn req_obj_002_unlock_cost() {
    let d = room();
    assert_eq!(unlock_cost(&d, Left), Ok(Some(cost("{1}{W}"))));
    assert_eq!(unlock_cost(&d, Right), Ok(Some(cost("{3}{B}"))));
    // Faces in the other order: looked up by kind.
    let mut swapped = room();
    swapped.faces.reverse();
    assert_eq!(unlock_cost(&swapped, Left), Ok(Some(cost("{1}{W}"))));
    // No mana cost.
    let mut none = room();
    none.faces[1].mana_cost = None;
    assert_eq!(unlock_cost(&none, Right), Ok(None));
    // Layout mismatch.
    let mut split = room();
    split.layout = LayoutBehavior::Split;
    assert_eq!(
        unlock_cost(&split, Left),
        Err(LayoutError::LayoutMismatch {
            expected: LayoutBehavior::Room,
            found: LayoutBehavior::Split
        })
    );
    // Bad faces: missing half, and differing type lines (CR 709.5a).
    let one = def(
        "test.room_one_half",
        LayoutBehavior::Room,
        vec![face(FaceKind::LeftHalf, "l", Some("{1}"), &["Enchantment"])],
    );
    let bad = LayoutError::BadFaces {
        layout: LayoutBehavior::Room,
    };
    assert_eq!(unlock_cost(&one, Left), Err(bad.clone()));
    let mut differ = room();
    differ.faces[1].card_types = vec!["Artifact".to_owned()];
    assert_eq!(unlock_cost(&differ, Right), Err(bad.clone()));
    let mut differ_super = room();
    differ_super.faces[0].supertypes = vec!["Legendary".to_owned()];
    assert_eq!(unlock_cost(&differ_super, Left), Err(bad.clone()));
    let mut differ_sub = room();
    differ_sub.faces[0].subtypes = Vec::new();
    assert_eq!(unlock_cost(&differ_sub, Left), Err(bad.clone()));
    // Object: both halves' shared type line rejected by the vocabulary (after BadFaces).
    let mut rejected = room();
    for f in &mut rejected.faces {
        f.card_types = vec!["test.not_a_type".to_owned()];
    }
    for h in HALVES {
        assert!(matches!(
            unlock_cost(&rejected, h),
            Err(LayoutError::Object(_))
        ));
    }
    let mut rejected_one = rejected.clone();
    rejected_one.faces[1].card_types = vec!["Enchantment".to_owned()];
    assert_eq!(unlock_cost(&rejected_one, Left), Err(bad));
}
