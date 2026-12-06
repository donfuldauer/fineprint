// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Black-box spec tests for the initiative (`fineprint_core::designations`; REQ-SUB-003,
//! REQ-EVENT-002), written from the #62 FP-060 brief only. Driven through the synthetic
//! `DHost` (docs/DECISIONS.md "#62 FP-060 tester - No .pzl scenarios; synthetic
//! DesignationHost").

mod spec_designations_support;

use spec_designations_support::*;

fn taken(holder: PlayerId) -> PendingTrigger {
    expected_trigger(SourcelessAbility::InitiativeTaken, holder, holder, &[])
}

fn records_of(calls: &[Call]) -> Vec<DesignationChange> {
    calls
        .iter()
        .filter_map(|c| match c {
            Call::Record(r) => Some(r.clone()),
            _ => None,
        })
        .collect()
}

// REQ-SUB-003, REQ-EVENT-002, CR 727.1, CR 727.2, CR 113.8: taking the initiative from nobody
// sets it, registers the holder, records InitiativeTaken and returns the sourceless "whenever
// a player takes the initiative" trigger controlled by the new holder.
#[test]
fn req_sub_003_initiative_take_from_none() {
    let mut h = DHost::default();
    assert_eq!(dz::INITIATIVE, "initiative");
    let t = dz::take_initiative(&mut h, P1);
    assert_eq!(t, Some(taken(P1)));
    assert_eq!(
        t.as_ref().map(|t| t.ability_id.as_str()),
        Some("sourceless.initiative.taken")
    );
    assert_eq!(h.initiative, Some(P1));
    assert_eq!(h.holders(SourcelessKind::Initiative), vec![P1]);
    assert_eq!(
        h.log,
        vec![
            Call::SetInitiative(Some(P1)),
            Call::Record(DesignationChange::InitiativeTaken { from: None, to: P1 }),
        ]
    );
}

// REQ-SUB-003, CR 727.3: as a player takes the initiative, the player who has it ceases to
// have it; the trigger is controlled by the new holder.
#[test]
fn req_sub_003_initiative_replace() {
    let mut h = DHost::default();
    assert!(dz::take_initiative(&mut h, P1).is_some());
    let n = h.log.len();
    assert_eq!(dz::take_initiative(&mut h, P2), Some(taken(P2)));
    assert_eq!(h.initiative, Some(P2));
    assert_eq!(h.holders(SourcelessKind::Initiative), vec![P2]);
    assert_eq!(
        h.log_since(n),
        vec![
            Call::SetInitiative(Some(P2)),
            Call::Record(DesignationChange::InitiativeTaken {
                from: Some(P1),
                to: P2
            }),
        ]
    );
}

// REQ-SUB-003, CR 727.5: the holder taking the initiative again fires the "takes the
// initiative" trigger and records the take, but creates no second designation or registration.
#[test]
fn req_sub_003_initiative_retake() {
    let mut h = DHost::default();
    assert!(dz::take_initiative(&mut h, P1).is_some());
    let n = h.log.len();
    assert_eq!(dz::take_initiative(&mut h, P1), Some(taken(P1)));
    assert_eq!(h.initiative, Some(P1));
    assert_eq!(h.holders(SourcelessKind::Initiative), vec![P1]);
    assert_eq!(
        records_of(&h.log_since(n)),
        vec![DesignationChange::InitiativeTaken {
            from: Some(P1),
            to: P1
        }]
    );
    // Whatever setter calls a retake makes, none sets a different holder.
    for c in h.log_since(n) {
        if let Call::SetInitiative(to) = c {
            assert_eq!(to, Some(P1));
        }
    }
}

// REQ-SUB-003, REQ-EVENT-002, CR 727.2: "At the beginning of the upkeep of the player who has
// the initiative, that player ventures into Undercity": only for the holder's upkeep.
#[test]
fn req_sub_003_initiative_upkeep_trigger() {
    let mut h = DHost::default();
    assert_eq!(dz::initiative_upkeep_trigger(&h, P1), None, "nobody has it");
    assert!(dz::take_initiative(&mut h, P1).is_some());
    let t = dz::initiative_upkeep_trigger(&h, P1);
    assert_eq!(
        t,
        Some(expected_trigger(
            SourcelessAbility::InitiativeUpkeep,
            P1,
            P1,
            &[]
        ))
    );
    assert_eq!(
        t.map(|t| t.ability_id),
        Some("sourceless.initiative.upkeep".to_owned())
    );
    assert_eq!(dz::initiative_upkeep_trigger(&h, P2), None);
}

// REQ-SUB-003, REQ-EVENT-002, CR 727.2: "Whenever one or more creatures a player controls deal
// combat damage to the player who has the initiative, the controller of those creatures takes
// the initiative": one trigger per distinct damaging player, ascending, held and controlled by
// the damaged holder.
#[test]
fn req_sub_003_initiative_combat_damage_triggers_distinct_ascending() {
    let mut h = DHost::new(&[P1, P2, P3]);
    assert!(dz::take_initiative(&mut h, P1).is_some());
    let got = dz::initiative_combat_damage_triggers(&h, P1, &[P3, P2, P3, P2]);
    let want: Vec<PendingTrigger> = [P2, P3]
        .iter()
        .map(|p| {
            expected_trigger(
                SourcelessAbility::InitiativeCombatDamage,
                P1,
                P1,
                &[("creatureController", *p)],
            )
        })
        .collect();
    assert_eq!(got, want);
    assert_eq!(got[0].ability_id, "sourceless.initiative.combat_damage");
    // Not the holder: nothing.
    assert!(dz::initiative_combat_damage_triggers(&h, P2, &[P1]).is_empty());
    assert!(dz::initiative_combat_damage_triggers(&h, P1, &[]).is_empty());
}

// REQ-SUB-003, CR 727.2: nobody has the initiative: no combat-damage trigger.
#[test]
fn req_sub_003_initiative_combat_damage_nobody() {
    let h = DHost::default();
    assert!(dz::initiative_combat_damage_triggers(&h, P1, &[P2]).is_empty());
}

// REQ-SUB-003, REQ-EVENT-002, CR 727.2, CR 727.3, CR 701.49d: the resolve chain combat damage
// -> take_initiative -> the returned "takes" trigger (controlled by the taker) -> the taker
// ventures into Undercity (the host is asked for dungeons with the quality "Undercity").
#[test]
fn req_sub_003_initiative_resolve_chain_ventures_into_undercity() {
    let mut h = DHost::default();
    assert_eq!(dz::UNDERCITY, "Undercity");
    assert!(dz::take_initiative(&mut h, P1).is_some());
    let combat = dz::initiative_combat_damage_triggers(&h, P1, &[P2]);
    assert_eq!(combat.len(), 1);
    let Some(EventField::Player(taker)) = combat[0].bindings.get("creatureController").cloned()
    else {
        panic!("creatureController binding missing");
    };
    assert_eq!(taker, P2);
    let n = h.log.len();
    let t = dz::resolve_initiative_combat_damage(&mut h, taker);
    assert_eq!(t, Some(taken(P2)));
    assert_eq!(h.initiative, Some(P2));
    assert_eq!(h.holders(SourcelessKind::Initiative), vec![P2]);
    assert_eq!(
        records_of(&h.log_since(n)),
        vec![DesignationChange::InitiativeTaken {
            from: Some(P1),
            to: P2
        }]
    );
    let t = t.expect("trigger");
    let r = drive(
        h,
        move |h: &mut DHost, c: &mut ChoiceContext<'_>| {
            dz::resolve_initiative_venture(h, c, &EvalContext::new(t.controller), t.controller)
        },
        &[],
    );
    r.value();
    assert_eq!(r.queries(), vec![(P2, Some("Undercity".to_owned()))]);
    assert_eq!(
        r.calls(),
        vec![
            Call::Record(DesignationChange::Venture { player: P2 }),
            Call::PutDungeon(P2, UNDERCITY_LIKE.to_owned(), "room_1".to_owned()),
            Call::Record(DesignationChange::DungeonEntered {
                player: P2,
                dungeon: UNDERCITY_LIKE.to_owned(),
                room: "room_1".to_owned(),
            }),
        ]
    );
}

// REQ-SUB-003, CR 727.2: the upkeep trigger's resolution also ventures into Undercity.
#[test]
fn req_sub_003_initiative_upkeep_resolution_ventures_into_undercity() {
    let mut h = DHost::default();
    assert!(dz::take_initiative(&mut h, P1).is_some());
    let t = dz::initiative_upkeep_trigger(&h, P1).expect("fires");
    let r = drive(
        h,
        move |h: &mut DHost, c: &mut ChoiceContext<'_>| {
            dz::resolve_initiative_venture(h, c, &EvalContext::new(t.controller), t.controller)
        },
        &[],
    );
    r.value();
    assert_eq!(r.queries(), vec![(P1, Some("Undercity".to_owned()))]);
    assert_eq!(
        r.after.progress.get(&P1),
        Some(&(UNDERCITY_LIKE.to_owned(), "room_1".to_owned()))
    );
}
