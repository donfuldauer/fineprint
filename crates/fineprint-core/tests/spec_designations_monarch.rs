// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Black-box spec tests for the monarch (`fineprint_core::designations`; REQ-SUB-003,
//! REQ-EVENT-002), written from the #62 FP-060 brief only. Driven through the synthetic
//! `DHost` (docs/DECISIONS.md "#62 FP-060 tester - No .pzl scenarios; synthetic
//! DesignationHost").

mod spec_designations_support;

use spec_designations_support::*;

// REQ-SUB-003, CR 726.1, CR 726.3: a player becomes the monarch where there was none; the
// holder is registered for the monarch's sourceless triggers (CR 726.2, CR 113.8).
#[test]
fn req_sub_003_monarch_gain_from_none() {
    let mut h = DHost::default();
    assert_eq!(dz::MONARCH, "monarch");
    assert!(dz::become_monarch(&mut h, P1));
    assert_eq!(h.monarch, Some(P1));
    assert_eq!(h.holders(SourcelessKind::Monarch), vec![P1]);
    assert_eq!(
        h.log,
        vec![
            Call::SetMonarch(Some(P1)),
            Call::Record(DesignationChange::Monarch { from: None, to: P1 }),
        ]
    );
}

// REQ-SUB-003, CR 726.3: as a player becomes the monarch, the current monarch ceases to be
// the monarch; only one registration remains.
#[test]
fn req_sub_003_monarch_replacement() {
    let mut h = DHost::default();
    assert!(dz::become_monarch(&mut h, P1));
    let n = h.log.len();
    assert!(dz::become_monarch(&mut h, P2));
    assert_eq!(h.monarch, Some(P2));
    assert_eq!(h.holders(SourcelessKind::Monarch), vec![P2]);
    assert!(!h.sourceless.is_registered(P1, SourcelessKind::Monarch));
    assert_eq!(
        h.log_since(n),
        vec![
            Call::SetMonarch(Some(P2)),
            Call::Record(DesignationChange::Monarch {
                from: Some(P1),
                to: P2
            }),
        ]
    );
}

// REQ-SUB-003, CR 726.3, CR 603.2e: becoming the monarch again while already the monarch
// changes nothing: false, no record, no registration change.
#[test]
fn req_sub_003_monarch_repeat_is_noop() {
    let mut h = DHost::default();
    assert!(dz::become_monarch(&mut h, P1));
    let before_log = h.log.clone();
    let before_reg = h.sourceless.clone();
    assert!(!dz::become_monarch(&mut h, P1));
    assert_eq!(h.log, before_log);
    assert_eq!(h.sourceless, before_reg);
    assert_eq!(h.monarch, Some(P1));
}

// REQ-SUB-003, REQ-EVENT-002, CR 726.2, CR 113.8: "At the beginning of the monarch's end step,
// that player draws a card": sourceless, controlled by the monarch, only for the monarch's
// end step.
#[test]
fn req_sub_003_monarch_end_step_trigger() {
    let mut h = DHost::default();
    assert_eq!(dz::monarch_end_step_trigger(&h, P1), None, "no monarch yet");
    assert!(dz::become_monarch(&mut h, P1));
    assert_eq!(
        dz::monarch_end_step_trigger(&h, P1),
        Some(expected_trigger(
            SourcelessAbility::MonarchEndStep,
            P1,
            P1,
            &[]
        ))
    );
    let t = dz::monarch_end_step_trigger(&h, P1).expect("fires");
    assert_eq!(t.ability_id, "sourceless.monarch.end_step");
    assert_eq!(t.source, None);
    assert!(!t.optional);
    assert_eq!(
        dz::monarch_end_step_trigger(&h, P2),
        None,
        "not the monarch's"
    );
}

// REQ-SUB-003, REQ-EVENT-002, CR 726.2: "Whenever a creature deals combat damage to the
// monarch, its controller becomes the monarch": one trigger per creature (entry), in order,
// held and controlled by the monarch, binding the creature's controller.
#[test]
fn req_sub_003_monarch_combat_damage_triggers() {
    let mut h = DHost::default();
    assert!(dz::become_monarch(&mut h, P1));
    let got = dz::monarch_combat_damage_triggers(&h, P1, &[P2, P2]);
    let want = expected_trigger(
        SourcelessAbility::MonarchCombatDamage,
        P1,
        P1,
        &[("creatureController", P2)],
    );
    assert_eq!(got, vec![want.clone(), want]);
    assert_eq!(got[0].ability_id, "sourceless.monarch.combat_damage");
    // Damage to a player who is not the monarch triggers nothing.
    assert!(dz::monarch_combat_damage_triggers(&h, P2, &[P1]).is_empty());
    assert!(dz::monarch_combat_damage_triggers(&h, P1, &[]).is_empty());
}

// REQ-SUB-003, CR 726.2: no monarch, no combat-damage trigger.
#[test]
fn req_sub_003_monarch_combat_damage_no_monarch() {
    let h = DHost::default();
    assert!(dz::monarch_combat_damage_triggers(&h, P1, &[P2]).is_empty());
}

// REQ-SUB-003, CR 726.2: the end-step trigger's resolution draws one card for the holder.
#[test]
fn req_sub_003_monarch_end_step_draws() {
    let mut h = DHost::default();
    assert!(dz::become_monarch(&mut h, P2));
    let r = drive(
        h,
        |h: &mut DHost, c: &mut ChoiceContext<'_>| dz::resolve_monarch_end_step(h, c, P2),
        &[],
    );
    r.value();
    assert_eq!(r.calls(), vec![Call::Draw(P2, 1)]);
}

// REQ-SUB-003, CR 726.2, CR 726.3: the combat-damage trigger's resolution makes the damaging
// creature's controller the monarch, and the old monarch loses it.
#[test]
fn req_sub_003_monarch_combat_damage_resolution() {
    let mut h = DHost::default();
    assert!(dz::become_monarch(&mut h, P1));
    let t = dz::monarch_combat_damage_triggers(&h, P1, &[P2]);
    let Some(EventField::Player(new)) = t[0].bindings.get("creatureController").cloned() else {
        panic!("creatureController binding missing: {t:?}");
    };
    assert_eq!(new, P2);
    let n = h.log.len();
    dz::resolve_monarch_combat_damage(&mut h, new);
    assert_eq!(h.monarch, Some(P2));
    assert_eq!(h.holders(SourcelessKind::Monarch), vec![P2]);
    assert_eq!(
        h.log_since(n),
        vec![
            Call::SetMonarch(Some(P2)),
            Call::Record(DesignationChange::Monarch {
                from: Some(P1),
                to: P2
            }),
        ]
    );
    // The new monarch's end step now triggers, the old one's does not.
    assert!(dz::monarch_end_step_trigger(&h, P2).is_some());
    assert!(dz::monarch_end_step_trigger(&h, P1).is_none());
}

// REQ-SUB-003, CR 726.2: damage by the monarch's own creature resolves to no change.
#[test]
fn req_sub_003_monarch_own_creature_damage_noop() {
    let mut h = DHost::default();
    assert!(dz::become_monarch(&mut h, P1));
    let n = h.log.len();
    dz::resolve_monarch_combat_damage(&mut h, P1);
    assert_eq!(h.log.len(), n);
    assert_eq!(h.monarch, Some(P1));
}
