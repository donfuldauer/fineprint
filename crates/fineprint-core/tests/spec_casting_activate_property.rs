// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Property tests for activating abilities, as seeded deterministic loops (the crate has no
//! proptest dev-dependency; R3) (REQ-CAST-001, REQ-DSL-007; CR 602.2, 602.5, 602.5a-b, 606.3,
//! 601.2h, 734.1, 734.2, 302.6). Black-box: written from the work-item brief only. Every name
//! is invented and neutral (R5).

#[path = "spec_casting_activate_support.rs"]
mod support;

use fineprint_core::casting::{
    ActivateOutcome, ActivationFacts, ActivationRefusal, CastKind, CastRequest, CostBasis,
    PayError, check_activation, pay_cost_node,
};
use fineprint_core::events::Phase;
use fineprint_core::mana::ManaType;
use fineprint_core::txn::Transactional;
use fineprint_dsl::ability::{ActivationLimit, ActivationTiming, CostAST};
use fineprint_dsl::expr::{ValueExpressionAST, Zone};
use support::*;

const CASES: u64 = 400;

// ---------------------------------------------------------------------------------------------
// generators
// ---------------------------------------------------------------------------------------------

fn gen_amount(g: &mut Gen) -> ValueExpressionAST {
    match g.below(12) {
        0 => unevaluable(),
        1 => lit(-1 - i64::try_from(g.below(3)).expect("small")),
        2 => lit(i64::MAX),
        3 => lit(i64::MIN),
        4 => lit(0),
        _ => lit(i64::try_from(g.below(4)).expect("small")),
    }
}

fn gen_zone(g: &mut Gen, allow_library: bool) -> Zone {
    let zones: &[Zone] = if allow_library {
        &[
            Zone::Graveyard,
            Zone::Hand,
            Zone::Battlefield,
            Zone::Library,
        ]
    } else {
        &[Zone::Graveyard, Zone::Hand, Zone::Battlefield]
    };
    g.pick(zones)
}

/// One node drawn from all 18 kinds (COMPOSITE nests up to `depth`).
fn gen_node(g: &mut Gen, depth: u32, allow_library: bool) -> CostAST {
    let kinds = if depth == 0 { 17 } else { 18 };
    match g.below(kinds) {
        0 => CostAST::PayMana {
            mana: mana(g.pick(&["{1}", "{R}", "{0}"])),
        },
        1 => CostAST::PayLife {
            amount: gen_amount(g),
        },
        2 => CostAST::TapSource,
        3 => CostAST::UntapSource,
        4 => CostAST::TapObjects {
            selector: sel(usize::try_from(g.below(4)).expect("small")),
            count: gen_amount(g),
        },
        5 => CostAST::Sacrifice {
            selector: sel(usize::try_from(g.below(4)).expect("small")),
            count: gen_amount(g),
        },
        6 => CostAST::Discard {
            selector: sel(usize::try_from(g.below(4)).expect("small")),
            count: gen_amount(g),
            random: g.pick(&[None, Some(false), Some(true)]),
        },
        7 => {
            let by_count = g.bool();
            CostAST::ExileFromZone {
                zone: gen_zone(g, allow_library),
                selector: sel(usize::try_from(g.below(4)).expect("small")),
                count: by_count.then(|| gen_amount(g)),
                min_total_mv: (!by_count).then(|| gen_amount(g)),
            }
        }
        8 => CostAST::RemoveCounters {
            from: sel(usize::try_from(g.below(4)).expect("small")),
            kind: COUNTER_A.to_owned(),
            amount: gen_amount(g),
        },
        9 => CostAST::PutCounters {
            on: sel(usize::try_from(g.below(4)).expect("small")),
            kind: COUNTER_A.to_owned(),
            amount: gen_amount(g),
        },
        10 => CostAST::ReturnToHand {
            selector: sel(usize::try_from(g.below(4)).expect("small")),
        },
        11 => CostAST::Reveal {
            selector: sel(usize::try_from(g.below(4)).expect("small")),
        },
        12 => CostAST::PayEnergy {
            amount: gen_amount(g),
        },
        13 => CostAST::CollectEvidence { n: gen_amount(g) },
        14 => CostAST::Forage,
        15 => CostAST::Waterbend {
            mana: mana(g.pick(&["{1}", "{2}", "{1}{U}", "{0}"])),
            creatures_only: false,
        },
        16 => CostAST::Loyalty {
            delta: gen_amount(g),
        },
        _ => {
            let n = 1 + g.below(3);
            CostAST::Composite {
                costs: (0..n)
                    .map(|_| gen_node(g, depth - 1, allow_library))
                    .collect(),
            }
        }
    }
}

/// A random world: objects 1..=12 spread over zones (P1 or P2), selectors 0..=3 over random
/// subsets, random life, energy, loyalty, pool, tapped flags, counters, foods and tappers.
fn gen_world(g: &mut Gen) -> Fake {
    let mut f = Fake::new();
    for id in 1..=12u64 {
        let owner = if g.below(5) == 0 { P2 } else { P1 };
        let zone = g.pick(&[
            Zone::Battlefield,
            Zone::Hand,
            Zone::Graveyard,
            Zone::Library,
            Zone::Exile,
        ]);
        let mut o = Obj::new(owner, zone);
        o.tapped = zone == Zone::Battlefield && g.below(3) == 0;
        o.mana_value = g.below(5);
        o.food = zone == Zone::Battlefield && g.below(4) == 0;
        o.tapper = zone == Zone::Battlefield && g.below(3) == 0;
        if g.bool() {
            o.counters.insert(COUNTER_A.to_owned(), g.below(4));
        }
        f.objects.insert(id, o);
    }
    for i in 0..4usize {
        let ids: Vec<u64> = (1..=12u64)
            .chain([SOURCE])
            .filter(|_| g.below(3) == 0)
            .collect();
        f = f.with_selector(i, &ids);
    }
    f.life.insert(P1, i64::try_from(g.below(6)).expect("small"));
    f.energy
        .insert(P1, i64::try_from(g.below(4)).expect("small"));
    f = f.with_loyalty(g.below(4));
    f.objects.get_mut(&SOURCE).expect("source").tapped = g.bool();
    let n = g.below(3);
    let units: Vec<_> = (0..n)
        .map(|k| unit(g.pick(&[ManaType::Red, ManaType::Blue]), 50 + k))
        .collect();
    f = f.with_units(&units);
    if g.below(6) == 0 {
        f.cannot_lose_life.insert(P1);
    }
    f.rng = g.draw();
    f
}

// ---------------------------------------------------------------------------------------------
// properties
// ---------------------------------------------------------------------------------------------

/// REQ-CAST-001, REQ-DSL-007 (S2h): over generated cost lists drawn from all 18 nodes (no
/// library zone, so no durable step) and generated worlds, every `RolledBack` reports and
/// leaves the exact pre-call state hash and priority player, and `record_activation` is called
/// exactly once on `Activated` and never otherwise; `activate` never returns an error
/// (CR 734.1, 734.2, 601.2h, 601.2i).
#[test]
fn req_cast_001_req_dsl_007_rollback_restores_hash_and_priority() {
    // CR 734.1, CR 734.2, CR 601.2h, CR 601.2i
    let mut g = Gen(0xac71_7a7e);
    let (mut rolled, mut committed) = (0u32, 0u32);
    for _ in 0..CASES {
        let mut base = gen_world(&mut g);
        let n = 1 + g.below(4);
        let items: Vec<CostAST> = (0..n).map(|_| gen_node(&mut g, 2, false)).collect();
        let with_mana = g.below(3) == 0;
        if with_mana {
            base.basis = CostBasis::from_mana_cost(Some(&mana("{1}")), None, &[], items).unwrap();
        } else {
            base.basis = CostBasis::free(items);
        }
        if g.below(4) == 0 {
            base.facts = ActivationFacts {
                is_loyalty: true,
                ..ok_facts()
            };
        }
        let answers = if with_mana { vec![pay_plain()] } else { vec![] };
        let (f, o) = run(base.clone(), &answers);
        match outcome(&o) {
            ActivateOutcome::RolledBack(rb) => {
                rolled += 1;
                assert_eq!(rb.state_hash, o.before);
                assert_eq!(o.after, o.before);
                assert_eq!(f, base);
                assert_eq!(rb.priority_player, o.priority_before);
                assert_eq!(f.priority_player(), base.priority_player());
                assert_eq!(f.record_calls, 0);
            }
            ActivateOutcome::Activated { stack_object, .. } => {
                committed += 1;
                assert_eq!(f.record_calls, 1);
                assert!(f.stack.contains(stack_object));
            }
            other => panic!("unexpected {other:?}"),
        }
    }
    assert!(
        rolled > 20 && committed > 20,
        "rolled {rolled}, committed {committed}"
    );
}

/// The S1 oracle.
fn oracle(req: &CastRequest, f: &ActivationFacts) -> Option<ActivationRefusal> {
    let ctx = &f.timing_context;
    let own = ctx.active_player == Some(ctx.player);
    let main = matches!(
        ctx.phase,
        Some(Phase::PrecombatMain | Phase::PostcombatMain)
    );
    let sorcery = own && main && ctx.stack_empty;
    if req.caster != f.controller {
        return Some(ActivationRefusal::NotController);
    }
    let t = f.timing.unwrap_or(ActivationTiming::Instant);
    let timing_ok = match t {
        ActivationTiming::Instant => true,
        ActivationTiming::Sorcery => sorcery,
        ActivationTiming::YourTurn => own,
        ActivationTiming::YourTurnBeforeEnd => own && ctx.phase != Some(Phase::Ending),
        ActivationTiming::OpponentTurn => !own,
        ActivationTiming::CombatOnly => ctx.phase == Some(Phase::Combat),
        // This generator's beginning and combat samples are upkeep and declare attackers.
        ActivationTiming::Upkeep => ctx.phase == Some(Phase::Beginning),
        ActivationTiming::YourUpkeep => own && ctx.phase == Some(Phase::Beginning),
        ActivationTiming::OpponentUpkeep => !own && ctx.phase == Some(Phase::Beginning),
        ActivationTiming::YourTurnBeforeAttackers => {
            own && matches!(ctx.phase, Some(Phase::Beginning | Phase::PrecombatMain))
        }
        ActivationTiming::DeclareAttackers => ctx.phase == Some(Phase::Combat),
        ActivationTiming::BeforeAttackers => {
            matches!(ctx.phase, Some(Phase::Beginning | Phase::PrecombatMain))
        }
        ActivationTiming::OpponentBeforeAttackers | ActivationTiming::OpponentBeforeCombat => {
            !own && matches!(ctx.phase, Some(Phase::Beginning | Phase::PrecombatMain))
        }
        ActivationTiming::BeforeBlockers
        | ActivationTiming::BeforeCombatDamage
        | ActivationTiming::BeforeEndOfCombat => matches!(
            ctx.phase,
            Some(Phase::Beginning | Phase::PrecombatMain | Phase::Combat)
        ),
        ActivationTiming::NotDuringCombat => ctx.phase != Some(Phase::Combat),
        ActivationTiming::DeclareBlockers
        | ActivationTiming::EndOfCombat
        | ActivationTiming::YourDraw => false,
    };
    if !timing_ok {
        return Some(ActivationRefusal::Timing(t));
    }
    if f.is_loyalty && !sorcery {
        return Some(ActivationRefusal::LoyaltyTiming);
    }
    if f.is_loyalty && f.loyalty_activated_this_turn {
        return Some(ActivationRefusal::LoyaltyAlreadyUsed);
    }
    if let Some(l) = f.limits {
        if l.per_turn.is_some_and(|n| f.uses_this_turn >= n) {
            return Some(ActivationRefusal::LimitPerTurn);
        }
        if l.per_game.is_some_and(|n| f.uses_this_game >= n) {
            return Some(ActivationRefusal::LimitPerGame);
        }
    }
    if !f.only_if_met {
        return Some(ActivationRefusal::OnlyIfNotMet);
    }
    if f.requires_tap_symbol
        && f.is_creature
        && !f.has_haste
        && f.controlled_since_turn >= f.controller_turn
    {
        return Some(ActivationRefusal::SummoningSick);
    }
    None
}

fn gen_facts(g: &mut Gen) -> ActivationFacts {
    let limit = |g: &mut Gen| {
        if g.bool() {
            Some(1 + u32::try_from(g.below(3)).expect("small"))
        } else {
            None
        }
    };
    let limits = if g.below(3) == 0 {
        None
    } else {
        Some(ActivationLimit {
            group: None,
            per_turn: limit(g),
            per_game: limit(g),
        })
    };
    ActivationFacts {
        controller: if g.below(6) == 0 { P2 } else { P1 },
        timing: g.pick(&[
            None,
            Some(ActivationTiming::Instant),
            Some(ActivationTiming::Sorcery),
            Some(ActivationTiming::YourTurn),
            Some(ActivationTiming::OpponentTurn),
            Some(ActivationTiming::CombatOnly),
            Some(ActivationTiming::YourUpkeep),
            Some(ActivationTiming::Upkeep),
            Some(ActivationTiming::OpponentUpkeep),
            Some(ActivationTiming::YourTurnBeforeAttackers),
            Some(ActivationTiming::DeclareAttackers),
            Some(ActivationTiming::DeclareBlockers),
            Some(ActivationTiming::EndOfCombat),
            Some(ActivationTiming::YourDraw),
        ]),
        limits,
        uses_this_turn: u32::try_from(g.below(4)).expect("small"),
        uses_this_game: u32::try_from(g.below(5)).expect("small"),
        permitted_activators: None,
        only_if_met: g.below(5) != 0,
        is_loyalty: g.below(3) == 0,
        loyalty_activated_this_turn: g.below(3) == 0,
        requires_tap_symbol: g.bool(),
        is_creature: g.bool(),
        has_haste: g.below(3) == 0,
        controlled_since_turn: g.below(6),
        controller_turn: g.below(6),
        timing_context: timing(
            g.bool(),
            g.pick(&[
                None,
                Some(Phase::Beginning),
                Some(Phase::PrecombatMain),
                Some(Phase::Combat),
                Some(Phase::PostcombatMain),
                Some(Phase::Ending),
            ]),
            g.bool(),
        ),
    }
}

/// REQ-CAST-001 (S1): `check_activation` is pure (the same inputs give the same answer, the
/// inputs are not changed) and agrees with an oracle written from S1 on generated facts
/// (CR 602.2, 602.5, 602.5a-b, 602.5d, 606.3, 302.6, 702.10c).
#[test]
fn req_cast_001_check_activation_matches_oracle() {
    // CR 602.2, CR 602.5a, CR 602.5b, CR 602.5d, CR 606.3, CR 302.6, CR 702.10c
    let mut g = Gen(0x5eed_0001);
    for _ in 0..(CASES * 10) {
        let f = gen_facts(&mut g);
        let req = CastRequest {
            caster: if g.below(6) == 0 { P2 } else { P1 },
            object: oid(SOURCE),
            kind: CastKind::Ability {
                ability_id: ABILITY_ID.to_owned(),
            },
        };
        let (f0, r0) = (f.clone(), req.clone());
        let a = check_activation(&req, &f);
        let b = check_activation(&req, &f);
        assert_eq!(a, b, "pure");
        assert_eq!((f.clone(), req.clone()), (f0, r0), "inputs untouched");
        assert_eq!(a, oracle(&req, &f), "{f:?} caster {:?}", req.caster);
    }
}

/// REQ-DSL-007 (S3): `pay_cost_node` leaves the state exactly unchanged on every `Err`, and
/// never panics, over generated nodes (all 18, nested COMPOSITE, untrusted amounts) and
/// generated worlds (R12).
#[test]
fn req_dsl_007_pay_cost_node_unchanged_on_err() {
    // CR 601.2h "Partial payments are not allowed.", CR 118.3
    let mut g = Gen(0x0dd_ba11);
    let (mut errs, mut oks) = (0u32, 0u32);
    for _ in 0..(CASES * 3) {
        let mut f = gen_world(&mut g);
        if g.below(8) == 0 {
            f.fail_apply = true;
        }
        if g.below(8) == 0 {
            f.fail_adjust = true;
        }
        let node = gen_node(&mut g, 3, true);
        let before = f.clone();
        match pay_cost_node(&mut f, P1, oid(SOURCE), &node) {
            Ok(_) => oks += 1,
            Err(_) => {
                errs += 1;
                assert_eq!(f, before, "{node:?}");
            }
        }
    }
    assert!(errs > 50 && oks > 50, "errs {errs}, oks {oks}");
}

/// Disjoint parts for the order property: each draws on its own resource or object set.
fn disjoint_parts(g: &mut Gen) -> Vec<CostAST> {
    let mut parts = Vec::new();
    let amt = |g: &mut Gen| lit(i64::try_from(g.below(4)).expect("small"));
    if g.bool() {
        parts.push(CostAST::PayLife { amount: amt(g) });
    }
    if g.bool() {
        parts.push(CostAST::PayEnergy { amount: amt(g) });
    }
    if g.bool() {
        parts.push(CostAST::TapObjects {
            selector: sel(0),
            count: amt(g),
        });
    }
    if g.bool() {
        parts.push(CostAST::Sacrifice {
            selector: sel(1),
            count: amt(g),
        });
    }
    if g.bool() {
        parts.push(CostAST::Discard {
            selector: sel(2),
            count: amt(g),
            random: None,
        });
    }
    if g.bool() {
        parts.push(CostAST::ExileFromZone {
            zone: Zone::Graveyard,
            selector: sel(3),
            count: Some(amt(g)),
            min_total_mv: None,
        });
    }
    if g.bool() {
        parts.push(CostAST::Loyalty {
            delta: lit(i64::try_from(g.below(5)).expect("small") - 2),
        });
    }
    if g.bool() {
        parts.push(CostAST::TapSource);
    }
    if parts.is_empty() {
        parts.push(CostAST::TapSource);
    }
    parts
}

/// A world where the four selectors are disjoint: 0 over battlefield objects 1-4, 1 over
/// battlefield objects 5-7, 2 over hand cards 20-23, 3 over graveyard cards 30-33.
fn disjoint_world(g: &mut Gen) -> Fake {
    let mut f = Fake::new()
        .with_objs(&[1, 2, 3, 4, 5, 6, 7], Zone::Battlefield)
        .with_objs(&[20, 21, 22, 23], Zone::Hand)
        .with_objs(&[30, 31, 32, 33], Zone::Graveyard);
    let pick = |g: &mut Gen, ids: &[u64]| -> Vec<u64> {
        ids.iter().copied().filter(|_| g.below(3) != 0).collect()
    };
    let s0 = pick(g, &[1, 2, 3, 4]);
    let s1 = pick(g, &[5, 6, 7]);
    let s2 = pick(g, &[20, 21, 22, 23]);
    let s3 = pick(g, &[30, 31, 32, 33]);
    f = f
        .with_selector(0, &s0)
        .with_selector(1, &s1)
        .with_selector(2, &s2)
        .with_selector(3, &s3);
    for id in 1..=4u64 {
        f.objects.get_mut(&id).expect("obj").tapped = g.below(4) == 0;
    }
    f.life.insert(P1, i64::try_from(g.below(4)).expect("small"));
    f.energy
        .insert(P1, i64::try_from(g.below(4)).expect("small"));
    f.objects.get_mut(&SOURCE).expect("source").tapped = g.below(4) == 0;
    f.with_loyalty(g.below(3))
}

fn permutations(n: usize) -> Vec<Vec<usize>> {
    if n == 0 {
        return vec![Vec::new()];
    }
    let mut out = Vec::new();
    for p in permutations(n - 1) {
        for k in 0..=p.len() {
            let mut q = p.clone();
            q.insert(k, n - 1);
            out.push(q);
        }
    }
    out
}

/// REQ-DSL-007 (S3, claim tested): for a COMPOSITE whose parts are each of a different kind and
/// draw on pairwise disjoint resources and objects (life, energy, the source's loyalty, the
/// source's {T}, and four disjoint selectors), whether it is payable does not depend on the
/// order of the parts, and when payable the resulting objects, life, energy and loyalty are the
/// same for every order (only the call log order may differ) (CR 601.2h "in any order").
#[test]
fn req_dsl_007_composite_order_independent_for_disjoint_parts() {
    // CR 601.2h, CR 606.5
    let mut g = Gen(0xc0ff_ee00);
    for _ in 0..CASES {
        let world = disjoint_world(&mut g);
        let parts = disjoint_parts(&mut g);
        let mut reference: Option<(bool, Fake)> = None;
        let perms = permutations(parts.len().min(5));
        for perm in perms.iter().take(24) {
            let mut ordered: Vec<CostAST> = perm.iter().map(|&k| parts[k].clone()).collect();
            ordered.extend(parts.iter().skip(5).cloned());
            let mut f = world.clone();
            let r = pay_cost_node(
                &mut f,
                P1,
                oid(SOURCE),
                &CostAST::Composite { costs: ordered },
            );
            if let Err(e) = &r {
                assert_eq!(e, &PayError::Unpayable);
                assert_eq!(f, world);
            }
            let mut norm = f.clone();
            norm.calls.clear();
            match &reference {
                None => reference = Some((r.is_ok(), norm)),
                Some((ok, st)) => {
                    assert_eq!(*ok, r.is_ok(), "payability depends on order: {parts:?}");
                    assert_eq!(*st, norm, "result depends on order: {parts:?}");
                }
            }
        }
    }
}

/// REQ-CAST-001 (S5): the same activation from the same world gives the same outcome and final
/// hash on repeated runs and on a session replay (R3).
#[test]
fn req_cast_001_activation_repeatable_over_generated_worlds() {
    // CR 601.2h, CR 734.1
    let mut g = Gen(0xdead_10cc);
    for _ in 0..(CASES / 4) {
        let mut base = gen_world(&mut g);
        let n = 1 + g.below(3);
        base.basis = CostBasis::free((0..n).map(|_| gen_node(&mut g, 1, true)).collect());
        let (f1, o1) = run(base.clone(), &[]);
        let (f2, o2) = run(base.clone(), &[]);
        assert_eq!(o1, o2);
        assert_eq!(f1.state_hash(), f2.state_hash());
        let replay =
            fineprint_core::choice::ChoiceSession::replay(base.clone(), procedure(request()), &[])
                .expect("replays");
        let (f3, o3) = done(&replay);
        assert_eq!(o3, &o1);
        assert_eq!(f3.state_hash(), f1.state_hash());
    }
}
