// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Spec tests for mutate casting and merging of `fineprint_core::layouts::actions`
//! (REQ-OBJ-002). Black-box: written from the work-item brief only; every card is synthetic (R5).
//!
//! A mutating creature spell targets a non-Human creature with the same owner (CR 702.140a); an
//! illegal target makes it a creature spell (CR 702.140b); a legal one merges over or under it
//! (CR 702.140c, 731.2) into one object whose topmost component supplies the characteristics
//! (CR 731.2a) and which has all abilities of every component (CR 702.140e); it mutates only on a
//! merge (CR 702.140d); leaving the battlefield, one object and every component move (CR 731.3).

#[path = "spec_layouts_composite_support.rs"]
mod composite;

use composite::support::{self, ability, chars, creature, def, strings};
use composite::{merge_base_def, merge_base_main, mutant_def, mutant_main, with_ids};
use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_core::layouts::actions::{
    MutateError, MutateResolution, MutateTarget, can_target_for_mutate, first_mutation,
    leaves_as_components, mutate_merge, mutate_resolution, mutates_trigger,
};
use fineprint_core::layouts::{LayoutQuery, MergeSide, MergedComponent, MergedPermanent};
use fineprint_core::objects::Characteristics;
use fineprint_core::zones::ZoneKind;
use fineprint_dsl::card::{AbilityAST, CardDefinitionDSL, CardFaceDSL, FaceKind, LayoutBehavior};

const P1: PlayerId = PlayerId::new(1);
const P2: PlayerId = PlayerId::new(2);

fn v() -> &'static fineprint_dsl::vocab::RulesVocabulary {
    support::vocab()
}

/// A third NORMAL creature: `{G}` 2/1 Elf with its own ability.
fn extra_main() -> CardFaceDSL {
    CardFaceDSL {
        subtypes: strings(&["Elf"]),
        abilities: vec![ability("test.merge_extra", 1)],
        ..creature(FaceKind::Main, "test.merge_extra", "{G}", 2, 1)
    }
}

fn extra_def() -> CardDefinitionDSL {
    with_ids(
        def(LayoutBehavior::Normal, vec![extra_main()]),
        "test.merge_extra",
        None,
    )
}

fn comp(d: &CardDefinitionDSL) -> MergedComponent<'_> {
    MergedComponent {
        def: d,
        query: LayoutQuery::new(ZoneKind::Battlefield),
        is_token: false,
        face_up: true,
    }
}

fn ids(cs: &[MergedComponent]) -> Vec<String> {
    cs.iter().map(|c| c.def.card_def_id.clone()).collect()
}

/// The expected base characteristics of a mutated permanent: `top`'s, with the abilities of
/// every face in `faces` (top to bottom) (CR 731.2a, 702.140e).
fn mutated(top: &CardFaceDSL, faces: &[CardFaceDSL]) -> Characteristics {
    let abilities: Vec<AbilityAST> = faces.iter().flat_map(|f| f.abilities.clone()).collect();
    Characteristics {
        abilities,
        ..chars(top)
    }
}

fn target() -> MutateTarget {
    MutateTarget {
        object: ObjectId::new(5),
        on_battlefield: true,
        is_creature: true,
        is_human: false,
        owner: P1,
    }
}

/// The brief's order for `can_target_for_mutate`: the reference oracle (CR 702.140a).
fn expected_target(t: &MutateTarget, owner: PlayerId) -> Result<(), MutateError> {
    if !t.on_battlefield {
        return Err(MutateError::NotOnBattlefield);
    }
    if !t.is_creature {
        return Err(MutateError::NotCreature);
    }
    if t.is_human {
        return Err(MutateError::Human);
    }
    if t.owner != owner {
        return Err(MutateError::OwnerMismatch);
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// targeting and resolution
// ---------------------------------------------------------------------------------------------

/// REQ-OBJ-002: a mutating spell targets a non-Human creature with the same owner; each fault
/// and the stated order (CR 702.140a).
#[test]
fn req_obj_002_mutate_target_errors_in_order() {
    assert_eq!(can_target_for_mutate(&target(), P1), Ok(()));
    let t = MutateTarget {
        on_battlefield: false,
        ..target()
    };
    assert_eq!(
        can_target_for_mutate(&t, P1),
        Err(MutateError::NotOnBattlefield)
    );
    let t = MutateTarget {
        is_creature: false,
        ..target()
    };
    assert_eq!(can_target_for_mutate(&t, P1), Err(MutateError::NotCreature));
    let t = MutateTarget {
        is_human: true,
        ..target()
    };
    assert_eq!(can_target_for_mutate(&t, P1), Err(MutateError::Human));
    assert_eq!(
        can_target_for_mutate(&target(), P2),
        Err(MutateError::OwnerMismatch)
    );
    // Adjacent pairs.
    let t = MutateTarget {
        on_battlefield: false,
        is_creature: false,
        ..target()
    };
    assert_eq!(
        can_target_for_mutate(&t, P1),
        Err(MutateError::NotOnBattlefield)
    );
    let t = MutateTarget {
        is_creature: false,
        is_human: true,
        ..target()
    };
    assert_eq!(can_target_for_mutate(&t, P1), Err(MutateError::NotCreature));
    let t = MutateTarget {
        is_human: true,
        ..target()
    };
    assert_eq!(can_target_for_mutate(&t, P2), Err(MutateError::Human));
    // Exhaustive.
    for bits in 0u8..16 {
        let t = MutateTarget {
            object: ObjectId::new(5),
            on_battlefield: bits & 1 == 0,
            is_creature: bits & 2 == 0,
            is_human: bits & 4 != 0,
            owner: if bits & 8 != 0 { P2 } else { P1 },
        };
        for owner in [P1, P2] {
            assert_eq!(
                can_target_for_mutate(&t, owner),
                expected_target(&t, owner),
                "{t:?} {owner:?}"
            );
        }
    }
}

/// REQ-OBJ-002: an illegal target makes it a creature spell; a legal one merges on the side the
/// controller chose (CR 702.140b, 702.140c).
#[test]
fn req_obj_002_mutate_resolution() {
    for side in [MergeSide::Over, MergeSide::Under] {
        assert_eq!(
            mutate_resolution(false, side),
            MutateResolution::CreatureSpell
        );
        assert_eq!(
            mutate_resolution(true, side),
            MutateResolution::Merge { side }
        );
    }
}

/// REQ-OBJ-002: "whenever a creature mutates" triggers only on a merge (CR 702.140d).
#[test]
fn req_obj_002_mutate_trigger_only_on_merge() {
    assert!(mutates_trigger(&MutateResolution::Merge {
        side: MergeSide::Over
    }));
    assert!(mutates_trigger(&MutateResolution::Merge {
        side: MergeSide::Under
    }));
    assert!(!mutates_trigger(&MutateResolution::CreatureSpell));
    for legal in [false, true] {
        for side in [MergeSide::Over, MergeSide::Under] {
            assert_eq!(mutates_trigger(&mutate_resolution(legal, side)), legal);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// merging
// ---------------------------------------------------------------------------------------------

/// REQ-OBJ-002: the first mutation over a creature puts the spell on top; under puts the
/// target on top; the result is mutated, with the top's characteristics and every component's
/// abilities (CR 702.140c, 702.140e, 731.2, 731.2a).
#[test]
fn req_obj_002_first_mutation_both_sides() {
    let (m, b) = (mutant_def(), merge_base_def());
    let over = first_mutation(comp(&b), comp(&m), MergeSide::Over).expect("two components");
    assert_eq!(
        ids(over.components()),
        vec!["test.mutant", "test.merge_base"]
    );
    assert_eq!(over.object_count(), 1);
    assert_eq!(
        over.base_characteristics(v()),
        Ok(mutated(&mutant_main(), &[mutant_main(), merge_base_main()]))
    );
    let under = first_mutation(comp(&b), comp(&m), MergeSide::Under).expect("two components");
    assert_eq!(
        ids(under.components()),
        vec!["test.merge_base", "test.mutant"]
    );
    assert_eq!(under.object_count(), 1);
    assert_eq!(
        under.base_characteristics(v()),
        Ok(mutated(
            &merge_base_main(),
            &[merge_base_main(), mutant_main()]
        ))
    );
}

/// REQ-OBJ-002: mutating onto an existing merged permanent, over and under: the top supplies
/// the characteristics, every component's abilities are present, the permanent is mutated even
/// if it was not before, and the input permanent is unchanged (CR 702.140c, 702.140e, 731.2a,
/// 731.2b, 731.2c).
#[test]
fn req_obj_002_mutate_merge_over_and_under() {
    let (m, b, e) = (mutant_def(), merge_base_def(), extra_def());
    // A merged permanent that is not (yet) mutated: only its top's abilities.
    let perm = MergedPermanent::new(vec![comp(&b), comp(&e)], false).expect("two components");
    assert_eq!(
        perm.base_characteristics(v()),
        Ok(chars(&merge_base_main()))
    );

    let over = mutate_merge(&perm, comp(&m), MergeSide::Over);
    assert_eq!(
        ids(over.components()),
        vec!["test.mutant", "test.merge_base", "test.merge_extra"]
    );
    assert_eq!(over.object_count(), 1);
    assert_eq!(
        over.base_characteristics(v()),
        Ok(mutated(
            &mutant_main(),
            &[mutant_main(), merge_base_main(), extra_main()]
        ))
    );

    let under = mutate_merge(&perm, comp(&m), MergeSide::Under);
    assert_eq!(
        ids(under.components()),
        vec!["test.merge_base", "test.merge_extra", "test.mutant"]
    );
    assert_eq!(
        under.base_characteristics(v()),
        Ok(mutated(
            &merge_base_main(),
            &[merge_base_main(), extra_main(), mutant_main()]
        ))
    );

    // The input permanent is unchanged.
    assert_eq!(
        ids(perm.components()),
        vec!["test.merge_base", "test.merge_extra"]
    );
    assert_eq!(
        perm.base_characteristics(v()),
        Ok(chars(&merge_base_main()))
    );
}

/// REQ-OBJ-002: two mutations in both orders (over then under, under then over) stack
/// components as chosen (CR 702.140c, 731.2).
#[test]
fn req_obj_002_mutate_merge_both_orders() {
    let (m, b, e) = (mutant_def(), merge_base_def(), extra_def());
    let first = first_mutation(comp(&b), comp(&m), MergeSide::Over).expect("two components");
    let ou = mutate_merge(&first, comp(&e), MergeSide::Under);
    assert_eq!(
        ids(ou.components()),
        vec!["test.mutant", "test.merge_base", "test.merge_extra"]
    );
    let first = first_mutation(comp(&b), comp(&m), MergeSide::Under).expect("two components");
    let uo = mutate_merge(&first, comp(&e), MergeSide::Over);
    assert_eq!(
        ids(uo.components()),
        vec!["test.merge_extra", "test.merge_base", "test.mutant"]
    );
    assert_eq!(
        uo.base_characteristics(v()),
        Ok(mutated(
            &extra_main(),
            &[extra_main(), merge_base_main(), mutant_main()]
        ))
    );
}

/// REQ-OBJ-002: a mutated permanent leaving the battlefield is one object and every component,
/// in `components_leaving()` order (CR 731.3).
#[test]
fn req_obj_002_mutated_leaves_as_components() {
    let (m, b, e) = (mutant_def(), merge_base_def(), extra_def());
    let first = first_mutation(comp(&b), comp(&m), MergeSide::Over).expect("two components");
    let perm = mutate_merge(&first, comp(&e), MergeSide::Under);
    let leave = leaves_as_components(&perm);
    assert_eq!(leave.objects_leaving, 1);
    assert_eq!(ids(&leave.components), ids(&perm.components_leaving()));
    assert_eq!(leave.components.len(), 3);
    let two = leaves_as_components(&first);
    assert_eq!(two.objects_leaving, 1);
    assert_eq!(ids(&two.components), vec!["test.mutant", "test.merge_base"]);
}

/// REQ-OBJ-002 (R3): identical inputs give identical outputs (CR 702.140a, 702.140c).
#[test]
fn req_obj_002_mutate_determinism() {
    assert_eq!(
        can_target_for_mutate(&target(), P2),
        can_target_for_mutate(&target(), P2)
    );
    assert_eq!(
        mutate_resolution(true, MergeSide::Under),
        mutate_resolution(true, MergeSide::Under)
    );
    let (m, b) = (mutant_def(), merge_base_def());
    let x = first_mutation(comp(&b), comp(&m), MergeSide::Over).expect("two components");
    let y = first_mutation(comp(&b), comp(&m), MergeSide::Over).expect("two components");
    assert_eq!(ids(x.components()), ids(y.components()));
    assert_eq!(x.base_characteristics(v()), y.base_characteristics(v()));
}
