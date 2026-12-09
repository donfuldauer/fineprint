// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Spec tests for the station ability and station symbols of `fineprint_core::layouts::actions`
//! (REQ-OBJ-002). Black-box: written from the work-item brief only; every card is synthetic (R5).
//!
//! Station: tap another untapped creature you control, put charge counters equal to its power,
//! sorcery speed (CR 702.184a); a static ability may substitute another characteristic
//! (CR 702.184c); the ability works with any number of counters (CR 722.4). Station symbols
//! `{N+}` apply with N or more charge counters and may make the permanent a creature
//! (CR 722.2a, 722.2b).

#[path = "spec_layouts_composite_support.rs"]
mod composite;

use composite::support::{ability, printed};
use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_core::layouts::actions::{
    StationActivation, StationCreature, StationError, station_activate, station_view,
};
use fineprint_core::layouts::{LayoutError, StationSymbol, active_station_symbols};
use fineprint_core::zones::ZoneKind;
use fineprint_dsl::card::ValueExpressionAST;

const P1: PlayerId = PlayerId::new(1);
const P2: PlayerId = PlayerId::new(2);
const STATION: u64 = 1;
const BF: ZoneKind = ZoneKind::Battlefield;

fn oid(n: u64) -> ObjectId {
    ObjectId::new(n)
}

/// Another untapped creature P1 controls, with `power`.
fn crew(power: i64) -> StationCreature {
    StationCreature {
        object: oid(2),
        tapped: false,
        is_creature: true,
        controller: P1,
        power,
    }
}

/// Activates with the station `STATION` controlled by P1 on the battlefield, sorcery timing.
fn activate(
    before: i64,
    c: &StationCreature,
    sub: Option<i64>,
) -> Result<StationActivation, StationError> {
    station_activate(oid(STATION), P1, BF, before, c, true, sub)
}

fn ok(added: i64, after: i64) -> Result<StationActivation, StationError> {
    Ok(StationActivation {
        creature_tapped: oid(2),
        counters_added: added,
        counters_after: after,
    })
}

type Pt = (ValueExpressionAST, ValueExpressionAST);

fn pt(p: i64, t: i64) -> Pt {
    (printed(p), printed(t))
}

fn sym(threshold: i64, box_pt: Option<Pt>) -> StationSymbol {
    StationSymbol {
        threshold,
        abilities: vec![ability("test.station_band", threshold)],
        power_toughness: box_pt,
    }
}

fn thresholds(active: &[&StationSymbol]) -> Vec<i64> {
    active.iter().map(|s| s.threshold).collect()
}

fn boxes(b: &[&Pt]) -> Vec<Pt> {
    b.iter().map(|x| (*x).clone()).collect()
}

/// The brief's error order for `station_activate`: the reference oracle (CR 702.184a).
#[allow(clippy::too_many_arguments)]
fn expected_activate(
    station: ObjectId,
    controller: PlayerId,
    zone: ZoneKind,
    before: i64,
    c: &StationCreature,
    sorcery: bool,
    sub: Option<i64>,
) -> Result<StationActivation, StationError> {
    if zone != BF {
        return Err(StationError::NotOnBattlefield);
    }
    if !sorcery {
        return Err(StationError::NotSorceryTiming);
    }
    if c.object == station {
        return Err(StationError::SameObject);
    }
    if !c.is_creature {
        return Err(StationError::NotACreature);
    }
    if c.controller != controller {
        return Err(StationError::NotYours);
    }
    if c.tapped {
        return Err(StationError::Tapped);
    }
    if before < 0 {
        return Err(StationError::NegativeCounters);
    }
    let added = sub.unwrap_or(c.power).max(0);
    Ok(StationActivation {
        creature_tapped: c.object,
        counters_added: added,
        counters_after: before.saturating_add(added),
    })
}

// ---------------------------------------------------------------------------------------------
// station_activate
// ---------------------------------------------------------------------------------------------

/// REQ-OBJ-002: the station ability puts charge counters equal to the tapped creature's power
/// (CR 702.184a).
#[test]
fn req_obj_002_station_counters_equal_power() {
    assert_eq!(activate(0, &crew(3), None), ok(3, 3));
    assert_eq!(activate(4, &crew(1), None), ok(1, 5));
    assert_eq!(activate(2, &crew(7), None), ok(7, 9));
}

/// REQ-OBJ-002: a static ability may substitute another characteristic for power
/// (CR 702.184c).
#[test]
fn req_obj_002_station_substitution() {
    assert_eq!(activate(0, &crew(3), Some(5)), ok(5, 5));
    assert_eq!(activate(1, &crew(9), Some(2)), ok(2, 3));
    assert_eq!(activate(1, &crew(9), Some(0)), ok(0, 1));
    // Substitution applies even when the power is 0 or negative.
    assert_eq!(activate(0, &crew(0), Some(4)), ok(4, 4));
    assert_eq!(activate(0, &crew(-3), Some(4)), ok(4, 4));
}

/// REQ-OBJ-002: power 0 is legal and adds 0; a negative number adds 0 (the CR is silent;
/// DECISIONS.md) (CR 702.184a, 702.184c).
#[test]
fn req_obj_002_station_zero_and_negative_power() {
    assert_eq!(activate(0, &crew(0), None), ok(0, 0));
    assert_eq!(activate(6, &crew(0), None), ok(0, 6));
    assert_eq!(activate(6, &crew(-2), None), ok(0, 6));
    assert_eq!(activate(6, &crew(i64::MIN), None), ok(0, 6));
    assert_eq!(activate(6, &crew(5), Some(-1)), ok(0, 6));
    assert_eq!(activate(6, &crew(5), Some(i64::MIN)), ok(0, 6));
}

/// REQ-OBJ-002: the ability does not depend on the number of charge counters: it works with 0
/// and with many (CR 722.4).
#[test]
fn req_obj_002_station_any_counter_count() {
    for before in [0, 1, 3, 8, 100, 1_000_000] {
        assert_eq!(
            activate(before, &crew(2), None),
            ok(2, before + 2),
            "{before}"
        );
    }
}

/// REQ-OBJ-002: the counter count saturates at i64::MAX (R3: checked integer arithmetic)
/// (CR 702.184a).
#[test]
fn req_obj_002_station_saturates() {
    assert_eq!(activate(i64::MAX - 1, &crew(5), None), ok(5, i64::MAX));
    assert_eq!(activate(i64::MAX, &crew(1), None), ok(1, i64::MAX));
    assert_eq!(
        activate(i64::MAX, &crew(i64::MAX), None),
        ok(i64::MAX, i64::MAX)
    );
    assert_eq!(
        activate(1, &crew(0), Some(i64::MAX)),
        ok(i64::MAX, i64::MAX)
    );
}

/// REQ-OBJ-002: each single fault yields its error: not on the battlefield, not sorcery timing
/// (CR 702.184a: activate only as a sorcery), the station itself (another creature), not a
/// creature, not yours, tapped (untapped), and a negative counter count (input validation).
#[test]
fn req_obj_002_station_each_error() {
    let c = crew(3);
    for zone in ZoneKind::ALL {
        if zone != BF {
            assert_eq!(
                station_activate(oid(STATION), P1, zone, 0, &c, true, None),
                Err(StationError::NotOnBattlefield),
                "{zone:?}"
            );
        }
    }
    assert_eq!(
        station_activate(oid(STATION), P1, BF, 0, &c, false, None),
        Err(StationError::NotSorceryTiming)
    );
    let same = StationCreature {
        object: oid(STATION),
        ..crew(3)
    };
    assert_eq!(activate(0, &same, None), Err(StationError::SameObject));
    let noncreature = StationCreature {
        is_creature: false,
        ..crew(3)
    };
    assert_eq!(
        activate(0, &noncreature, None),
        Err(StationError::NotACreature)
    );
    let theirs = StationCreature {
        controller: P2,
        ..crew(3)
    };
    assert_eq!(activate(0, &theirs, None), Err(StationError::NotYours));
    let tapped = StationCreature {
        tapped: true,
        ..crew(3)
    };
    assert_eq!(activate(0, &tapped, None), Err(StationError::Tapped));
    assert_eq!(activate(-1, &c, None), Err(StationError::NegativeCounters));
    assert_eq!(
        activate(i64::MIN, &c, None),
        Err(StationError::NegativeCounters)
    );
}

/// REQ-OBJ-002: two simultaneous faults, one case per adjacent pair, report the earlier one
/// (CR 702.184a).
#[test]
fn req_obj_002_station_error_order_adjacent_pairs() {
    let c = crew(3);
    // NotOnBattlefield before NotSorceryTiming.
    assert_eq!(
        station_activate(oid(STATION), P1, ZoneKind::Hand, 0, &c, false, None),
        Err(StationError::NotOnBattlefield)
    );
    // NotSorceryTiming before SameObject.
    let same = StationCreature {
        object: oid(STATION),
        ..crew(3)
    };
    assert_eq!(
        station_activate(oid(STATION), P1, BF, 0, &same, false, None),
        Err(StationError::NotSorceryTiming)
    );
    // SameObject before NotACreature.
    let same_noncreature = StationCreature {
        object: oid(STATION),
        is_creature: false,
        ..crew(3)
    };
    assert_eq!(
        activate(0, &same_noncreature, None),
        Err(StationError::SameObject)
    );
    // NotACreature before NotYours.
    let x = StationCreature {
        is_creature: false,
        controller: P2,
        ..crew(3)
    };
    assert_eq!(activate(0, &x, None), Err(StationError::NotACreature));
    // NotYours before Tapped.
    let x = StationCreature {
        controller: P2,
        tapped: true,
        ..crew(3)
    };
    assert_eq!(activate(0, &x, None), Err(StationError::NotYours));
    // Tapped before NegativeCounters.
    let x = StationCreature {
        tapped: true,
        ..crew(3)
    };
    assert_eq!(activate(-5, &x, None), Err(StationError::Tapped));
}

/// REQ-OBJ-002: exhaustively over every fault combination, the first fault in the stated order
/// is reported, otherwise the counters are added (CR 702.184a, 702.184c).
#[test]
fn req_obj_002_station_exhaustive_order() {
    for bits in 0u16..128 {
        let zone = if bits & 1 != 0 {
            ZoneKind::Graveyard
        } else {
            BF
        };
        let sorcery = bits & 2 == 0;
        let c = StationCreature {
            object: if bits & 4 != 0 { oid(STATION) } else { oid(2) },
            is_creature: bits & 8 == 0,
            controller: if bits & 16 != 0 { P2 } else { P1 },
            tapped: bits & 32 != 0,
            power: 4,
        };
        let before = if bits & 64 != 0 { -1 } else { 2 };
        for sub in [None, Some(1), Some(-1)] {
            assert_eq!(
                station_activate(oid(STATION), P1, zone, before, &c, sorcery, sub),
                expected_activate(oid(STATION), P1, zone, before, &c, sorcery, sub),
                "{bits:07b} {sub:?}"
            );
        }
    }
}

// ---------------------------------------------------------------------------------------------
// station_view
// ---------------------------------------------------------------------------------------------

/// REQ-OBJ-002: one symbol {3+} with a P/T box: inactive below 3, active at and above 3, which
/// makes the permanent a creature (CR 722.2a, 722.2b).
#[test]
fn req_obj_002_station_view_one_symbol() {
    let syms = [sym(3, Some(pt(2, 2)))];
    for n in [0, 1, 2] {
        let v = station_view(&syms, BF, n).expect("one symbol");
        assert!(v.active.is_empty(), "{n}");
        assert!(!v.creature);
        assert!(v.power_toughness_boxes.is_empty());
    }
    for n in [3, 4, 8, 1_000] {
        let v = station_view(&syms, BF, n).expect("one symbol");
        assert_eq!(thresholds(&v.active), vec![3], "{n}");
        assert!(v.creature);
        assert_eq!(boxes(&v.power_toughness_boxes), vec![pt(2, 2)]);
    }
    // Without a P/T box the symbol applies but grants no creature.
    let plain = [sym(3, None)];
    let v = station_view(&plain, BF, 3).expect("one symbol");
    assert_eq!(thresholds(&v.active), vec![3]);
    assert!(!v.creature);
    assert!(v.power_toughness_boxes.is_empty());
}

/// REQ-OBJ-002: two symbols {3+} and {8+}, the P/T box on the lower only, then on the higher
/// only, then on both; below, at and above each threshold. Both active boxes are listed in
/// printed order and no winner is picked (CR 722.2a, 722.2b).
#[test]
fn req_obj_002_station_view_two_symbols() {
    let low_box = [sym(3, Some(pt(2, 2))), sym(8, None)];
    let high_box = [sym(3, None), sym(8, Some(pt(5, 6)))];
    let both = [sym(3, Some(pt(2, 2))), sym(8, Some(pt(5, 6)))];
    // (counters, active thresholds)
    let steps: [(i64, Vec<i64>); 6] = [
        (2, vec![]),
        (3, vec![3]),
        (4, vec![3]),
        (7, vec![3]),
        (8, vec![3, 8]),
        (9, vec![3, 8]),
    ];
    for (n, active) in steps {
        let v = station_view(&low_box, BF, n).expect("two symbols");
        assert_eq!(thresholds(&v.active), active, "low {n}");
        assert_eq!(v.creature, n >= 3, "low {n}");
        let expect: Vec<Pt> = if n >= 3 { vec![pt(2, 2)] } else { vec![] };
        assert_eq!(boxes(&v.power_toughness_boxes), expect, "low {n}");

        let v = station_view(&high_box, BF, n).expect("two symbols");
        assert_eq!(thresholds(&v.active), active, "high {n}");
        assert_eq!(v.creature, n >= 8, "high {n}");
        let expect: Vec<Pt> = if n >= 8 { vec![pt(5, 6)] } else { vec![] };
        assert_eq!(boxes(&v.power_toughness_boxes), expect, "high {n}");

        let v = station_view(&both, BF, n).expect("two symbols");
        assert_eq!(thresholds(&v.active), active, "both {n}");
        assert_eq!(v.creature, n >= 3, "both {n}");
        let expect: Vec<Pt> = match n {
            n if n >= 8 => vec![pt(2, 2), pt(5, 6)],
            n if n >= 3 => vec![pt(2, 2)],
            _ => vec![],
        };
        assert_eq!(boxes(&v.power_toughness_boxes), expect, "both {n}");
    }
    // Printed order is the slice order: reversed symbols list the boxes reversed.
    let reversed = [sym(8, Some(pt(5, 6))), sym(3, Some(pt(2, 2)))];
    let v = station_view(&reversed, BF, 8).expect("two symbols");
    assert_eq!(thresholds(&v.active), vec![8, 3]);
    assert_eq!(boxes(&v.power_toughness_boxes), vec![pt(5, 6), pt(2, 2)]);
}

/// REQ-OBJ-002: `active` is exactly `active_station_symbols` and errors the same way; off the
/// battlefield none is active; 0 and 3 symbols are invalid (CR 722.1, 722.2a).
#[test]
fn req_obj_002_station_view_zones_and_counts() {
    let both = [sym(3, Some(pt(2, 2))), sym(8, Some(pt(5, 6)))];
    for zone in ZoneKind::ALL {
        for n in [-1, 0, 3, 8, 100] {
            let v = station_view(&both, zone, n).expect("two symbols");
            let expected = active_station_symbols(&both, zone, n).expect("two symbols");
            assert_eq!(v.active, expected, "{zone:?} {n}");
            if zone != BF {
                assert!(v.active.is_empty(), "{zone:?} {n}");
                assert!(!v.creature);
                assert!(v.power_toughness_boxes.is_empty());
            }
        }
    }
    let none: [StationSymbol; 0] = [];
    assert!(matches!(
        station_view(&none, BF, 5),
        Err(LayoutError::InvalidStationSymbols { count: 0 })
    ));
    let three = [sym(1, None), sym(3, None), sym(8, None)];
    assert!(matches!(
        station_view(&three, BF, 5),
        Err(LayoutError::InvalidStationSymbols { count: 3 })
    ));
    assert!(matches!(
        station_view(&three, ZoneKind::Hand, 5),
        Err(LayoutError::InvalidStationSymbols { count: 3 })
    ));
}

/// REQ-OBJ-002: the counters an activation adds switch on the symbols: 0 -> 3 activates {3+},
/// 3 -> 8 activates {8+} too (CR 702.184a, 722.2a, 722.2b).
#[test]
fn req_obj_002_station_activation_feeds_view() {
    let syms = [sym(3, None), sym(8, Some(pt(5, 6)))];
    let first = activate(0, &crew(3), None).expect("legal");
    let v = station_view(&syms, BF, first.counters_after).expect("two symbols");
    assert_eq!(thresholds(&v.active), vec![3]);
    assert!(!v.creature);
    let second = activate(first.counters_after, &crew(5), None).expect("legal");
    assert_eq!(second.counters_after, 8);
    let v = station_view(&syms, BF, second.counters_after).expect("two symbols");
    assert_eq!(thresholds(&v.active), vec![3, 8]);
    assert!(v.creature);
    assert_eq!(boxes(&v.power_toughness_boxes), vec![pt(5, 6)]);
    // A substituted value of 2 from 1 counter reaches the {3+} threshold.
    let sub = activate(1, &crew(0), Some(2)).expect("legal");
    let v = station_view(&syms, BF, sub.counters_after).expect("two symbols");
    assert_eq!(thresholds(&v.active), vec![3]);
}

/// REQ-OBJ-002 (R3): identical inputs give identical outputs (CR 702.184a, 722.2a).
#[test]
fn req_obj_002_station_determinism() {
    assert_eq!(activate(3, &crew(4), None), activate(3, &crew(4), None));
    assert_eq!(
        activate(3, &crew(4), Some(1)),
        activate(3, &crew(4), Some(1))
    );
    let syms = [sym(3, Some(pt(2, 2))), sym(8, Some(pt(5, 6)))];
    let a = station_view(&syms, BF, 8).expect("two symbols");
    let b = station_view(&syms, BF, 8).expect("two symbols");
    assert_eq!(a.active, b.active);
    assert_eq!(a.creature, b.creature);
    assert_eq!(a.power_toughness_boxes, b.power_toughness_boxes);
}
