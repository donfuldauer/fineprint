// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Behavioural spec tests of the combat keyword macros through the real combat seams
//! (REQ-DSL-014, REQ-TURN-002; CR 702.9b, 702.17b, 702.111b, 509.1b, 702.16f, 702.16j, 702.3b,
//! 702.10b, 302.6, 702.20b, 508.1f, 702.7b, 702.4b, 510.4, 702.2c, 702.19b, 702.19c, 702.19g,
//! 702.15b, 120.3f, 702.15e). Black-box: written from the #70 FP-068 Independent Tester brief.
//!
//! Every host here is built from the macros' real expansions: the RULE nodes become real
//! `RuleEffect`s of the object (support `World`), the `BlockHost` / `AttackHost` selector
//! callbacks evaluate the generated selectors, and `CombatantFacts` / `AttackCandidate` flags
//! come from the expansion's `KeywordFacts`. Synthetic creatures only (R5).

#[path = "spec_keywords_support.rs"]
mod kw;

#[path = "spec_combat_attack_support.rs"]
mod attack_support;

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::hash::Digest;
use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_core::choice::{ChoiceContext, ChoiceSession, Interrupt, Status};
use fineprint_core::combat::{
    AttackCandidate, AttackHost, AttackIllegal, AttackOutcome, Attacked, BlockCandidate,
    BlockDeclaration, BlockHost, BlockIllegal, CombatantFacts, DamageHost, DamageStep, Declaration,
    Trample, begin_damage, check_assignment, check_block_declaration, check_declaration,
    declare_attackers, lethal_floor, participants,
};
use fineprint_core::events::DamageTarget;
use fineprint_core::layers::{RuleEntry, RuleSet};
use fineprint_core::permanent::AttackTarget;
use fineprint_core::txn::{Transactional, Transactions};
use fineprint_dsl::ability::RuleKind;
use kw::*;
use serde_json::json;

fn oid(n: u64) -> ObjectId {
    ObjectId::new(n)
}

// ---------------------------------------------------------------------------------------------
// The block host
// ---------------------------------------------------------------------------------------------

/// P1 attacks with `attackers`; P2 declares blockers among its creatures.
struct Blocks {
    w: World,
    attackers: Vec<u64>,
}

impl BlockHost for Blocks {
    fn rule_set(&self) -> &RuleSet {
        &self.w.set
    }

    fn defending_player(&self) -> PlayerId {
        KP2
    }

    fn candidates(&self) -> Vec<BlockCandidate> {
        self.w
            .objs
            .values()
            .filter(|o| o.controller == KP2 && o.types.contains("Creature"))
            .map(|o| BlockCandidate {
                id: oid(o.id),
                tapped: false,
                is_battle: false,
            })
            .collect()
    }

    fn attackers(&self) -> Vec<ObjectId> {
        self.attackers.iter().map(|&a| oid(a)).collect()
    }

    fn blocker_matches(&self, entry: &RuleEntry, blocker: ObjectId) -> bool {
        self.w.entry_selects(entry, "blockers", blocker.get())
    }

    fn attacker_matches(&self, entry: &RuleEntry, attacker: ObjectId) -> bool {
        self.w.entry_selects(entry, "attackers", attacker.get())
    }

    fn pair_matches(&self, entry: &RuleEntry, blocker: ObjectId, _attacker: ObjectId) -> bool {
        self.w.entry_selects(entry, "blockedOnlyBy", blocker.get())
    }
}

fn blocks(objs: Vec<Obj>, attackers: &[u64]) -> Blocks {
    Blocks {
        w: World::new(objs),
        attackers: attackers.to_vec(),
    }
}

/// A block declaration from `(blocker, attackers)` pairs.
fn bd(pairs: &[(u64, &[u64])]) -> BlockDeclaration {
    pairs
        .iter()
        .map(|(b, a)| (oid(*b), a.iter().map(|&x| oid(x)).collect::<BTreeSet<_>>()))
        .collect()
}

fn block_ok(h: &Blocks, pairs: &[(u64, &[u64])]) -> bool {
    check_block_declaration(h, &bd(pairs)).is_ok()
}

fn block_restricted(h: &Blocks, pairs: &[(u64, &[u64])]) -> bool {
    matches!(
        check_block_declaration(h, &bd(pairs)),
        Err(BlockIllegal::RestrictionDisobeyed(_))
    )
}

// ---------------------------------------------------------------------------------------------
// FLYING, REACH, MENACE, PROTECTION (blocking)
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-014 (CR 702.9b, 509.1b): a flier can be blocked by a flier or a reach creature, not
/// by a creature with neither; not blocking it at all is legal.
#[test]
fn flying_blocked_only_by_flying_or_reach() {
    // CR 702.9b, CR 509.1b
    let h = blocks(
        vec![
            Obj::creature(1, KP1, 2, 2).kw(&["FLYING"]),
            Obj::creature(10, KP2, 2, 2).kw(&["FLYING"]),
            Obj::creature(11, KP2, 2, 2).kw(&["REACH"]),
            Obj::creature(12, KP2, 2, 2),
        ],
        &[1],
    );
    assert!(block_ok(&h, &[(10, &[1])]), "a flier blocks a flier");
    assert!(
        block_ok(&h, &[(11, &[1])]),
        "a reach creature blocks a flier"
    );
    assert!(
        block_restricted(&h, &[(12, &[1])]),
        "neither flying nor reach"
    );
    assert!(block_restricted(&h, &[(10, &[1]), (12, &[1])]));
    assert!(block_ok(&h, &[(10, &[1]), (11, &[1])]));
    assert!(block_ok(&h, &[]));
}

/// REQ-DSL-014 (CR 702.9b): "A creature with flying can block a creature with or without
/// flying"; the flier's restriction is its own (a plain attacker next to it is unrestricted).
#[test]
fn flying_creature_can_block_non_flier() {
    // CR 702.9b
    let h = blocks(
        vec![
            Obj::creature(1, KP1, 2, 2).kw(&["FLYING"]),
            Obj::creature(2, KP1, 2, 2),
            Obj::creature(10, KP2, 2, 2).kw(&["FLYING"]),
            Obj::creature(12, KP2, 2, 2),
        ],
        &[1, 2],
    );
    assert!(block_ok(&h, &[(10, &[2])]), "a flier blocks a non-flier");
    assert!(
        block_ok(&h, &[(12, &[2])]),
        "flying restricts only its own creature"
    );
}

/// REQ-DSL-014 (CR 702.17b): a reach creature can block a flier; reach alone restricts nothing
/// (an attacking reach creature can be blocked by anything) and adds no node of its own.
#[test]
fn reach_can_block_flier() {
    // CR 702.17b, CR 702.9b
    let h = blocks(
        vec![
            Obj::creature(1, KP1, 2, 2).kw(&["FLYING"]),
            Obj::creature(3, KP1, 2, 2).kw(&["REACH"]),
            Obj::creature(11, KP2, 1, 4).kw(&["REACH"]),
            Obj::creature(12, KP2, 2, 2),
        ],
        &[1, 3],
    );
    assert!(block_ok(&h, &[(11, &[1])]));
    assert!(block_ok(&h, &[(12, &[3])]), "reach is not evasion");
    assert!(block_ok(&h, &[(11, &[3])]));
    let e = expand(&bare("REACH"));
    assert!(e.rules().is_empty(), "REACH has no restriction node");
    assert_eq!(e.facts, no_facts());
}

/// REQ-DSL-014 (CR 702.111b, 509.1b): a menace creature can't be blocked by one creature; two
/// (or more) is legal; not blocking is legal.
#[test]
fn menace_one_blocker_illegal_two_legal() {
    // CR 702.111b, CR 509.1b
    let h = blocks(
        vec![
            Obj::creature(1, KP1, 3, 3).kw(&["MENACE"]),
            Obj::creature(2, KP1, 3, 3),
            Obj::creature(12, KP2, 2, 2),
            Obj::creature(13, KP2, 2, 2),
            Obj::creature(14, KP2, 2, 2),
        ],
        &[1, 2],
    );
    assert!(block_restricted(&h, &[(12, &[1])]), "one blocker");
    assert!(block_ok(&h, &[(12, &[1]), (13, &[1])]), "two blockers");
    assert!(block_ok(&h, &[(12, &[1]), (13, &[1]), (14, &[1])]), "three");
    assert!(block_ok(&h, &[]));
    assert!(
        block_ok(&h, &[(12, &[2])]),
        "menace is only its own creature's"
    );
    assert!(
        block_restricted(&h, &[(12, &[1]), (13, &[2])]),
        "the other attacker's blocker does not count"
    );
}

/// REQ-DSL-014 (CR 702.16f): an attacking creature with protection from a quality can't be
/// blocked by creatures with that quality; other blockers and other attackers are unaffected.
#[test]
fn protection_cant_be_blocked_by_quality() {
    // CR 702.16f, CR 509.1b
    let h = blocks(
        vec![
            Obj::creature(1, KP1, 2, 2).kwp("PROTECTION", json!({"from": [q_black()]})),
            Obj::creature(3, KP1, 2, 2),
            Obj::creature(20, KP2, 2, 2).color("black"),
            Obj::creature(21, KP2, 2, 2).color("red"),
        ],
        &[1, 3],
    );
    assert!(block_restricted(&h, &[(20, &[1])]), "a black blocker");
    assert!(block_ok(&h, &[(21, &[1])]), "a red blocker");
    assert!(block_ok(&h, &[(20, &[3])]), "the unprotected attacker");
}

/// REQ-DSL-014 (CR 702.16j, 702.16g): protection from everything can't be blocked at all; two
/// qualities behave as two protections (each bars its own blockers).
#[test]
fn protection_from_everything_and_two_qualities_block() {
    // CR 702.16j, CR 702.16g
    let h = blocks(
        vec![
            Obj::creature(1, KP1, 2, 2).kwp("PROTECTION", json!({"from": "EVERYTHING"})),
            Obj::creature(2, KP1, 2, 2).kwp("PROTECTION", json!({"from": [q_black(), q_red()]})),
            Obj::creature(20, KP2, 2, 2).color("black"),
            Obj::creature(21, KP2, 2, 2).color("red"),
            Obj::creature(22, KP2, 2, 2).color("green"),
        ],
        &[1, 2],
    );
    for b in [20, 21, 22] {
        assert!(
            block_restricted(&h, &[(b, &[1])]),
            "everything: blocker {b}"
        );
    }
    assert!(block_restricted(&h, &[(20, &[2])]));
    assert!(block_restricted(&h, &[(21, &[2])]));
    assert!(block_ok(&h, &[(22, &[2])]));
}

// ---------------------------------------------------------------------------------------------
// The attack host
// ---------------------------------------------------------------------------------------------

/// P1 attacks P2. `since`: controlled continuously since the turn began (CR 302.6).
struct Attacks {
    w: World,
    cands: Vec<(u64, bool)>,
    /// Feed the DEFENDER fact into `has_defender` (the fact route).
    defender_fact: bool,
}

impl AttackHost for Attacks {
    fn rule_set(&self) -> &RuleSet {
        &self.w.set
    }

    fn attacking_player(&self) -> PlayerId {
        KP1
    }

    fn candidates(&self) -> Vec<AttackCandidate> {
        self.cands
            .iter()
            .map(|&(id, since)| {
                let f = self.w.facts(id);
                AttackCandidate {
                    id: oid(id),
                    tapped: false,
                    is_battle: false,
                    // CR 702.10b: the HASTE_AS_THOUGH node selecting this creature.
                    has_haste: self
                        .w
                        .any_entry_selects(RuleKind::HasteAsThough, "objects", id),
                    controlled_since_turn_began: since,
                    has_defender: self.defender_fact && f.defender,
                    has_vigilance: f.vigilance,
                }
            })
            .collect()
    }

    fn defending_players(&self) -> BTreeSet<PlayerId> {
        [KP2].into_iter().collect()
    }

    fn planeswalkers(&self) -> Vec<(ObjectId, PlayerId)> {
        Vec::new()
    }

    fn battles(&self) -> Vec<(ObjectId, PlayerId)> {
        Vec::new()
    }

    fn goaded_by(&self, _creature: ObjectId) -> BTreeSet<PlayerId> {
        BTreeSet::new()
    }

    fn attacker_matches(&self, entry: &RuleEntry, creature: ObjectId) -> bool {
        self.w.entry_selects(entry, "attackers", creature.get())
    }

    fn target_matches(&self, _entry: &RuleEntry, _c: ObjectId, _t: AttackTarget) -> bool {
        true
    }
}

fn attack(h: &Attacks, ids: &[u64]) -> Result<u64, AttackIllegal> {
    let d: Declaration = ids
        .iter()
        .map(|&c| (oid(c), AttackTarget::Player(KP2)))
        .collect();
    check_declaration(h, &d)
}

/// REQ-DSL-014 (CR 702.3b): a creature with defender can't attack (the expansion's
/// ATTACK_RESTRICTION node and its fact both registered); a plain creature can.
#[test]
fn defender_cant_attack() {
    // CR 702.3b
    let h = Attacks {
        w: World::new(vec![
            Obj::creature(1, KP1, 0, 4).kw(&["DEFENDER"]),
            Obj::creature(2, KP1, 2, 2),
        ]),
        cands: vec![(1, true), (2, true)],
        defender_fact: true,
    };
    assert!(attack(&h, &[1]).is_err());
    assert!(attack(&h, &[1, 2]).is_err());
    assert_eq!(attack(&h, &[2]), Ok(0));
    assert!(expand(&bare("DEFENDER")).facts.defender);
}

/// REQ-DSL-014 (CR 702.3b): each route alone bars the attack: the ATTACK_RESTRICTION node
/// (fact not fed) and the `defender` fact (node not registered).
#[test]
fn defender_each_route_alone_bars_attack() {
    // CR 702.3b
    let objs = vec![Obj::creature(1, KP1, 0, 4).kw(&["DEFENDER"])];
    let rule_only = Attacks {
        w: World::new(objs.clone()),
        cands: vec![(1, true)],
        defender_fact: false,
    };
    assert!(
        matches!(
            attack(&rule_only, &[1]),
            Err(AttackIllegal::RestrictionDisobeyed(_))
        ),
        "{:?}",
        attack(&rule_only, &[1])
    );
    let fact_only = Attacks {
        w: World::filtered(objs, |k| k != RuleKind::AttackRestriction),
        cands: vec![(1, true)],
        defender_fact: true,
    };
    assert_eq!(
        attack(&fact_only, &[1]),
        Err(AttackIllegal::NotEligible(oid(1)))
    );
}

/// REQ-DSL-014 (CR 702.10b, 302.6): a creature not controlled continuously since its
/// controller's turn began can attack only with haste.
#[test]
fn haste_can_attack_without_continuous_control() {
    // CR 702.10b, CR 302.6
    let h = Attacks {
        w: World::new(vec![
            Obj::creature(3, KP1, 2, 1).kw(&["HASTE"]),
            Obj::creature(4, KP1, 2, 1),
            Obj::creature(5, KP1, 2, 1),
        ]),
        cands: vec![(3, false), (4, false), (5, true)],
        defender_fact: true,
    };
    assert_eq!(attack(&h, &[3]), Ok(0), "haste");
    assert_eq!(attack(&h, &[4]), Err(AttackIllegal::NotEligible(oid(4))));
    assert_eq!(attack(&h, &[3, 5]), Ok(0));
    // The node is the creature's own: it selects only its source.
    assert!(h.w.any_entry_selects(RuleKind::HasteAsThough, "objects", 3));
    assert!(!h.w.any_entry_selects(RuleKind::HasteAsThough, "objects", 4));
}

// ---------------------------------------------------------------------------------------------
// VIGILANCE through declare_attackers
// ---------------------------------------------------------------------------------------------

#[derive(Debug)]
struct Run {
    result: Result<AttackOutcome, Interrupt>,
}

type Proc =
    Box<dyn Fn(&mut attack_support::Game, &mut ChoiceContext<'_>) -> Result<Run, Interrupt>>;

fn procedure(d: Declaration) -> Proc {
    Box::new(move |state, ctx| {
        let mut txn = Transactions::new(state.clone());
        let result = declare_attackers(&mut txn, ctx, &d);
        if let Err(Interrupt::Pending(p)) = result {
            return Err(Interrupt::Pending(p));
        }
        *state = txn.state().clone();
        Ok(Run { result })
    })
}

/// REQ-DSL-014 (CR 702.20b, 508.1f): attacking taps a creature unless it has vigilance; the
/// vigilance flag is the expansion's fact.
#[test]
fn vigilance_attacking_does_not_tap() {
    // CR 702.20b, CR 508.1f
    let vig = expand(&bare("VIGILANCE")).facts;
    let plain = expand(&bare("FLYING")).facts;
    assert!(vig.vigilance);
    assert!(!plain.vigilance);
    let mut c1 = attack_support::Cand::ready(1);
    c1.vigilance = vig.vigilance;
    let mut c2 = attack_support::Cand::ready(2);
    c2.vigilance = plain.vigilance;
    let game = attack_support::Game::new(attack_support::Host::new(2).cand(c1).cand(c2));
    let d: Declaration = [
        (oid(1), AttackTarget::Player(KP2)),
        (oid(2), AttackTarget::Player(KP2)),
    ]
    .into_iter()
    .collect();
    let s = ChoiceSession::start(game, procedure(d)).expect("starts");
    let (g, run) = match s.status() {
        Status::Done { state, output } => (state.clone(), output),
        Status::Pending(p) => panic!("unexpected request {:?}", p.choice_type),
    };
    match &run.result {
        Ok(AttackOutcome::Declared { tapped }) => assert_eq!(tapped, &vec![oid(2)]),
        other => panic!("expected Declared, got {other:?}"),
    }
    assert_eq!(g.tapped, [2].into_iter().collect::<BTreeSet<u64>>());
    assert!(
        g.attacking.contains_key(&1),
        "the vigilant creature attacks"
    );
    let _: Digest = g.state_hash();
}

// ---------------------------------------------------------------------------------------------
// The damage host
// ---------------------------------------------------------------------------------------------

/// P1 attacks; `blocks` maps each attacker to its blockers.
struct Fight {
    w: World,
    attackers: Vec<u64>,
    blocks: BTreeMap<u64, BTreeSet<u64>>,
    attacked: BTreeMap<u64, Attacked>,
}

impl Fight {
    fn new(objs: Vec<Obj>, attackers: &[u64], blocks: &[(u64, &[u64])]) -> Fight {
        Fight {
            w: World::new(objs),
            attackers: attackers.to_vec(),
            blocks: blocks
                .iter()
                .map(|(a, bs)| (*a, bs.iter().copied().collect()))
                .collect(),
            attacked: BTreeMap::new(),
        }
    }
}

impl DamageHost for Fight {
    fn active_player(&self) -> PlayerId {
        KP1
    }

    fn defending_players(&self) -> Vec<PlayerId> {
        vec![KP2]
    }

    fn attackers(&self) -> Vec<ObjectId> {
        self.attackers.iter().map(|&a| oid(a)).collect()
    }

    fn blockers(&self) -> Vec<ObjectId> {
        self.blocks.values().flatten().map(|&b| oid(b)).collect()
    }

    fn facts(&self, creature: ObjectId) -> Option<CombatantFacts> {
        let o = self.w.objs.get(&creature.get())?;
        if !o.types.contains("Creature") {
            return None;
        }
        let f = self.w.facts(o.id);
        Some(CombatantFacts {
            controller: o.controller,
            power: o.power,
            toughness: o.toughness,
            marked_damage: 0,
            first_strike: f.first_strike,
            double_strike: f.double_strike,
            deathtouch: f.deathtouch,
            trample: f.trample,
        })
    }

    fn attacked(&self, attacker: ObjectId) -> Attacked {
        self.attacked
            .get(&attacker.get())
            .copied()
            .unwrap_or(Attacked::Player(KP2))
    }

    fn is_blocked(&self, attacker: ObjectId) -> bool {
        self.blocks.contains_key(&attacker.get())
    }

    fn blockers_of(&self, attacker: ObjectId) -> BTreeSet<ObjectId> {
        self.blocks
            .get(&attacker.get())
            .map(|s| s.iter().map(|&b| oid(b)).collect())
            .unwrap_or_default()
    }

    fn blocking(&self, blocker: ObjectId) -> BTreeSet<ObjectId> {
        self.blocks
            .iter()
            .filter(|(_, bs)| bs.contains(&blocker.get()))
            .map(|(a, _)| oid(*a))
            .collect()
    }

    fn banding_chooser(&self, _attacker: ObjectId) -> Option<PlayerId> {
        None
    }

    fn blocks_banding(&self, _blocker: ObjectId) -> bool {
        false
    }
}

fn ids(list: &[u64]) -> BTreeSet<ObjectId> {
    list.iter().map(|&n| oid(n)).collect()
}

/// REQ-DSL-014 (CR 702.7b, 510.4): with a first striker in combat there are two damage steps;
/// only first and double strikers deal damage in the first; the rest in the second.
#[test]
fn first_strike_deals_damage_in_the_first_step_only() {
    // CR 702.7b, CR 510.4
    let h = Fight::new(
        vec![
            Obj::creature(1, KP1, 2, 2).kw(&["FIRST_STRIKE"]),
            Obj::creature(3, KP1, 2, 2),
            Obj::creature(10, KP2, 2, 2),
        ],
        &[1, 3],
        &[(1, &[10])],
    );
    let start = begin_damage(&h);
    assert!(start.two_steps);
    assert_eq!(start.first_or_double_at_start, ids(&[1]));
    assert_eq!(participants(&h, &start, DamageStep::First), ids(&[1]));
    assert_eq!(participants(&h, &start, DamageStep::Second), ids(&[3, 10]));
    // A blocking first striker too (CR 702.7b: "attacking or blocking").
    let h = Fight::new(
        vec![
            Obj::creature(4, KP1, 2, 2),
            Obj::creature(11, KP2, 2, 2).kw(&["FIRST_STRIKE"]),
        ],
        &[4],
        &[(4, &[11])],
    );
    let start = begin_damage(&h);
    assert_eq!(participants(&h, &start, DamageStep::First), ids(&[11]));
    assert_eq!(participants(&h, &start, DamageStep::Second), ids(&[4]));
}

/// REQ-DSL-014 (CR 702.4b, 510.4): a double striker deals damage in both steps; without any
/// first or double striker there is only one step and everyone deals damage in it.
#[test]
fn double_strike_deals_damage_in_both_steps() {
    // CR 702.4b, CR 510.4
    let h = Fight::new(
        vec![
            Obj::creature(1, KP1, 2, 2).kw(&["FIRST_STRIKE"]),
            Obj::creature(2, KP1, 2, 2).kw(&["DOUBLE_STRIKE"]),
            Obj::creature(3, KP1, 2, 2),
            Obj::creature(10, KP2, 2, 2),
        ],
        &[1, 2, 3],
        &[(3, &[10])],
    );
    let start = begin_damage(&h);
    assert!(start.two_steps);
    assert_eq!(participants(&h, &start, DamageStep::First), ids(&[1, 2]));
    assert_eq!(
        participants(&h, &start, DamageStep::Second),
        ids(&[2, 3, 10])
    );
    let plain = Fight::new(
        vec![Obj::creature(3, KP1, 2, 2), Obj::creature(10, KP2, 2, 2)],
        &[3],
        &[(3, &[10])],
    );
    let start = begin_damage(&plain);
    assert!(!start.two_steps);
    assert_eq!(
        participants(&plain, &start, DamageStep::Only),
        ids(&[3, 10])
    );
    let f = expand(&bare("DOUBLE_STRIKE")).facts;
    assert!(f.double_strike && !f.first_strike);
}

/// One attacker's assignment.
fn assign(
    attacker: u64,
    pairs: &[(DamageTarget, u64)],
) -> BTreeMap<ObjectId, Vec<(DamageTarget, u64)>> {
    [(oid(attacker), pairs.to_vec())].into_iter().collect()
}

fn to_obj(n: u64) -> DamageTarget {
    DamageTarget::Object(oid(n))
}

fn to_player(p: PlayerId) -> DamageTarget {
    DamageTarget::Player(p)
}

/// REQ-DSL-014 (CR 702.2c, 702.19b): any nonzero damage from a deathtouch source is lethal for
/// the trample excess: 1 to a 4-toughness blocker lets the rest go to the player.
#[test]
fn deathtouch_one_damage_is_lethal_for_assignment() {
    // CR 702.2c, CR 702.19b
    let dt = expand(&bare("DEATHTOUCH")).facts;
    assert!(dt.deathtouch);
    assert_eq!(lethal_floor(4, 0, 0, dt.deathtouch), 1);
    assert_eq!(lethal_floor(4, 0, 0, no_facts().deathtouch), 4);
    let objs = |kws: &[&str]| {
        vec![
            Obj::creature(1, KP1, 3, 3).kw(kws),
            Obj::creature(10, KP2, 4, 4),
        ]
    };
    let a = assign(1, &[(to_obj(10), 1), (to_player(KP2), 2)]);
    let h = Fight::new(objs(&["DEATHTOUCH", "TRAMPLE"]), &[1], &[(1, &[10])]);
    assert_eq!(check_assignment(&h, &a), Ok(()));
    let h = Fight::new(objs(&["TRAMPLE"]), &[1], &[(1, &[10])]);
    assert_eq!(
        check_assignment(&h, &a),
        Err(fineprint_core::combat::DamageIllegal::TrampleFloorNotMet(
            oid(1)
        ))
    );
}

/// REQ-DSL-014 (CR 702.19b): a trampler assigns lethal damage to its blocker and the excess to
/// the player; without trample nothing goes to the player; less than lethal blocks the excess.
#[test]
fn trample_excess_goes_to_player() {
    // CR 702.19b, CR 510.1c
    let objs = |kws: &[&str]| {
        vec![
            Obj::creature(1, KP1, 5, 5).kw(kws),
            Obj::creature(10, KP2, 2, 2),
        ]
    };
    let excess = assign(1, &[(to_obj(10), 2), (to_player(KP2), 3)]);
    let short = assign(1, &[(to_obj(10), 1), (to_player(KP2), 4)]);
    let all_blocker = assign(1, &[(to_obj(10), 5)]);
    let h = Fight::new(objs(&["TRAMPLE"]), &[1], &[(1, &[10])]);
    assert_eq!(h.w.facts(1).trample, Trample::Trample);
    assert_eq!(check_assignment(&h, &excess), Ok(()));
    assert!(check_assignment(&h, &short).is_err());
    assert_eq!(check_assignment(&h, &all_blocker), Ok(()));
    let h = Fight::new(objs(&[]), &[1], &[(1, &[10])]);
    assert!(check_assignment(&h, &excess).is_err(), "no trample");
    assert_eq!(check_assignment(&h, &all_blocker), Ok(()));
}

/// REQ-DSL-014 (CR 702.19c): trample over planeswalkers attacking a planeswalker may assign the
/// excess beyond the blocker's lethal damage and the planeswalker's loyalty to its controller;
/// plain trample may not.
#[test]
fn trample_over_planeswalkers_variant() {
    // CR 702.19c, CR 702.19b
    let over = json!({"overPlaneswalkers": true});
    let a = assign(1, &[(to_obj(10), 2), (to_obj(50), 2), (to_player(KP2), 2)]);
    let mk = |o: Obj| {
        let mut h = Fight::new(
            vec![
                o,
                Obj::creature(10, KP2, 2, 2),
                Obj::thing(50, KP2, &["Planeswalker"]),
            ],
            &[1],
            &[(1, &[10])],
        );
        h.attacked.insert(
            1,
            Attacked::Planeswalker {
                id: oid(50),
                loyalty: 2,
                controller: KP2,
            },
        );
        h
    };
    let h = mk(Obj::creature(1, KP1, 6, 6).kwp("TRAMPLE", over.clone()));
    assert_eq!(h.w.facts(1).trample, Trample::OverPlaneswalkers);
    assert_eq!(check_assignment(&h, &a), Ok(()));
    let h = mk(Obj::creature(1, KP1, 6, 6).kw(&["TRAMPLE"]));
    assert!(
        check_assignment(&h, &a).is_err(),
        "plain trample: 702.19c does not apply"
    );
    let e = expand(&inst("a1", "TRAMPLE", Some(over)));
    let r = rules_of(&e, RuleKind::DamageAssignment);
    assert_eq!(r.len(), 1);
    assert_eq!(
        r[0].params.get("assignment"),
        Some(&json!("TRAMPLE_OVER_PLANESWALKERS"))
    );
}

/// REQ-DSL-014 (CR 702.19g): multiple instances of trample (or of trample over planeswalkers)
/// are redundant.
#[test]
fn trample_multiple_instances_are_redundant() {
    // CR 702.19g
    let r = registry();
    let one = r.expand_all(&[bare("TRAMPLE")]).expect("expands");
    let two = r
        .expand_all(&[inst("a1", "TRAMPLE", None), inst("a1", "TRAMPLE", None)])
        .expect("expands");
    assert_eq!(one, two);
    let over = || inst("a1", "TRAMPLE", Some(json!({"overPlaneswalkers": true})));
    assert_eq!(
        r.expand_all(&[over()]).expect("expands"),
        r.expand_all(&[over(), over()]).expect("expands")
    );
    assert_eq!(one.facts.trample, Trample::Trample);
    assert_eq!(rules_of(&one, RuleKind::DamageAssignment).len(), 1);
}

// ---------------------------------------------------------------------------------------------
// LIFELINK
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-014 (CR 702.15b, 120.3f, 702.15e): lifelink is the `lifelink` damage-dealt fact and
/// nothing else.
///
/// GAP: no public seam applies the results of damage yet (combat damage module docs: "the
/// results of damage (lifelink, ...)" are out of scope; `DamageState::deal_combat_damage` is the
/// host's), so "gains that much life" (CR 702.15b, 120.3f) and "separate life gain events for
/// separate sources" (CR 702.15e) cannot be driven through the engine. The strongest check is
/// that the expansion sets exactly the fact the damage-results consumer will read, per source.
#[test]
fn lifelink_is_the_damage_fact() {
    // CR 702.15b, CR 120.3f, CR 702.15e
    let e = expand(&bare("LIFELINK"));
    assert!(e.facts.lifelink);
    assert!(e.abilities.is_empty());
    let want = fineprint_core::keywords::KeywordFacts {
        lifelink: true,
        ..no_facts()
    };
    assert_eq!(e.facts, want);
    // Two sources: each source's own facts carry the flag (per-source events, CR 702.15e).
    let w = World::new(vec![
        Obj::creature(1, KP1, 2, 2).kw(&["LIFELINK"]),
        Obj::creature(2, KP1, 3, 3).kw(&["LIFELINK"]),
        Obj::creature(3, KP1, 3, 3),
    ]);
    assert!(w.facts(1).lifelink && w.facts(2).lifelink && !w.facts(3).lifelink);
}
