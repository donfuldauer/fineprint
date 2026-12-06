// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Black-box spec tests for speed (`fineprint_core::designations`; REQ-SUB-003,
//! REQ-EVENT-002), written from the #62 FP-060 brief only (CR 702.178, CR 702.179, CR 603.4).

mod spec_designations_support;

use spec_designations_support::*;

fn changed(p: PlayerId, from: Option<i64>, to: i64) -> Call {
    Call::Record(DesignationChange::SpeedChanged {
        player: p,
        from,
        to,
    })
}

fn speed_trig(p: PlayerId) -> PendingTrigger {
    expected_trigger(SourcelessAbility::Speed, p, p, &[])
}

// REQ-SUB-003, CR 702.179b, CR 702.179c: a player with no speed told to increase it by N gets
// speed N; the change is recorded after the setter, and the sourceless speed trigger is
// registered (CR 702.179d).
#[test]
fn req_sub_003_speed_increase_from_none() {
    let mut h = DHost::new(&[P1, P2]);
    assert_eq!(dz::MAX_SPEED, 4);
    assert_eq!(dz::increase_speed(&mut h, P1, 2), Some(2));
    assert_eq!(h.speed.get(&P1), Some(&2));
    assert_eq!(
        h.log,
        vec![Call::SetSpeed(P1, Some(2)), changed(P1, None, 2)]
    );
    assert!(h.sourceless.is_registered(P1, SourcelessKind::Speed));
    assert!(!h.sourceless.is_registered(P2, SourcelessKind::Speed));
}

// REQ-SUB-003, CR 702.179d: increases add up.
#[test]
fn req_sub_003_speed_additive() {
    let mut h = DHost::new(&[P1, P2]);
    assert_eq!(dz::increase_speed(&mut h, P1, 1), Some(1));
    assert_eq!(dz::increase_speed(&mut h, P1, 2), Some(3));
    assert_eq!(
        h.records()[1],
        DesignationChange::SpeedChanged {
            player: P1,
            from: Some(1),
            to: 3
        }
    );
}

// REQ-SUB-003, CR 702.178a, CR 702.179e: speed is capped at 4 (from none and from a value).
#[test]
fn req_sub_003_speed_cap_at_four() {
    let mut h = DHost::new(&[P1, P2]);
    assert_eq!(dz::increase_speed(&mut h, P1, 7), Some(4));
    assert_eq!(
        h.records(),
        vec![DesignationChange::SpeedChanged {
            player: P1,
            from: None,
            to: 4
        }]
    );
    let mut h = DHost::new(&[P1, P2]);
    assert_eq!(dz::increase_speed(&mut h, P2, 3), Some(3));
    assert_eq!(dz::increase_speed(&mut h, P2, 5), Some(4));
    assert_eq!(h.speed.get(&P2), Some(&4));
    let mut h = DHost::new(&[P1, P2]);
    assert_eq!(dz::increase_speed(&mut h, P2, i64::MAX), Some(4));
    assert_eq!(dz::increase_speed(&mut h, P2, i64::MAX), None);
}

// REQ-SUB-003: an amount of zero or less changes nothing.
#[test]
fn req_sub_003_speed_non_positive_amount() {
    for amount in [0, -1, i64::MIN] {
        let mut h = DHost::new(&[P1, P2]);
        assert_eq!(dz::increase_speed(&mut h, P1, amount), None);
        assert!(h.log.is_empty());
        assert_eq!(h.speed.get(&P1), None);
        assert!(!h.sourceless.is_registered(P1, SourcelessKind::Speed));
        h.speed.insert(P1, 2);
        assert_eq!(dz::increase_speed(&mut h, P1, amount), None);
        assert!(h.log.is_empty());
        assert_eq!(h.speed.get(&P1), Some(&2));
    }
}

// REQ-SUB-003, CR 702.179d: already at 4: None, no setter call, no record.
#[test]
fn req_sub_003_speed_already_max() {
    let mut h = DHost::new(&[P1, P2]);
    assert_eq!(dz::increase_speed(&mut h, P1, 4), Some(4));
    let n = h.log.len();
    assert_eq!(dz::increase_speed(&mut h, P1, 1), None);
    assert_eq!(h.log.len(), n);
    assert_eq!(h.speed.get(&P1), Some(&4));
}

// REQ-SUB-003, REQ-EVENT-002, CR 702.179d, CR 113.8: the speed trigger triggers only once each
// turn; again next turn; held and controlled by the player.
#[test]
fn req_sub_003_speed_trigger_once_per_turn() {
    let mut h = DHost::new(&[P1, P2]);
    h.turn = 3;
    assert_eq!(dz::increase_speed(&mut h, P1, 1), Some(1));
    let n = h.log.len();
    assert_eq!(dz::speed_trigger(&mut h, P1), Some(speed_trig(P1)));
    assert_eq!(h.log_since(n), vec![Call::SetLastSpeedTurn(P1, 3)]);
    assert_eq!(dz::speed_trigger(&mut h, P1), None, "same turn");
    h.turn = 4;
    let t = dz::speed_trigger(&mut h, P1).expect("next turn");
    assert_eq!(t.ability_id, "sourceless.speed");
    assert_eq!(t.controller, P1);
    assert_eq!(t.source, None);
    assert_eq!(h.last_speed_turn.get(&P1), Some(&4));
}

// REQ-SUB-003, CR 702.179d: no trigger with no speed, speed 0 or speed 4 (the intervening
// "if your speed is less than 4", CR 603.4); a non-firing check does not use up the turn.
#[test]
fn req_sub_003_speed_trigger_not_at_none_zero_or_max() {
    let mut h = DHost::new(&[P1, P2]);
    assert_eq!(dz::speed_trigger(&mut h, P1), None, "no speed");
    h.speed.insert(P1, 0);
    dz::sync_speed_registration(&mut h, P1);
    assert_eq!(dz::speed_trigger(&mut h, P1), None, "speed 0");
    let mut h = DHost::new(&[P1, P2]);
    assert_eq!(dz::increase_speed(&mut h, P1, 4), Some(4));
    let n = h.log.len();
    assert_eq!(dz::speed_trigger(&mut h, P1), None, "max speed");
    assert_eq!(h.log.len(), n, "no last-turn mark when it does not fire");
    assert_eq!(h.last_speed_turn.get(&P1), None);
}

// REQ-SUB-003, CR 702.179d: each player's once-per-turn mark is their own.
#[test]
fn req_sub_003_speed_trigger_per_player() {
    let mut h = DHost::new(&[P1, P2]);
    assert_eq!(dz::increase_speed(&mut h, P1, 1), Some(1));
    assert_eq!(dz::increase_speed(&mut h, P2, 2), Some(2));
    assert_eq!(dz::speed_trigger(&mut h, P1), Some(speed_trig(P1)));
    assert_eq!(dz::speed_trigger(&mut h, P2), Some(speed_trig(P2)));
    assert_eq!(dz::speed_trigger(&mut h, P1), None);
}

// REQ-SUB-003, CR 702.179d, CR 603.4: resolving re-checks "if your speed is less than 4":
// speed raised to 4 between triggering and resolving: nothing happens.
#[test]
fn req_sub_003_resolve_speed_trigger_rechecks() {
    let mut h = DHost::new(&[P1, P2]);
    assert_eq!(dz::increase_speed(&mut h, P1, 3), Some(3));
    assert!(dz::speed_trigger(&mut h, P1).is_some());
    assert_eq!(dz::increase_speed(&mut h, P1, 1), Some(4));
    let n = h.log.len();
    assert_eq!(dz::resolve_speed_trigger(&mut h, P1), None);
    assert_eq!(h.log.len(), n);
    assert_eq!(h.speed.get(&P1), Some(&4));
}

// REQ-SUB-003, CR 702.179d: resolving with speed below 4 increases it by 1.
#[test]
fn req_sub_003_resolve_speed_trigger_increases() {
    let mut h = DHost::new(&[P1, P2]);
    assert_eq!(dz::increase_speed(&mut h, P2, 2), Some(2));
    assert!(dz::speed_trigger(&mut h, P2).is_some());
    let n = h.log.len();
    assert_eq!(dz::resolve_speed_trigger(&mut h, P2), Some(3));
    assert_eq!(
        h.log_since(n),
        vec![Call::SetSpeed(P2, Some(3)), changed(P2, Some(2), 3)]
    );
    // No speed at resolution (e.g. removed): nothing.
    let mut h = DHost::new(&[P1, P2]);
    assert_eq!(dz::resolve_speed_trigger(&mut h, P1), None);
    assert!(h.log.is_empty());
}

// REQ-SUB-003, CR 702.179d, SBA 704.5aa (sets speed to 1): speed set outside this module then
// synced registers the trigger; no speed unregisters it.
#[test]
fn req_sub_003_speed_registration_sync() {
    let mut h = DHost::new(&[P1, P2]);
    h.speed.insert(P1, 1);
    assert!(!h.sourceless.is_registered(P1, SourcelessKind::Speed));
    dz::sync_speed_registration(&mut h, P1);
    assert!(h.sourceless.is_registered(P1, SourcelessKind::Speed));
    assert_eq!(dz::speed_trigger(&mut h, P1), Some(speed_trig(P1)));
    h.speed.remove(&P1);
    dz::sync_speed_registration(&mut h, P1);
    assert!(!h.sourceless.is_registered(P1, SourcelessKind::Speed));
    h.speed.insert(P1, 0);
    dz::sync_speed_registration(&mut h, P1);
    assert!(!h.sourceless.is_registered(P1, SourcelessKind::Speed));
    h.speed.insert(P1, 4);
    dz::sync_speed_registration(&mut h, P1);
    assert!(h.sourceless.is_registered(P1, SourcelessKind::Speed));
    assert_eq!(h.holders(SourcelessKind::Speed), vec![P1]);
}

// REQ-SUB-003, CR 702.179f, CR 702.178a: no speed reads as 0 for effects; max speed is 4.
#[test]
fn req_sub_003_speed_for_effects_and_max() {
    let mut h = DHost::new(&[P1, P2]);
    assert_eq!(dz::speed_for_effects(&h, P1), 0);
    assert!(!dz::has_max_speed(&h, P1));
    for (v, max) in [(1, false), (2, false), (3, false), (4, true)] {
        h.speed.insert(P1, v);
        assert_eq!(dz::speed_for_effects(&h, P1), v);
        assert_eq!(dz::has_max_speed(&h, P1), max);
    }
}
