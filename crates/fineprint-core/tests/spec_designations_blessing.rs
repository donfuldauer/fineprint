// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Black-box spec tests for the city's blessing and ascend (`fineprint_core::designations`;
//! REQ-SUB-003), written from the #62 FP-060 brief only (CR 702.131).

mod spec_designations_support;

use spec_designations_support::*;

type Entry = fn(&mut DHost, PlayerId) -> bool;

fn entries() -> [(&'static str, Entry); 3] {
    [
        ("gain_citys_blessing", |h, p| dz::gain_citys_blessing(h, p)),
        ("ascend_spell_resolves", |h, p| {
            dz::ascend_spell_resolves(h, p)
        }),
        ("ascend_permanent_check", |h, p| {
            dz::ascend_permanent_check(h, p)
        }),
    ]
}

// REQ-SUB-003, CR 702.131a, CR 702.131b: nine permanents are not enough, ten are; through
// every entry point (spell ability on resolution, static ability check).
#[test]
fn req_sub_003_blessing_threshold_nine_vs_ten() {
    assert_eq!(dz::CITYS_BLESSING, "citysBlessing");
    assert_eq!(dz::CITYS_BLESSING_THRESHOLD, 10);
    for (label, f) in entries() {
        let mut h = DHost::default();
        h.add_creature(1, P1);
        h.set_other_permanents(P1, 8);
        assert_eq!(h.permanents_controlled(P1), 9);
        assert!(!f(&mut h, P1), "{label}: 9 permanents");
        assert!(h.log.is_empty(), "{label}");
        assert!(!h.blessed.contains(&P1));
        h.set_other_permanents(P1, 9);
        assert!(f(&mut h, P1), "{label}: 10 permanents");
        assert!(h.blessed.contains(&P1));
        assert_eq!(
            h.log,
            vec![
                Call::SetBlessing(P1),
                Call::Record(DesignationChange::CitysBlessing { player: P1 }),
            ],
            "{label}"
        );
    }
}

// REQ-SUB-003, CR 702.131a, CR 702.131b: "for the rest of the game": gained once, never a
// second record, and never lost when the permanent count falls.
#[test]
fn req_sub_003_blessing_exactly_once_never_lost() {
    for (label, f) in entries() {
        let mut h = DHost::default();
        h.set_other_permanents(P2, 12);
        assert!(f(&mut h, P2), "{label}");
        let n = h.log.len();
        assert!(!f(&mut h, P2), "{label}: already blessed");
        assert_eq!(h.log.len(), n, "{label}");
        h.set_other_permanents(P2, 0);
        assert!(!f(&mut h, P2), "{label}");
        assert!(h.blessed.contains(&P2), "{label}: never lost");
        assert_eq!(h.log.len(), n);
    }
}

// REQ-SUB-003, CR 702.131c: any number of players may have the city's blessing at once.
#[test]
fn req_sub_003_blessing_two_players() {
    let mut h = DHost::default();
    h.set_other_permanents(P1, 10);
    h.set_other_permanents(P2, 11);
    assert!(dz::ascend_permanent_check(&mut h, P1));
    assert!(dz::ascend_spell_resolves(&mut h, P2));
    assert!(h.blessed.contains(&P1) && h.blessed.contains(&P2));
    assert_eq!(
        h.records(),
        vec![
            DesignationChange::CitysBlessing { player: P1 },
            DesignationChange::CitysBlessing { player: P2 },
        ]
    );
}

// REQ-SUB-003, CR 702.131c: one player's ten permanents bless only that player.
#[test]
fn req_sub_003_blessing_counts_own_permanents_only() {
    let mut h = DHost::default();
    h.set_other_permanents(P1, 10);
    assert!(!dz::gain_citys_blessing(&mut h, P2));
    assert!(dz::gain_citys_blessing(&mut h, P1));
    assert!(!h.blessed.contains(&P2));
}

// REQ-SUB-003, CR 702.131c: an effect gives the blessing without the ten-permanent check
// (SET_DESIGNATION citysBlessing true); already blessed: unchanged, no second record.
#[test]
fn req_sub_003_blessing_given_by_effect_without_count() {
    let ctx = EvalContext::new(P1);
    let i = set_designation("citysBlessing", flag(true), None);
    let r = instr_run(DHost::default(), &ctx, &i, &[]);
    r.value();
    assert!(r.after.blessed.contains(&P1));
    assert_eq!(
        r.calls(),
        vec![
            Call::SetBlessing(P1),
            Call::Record(DesignationChange::CitysBlessing { player: P1 }),
        ]
    );
    let r = instr_run(r.after, &ctx, &i, &[]);
    r.value();
    assert!(r.calls().is_empty(), "{:?}", r.calls());
}
