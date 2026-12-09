// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Unit tests of prepare copies (REQ-OBJ-002; CR 723.3, 723.4, 704.5e, 601.2i). Synthetic data
//! only (R5).

use fineprint_dsl::card::{FaceKind, LayoutBehavior};

use super::test_support::{creature, o, p, preparation, vocab, with_alternative};
use super::*;
use crate::layouts::{LayoutError, prepare_spell_characteristics};
use crate::objects::Characteristics;
use crate::zones::ZoneKind;

fn state() -> PrepareCopyState {
    PrepareCopyState {
        source: o(1),
        source_on_battlefield: true,
        source_prepared: true,
        source_controller: p(1),
        copy_zone: ZoneKind::Exile,
    }
}

// REQ-OBJ-002, CR 723.3a, 723.3c: the copy has only the prepare spell's characteristics.
#[test]
fn req_obj_002_create_prepare_copy() {
    let d = preparation();
    let copy = create_prepare_copy(&d, ZoneKind::Battlefield, false, vocab()).unwrap();
    assert_eq!(copy, prepare_spell_characteristics(&d, vocab()).unwrap());
    let prepare_face = d
        .faces
        .iter()
        .find(|f| f.face_kind == FaceKind::PrepareSpell)
        .unwrap();
    assert_eq!(
        copy,
        Characteristics::from_face(prepare_face, vocab()).unwrap()
    );
    assert!(copy.names.contains("test.prepare"));
    assert!(copy.power.is_none());
}

// REQ-OBJ-002, CR 723.3a: the errors of creating a copy, in order.
#[test]
fn req_obj_002_create_prepare_copy_errors() {
    let d = preparation();
    // CR 723.3a: already prepared.
    assert_eq!(
        create_prepare_copy(&d, ZoneKind::Battlefield, true, vocab()),
        Err(LayoutError::AlreadyPrepared)
    );
    // Off the battlefield (before AlreadyPrepared).
    for zone in ZoneKind::ALL {
        if zone != ZoneKind::Battlefield {
            assert_eq!(
                create_prepare_copy(&d, zone, true, vocab()),
                Err(LayoutError::InvalidCast {
                    layout: LayoutBehavior::Preparation,
                    zone
                })
            );
        }
    }
    // CR 723.3a: no prepare spell.
    let plain = creature("plain", LayoutBehavior::Normal, "{1}", 1);
    assert_eq!(
        create_prepare_copy(&plain, ZoneKind::Hand, true, vocab()),
        Err(LayoutError::LayoutMismatch {
            expected: LayoutBehavior::Preparation,
            found: LayoutBehavior::Normal
        })
    );
    let mut no_spell = preparation();
    no_spell.faces.pop();
    assert_eq!(
        create_prepare_copy(&no_spell, ZoneKind::Battlefield, false, vocab()),
        Err(LayoutError::BadFaces {
            layout: LayoutBehavior::Preparation
        })
    );
    let mut bad_type = preparation();
    bad_type.faces[1].card_types = vec!["test.not_a_type".to_owned()];
    assert!(matches!(
        create_prepare_copy(&bad_type, ZoneKind::Battlefield, false, vocab()),
        Err(LayoutError::Object(_))
    ));
}

// REQ-OBJ-002, CR 723.3c: only the prepared permanent's current controller may cast the copy;
// a control change moves the permission.
#[test]
fn req_obj_002_prepare_copy_current_controller() {
    let s = state();
    assert_eq!(can_cast_prepare_copy(&s, p(1)), Ok(()));
    assert_eq!(
        can_cast_prepare_copy(&s, p(2)),
        Err(PrepareCastError::NotController)
    );
    let moved = PrepareCopyState {
        source_controller: p(2),
        ..s
    };
    assert_eq!(can_cast_prepare_copy(&moved, p(2)), Ok(()));
    assert_eq!(
        can_cast_prepare_copy(&moved, p(1)),
        Err(PrepareCastError::NotController)
    );
}

// REQ-OBJ-002, CR 723.3c: each error and the order of adjacent faults.
#[test]
fn req_obj_002_prepare_copy_errors_order() {
    let s = state();
    for zone in ZoneKind::ALL {
        if zone != ZoneKind::Exile {
            let st = PrepareCopyState {
                copy_zone: zone,
                source_on_battlefield: false,
                ..s
            };
            assert_eq!(
                can_cast_prepare_copy(&st, p(2)),
                Err(PrepareCastError::CopyNotInExile)
            );
        }
    }
    let left = PrepareCopyState {
        source_on_battlefield: false,
        source_prepared: false,
        ..s
    };
    assert_eq!(
        can_cast_prepare_copy(&left, p(2)),
        Err(PrepareCastError::SourceLeft)
    );
    let unprepared = PrepareCopyState {
        source_prepared: false,
        ..s
    };
    assert_eq!(
        can_cast_prepare_copy(&unprepared, p(2)),
        Err(PrepareCastError::NotPrepared)
    );
    assert_eq!(
        can_cast_prepare_copy(&unprepared, p(1)),
        Err(PrepareCastError::NotPrepared)
    );
}

// REQ-OBJ-002, CR 723.3, 723.3b, 723.3c, 601.2i, 704.5e: the designation after casting and
// unpreparing, the copy's survival truth table, and the card itself never cast as its prepare
// spell.
#[test]
fn req_obj_002_prepare_designation_and_survival() {
    for b in [false, true] {
        assert!(!prepared_after_cast(b));
        assert!(!prepared_after_unprepare(b));
    }
    for (on, prepared, survives) in [
        (false, false, false),
        (false, true, false),
        (true, false, false),
        (true, true, true),
    ] {
        assert_eq!(copy_survives(on, prepared), survives);
    }
    assert_eq!(
        cast_from_card_allowed(&preparation()),
        Err(PrepareCastError::FromCardItself)
    );
    assert_eq!(
        cast_from_card_allowed(&creature("plain", LayoutBehavior::Normal, "{1}", 1)),
        Ok(())
    );
    assert_eq!(
        cast_from_card_allowed(&with_alternative(LayoutBehavior::Omen, FaceKind::Omen)),
        Ok(())
    );
}
