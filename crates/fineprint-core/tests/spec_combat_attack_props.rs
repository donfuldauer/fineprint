// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Property tests for the declare-attackers constraint solver `fineprint_core::combat`
//! (REQ-TURN-002; CR 508.1, 508.1a-d, 508.1h, 506.3, 310.9b, 701.15b-d, 702.3b, 802.3,
//! 802.3a), written from the #67 FP-065 brief only (items 11-14). Randomness comes from the
//! hand-written xorshift of the support file with fixed seeds (R3); the crate has no property
//! framework in its dev-dependencies.
//!
//! The acceptance property (item 11) compares the solver with a brute-force oracle that
//! enumerates every declaration and recomputes restrictions, requirements and costs from the
//! test's own rule model.

#[path = "spec_combat_attack_support.rs"]
mod support;

use std::collections::BTreeMap;

use fineprint_core::combat::{
    AttackIllegal, Declaration, attack_costs, attack_options, check_declaration, max_requirements,
    requirements_obeyed,
};
use fineprint_core::permanent::AttackTarget;
use fineprint_dsl::ability::{CostAST, RuleKind};
use serde_json::{Map, Value, json};
use support::*;

/// The largest number of declarations one instance of item 11 enumerates.
const MAX_DECLARATIONS: u64 = 1500;

/// A random subset of `items` (each kept with probability 1/2).
fn subset(rng: &mut Rng, items: &[u64]) -> Vec<u64> {
    items.iter().copied().filter(|_| rng.chance(1, 2)).collect()
}

/// A random restriction / requirement / cost / as-though rule.
fn random_rule(rng: &mut Rng, id: u64, n_players: u64, creatures: &[u64]) -> Rule {
    let players: Vec<u64> = (1..=n_players).collect();
    let form = match rng.below(6) {
        0 => Form::CantAttack,
        1 => Form::MaxAttackers(rng.below(3)),
        2 => Form::NotAlone,
        3 => Form::Require,
        4 => Form::Cost(vec![pay_mana("{1}")]),
        _ => Form::IgnoreDefender,
    };
    let mut r = Rule::new(id, form);
    if rng.chance(3, 5) {
        r = r.attackers(&subset(rng, creatures));
    }
    let target_ok = !matches!(r.form, Form::NotAlone | Form::IgnoreDefender);
    if target_ok && rng.chance(2, 5) {
        let ps = subset(rng, &players);
        let os = subset(rng, &[50, 60]);
        r = r.target(&ps, &os);
    }
    if rng.chance(1, 8) {
        r = r.for_player(P2);
    }
    r
}

/// A random small instance (item 11): at most 5 creatures, at most 3 defending players, an
/// optional planeswalker and battle, random rules and goaders.
fn random_host(rng: &mut Rng) -> Host {
    let n_players = 2 + rng.below(3);
    let mut h = Host::new(n_players);
    let others: Vec<u64> = (2..=n_players).collect();
    if rng.chance(1, 4) {
        let d = subset(rng, &others);
        h = h.defenders(&d);
    }
    let n_creatures = 1 + rng.below(5);
    let creatures: Vec<u64> = (1..=n_creatures).collect();
    for &c in &creatures {
        let mut cand = Cand::ready(c);
        if rng.chance(1, 8) {
            cand = cand.tapped();
        }
        if rng.chance(1, 12) {
            cand = cand.battle();
        }
        if rng.chance(1, 6) {
            cand = cand.sick();
        }
        if rng.chance(1, 4) {
            cand = cand.haste();
        }
        if rng.chance(1, 6) {
            cand = cand.defender();
        }
        if rng.chance(1, 4) {
            cand = cand.vigilance();
        }
        h = h.cand(cand);
        if rng.chance(1, 4) {
            let g = subset(rng, &others);
            h = h.goad(c, &g);
        }
    }
    if rng.chance(1, 2) {
        h = h.pw(50, 1 + rng.below(n_players));
    }
    if rng.chance(1, 2) {
        h = h.battle(60, 1 + rng.below(n_players));
    }
    for k in 0..rng.below(5) {
        let r = random_rule(rng, 10 + k, n_players, &creatures);
        h = h.rule(r);
    }
    // Keep the enumeration small: drop creatures from the end.
    while o_declaration_count(&h) > MAX_DECLARATIONS {
        h.cands.pop();
    }
    h
}

/// The oracle's verdict on one declaration: `Some(legal)`, or `None` in the one band the brief
/// leaves open (a declaration that pays a cost, whose cost-free part obeys fewer than the maximum
/// but whose total obeys at least the maximum; see docs/DECISIONS.md and the rules questions).
fn oracle_verdict(h: &Host, d: &ODecl, max: u64) -> Option<bool> {
    if !o_restrictions_ok(h, d) {
        return Some(false);
    }
    if !o_has_cost(h, d) {
        return Some(o_obeyed(h, d) >= max);
    }
    if o_obeyed_cost_free_part(h, d) >= max {
        Some(true)
    } else if o_obeyed(h, d) < max {
        Some(false)
    } else {
        None
    }
}

/// REQ-TURN-002 (CR 508.1a-d, 508.1h, 506.3, 310.9b, 701.15b-d, 702.3b, 802.3, 802.3a), item 11,
/// the acceptance property: on random small instances (i) `max_requirements` equals the oracle's
/// maximum over restriction-respecting, cost-free declarations; (ii) for every enumerated
/// declaration `check_declaration` is `Ok` iff it obeys every restriction and its (cost-free)
/// requirement count reaches the maximum: any accepted declaration satisfies the maximum, and any
/// declaration satisfying the maximum and the restrictions is accepted; (iii) `Ok(n)` has
/// `n == requirements_obeyed`, which for a cost-free declaration is the oracle's count. The
/// options listed are exactly S1/S2.
#[test]
fn req_turn_002_acceptance_property_solver_matches_oracle() {
    // CR 508.1a, CR 508.1b, CR 508.1c, CR 508.1d, CR 508.1h, CR 506.3, CR 310.9b, CR 701.15b,
    // CR 701.15c, CR 701.15d, CR 702.3b, CR 802.3, CR 802.3a
    let mut checked = 0u64;
    let mut nonzero_max = 0u64;
    let mut open_band = 0u64;
    let mut accepted = 0u64;
    for seed in 1..=400u64 {
        let mut rng = Rng::new(seed);
        let h = random_host(&mut rng);
        let max = o_max(&h);
        if max > 0 {
            nonzero_max += 1;
        }
        // (i)
        assert_eq!(
            max_requirements(&h),
            max,
            "seed {seed}: max_requirements\n{}",
            describe(&h)
        );
        let opts = attack_options(&h);
        assert_eq!(opts.max_requirements, max, "seed {seed}: options max");
        // S1/S2 are necessary conditions ("listed only if"): every listed creature and target
        // is S1-eligible and S2-legal, in ascending order; S8: every pair of an accepted
        // declaration is listed (checked below).
        let structural = o_options(&h);
        let ids: Vec<_> = opts.attackers.iter().map(|(c, _)| *c).collect();
        assert!(
            ids.windows(2).all(|w| w[0] < w[1]),
            "seed {seed}: ascending ids"
        );
        for (c, ts) in &opts.attackers {
            let legal = structural
                .iter()
                .find(|(o, _)| oid(*o) == *c)
                .map(|(_, ts)| ts.clone());
            let Some(legal) = legal else {
                panic!(
                    "seed {seed}: {c:?} listed but not S1-eligible\n{}",
                    describe(&h)
                );
            };
            assert!(!ts.is_empty(), "seed {seed}: {c:?} listed with no target");
            assert!(
                ts.iter().all(|t| legal.contains(t)),
                "seed {seed}: {c:?} lists a target outside S2: {ts:?}\n{}",
                describe(&h)
            );
            let mut order: Vec<AttackTarget> = ts.clone();
            order.sort();
            assert_eq!(
                &order, ts,
                "seed {seed}: players ascending then permanents ascending"
            );
        }
        let listed = |c: u64, t: AttackTarget| {
            opts.attackers
                .iter()
                .any(|(o, ts)| *o == oid(c) && ts.contains(&t))
        };
        // (ii), (iii)
        for d in o_declarations(&h) {
            let got = check_declaration(&h, &to_decl(&d));
            let verdict = oracle_verdict(&h, &d, max);
            if verdict.is_none() {
                open_band += 1;
            }
            if got.is_ok() {
                accepted += 1;
            }
            if let Some(legal) = verdict {
                assert_eq!(
                    got.is_ok(),
                    legal,
                    "seed {seed}: declaration {d:?} (max {max}, obeyed {}): got {got:?}\n{}",
                    o_obeyed(&h, &d),
                    describe(&h)
                );
            }
            if got.is_ok() {
                for &(c, t) in &d {
                    assert!(
                        listed(c, t),
                        "seed {seed}: accepted {d:?} uses an unlisted pair ({c}, {t:?})\n{}",
                        describe(&h)
                    );
                }
            }
            if let Ok(n) = got {
                assert_eq!(
                    n,
                    requirements_obeyed(&h, &to_decl(&d)),
                    "seed {seed}: {d:?}"
                );
                assert!(
                    o_has_cost(&h, &d) || n >= max,
                    "seed {seed}: an accepted cost-free declaration satisfies the maximum"
                );
                if !o_has_cost(&h, &d) {
                    assert_eq!(n, o_obeyed(&h, &d), "seed {seed}: obeyed count of {d:?}");
                }
            }
            checked += 1;
        }
    }
    assert!(
        checked > 2000,
        "the property exercised {checked} declarations"
    );
    assert!(nonzero_max > 20, "{nonzero_max} instances had requirements");
    assert!(
        accepted > 500 && accepted < checked,
        "{accepted} of {checked} declarations accepted"
    );
    assert!(
        open_band * 20 < checked,
        "{open_band} of {checked} declarations fell in the open band"
    );
}

/// REQ-TURN-002 (CR 508.1a, R3), item 12: the same inputs give identical options and checks on
/// 10 repeats and when `candidates()` comes in reverse order.
#[test]
fn req_turn_002_determinism_repeats_and_candidate_order() {
    // CR 508.1a, CR 508.1d
    for seed in 500..540u64 {
        let mut rng = Rng::new(seed);
        let h = random_host(&mut rng);
        let rev = h.clone().reversed();
        let decls = o_declarations(&h);
        let sample: Vec<&ODecl> = decls.iter().step_by(7).take(40).collect();
        let snapshot = |host: &Host| {
            let o = attack_options(host);
            let checks: Vec<String> = sample
                .iter()
                .map(|d| format!("{:?}", check_declaration(host, &to_decl(d))))
                .collect();
            (o.attackers, o.max_requirements, checks)
        };
        let first = snapshot(&h);
        for _ in 0..10 {
            assert_eq!(snapshot(&h), first, "seed {seed}: repeat");
        }
        assert_eq!(snapshot(&rev), first, "seed {seed}: reversed candidates");
    }
}

/// A random JSON value (no floats, R3) of bounded depth.
fn random_value(rng: &mut Rng, depth: u32) -> Value {
    let keys = [
        "attackers",
        "attackTarget",
        "maxAttackers",
        "notAlone",
        "ignore",
        "per",
        "ids",
        "players",
        "objects",
        "test.x",
    ];
    let pick = if depth == 0 {
        rng.below(6)
    } else {
        rng.below(8)
    };
    match pick {
        0 => Value::Null,
        1 => Value::Bool(rng.chance(1, 2)),
        2 => match rng.below(6) {
            0 => json!(u64::MAX),
            1 => json!(i64::MIN),
            2 => json!(-1),
            3 => json!(rng.below(4)),
            4 => json!(rng.next_u64()),
            _ => json!(-(rng.below(1000) as i64)),
        },
        3 => {
            let s = ["DEFENDER", "EACH_ATTACKER", "", "test.junk", "ids", "\u{0}"];
            json!(s[rng.below(s.len() as u64) as usize])
        }
        4 => json!([rng.below(8), 1, 2, 3, 50, 60]),
        5 => json!({ "ids": [rng.below(5)], "players": [rng.below(5)], "objects": [50] }),
        6 => Value::Array(
            (0..rng.below(4))
                .map(|_| random_value(rng, depth - 1))
                .collect(),
        ),
        _ => {
            let mut m = Map::new();
            for _ in 0..rng.below(4) {
                let k = keys[rng.below(keys.len() as u64) as usize];
                m.insert(k.to_owned(), random_value(rng, depth - 1));
            }
            Value::Object(m)
        }
    }
}

/// REQ-TURN-002 (R12; CR 508.1c, 508.1d, 508.1h), item 13: 2000 hosts whose attack rule entries
/// carry random params (wrong types, huge and negative numbers, nested arrays, strings) for every
/// attack kind: the solver entry points never panic.
#[test]
fn req_turn_002_random_params_never_panic() {
    // CR 508.1c, CR 508.1d, CR 508.1h
    let kinds = [
        RuleKind::AttackRestriction,
        RuleKind::AttackRequirement,
        RuleKind::AttackCost,
        RuleKind::AttackAsThough,
    ];
    let mut rng = Rng::new(0x5eed_0067);
    for _ in 0..2000u64 {
        let mut h = Host::new(3)
            .ready(&[1, 2])
            .cand(Cand::ready(3).defender())
            .pw(50, 2)
            .battle(60, 3)
            .goad(1, &[2]);
        for k in 0..1 + rng.below(4) {
            let kind = kinds[rng.below(4) as usize];
            let mut params = BTreeMap::new();
            for _ in 0..rng.below(5) {
                let key = [
                    "attackers",
                    "attackTarget",
                    "maxAttackers",
                    "notAlone",
                    "ignore",
                    "per",
                    "test.other",
                ][rng.below(7) as usize];
                params.insert(key.to_owned(), random_value(&mut rng, 3));
            }
            let cost = match rng.below(3) {
                0 => None,
                1 => Some(vec![pay_mana("{1}")]),
                _ => Some(vec![CostAST::TapSource, pay_mana("{2}")]),
            };
            h = h.rule(Rule::new(k + 1, Form::Raw(kind, params, cost)));
        }
        let _ = attack_options(&h);
        let _ = max_requirements(&h);
        let decls: [Declaration; 4] = [
            Declaration::new(),
            decl(&[(1, tp(2))]),
            decl(&[(1, tp(2)), (2, tp(3)), (3, to(50))]),
            decl(&[(2, to(60)), (3, tp(1))]),
        ];
        for d in &decls {
            let _ = check_declaration(&h, d);
            let _ = requirements_obeyed(&h, d);
            let _ = attack_costs(&h, d);
        }
    }
}

/// 40 ready creatures, five players (four defending).
fn big_host() -> Host {
    let ids: Vec<u64> = (1..=40).collect();
    Host::new(5).ready(&ids)
}

/// REQ-TURN-002 (CR 508.1c, 508.1d), item 14: a larger instance (40 creatures x 4 defending
/// players) finishes, with values computed by reasoning: every creature "attacks if able" and
/// nothing restricts: 40; no more than 25 attackers: 25; five creatures can't attack: 35; no
/// requirement: 0.
#[test]
fn req_turn_002_large_instance() {
    // CR 508.1c, CR 508.1d
    let all: Vec<u64> = (1..=40).collect();
    let everyone_to = |t: AttackTarget| decl(&all.iter().map(|&c| (c, t)).collect::<Vec<_>>());

    let h = big_host().rule(Rule::new(1, Form::Require));
    assert_eq!(max_requirements(&h), 40);
    assert_eq!(check_declaration(&h, &everyone_to(tp(3))), Ok(40));

    let h = big_host()
        .rule(Rule::new(1, Form::Require))
        .rule(Rule::new(2, Form::MaxAttackers(25)));
    assert_eq!(max_requirements(&h), 25);
    assert!(matches!(
        check_declaration(&h, &everyone_to(tp(2))),
        Err(AttackIllegal::RestrictionDisobeyed(_))
    ));
    let first_25 = decl(&(1..=25).map(|c| (c, tp(4))).collect::<Vec<_>>());
    assert_eq!(check_declaration(&h, &first_25), Ok(25));

    let h = big_host()
        .rule(Rule::new(1, Form::Require))
        .rule(Rule::new(2, Form::CantAttack).attackers(&[1, 2, 3, 4, 5]));
    assert_eq!(max_requirements(&h), 35);
    let free = decl(&(6..=40).map(|c| (c, tp(5))).collect::<Vec<_>>());
    assert_eq!(check_declaration(&h, &free), Ok(35));

    let h = big_host();
    assert_eq!(max_requirements(&h), 0);
    assert_eq!(check_declaration(&h, &Declaration::new()), Ok(0));
    assert_eq!(attack_options(&h).attackers.len(), 40);
}
