// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Spec tests for activating abilities (SRS 7.1, activation 602.2 follows the same steps):
//! the activation restrictions (`check_activation`), the whole activation procedure with exact
//! rollback (`activate`), and the payment and failure of every cost node (`pay_cost_node`,
//! `cost_node_is_late`) (REQ-CAST-001, REQ-DSL-007; CR 602.2, 602.2a-b, 602.5, 602.5a-d,
//! 601.2f-i, 302.6, 702.10c, 606.2-606.6, 118.3, 118.3b, 118.5, 118.6, 119.4, 119.8, 107.5,
//! 107.6, 107.14, 701.9a-b, 701.13a, 701.20a-b, 701.21a, 701.26a-b, 701.59a-b, 701.61a,
//! 701.67a-b, 113.7a, 734.1, 734.2). Black-box: written from the work-item brief only. Every
//! name is invented and neutral (R5).

#[path = "spec_casting_activate_support.rs"]
mod support;

use fineprint_core::casting::{
    ActivateOutcome, ActivateRolledBack, ActivateStopReason, ActivationFacts, ActivationRefusal,
    CastKind, CastRequest, CastStep, CostAction, CostBasis, CostResource, ManaActivation, PayError,
    ReductionStep, StopReason, TargetSlotSpec, check_activation, cost_node_is_late, pay_cost_node,
};
use fineprint_core::choice::{ChoiceResponse, ChoiceSession};
use fineprint_core::events::Phase;
use fineprint_core::mana::ManaType;
use fineprint_core::permanent::Permanents;
use fineprint_core::txn::Transactional;
use fineprint_dsl::ability::{ActivationLimit, ActivationTiming, CostAST};
use fineprint_dsl::expr::Zone;
use support::*;

// ---------------------------------------------------------------------------------------------
// helpers
// ---------------------------------------------------------------------------------------------

const ALL_TIMINGS: [ActivationTiming; 21] = [
    ActivationTiming::Instant,
    ActivationTiming::Sorcery,
    ActivationTiming::YourTurn,
    ActivationTiming::OpponentTurn,
    ActivationTiming::CombatOnly,
    ActivationTiming::YourUpkeep,
    ActivationTiming::Upkeep,
    ActivationTiming::OpponentUpkeep,
    ActivationTiming::YourTurnBeforeAttackers,
    ActivationTiming::DeclareAttackers,
    ActivationTiming::DeclareBlockers,
    ActivationTiming::EndOfCombat,
    ActivationTiming::YourDraw,
    ActivationTiming::BeforeAttackers,
    ActivationTiming::OpponentBeforeAttackers,
    ActivationTiming::OpponentBeforeCombat,
    ActivationTiming::BeforeBlockers,
    ActivationTiming::BeforeEndOfCombat,
    ActivationTiming::NotDuringCombat,
    ActivationTiming::BeforeCombatDamage,
    ActivationTiming::YourTurnBeforeEnd,
];

const ALL_PHASES: [Option<Phase>; 6] = [
    None,
    Some(Phase::Beginning),
    Some(Phase::PrecombatMain),
    Some(Phase::Combat),
    Some(Phase::PostcombatMain),
    Some(Phase::Ending),
];

fn facts_with(f: impl FnOnce(&mut ActivationFacts)) -> ActivationFacts {
    let mut x = ok_facts();
    f(&mut x);
    x
}

fn check(f: &ActivationFacts) -> Option<ActivationRefusal> {
    check_activation(&request(), f)
}

fn pay(f: &mut Fake, node: &CostAST) -> Result<ManaActivation, PayError> {
    pay_cost_node(f, P1, oid(SOURCE), node)
}

/// Pays `node` and asserts `Err(Unpayable)` and an unchanged state (S3).
#[track_caller]
fn assert_unpayable(f: &mut Fake, node: &CostAST) {
    let before = f.clone();
    let r = pay(f, node);
    assert_eq!(r, Err(PayError::Unpayable), "{node:?}");
    assert_eq!(*f, before, "state unchanged after a failed {node:?}");
}

/// Pays `node` and asserts `Ok` (returning the result).
#[track_caller]
fn assert_paid(f: &mut Fake, node: &CostAST) -> ManaActivation {
    match pay(f, node) {
        Ok(m) => m,
        Err(e) => panic!("{node:?} should be payable, got {e:?}"),
    }
}

fn tap_objects(i: usize, n: i64) -> CostAST {
    CostAST::TapObjects {
        selector: sel(i),
        count: lit(n),
    }
}

fn sacrifice(i: usize, n: i64) -> CostAST {
    CostAST::Sacrifice {
        selector: sel(i),
        count: lit(n),
    }
}

fn discard(i: usize, n: i64, random: Option<bool>) -> CostAST {
    CostAST::Discard {
        selector: sel(i),
        count: lit(n),
        random,
    }
}

fn exile_count(zone: Zone, i: usize, n: i64) -> CostAST {
    CostAST::ExileFromZone {
        zone,
        selector: sel(i),
        count: Some(lit(n)),
        min_total_mv: None,
    }
}

fn exile_mv(zone: Zone, i: usize, n: i64) -> CostAST {
    CostAST::ExileFromZone {
        zone,
        selector: sel(i),
        count: None,
        min_total_mv: Some(lit(n)),
    }
}

fn remove_counters(i: usize, n: i64) -> CostAST {
    CostAST::RemoveCounters {
        from: sel(i),
        kind: COUNTER_A.to_owned(),
        amount: lit(n),
    }
}

fn put_counters(i: usize, n: i64) -> CostAST {
    CostAST::PutCounters {
        on: sel(i),
        kind: COUNTER_A.to_owned(),
        amount: lit(n),
    }
}

fn pay_life(n: i64) -> CostAST {
    CostAST::PayLife { amount: lit(n) }
}

fn pay_energy(n: i64) -> CostAST {
    CostAST::PayEnergy { amount: lit(n) }
}

fn loyalty(n: i64) -> CostAST {
    CostAST::Loyalty { delta: lit(n) }
}

fn evidence(n: i64) -> CostAST {
    CostAST::CollectEvidence { n: lit(n) }
}

fn waterbend(m: &str) -> CostAST {
    CostAST::Waterbend {
        mana: mana(m),
        creatures_only: false,
    }
}

fn composite(costs: Vec<CostAST>) -> CostAST {
    CostAST::Composite { costs }
}

/// An object owned and controlled by P1 in `zone` with mana value `mv`.
fn card(zone: Zone, mv: u64) -> Obj {
    Obj {
        mana_value: mv,
        ..Obj::new(P1, zone)
    }
}

fn with_counters(o: Obj, kind: &str, n: u64) -> Obj {
    let mut o = o;
    o.counters.insert(kind.to_owned(), n);
    o
}

fn rolled_back(o: &Observed) -> ActivateRolledBack {
    match outcome(o) {
        ActivateOutcome::RolledBack(rb) => *rb,
        other => panic!("expected RolledBack, got {other:?}"),
    }
}

fn activated(o: &Observed) -> u64 {
    match outcome(o) {
        ActivateOutcome::Activated { stack_object, .. } => stack_object.get(),
        other => panic!("expected Activated, got {other:?}"),
    }
}

/// CR 734.1, 734.2 (S2h): the rollback restored the exact pre-call state and priority, and
/// `record_activation` was not called.
#[track_caller]
fn assert_exact_rollback(f: &Fake, o: &Observed, base: &Fake) {
    let rb = rolled_back(o);
    assert_eq!(
        rb.state_hash, o.before,
        "reported hash = hash before the call"
    );
    assert_eq!(o.after, o.before, "state hash restored");
    assert_eq!(f.state_hash(), base.state_hash());
    assert_eq!(f, base, "the fake equals its pre-call value");
    assert_eq!(rb.priority_player, o.priority_before, "CR 734.2");
    assert_eq!(o.priority_after, o.priority_before);
    assert_eq!(f.record_calls, 0, "record_activation not called");
}

// =============================================================================================
// 1. check_activation (S1)
// =============================================================================================

/// REQ-CAST-001: all checks pass under the default facts (CR 602.2, 602.5).
#[test]
fn req_cast_001_check_all_pass() {
    // CR 602.2, CR 602.5
    assert_eq!(check(&ok_facts()), None);
}

/// REQ-CAST-001: only the controller may activate (CR 602.2).
#[test]
fn req_cast_001_check_not_controller() {
    // CR 602.2 "Only an object's controller ... can activate its activated ability"
    let f = facts_with(|f| f.controller = P2);
    assert_eq!(check(&f), Some(ActivationRefusal::NotController));
    let req = CastRequest {
        caster: P2,
        ..request()
    };
    assert_eq!(
        check_activation(&req, &ok_facts()),
        Some(ActivationRefusal::NotController)
    );
    let f2 = facts_with(|f| f.controller = P2);
    assert_eq!(
        check_activation(&req, &f2),
        None,
        "P2 activating P2's ability"
    );
}

/// REQ-CAST-001: sorcery timing refuses with `Timing(Sorcery)` outside own main phase with an
/// empty stack (CR 602.5d, 307.5, 117.1a).
#[test]
fn req_cast_001_check_timing_sorcery() {
    // CR 602.5d, CR 307.5, CR 117.1a
    let t = Some(ActivationTiming::Sorcery);
    let cases = [
        (timing(true, Some(Phase::PrecombatMain), true), None),
        (timing(true, Some(Phase::PostcombatMain), true), None),
        (
            timing(true, Some(Phase::PrecombatMain), false),
            Some(ActivationRefusal::Timing(ActivationTiming::Sorcery)),
        ),
        (
            timing(false, Some(Phase::PrecombatMain), true),
            Some(ActivationRefusal::Timing(ActivationTiming::Sorcery)),
        ),
        (
            timing(true, Some(Phase::Combat), true),
            Some(ActivationRefusal::Timing(ActivationTiming::Sorcery)),
        ),
        (
            timing(true, Some(Phase::Beginning), true),
            Some(ActivationRefusal::Timing(ActivationTiming::Sorcery)),
        ),
        (
            timing(true, None, true),
            Some(ActivationRefusal::Timing(ActivationTiming::Sorcery)),
        ),
    ];
    for (ctx, want) in cases {
        let f = facts_with(|f| {
            f.timing = t;
            f.timing_context = ctx;
        });
        assert_eq!(check(&f), want, "{ctx:?}");
    }
}

/// REQ-CAST-001, REQ-DSL-013, CR 800.4j: with no active player it is nobody's turn, so neither
/// `YOUR_TURN` nor `OPPONENT_TURN` allows the activation.
#[test]
fn req_cast_001_check_timing_without_active_player() {
    for t in [ActivationTiming::YourTurn, ActivationTiming::OpponentTurn] {
        let f = facts_with(|f| {
            f.timing = Some(t);
            f.timing_context.active_player = None;
        });
        assert_eq!(check(&f), Some(ActivationRefusal::Timing(t)));
    }
}

/// REQ-CAST-001: the other four timings in and out of their windows, including `None` ==
/// `INSTANT` (CR 117.1a, 602.5d, 307.5).
#[test]
fn req_cast_001_check_timing_each_kind() {
    // CR 117.1a, CR 602.5d, CR 307.5
    let your = ActivationRefusal::Timing(ActivationTiming::YourTurn);
    let opp = ActivationRefusal::Timing(ActivationTiming::OpponentTurn);
    let combat = ActivationRefusal::Timing(ActivationTiming::CombatOnly);
    let cases = [
        (None, timing(false, Some(Phase::Combat), false), None),
        (
            Some(ActivationTiming::Instant),
            timing(false, Some(Phase::Ending), false),
            None,
        ),
        (
            Some(ActivationTiming::YourTurn),
            timing(true, Some(Phase::Combat), false),
            None,
        ),
        (
            Some(ActivationTiming::YourTurn),
            timing(false, Some(Phase::PrecombatMain), true),
            Some(your),
        ),
        (
            Some(ActivationTiming::OpponentTurn),
            timing(false, Some(Phase::Ending), false),
            None,
        ),
        (
            Some(ActivationTiming::OpponentTurn),
            timing(true, Some(Phase::PrecombatMain), true),
            Some(opp),
        ),
        (
            Some(ActivationTiming::CombatOnly),
            timing(true, Some(Phase::Combat), false),
            None,
        ),
        (
            Some(ActivationTiming::CombatOnly),
            timing(false, Some(Phase::Combat), true),
            None,
        ),
        (
            Some(ActivationTiming::CombatOnly),
            timing(true, Some(Phase::PrecombatMain), true),
            Some(combat),
        ),
        (
            Some(ActivationTiming::CombatOnly),
            timing(false, Some(Phase::Ending), true),
            Some(combat),
        ),
    ];
    for (t, ctx, want) in cases {
        let f = facts_with(|f| {
            f.timing = t;
            f.timing_context = ctx;
        });
        assert_eq!(check(&f), want, "{t:?} {ctx:?}");
    }
}

/// The S1 timing oracle.
fn timing_ok(t: Option<ActivationTiming>, own: bool, phase: Option<Phase>, empty: bool) -> bool {
    let main = matches!(phase, Some(Phase::PrecombatMain | Phase::PostcombatMain));
    match t.unwrap_or(ActivationTiming::Instant) {
        ActivationTiming::Instant => true,
        ActivationTiming::Sorcery => own && main && empty,
        ActivationTiming::YourTurn => own,
        ActivationTiming::YourTurnBeforeEnd => own && phase != Some(Phase::Ending),
        ActivationTiming::OpponentTurn => !own,
        ActivationTiming::CombatOnly => phase == Some(Phase::Combat),
        // This grid uses upkeep and declare attackers as its step samples.
        ActivationTiming::Upkeep => phase == Some(Phase::Beginning),
        ActivationTiming::YourUpkeep => own && phase == Some(Phase::Beginning),
        ActivationTiming::OpponentUpkeep => !own && phase == Some(Phase::Beginning),
        ActivationTiming::YourTurnBeforeAttackers => {
            own && matches!(phase, Some(Phase::Beginning | Phase::PrecombatMain))
        }
        ActivationTiming::DeclareAttackers => phase == Some(Phase::Combat),
        ActivationTiming::BeforeAttackers => {
            matches!(phase, Some(Phase::Beginning | Phase::PrecombatMain))
        }
        ActivationTiming::OpponentBeforeAttackers | ActivationTiming::OpponentBeforeCombat => {
            !own && matches!(phase, Some(Phase::Beginning | Phase::PrecombatMain))
        }
        ActivationTiming::BeforeBlockers
        | ActivationTiming::BeforeCombatDamage
        | ActivationTiming::BeforeEndOfCombat => matches!(
            phase,
            Some(Phase::Beginning | Phase::PrecombatMain | Phase::Combat)
        ),
        ActivationTiming::NotDuringCombat => phase != Some(Phase::Combat),
        ActivationTiming::DeclareBlockers
        | ActivationTiming::EndOfCombat
        | ActivationTiming::YourDraw => false,
    }
}

/// REQ-CAST-001: every timing over own/opponent turn x phase x stack empty/non-empty agrees
/// with S1, and a refusal carries the failing timing (CR 117.1a, 602.5d, 307.5).
#[test]
fn req_cast_001_check_timing_full_grid() {
    // CR 117.1a, CR 602.5d, CR 307.5
    let mut timings: Vec<Option<ActivationTiming>> = vec![None];
    timings.extend(ALL_TIMINGS.iter().copied().map(Some));
    for t in timings {
        for own in [true, false] {
            for phase in ALL_PHASES {
                for empty in [true, false] {
                    let f = facts_with(|f| {
                        f.timing = t;
                        f.timing_context = timing(own, phase, empty);
                    });
                    let want = if timing_ok(t, own, phase, empty) {
                        None
                    } else {
                        Some(ActivationRefusal::Timing(
                            t.unwrap_or(ActivationTiming::Instant),
                        ))
                    };
                    assert_eq!(check(&f), want, "{t:?} own={own} {phase:?} empty={empty}");
                }
            }
        }
    }
}

/// REQ-CAST-001: a loyalty ability needs sorcery timing (CR 606.3).
#[test]
fn req_cast_001_check_loyalty_timing() {
    // CR 606.3 "any time they have priority and the stack is empty during a main phase of
    // their turn"
    for (ctx, want) in [
        (sorcery_ctx(), None),
        (
            timing(true, Some(Phase::PrecombatMain), false),
            Some(ActivationRefusal::LoyaltyTiming),
        ),
        (
            timing(false, Some(Phase::PrecombatMain), true),
            Some(ActivationRefusal::LoyaltyTiming),
        ),
        (
            timing(true, Some(Phase::Combat), true),
            Some(ActivationRefusal::LoyaltyTiming),
        ),
        (timing(true, Some(Phase::PostcombatMain), true), None),
    ] {
        let f = facts_with(|f| {
            f.is_loyalty = true;
            f.timing_context = ctx;
        });
        assert_eq!(check(&f), want, "{ctx:?}");
    }
}

/// REQ-CAST-001: once per permanent per turn, whoever activated earlier (CR 606.3).
#[test]
fn req_cast_001_check_loyalty_once_per_turn() {
    // CR 606.3 "only if no player has previously activated a loyalty ability of that permanent
    // that turn"
    let f = facts_with(|f| {
        f.is_loyalty = true;
        f.loyalty_activated_this_turn = true;
    });
    assert_eq!(check(&f), Some(ActivationRefusal::LoyaltyAlreadyUsed));
    // Not a loyalty ability: the mark does not matter.
    let g = facts_with(|f| f.loyalty_activated_this_turn = true);
    assert_eq!(check(&g), None);
}

/// REQ-CAST-001: a loyalty ability must satisfy both its own timing and the loyalty timing
/// (CR 606.3, 602.5d).
#[test]
fn req_cast_001_check_loyalty_and_own_timing() {
    // CR 606.3, CR 602.5d
    // In combat: the own timing (combat only) passes, the loyalty timing fails.
    let a = facts_with(|f| {
        f.is_loyalty = true;
        f.timing = Some(ActivationTiming::CombatOnly);
        f.timing_context = timing(true, Some(Phase::Combat), true);
    });
    assert_eq!(check(&a), Some(ActivationRefusal::LoyaltyTiming));
    // In a main phase: the own timing fails first.
    let b = facts_with(|f| {
        f.is_loyalty = true;
        f.timing = Some(ActivationTiming::CombatOnly);
    });
    assert_eq!(
        check(&b),
        Some(ActivationRefusal::Timing(ActivationTiming::CombatOnly))
    );
    // Opponent-turn-only loyalty ability: never both.
    let c = facts_with(|f| {
        f.is_loyalty = true;
        f.timing = Some(ActivationTiming::OpponentTurn);
    });
    assert_eq!(
        check(&c),
        Some(ActivationRefusal::Timing(ActivationTiming::OpponentTurn))
    );
    // Sorcery + loyalty in sorcery timing: fine.
    let d = facts_with(|f| {
        f.is_loyalty = true;
        f.timing = Some(ActivationTiming::Sorcery);
    });
    assert_eq!(check(&d), None);
}

/// REQ-CAST-001: per-turn limit boundary n-1 ok, n refused (CR 602.5b, 602.1b).
#[test]
fn req_cast_001_check_limit_per_turn() {
    // CR 602.5b, CR 602.1b
    for n in [1u32, 2, 5] {
        let lim = Some(ActivationLimit {
            group: None,
            per_turn: Some(n),
            per_game: None,
        });
        let ok = facts_with(|f| {
            f.limits = lim;
            f.uses_this_turn = n - 1;
            f.uses_this_game = 1000;
        });
        assert_eq!(check(&ok), None);
        let no = facts_with(|f| {
            f.limits = lim;
            f.uses_this_turn = n;
        });
        assert_eq!(check(&no), Some(ActivationRefusal::LimitPerTurn));
        let more = facts_with(|f| {
            f.limits = lim;
            f.uses_this_turn = n + 7;
        });
        assert_eq!(check(&more), Some(ActivationRefusal::LimitPerTurn));
    }
}

/// REQ-CAST-001: per-game limit boundary (CR 602.5b, 602.1b).
#[test]
fn req_cast_001_check_limit_per_game() {
    // CR 602.5b, CR 602.1b
    for n in [1u32, 3] {
        let lim = Some(ActivationLimit {
            group: None,
            per_turn: None,
            per_game: Some(n),
        });
        let ok = facts_with(|f| {
            f.limits = lim;
            f.uses_this_game = n - 1;
            f.uses_this_turn = 1000;
        });
        assert_eq!(check(&ok), None);
        let no = facts_with(|f| {
            f.limits = lim;
            f.uses_this_game = n;
        });
        assert_eq!(check(&no), Some(ActivationRefusal::LimitPerGame));
    }
    // Both limits: per turn is checked first.
    let both = facts_with(|f| {
        f.limits = Some(ActivationLimit {
            group: None,
            per_turn: Some(1),
            per_game: Some(1),
        });
        f.uses_this_turn = 1;
        f.uses_this_game = 1;
    });
    assert_eq!(check(&both), Some(ActivationRefusal::LimitPerTurn));
}

/// REQ-CAST-001: absent limits never refuse, whatever the counts (CR 602.5b).
#[test]
fn req_cast_001_check_absent_limits() {
    // CR 602.5b
    let f = facts_with(|f| {
        f.limits = None;
        f.uses_this_turn = u32::MAX;
        f.uses_this_game = u32::MAX;
    });
    assert_eq!(check(&f), None);
    let g = facts_with(|f| {
        f.limits = Some(ActivationLimit {
            group: None,
            per_turn: None,
            per_game: Some(u32::MAX),
        });
        f.uses_this_turn = u32::MAX;
    });
    assert_eq!(check(&g), None);
}

/// REQ-CAST-001: "activate only if" (CR 602.1b).
#[test]
fn req_cast_001_check_only_if() {
    // CR 602.1b "may restrict when a player can activate the ability"
    let f = facts_with(|f| f.only_if_met = false);
    assert_eq!(check(&f), Some(ActivationRefusal::OnlyIfNotMet));
}

/// REQ-CAST-001: the check order with several failing conditions (S1).
#[test]
fn req_cast_001_check_order() {
    // CR 602.2, CR 602.5, CR 602.5a, CR 602.5b, CR 606.3, CR 602.1b
    let mut f = ActivationFacts {
        controller: P2,
        timing: Some(ActivationTiming::YourTurn),
        limits: Some(ActivationLimit {
            group: None,
            per_turn: Some(1),
            per_game: Some(1),
        }),
        uses_this_turn: 1,
        uses_this_game: 1,
        permitted_activators: None,
        only_if_met: false,
        is_loyalty: true,
        loyalty_activated_this_turn: true,
        requires_tap_symbol: true,
        is_creature: true,
        has_haste: false,
        controlled_since_turn: 4,
        controller_turn: 4,
        timing_context: timing(false, Some(Phase::Combat), false),
    };
    let order = [
        ActivationRefusal::NotController,
        ActivationRefusal::Timing(ActivationTiming::YourTurn),
        ActivationRefusal::LoyaltyTiming,
        ActivationRefusal::LoyaltyAlreadyUsed,
        ActivationRefusal::LimitPerTurn,
        ActivationRefusal::LimitPerGame,
        ActivationRefusal::OnlyIfNotMet,
        ActivationRefusal::SummoningSick,
    ];
    for want in order {
        assert_eq!(check(&f), Some(want));
        match want {
            ActivationRefusal::NotController => f.controller = P1,
            ActivationRefusal::Timing(_) => {
                f.timing_context = timing(true, Some(Phase::Combat), false);
            }
            ActivationRefusal::LoyaltyTiming => f.timing_context = sorcery_ctx(),
            ActivationRefusal::LoyaltyAlreadyUsed => f.loyalty_activated_this_turn = false,
            ActivationRefusal::LimitPerTurn => f.uses_this_turn = 0,
            ActivationRefusal::LimitPerGame => f.uses_this_game = 0,
            ActivationRefusal::OnlyIfNotMet => f.only_if_met = true,
            ActivationRefusal::SummoningSick => f.has_haste = true,
        }
    }
    assert_eq!(check(&f), None);
}

// =============================================================================================
// 2. summoning sickness (S1, CR 602.5a, 302.6, 702.10c)
// =============================================================================================

/// REQ-CAST-001 (acceptance: continuous-control tracking): the {T}/{Q} rule on
/// (controlled_since_turn, controller_turn) across creature x tap symbol x haste
/// (CR 602.5a, 302.6, 702.10c, 107.5, 107.6).
#[test]
fn req_cast_001_summoning_sickness_table() {
    // CR 602.5a, CR 302.6, CR 702.10c, CR 107.5, CR 107.6
    for creature in [true, false] {
        for tap in [true, false] {
            for haste in [true, false] {
                for (since, turn, sick_if_applicable) in [
                    (3u64, 4u64, false),
                    (4, 4, true),
                    (5, 4, true),
                    (0, 1, false),
                    (1, 1, true),
                ] {
                    let f = facts_with(|f| {
                        f.is_creature = creature;
                        f.requires_tap_symbol = tap;
                        f.has_haste = haste;
                        f.controlled_since_turn = since;
                        f.controller_turn = turn;
                    });
                    let sick = creature && tap && !haste && sick_if_applicable;
                    let want = sick.then_some(ActivationRefusal::SummoningSick);
                    assert_eq!(
                        check(&f),
                        want,
                        "creature={creature} tap={tap} haste={haste} ({since},{turn})"
                    );
                }
            }
        }
    }
}

/// REQ-CAST-001: the boundary: control that began on the controller's current turn is too
/// late (CR 302.6 "since their most recent turn began").
#[test]
fn req_cast_001_summoning_sickness_boundary() {
    // CR 302.6, CR 602.5a
    let sick = facts_with(|f| {
        f.is_creature = true;
        f.requires_tap_symbol = true;
        f.controlled_since_turn = 4;
        f.controller_turn = 4;
    });
    assert_eq!(check(&sick), Some(ActivationRefusal::SummoningSick));
    let hasty = ActivationFacts {
        has_haste: true,
        ..sick.clone()
    };
    assert_eq!(check(&hasty), None, "CR 702.10c");
    let earlier = ActivationFacts {
        controlled_since_turn: 3,
        ..sick
    };
    assert_eq!(check(&earlier), None);
}

/// REQ-CAST-001 (acceptance): the check agrees with the continuous-control tracking of
/// `Permanent::controlled_continuously_since_start_of` for every pair of a grid
/// (CR 302.6, 602.5a).
#[test]
fn req_cast_001_summoning_sickness_matches_continuous_control() {
    // CR 302.6, CR 602.5a
    let turns: Vec<u64> = (0..12).chain([u64::MAX - 1, u64::MAX]).collect();
    for &since in &turns {
        let mut perms = Permanents::new();
        perms.enter(oid(1), P1, since).expect("enters");
        let perm = perms.get(oid(1)).expect("present");
        for &turn in &turns {
            let f = facts_with(|f| {
                f.is_creature = true;
                f.requires_tap_symbol = true;
                f.controlled_since_turn = perm.controlled_since_turn();
                f.controller_turn = turn;
            });
            let continuous = perm.controlled_continuously_since_start_of(turn);
            assert_eq!(continuous, since < turn);
            assert_eq!(
                check(&f) == Some(ActivationRefusal::SummoningSick),
                !continuous,
                "({since},{turn})"
            );
        }
    }
}

// =============================================================================================
// 3. pay_cost_node (S3), one payment and one failure test per node
// =============================================================================================

/// REQ-DSL-007: PAY_MANA is not a non-mana node: Illegal, nothing changes (S3). Its payment is
/// the activation's mana part, see `req_cast_001_activate_mana_part_paid_from_pool`.
#[test]
fn req_dsl_007_pay_mana_is_illegal() {
    // CR 601.2h, CR 602.2b
    let mut f = Fake::new().with_units(&[unit(ManaType::Red, 1)]);
    let before = f.clone();
    let r = pay(&mut f, &CostAST::PayMana { mana: mana("{1}") });
    assert!(matches!(r, Err(PayError::Illegal(_))), "{r:?}");
    assert_eq!(f, before);
}

/// REQ-DSL-007: PAY_LIFE pays: adjust_resource(Life, -a) (CR 118.3b, 119.4).
#[test]
fn req_dsl_007_pay_life_pays() {
    // CR 118.3b, CR 119.4
    let mut f = Fake::new();
    let m = assert_paid(&mut f, &pay_life(3));
    assert!(!m.library_touching);
    assert_eq!(f.life_of(P1), 17);
    assert_eq!(f.calls, vec![adjust_call(CostResource::Life, -3)]);
}

/// REQ-DSL-007: PAY_LIFE boundaries: 0 (nothing applied), exactly the life total, life + 1,
/// a player who can't lose life (CR 118.3, 118.3b, 119.4, 119.8).
#[test]
fn req_dsl_007_pay_life_boundaries() {
    // CR 118.3b "(Players can always pay 0 life.)", CR 119.4, CR 119.8, CR 118.3
    let mut f = Fake::new();
    let before = f.clone();
    assert_paid(&mut f, &pay_life(0));
    assert_eq!(f, before, "0 life: nothing applied");

    let mut f = Fake::new();
    assert_paid(&mut f, &pay_life(20));
    assert_eq!(f.life_of(P1), 0);

    let mut f = Fake::new();
    assert_unpayable(&mut f, &pay_life(21));

    let mut f = Fake::new();
    f.cannot_lose_life.insert(P1);
    assert_unpayable(&mut f, &pay_life(1));
    let before = f.clone();
    assert_paid(&mut f, &pay_life(0));
    assert_eq!(
        f, before,
        "0 life is payable even when the player can't lose life"
    );
}

/// REQ-DSL-007: PAY_ENERGY pays and fails (CR 107.14, 118.3).
#[test]
fn req_dsl_007_pay_energy() {
    // CR 107.14, CR 118.3
    let mut f = Fake::new();
    f.energy.insert(P1, 3);
    assert_paid(&mut f, &pay_energy(2));
    assert_eq!(f.energy_of(P1), 1);
    assert_eq!(f.calls, vec![adjust_call(CostResource::Energy, -2)]);

    let mut f = Fake::new();
    f.energy.insert(P1, 3);
    assert_paid(&mut f, &pay_energy(3));
    assert_eq!(f.energy_of(P1), 0, "exactly the energy owned");

    let mut f = Fake::new();
    f.energy.insert(P1, 3);
    assert_unpayable(&mut f, &pay_energy(4));

    let mut f = Fake::new();
    let before = f.clone();
    assert_paid(&mut f, &pay_energy(0));
    assert_eq!(f, before, "0 energy: nothing applied (CR 118.5)");
}

/// REQ-DSL-007: TAP_SOURCE taps the source; already tapped is unpayable (CR 107.5, 701.26a).
#[test]
fn req_dsl_007_tap_source() {
    // CR 107.5 "A permanent that's already tapped can't be tapped again to pay the cost.",
    // CR 701.26a
    let mut f = Fake::new();
    assert_paid(&mut f, &CostAST::TapSource);
    assert!(f.obj(SOURCE).tapped);
    assert_eq!(f.calls, vec![apply_call(&CostAction::Tap, &[SOURCE])]);
    assert_unpayable(&mut f, &CostAST::TapSource);
}

/// REQ-DSL-007: UNTAP_SOURCE untaps the source; already untapped is unpayable (CR 107.6,
/// 701.26b).
#[test]
fn req_dsl_007_untap_source() {
    // CR 107.6, CR 701.26b
    let mut f = Fake::new();
    assert_unpayable(&mut f, &CostAST::UntapSource);
    f.objects.get_mut(&SOURCE).unwrap().tapped = true;
    assert_paid(&mut f, &CostAST::UntapSource);
    assert!(!f.obj(SOURCE).tapped);
    assert_eq!(f.calls, vec![apply_call(&CostAction::Untap, &[SOURCE])]);
}

/// REQ-DSL-007: TAP_OBJECTS taps the lowest eligible ids; too few is unpayable; 0 does nothing
/// (CR 701.26a, 118.3, 118.5).
#[test]
fn req_dsl_007_tap_objects() {
    // CR 701.26a, CR 118.3, CR 118.5
    let base = || {
        let mut f = Fake::new()
            .with_objs(&[5, 3, 4, 6], Zone::Battlefield)
            .with_selector(0, &[6, 5, 4, 3]);
        f.objects.get_mut(&6).unwrap().tapped = true; // not eligible
        f
    };
    let mut f = base();
    assert_paid(&mut f, &tap_objects(0, 2));
    assert!(f.obj(3).tapped && f.obj(4).tapped && !f.obj(5).tapped);
    assert_eq!(f.calls, vec![apply_call(&CostAction::Tap, &[3, 4])]);

    let mut f = base();
    assert_unpayable(&mut f, &tap_objects(0, 4));

    let mut f = base();
    let before = f.clone();
    assert_paid(&mut f, &tap_objects(0, 0));
    assert_eq!(f, before);
}

/// REQ-DSL-007: SACRIFICE moves the lowest eligible permanents to the graveyard; too few is
/// unpayable; only permanents the player controls (CR 701.21a).
#[test]
fn req_dsl_007_sacrifice() {
    // CR 701.21a "A player can't sacrifice something that isn't a permanent, or something
    // that's a permanent they don't control."
    let base = || {
        Fake::new()
            .with_objs(&[3, 4], Zone::Battlefield)
            .with_obj(2, Obj::new(P2, Zone::Battlefield))
            .with_selector(1, &[2, 3, 4])
    };
    let mut f = base();
    assert_paid(&mut f, &sacrifice(1, 1));
    assert_eq!(f.zone(3), Zone::Graveyard);
    assert_eq!(f.zone(4), Zone::Battlefield);
    assert_eq!(f.zone(2), Zone::Battlefield, "not P1's to sacrifice");
    assert_eq!(f.calls, vec![apply_call(&CostAction::Sacrifice, &[3])]);

    let mut f = base();
    assert_unpayable(&mut f, &sacrifice(1, 3));
}

/// REQ-DSL-007: non-random DISCARD picks the lowest ids and does not touch the PRNG
/// (CR 701.9a, 701.9b).
#[test]
fn req_dsl_007_discard_chosen() {
    // CR 701.9a, CR 701.9b
    for random in [None, Some(false)] {
        let mut f = Fake::new()
            .with_objs(&[22, 20, 21], Zone::Hand)
            .with_selector(2, &[20, 21, 22]);
        let rng = (f.rng, f.rng_draws);
        assert_paid(&mut f, &discard(2, 2, random));
        assert_eq!(f.zone(20), Zone::Graveyard);
        assert_eq!(f.zone(21), Zone::Graveyard);
        assert_eq!(f.zone(22), Zone::Hand);
        assert_eq!((f.rng, f.rng_draws), rng, "no randomness");
        assert_eq!(
            f.calls,
            vec![apply_call(
                &CostAction::Discard { random: false },
                &[20, 21]
            )]
        );

        let mut f = Fake::new()
            .with_objs(&[20, 21, 22], Zone::Hand)
            .with_selector(2, &[20, 21, 22]);
        assert_unpayable(&mut f, &discard(2, 4, random));
    }
}

/// REQ-DSL-007: random DISCARD uses `choose_random` (the PRNG advances) and discards exactly
/// what it chose; too few cards is unpayable with the PRNG unchanged (CR 701.9b, 601.2h).
#[test]
fn req_dsl_007_discard_random() {
    // CR 701.9b "Some effects, however, require a random discard"
    let base = || {
        Fake::new()
            .with_objs(&[20, 21, 22, 23], Zone::Hand)
            .with_selector(2, &[20, 21, 22, 23])
    };
    let mut f = base();
    let before = f.clone();
    assert_paid(&mut f, &discard(2, 2, Some(true)));
    assert_ne!(f.rng, before.rng, "the PRNG advanced");
    assert_eq!(f.rng_draws, 2);
    let gone: Vec<u64> = [20u64, 21, 22, 23]
        .into_iter()
        .filter(|id| f.zone(*id) == Zone::Graveyard)
        .collect();
    assert_eq!(gone.len(), 2);
    assert_eq!(
        f.calls,
        vec![
            format!("random:{gone:?}"),
            apply_call(&CostAction::Discard { random: true }, &gone)
        ]
    );
    // Same seed, same choice (R3).
    let mut g = base();
    assert_paid(&mut g, &discard(2, 2, Some(true)));
    assert_eq!(g, f);

    let mut f = base();
    assert_unpayable(&mut f, &discard(2, 5, Some(true)));
}

/// REQ-DSL-007: EXILE_FROM_ZONE with a count exiles the lowest ids; library_touching iff the
/// zone is the library; too few is unpayable (CR 701.13a, 118.3, 734.1).
#[test]
fn req_dsl_007_exile_from_zone_count() {
    // CR 701.13a, CR 118.3, CR 734.1
    for zone in [Zone::Graveyard, Zone::Library, Zone::Hand] {
        let base = || {
            Fake::new()
                .with_objs(&[32, 30, 31], zone)
                .with_selector(3, &[30, 31, 32])
        };
        let mut f = base();
        let m = assert_paid(&mut f, &exile_count(zone, 3, 2));
        assert_eq!(m.library_touching, zone == Zone::Library, "{zone:?}");
        assert_eq!(f.zone(30), Zone::Exile);
        assert_eq!(f.zone(31), Zone::Exile);
        assert_eq!(f.zone(32), zone);
        assert_eq!(
            f.calls,
            vec![apply_call(&CostAction::Exile { zone }, &[30, 31])]
        );

        let mut f = base();
        assert_paid(&mut f, &exile_count(zone, 3, 3));

        let mut f = base();
        assert_unpayable(&mut f, &exile_count(zone, 3, 4));
    }
}

/// REQ-DSL-007: EXILE_FROM_ZONE with minTotalMV: the lowest ids until the total reaches N;
/// exactly N is payable, a whole zone summing to N-1 is not (CR 701.13a, 118.3).
#[test]
fn req_dsl_007_exile_from_zone_min_total_mv() {
    // CR 701.13a, CR 118.3
    let base = || {
        Fake::new()
            .with_obj(30, card(Zone::Graveyard, 1))
            .with_obj(31, card(Zone::Graveyard, 2))
            .with_obj(32, card(Zone::Graveyard, 3))
            .with_selector(3, &[30, 31, 32])
    };
    let mut f = base();
    assert_paid(&mut f, &exile_mv(Zone::Graveyard, 3, 3));
    assert_eq!(
        f.calls,
        vec![apply_call(
            &CostAction::Exile {
                zone: Zone::Graveyard
            },
            &[30, 31]
        )]
    );
    assert_eq!(f.zone(32), Zone::Graveyard);

    let mut f = base();
    assert_paid(&mut f, &exile_mv(Zone::Graveyard, 3, 6));
    assert!([30, 31, 32].iter().all(|id| f.zone(*id) == Zone::Exile));

    let mut f = base();
    assert_unpayable(&mut f, &exile_mv(Zone::Graveyard, 3, 7));

    let mut f = base();
    assert_paid(&mut f, &exile_mv(Zone::Graveyard, 3, 1));
    assert_eq!(f.zone(30), Zone::Exile);
    assert_eq!(f.zone(31), Zone::Graveyard);
}

/// REQ-DSL-007: REMOVE_COUNTERS removes from ONE object (the lowest eligible); not enough
/// counters is unpayable (CR 122.1, 118.3).
#[test]
fn req_dsl_007_remove_counters() {
    // CR 122.1, CR 118.3
    let base = || {
        Fake::new()
            .with_obj(3, with_counters(card(Zone::Battlefield, 0), COUNTER_A, 3))
            .with_obj(4, with_counters(card(Zone::Battlefield, 0), COUNTER_A, 2))
            .with_obj(2, with_counters(card(Zone::Battlefield, 0), COUNTER_A, 1))
            .with_selector(4, &[2, 3, 4])
    };
    let mut f = base();
    assert_paid(&mut f, &remove_counters(4, 2));
    assert_eq!(f.obj(3).counters[COUNTER_A], 1);
    assert_eq!(f.obj(4).counters[COUNTER_A], 2);
    assert_eq!(f.obj(2).counters[COUNTER_A], 1);
    assert_eq!(
        f.calls,
        vec![apply_call(
            &CostAction::RemoveCounters {
                kind: COUNTER_A.to_owned(),
                amount: 2
            },
            &[3]
        )]
    );

    let mut f = base();
    assert_unpayable(&mut f, &remove_counters(4, 4));

    let mut f = base();
    let before = f.clone();
    assert_paid(&mut f, &remove_counters(4, 0));
    assert_eq!(f, before);
}

/// REQ-DSL-007: PUT_COUNTERS puts counters on ONE object; nothing eligible is unpayable
/// (CR 122.1, 118.3).
#[test]
fn req_dsl_007_put_counters() {
    // CR 122.1, CR 118.3
    let mut f = Fake::new()
        .with_objs(&[4, 3], Zone::Battlefield)
        .with_selector(4, &[3, 4]);
    assert_paid(&mut f, &put_counters(4, 2));
    assert_eq!(f.obj(3).counters[COUNTER_A], 2);
    assert!(!f.obj(4).counters.contains_key(COUNTER_A));
    assert_eq!(
        f.calls,
        vec![apply_call(
            &CostAction::PutCounters {
                kind: COUNTER_A.to_owned(),
                amount: 2
            },
            &[3]
        )]
    );

    let mut f = Fake::new()
        .with_objs(&[3], Zone::Graveyard)
        .with_selector(4, &[3]);
    assert_unpayable(&mut f, &put_counters(4, 2));
}

/// REQ-DSL-007: RETURN_TO_HAND returns ONE object (the lowest); nothing eligible is unpayable
/// (CR 400.3, 118.3).
#[test]
fn req_dsl_007_return_to_hand() {
    // CR 400.3, CR 118.3
    let mut f = Fake::new()
        .with_objs(&[4, 3], Zone::Battlefield)
        .with_selector(5, &[3, 4]);
    assert_paid(&mut f, &CostAST::ReturnToHand { selector: sel(5) });
    assert_eq!(f.zone(3), Zone::Hand);
    assert_eq!(f.zone(4), Zone::Battlefield);
    assert_eq!(f.calls, vec![apply_call(&CostAction::ReturnToHand, &[3])]);

    let mut f = Fake::new().with_selector(5, &[]);
    assert_unpayable(&mut f, &CostAST::ReturnToHand { selector: sel(5) });
}

/// REQ-DSL-007: REVEAL reveals ONE card, which stays in its zone; nothing eligible is
/// unpayable (CR 701.20a, 701.20b).
#[test]
fn req_dsl_007_reveal() {
    // CR 701.20a, CR 701.20b "Revealing a card doesn't cause it to leave the zone it's in."
    let mut f = Fake::new()
        .with_objs(&[21, 20], Zone::Hand)
        .with_selector(6, &[20, 21]);
    assert_paid(&mut f, &CostAST::Reveal { selector: sel(6) });
    assert!(f.obj(20).revealed);
    assert!(!f.obj(21).revealed);
    assert_eq!(f.zone(20), Zone::Hand);
    assert_eq!(f.calls, vec![apply_call(&CostAction::Reveal, &[20])]);

    let mut f = Fake::new().with_selector(6, &[20]);
    assert_unpayable(&mut f, &CostAST::Reveal { selector: sel(6) });
}

/// REQ-DSL-007: COLLECT_EVIDENCE exiles the lowest graveyard ids until the total mana value
/// reaches N; N == 0 does nothing; exactly the whole graveyard's total is payable, one more is
/// not (CR 701.59a, 701.59b).
#[test]
fn req_dsl_007_collect_evidence() {
    // CR 701.59a, CR 701.59b
    let base = || {
        Fake::new()
            .with_obj(31, card(Zone::Graveyard, 2))
            .with_obj(30, card(Zone::Graveyard, 1))
            .with_obj(32, card(Zone::Graveyard, 3))
            .with_obj(
                33,
                Obj {
                    mana_value: 9,
                    ..Obj::new(P2, Zone::Graveyard)
                },
            )
    };
    let gy = CostAction::Exile {
        zone: Zone::Graveyard,
    };
    let mut f = base();
    assert_paid(&mut f, &evidence(3));
    assert_eq!(f.calls, vec![apply_call(&gy, &[30, 31])]);
    assert_eq!(f.zone(32), Zone::Graveyard);
    assert_eq!(f.zone(33), Zone::Graveyard, "not P1's graveyard");

    let mut f = base();
    assert_paid(&mut f, &evidence(6));
    assert_eq!(f.calls, vec![apply_call(&gy, &[30, 31, 32])]);

    let mut f = base();
    assert_unpayable(&mut f, &evidence(7));

    let mut f = base();
    let before = f.clone();
    assert_paid(&mut f, &evidence(0));
    assert_eq!(f, before, "N == 0: nothing applied");
}

/// REQ-DSL-007: FORAGE: three graveyard cards, else a Food, else unpayable (CR 701.61a).
#[test]
fn req_dsl_007_forage() {
    // CR 701.61a "Exile three cards from your graveyard or sacrifice a Food."
    let gy = CostAction::Exile {
        zone: Zone::Graveyard,
    };
    let food = |_id: u64| Obj {
        food: true,
        ..Obj::new(P1, Zone::Battlefield)
    };
    // Graveyard path: the three lowest of four.
    let mut f = Fake::new().with_objs(&[33, 31, 30, 32], Zone::Graveyard);
    assert_paid(&mut f, &CostAST::Forage);
    assert_eq!(f.calls, vec![apply_call(&gy, &[30, 31, 32])]);
    assert_eq!(f.zone(33), Zone::Graveyard);

    // Exactly 3 graveyard cards and a Food: the graveyard path.
    let mut f = Fake::new()
        .with_objs(&[30, 31, 32], Zone::Graveyard)
        .with_obj(41, food(41));
    assert_paid(&mut f, &CostAST::Forage);
    assert_eq!(f.calls, vec![apply_call(&gy, &[30, 31, 32])]);
    assert_eq!(f.zone(41), Zone::Battlefield);

    // Exactly 2 graveyard cards and two Foods: sacrifice the lowest Food.
    let mut f = Fake::new()
        .with_objs(&[30, 31], Zone::Graveyard)
        .with_obj(42, food(42))
        .with_obj(41, food(41));
    assert_paid(&mut f, &CostAST::Forage);
    assert_eq!(f.calls, vec![apply_call(&CostAction::Sacrifice, &[41])]);
    assert_eq!(f.zone(41), Zone::Graveyard);
    assert_eq!(f.zone(30), Zone::Graveyard);
    assert_eq!(f.zone(42), Zone::Battlefield);

    // Neither.
    let mut f = Fake::new().with_objs(&[30, 31], Zone::Graveyard);
    assert_unpayable(&mut f, &CostAST::Forage);
}

fn tapper() -> Obj {
    Obj {
        tapper: true,
        ..Obj::new(P1, Zone::Battlefield)
    }
}

/// REQ-DSL-007: WATERBEND: the pool pays first; generic left over is paid by tapping the lowest
/// tappers; colored mana is never paid by tapping; too few tappers is unpayable
/// (CR 701.67a, 701.67b).
#[test]
fn req_dsl_007_waterbend() {
    // CR 701.67a "For each generic mana in that cost, you may tap an untapped artifact or
    // creature you control rather than pay that mana.", CR 701.67b
    let tappers = || {
        Fake::new()
            .with_obj(42, tapper())
            .with_obj(40, tapper())
            .with_obj(41, tapper())
    };
    // Pool only.
    let mut f = tappers().with_units(&[unit(ManaType::Red, 1), unit(ManaType::Green, 2)]);
    assert_paid(&mut f, &waterbend("{2}"));
    assert!(f.pool_units().is_empty());
    assert!(
        ![40, 41, 42].iter().any(|id| f.obj(*id).tapped),
        "pool first"
    );

    // Pool + tappers.
    let mut f = tappers().with_units(&[unit(ManaType::Red, 1)]);
    assert_paid(&mut f, &waterbend("{3}"));
    assert!(f.pool_units().is_empty());
    assert!(f.obj(40).tapped && f.obj(41).tapped && !f.obj(42).tapped);
    assert_eq!(f.calls, vec![apply_call(&CostAction::Tap, &[40, 41])]);

    // Colored part paid from the pool, generic by tapping.
    let mut f = tappers().with_units(&[unit(ManaType::Blue, 1)]);
    assert_paid(&mut f, &waterbend("{1}{U}"));
    assert!(f.pool_units().is_empty());
    assert!(f.obj(40).tapped && !f.obj(41).tapped);

    // Colored units short: never tapped for.
    let mut f = tappers();
    assert_unpayable(&mut f, &waterbend("{1}{U}"));
    let mut f = tappers().with_units(&[unit(ManaType::Red, 1)]);
    assert_unpayable(&mut f, &waterbend("{U}"));

    // Tappers short.
    let mut f = Fake::new().with_obj(40, tapper()).with_obj(41, tapper());
    assert_unpayable(&mut f, &waterbend("{3}"));
    // A tapped tapper does not count.
    let mut f = tappers();
    f.objects.get_mut(&40).unwrap().tapped = true;
    assert_paid(&mut f, &waterbend("{2}"));
    assert!(f.obj(41).tapped && f.obj(42).tapped);
}

/// REQ-DSL-007: LOYALTY +d puts counters; -d needs at least d counters (CR 606.4, 606.6).
#[test]
fn req_dsl_007_loyalty() {
    // CR 606.4, CR 606.6 "can't be activated unless the permanent has at least that many
    // loyalty counters on it"
    let mut f = Fake::new().with_loyalty(1);
    assert_paid(&mut f, &loyalty(2));
    assert_eq!(f.loyalty(), 3);
    assert_eq!(f.calls, vec![adjust_call(CostResource::Loyalty, 2)]);

    let mut f = Fake::new().with_loyalty(2);
    assert_paid(&mut f, &loyalty(-2));
    assert_eq!(f.loyalty(), 0, "exactly d counters");
    assert_eq!(f.calls, vec![adjust_call(CostResource::Loyalty, -2)]);

    let mut f = Fake::new().with_loyalty(1);
    assert_unpayable(&mut f, &loyalty(-2));

    let mut f = Fake::new().with_loyalty(4);
    assert_paid(&mut f, &loyalty(0));
    assert_eq!(f.loyalty(), 4);
}

/// REQ-DSL-007: COMPOSITE pays every part; a later failing part undoes the earlier ones
/// (CR 601.2h "Partial payments are not allowed.", 118.3).
#[test]
fn req_dsl_007_composite_atomic() {
    // CR 601.2h, CR 118.3
    let mut f = Fake::new();
    f.energy.insert(P1, 2);
    assert_paid(
        &mut f,
        &composite(vec![CostAST::TapSource, pay_life(2), pay_energy(2)]),
    );
    assert!(f.obj(SOURCE).tapped);
    assert_eq!(f.life_of(P1), 18);
    assert_eq!(f.energy_of(P1), 0);

    let mut f = Fake::new()
        .with_objs(&[3], Zone::Battlefield)
        .with_selector(1, &[3]);
    f.energy.insert(P1, 2);
    assert_unpayable(
        &mut f,
        &composite(vec![
            CostAST::TapSource,
            pay_life(2),
            sacrifice(1, 1),
            pay_energy(3),
        ]),
    );
    assert!(!f.obj(SOURCE).tapped);
    assert_eq!(f.zone(3), Zone::Battlefield);

    // A host error in the middle also undoes everything.
    let mut f = Fake::new();
    f.fail_adjust = true;
    assert_unpayable(&mut f, &composite(vec![CostAST::TapSource, pay_life(1)]));
}

/// REQ-DSL-007: TAP_SOURCE and SACRIFICE of the source in one COMPOSITE are payable in either
/// listed order (CR 601.2h "in any order"): the source is tapped before it is sacrificed.
#[test]
fn req_dsl_007_composite_tap_then_sacrifice_self() {
    // CR 601.2h, CR 107.5, CR 701.21a
    for parts in [
        vec![CostAST::TapSource, sacrifice(0, 1)],
        vec![sacrifice(0, 1), CostAST::TapSource],
    ] {
        let mut f = Fake::new().with_selector(0, &[SOURCE]);
        assert_paid(&mut f, &composite(parts));
        assert_eq!(f.zone(SOURCE), Zone::Graveyard);
        assert_eq!(
            f.calls,
            vec![
                apply_call(&CostAction::Tap, &[SOURCE]),
                apply_call(&CostAction::Sacrifice, &[SOURCE])
            ]
        );
    }
}

/// REQ-DSL-007: COMPOSITE pays group 1 before group 2 whatever the list order, and a group-2
/// part sees the group-1 effects; library_touching is the OR of the parts (CR 601.2h, 701.9b).
#[test]
fn req_dsl_007_composite_group_order() {
    // CR 601.2h "First, they pay all costs that don't involve random elements or moving objects
    // from the library to a public zone, in any order. Then they pay all remaining costs"
    let lib = exile_count(Zone::Library, 3, 1);
    for parts in [
        vec![lib.clone(), CostAST::TapSource],
        vec![CostAST::TapSource, lib.clone()],
    ] {
        let mut f = Fake::new()
            .with_objs(&[60], Zone::Library)
            .with_selector(3, &[60]);
        let m = assert_paid(&mut f, &composite(parts));
        assert!(m.library_touching, "OR of the parts");
        assert_eq!(
            f.calls,
            vec![
                apply_call(&CostAction::Tap, &[SOURCE]),
                apply_call(
                    &CostAction::Exile {
                        zone: Zone::Library
                    },
                    &[60]
                )
            ]
        );
    }
    // Random discard (group 2) after a chosen discard (group 1), both list orders: the chosen
    // discard takes 20, the random one can then only take 21.
    let random = discard(2, 1, Some(true));
    let chosen = discard(2, 1, None);
    for parts in [
        vec![random.clone(), chosen.clone()],
        vec![chosen.clone(), random.clone()],
    ] {
        let mut f = Fake::new()
            .with_objs(&[20, 21], Zone::Hand)
            .with_selector(2, &[20, 21]);
        let m = assert_paid(&mut f, &composite(parts));
        assert!(!m.library_touching);
        assert_eq!(f.zone(20), Zone::Graveyard);
        assert_eq!(f.zone(21), Zone::Graveyard);
        assert_eq!(
            f.calls.first(),
            Some(&apply_call(&CostAction::Discard { random: false }, &[20]))
        );
    }
}

/// REQ-DSL-007: COMPOSITE merges its LOYALTY parts into one net change, in both orders
/// (CR 606.5, 606.6).
#[test]
fn req_dsl_007_composite_loyalty_merge() {
    // CR 606.5 "those costs are combined into a single cost", CR 606.6
    for parts in [vec![loyalty(1), loyalty(-2)], vec![loyalty(-2), loyalty(1)]] {
        let mut f = Fake::new().with_loyalty(1);
        assert_paid(&mut f, &composite(parts.clone()));
        assert_eq!(f.loyalty(), 0, "{parts:?}");

        let mut f = Fake::new().with_loyalty(0);
        assert_unpayable(&mut f, &composite(parts));
    }
    // +3 and -1 net +2 with no counters.
    let mut f = Fake::new().with_loyalty(0);
    assert_paid(&mut f, &composite(vec![loyalty(-1), loyalty(3)]));
    assert_eq!(f.loyalty(), 2);
}

/// REQ-DSL-007: a host `apply` error makes every object node unpayable with the state
/// unchanged (S3).
#[test]
fn req_dsl_007_host_error_is_unpayable() {
    // CR 118.3
    let base = || {
        let mut f = Fake::new()
            .with_objs(&[3, 4], Zone::Battlefield)
            .with_objs(&[20, 21], Zone::Hand)
            .with_obj(30, card(Zone::Graveyard, 3))
            .with_objs(&[31, 32], Zone::Graveyard)
            .with_selector(0, &[3, 4])
            .with_selector(2, &[20, 21])
            .with_selector(3, &[30, 31, 32])
            .with_selector(6, &[20])
            .with_loyalty(3);
        f.fail_apply = true;
        f
    };
    for node in [
        CostAST::TapSource,
        tap_objects(0, 1),
        sacrifice(0, 1),
        discard(2, 1, None),
        discard(2, 1, Some(true)),
        exile_count(Zone::Graveyard, 3, 1),
        put_counters(0, 1),
        CostAST::ReturnToHand { selector: sel(0) },
        CostAST::Reveal { selector: sel(6) },
        evidence(2),
        CostAST::Forage,
        waterbend("{1}"),
    ] {
        let mut f = base().with_obj(40, tapper());
        assert_unpayable(&mut f, &node);
    }
    let mut f = base();
    f.fail_apply = false;
    f.fail_adjust = true;
    f.energy.insert(P1, 5);
    for node in [pay_life(1), pay_energy(1), loyalty(1), loyalty(-1)] {
        assert_unpayable(&mut f, &node);
    }
}

/// REQ-DSL-007: amounts that are None (unevaluable), negative, zero or huge never panic; None
/// and negative are unpayable for every amount node except a LOYALTY delta, whose negative value
/// is a cost (R12; CR 118.3, 606.4).
#[test]
fn req_dsl_007_untrusted_amounts() {
    // CR 118.3, CR 606.4, CR 606.6
    let base = || {
        let mut f = Fake::new()
            .with_objs(&[3, 4], Zone::Battlefield)
            .with_objs(&[20, 21], Zone::Hand)
            .with_objs(&[30, 31], Zone::Graveyard)
            .with_selector(0, &[3, 4])
            .with_selector(2, &[20, 21])
            .with_selector(3, &[30, 31])
            .with_loyalty(3);
        f.energy.insert(P1, 5);
        f
    };
    type Make = fn(i64) -> CostAST;
    type MakeNone = Box<dyn Fn() -> CostAST>;
    let makers: Vec<(&str, Make, MakeNone)> = vec![
        (
            "PAY_LIFE",
            pay_life,
            Box::new(|| CostAST::PayLife {
                amount: unevaluable(),
            }),
        ),
        (
            "PAY_ENERGY",
            pay_energy,
            Box::new(|| CostAST::PayEnergy {
                amount: unevaluable(),
            }),
        ),
        (
            "TAP_OBJECTS",
            |n| tap_objects(0, n),
            Box::new(|| CostAST::TapObjects {
                selector: sel(0),
                count: unevaluable(),
            }),
        ),
        (
            "SACRIFICE",
            |n| sacrifice(0, n),
            Box::new(|| CostAST::Sacrifice {
                selector: sel(0),
                count: unevaluable(),
            }),
        ),
        (
            "DISCARD",
            |n| discard(2, n, None),
            Box::new(|| CostAST::Discard {
                selector: sel(2),
                count: unevaluable(),
                random: None,
            }),
        ),
        (
            "DISCARD_RANDOM",
            |n| discard(2, n, Some(true)),
            Box::new(|| CostAST::Discard {
                selector: sel(2),
                count: unevaluable(),
                random: Some(true),
            }),
        ),
        (
            "EXILE_COUNT",
            |n| exile_count(Zone::Graveyard, 3, n),
            Box::new(|| CostAST::ExileFromZone {
                zone: Zone::Graveyard,
                selector: sel(3),
                count: Some(unevaluable()),
                min_total_mv: None,
            }),
        ),
        (
            "EXILE_MV",
            |n| exile_mv(Zone::Graveyard, 3, n),
            Box::new(|| CostAST::ExileFromZone {
                zone: Zone::Graveyard,
                selector: sel(3),
                count: None,
                min_total_mv: Some(unevaluable()),
            }),
        ),
        (
            "REMOVE_COUNTERS",
            |n| remove_counters(0, n),
            Box::new(|| CostAST::RemoveCounters {
                from: sel(0),
                kind: COUNTER_A.to_owned(),
                amount: unevaluable(),
            }),
        ),
        (
            "PUT_COUNTERS",
            |n| put_counters(0, n),
            Box::new(|| CostAST::PutCounters {
                on: sel(0),
                kind: COUNTER_A.to_owned(),
                amount: unevaluable(),
            }),
        ),
        (
            "COLLECT_EVIDENCE",
            evidence,
            Box::new(|| CostAST::CollectEvidence { n: unevaluable() }),
        ),
        (
            "LOYALTY",
            loyalty,
            Box::new(|| CostAST::Loyalty {
                delta: unevaluable(),
            }),
        ),
    ];
    for (name, make, none) in &makers {
        // None: unpayable.
        let mut f = base();
        assert_unpayable(&mut f, &none());
        // Branch on the node kind, not on the label (the label is for messages only).
        let kind = none();
        let is_loyalty = matches!(kind, CostAST::Loyalty { .. });
        let may_succeed_when_huge = is_loyalty || matches!(kind, CostAST::PutCounters { .. });
        // Negative: unpayable, except a LOYALTY delta (a cost of -d needs d counters).
        for n in [-1i64, -2, i64::MIN] {
            let mut f = base();
            if is_loyalty {
                let before = f.clone();
                let r = pay(&mut f, &make(n));
                if n == i64::MIN {
                    // CR 606.6: far more counters than the source has.
                    assert_eq!(r, Err(PayError::Unpayable));
                    assert_eq!(f, before);
                } else {
                    // 3 counters pay -1 and -2.
                    assert!(r.is_ok(), "LOYALTY {n}: {r:?}");
                    assert_eq!(i64::try_from(f.loyalty()).unwrap(), 3 + n);
                }
            } else {
                assert_unpayable(&mut f, &make(n));
            }
        }
        // Huge: never panics; an Err leaves the state unchanged.
        for n in [i64::MAX, i64::MAX - 1, 1 << 53] {
            let mut f = base();
            let before = f.clone();
            let r = pay(&mut f, &make(n));
            if r.is_err() {
                assert_eq!(f, before, "{name} {n}");
            }
            if !may_succeed_when_huge {
                assert_eq!(r, Err(PayError::Unpayable), "{name} {n}");
            }
        }
    }
}

/// REQ-DSL-007: hand-built malformed nodes (EXILE_FROM_ZONE with both or neither of count and
/// minTotalMV, an empty COMPOSITE) never panic, and an Err leaves the state unchanged (R12).
#[test]
fn req_dsl_007_malformed_nodes_do_not_panic() {
    // CR 118.3
    for node in [
        CostAST::ExileFromZone {
            zone: Zone::Graveyard,
            selector: sel(3),
            count: None,
            min_total_mv: None,
        },
        CostAST::ExileFromZone {
            zone: Zone::Graveyard,
            selector: sel(3),
            count: Some(lit(1)),
            min_total_mv: Some(lit(1)),
        },
        composite(Vec::new()),
        composite(vec![composite(vec![CostAST::PayMana {
            mana: mana("{1}"),
        }])]),
    ] {
        let mut f = Fake::new()
            .with_objs(&[30, 31], Zone::Graveyard)
            .with_selector(3, &[30, 31]);
        let before = f.clone();
        if pay(&mut f, &node).is_err() {
            assert_eq!(f, before, "{node:?}");
        }
    }
}

// =============================================================================================
// 4. cost_node_is_late (S3, CR 601.2h)
// =============================================================================================

/// REQ-DSL-007: the group-2 truth table: random discard and exile from the library are late;
/// COMPOSITE is late iff a part is; every other node is not (CR 601.2h, 701.9b).
#[test]
fn req_dsl_007_cost_node_is_late_table() {
    // CR 601.2h, CR 701.9b
    let early = [
        CostAST::PayMana { mana: mana("{1}") },
        pay_life(1),
        CostAST::TapSource,
        CostAST::UntapSource,
        tap_objects(0, 1),
        sacrifice(0, 1),
        discard(0, 1, None),
        discard(0, 1, Some(false)),
        exile_count(Zone::Graveyard, 0, 1),
        exile_count(Zone::Hand, 0, 1),
        exile_count(Zone::Battlefield, 0, 1),
        exile_mv(Zone::Graveyard, 0, 1),
        remove_counters(0, 1),
        put_counters(0, 1),
        CostAST::ReturnToHand { selector: sel(0) },
        CostAST::Reveal { selector: sel(0) },
        pay_energy(1),
        evidence(1),
        CostAST::Forage,
        waterbend("{1}"),
        loyalty(-1),
        composite(vec![CostAST::TapSource, pay_life(1)]),
    ];
    for n in &early {
        assert!(!cost_node_is_late(n), "{n:?} is group 1");
    }
    let late = [
        discard(0, 1, Some(true)),
        exile_count(Zone::Library, 0, 1),
        exile_mv(Zone::Library, 0, 1),
        composite(vec![CostAST::TapSource, discard(0, 1, Some(true))]),
        composite(vec![composite(vec![exile_count(Zone::Library, 0, 1)])]),
    ];
    for n in &late {
        assert!(cost_node_is_late(n), "{n:?} is group 2");
    }
}

// =============================================================================================
// 5. activate end to end (S2, S4)
// =============================================================================================

/// REQ-CAST-001: a successful activation: the ability is on the stack, the cost is paid, the
/// history is recorded, `record_activation` is called once after the commit (CR 602.2a, 602.2b,
/// 601.2h, 601.2i).
#[test]
fn req_cast_001_activate_success() {
    // CR 602.2a, CR 602.2b, CR 601.2h, CR 601.2i
    let base = Fake::new().with_free_cost(vec![CostAST::TapSource]);
    let (f, o) = run(base.clone(), &[]);
    assert_eq!(activated(&o), FIRST_STACK_ID);
    let ActivateOutcome::Activated {
        spent,
        riders_fired,
        ..
    } = outcome(&o)
    else {
        unreachable!()
    };
    assert!(spent.is_empty());
    assert!(riders_fired.is_empty());
    assert_eq!(
        f.stack,
        vec![oid(FIRST_STACK_ID)],
        "CR 602.2a: topmost object"
    );
    assert!(f.obj(SOURCE).tapped);
    assert_eq!(f.record_calls, 1);
    assert_eq!(f.uses_turn[&(SOURCE, ABILITY_ID.to_owned())], 1);
    assert_eq!(non_mana_costs_paid(&f, FIRST_STACK_ID), vec!["tap_source"]);
    assert_eq!(f.queued_triggers, vec![FIRST_STACK_ID], "CR 601.2i");
    assert_ne!(o.after, o.before);
}

/// REQ-CAST-001, REQ-DSL-007 (PAY_MANA payment): the activation's mana part is paid from the
/// pool after the PAY_MANA_AND_COSTS ask (CR 602.2b, 601.2g, 601.2h).
#[test]
fn req_cast_001_activate_mana_part_paid_from_pool() {
    // CR 602.2b "An activated ability's analog to a spell's mana cost ... is its activation
    // cost.", CR 601.2g, CR 601.2h
    let base = Fake::new()
        .with_mana_cost("{1}", vec![CostAST::TapSource])
        .with_units(&[unit(ManaType::Red, 1)]);
    let s = drive(base.clone(), &[]);
    assert!(s.pending().is_some(), "the mana-ability window is asked");
    let (f, o) = run(base, &[pay_plain()]);
    let ActivateOutcome::Activated { spent, .. } = outcome(&o) else {
        panic!("expected Activated, got {:?}", o.outcome)
    };
    assert_eq!(spent, &vec![unit(ManaType::Red, 1)]);
    assert!(f.pool_units().is_empty());
    assert!(f.obj(SOURCE).tapped);
    assert_eq!(f.record_calls, 1);
}

/// REQ-CAST-001: a refused activation leaves the state byte-identical (S2b; CR 602.2, 602.5).
#[test]
fn req_cast_001_activate_refused_untouched() {
    // CR 602.2, CR 602.5
    let base = Fake::new()
        .with_free_cost(vec![CostAST::TapSource])
        .with_facts(facts_with(|f| f.controller = P2));
    let (f, o) = run(base.clone(), &[]);
    assert_eq!(
        outcome(&o),
        &ActivateOutcome::Refused {
            reason: ActivationRefusal::NotController
        }
    );
    assert_eq!(f, base);
    assert_eq!(o.after, o.before);
    assert_eq!(f.record_calls, 0);

    let sick = Fake::new()
        .with_free_cost(vec![CostAST::TapSource])
        .with_facts(facts_with(|f| {
            f.is_creature = true;
            f.requires_tap_symbol = true;
            f.controlled_since_turn = 5;
            f.controller_turn = 5;
        }));
    let (f, o) = run(sick.clone(), &[]);
    assert_eq!(
        outcome(&o),
        &ActivateOutcome::Refused {
            reason: ActivationRefusal::SummoningSick
        }
    );
    assert_eq!(f, sick);
}

/// REQ-CAST-001: an ACTIVATE prohibition on the source: NotStarted, state untouched
/// (CR 602.5, 601.3).
#[test]
fn req_cast_001_activate_prohibited_not_started() {
    // CR 602.5 "A player can't begin to activate an ability that's prohibited from being
    // activated."
    let mut base = Fake::new().with_free_cost(vec![CostAST::TapSource]);
    base.rules = activate_prohibition(7, SOURCE);
    let (f, o) = run(base.clone(), &[]);
    assert_eq!(
        outcome(&o),
        &ActivateOutcome::NotStarted {
            reason: StopReason::Prohibited { by: eid(7) }
        }
    );
    assert_eq!(f, base);
    assert_eq!(o.after, o.before);
    assert_eq!(f.record_calls, 0);

    // A prohibition on another object does not apply.
    let mut other = Fake::new().with_free_cost(vec![CostAST::TapSource]);
    other.rules = activate_prohibition(7, SOURCE + 1);
    let (_, o) = run(other, &[]);
    assert_eq!(activated(&o), FIRST_STACK_ID);
}

/// REQ-CAST-001: an announce rollback (a required target slot with no candidate) is reported
/// as `Announce{step, reason}` with the exact pre-call state (CR 602.2b, 601.2c, 734.1, 734.2).
#[test]
fn req_cast_001_activate_announce_rollback() {
    // CR 602.2b, CR 601.2c, CR 734.1, CR 734.2
    let mut base = Fake::new().with_free_cost(vec![CostAST::TapSource]);
    base.target_slots = vec![TargetSlotSpec {
        distinct_groups: false,
        constraint: None,
        previous: None,
        groups: Vec::new(),
        min: 1,
        max: 1,
        candidates: Vec::new(),
    }];
    let (f, o) = run(base.clone(), &[]);
    let rb = rolled_back(&o);
    assert_eq!(
        rb.reason,
        ActivateStopReason::Announce {
            step: CastStep::Targets,
            reason: StopReason::MissingTarget { slot: 0 }
        }
    );
    assert_exact_rollback(&f, &o, &base);
}

/// REQ-CAST-001, REQ-DSL-007: an unpayable non-mana node rolls the whole activation back with
/// `UnpayableMana`: the paid {T} is undone, the ability leaves the stack (CR 601.2h, 734.1,
/// 734.2, 118.3).
#[test]
fn req_cast_001_activate_unpayable_node_rolls_back() {
    // CR 601.2h "Partial payments are not allowed.", CR 734.1, CR 734.2, CR 118.3
    let base = Fake::new().with_free_cost(vec![CostAST::TapSource, pay_life(99)]);
    let (f, o) = run(base.clone(), &[]);
    assert_eq!(rolled_back(&o).reason, ActivateStopReason::UnpayableMana);
    assert_exact_rollback(&f, &o, &base);
    assert!(!f.obj(SOURCE).tapped);
    assert!(f.stack.is_empty());

    // With a mana part too: the spent mana comes back.
    let base = Fake::new()
        .with_mana_cost("{1}", vec![CostAST::TapSource, pay_life(99)])
        .with_units(&[unit(ManaType::Red, 1)]);
    let (f, o) = run(base.clone(), &[pay_plain()]);
    assert_eq!(rolled_back(&o).reason, ActivateStopReason::UnpayableMana);
    assert_exact_rollback(&f, &o, &base);

    // Mana short.
    let base = Fake::new()
        .with_mana_cost("{2}", vec![])
        .with_units(&[unit(ManaType::Red, 1)]);
    let (f, o) = run(base.clone(), &[pay_plain()]);
    assert_eq!(rolled_back(&o).reason, ActivateStopReason::UnpayableMana);
    assert_exact_rollback(&f, &o, &base);
}

/// REQ-CAST-001: an unpayable mana part (no mana cost) rolls back with `UnpayableCost`
/// without asking (CR 118.6).
#[test]
fn req_cast_001_activate_unpayable_cost() {
    // CR 118.6 "attempting to pay an unpayable cost is an illegal action"
    let mut base = Fake::new();
    base.basis = CostBasis::from_mana_cost(None, None, &[], vec![CostAST::TapSource]).unwrap();
    let (f, o) = run(base.clone(), &[]);
    assert_eq!(rolled_back(&o).reason, ActivateStopReason::UnpayableCost);
    assert_exact_rollback(&f, &o, &base);
}

/// REQ-CAST-001: CANCEL_AND_ROLLBACK at the mana-ability window rolls back with `Cancelled`
/// (CR 734.1).
#[test]
fn req_cast_001_activate_cancelled() {
    // CR 734.1, CR 601.2g
    let base = Fake::new()
        .with_mana_cost("{1}", vec![CostAST::TapSource])
        .with_units(&[unit(ManaType::Red, 1)]);
    let (f, o) = run(base.clone(), &[ChoiceResponse::CancelAndRollback]);
    assert_eq!(rolled_back(&o).reason, ActivateStopReason::Cancelled);
    assert_exact_rollback(&f, &o, &base);
}

/// REQ-CAST-001: a `determine_total_cost` error rolls back with `CostCalculation`: an
/// additional cost with an unpayable mana part, and a reduction order naming an unknown effect
/// (CR 601.2f, 734.1).
#[test]
fn req_cast_001_activate_cost_calculation_error() {
    // CR 601.2f, CR 734.1
    let mut a = Fake::new().with_free_cost(vec![CostAST::TapSource]);
    a.additional = vec![CostBasis::from_mana_cost(None, None, &[], Vec::new()).unwrap()];
    let mut b = Fake::new().with_free_cost(vec![CostAST::TapSource]);
    b.reductions = vec![ReductionStep {
        id: eid(77),
        hybrid_halves: Vec::new(),
    }];
    for base in [a, b] {
        let (f, o) = run(base.clone(), &[]);
        assert_eq!(rolled_back(&o).reason, ActivateStopReason::CostCalculation);
        assert_exact_rollback(&f, &o, &base);
    }
}

fn loyalty_fake(counters: u64, other: Vec<CostAST>) -> Fake {
    Fake::new()
        .with_loyalty(counters)
        .with_free_cost(other)
        .with_facts(facts_with(|f| f.is_loyalty = true))
}

/// REQ-CAST-001: separate LOYALTY items of the locked cost behave as ONE combined cost, in both
/// orders: {+1} and {-2} with 1 counter is payable and ends with 0; with 0 counters it rolls
/// back with `LoyaltyUnpayable` and the counter is unchanged (S2g; CR 606.5, 606.6).
#[test]
fn req_cast_001_activate_loyalty_combined() {
    // CR 606.5 "those costs are combined into a single cost", CR 606.6
    for items in [vec![loyalty(1), loyalty(-2)], vec![loyalty(-2), loyalty(1)]] {
        let (f, o) = run(loyalty_fake(1, items.clone()), &[]);
        assert_eq!(activated(&o), FIRST_STACK_ID, "{items:?}");
        assert_eq!(f.loyalty(), 0);
        assert!(f.loyalty_used.contains(&SOURCE));

        let base = loyalty_fake(0, items.clone());
        let (f, o) = run(base.clone(), &[]);
        assert_eq!(rolled_back(&o).reason, ActivateStopReason::LoyaltyUnpayable);
        assert_exact_rollback(&f, &o, &base);
        assert_eq!(f.loyalty(), 0);
    }
}

/// REQ-CAST-001: the loyalty pre-check sums the deltas inside COMPOSITE items too, and a single
/// negative cost larger than the counters is `LoyaltyUnpayable` (S2e; CR 606.5, 606.6).
#[test]
fn req_cast_001_activate_loyalty_precheck() {
    // CR 606.5, CR 606.6
    let base = loyalty_fake(2, vec![loyalty(-3)]);
    let (f, o) = run(base.clone(), &[]);
    assert_eq!(rolled_back(&o).reason, ActivateStopReason::LoyaltyUnpayable);
    assert_exact_rollback(&f, &o, &base);

    for items in [
        vec![
            composite(vec![loyalty(-1), CostAST::TapSource]),
            loyalty(-1),
        ],
        vec![
            loyalty(-1),
            composite(vec![CostAST::TapSource, loyalty(-1)]),
        ],
    ] {
        let base = loyalty_fake(1, items.clone());
        let (f, o) = run(base.clone(), &[]);
        assert_eq!(rolled_back(&o).reason, ActivateStopReason::LoyaltyUnpayable);
        assert_exact_rollback(&f, &o, &base);

        let (f, o) = run(loyalty_fake(2, items), &[]);
        activated(&o);
        assert_eq!(f.loyalty(), 0);
        assert!(f.obj(SOURCE).tapped);
    }

    // Exactly enough counters for a single negative cost.
    let (f, o) = run(loyalty_fake(3, vec![loyalty(-3)]), &[]);
    activated(&o);
    assert_eq!(f.loyalty(), 0);
}

/// REQ-CAST-001: `record_activation` runs exactly once on success and never on any other
/// outcome; the second activation of a once-each-turn ability is refused (S4; CR 602.5b,
/// 601.2i).
#[test]
fn req_cast_001_activate_counts_at_commit() {
    // CR 602.5b, CR 601.2i, CR 602.1b
    let once = facts_with(|f| {
        f.limits = Some(ActivationLimit {
            group: None,
            per_turn: Some(1),
            per_game: None,
        });
    });
    // A rolled-back attempt does not count.
    let failing = Fake::new()
        .with_free_cost(vec![pay_life(99)])
        .with_facts(once.clone());
    let (f, o) = run(failing, &[]);
    rolled_back(&o);
    assert_eq!(f.record_calls, 0);
    assert!(f.uses_turn.is_empty());

    // The first activation counts, once.
    let mut f = f;
    f.basis = CostBasis::free(vec![pay_life(1)]);
    let (f, o) = run(f, &[]);
    activated(&o);
    assert_eq!(f.record_calls, 1);

    // The second one is refused, untouched.
    let (g, o) = run(f.clone(), &[]);
    assert_eq!(
        outcome(&o),
        &ActivateOutcome::Refused {
            reason: ActivationRefusal::LimitPerTurn
        }
    );
    assert_eq!(g, f);
    assert_eq!(g.record_calls, 1);
}

/// REQ-CAST-001: after a loyalty ability of a permanent was activated, a second loyalty
/// activation of it that turn is refused (S4; CR 606.3).
#[test]
fn req_cast_001_activate_loyalty_second_refused() {
    // CR 606.3
    let (f, o) = run(loyalty_fake(3, vec![loyalty(1)]), &[]);
    activated(&o);
    assert_eq!(f.loyalty(), 4);
    let (g, o) = run(f.clone(), &[]);
    assert_eq!(
        outcome(&o),
        &ActivateOutcome::Refused {
            reason: ActivationRefusal::LoyaltyAlreadyUsed
        }
    );
    assert_eq!(g, f);
}

/// REQ-CAST-001, REQ-DSL-007: a library-touching EXILE cost survives the rollback of the
/// activation as a durable step, while a normal cost ({T}) is reversed; the reported hash is
/// the restored state's (S2h; CR 734.1, 601.2h).
#[test]
fn req_cast_001_activate_library_exile_is_durable() {
    // CR 734.1, CR 601.2h
    let base = Fake::new()
        .with_objs(&[60], Zone::Library)
        .with_selector(3, &[60])
        .with_free_cost(vec![
            CostAST::TapSource,
            exile_count(Zone::Library, 3, 1),
            exile_count(Zone::Library, 3, 9),
        ]);
    let (f, o) = run(base.clone(), &[]);
    let rb = rolled_back(&o);
    assert_eq!(rb.reason, ActivateStopReason::UnpayableMana);
    assert_eq!(
        rb.state_hash, o.after,
        "the reported hash is the restored state's"
    );
    assert_eq!(f.state_hash(), o.after);
    assert_ne!(o.after, o.before, "the library move is carried over");
    assert_eq!(rb.priority_player, Some(P1));
    assert_eq!(o.priority_after, Some(P1));
    assert_eq!(f.zone(60), Zone::Exile, "durable (CR 734.1)");
    assert_eq!(f.library_moves, 1);
    assert!(!f.obj(SOURCE).tapped, "the {{T}} is reversed");
    assert!(f.stack.is_empty());
    assert_eq!(f.record_calls, 0);
    // Everything but the carried move equals the pre-call state.
    let mut expect = base;
    expect.objects.get_mut(&60).unwrap().zone = Zone::Exile;
    expect.library_moves = 1;
    assert_eq!(f, expect);
}

/// REQ-CAST-001, REQ-DSL-007: the history's costs_paid lists each non-mana node's lowercase
/// name in payment order: group 1 in list order, then group 2 (CR 601.2h, 601.2i).
#[test]
fn req_cast_001_activate_history_costs_paid_order() {
    // CR 601.2h, CR 601.2i
    for (items, want) in [
        (
            vec![
                exile_count(Zone::Library, 3, 1),
                CostAST::TapSource,
                pay_life(1),
            ],
            vec!["tap_source", "pay_life", "exile_from_zone"],
        ),
        (
            vec![
                pay_life(1),
                exile_count(Zone::Library, 3, 1),
                CostAST::TapSource,
            ],
            vec!["pay_life", "tap_source", "exile_from_zone"],
        ),
    ] {
        let base = Fake::new()
            .with_objs(&[60], Zone::Library)
            .with_selector(3, &[60])
            .with_free_cost(items);
        let (f, o) = run(base, &[]);
        let so = activated(&o);
        assert_eq!(non_mana_costs_paid(&f, so), want);
    }
}

/// REQ-CAST-001: a cost that sacrifices the ability's own source still activates: the stack
/// object is returned ({T} then sacrifice; CR 113.7a, 602.2a, 601.2h).
#[test]
fn req_cast_001_activate_sacrifice_own_source() {
    // CR 113.7a "Once activated or triggered, an ability exists on the stack independently of
    // its source.", CR 602.2a, CR 601.2h
    for items in [
        vec![sacrifice(0, 1)],
        vec![CostAST::TapSource, sacrifice(0, 1)],
        vec![composite(vec![CostAST::TapSource, sacrifice(0, 1)])],
    ] {
        let base = Fake::new()
            .with_selector(0, &[SOURCE])
            .with_free_cost(items.clone());
        let (f, o) = run(base, &[]);
        assert_eq!(activated(&o), FIRST_STACK_ID, "{items:?}");
        assert_eq!(f.zone(SOURCE), Zone::Graveyard);
        assert_eq!(f.stack, vec![oid(FIRST_STACK_ID)]);
        assert_eq!(f.record_calls, 1);
    }
    // Sacrifice, then {T}: impossible (S3), rolled back.
    let base = Fake::new()
        .with_selector(0, &[SOURCE])
        .with_free_cost(vec![sacrifice(0, 1), CostAST::TapSource]);
    let (f, o) = run(base.clone(), &[]);
    assert_eq!(rolled_back(&o).reason, ActivateStopReason::UnpayableMana);
    assert_exact_rollback(&f, &o, &base);
}

/// REQ-CAST-001: a spell request is a precondition error; nothing changes (S2a).
#[test]
fn req_cast_001_activate_spell_request_is_error() {
    // CR 602.2
    let base = Fake::new().with_free_cost(vec![CostAST::TapSource]);
    let req = CastRequest {
        kind: CastKind::Spell {
            face_index: 0,
            cast_mode: "test.cast_normal".to_owned(),
        },
        ..request()
    };
    let s = drive_req(base.clone(), req, &[]);
    let (f, o) = done(&s);
    assert!(o.outcome.is_err(), "{:?}", o.outcome);
    assert_eq!(*f, base);
    assert_eq!(o.after, o.before);
}

/// REQ-CAST-001: nothing changes while the activation waits for the PAY_MANA_AND_COSTS answer
/// (the session's visible state is the base state).
#[test]
fn req_cast_001_activate_pending_changes_nothing() {
    // CR 601.2g
    let base = Fake::new()
        .with_mana_cost("{1}", vec![CostAST::TapSource])
        .with_units(&[unit(ManaType::Red, 1)]);
    let s = drive(base.clone(), &[]);
    assert!(s.pending().is_some());
    assert_eq!(s.state_hash(), base.state_hash());
    assert_eq!(s.base(), &base);
}

// =============================================================================================
// 6. determinism (S5)
// =============================================================================================

/// REQ-CAST-001, REQ-DSL-007: two runs and a ChoiceSession replay give equal outcomes and equal
/// final state hashes, including a random discard drawn from the state's PRNG (R3).
#[test]
fn req_cast_001_req_dsl_007_activation_is_deterministic() {
    // CR 601.2h, CR 701.9b
    let scenarios: Vec<(Fake, Vec<ChoiceResponse>)> = vec![
        (
            Fake::new()
                .with_objs(&[20, 21, 22, 23], Zone::Hand)
                .with_selector(2, &[20, 21, 22, 23])
                .with_mana_cost("{1}", vec![discard(2, 2, Some(true)), CostAST::TapSource])
                .with_units(&[unit(ManaType::Green, 3)]),
            vec![pay_plain()],
        ),
        (
            Fake::new()
                .with_objs(&[60], Zone::Library)
                .with_selector(3, &[60])
                .with_free_cost(vec![
                    CostAST::TapSource,
                    exile_count(Zone::Library, 3, 1),
                    exile_count(Zone::Library, 3, 2),
                ]),
            vec![],
        ),
        (
            Fake::new()
                .with_mana_cost("{1}", vec![CostAST::TapSource])
                .with_units(&[unit(ManaType::Red, 1)]),
            vec![ChoiceResponse::CancelAndRollback],
        ),
    ];
    for (base, answers) in scenarios {
        let (f1, o1) = run(base.clone(), &answers);
        let (f2, o2) = run(base.clone(), &answers);
        assert_eq!(o1, o2);
        assert_eq!(f1, f2);
        assert_eq!(f1.state_hash(), f2.state_hash());
        let replay =
            ChoiceSession::replay(base.clone(), procedure(request()), &answers).expect("replays");
        let (f3, o3) = done(&replay);
        assert_eq!(o3, &o1);
        assert_eq!(f3.state_hash(), f1.state_hash());
    }
}

/// REQ-CAST-001. CR 602.2, 602.5. A printed clause can also exclude the controller.
#[test]
fn req_cast_001_explicit_activators() {
    let mut f = ok_facts();
    f.permitted_activators = Some(vec![P2]);
    assert_eq!(check(&f), Some(ActivationRefusal::NotController));
    f.controller = P2;
    f.permitted_activators = Some(vec![P1]);
    assert_eq!(check(&f), None);
    f.permitted_activators = Some(vec![]);
    assert_eq!(check(&f), Some(ActivationRefusal::NotController));
}
