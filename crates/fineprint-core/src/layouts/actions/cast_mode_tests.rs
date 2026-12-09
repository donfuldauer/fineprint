// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Unit tests of Adventure and Omen cast modes (REQ-OBJ-002; CR 716.3, 721.3, 601.2b).
//! Synthetic data only (R5).

use fineprint_dsl::card::{FaceKind, LayoutBehavior};

use super::test_support::{creature, preparation, vocab, with_alternative};
use super::*;
use crate::layouts::{AdventurerLayout, CastChoice, Layout, LayoutQuery, OmenLayout};
use crate::zones::ZoneKind;

const MODES: [CastMode; 3] = [CastMode::Normal, CastMode::Adventure, CastMode::Omen];
const EXITS: [StackExit; 3] = [
    StackExit::Resolved,
    StackExit::Countered,
    StackExit::LeftStack,
];

// REQ-OBJ-002, CR 716.3, 721.3, 716.3d, 601.2b: the modes per layout and permission.
#[test]
fn req_obj_002_cast_modes() {
    let adv = with_alternative(LayoutBehavior::Adventurer, FaceKind::Adventure);
    let omen = with_alternative(LayoutBehavior::Omen, FaceKind::Omen);
    let plain = creature("plain", LayoutBehavior::Normal, "{1}", 1);
    let prep = preparation();
    assert_eq!(
        cast_modes(&adv, CastPermission::Normal),
        vec![CastMode::Normal, CastMode::Adventure]
    );
    assert_eq!(
        cast_modes(&omen, CastPermission::Normal),
        vec![CastMode::Normal, CastMode::Omen]
    );
    for d in [&plain, &prep] {
        assert_eq!(
            cast_modes(d, CastPermission::Normal),
            vec![CastMode::Normal]
        );
    }
    // CR 716.3d: exiled by its Adventure, it can't be cast as an Adventure that way.
    for d in [&adv, &omen, &plain, &prep] {
        assert_eq!(
            cast_modes(d, CastPermission::ExiledNotAsAdventure),
            vec![CastMode::Normal]
        );
    }
    assert!(CastMode::Normal < CastMode::Adventure && CastMode::Adventure < CastMode::Omen);
}

// REQ-OBJ-002, CR 716.3b, 721.3b: cast_choice selects the right stack characteristics.
#[test]
fn req_obj_002_cast_choice_agrees_with_layouts() {
    assert_eq!(cast_choice(CastMode::Normal), CastChoice::None);
    assert_eq!(cast_choice(CastMode::Adventure), CastChoice::Adventure);
    assert_eq!(cast_choice(CastMode::Omen), CastChoice::Omen);
    let cases: [(&dyn Layout, LayoutBehavior, FaceKind, CastMode); 2] = [
        (
            &AdventurerLayout,
            LayoutBehavior::Adventurer,
            FaceKind::Adventure,
            CastMode::Adventure,
        ),
        (
            &OmenLayout,
            LayoutBehavior::Omen,
            FaceKind::Omen,
            CastMode::Omen,
        ),
    ];
    for (layout, behavior, alt, mode) in cases {
        let d = with_alternative(behavior, alt);
        for m in cast_modes(&d, CastPermission::Normal) {
            let q = LayoutQuery::new(ZoneKind::Stack).with_cast(cast_choice(m));
            let c = layout.base_characteristics(&d, &q, vocab()).unwrap();
            let want = if m == mode {
                "test.alternative"
            } else {
                "test.normal"
            };
            assert!(c.names.contains(want), "{m:?}");
        }
    }
}

// REQ-OBJ-002, CR 716.3d, 721.3d: destinations for every mode, permanence and exit.
#[test]
fn req_obj_002_spell_destination_table() {
    for mode in MODES {
        for permanent in [false, true] {
            for exit in EXITS {
                let want = match (mode, exit) {
                    (CastMode::Adventure, StackExit::Resolved) => {
                        SpellDestination::ExileWithPermission
                    }
                    (CastMode::Omen, StackExit::Resolved) => SpellDestination::ShuffleIntoLibrary,
                    (CastMode::Normal, StackExit::Resolved) if permanent => {
                        SpellDestination::Battlefield
                    }
                    _ => SpellDestination::Normal,
                };
                assert_eq!(
                    spell_destination(mode, permanent, exit),
                    want,
                    "{mode:?} {permanent} {exit:?}"
                );
            }
        }
    }
    // Explicit rows.
    assert_eq!(
        spell_destination(CastMode::Adventure, true, StackExit::Resolved),
        SpellDestination::ExileWithPermission
    );
    assert_eq!(
        spell_destination(CastMode::Omen, false, StackExit::Countered),
        SpellDestination::Normal
    );
    assert_eq!(
        spell_destination(CastMode::Normal, true, StackExit::LeftStack),
        SpellDestination::Normal
    );
    assert_eq!(
        spell_destination(CastMode::Normal, false, StackExit::Resolved),
        SpellDestination::Normal
    );
}
