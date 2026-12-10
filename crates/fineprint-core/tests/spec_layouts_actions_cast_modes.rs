// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Spec tests for the Adventure and Omen cast modes of `fineprint_core::layouts::actions`
//! (REQ-OBJ-002). Black-box: written from the work-item brief only; every card is synthetic (R5).
//!
//! The mode is chosen as the card is cast, one alternative method per spell (CR 716.3, 721.3,
//! 601.2b); on the stack the spell has only the chosen characteristics (CR 716.3b, 721.3b); a
//! resolving Adventure is exiled with permission to cast it later but not as an Adventure
//! (CR 716.3d); a resolving Omen is shuffled into its owner's library (CR 721.3d).

#[path = "spec_layouts_composite_support.rs"]
mod composite;

use composite::support::{
    self, IN_SCOPE, adventure_face, adventurer_main, chars, omen_face, omen_main,
};
use fineprint_core::layouts::actions::{
    CastMode, CastPermission, SpellDestination, StackExit, cast_choice, cast_modes,
    spell_destination,
};
use fineprint_core::layouts::{AdventurerLayout, CastChoice, Layout, LayoutQuery, OmenLayout};
use fineprint_core::zones::ZoneKind;
use fineprint_dsl::card::LayoutBehavior;

fn v() -> &'static fineprint_dsl::vocab::RulesVocabulary {
    support::vocab()
}

fn stack(mode: CastMode) -> LayoutQuery {
    LayoutQuery::new(ZoneKind::Stack).with_cast(cast_choice(mode))
}

/// REQ-OBJ-002: the cast modes of a NORMAL, an adventurer and an omen card under each
/// permission; `Normal` always first (CR 716.3, 721.3, 716.3d).
#[test]
fn req_obj_002_cast_modes_per_layout_and_permission() {
    let normal = support::sample(LayoutBehavior::Normal);
    let adv = support::sample(LayoutBehavior::Adventurer);
    let omen = support::sample(LayoutBehavior::Omen);
    assert_eq!(
        cast_modes(&normal, CastPermission::Normal),
        vec![CastMode::Normal]
    );
    assert_eq!(
        cast_modes(&normal, CastPermission::ExiledNotAsAdventure),
        vec![CastMode::Normal]
    );
    // CR 716.3: normally or as an Adventure.
    assert_eq!(
        cast_modes(&adv, CastPermission::Normal),
        vec![CastMode::Normal, CastMode::Adventure]
    );
    // CR 716.3d: it can't be cast as an Adventure this way.
    assert_eq!(
        cast_modes(&adv, CastPermission::ExiledNotAsAdventure),
        vec![CastMode::Normal]
    );
    // CR 721.3: normally or as an Omen.
    assert_eq!(
        cast_modes(&omen, CastPermission::Normal),
        vec![CastMode::Normal, CastMode::Omen]
    );
    assert_eq!(
        cast_modes(&omen, CastPermission::ExiledNotAsAdventure),
        vec![CastMode::Normal]
    );
}

/// REQ-OBJ-002: every other layout has only the Normal mode, under both permissions
/// (CR 716.3, 721.3).
#[test]
fn req_obj_002_cast_modes_other_layouts() {
    for layout in IN_SCOPE {
        let d = support::sample(layout);
        let expected = match layout {
            LayoutBehavior::Adventurer => vec![CastMode::Normal, CastMode::Adventure],
            LayoutBehavior::Omen => vec![CastMode::Normal, CastMode::Omen],
            _ => vec![CastMode::Normal],
        };
        assert_eq!(
            cast_modes(&d, CastPermission::Normal),
            expected,
            "{layout:?}"
        );
        assert_eq!(
            cast_modes(&d, CastPermission::ExiledNotAsAdventure),
            vec![CastMode::Normal],
            "{layout:?}"
        );
    }
    for d in [
        composite::room_sample(),
        composite::meld_a(),
        composite::station_def(),
        composite::prep_def(),
        composite::mutant_def(),
    ] {
        assert_eq!(
            cast_modes(&d, CastPermission::Normal),
            vec![CastMode::Normal]
        );
    }
}

/// REQ-OBJ-002: CastMode orders Normal < Adventure < Omen (the declaration order the brief pins).
#[test]
fn req_obj_002_cast_mode_order() {
    assert!(CastMode::Normal < CastMode::Adventure);
    assert!(CastMode::Adventure < CastMode::Omen);
    let mut all = vec![CastMode::Omen, CastMode::Normal, CastMode::Adventure];
    all.sort();
    assert_eq!(
        all,
        vec![CastMode::Normal, CastMode::Adventure, CastMode::Omen]
    );
}

/// REQ-OBJ-002: `cast_choice` maps each mode to the layouts' cast choice, and the layouts then
/// select the chosen characteristics on the stack (CR 716.3b, 721.3b).
#[test]
fn req_obj_002_cast_choice_agrees_with_layouts() {
    assert_eq!(cast_choice(CastMode::Normal), CastChoice::None);
    assert_eq!(cast_choice(CastMode::Adventure), CastChoice::Adventure);
    assert_eq!(cast_choice(CastMode::Omen), CastChoice::Omen);

    let adv = support::sample(LayoutBehavior::Adventurer);
    assert_eq!(
        AdventurerLayout.base_characteristics(&adv, &stack(CastMode::Adventure), v()),
        Ok(chars(&adventure_face()))
    );
    assert_eq!(
        AdventurerLayout.base_characteristics(&adv, &stack(CastMode::Normal), v()),
        Ok(chars(&adventurer_main()))
    );
    let omen = support::sample(LayoutBehavior::Omen);
    assert_eq!(
        OmenLayout.base_characteristics(&omen, &stack(CastMode::Omen), v()),
        Ok(chars(&omen_face()))
    );
    assert_eq!(
        OmenLayout.base_characteristics(&omen, &stack(CastMode::Normal), v()),
        Ok(chars(&omen_main()))
    );
    // Every mode offered for a card is one its layout accepts on the stack.
    for d in [adv, omen] {
        for mode in cast_modes(&d, CastPermission::Normal) {
            let r = if d.layout == LayoutBehavior::Adventurer {
                AdventurerLayout.base_characteristics(&d, &stack(mode), v())
            } else {
                OmenLayout.base_characteristics(&d, &stack(mode), v())
            };
            assert!(r.is_ok(), "{mode:?}: {r:?}");
        }
    }
}

/// The brief's destination table: the reference oracle (CR 716.3d, 721.3d).
fn expected_destination(mode: CastMode, permanent: bool, exit: &StackExit) -> SpellDestination {
    let resolved = matches!(exit, StackExit::Resolved);
    match mode {
        CastMode::Adventure if resolved => SpellDestination::ExileWithPermission,
        CastMode::Omen if resolved => SpellDestination::ShuffleIntoLibrary,
        CastMode::Normal if resolved && permanent => SpellDestination::Battlefield,
        _ => SpellDestination::Normal,
    }
}

/// REQ-OBJ-002: where a spell goes for each mode, permanence and way of leaving the stack: a
/// resolved Adventure is exiled with permission, a resolved Omen shuffled into the library,
/// otherwise normal rules (CR 716.3d, 721.3d).
#[test]
fn req_obj_002_spell_destinations() {
    use SpellDestination::*;
    // Literal table.
    let cases = [
        (CastMode::Normal, true, StackExit::Resolved, Battlefield),
        (CastMode::Normal, false, StackExit::Resolved, Normal),
        (CastMode::Normal, true, StackExit::Countered, Normal),
        (CastMode::Normal, false, StackExit::Countered, Normal),
        (CastMode::Normal, true, StackExit::LeftStack, Normal),
        (CastMode::Normal, false, StackExit::LeftStack, Normal),
        (
            CastMode::Adventure,
            true,
            StackExit::Resolved,
            ExileWithPermission,
        ),
        (
            CastMode::Adventure,
            false,
            StackExit::Resolved,
            ExileWithPermission,
        ),
        (CastMode::Adventure, true, StackExit::Countered, Normal),
        (CastMode::Adventure, false, StackExit::Countered, Normal),
        (CastMode::Adventure, true, StackExit::LeftStack, Normal),
        (CastMode::Adventure, false, StackExit::LeftStack, Normal),
        (
            CastMode::Omen,
            true,
            StackExit::Resolved,
            ShuffleIntoLibrary,
        ),
        (
            CastMode::Omen,
            false,
            StackExit::Resolved,
            ShuffleIntoLibrary,
        ),
        (CastMode::Omen, true, StackExit::Countered, Normal),
        (CastMode::Omen, false, StackExit::Countered, Normal),
        (CastMode::Omen, true, StackExit::LeftStack, Normal),
        (CastMode::Omen, false, StackExit::LeftStack, Normal),
    ];
    for (mode, permanent, exit, dest) in cases {
        let expected = expected_destination(mode, permanent, &exit);
        assert_eq!(expected, dest, "oracle {mode:?} {permanent}");
        assert_eq!(
            spell_destination(mode, permanent, exit),
            dest,
            "{mode:?} {permanent}"
        );
    }
}

/// REQ-OBJ-002: an Adventure exiled on resolution may be cast again but not as an Adventure
/// (CR 716.3d).
#[test]
fn req_obj_002_adventure_exile_then_recast() {
    let adv = support::sample(LayoutBehavior::Adventurer);
    assert!(cast_modes(&adv, CastPermission::Normal).contains(&CastMode::Adventure));
    assert_eq!(
        spell_destination(CastMode::Adventure, false, StackExit::Resolved),
        SpellDestination::ExileWithPermission
    );
    let later = cast_modes(&adv, CastPermission::ExiledNotAsAdventure);
    assert_eq!(later, vec![CastMode::Normal]);
    assert!(!later.contains(&CastMode::Adventure));
}

/// REQ-OBJ-002 (R3): identical inputs give identical outputs (CR 716.3, 721.3d).
#[test]
fn req_obj_002_cast_modes_determinism() {
    let adv = support::sample(LayoutBehavior::Adventurer);
    assert_eq!(
        cast_modes(&adv, CastPermission::Normal),
        cast_modes(&adv, CastPermission::Normal)
    );
    assert_eq!(cast_choice(CastMode::Omen), cast_choice(CastMode::Omen));
    assert_eq!(
        spell_destination(CastMode::Omen, true, StackExit::Resolved),
        spell_destination(CastMode::Omen, true, StackExit::Resolved)
    );
}
