// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Spec tests for the final step of resolution: where an instant or sorcery goes, abilities
//! ceasing to exist, and permanent spells entering, attaching, merging or becoming tokens
//! (REQ-CAST-002, REQ-NET-003; CR 608.2n, 608.3a-f, 702.34a, 702.180a, 702.27a, 716.3d, 721.3d,
//! 702.192a, 702.103e, 702.140b, 702.140c, 707.10f).
//!
//! Black-box: written from the work-item brief only, against the pinned public API of
//! `fineprint_core::resolve`, driven through `ChoiceSession` with a fake host. Every route is
//! exercised with a synthetic stack entry (R5).

#[path = "spec_resolve_support.rs"]
mod support;

use fineprint_core::choice::{ChoiceResponse, ChoiceTarget, Status};
use fineprint_core::resolve::*;
use fineprint_core::txn::Transactional;
use support::*;

fn resolved(route: FinalRoute) -> ResolveOutcome {
    ResolveOutcome::Resolved {
        object: oid(TOP),
        route,
    }
}

fn battlefield(token: bool, attached_to: Option<ChoiceTarget>) -> FinalRoute {
    FinalRoute::Battlefield { token, attached_to }
}

fn mode(attach_to: Option<ChoiceTarget>, as_token: bool) -> EntryMode {
    EntryMode {
        attach_to,
        as_token,
    }
}

// ---------------------------------------------------------------------------------------------
// S8: abilities and plain instants (CR 608.2n)
// ---------------------------------------------------------------------------------------------

/// REQ-CAST-002, CR 608.2n: a resolved ability (activated or triggered) is removed once and
/// ceases to exist.
#[test]
fn resolved_ability_ceases() {
    for e in [
        activated(TOP),
        triggered(TOP, Some(SOURCE), false, false),
        triggered(TOP, None, false, false),
    ] {
        let fake = Fake::with(e.clone());
        let run = drive(&fake, &[]);
        assert_eq!(run.outcome, resolved(FinalRoute::AbilityCeased), "{e:?}");
        assert_eq!(run.final_steps(), vec![Call::RemoveAbility(oid(TOP))]);
        assert_eq!(run.state.removed, vec![oid(TOP)]);
        assert!(run.state.moved.is_empty());
    }
}

/// REQ-CAST-002, CR 608.2n: a resolved instant or sorcery is put into its owner's graveyard
/// as the final part of resolution, after every instruction.
#[test]
fn resolved_instant_to_graveyard() {
    let e = with_instructions(instant(TOP), 3);
    let fake = Fake::with(e.clone());
    let run = drive(&fake, &[]);
    assert_eq!(run.outcome, resolved(FinalRoute::Graveyard));
    assert_eq!(
        run.final_steps(),
        vec![Call::MoveSpell(oid(TOP), SpellDestination::Graveyard)]
    );
    assert_eq!(
        run.calls.last(),
        Some(&Call::MoveSpell(oid(TOP), SpellDestination::Graveyard))
    );
    assert_all_executed(&run, &e, &TargetCheck::default(), SourceView::Current);
}

// ---------------------------------------------------------------------------------------------
// S9: spell_route (CR 608.2n, 702.34a, 702.180a, 716.3d, 721.3d, 702.192a, 702.27a)
// ---------------------------------------------------------------------------------------------

/// Instant facts built from flags.
fn facts(
    exile: Option<ExileInstead>,
    adventure: bool,
    omen: bool,
    paradigm: bool,
    buyback: bool,
) -> SpellFacts {
    let mut f = SpellFacts::instant_or_sorcery();
    f.exile_instead = exile;
    f.adventure = adventure;
    f.omen = omen;
    f.paradigm = paradigm;
    f.buyback_paid = buyback;
    f
}

/// REQ-CAST-002: the constructors set every flag false / None except `permanent`.
#[test]
fn spell_facts_constructors() {
    let i = SpellFacts::instant_or_sorcery();
    assert_eq!(
        i,
        SpellFacts {
            permanent: None,
            is_copy: false,
            exile_instead: None,
            adventure: false,
            omen: false,
            paradigm: false,
            buyback_paid: false,
        }
    );
    for k in [
        PermanentSpellKind::Plain,
        PermanentSpellKind::Aura,
        PermanentSpellKind::BestowedAura,
        PermanentSpellKind::Mutating,
    ] {
        let p = SpellFacts::permanent(k);
        assert_eq!(
            p,
            SpellFacts {
                permanent: Some(k),
                ..SpellFacts::instant_or_sorcery()
            }
        );
    }
}

/// REQ-CAST-002, CR 608.2n, 702.34a, 702.180a, 702.27a, 716.3d, 721.3d, 702.192a: the route
/// table, single flags and combinations, through `spell_route`.
#[test]
fn spell_route_table() {
    use ExileInstead::{Flashback, Harmonize};
    use FinalRoute::*;
    let none = None;
    let cases: Vec<(SpellFacts, bool, FinalRoute)> = vec![
        // plain
        (facts(none, false, false, false, false), true, Graveyard),
        (facts(none, false, false, false, false), false, Graveyard),
        // single flags, resolved
        (
            facts(Some(Flashback), false, false, false, false),
            true,
            Exile(ExileReason::Flashback),
        ),
        (
            facts(Some(Harmonize), false, false, false, false),
            true,
            Exile(ExileReason::Harmonize),
        ),
        (
            facts(none, true, false, false, false),
            true,
            Exile(ExileReason::Adventure),
        ),
        (
            facts(none, false, true, false, false),
            true,
            ShuffleIntoLibrary,
        ),
        (
            facts(none, false, false, true, false),
            true,
            Exile(ExileReason::Paradigm),
        ),
        (facts(none, false, false, false, true), true, Hand),
        // single flags, not resolved
        (
            facts(Some(Flashback), false, false, false, false),
            false,
            Exile(ExileReason::Flashback),
        ),
        (
            facts(Some(Harmonize), false, false, false, false),
            false,
            Exile(ExileReason::Harmonize),
        ),
        (facts(none, true, false, false, false), false, Graveyard),
        (facts(none, false, true, false, false), false, Graveyard),
        (facts(none, false, false, true, false), false, Graveyard),
        (facts(none, false, false, false, true), false, Graveyard),
        // combinations
        (
            facts(Some(Flashback), false, false, false, true),
            true,
            Exile(ExileReason::Flashback),
        ),
        (
            facts(Some(Harmonize), true, true, true, true),
            true,
            Exile(ExileReason::Harmonize),
        ),
        (
            facts(Some(Flashback), true, true, true, true),
            false,
            Exile(ExileReason::Flashback),
        ),
        (
            facts(none, true, false, false, true),
            true,
            Exile(ExileReason::Adventure),
        ),
        (
            facts(none, true, true, true, true),
            true,
            Exile(ExileReason::Adventure),
        ),
        (
            facts(none, false, true, true, false),
            true,
            ShuffleIntoLibrary,
        ),
        (
            facts(none, false, true, false, true),
            true,
            ShuffleIntoLibrary,
        ),
        (
            facts(none, false, false, true, true),
            true,
            Exile(ExileReason::Paradigm),
        ),
        (facts(none, true, true, true, true), false, Graveyard),
    ];
    for (f, resolved_flag, want) in cases {
        assert_eq!(
            spell_route(&f, resolved_flag),
            want,
            "{f:?} resolved={resolved_flag}"
        );
        // A copy follows the same table (CR 707.10f only concerns permanent spells).
        let mut copy = f.clone();
        copy.is_copy = true;
        assert_eq!(spell_route(&copy, resolved_flag), want, "copy of {f:?}");
    }
}

/// REQ-CAST-002, CR 608.3: `spell_route` of a resolved permanent spell is `Graveyard`,
/// whatever its resolve-only flags (the battlefield route is decided by resolution itself).
#[test]
fn spell_route_permanent_resolved_is_graveyard() {
    for k in [
        PermanentSpellKind::Plain,
        PermanentSpellKind::Aura,
        PermanentSpellKind::BestowedAura,
        PermanentSpellKind::Mutating,
    ] {
        for bits in 0u8..16 {
            let mut f = SpellFacts::permanent(k);
            f.adventure = bits & 1 != 0;
            f.omen = bits & 2 != 0;
            f.paradigm = bits & 4 != 0;
            f.buyback_paid = bits & 8 != 0;
            assert_eq!(spell_route(&f, true), FinalRoute::Graveyard, "{f:?}");
            assert_eq!(spell_route(&f, false), FinalRoute::Graveyard, "{f:?}");
        }
    }
}

/// REQ-CAST-002, CR 608.2n, 702.34a, 702.180a, 702.27a, 716.3d, 721.3d, 702.192a: each route
/// of a resolving instant through `resolve_top`: one `move_spell` with the mapped destination.
#[test]
fn each_instant_route_through_resolve_top() {
    use ExileInstead::{Flashback, Harmonize};
    let cases: Vec<(SpellFacts, FinalRoute, SpellDestination)> = vec![
        (
            facts(None, false, false, false, false),
            FinalRoute::Graveyard,
            SpellDestination::Graveyard,
        ),
        (
            facts(Some(Flashback), false, false, false, true),
            FinalRoute::Exile(ExileReason::Flashback),
            SpellDestination::Exile,
        ),
        (
            facts(Some(Harmonize), false, false, false, false),
            FinalRoute::Exile(ExileReason::Harmonize),
            SpellDestination::Exile,
        ),
        (
            facts(None, true, false, false, true),
            FinalRoute::Exile(ExileReason::Adventure),
            SpellDestination::Exile,
        ),
        (
            facts(None, false, false, true, false),
            FinalRoute::Exile(ExileReason::Paradigm),
            SpellDestination::Exile,
        ),
        (
            facts(None, false, true, true, false),
            FinalRoute::ShuffleIntoLibrary,
            SpellDestination::ShuffleIntoLibrary,
        ),
        (
            facts(None, false, false, false, true),
            FinalRoute::Hand,
            SpellDestination::Hand,
        ),
    ];
    for (f, route, dest) in cases {
        for is_copy in [false, true] {
            let mut f = f.clone();
            f.is_copy = is_copy;
            let e = with_targets(spell(TOP, f.clone()), &[(0, to(1)), (1, to(2))]);
            // One target illegal: still resolves (CR 608.2b).
            let fake = Fake::with(e.clone()).gone(1, to(2));
            let run = drive(&fake, &[]);
            assert_eq!(run.outcome, resolved(route), "{f:?}");
            assert_eq!(run.final_steps(), vec![Call::MoveSpell(oid(TOP), dest)]);
            assert_eq!(destination_of(route), Some(dest));
            assert_eq!(spell_route(&f, true), route);
            assert_all_executed(
                &run,
                &e,
                &check(&[(0, to(1))], &[(1, to(2))]),
                SourceView::Current,
            );
        }
    }
}

/// REQ-CAST-002, CR 608.2b, 702.34a, 702.180a: a non-resolving spell's route through
/// `resolve_top` is `spell_route(facts, false)`.
#[test]
fn not_resolving_spell_routes() {
    use ExileInstead::{Flashback, Harmonize};
    for f in [
        facts(None, true, true, true, true),
        facts(Some(Flashback), true, false, false, true),
        facts(Some(Harmonize), false, true, true, false),
    ] {
        let e = with_targets(spell(TOP, f.clone()), &[(0, to(1))]);
        let fake = Fake::with(e).mismatch(0, to(1));
        let run = drive(&fake, &[]);
        let route = spell_route(&f, false);
        assert_eq!(
            run.outcome,
            ResolveOutcome::DidNotResolve {
                object: oid(TOP),
                reason: NoResolveReason::AllTargetsIllegal,
                route
            }
        );
        assert_eq!(
            run.final_steps(),
            vec![Call::MoveSpell(oid(TOP), destination_of(route).unwrap())]
        );
        assert!(run.executed().is_empty());
    }
}

// ---------------------------------------------------------------------------------------------
// S10: permanent spells (CR 608.3a-f, 702.103e, 702.140b-c, 707.10f)
// ---------------------------------------------------------------------------------------------

/// REQ-CAST-002, CR 608.3a: a permanent spell with no target enters under its controller's
/// control; its instructions are not run.
#[test]
fn permanent_no_target_enters() {
    for k in [
        PermanentSpellKind::Plain,
        PermanentSpellKind::Aura,
        PermanentSpellKind::BestowedAura,
        PermanentSpellKind::Mutating,
    ] {
        let e = with_instructions(permanent(TOP, k), 3);
        let fake = Fake::with(e);
        let run = drive(&fake, &[]);
        assert_eq!(run.outcome, resolved(battlefield(false, None)), "{k:?}");
        assert_eq!(
            run.final_steps(),
            vec![Call::Enter(oid(TOP), mode(None, false))]
        );
        assert!(
            run.executed().is_empty(),
            "instructions of a permanent spell ran"
        );
        assert_eq!(run.state.battlefield, vec![(oid(TOP), mode(None, false))]);
    }
}

/// REQ-CAST-002, CR 608.3f, 707.10f: a copy of a permanent spell becomes a token.
#[test]
fn permanent_copy_becomes_token() {
    let e = with_facts(permanent(TOP, PermanentSpellKind::Plain), |f| {
        f.is_copy = true
    });
    let fake = Fake::with(e);
    let run = drive(&fake, &[]);
    assert_eq!(run.outcome, resolved(battlefield(true, None)));
    assert_eq!(
        run.final_steps(),
        vec![Call::Enter(oid(TOP), mode(None, true))]
    );
}

/// REQ-CAST-002, CR 608.3b: a Plain or Aura permanent spell whose targets are all illegal does
/// not resolve and goes to the graveyard, with no enter call.
#[test]
fn permanent_all_illegal_to_graveyard() {
    for k in [PermanentSpellKind::Plain, PermanentSpellKind::Aura] {
        for is_copy in [false, true] {
            let e = with_facts(with_targets(permanent(TOP, k), &[(0, to(1))]), |f| {
                f.is_copy = is_copy
            });
            let fake = Fake::with(e).gone(0, to(1));
            let run = drive(&fake, &[]);
            assert_eq!(
                run.outcome,
                ResolveOutcome::DidNotResolve {
                    object: oid(TOP),
                    reason: NoResolveReason::AllTargetsIllegal,
                    route: FinalRoute::Graveyard
                },
                "{k:?}"
            );
            assert_eq!(
                run.final_steps(),
                vec![Call::MoveSpell(oid(TOP), SpellDestination::Graveyard)]
            );
            assert!(run.executed().is_empty());
        }
    }
}

/// REQ-CAST-002, CR 608.3b, 702.103e, 702.140b: a bestowed Aura or mutating spell whose target
/// is illegal resolves as a creature spell: it enters unattached.
#[test]
fn bestowed_or_mutating_illegal_enters_as_creature() {
    for k in [
        PermanentSpellKind::BestowedAura,
        PermanentSpellKind::Mutating,
    ] {
        for is_copy in [false, true] {
            let e = with_facts(with_targets(permanent(TOP, k), &[(0, to(1))]), |f| {
                f.is_copy = is_copy
            });
            let fake = Fake::with(e).mismatch(0, to(1));
            let run = drive(&fake, &[]);
            assert_eq!(run.outcome, resolved(battlefield(is_copy, None)), "{k:?}");
            assert_eq!(
                run.final_steps(),
                vec![Call::Enter(oid(TOP), mode(None, is_copy))]
            );
            assert_eq!(run.count(|c| matches!(c, Call::Merge(..))), 0);
        }
    }
}

/// REQ-CAST-002, CR 608.3c: an Aura (or bestowed Aura) with a legal target enters attached to
/// the target of the lowest-slot legal record.
#[test]
fn aura_attaches_to_lowest_slot_legal_target() {
    for k in [PermanentSpellKind::Aura, PermanentSpellKind::BestowedAura] {
        let e = with_targets(permanent(TOP, k), &[(2, to(30)), (0, to(10)), (1, to(20))]);
        let fake = Fake::with(e).gone(0, to(10));
        let run = drive(&fake, &[]);
        assert_eq!(
            run.outcome,
            resolved(battlefield(false, Some(to(20)))),
            "{k:?}"
        );
        assert_eq!(
            run.final_steps(),
            vec![Call::Enter(oid(TOP), mode(Some(to(20)), false))]
        );
    }
}

/// REQ-CAST-002, CR 608.3c: an Aura targeting a player enters attached to that player.
#[test]
fn aura_attaches_to_player() {
    let e = with_targets(permanent(TOP, PermanentSpellKind::Aura), &[(0, tp(2))]);
    let fake = Fake::with(e);
    let run = drive(&fake, &[]);
    assert_eq!(run.outcome, resolved(battlefield(false, Some(tp(2)))));
    assert_eq!(
        run.final_steps(),
        vec![Call::Enter(oid(TOP), mode(Some(tp(2)), false))]
    );
}

/// REQ-CAST-002, CR 608.3c, 608.3f, 707.10f: a copy of an Aura spell becomes a token attached
/// to its target.
#[test]
fn aura_copy_becomes_attached_token() {
    let e = with_facts(
        with_targets(permanent(TOP, PermanentSpellKind::Aura), &[(0, to(10))]),
        |f| f.is_copy = true,
    );
    let fake = Fake::with(e);
    let run = drive(&fake, &[]);
    assert_eq!(run.outcome, resolved(battlefield(true, Some(to(10)))));
    assert_eq!(
        run.final_steps(),
        vec![Call::Enter(oid(TOP), mode(Some(to(10)), true))]
    );
}

/// REQ-CAST-002, CR 608.3d, 702.140c: a mutating spell with a legal target merges with the
/// lowest-slot legal target's object and does not enter.
#[test]
fn mutating_legal_merges() {
    let e = with_instructions(
        with_targets(
            permanent(TOP, PermanentSpellKind::Mutating),
            &[(1, to(20)), (0, to(10))],
        ),
        2,
    );
    let fake = Fake::with(e);
    let run = drive(&fake, &[]);
    assert_eq!(run.outcome, resolved(FinalRoute::Merged { into: oid(10) }));
    assert_eq!(run.final_steps(), vec![Call::Merge(oid(TOP), oid(10))]);
    assert_eq!(run.count(|c| matches!(c, Call::Enter(..))), 0);
    assert!(run.executed().is_empty());

    // Slot 0 illegal: merges with slot 1.
    let e = with_targets(
        permanent(TOP, PermanentSpellKind::Mutating),
        &[(1, to(20)), (0, to(10))],
    );
    let fake = Fake::with(e).gone(0, to(10));
    let run = drive(&fake, &[]);
    assert_eq!(run.outcome, resolved(FinalRoute::Merged { into: oid(20) }));
    assert_eq!(run.final_steps(), vec![Call::Merge(oid(TOP), oid(20))]);
}

/// REQ-CAST-002, CR 608.3d: a mutating spell whose lowest-slot legal target is a player is an
/// `Interrupt::Error`, with the caller's state unchanged.
#[test]
fn mutating_player_target_is_error() {
    let e = with_targets(
        permanent(TOP, PermanentSpellKind::Mutating),
        &[(0, tp(2)), (1, to(10))],
    );
    let fake = Fake::with(e);
    let probe = expect_error(&fake);
    assert_eq!(probe.before, fake.state_hash());
}

/// REQ-CAST-002, CR 608.3d, REQ-NET-003: `Interrupt::Pending` from `merge_with` propagates and
/// leaves the caller's state unchanged; answering completes the merge, and replay agrees.
#[test]
fn merge_pending_propagates_and_replays() {
    let e = with_targets(permanent(TOP, PermanentSpellKind::Mutating), &[(0, to(10))]);
    let mut fake = Fake::with(e);
    fake.merge_asks = true;
    let session = start(&fake).expect("session starts");
    assert!(session.pending().is_some());
    assert_eq!(session.state_hash(), fake.state_hash());
    let probe = fake.log.probe().unwrap();
    assert_eq!(probe.before, probe.after);

    let run = drive(&fake, &[ChoiceResponse::Yes]);
    assert_eq!(run.outcome, resolved(FinalRoute::Merged { into: oid(10) }));
    assert_eq!(run.final_steps(), vec![Call::Merge(oid(TOP), oid(10))]);
    assert_eq!(run.state.merged, vec![(oid(TOP), oid(10))]);

    let replayed = replay(&fake, &[ChoiceResponse::Yes]).unwrap();
    match replayed.status() {
        Status::Done { state, output } => {
            assert_eq!(*output, run.outcome);
            assert_eq!(state, &run.state);
        }
        Status::Pending(p) => panic!("still pending: {p:?}"),
    }
}

/// REQ-CAST-002, CR 608.3: a Plain permanent spell with legal targets enters normally
/// (unattached).
#[test]
fn plain_with_legal_targets_enters() {
    let e = with_targets(
        permanent(TOP, PermanentSpellKind::Plain),
        &[(0, to(10)), (1, to(11))],
    );
    let fake = Fake::with(e).gone(0, to(10));
    let run = drive(&fake, &[]);
    assert_eq!(run.outcome, resolved(battlefield(false, None)));
    assert_eq!(
        run.final_steps(),
        vec![Call::Enter(oid(TOP), mode(None, false))]
    );
}

/// REQ-CAST-002, CR 608.3e: a permanent spell that cannot be put onto the battlefield goes to
/// its owner's graveyard.
#[test]
fn enter_false_goes_to_graveyard() {
    let cases = [
        (permanent(TOP, PermanentSpellKind::Plain), mode(None, false)),
        (
            with_targets(permanent(TOP, PermanentSpellKind::Aura), &[(0, to(10))]),
            mode(Some(to(10)), false),
        ),
        (
            with_facts(
                with_targets(
                    permanent(TOP, PermanentSpellKind::BestowedAura),
                    &[(0, to(10))],
                ),
                |f| f.is_copy = true,
            ),
            mode(Some(to(10)), true),
        ),
    ];
    for (e, m) in cases {
        let mut fake = Fake::with(e);
        fake.enter_ok = false;
        let run = drive(&fake, &[]);
        assert_eq!(run.outcome, resolved(FinalRoute::Graveyard));
        assert_eq!(
            run.final_steps(),
            vec![
                Call::Enter(oid(TOP), m),
                Call::MoveSpell(oid(TOP), SpellDestination::Graveyard)
            ]
        );
        assert!(run.state.battlefield.is_empty());
        assert!(run.state.stack.is_empty());
    }
}

/// REQ-CAST-002, CR 608.3: the resolve-only flags of an instant do not divert a permanent
/// spell: it enters.
#[test]
fn permanent_with_resolve_only_flags_still_enters() {
    let e = with_facts(permanent(TOP, PermanentSpellKind::Plain), |f| {
        f.adventure = true;
        f.omen = true;
        f.paradigm = true;
        f.buyback_paid = true;
    });
    let fake = Fake::with(e);
    let run = drive(&fake, &[]);
    assert_eq!(run.outcome, resolved(battlefield(false, None)));
    assert_eq!(
        run.final_steps(),
        vec![Call::Enter(oid(TOP), mode(None, false))]
    );
}

/// REQ-CAST-002, CR 608.3f, 608.2n: a copy of an instant follows the instant routes.
#[test]
fn copy_of_instant_follows_instant_routes() {
    let e = with_facts(instant(TOP), |f| {
        f.is_copy = true;
        f.buyback_paid = true;
    });
    let fake = Fake::with(e);
    let run = drive(&fake, &[]);
    assert_eq!(run.outcome, resolved(FinalRoute::Hand));
    assert_eq!(
        run.final_steps(),
        vec![Call::MoveSpell(oid(TOP), SpellDestination::Hand)]
    );
}
