// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Generated property tests for `fineprint_core::designations` (REQ-SUB-003, REQ-CORE-006),
//! written from the #62 FP-060 brief only. `fineprint-core` has no proptest dev-dependency, so
//! each property runs a deterministic generated loop over a fixed-seed LCG written into the
//! test (R3, R7).

mod spec_designations_support;

use spec_designations_support::*;

const ALL: [PlayerId; 4] = [P1, P2, P3, P4];

/// One generated operation.
#[derive(Clone, Copy, Debug)]
enum Op {
    Monarch(PlayerId),
    Initiative(PlayerId),
    Speed(PlayerId, i64),
    SpeedTrigger(PlayerId),
    ResolveSpeed(PlayerId),
    NextTurn,
}

fn gen_amount(rng: &mut Lcg) -> i64 {
    match rng.below(8) {
        0 => i64::MAX,
        1 => i64::MIN,
        2 => -(rng.below(5) as i64),
        3 => i64::MAX - rng.below(3) as i64,
        _ => rng.below(6) as i64,
    }
}

fn gen_ops(rng: &mut Lcg, players: &[PlayerId], len: usize) -> Vec<Op> {
    (0..len)
        .map(|_| {
            let p = players[rng.below(players.len() as u64) as usize];
            match rng.below(6) {
                0 => Op::Monarch(p),
                1 => Op::Initiative(p),
                2 => Op::Speed(p, gen_amount(rng)),
                3 => Op::SpeedTrigger(p),
                4 => Op::ResolveSpeed(p),
                _ => Op::NextTurn,
            }
        })
        .collect()
}

fn apply(h: &mut DHost, op: Op) -> String {
    match op {
        Op::Monarch(p) => format!("{:?}", dz::become_monarch(h, p)),
        Op::Initiative(p) => format!("{:?}", dz::take_initiative(h, p)),
        Op::Speed(p, a) => format!("{:?}", dz::increase_speed(h, p, a)),
        Op::SpeedTrigger(p) => format!("{:?}", dz::speed_trigger(h, p)),
        Op::ResolveSpeed(p) => format!("{:?}", dz::resolve_speed_trigger(h, p)),
        Op::NextTurn => {
            h.turn += 1;
            String::new()
        }
    }
}

fn check_invariants(h: &DHost, players: &[PlayerId], ctx: &str) {
    // CR 726.3, CR 727.3: at most one holder, and the registrations equal the holders exactly.
    assert_eq!(
        h.holders(SourcelessKind::Monarch),
        h.monarch.into_iter().collect::<Vec<_>>(),
        "{ctx}"
    );
    assert_eq!(
        h.holders(SourcelessKind::Initiative),
        h.initiative.into_iter().collect::<Vec<_>>(),
        "{ctx}"
    );
    for p in players {
        // CR 702.179b, CR 702.178a: no speed, or 1..=4; registered iff speed >= 1.
        let s = h.speed.get(p).copied();
        assert!(s.is_none_or(|v| (1..=4).contains(&v)), "{ctx}: speed {s:?}");
        assert_eq!(
            h.sourceless.is_registered(*p, SourcelessKind::Speed),
            s.is_some_and(|v| v >= 1),
            "{ctx}"
        );
    }
}

// REQ-SUB-003, REQ-CORE-006, CR 726.3, CR 727.3, CR 702.179: after ANY sequence of monarch,
// initiative and speed operations over 2..4 players, at most one monarch and one initiative
// holder exist, the sourceless registrations equal the holders exactly, and speed stays None
// or within 1..=4 (no panic or overflow on huge or negative amounts).
#[test]
fn req_sub_003_property_holders_and_speed_invariants() {
    let mut rng = Lcg(0x0062_F060_D351_6A7E);
    for case in 0..300 {
        let n = 2 + rng.below(3) as usize;
        let players = &ALL[..n];
        let len = 1 + rng.below(40) as usize;
        let ops = gen_ops(&mut rng, players, len);
        let mut h = DHost::new(players);
        for (i, op) in ops.iter().enumerate() {
            apply(&mut h, *op);
            check_invariants(&h, players, &format!("case {case} step {i} {op:?}"));
        }
    }
}

// REQ-SUB-003, REQ-CORE-006: the same operation sequence run twice yields identical logs,
// return values, registrations and states.
#[test]
fn req_sub_003_property_determinism() {
    let mut rng = Lcg(0x5EED_0062_0000_0001);
    for _ in 0..100 {
        let n = 2 + rng.below(3) as usize;
        let players = &ALL[..n];
        let ops = gen_ops(&mut rng, players, 30);
        let run = || {
            let mut h = DHost::new(players);
            let outs: Vec<String> = ops.iter().map(|op| apply(&mut h, *op)).collect();
            (outs, h.log.clone(), format!("{h:?}"))
        };
        assert_eq!(run(), run());
    }
}

// REQ-SUB-003, CR 732.1, CR 732.2: `day_night_check` never returns Neither unless given
// Neither, never panics on any slice (including extreme values), and Neither stays Neither.
#[test]
fn req_sub_003_property_day_night_check() {
    let mut rng = Lcg(0x0D41_0732_0000_0002);
    for _ in 0..3000 {
        let len = rng.below(6) as usize;
        let spells: Vec<i64> = (0..len)
            .map(|_| match rng.below(6) {
                0 => i64::MIN,
                1 => i64::MAX,
                2 => -(rng.below(3) as i64),
                _ => rng.below(4) as i64,
            })
            .collect();
        for current in [DayNight::Neither, DayNight::Day, DayNight::Night] {
            let got = dz::day_night_check(current, &spells);
            if current == DayNight::Neither {
                assert_eq!(got, DayNight::Neither, "{spells:?}");
            } else {
                assert_ne!(got, DayNight::Neither, "{current:?} {spells:?}");
            }
            // The brief's oracle: Day and every entry == 0 -> Night; Night and any >= 2 ->
            // Day. Spell counts are never negative; for a slice with a negative entry the
            // brief is silent, so only the two properties above are asserted
            // (docs/DECISIONS.md "#62 FP-060 tester - Negative spell counts").
            if spells.iter().all(|s| *s >= 0) {
                let want = match current {
                    DayNight::Day if spells.iter().all(|s| *s == 0) => DayNight::Night,
                    DayNight::Night if spells.iter().any(|s| *s >= 2) => DayNight::Day,
                    other => other,
                };
                assert_eq!(got, want, "{current:?} {spells:?}");
            }
        }
    }
}

// REQ-SUB-003, REQ-CORE-006, CR 701.49: generated venture walks (random answers among the
// offered candidates) are deterministic, never leave the marker outside the layout, and
// replaying the same answers gives the same log.
#[test]
fn req_sub_003_property_venture_walks() {
    let mut rng = Lcg(0x7E57_0309_0000_0003);
    for _ in 0..40 {
        let mut h = DHost::default();
        let mut answers_all: Vec<Vec<Ans>> = Vec::new();
        for _ in 0..8 {
            let mut answers = Vec::new();
            let r = drive_fn(
                h.clone(),
                |h: &mut DHost, c: &mut ChoiceContext<'_>| {
                    dz::venture(h, c, &EvalContext::new(P1), P1, None)
                },
                |_, req| {
                    let cands = string_candidates(req);
                    let pick = Ans::Text(cands[rng.below(cands.len() as u64) as usize].clone());
                    answers.push(pick.clone());
                    pick
                },
            );
            r.value();
            assert!(r.requests.len() <= 2, "at most two questions per venture");
            let (d, room) = r.after.progress.get(&P1).cloned().expect("in a dungeon");
            let layout = r.after.layouts.get(&d).expect("known dungeon");
            assert!(layout.iter().any(|(id, _)| *id == room));
            h = r.after;
            answers_all.push(answers);
        }
        // Replay.
        let mut h2 = DHost::default();
        for answers in &answers_all {
            h2 = venture_run(h2, P1, None, answers).after;
        }
        assert_eq!(h2.log, h.log);
    }
}
