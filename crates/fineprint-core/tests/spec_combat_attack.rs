// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Black-box spec tests for the declare-attackers constraint solver `fineprint_core::combat`
//! (REQ-TURN-002; CR 506.3, 506.4, 506.4c, 508.1, 508.1a-d, 508.1f, 508.1h, 508.1j, 508.1k,
//! 508.1m, 302.6, 310.9b, 701.15a-d, 702.3b, 702.20b, 734.1, 802.3, 802.3a), written from the
//! #67 FP-065 brief only (items 1-10). The property tests are in `spec_combat_attack_props.rs`.
//!
//! No `.pzl` scenario: the scenario host has no combat wiring yet, so every test drives the
//! pinned API directly on synthetic hosts. Nothing here is card data (R5).

#[path = "spec_combat_attack_support.rs"]
mod support;

use fineprint_base::hash::Digest;
use fineprint_core::choice::{
    ChoiceContext, ChoiceOptions, ChoicePayload, ChoiceReason, ChoiceResponse, ChoiceSession,
    ChoiceTarget, ChoiceType, Interrupt, PendingChoiceRequest, RequestId, Status,
};
use fineprint_core::combat::{
    AttackIllegal, AttackOutcome, Declaration, apply_protector_changes, attack_costs,
    attack_options, check_declaration, declare_attackers, declare_attackers_payload,
    max_requirements, requirements_obeyed,
};
use fineprint_core::permanent::{AttackState as PermAttack, AttackTarget, Permanents};
use fineprint_core::txn::{Transactional, Transactions};
use fineprint_dsl::ability::{CostAST, RuleKind};
use serde_json::json;
use support::*;

/// The ids `attack_options` lists, ascending.
fn listed(h: &Host) -> Vec<u64> {
    attack_options(h)
        .attackers
        .iter()
        .map(|(id, _)| id.get())
        .collect()
}

/// The targets `attack_options` lists for creature `c`.
fn targets_of(h: &Host, c: u64) -> Option<Vec<AttackTarget>> {
    attack_options(h)
        .attackers
        .into_iter()
        .find(|(id, _)| id.get() == c)
        .map(|(_, ts)| ts)
}

fn restricted(r: Result<u64, AttackIllegal>, by: u64) {
    match r {
        Err(AttackIllegal::RestrictionDisobeyed(e)) => assert_eq!(e, eid(by)),
        other => panic!("expected RestrictionDisobeyed({by}), got {other:?}"),
    }
}

fn fewer(r: Result<u64, AttackIllegal>, obeyed: u64, max: u64) {
    match r {
        Err(AttackIllegal::FewerRequirementsThanMax { obeyed: o, max: m }) => {
            assert_eq!((o, m), (obeyed, max));
        }
        other => panic!("expected FewerRequirementsThanMax({obeyed}, {max}), got {other:?}"),
    }
}

// ---------------------------------------------------------------------------------------------
// 1. Eligibility (S1)
// ---------------------------------------------------------------------------------------------

/// REQ-TURN-002 (CR 508.1a, 302.6, 702.3b, 702.20b): tapped, battle, summoning-sick without
/// haste and defender creatures are not listed; haste, defender with an ATTACK_AS_THOUGH
/// `ignore: DEFENDER` entry selecting it, and vigilance creatures are listed.
#[test]
fn req_turn_002_eligibility_table() {
    // CR 508.1a, CR 302.6, CR 702.3b, CR 702.20b
    let h = Host::new(2)
        .cand(Cand::ready(1).tapped())
        .cand(Cand::ready(2).battle())
        .cand(Cand::ready(3).sick())
        .cand(Cand::ready(4).sick().haste())
        .cand(Cand::ready(5).defender())
        .cand(Cand::ready(6).defender())
        .cand(Cand::ready(7).vigilance())
        .cand(Cand::ready(8).tapped().haste().vigilance())
        .rule(Rule::new(1, Form::IgnoreDefender).attackers(&[6]));
    assert_eq!(listed(&h), vec![4, 6, 7]);
    for c in [1, 2, 3, 5, 8] {
        match check_declaration(&h, &decl(&[(c, tp(2))])) {
            Err(AttackIllegal::NotEligible(id)) => assert_eq!(id, oid(c)),
            other => panic!("creature {c}: expected NotEligible, got {other:?}"),
        }
    }
    for c in [4, 6, 7] {
        assert_eq!(check_declaration(&h, &decl(&[(c, tp(2))])), Ok(0));
    }
}

/// REQ-TURN-002 (CR 702.3b, 508.1a): an ATTACK_AS_THOUGH entry applies only when it modifies the
/// attacking player's rules, selects the creature and says `ignore: DEFENDER`; without the
/// `attackers` param it selects every creature.
#[test]
fn req_turn_002_defender_as_though_applicability() {
    // CR 702.3b, CR 508.1a
    let base = || {
        Host::new(2)
            .cand(Cand::ready(5).defender())
            .cand(Cand::ready(6).defender())
    };
    // For another player only: no effect.
    let h = base().rule(Rule::new(1, Form::IgnoreDefender).for_player(P2));
    assert!(listed(&h).is_empty());
    // Wrong `ignore` value: no effect.
    let mut params = std::collections::BTreeMap::new();
    params.insert("ignore".to_owned(), json!("SOMETHING_ELSE"));
    let h = base().rule(Rule::new(
        1,
        Form::Raw(RuleKind::AttackAsThough, params, None),
    ));
    assert!(listed(&h).is_empty());
    // No `attackers`: every creature.
    let h = base().rule(Rule::new(1, Form::IgnoreDefender));
    assert_eq!(listed(&h), vec![5, 6]);
    // Selecting one.
    let h = base().rule(Rule::new(1, Form::IgnoreDefender).attackers(&[5]));
    assert_eq!(listed(&h), vec![5]);
}

// ---------------------------------------------------------------------------------------------
// 2. Targets (S2)
// ---------------------------------------------------------------------------------------------

/// REQ-TURN-002 (CR 506.3, 802.3): two players: the creature can attack only the opponent; four
/// players: every defending player, ascending; never the attacking player.
#[test]
fn req_turn_002_targets_players() {
    // CR 506.3, CR 802.3
    let h = Host::new(2).ready(&[1]);
    assert_eq!(targets_of(&h, 1), Some(vec![tp(2)]));
    let h = Host::new(4).ready(&[2, 1]);
    let opts = attack_options(&h);
    assert_eq!(
        opts.attackers,
        vec![
            (oid(1), vec![tp(2), tp(3), tp(4)]),
            (oid(2), vec![tp(2), tp(3), tp(4)])
        ],
        "ascending ids, players ascending"
    );
    match check_declaration(&h, &decl(&[(1, tp(1))])) {
        Err(AttackIllegal::IllegalTarget(c, t)) => assert_eq!((c, t), (oid(1), tp(1))),
        other => panic!("expected IllegalTarget, got {other:?}"),
    }
}

/// REQ-TURN-002 (CR 506.3, 310.9b, 802.3): planeswalkers of defending players and battles
/// protected by a defending player are listed after the players; the planeswalker of a
/// non-defending player or of the attacking player and a battle protected by the attacking player
/// or a non-defending player are not.
#[test]
fn req_turn_002_targets_permanents() {
    // CR 506.3, CR 310.9b, CR 802.3
    let h = Host::new(4)
        .defenders(&[2, 3])
        .ready(&[1])
        .pw(54, 4)
        .pw(51, 2)
        .pw(52, 1)
        .battle(60, 3)
        .battle(61, 1)
        .battle(62, 4)
        .battle(59, 2);
    assert_eq!(
        targets_of(&h, 1),
        Some(vec![tp(2), tp(3), to(51), to(59), to(60)])
    );
    for t in [to(54), to(52), to(61), to(62), tp(4), tp(1)] {
        match check_declaration(&h, &decl(&[(1, t)])) {
            Err(AttackIllegal::IllegalTarget(c, bad)) => assert_eq!((c, bad), (oid(1), t)),
            other => panic!("{t:?}: expected IllegalTarget, got {other:?}"),
        }
    }
    for t in [tp(2), tp(3), to(51), to(59), to(60)] {
        assert_eq!(check_declaration(&h, &decl(&[(1, t)])), Ok(0), "{t:?}");
    }
}

/// REQ-TURN-002 (CR 506.3, 508.1a): with no defending player there is nothing to attack: no
/// attacker is listed, and the empty declaration is legal.
#[test]
fn req_turn_002_no_defending_players() {
    // CR 506.3, CR 508.1a
    let h = Host::new(2).defenders(&[]).ready(&[1, 2]).pw(50, 2);
    let opts = attack_options(&h);
    assert!(opts.attackers.is_empty());
    assert_eq!(opts.max_requirements, 0);
    assert_eq!(check_declaration(&h, &Declaration::new()), Ok(0));
}

// ---------------------------------------------------------------------------------------------
// 3. Restrictions (S3)
// ---------------------------------------------------------------------------------------------

/// REQ-TURN-002 (CR 508.1c): "can't attack" for one creature and for one target.
#[test]
fn req_turn_002_restriction_cant_attack() {
    // CR 508.1c
    let h = Host::new(3)
        .ready(&[1, 2])
        .rule(Rule::new(7, Form::CantAttack).attackers(&[1]));
    restricted(check_declaration(&h, &decl(&[(1, tp(2))])), 7);
    restricted(check_declaration(&h, &decl(&[(1, tp(3)), (2, tp(2))])), 7);
    assert_eq!(check_declaration(&h, &decl(&[(2, tp(2))])), Ok(0));
    let h = Host::new(3)
        .ready(&[1, 2])
        .rule(Rule::new(8, Form::CantAttack).target(&[3], &[]));
    restricted(check_declaration(&h, &decl(&[(2, tp(3))])), 8);
    assert_eq!(
        check_declaration(&h, &decl(&[(1, tp(2)), (2, tp(2))])),
        Ok(0)
    );
}

/// REQ-TURN-002 (CR 508.1c, 802.3a): `maxAttackers: 1`: two attackers are illegal, one is legal;
/// with an `attackTarget` only attackers of the selected target count.
#[test]
fn req_turn_002_restriction_max_attackers() {
    // CR 508.1c, CR 802.3a
    let h = Host::new(3)
        .ready(&[1, 2])
        .rule(Rule::new(3, Form::MaxAttackers(1)));
    restricted(check_declaration(&h, &decl(&[(1, tp(2)), (2, tp(3))])), 3);
    assert_eq!(check_declaration(&h, &decl(&[(1, tp(2))])), Ok(0));
    assert_eq!(check_declaration(&h, &decl(&[(2, tp(3))])), Ok(0));
    let h = Host::new(3)
        .ready(&[1, 2])
        .rule(Rule::new(4, Form::MaxAttackers(1)).target(&[2], &[]));
    assert_eq!(
        check_declaration(&h, &decl(&[(1, tp(2)), (2, tp(3))])),
        Ok(0)
    );
    restricted(check_declaration(&h, &decl(&[(1, tp(2)), (2, tp(2))])), 4);
    // Only selected creatures count.
    let h = Host::new(2)
        .ready(&[1, 2, 3])
        .rule(Rule::new(5, Form::MaxAttackers(1)).attackers(&[1, 2]));
    assert_eq!(
        check_declaration(&h, &decl(&[(1, tp(2)), (3, tp(2))])),
        Ok(0)
    );
    restricted(
        check_declaration(&h, &decl(&[(1, tp(2)), (2, tp(2)), (3, tp(2))])),
        5,
    );
}

/// REQ-TURN-002 (CR 508.1c and its example): two creatures that each "can't attack alone" may
/// attack together; either alone is illegal; another creature alone is legal.
#[test]
fn req_turn_002_restriction_not_alone_example() {
    // CR 508.1c
    let h = Host::new(2)
        .ready(&[1, 2, 3])
        .rule(Rule::new(1, Form::NotAlone).attackers(&[1]))
        .rule(Rule::new(2, Form::NotAlone).attackers(&[2]));
    assert_eq!(
        check_declaration(&h, &decl(&[(1, tp(2)), (2, tp(2))])),
        Ok(0)
    );
    restricted(check_declaration(&h, &decl(&[(1, tp(2))])), 1);
    restricted(check_declaration(&h, &decl(&[(2, tp(2))])), 2);
    assert_eq!(check_declaration(&h, &decl(&[(3, tp(2))])), Ok(0));
    assert_eq!(
        check_declaration(&h, &decl(&[(1, tp(2)), (3, tp(2))])),
        Ok(0)
    );
    assert_eq!(check_declaration(&h, &Declaration::new()), Ok(0));
}

/// REQ-TURN-002 (CR 508.1c, 508.1d): a restriction wins over a requirement: a creature that
/// must attack but can't stays home, and the maximum is 0.
#[test]
fn req_turn_002_restriction_beats_requirement() {
    // CR 508.1c, CR 508.1d
    let h = Host::new(2)
        .ready(&[1])
        .rule(Rule::new(1, Form::Require).attackers(&[1]))
        .rule(Rule::new(2, Form::CantAttack).attackers(&[1]));
    assert_eq!(max_requirements(&h), 0);
    assert_eq!(check_declaration(&h, &Declaration::new()), Ok(0));
    restricted(check_declaration(&h, &decl(&[(1, tp(2))])), 2);
}

/// REQ-TURN-002 (CR 508.1c): only entries modifying the attacking player's rules apply
/// (`RuleSet::applying(ATTACK_RESTRICTION, attacking_player)`).
#[test]
fn req_turn_002_restriction_of_other_player_ignored() {
    // CR 508.1c
    let h = Host::new(2)
        .ready(&[1])
        .rule(Rule::new(1, Form::CantAttack).for_player(P2))
        .rule(Rule::new(2, Form::Require).for_player(P2));
    assert_eq!(check_declaration(&h, &decl(&[(1, tp(2))])), Ok(0));
    assert_eq!(max_requirements(&h), 0);
    assert_eq!(check_declaration(&h, &Declaration::new()), Ok(0));
}

/// REQ-TURN-002 (CR 508.1): the checks run in the order 508.1a, 508.1b, 508.1c, 508.1d and the
/// first failure is reported.
#[test]
fn req_turn_002_check_order() {
    // CR 508.1, CR 508.1a, CR 508.1b, CR 508.1c, CR 508.1d
    let h = Host::new(2)
        .ready(&[1, 2])
        .cand(Cand::ready(3).tapped())
        .rule(Rule::new(1, Form::Require).attackers(&[2]))
        .rule(Rule::new(2, Form::CantAttack).attackers(&[1]));
    // Ineligible creature + illegal target + restriction: 508.1a first.
    assert!(matches!(
        check_declaration(&h, &decl(&[(1, tp(2)), (2, tp(1)), (3, tp(2))])),
        Err(AttackIllegal::NotEligible(_))
    ));
    // Illegal target + restriction: 508.1b.
    assert!(matches!(
        check_declaration(&h, &decl(&[(1, tp(2)), (2, tp(1))])),
        Err(AttackIllegal::IllegalTarget(_, _))
    ));
    // Restriction + too few requirements: 508.1c.
    restricted(check_declaration(&h, &decl(&[(1, tp(2))])), 2);
    // Too few requirements only: 508.1d.
    fewer(check_declaration(&h, &Declaration::new()), 0, 1);
}

// ---------------------------------------------------------------------------------------------
// 4. The 508.1d example
// ---------------------------------------------------------------------------------------------

/// REQ-TURN-002 (CR 508.1d example, 508.1c): A "attacks if able", B has no ability, no more than
/// one creature can attack: only A attacking is legal; B alone, both and neither are illegal.
#[test]
fn req_turn_002_508_1d_example() {
    // CR 508.1d, CR 508.1c
    let h = Host::new(2)
        .ready(&[1, 2])
        .rule(Rule::new(10, Form::Require).attackers(&[1]))
        .rule(Rule::new(11, Form::MaxAttackers(1)));
    assert_eq!(max_requirements(&h), 1);
    assert_eq!(attack_options(&h).max_requirements, 1);
    assert_eq!(check_declaration(&h, &decl(&[(1, tp(2))])), Ok(1));
    fewer(check_declaration(&h, &decl(&[(2, tp(2))])), 0, 1);
    restricted(check_declaration(&h, &decl(&[(1, tp(2)), (2, tp(2))])), 11);
    fewer(check_declaration(&h, &Declaration::new()), 0, 1);
    assert_eq!(requirements_obeyed(&h, &decl(&[(1, tp(2))])), 1);
    assert_eq!(requirements_obeyed(&h, &decl(&[(2, tp(2))])), 0);
}

// ---------------------------------------------------------------------------------------------
// 5. Must-attack effects (S4)
// ---------------------------------------------------------------------------------------------

/// REQ-TURN-002 (CR 508.1d, 802.3a): a requirement with an `attackTarget` is obeyed only by
/// attacking a selected target.
#[test]
fn req_turn_002_requirement_with_target() {
    // CR 508.1d, CR 802.3a
    let h = Host::new(3).ready(&[1]).rule(
        Rule::new(1, Form::Require)
            .attackers(&[1])
            .target(&[3], &[]),
    );
    assert_eq!(max_requirements(&h), 1);
    assert_eq!(check_declaration(&h, &decl(&[(1, tp(3))])), Ok(1));
    fewer(check_declaration(&h, &decl(&[(1, tp(2))])), 0, 1);
    fewer(check_declaration(&h, &Declaration::new()), 0, 1);
}

/// REQ-TURN-002 (CR 508.1d): a requirement that can't be obeyed (no selected target exists; the
/// creature is tapped) does not count toward the maximum.
#[test]
fn req_turn_002_unobeyable_requirement_not_counted() {
    // CR 508.1d, CR 508.1a
    let h = Host::new(2)
        .ready(&[1])
        .cand(Cand::ready(2).tapped())
        .rule(
            Rule::new(1, Form::Require)
                .attackers(&[1])
                .target(&[], &[50]),
        )
        .rule(Rule::new(2, Form::Require).attackers(&[2]));
    assert_eq!(max_requirements(&h), 0);
    assert_eq!(check_declaration(&h, &Declaration::new()), Ok(0));
    assert_eq!(check_declaration(&h, &decl(&[(1, tp(2))])), Ok(0));
}

/// REQ-TURN-002 (CR 508.1c, 508.1d): two creatures must attack, one of them can't: the maximum
/// is the obeyable count, 1.
#[test]
fn req_turn_002_two_requirements_one_restricted() {
    // CR 508.1c, CR 508.1d
    let h = Host::new(2)
        .ready(&[1, 2])
        .rule(Rule::new(1, Form::Require))
        .rule(Rule::new(2, Form::CantAttack).attackers(&[2]));
    assert_eq!(max_requirements(&h), 1);
    assert_eq!(check_declaration(&h, &decl(&[(1, tp(2))])), Ok(1));
    fewer(check_declaration(&h, &Declaration::new()), 0, 1);
    restricted(check_declaration(&h, &decl(&[(1, tp(2)), (2, tp(2))])), 2);
}

/// REQ-TURN-002 (CR 508.1d): two requirement entries selecting the same creature are two
/// requirements.
#[test]
fn req_turn_002_requirements_counted_per_entry() {
    // CR 508.1d
    let h = Host::new(2)
        .ready(&[1, 2])
        .rule(Rule::new(1, Form::Require).attackers(&[1]))
        .rule(Rule::new(2, Form::Require).attackers(&[1, 2]));
    assert_eq!(max_requirements(&h), 3);
    assert_eq!(
        check_declaration(&h, &decl(&[(1, tp(2)), (2, tp(2))])),
        Ok(3)
    );
    fewer(check_declaration(&h, &decl(&[(1, tp(2))])), 2, 3);
}

// ---------------------------------------------------------------------------------------------
// 6. Goad (S4, 701.15b-d)
// ---------------------------------------------------------------------------------------------

/// REQ-TURN-002 (CR 701.15b, 508.1d): two players, goaded by the only opponent: it must attack
/// (the "other player" requirement can't be obeyed), so staying home is illegal.
#[test]
fn req_turn_002_goad_single_two_players() {
    // CR 701.15b, CR 508.1d
    let h = Host::new(2).ready(&[1]).goad(1, &[2]);
    assert_eq!(max_requirements(&h), 1);
    assert_eq!(check_declaration(&h, &decl(&[(1, tp(2))])), Ok(1));
    fewer(check_declaration(&h, &Declaration::new()), 0, 1);
}

/// REQ-TURN-002 (CR 701.15b, 701.15c, 508.1d, 802.3a): four players, goaded by P2 and P3:
/// attacking P4 obeys all four requirements; attacking a goader obeys three and is illegal while
/// P4 can be attacked; staying home is illegal.
#[test]
fn req_turn_002_goad_two_goaders_four_players() {
    // CR 701.15b, CR 701.15c, CR 508.1d, CR 802.3a
    let h = Host::new(4).ready(&[1]).goad(1, &[2, 3]);
    assert_eq!(max_requirements(&h), 4);
    assert_eq!(check_declaration(&h, &decl(&[(1, tp(4))])), Ok(4));
    fewer(check_declaration(&h, &decl(&[(1, tp(2))])), 3, 4);
    fewer(check_declaration(&h, &decl(&[(1, tp(3))])), 3, 4);
    fewer(check_declaration(&h, &Declaration::new()), 0, 4);
    assert_eq!(requirements_obeyed(&h, &decl(&[(1, tp(2))])), 3);
}

/// REQ-TURN-002 (CR 701.15b, 508.1d): only the goaders can be attacked: attacking either is
/// legal; staying home is not.
#[test]
fn req_turn_002_goad_only_goaders_attackable() {
    // CR 701.15b, CR 508.1d
    let h = Host::new(4).defenders(&[2, 3]).ready(&[1]).goad(1, &[2, 3]);
    assert_eq!(max_requirements(&h), 3);
    assert_eq!(check_declaration(&h, &decl(&[(1, tp(2))])), Ok(3));
    assert_eq!(check_declaration(&h, &decl(&[(1, tp(3))])), Ok(3));
    fewer(check_declaration(&h, &Declaration::new()), 0, 3);
}

/// REQ-TURN-002 (CR 701.15d): the same player goading again adds no requirement.
#[test]
fn req_turn_002_goad_same_goader_twice() {
    // CR 701.15d, CR 701.15c
    let once = Host::new(3).ready(&[1]).goad(1, &[2]);
    let twice = Host::new(3).ready(&[1]).goad(1, &[2, 2]).goad(1, &[2]);
    assert_eq!(max_requirements(&once), 2);
    assert_eq!(max_requirements(&twice), max_requirements(&once));
    assert_eq!(
        check_declaration(&twice, &decl(&[(1, tp(3))])),
        check_declaration(&once, &decl(&[(1, tp(3))]))
    );
}

/// REQ-TURN-002 (CR 701.15b): attacking a planeswalker obeys "attacks each combat" but not
/// "attacks a player other than the goader".
#[test]
fn req_turn_002_goad_planeswalker_target() {
    // CR 701.15b, CR 508.1d
    let h = Host::new(3).ready(&[1]).goad(1, &[2]).pw(50, 3);
    assert_eq!(max_requirements(&h), 2);
    assert_eq!(requirements_obeyed(&h, &decl(&[(1, to(50))])), 1);
    fewer(check_declaration(&h, &decl(&[(1, to(50))])), 1, 2);
    assert_eq!(check_declaration(&h, &decl(&[(1, tp(3))])), Ok(2));
}

// ---------------------------------------------------------------------------------------------
// 7. Attack tax (S5, S6)
// ---------------------------------------------------------------------------------------------

/// The tax: `{2}` per creature attacking `P2`.
fn tax(id: u64) -> Rule {
    Rule::new(id, Form::Cost(vec![pay_mana("{2}")])).target(&[2], &[])
}

/// REQ-TURN-002 (CR 508.1d second sentence, 508.1h): a must-attack creature under an attack tax
/// may stay home: the empty declaration is legal and the requirement is not counted.
#[test]
fn req_turn_002_tax_must_attack_may_stay_home() {
    // CR 508.1d, CR 508.1h
    let h = Host::new(2)
        .ready(&[1])
        .rule(Rule::new(1, Form::Require).attackers(&[1]))
        .rule(tax(2));
    assert_eq!(max_requirements(&h), 0);
    assert_eq!(check_declaration(&h, &Declaration::new()), Ok(0));
    assert!(attack_costs(&h, &Declaration::new()).is_empty());
}

/// REQ-TURN-002 (CR 508.1d, 508.1h): with an untaxed player available, the must-attack creature
/// must attack that player; staying home is illegal.
#[test]
fn req_turn_002_tax_untaxed_target_still_required() {
    // CR 508.1d, CR 508.1h
    let h = Host::new(3)
        .ready(&[1])
        .rule(Rule::new(1, Form::Require).attackers(&[1]))
        .rule(tax(2));
    assert_eq!(max_requirements(&h), 1);
    assert_eq!(check_declaration(&h, &decl(&[(1, tp(3))])), Ok(1));
    fewer(check_declaration(&h, &Declaration::new()), 0, 1);
}

/// REQ-TURN-002 (CR 508.1h): attacking through the tax voluntarily is legal (never rejected for
/// obeying too many) and costs `PAY_MANA {2}` per attacker.
#[test]
fn req_turn_002_tax_paid_voluntarily() {
    // CR 508.1h, CR 508.1d
    let h = Host::new(2)
        .ready(&[1, 2])
        .rule(Rule::new(1, Form::Require).attackers(&[1]))
        .rule(tax(2));
    assert!(check_declaration(&h, &decl(&[(1, tp(2))])).is_ok());
    assert!(check_declaration(&h, &decl(&[(1, tp(2)), (2, tp(2))])).is_ok());
    assert!(check_declaration(&h, &decl(&[(2, tp(2))])).is_ok());
    assert_eq!(
        attack_costs(&h, &decl(&[(1, tp(2))])),
        vec![pay_mana("{2}")]
    );
    assert_eq!(
        attack_costs(&h, &decl(&[(1, tp(2)), (2, tp(2))])),
        vec![pay_mana("{2}"), pay_mana("{2}")]
    );
}

/// REQ-TURN-002 (CR 508.1h, 802.3a): cost totalling: an entry's items once per matching
/// attacker, non-mana items kept, entries in application order then ascending attacker ids;
/// attackers of an untaxed target pay nothing; entries for another player are ignored.
#[test]
fn req_turn_002_tax_totalling_order() {
    // CR 508.1h, CR 802.3a
    let e1 =
        || Rule::new(1, Form::Cost(vec![pay_mana("{2}"), CostAST::TapSource])).target(&[2], &[]);
    let e2 = || Rule::new(2, Form::Cost(vec![pay_mana("{1}")])).attackers(&[3]);
    let other = || Rule::new(3, Form::Cost(vec![pay_mana("{5}")])).for_player(P2);
    let d = decl(&[(3, tp(3)), (2, tp(2)), (1, tp(2))]);
    let h = Host::new(3)
        .ready(&[1, 2, 3])
        .rule(e1())
        .rule(other())
        .rule(e2());
    assert_eq!(
        attack_costs(&h, &d),
        vec![
            pay_mana("{2}"),
            CostAST::TapSource,
            pay_mana("{2}"),
            CostAST::TapSource,
            pay_mana("{1}")
        ]
    );
    let h = Host::new(3)
        .ready(&[1, 2, 3])
        .rule(e2())
        .rule(other())
        .rule(e1());
    assert_eq!(
        attack_costs(&h, &d),
        vec![
            pay_mana("{1}"),
            pay_mana("{2}"),
            CostAST::TapSource,
            pay_mana("{2}"),
            CostAST::TapSource
        ]
    );
    assert!(attack_costs(&h, &decl(&[(1, tp(3)), (2, tp(3))])).is_empty());
}

// ---------------------------------------------------------------------------------------------
// 8. declare_attackers (S7)
// ---------------------------------------------------------------------------------------------

/// What one run of `declare_attackers` left behind.
#[derive(Debug)]
struct Run {
    result: Result<AttackOutcome, Interrupt>,
    pre_hash: Digest,
    depth: usize,
}

type Proc = Box<dyn Fn(&mut Game, &mut ChoiceContext<'_>) -> Result<Run, Interrupt>>;

fn procedure(d: Declaration) -> Proc {
    Box::new(move |state, ctx| {
        let pre_hash = state.state_hash();
        let mut txn = Transactions::new(state.clone());
        let result = declare_attackers(&mut txn, ctx, &d);
        if let Err(Interrupt::Pending(p)) = result {
            return Err(Interrupt::Pending(p));
        }
        let depth = txn.depth();
        *state = txn.state().clone();
        Ok(Run {
            result,
            pre_hash,
            depth,
        })
    })
}

type Session = ChoiceSession<Game, Run, Proc>;

/// Starts the procedure; answers the pending requests with `answers`, then every further
/// pending request with a plain payment (at most 8).
fn drive(game: Game, d: &Declaration, answers: &[ChoiceResponse]) -> (Session, usize) {
    let mut s = ChoiceSession::start(game, procedure(d.clone())).expect("starts");
    let mut asked = 0;
    for a in answers {
        let id = s.pending().expect("a pending request").request_id;
        asked += 1;
        s.submit(id, a.clone()).expect("a valid answer");
    }
    for _ in 0..8 {
        let Some(p) = s.pending() else { break };
        assert_eq!(p.choice_type, ChoiceType::PayManaAndCosts);
        let id = p.request_id;
        asked += 1;
        s.submit(id, pay_with(&[])).expect("a valid answer");
    }
    (s, asked)
}

fn done(s: &Session) -> (&Game, &Run) {
    match s.status() {
        Status::Done { state, output } => (state, output),
        Status::Pending(r) => panic!("still pending: {:?}", r.payload),
    }
}

fn pay_with(abilities: &[(u64, &str)]) -> ChoiceResponse {
    ChoiceResponse::PayCosts {
        auto_pay: false,
        methods: Vec::new(),
        mana_abilities: abilities
            .iter()
            .map(|(s, id)| (oid(*s), (*id).to_owned()))
            .collect(),
    }
}

/// S7: the cast hooks of `PayState` are never called.
fn no_cast_hooks(g: &Game) {
    assert_eq!(g.count_calls("record_cast"), 0, "S7: calls {:?}", g.calls);
    assert_eq!(
        g.count_calls("queue_cast_triggers"),
        0,
        "S7: calls {:?}",
        g.calls
    );
}

/// The whole action was reversed: nothing tapped, nothing attacking, nothing queued, the state
/// hash is the one before, no checkpoint open.
fn assert_reversed(g: &Game, run: &Run) {
    assert_eq!(run.depth, 0, "no checkpoint remains open");
    assert!(g.tapped.is_empty(), "CR 734.1: the taps are reversed");
    assert!(g.attacking.is_empty(), "no set_attacking");
    assert!(g.trigger_batches.is_empty(), "CR 734.1: nothing triggers");
    assert_eq!(g.state_hash(), run.pre_hash, "CR 734.1: state as before");
    no_cast_hooks(g);
}

fn taxed_game(cands: &[u64]) -> Game {
    Game::new(Host::new(2).ready(cands).rule(tax(1)))
}

/// REQ-TURN-002 (CR 508.1, 508.1h, 508.1j, 734.1): an attack tax that can't be paid (no mana,
/// no mana ability) reverses the whole declaration: `RolledBack`, the creature untapped, no
/// attacker, no triggers, the state as before, no open checkpoint.
#[test]
fn req_turn_002_declare_tax_unpayable_rolls_back() {
    // CR 508.1, CR 508.1h, CR 508.1j, CR 734.1
    let g = taxed_game(&[1]);
    let (s, _) = drive(g, &decl(&[(1, tp(2))]), &[]);
    let (g, run) = done(&s);
    assert!(
        matches!(run.result, Ok(AttackOutcome::RolledBack(_))),
        "{:?}",
        run.result
    );
    assert_reversed(g, run);
}

/// REQ-TURN-002 (CR 508.1f, 508.1h, 508.1j, 508.1k, 508.1m): the tax paid from the pool: the
/// pool loses {2} per attacker, both creatures are tapped and attacking, the triggers are queued
/// once with the declaration, `Declared { tapped }` lists the taps ascending.
#[test]
fn req_turn_002_declare_tax_paid_from_pool() {
    // CR 508.1f, CR 508.1h, CR 508.1j, CR 508.1k, CR 508.1m
    let g = taxed_game(&[1, 2]).with_mana(5);
    let d = decl(&[(2, tp(2)), (1, tp(2))]);
    let (s, _) = drive(g, &d, &[]);
    let (g, run) = done(&s);
    match &run.result {
        Ok(AttackOutcome::Declared { tapped }) => assert_eq!(tapped, &vec![oid(1), oid(2)]),
        other => panic!("expected Declared, got {other:?}"),
    }
    assert_eq!(run.depth, 0);
    assert_eq!(g.pool_len(), 1, "CR 508.1j: {{2}} per attacker paid");
    assert_eq!(g.tapped, [1, 2].into_iter().collect());
    assert_eq!(g.attacking.get(&1), Some(&tp(2)));
    assert_eq!(g.attacking.get(&2), Some(&tp(2)));
    assert_eq!(g.count_calls("queue_attack_triggers"), 1);
    assert_eq!(g.trigger_batches, vec![vec![(1, tp(2)), (2, tp(2))]]);
    let last_tap = g
        .calls
        .iter()
        .rposition(|c| c.starts_with("tap:"))
        .expect("taps");
    let first_set = g
        .calls
        .iter()
        .position(|c| c.starts_with("set_attacking:"))
        .expect("set_attacking");
    assert!(last_tap < first_set, "CR 508.1f before 508.1k");
    assert_eq!(
        g.calls.last().map(String::as_str),
        Some("queue_attack_triggers"),
        "CR 508.1m last"
    );
    no_cast_hooks(g);
}

/// REQ-TURN-002 (CR 508.1h, 508.1j): the tax paid with a mana ability activated in the
/// payment window.
#[test]
fn req_turn_002_declare_tax_paid_with_mana_ability() {
    // CR 508.1h, CR 508.1j
    let g = taxed_game(&[1]).with_ability(500, "test.mana_two", 2);
    let (s, asked) = drive(
        g,
        &decl(&[(1, tp(2))]),
        &[pay_with(&[(500, "test.mana_two")])],
    );
    assert!(asked >= 1);
    let (g, run) = done(&s);
    assert!(
        matches!(run.result, Ok(AttackOutcome::Declared { .. })),
        "{:?}",
        run.result
    );
    assert_eq!(run.depth, 0);
    assert_eq!(g.pool_len(), 0, "the {{2}} the ability made was spent");
    assert!(g.used.contains(&(500, "test.mana_two".to_owned())));
    assert_eq!(g.attacking.get(&1), Some(&tp(2)));
    assert!(g.tapped.contains(&1));
    assert_eq!(g.count_calls("queue_attack_triggers"), 1);
    no_cast_hooks(g);
}

/// REQ-TURN-002 (CR 508.1f, 702.20b, 508.1k): a vigilance creature is not tapped but attacks;
/// with no cost nothing is asked.
#[test]
fn req_turn_002_declare_vigilance_not_tapped() {
    // CR 508.1f, CR 702.20b, CR 508.1k
    let g = Game::new(Host::new(2).cand(Cand::ready(1).vigilance()).ready(&[2]));
    let (s, asked) = drive(g, &decl(&[(1, tp(2)), (2, tp(2))]), &[]);
    assert_eq!(asked, 0, "no cost: no payment request");
    let (g, run) = done(&s);
    match &run.result {
        Ok(AttackOutcome::Declared { tapped }) => assert_eq!(tapped, &vec![oid(2)]),
        other => panic!("expected Declared, got {other:?}"),
    }
    assert_eq!(g.tapped, [2].into_iter().collect());
    assert_eq!(g.attacking.get(&1), Some(&tp(2)));
    assert_eq!(g.attacking.get(&2), Some(&tp(2)));
    assert_eq!(g.count_calls("queue_attack_triggers"), 1);
    no_cast_hooks(g);
}

/// REQ-TURN-002 (CR 508.1, 734.1): cancelling the payment (`CANCEL_AND_ROLLBACK`) reverses
/// everything: `Cancelled`.
#[test]
fn req_turn_002_declare_cancel_rolls_back() {
    // CR 508.1, CR 734.1
    let g = taxed_game(&[1]).with_ability(500, "test.mana_two", 2);
    let (s, _) = drive(
        g,
        &decl(&[(1, tp(2))]),
        &[ChoiceResponse::CancelAndRollback],
    );
    let (g, run) = done(&s);
    assert!(
        matches!(run.result, Ok(AttackOutcome::Cancelled(_))),
        "{:?}",
        run.result
    );
    assert_reversed(g, run);
    assert!(g.used.is_empty());
}

/// REQ-TURN-002 (CR 508.1, 508.1c, 734.1): an illegal declaration is reported and changes
/// nothing; nothing is asked.
#[test]
fn req_turn_002_declare_illegal_changes_nothing() {
    // CR 508.1, CR 508.1c, CR 734.1
    let g = Game::new(
        Host::new(2)
            .ready(&[1, 2])
            .rule(Rule::new(4, Form::CantAttack).attackers(&[1])),
    )
    .with_mana(3);
    let (s, asked) = drive(g, &decl(&[(1, tp(2)), (2, tp(2))]), &[]);
    assert_eq!(asked, 0);
    let (g, run) = done(&s);
    match &run.result {
        Ok(AttackOutcome::Illegal(AttackIllegal::RestrictionDisobeyed(e))) => {
            assert_eq!(*e, eid(4));
        }
        other => panic!("expected Illegal(RestrictionDisobeyed), got {other:?}"),
    }
    assert_reversed(g, run);
    assert_eq!(g.pool_len(), 3);
}

/// REQ-TURN-002 (CR 508.1d, 508.1): a declaration obeying too few requirements is illegal
/// through `declare_attackers` too.
#[test]
fn req_turn_002_declare_too_few_requirements() {
    // CR 508.1d, CR 508.1
    let g = Game::new(Host::new(2).ready(&[1]).goad(1, &[2]));
    let (s, asked) = drive(g, &Declaration::new(), &[]);
    assert_eq!(asked, 0);
    let (g, run) = done(&s);
    assert!(
        matches!(
            run.result,
            Ok(AttackOutcome::Illegal(
                AttackIllegal::FewerRequirementsThanMax { obeyed: 0, max: 1 }
            ))
        ),
        "{:?}",
        run.result
    );
    assert_reversed(g, run);
}

/// REQ-TURN-002 (CR 508.1f, 508.1k, 508.1m): no cost: no payment request, `Declared`, and the
/// cast hooks of the payment seam are never called.
#[test]
fn req_turn_002_declare_no_cost_no_request() {
    // CR 508.1f, CR 508.1k, CR 508.1m
    let g = Game::new(Host::new(3).ready(&[1, 2])).with_mana(2);
    let s = ChoiceSession::start(g, procedure(decl(&[(1, tp(2)), (2, tp(3))]))).expect("starts");
    assert!(s.pending().is_none(), "no payment request");
    let (g, run) = done(&s);
    match &run.result {
        Ok(AttackOutcome::Declared { tapped }) => assert_eq!(tapped, &vec![oid(1), oid(2)]),
        other => panic!("expected Declared, got {other:?}"),
    }
    assert_eq!(run.depth, 0);
    assert_eq!(g.pool_len(), 2, "no mana spent");
    assert_eq!(g.attacking.get(&2), Some(&tp(3)));
    assert_eq!(g.count_calls("queue_attack_triggers"), 1);
    no_cast_hooks(g);
}

/// REQ-TURN-002 (CR 508.1k, 508.1m): the empty declaration is declared with nothing tapped.
#[test]
fn req_turn_002_declare_empty() {
    // CR 508.1k, CR 508.1m
    let g = Game::new(Host::new(2).ready(&[1]));
    let (s, asked) = drive(g, &Declaration::new(), &[]);
    assert_eq!(asked, 0);
    let (g, run) = done(&s);
    match &run.result {
        Ok(AttackOutcome::Declared { tapped }) => assert!(tapped.is_empty()),
        other => panic!("expected Declared, got {other:?}"),
    }
    assert_eq!(run.depth, 0);
    assert!(g.attacking.is_empty());
    no_cast_hooks(g);
}

// ---------------------------------------------------------------------------------------------
// 9. The DECLARE_ATTACKERS payload (S8)
// ---------------------------------------------------------------------------------------------

fn request_of(payload: ChoicePayload) -> PendingChoiceRequest {
    PendingChoiceRequest {
        request_id: RequestId::new(0),
        chooser: P1,
        choice_type: ChoiceType::DeclareAttackers,
        reason: ChoiceReason {
            cr: "CR 508.1".to_owned(),
            source: None,
        },
        min: 0,
        max: 8,
        hidden: false,
        reveal_to: Vec::new(),
        default_on_timeout: ChoiceResponse::SubmitAttackers {
            attacks: Vec::new(),
        },
        options: ChoiceOptions::Enumerated(Vec::new()),
        payload,
    }
}

fn submit(pairs: &[(u64, ChoiceTarget)]) -> ChoiceResponse {
    ChoiceResponse::SubmitAttackers {
        attacks: pairs.iter().map(|&(c, t)| (oid(c), t)).collect(),
    }
}

/// REQ-TURN-002 (CR 508.1a, 508.1b, 506.3, 310.9b, 802.3): three players with a planeswalker
/// and a battle: the payload lists each eligible attacker with players then permanents, and the
/// maximum; a `SubmitAttackers` from a legal declaration validates, one naming an unlisted target
/// or an ineligible creature does not.
#[test]
fn req_turn_002_payload_three_players() {
    // CR 508.1a, CR 508.1b, CR 506.3, CR 310.9b, CR 802.3
    let h = Host::new(3)
        .ready(&[3, 1])
        .cand(Cand::ready(2).tapped())
        .pw(50, 2)
        .pw(51, 1)
        .battle(60, 3)
        .battle(61, 1)
        .goad(3, &[2]);
    let opts = attack_options(&h);
    let payload = declare_attackers_payload(&opts);
    let targets = vec![
        ChoiceTarget::Player(P2),
        ChoiceTarget::Player(P3),
        ChoiceTarget::Object(oid(50)),
        ChoiceTarget::Object(oid(60)),
    ];
    assert_eq!(
        payload,
        ChoicePayload::DeclareAttackers {
            attackers: vec![(oid(1), targets.clone()), (oid(3), targets)],
            max_requirements: 2,
        }
    );
    assert_eq!(max_requirements(&h), 2);
    let req = request_of(payload);
    let legal = decl(&[(1, to(60)), (3, tp(3))]);
    assert_eq!(check_declaration(&h, &legal), Ok(2));
    let answer = submit(&[
        (1, ChoiceTarget::Object(oid(60))),
        (3, ChoiceTarget::Player(P3)),
    ]);
    assert_eq!(req.validate(&answer), Ok(()));
    assert!(
        req.validate(&submit(&[(1, ChoiceTarget::Object(oid(51)))]))
            .is_err()
    );
    assert!(
        req.validate(&submit(&[(1, ChoiceTarget::Player(P1))]))
            .is_err()
    );
    assert!(
        req.validate(&submit(&[(2, ChoiceTarget::Player(P2))]))
            .is_err()
    );
}

// ---------------------------------------------------------------------------------------------
// 10. apply_protector_changes (S9)
// ---------------------------------------------------------------------------------------------

fn board() -> Permanents {
    let mut p = Permanents::new();
    for id in [1, 2, 3, 4, 60, 61, 62] {
        p.enter(oid(id), P1, 1).expect("enters");
    }
    p.set_attack(oid(1), PermAttack::Attacking(Some(to(60))))
        .expect("attacks");
    p.set_attack(oid(2), PermAttack::Attacking(Some(to(60))))
        .expect("attacks");
    p.set_attack(oid(3), PermAttack::Attacking(Some(tp(2))))
        .expect("attacks");
    p.set_attack(oid(4), PermAttack::Attacking(Some(to(61))))
        .expect("attacks");
    p
}

fn attack(p: &Permanents, id: u64) -> PermAttack {
    p.get(oid(id)).expect("held").combat().attack
}

/// REQ-TURN-002 (CR 506.4, 506.4c): a battle whose protector changed is removed from combat: its
/// two attackers keep attacking nothing; an unattacked battle in the list and battles not in the
/// list are untouched.
#[test]
fn req_turn_002_protector_change_removes_battle() {
    // CR 506.4, CR 506.4c
    let mut p = board();
    apply_protector_changes(&mut p, &[(oid(62), P3), (oid(60), P3)]).expect("applies");
    assert_eq!(attack(&p, 1), PermAttack::Attacking(None));
    assert_eq!(attack(&p, 2), PermAttack::Attacking(None));
    assert_eq!(attack(&p, 3), PermAttack::Attacking(Some(tp(2))));
    assert_eq!(attack(&p, 4), PermAttack::Attacking(Some(to(61))));
    let b60 = p.get(oid(60)).expect("held").combat();
    assert!(b60.removed_from_combat, "CR 506.4");
    assert_eq!(b60.attack, PermAttack::NotAttacking);
    assert!(!p.get(oid(62)).expect("held").combat().removed_from_combat);
    assert!(!p.get(oid(61)).expect("held").combat().removed_from_combat);
}

/// REQ-TURN-002 (CR 506.4): an empty list changes nothing.
#[test]
fn req_turn_002_protector_change_empty_noop() {
    // CR 506.4
    let mut p = board();
    let before = p.clone();
    apply_protector_changes(&mut p, &[]).expect("applies");
    assert_eq!(p, before);
}

/// REQ-TURN-002 (CR 506.4, R12): an attacked battle id the container does not hold is an error,
/// not a panic.
#[test]
fn req_turn_002_protector_change_unknown_battle_errs() {
    // CR 506.4
    let mut p = board();
    p.set_attack(oid(3), PermAttack::Attacking(Some(to(99))))
        .expect("attacks");
    assert!(apply_protector_changes(&mut p, &[(oid(99), P3)]).is_err());
}
