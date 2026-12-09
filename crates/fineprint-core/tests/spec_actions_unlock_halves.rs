// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! F5 spec tests: each half of a Room can be unlocked as its own special action (REQ-OBJ-002;
//! CR 116.2m, 709.5e). Black-box: written from the work-item brief only; objects are bare
//! numbers and every label is `test.*` (R5).
//!
//! The standard special-action registry gains the kinds `UNLOCK_LEFT` and `UNLOCK_RIGHT`
//! (sorcery timing, CR 116.2m) after the original eleven, `UNLOCK` stays; a host offering one
//! candidate per payable locked half gives two distinct legal responses.

// The action types are promised Clone (not Copy); keep `.clone()` independent of derives.
#![allow(clippy::clone_on_copy)]

#[path = "spec_actions_support.rs"]
mod support;

use fineprint_core::actions::*;
use fineprint_core::choice::ChoiceResponse;
use fineprint_core::events::{Phase, Step};
use fineprint_core::layouts::actions::{UNLOCK_LEFT, UNLOCK_RIGHT, parse_unlock_kind, unlock_kind};
use fineprint_core::objects::SplitHalf;
use support::*;

/// The original eleven registry kinds, in order (unchanged by this unit).
const ORIGINAL: [&str; 11] = [
    "TURN_FACE_UP",
    "END_EFFECT",
    "IGNORE_STATIC_EFFECT",
    "DISCARD_AS_INSTANT",
    "SUSPEND",
    "COMPANION",
    "FORETELL",
    "ROLL_PLANAR_DIE",
    "TURN_CONSPIRACY_FACE_UP",
    "PLOT",
    "UNLOCK",
];

const ROOM: u64 = 40;

/// A situation for P1: (own turn, main phase, stack empty).
fn situation(own: bool, main: bool, empty: bool) -> FakeHost {
    let (phase, step) = if main {
        (Phase::PrecombatMain, None)
    } else {
        (Phase::Combat, Some(Step::DeclareAttackers))
    };
    FakeHost::new()
        .active(Some(if own { P1 } else { P2 }))
        .phase(phase, step)
        .stack(empty)
}

/// One candidate per half of the Room (the host offers one per payable locked half).
fn half_candidates() -> [SpecialCandidate; 2] {
    [
        special(unlock_kind(SplitHalf::Left), ROOM),
        special(unlock_kind(SplitHalf::Right), ROOM),
    ]
}

fn specials_offered(h: &FakeHost) -> Vec<ChoiceResponse> {
    offered(h, P1)
        .into_iter()
        .filter(|r| matches!(r, ChoiceResponse::SpecialAction { .. }))
        .collect()
}

/// REQ-OBJ-002 (F5): the standard registry has 13 kinds: the original eleven first and in the
/// same order, `UNLOCK` unchanged, then `UNLOCK_LEFT` and `UNLOCK_RIGHT`, each "CR 116.2m" with
/// sorcery timing (CR 116.2m).
#[test]
fn req_obj_002_registry_has_unlock_half_kinds() {
    let reg = SpecialActionRegistry::standard();
    let ids: Vec<&str> = reg.kinds().iter().map(|k| k.id).collect();
    assert_eq!(ids.len(), 13, "{ids:?}");
    assert_eq!(&ids[..11], &ORIGINAL[..]);
    assert_eq!(&ids[11..], &[UNLOCK_LEFT, UNLOCK_RIGHT][..]);
    for id in [UNLOCK_LEFT, UNLOCK_RIGHT, "UNLOCK"] {
        let k = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert_eq!(
            k,
            &SpecialActionKind {
                id,
                cr: "CR 116.2m",
                timing: SpecialTiming::SorceryTiming,
            },
            "{id}"
        );
    }
    // The registry's kinds are the exact strings of the layout constants.
    assert!(reg.get("UNLOCK_LEFT").is_some());
    assert!(reg.get("UNLOCK_RIGHT").is_some());
    assert!(reg.get("unlock_left").is_none());
    assert!(reg.get("UNLOCK_BOTH").is_none());
}

/// REQ-OBJ-002 (F5): with both halves locked and payable, the two per-half candidates on the
/// same Room give two distinct legal `SpecialAction` responses in sorcery timing, each mapping
/// back to its half (CR 116.2m, 709.5e).
#[test]
fn req_obj_002_f5_two_distinct_unlock_responses() {
    let mut h = FakeHost::new();
    h.specials.extend(half_candidates());
    let [left, right] = half_candidates();
    let rl = special_resp(&left);
    let rr = special_resp(&right);
    assert_ne!(rl, rr);
    let bl = assert_legal(&h, P1, &rl);
    let br = assert_legal(&h, P1, &rr);
    assert!(rule_strings_ok(&bl) && rule_strings_ok(&br));
    let got = specials_offered(&h);
    assert_eq!(got.len(), 2, "{got:?}");
    assert!(got.contains(&rl) && got.contains(&rr));
    for resp in &got {
        match resp {
            ChoiceResponse::SpecialAction { kind, object } => {
                assert_eq!(*object, oid(ROOM));
                assert!(parse_unlock_kind(kind).is_some(), "{kind}");
            }
            other => panic!("{other:?}"),
        }
    }
    let kinds: Vec<Option<SplitHalf>> = got
        .iter()
        .map(|r| match r {
            ChoiceResponse::SpecialAction { kind, .. } => parse_unlock_kind(kind),
            _ => None,
        })
        .collect();
    assert!(kinds.contains(&Some(SplitHalf::Left)));
    assert!(kinds.contains(&Some(SplitHalf::Right)));
}

/// REQ-OBJ-002 (F5): with only one half payable or locked, the host offers one candidate and
/// only that half's response is legal (CR 709.5e).
#[test]
fn req_obj_002_f5_single_half_candidate() {
    for c in half_candidates() {
        let mut h = FakeHost::new();
        h.specials.push(c.clone());
        let resp = special_resp(&c);
        assert_legal(&h, P1, &resp);
        assert_eq!(specials_offered(&h), vec![resp]);
    }
}

/// REQ-OBJ-002 (F5): outside sorcery timing (not own turn, not a main phase, or a non-empty
/// stack) neither half's response is legal (CR 116.2m).
#[test]
fn req_obj_002_f5_unlock_halves_need_sorcery_timing() {
    for own in [true, false] {
        for main in [true, false] {
            for empty in [true, false] {
                let mut h = situation(own, main, empty);
                h.specials.extend(half_candidates());
                for c in half_candidates() {
                    let resp = special_resp(&c);
                    if own && main && empty {
                        assert_legal(&h, P1, &resp);
                    } else {
                        assert_illegal(
                            &h,
                            P1,
                            &resp,
                            &[Reason::Timing(TimingRequirement::SorceryTiming)],
                        );
                    }
                }
                if !(own && main && empty) {
                    assert!(specials_offered(&h).is_empty(), "{own} {main} {empty}");
                }
            }
        }
    }
}

/// REQ-OBJ-002 (R3): identical inputs give identical offers (CR 116.2m).
#[test]
fn req_obj_002_f5_determinism() {
    let mut h = FakeHost::new();
    h.specials.extend(half_candidates());
    assert_eq!(offered(&h, P1), offered(&h, P1));
    let a: Vec<&str> = SpecialActionRegistry::standard()
        .kinds()
        .iter()
        .map(|k| k.id)
        .collect();
    let b: Vec<&str> = SpecialActionRegistry::standard()
        .kinds()
        .iter()
        .map(|k| k.id)
        .collect();
    assert_eq!(a, b);
}
