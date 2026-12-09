// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Unit tests of the station ability and station view (REQ-OBJ-002; CR 702.184, 722.2, 722.4).
//! Synthetic data only (R5).

use super::test_support::{ability, o, p, pt};
use super::*;
use crate::layouts::{LayoutError, StationSymbol, active_station_symbols};
use crate::zones::ZoneKind;

const BF: ZoneKind = ZoneKind::Battlefield;

fn crew(power: i64) -> StationCreature {
    StationCreature {
        object: o(2),
        tapped: false,
        is_creature: true,
        controller: p(1),
        power,
    }
}

fn activate(
    counters: i64,
    c: &StationCreature,
    power_for_station: Option<i64>,
) -> Result<StationActivation, StationError> {
    station_activate(o(1), p(1), BF, counters, c, true, power_for_station)
}

fn symbol(threshold: i64, tag: &str, box_pt: Option<i64>) -> StationSymbol {
    StationSymbol {
        threshold,
        abilities: vec![ability(tag)],
        power_toughness: box_pt.map(|n| (pt(n), pt(n))),
    }
}

// REQ-OBJ-002, CR 702.184a, 702.184c, 722.4: counters equal to power, or the substituted value;
// works with 0 charge counters; 0 adds 0; a negative value adds 0.
#[test]
fn req_obj_002_station_counters() {
    let got = activate(0, &crew(3), None).unwrap();
    assert_eq!(
        got,
        StationActivation {
            creature_tapped: o(2),
            counters_added: 3,
            counters_after: 3
        }
    );
    assert_eq!(activate(5, &crew(3), None).unwrap().counters_after, 8);
    // CR 702.184c: substitution.
    let sub = activate(4, &crew(3), Some(7)).unwrap();
    assert_eq!((sub.counters_added, sub.counters_after), (7, 11));
    let sub0 = activate(4, &crew(3), Some(0)).unwrap();
    assert_eq!((sub0.counters_added, sub0.counters_after), (0, 4));
    // Power 0 is legal.
    let zero = activate(2, &crew(0), None).unwrap();
    assert_eq!((zero.counters_added, zero.counters_after), (0, 2));
    // Negative clamps to 0.
    let neg = activate(2, &crew(-4), None).unwrap();
    assert_eq!((neg.counters_added, neg.counters_after), (0, 2));
    let neg_sub = activate(2, &crew(5), Some(i64::MIN)).unwrap();
    assert_eq!((neg_sub.counters_added, neg_sub.counters_after), (0, 2));
    // Saturation.
    let sat = activate(i64::MAX - 1, &crew(5), None).unwrap();
    assert_eq!((sat.counters_added, sat.counters_after), (5, i64::MAX));
    let sat2 = activate(i64::MAX, &crew(i64::MAX), None).unwrap();
    assert_eq!(sat2.counters_after, i64::MAX);
}

// REQ-OBJ-002, CR 702.184a: each error, and the order of every adjacent pair of faults.
#[test]
fn req_obj_002_station_errors_and_order() {
    let c = crew(2);
    let run = |zone, sorcery, counters, c: &StationCreature| {
        station_activate(o(1), p(1), zone, counters, c, sorcery, None)
    };
    let same = StationCreature { object: o(1), ..c };
    let noncreature = StationCreature {
        is_creature: false,
        ..c
    };
    let theirs = StationCreature {
        controller: p(2),
        ..c
    };
    let tapped = StationCreature { tapped: true, ..c };
    for zone in ZoneKind::ALL {
        if zone != BF {
            assert_eq!(run(zone, true, 0, &c), Err(StationError::NotOnBattlefield));
        }
    }
    assert_eq!(run(BF, false, 0, &c), Err(StationError::NotSorceryTiming));
    assert_eq!(run(BF, true, 0, &same), Err(StationError::SameObject));
    assert_eq!(
        run(BF, true, 0, &noncreature),
        Err(StationError::NotACreature)
    );
    assert_eq!(run(BF, true, 0, &theirs), Err(StationError::NotYours));
    assert_eq!(run(BF, true, 0, &tapped), Err(StationError::Tapped));
    assert_eq!(run(BF, true, -1, &c), Err(StationError::NegativeCounters));
    // Adjacent pairs.
    assert_eq!(
        run(ZoneKind::Hand, false, 0, &c),
        Err(StationError::NotOnBattlefield)
    );
    assert_eq!(
        run(BF, false, 0, &same),
        Err(StationError::NotSorceryTiming)
    );
    let same_non = StationCreature {
        object: o(1),
        is_creature: false,
        ..c
    };
    assert_eq!(run(BF, true, 0, &same_non), Err(StationError::SameObject));
    let non_theirs = StationCreature {
        is_creature: false,
        controller: p(2),
        ..c
    };
    assert_eq!(
        run(BF, true, 0, &non_theirs),
        Err(StationError::NotACreature)
    );
    let theirs_tapped = StationCreature {
        controller: p(2),
        tapped: true,
        ..c
    };
    assert_eq!(
        run(BF, true, 0, &theirs_tapped),
        Err(StationError::NotYours)
    );
    assert_eq!(run(BF, true, -5, &tapped), Err(StationError::Tapped));
}

// REQ-OBJ-002, CR 702.184a: exhaustive loop; never panics, and for non-negative inputs
// counters_after >= counters_before and equals the saturating sum.
#[test]
fn req_obj_002_station_activate_property() {
    let values = [i64::MIN, -3, -1, 0, 1, 2, 7, i64::MAX - 1, i64::MAX];
    for before in values {
        for power in values {
            for sub in [
                None,
                Some(i64::MIN),
                Some(-1),
                Some(0),
                Some(4),
                Some(i64::MAX),
            ] {
                let r = activate(before, &crew(power), sub);
                if before < 0 {
                    assert_eq!(r, Err(StationError::NegativeCounters));
                    continue;
                }
                let a = r.unwrap();
                assert!(a.counters_after >= before);
                assert!(a.counters_added >= 0);
                assert_eq!(a.counters_added, sub.unwrap_or(power).max(0));
                assert_eq!(a.counters_after, before.saturating_add(a.counters_added));
            }
        }
    }
}

// REQ-OBJ-002, CR 722.2a, 722.2b: below, at and above each threshold, one and two symbols; off
// the battlefield none; invalid symbol counts; both P/T boxes in printed order.
#[test]
fn req_obj_002_station_view() {
    let one = [symbol(4, "a", None)];
    for (n, active) in [(3, false), (4, true), (5, true)] {
        let v = station_view(&one, BF, n).unwrap();
        assert_eq!(v.active.len(), usize::from(active));
        assert!(!v.creature);
        assert!(v.power_toughness_boxes.is_empty());
    }
    let one_pt = [symbol(2, "a", Some(3))];
    let v = station_view(&one_pt, BF, 2).unwrap();
    assert!(v.creature);
    assert_eq!(v.power_toughness_boxes, vec![&(pt(3), pt(3))]);
    let two = [symbol(2, "a", None), symbol(8, "b", Some(6))];
    let rows = [
        (1, 0, false),
        (2, 1, false),
        (7, 1, false),
        (8, 2, true),
        (9, 2, true),
    ];
    for (n, count, creature) in rows {
        let v = station_view(&two, BF, n).unwrap();
        assert_eq!(v.active.len(), count, "{n}");
        assert_eq!(v.creature, creature, "{n}");
        assert_eq!(v.active, active_station_symbols(&two, BF, n).unwrap());
    }
    // Both boxes, printed order, no precedence chosen.
    let both = [symbol(1, "a", Some(2)), symbol(3, "b", Some(5))];
    let v = station_view(&both, BF, 3).unwrap();
    assert_eq!(
        v.power_toughness_boxes,
        vec![&(pt(2), pt(2)), &(pt(5), pt(5))]
    );
    assert!(v.creature);
    // Off the battlefield and negative counters: none.
    for zone in ZoneKind::ALL {
        if zone != BF {
            let v = station_view(&both, zone, 100).unwrap();
            assert!(v.active.is_empty() && !v.creature && v.power_toughness_boxes.is_empty());
        }
    }
    assert!(station_view(&both, BF, -1).unwrap().active.is_empty());
    // CR 722.1: one or two symbols.
    assert_eq!(
        station_view(&[], BF, 5),
        Err(LayoutError::InvalidStationSymbols { count: 0 })
    );
    let three = [
        symbol(1, "a", None),
        symbol(2, "b", None),
        symbol(3, "c", None),
    ];
    assert_eq!(
        station_view(&three, BF, 5),
        Err(LayoutError::InvalidStationSymbols { count: 3 })
    );
}
