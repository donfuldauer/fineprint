// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Spec tests for the preparation mechanics of `fineprint_core::layouts::actions`
//! (REQ-OBJ-002). Black-box: written from the work-item brief only; every card is synthetic (R5).
//!
//! Becoming prepared creates a copy in exile with only the prepare spell's characteristics
//! (CR 723.3a, 723.3c); only the prepared permanent's current controller may cast it; the copy
//! is an exception to CR 704.5e while the permanent stays prepared on the battlefield; the
//! permanent loses the designation as the copy becomes cast (CR 723.3c, 601.2i) or becomes
//! unprepared (CR 723.3b); the card itself is never cast as its prepare spell (CR 723.3).

#[path = "spec_layouts_composite_support.rs"]
mod composite;

use composite::support::{self, chars};
use composite::{prep_def, prep_main, prep_spell};
use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_core::layouts::actions::{
    PrepareCastError, PrepareCopyState, can_cast_prepare_copy, cast_from_card_allowed,
    copy_survives, create_prepare_copy, prepared_after_cast, prepared_after_unprepare,
};
use fineprint_core::layouts::{LayoutError, become_prepared};
use fineprint_core::zones::ZoneKind;
use fineprint_dsl::card::LayoutBehavior;

const P1: PlayerId = PlayerId::new(1);
const P2: PlayerId = PlayerId::new(2);

fn v() -> &'static fineprint_dsl::vocab::RulesVocabulary {
    support::vocab()
}

/// A prepared permanent P1 controls on the battlefield with its copy in exile.
fn state(controller: PlayerId) -> PrepareCopyState {
    PrepareCopyState {
        source: ObjectId::new(1),
        source_on_battlefield: true,
        source_prepared: true,
        source_controller: controller,
        copy_zone: ZoneKind::Exile,
    }
}

/// The brief's order for `can_cast_prepare_copy`: the reference oracle (CR 723.3c, 704.5e).
fn expected_cast(s: &PrepareCopyState, caster: PlayerId) -> Result<(), PrepareCastError> {
    if s.copy_zone != ZoneKind::Exile {
        return Err(PrepareCastError::CopyNotInExile);
    }
    if !s.source_on_battlefield {
        return Err(PrepareCastError::SourceLeft);
    }
    if !s.source_prepared {
        return Err(PrepareCastError::NotPrepared);
    }
    if caster != s.source_controller {
        return Err(PrepareCastError::NotController);
    }
    Ok(())
}

/// REQ-OBJ-002: the copy has only the prepare spell's characteristics, as its normal
/// characteristics (CR 723.3a, 723.3c).
#[test]
fn req_obj_002_prepare_copy_characteristics() {
    let d = prep_def();
    let copy = create_prepare_copy(&d, ZoneKind::Battlefield, false, v()).expect("prepares");
    assert_eq!(copy, chars(&prep_spell()));
    assert_ne!(copy, chars(&prep_main()));
    assert_eq!(
        Ok(copy),
        become_prepared(&d, ZoneKind::Battlefield, false, v())
    );
    // Faces are found by kind, not position.
    let mut rev = prep_def();
    rev.faces.reverse();
    assert_eq!(
        create_prepare_copy(&rev, ZoneKind::Battlefield, false, v()),
        Ok(chars(&prep_spell()))
    );
}

/// REQ-OBJ-002: an already prepared permanent can't become prepared again; off the battlefield
/// nothing becomes prepared; a card without a prepare spell can't (CR 723.3a).
#[test]
fn req_obj_002_prepare_copy_errors() {
    let d = prep_def();
    assert_eq!(
        create_prepare_copy(&d, ZoneKind::Battlefield, true, v()),
        Err(LayoutError::AlreadyPrepared)
    );
    for zone in ZoneKind::ALL {
        if zone == ZoneKind::Battlefield {
            continue;
        }
        for already in [false, true] {
            assert_eq!(
                create_prepare_copy(&d, zone, already, v()),
                Err(LayoutError::InvalidCast {
                    layout: LayoutBehavior::Preparation,
                    zone
                }),
                "{zone:?} {already}"
            );
        }
    }
    let normal = support::sample(LayoutBehavior::Normal);
    assert_eq!(
        create_prepare_copy(&normal, ZoneKind::Battlefield, false, v()),
        Err(LayoutError::LayoutMismatch {
            expected: LayoutBehavior::Preparation,
            found: LayoutBehavior::Normal,
        })
    );
    // It agrees with become_prepared everywhere (delegation).
    for zone in ZoneKind::ALL {
        for already in [false, true] {
            assert_eq!(
                create_prepare_copy(&d, zone, already, v()),
                become_prepared(&d, zone, already, v()),
                "{zone:?} {already}"
            );
            assert_eq!(
                create_prepare_copy(&normal, zone, already, v()),
                become_prepared(&normal, zone, already, v())
            );
        }
    }
}

/// REQ-OBJ-002: only the prepared permanent's current controller may cast the copy; after a
/// control change the new controller may and the old one may not (CR 723.3c).
#[test]
fn req_obj_002_prepare_cast_current_controller_only() {
    let s = state(P1);
    assert_eq!(can_cast_prepare_copy(&s, P1), Ok(()));
    assert_eq!(
        can_cast_prepare_copy(&s, P2),
        Err(PrepareCastError::NotController)
    );
    // Control changes to P2.
    let changed = state(P2);
    assert_eq!(can_cast_prepare_copy(&changed, P2), Ok(()));
    assert_eq!(
        can_cast_prepare_copy(&changed, P1),
        Err(PrepareCastError::NotController)
    );
}

/// REQ-OBJ-002: each refusal and the stated order: CopyNotInExile, SourceLeft, NotPrepared,
/// NotController (CR 723.3c, 704.5e).
#[test]
fn req_obj_002_prepare_cast_errors_and_order() {
    for zone in ZoneKind::ALL {
        if zone == ZoneKind::Exile {
            continue;
        }
        let s = PrepareCopyState {
            copy_zone: zone,
            ..state(P1)
        };
        assert_eq!(
            can_cast_prepare_copy(&s, P1),
            Err(PrepareCastError::CopyNotInExile),
            "{zone:?}"
        );
    }
    let left = PrepareCopyState {
        source_on_battlefield: false,
        ..state(P1)
    };
    assert_eq!(
        can_cast_prepare_copy(&left, P1),
        Err(PrepareCastError::SourceLeft)
    );
    let unprepared = PrepareCopyState {
        source_prepared: false,
        ..state(P1)
    };
    assert_eq!(
        can_cast_prepare_copy(&unprepared, P1),
        Err(PrepareCastError::NotPrepared)
    );
    // CopyNotInExile before SourceLeft.
    let s = PrepareCopyState {
        copy_zone: ZoneKind::Graveyard,
        source_on_battlefield: false,
        ..state(P1)
    };
    assert_eq!(
        can_cast_prepare_copy(&s, P1),
        Err(PrepareCastError::CopyNotInExile)
    );
    // SourceLeft before NotPrepared.
    let s = PrepareCopyState {
        source_on_battlefield: false,
        source_prepared: false,
        ..state(P1)
    };
    assert_eq!(
        can_cast_prepare_copy(&s, P1),
        Err(PrepareCastError::SourceLeft)
    );
    // NotPrepared before NotController.
    let s = PrepareCopyState {
        source_prepared: false,
        ..state(P1)
    };
    assert_eq!(
        can_cast_prepare_copy(&s, P2),
        Err(PrepareCastError::NotPrepared)
    );
    // Exhaustive.
    for zone in ZoneKind::ALL {
        for on_bf in [false, true] {
            for prepared in [false, true] {
                for controller in [P1, P2] {
                    for caster in [P1, P2] {
                        let s = PrepareCopyState {
                            source: ObjectId::new(9),
                            source_on_battlefield: on_bf,
                            source_prepared: prepared,
                            source_controller: controller,
                            copy_zone: zone,
                        };
                        let got = can_cast_prepare_copy(&s, caster);
                        assert_eq!(got, expected_cast(&s, caster), "{s:?} {caster:?}");
                        assert_ne!(got, Err(PrepareCastError::FromCardItself));
                    }
                }
            }
        }
    }
}

/// REQ-OBJ-002: a preparation card itself can't be cast using its prepare spell; other cards
/// are not refused (CR 723.3).
#[test]
fn req_obj_002_prepare_cast_from_card() {
    assert_eq!(
        cast_from_card_allowed(&prep_def()),
        Err(PrepareCastError::FromCardItself)
    );
    for layout in [
        LayoutBehavior::Normal,
        LayoutBehavior::Adventurer,
        LayoutBehavior::Omen,
        LayoutBehavior::Split,
    ] {
        assert_eq!(
            cast_from_card_allowed(&support::sample(layout)),
            Ok(()),
            "{layout:?}"
        );
    }
}

/// REQ-OBJ-002: the permanent loses the prepared designation when the copy becomes cast
/// (CR 723.3c, 601.2i) and when it becomes unprepared (CR 723.3b).
#[test]
fn req_obj_002_prepare_designation_lost() {
    for before in [false, true] {
        assert!(!prepared_after_cast(before));
        assert!(!prepared_after_unprepare(before));
    }
}

/// REQ-OBJ-002: the copy survives only while the permanent is on the battlefield and prepared
/// (CR 723.3c, 704.5e exception).
#[test]
fn req_obj_002_prepare_copy_survives_truth_table() {
    assert!(copy_survives(true, true));
    assert!(!copy_survives(true, false));
    assert!(!copy_survives(false, true));
    assert!(!copy_survives(false, false));
}

/// REQ-OBJ-002 (R3): identical inputs give identical outputs (CR 723.3c).
#[test]
fn req_obj_002_prepare_determinism() {
    let d = prep_def();
    assert_eq!(
        create_prepare_copy(&d, ZoneKind::Battlefield, false, v()),
        create_prepare_copy(&d, ZoneKind::Battlefield, false, v())
    );
    let s = state(P1);
    assert_eq!(can_cast_prepare_copy(&s, P2), can_cast_prepare_copy(&s, P2));
    assert_eq!(cast_from_card_allowed(&d), cast_from_card_allowed(&d));
    assert_eq!(copy_survives(true, true), copy_survives(true, true));
}
