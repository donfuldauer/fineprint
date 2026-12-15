// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Unit tests of mutate (REQ-OBJ-002; CR 702.140, 731.2, 731.3). Synthetic data only (R5).

use fineprint_dsl::card::{CardDefinitionDSL, LayoutBehavior};

use super::test_support::{ability, creature, o, p, vocab};
use super::*;
use crate::layouts::{LayoutQuery, MergeSide, MergedComponent, MergedPermanent};
use crate::zones::ZoneKind;

fn target() -> MutateTarget {
    MutateTarget {
        object: o(5),
        on_battlefield: true,
        is_creature: true,
        is_human: false,
        owner: p(1),
    }
}

fn comp(d: &CardDefinitionDSL, is_token: bool) -> MergedComponent<'_> {
    MergedComponent {
        def: d,
        query: LayoutQuery::new(ZoneKind::Battlefield),
        is_token,
        face_up: true,
    }
}

fn ids(components: &[MergedComponent<'_>]) -> Vec<String> {
    components
        .iter()
        .map(|c| c.def.card_def_id.clone())
        .collect()
}

// REQ-OBJ-002, CR 702.140a: each target error and the order of adjacent faults.
#[test]
fn req_obj_002_mutate_target_errors_order() {
    let t = target();
    assert_eq!(can_target_for_mutate(&t, p(1)), Ok(()));
    let off = MutateTarget {
        on_battlefield: false,
        is_creature: false,
        ..t
    };
    assert_eq!(
        can_target_for_mutate(&off, p(1)),
        Err(MutateError::NotOnBattlefield)
    );
    let non = MutateTarget {
        is_creature: false,
        is_human: true,
        ..t
    };
    assert_eq!(
        can_target_for_mutate(&non, p(1)),
        Err(MutateError::NotCreature)
    );
    let human = MutateTarget {
        is_human: true,
        ..t
    };
    assert_eq!(can_target_for_mutate(&human, p(2)), Err(MutateError::Human));
    assert_eq!(can_target_for_mutate(&human, p(1)), Err(MutateError::Human));
    assert_eq!(
        can_target_for_mutate(&t, p(2)),
        Err(MutateError::OwnerMismatch)
    );
}

// REQ-OBJ-002, CR 702.140b, 702.140c, 702.140d: illegal target resolves as a creature spell and
// doesn't trigger; legal merges on the chosen side and triggers.
#[test]
fn req_obj_002_mutate_resolution_and_trigger() {
    for side in [MergeSide::Over, MergeSide::Under] {
        let illegal = mutate_resolution(false, side);
        assert_eq!(illegal, MutateResolution::CreatureSpell);
        assert!(!mutates_trigger(&illegal));
        let legal = mutate_resolution(true, side);
        assert_eq!(legal, MutateResolution::Merge { side });
        assert!(mutates_trigger(&legal));
    }
}

// REQ-OBJ-002, CR 702.140c, 702.140e, 731.2, 731.2a: first mutation on both sides; the top
// supplies the characteristics and the permanent has every component's abilities.
#[test]
fn req_obj_002_first_mutation_both_sides() {
    let host = creature("host", LayoutBehavior::Normal, "{1}{G}", 2);
    let spell = creature("spell", LayoutBehavior::Mutate, "{3}{U}", 5);
    for (side, top, want) in [
        (MergeSide::Over, "test.spell", ["test.spell", "test.host"]),
        (MergeSide::Under, "test.host", ["test.host", "test.spell"]),
    ] {
        let m = first_mutation(comp(&host, false), comp(&spell, false), side).unwrap();
        assert_eq!(ids(m.components()), want.to_vec());
        let c = m.base_characteristics(vocab()).unwrap();
        assert!(c.names.contains(top));
        assert_eq!(c.names.len(), 1);
        // CR 702.140e: all abilities (mutated flag set).
        let mut got: Vec<_> = c.abilities.clone();
        got.sort_by(|a, b| format!("{a:?}").cmp(&format!("{b:?}")));
        let mut all = vec![ability("host"), ability("spell")];
        all.sort_by(|a, b| format!("{a:?}").cmp(&format!("{b:?}")));
        assert_eq!(got, all);
        assert_eq!(m.object_count(), 1);
    }
}

// REQ-OBJ-002, CR 702.140c, 702.140e, 731.2, 731.2a, 731.2b, 731.2c: merging onto an existing
// merged permanent Over and Under, in both orders of a two-spell sequence; the result is
// mutated and the input is unchanged.
#[test]
fn req_obj_002_mutate_merge_over_under_both_orders() {
    let host = creature("host", LayoutBehavior::Normal, "{1}{G}", 2);
    let s1 = creature("s1", LayoutBehavior::Mutate, "{2}{U}", 3);
    let s2 = creature("s2", LayoutBehavior::Mutate, "{4}{B}", 6);
    // A merged permanent not flagged mutated: the merge flags it.
    let base = MergedPermanent::new(vec![comp(&host, false), comp(&s1, false)], false).unwrap();
    let before = ids(base.components());
    let over = mutate_merge(&base, comp(&s2, false), MergeSide::Over);
    assert_eq!(
        ids(over.components()),
        vec!["test.s2", "test.host", "test.s1"]
    );
    let under = mutate_merge(&base, comp(&s2, false), MergeSide::Under);
    assert_eq!(
        ids(under.components()),
        vec!["test.host", "test.s1", "test.s2"]
    );
    assert_eq!(ids(base.components()), before);
    for m in [&over, &under] {
        let c = m.base_characteristics(vocab()).unwrap();
        assert_eq!(c.abilities.len(), 3, "mutated: every component's abilities");
        assert_eq!(m.object_count(), 1);
    }
    assert!(
        over.base_characteristics(vocab())
            .unwrap()
            .names
            .contains("test.s2")
    );
    assert!(
        under
            .base_characteristics(vocab())
            .unwrap()
            .names
            .contains("test.host")
    );
    // Both orders: s1 then s2, and s2 then s1, each Over and Under.
    for (first, second) in [(&s1, &s2), (&s2, &s1)] {
        for side1 in [MergeSide::Over, MergeSide::Under] {
            for side2 in [MergeSide::Over, MergeSide::Under] {
                let m1 = first_mutation(comp(&host, false), comp(first, false), side1).unwrap();
                let m2 = mutate_merge(&m1, comp(second, false), side2);
                let mut want = ids(m1.components());
                match side2 {
                    MergeSide::Over => want.insert(0, second.card_def_id.clone()),
                    MergeSide::Under => want.push(second.card_def_id.clone()),
                }
                assert_eq!(ids(m2.components()), want);
                let top = m2.base_characteristics(vocab()).unwrap();
                assert!(top.names.contains(&want[0]));
                assert_eq!(top.abilities.len(), 3);
            }
        }
    }
}

// REQ-OBJ-002, CR 731.2d: a token on top makes the permanent a token.
#[test]
fn req_obj_002_mutate_token_top() {
    let host = creature("host", LayoutBehavior::Normal, "{1}", 1);
    let spell = creature("spell", LayoutBehavior::Mutate, "{2}", 2);
    let m = first_mutation(comp(&host, true), comp(&spell, false), MergeSide::Under).unwrap();
    assert!(m.is_token());
    let m = first_mutation(comp(&host, true), comp(&spell, false), MergeSide::Over).unwrap();
    assert!(!m.is_token());
}

// REQ-OBJ-002, CR 731.3: one permanent leaves; every component moves, top to bottom.
#[test]
fn req_obj_002_leaves_as_components() {
    let host = creature("host", LayoutBehavior::Normal, "{1}", 1);
    let s1 = creature("s1", LayoutBehavior::Mutate, "{2}", 2);
    let s2 = creature("s2", LayoutBehavior::Mutate, "{3}", 3);
    let m1 = first_mutation(comp(&host, false), comp(&s1, false), MergeSide::Over).unwrap();
    let m2 = mutate_merge(&m1, comp(&s2, true), MergeSide::Under);
    let leave = leaves_as_components(&m2);
    assert_eq!(leave.objects_leaving, 1);
    assert_eq!(
        ids(&leave.components),
        vec!["test.s1", "test.host", "test.s2"]
    );
    assert_eq!(ids(&leave.components), ids(&m2.components_leaving()));
    assert!(leave.components[2].is_token);
}
