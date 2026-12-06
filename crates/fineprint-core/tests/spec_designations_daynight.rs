// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Black-box spec tests for day and night (`fineprint_core::designations`; REQ-SUB-003),
//! written from the #62 FP-060 brief only: the pure untap-step check (CR 502.2, CR 732.2),
//! applying it, setting day or night directly (CR 732.1) and the daybound/nightbound check
//! (CR 702.145d, CR 702.145g).

mod spec_designations_support;

use spec_designations_support::*;

use DayNight::{Day, Neither, Night};

// REQ-SUB-003, CR 732.2a, CR 732.2b, CR 732.2c, CR 502.2: the truth table of the check for a
// single previous active player with 0, 1 and 2 spells, and an empty slice (counts as 0).
#[test]
fn req_sub_003_day_night_check_single_player_table() {
    assert_eq!(dz::DAY_NIGHT, "dayNight");
    let cases: &[(DayNight, &[i64], DayNight)] = &[
        (Day, &[0], Night),
        (Day, &[1], Day),
        (Day, &[2], Day),
        (Day, &[3], Day),
        (Day, &[], Night),
        (Night, &[0], Night),
        (Night, &[1], Night),
        (Night, &[2], Day),
        (Night, &[5], Day),
        (Night, &[], Night),
        (Neither, &[0], Neither),
        (Neither, &[1], Neither),
        (Neither, &[2], Neither),
        (Neither, &[], Neither),
    ];
    for (current, spells, want) in cases {
        assert_eq!(
            dz::day_night_check(*current, spells),
            *want,
            "{current:?} with {spells:?}"
        );
    }
}

// REQ-SUB-003, CR 732.2a, CR 732.2b (shared team turns): day becomes night only if no member
// cast a spell; night becomes day if ANY member cast two or more.
#[test]
fn req_sub_003_day_night_check_team_slices() {
    let cases: &[(DayNight, &[i64], DayNight)] = &[
        (Day, &[0, 0], Night),
        (Day, &[0, 1], Day),
        (Day, &[1, 0], Day),
        (Day, &[0, 0, 0], Night),
        (Night, &[0, 2], Day),
        (Night, &[2, 0], Day),
        (Night, &[1, 1], Night),
        (Night, &[1, 1, 1], Night),
        (Night, &[1, 3, 0], Day),
        (Neither, &[0, 0], Neither),
        (Neither, &[2, 2], Neither),
    ];
    for (current, spells, want) in cases {
        assert_eq!(
            dz::day_night_check(*current, spells),
            *want,
            "{current:?} with {spells:?}"
        );
    }
}

// REQ-SUB-003, CR 502.2, CR 732.1a: the untap-step check changes day to night, records the
// change and reports it.
#[test]
fn req_sub_003_apply_untap_check_day_becomes_night() {
    let mut h = DHost::new(&[P1, P2]);
    h.day_night = Day;
    assert!(dz::apply_untap_day_night_check(&mut h, &[0]));
    assert_eq!(h.day_night, Night);
    assert_eq!(
        h.log,
        vec![
            Call::SetDayNight(Night),
            Call::Record(DesignationChange::DayNight {
                from: Day,
                to: Night
            }),
        ]
    );
}

// REQ-SUB-003, CR 502.2, CR 732.1a: night becomes day after two spells.
#[test]
fn req_sub_003_apply_untap_check_night_becomes_day() {
    let mut h = DHost::new(&[P1, P2]);
    h.day_night = Night;
    assert!(dz::apply_untap_day_night_check(&mut h, &[2]));
    assert_eq!(h.day_night, Day);
    assert_eq!(
        h.records(),
        vec![DesignationChange::DayNight {
            from: Night,
            to: Day
        }]
    );
}

// REQ-SUB-003, CR 502.2, CR 732.2c: no change: false, no setter call, no record.
#[test]
fn req_sub_003_apply_untap_check_no_change() {
    for (current, spells) in [
        (Day, vec![1]),
        (Night, vec![1]),
        (Night, vec![0]),
        (Neither, vec![0]),
        (Neither, vec![]),
    ] {
        let mut h = DHost::new(&[P1, P2]);
        h.day_night = current;
        assert!(!dz::apply_untap_day_night_check(&mut h, &spells));
        assert_eq!(h.day_night, current);
        assert!(h.log.is_empty(), "{current:?} {spells:?}: {:?}", h.log);
    }
}

// REQ-SUB-003, CR 732.1: it becomes day (or night) from neither; the same value again is no
// change; day and night switch.
#[test]
fn req_sub_003_set_day_night_to_changes() {
    let mut h = DHost::new(&[P1, P2]);
    assert_eq!(dz::set_day_night_to(&mut h, Day), Ok(true));
    assert_eq!(h.day_night, Day);
    assert_eq!(dz::set_day_night_to(&mut h, Day), Ok(false));
    assert_eq!(dz::set_day_night_to(&mut h, Night), Ok(true));
    assert_eq!(dz::set_day_night_to(&mut h, Night), Ok(false));
    assert_eq!(dz::set_day_night_to(&mut h, Day), Ok(true));
    assert_eq!(
        h.log,
        vec![
            Call::SetDayNight(Day),
            Call::Record(DesignationChange::DayNight {
                from: Neither,
                to: Day
            }),
            Call::SetDayNight(Night),
            Call::Record(DesignationChange::DayNight {
                from: Day,
                to: Night
            }),
            Call::SetDayNight(Day),
            Call::Record(DesignationChange::DayNight {
                from: Night,
                to: Day
            }),
        ]
    );
    let mut h = DHost::new(&[P1, P2]);
    assert_eq!(dz::set_day_night_to(&mut h, Night), Ok(true));
    assert_eq!(h.day_night, Night);
}

// REQ-SUB-003, CR 732.1: once day or night, the game never becomes neither again; setting
// Neither is an error (also when it already is neither) and changes nothing.
#[test]
fn req_sub_003_set_day_night_to_neither_is_error() {
    for current in [Neither, Day, Night] {
        let mut h = DHost::new(&[P1, P2]);
        h.day_night = current;
        assert!(
            matches!(
                dz::set_day_night_to(&mut h, Neither),
                Err(Interrupt::Error(_))
            ),
            "{current:?}"
        );
        assert_eq!(h.day_night, current);
        assert!(h.log.is_empty());
    }
}

// REQ-SUB-003, CR 702.145d, CR 702.145g: the full table of the daybound/nightbound check over
// every current value and every combination of the three flags.
#[test]
fn req_sub_003_daybound_nightbound_check_table() {
    for current in [Neither, Day, Night] {
        for bits in 0u8..8 {
            let controls_daybound = bits & 1 != 0;
            let controls_nightbound = bits & 2 != 0;
            let daybound_on_battlefield = bits & 4 != 0;
            let want = if current != Neither {
                current
            } else if controls_daybound {
                Day
            } else if controls_nightbound && !daybound_on_battlefield {
                Night
            } else {
                Neither
            };
            assert_eq!(
                dz::daybound_nightbound_check(
                    current,
                    controls_daybound,
                    controls_nightbound,
                    daybound_on_battlefield
                ),
                want,
                "{current:?} daybound={controls_daybound} nightbound={controls_nightbound} \
                 daybound_on_bf={daybound_on_battlefield}"
            );
        }
    }
}

// REQ-SUB-003, CR 702.145d, CR 702.145g: the named key cases.
#[test]
fn req_sub_003_daybound_nightbound_key_cases() {
    assert_eq!(
        dz::daybound_nightbound_check(Neither, true, false, true),
        Day
    );
    assert_eq!(
        dz::daybound_nightbound_check(Neither, true, true, true),
        Day
    );
    assert_eq!(
        dz::daybound_nightbound_check(Neither, false, true, false),
        Night
    );
    assert_eq!(
        dz::daybound_nightbound_check(Neither, false, true, true),
        Neither
    );
    assert_eq!(
        dz::daybound_nightbound_check(Neither, false, false, false),
        Neither
    );
    assert_eq!(
        dz::daybound_nightbound_check(Night, true, false, true),
        Night
    );
    assert_eq!(dz::daybound_nightbound_check(Day, false, true, false), Day);
}

// REQ-SUB-003: DayNight's derived traits (Copy, Ord, Debug) as pinned.
#[test]
fn req_sub_003_day_night_enum_traits() {
    let a = Day;
    let b = a;
    assert_eq!(a, b);
    let mut v = vec![Night, Day, Neither];
    v.sort();
    assert_eq!(v, vec![Neither, Day, Night]);
    let set: std::collections::BTreeSet<DayNight> = v.into_iter().collect();
    assert_eq!(set.len(), 3);
}
