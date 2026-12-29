// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// The expanded keyword nodes passed through the real engine consumers (REQ-DSL-014): the block
// solver reads EVASION and BLOCK_RESTRICTION, the attack solver ATTACK_RESTRICTION and the
// candidate facts, the casting procedure TARGETING_RULE, trigger detection the ward trigger and
// the damage assigner the deathtouch fact. Synthetic creatures with plain ids and a toy
// selector evaluator over synthetic keywords and colors (R5: no card data).

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::hash::{Digest, sha256};
use fineprint_base::ids::{EffectId, ObjectId, PlayerId, Timestamp};
use fineprint_dsl::ability::{EventKind, FilterValue, RuleKind, RuleModification, Trigger};
use fineprint_dsl::expr::{
    ObjectSelectorAST, PlayerGroup, PlayerSelectorAST, PredicateAST, ReferenceAST, WordRef,
};
use serde_json::{Value, json};

use super::Expansion;
use super::test_support::{expand, kw};
use crate::casting::{
    AnnounceOutcome, CastKind, CastRequest, CastState, CostChoice, CostSpec, ModeSpec, Proposal,
    TargetSlotSpec, announce,
};
use crate::choice::{ChoiceContext, ChoicePayload, ChoiceSession, ChoiceTarget, Status};
use crate::combat::damage::lethal_floor;
use crate::combat::{
    AttackCandidate, AttackHost, AttackIllegal, BlockCandidate, BlockDeclaration, BlockHost,
    BlockIllegal, Declaration, check_block_declaration, check_declaration,
};
use crate::layers::{
    EffectOrigin, PlayerAffected, PostLayerEffects, PostLayerEnvironment, RuleEffect, RuleEntry,
    RuleSet, build_rule_set,
};
use crate::memory::MemoryTable;
use crate::permanent::AttackTarget;
use crate::triggers::{
    EventField, StateView, TriggerEnv, TriggerEvent, TriggerRegistration, detect,
};
use crate::txn::Transactional;

fn p(n: u64) -> PlayerId {
    PlayerId::new(n)
}

fn o(n: u64) -> ObjectId {
    ObjectId::new(n)
}

/// The player a `{"ref":"CHOSEN"}` player selector names in these tests.
const CHOSEN_PLAYER: u64 = 2;

// ---------------------------------------------------------------------------------------------
// A toy world and selector evaluator
// ---------------------------------------------------------------------------------------------

/// Synthetic objects: keywords, colors and controller of each.
#[derive(Clone, Debug, Default)]
struct World {
    keywords: BTreeMap<ObjectId, BTreeSet<String>>,
    colors: BTreeMap<ObjectId, BTreeSet<String>>,
    controller: BTreeMap<ObjectId, PlayerId>,
}

impl World {
    fn add(mut self, id: u64, controller: u64, keywords: &[&str], colors: &[&str]) -> World {
        self.keywords
            .insert(o(id), keywords.iter().map(|s| (*s).to_owned()).collect());
        self.colors
            .insert(o(id), colors.iter().map(|s| (*s).to_owned()).collect());
        self.controller.insert(o(id), p(controller));
        self
    }

    /// The players a player selector names (toy: CHOSEN is player 2, ALL_PLAYERS all).
    fn players(sel: &PlayerSelectorAST) -> Vec<PlayerId> {
        match sel {
            PlayerSelectorAST::Ref(ReferenceAST::Chosen { .. }) => vec![p(CHOSEN_PLAYER)],
            PlayerSelectorAST::Players(PlayerGroup::AllPlayers) => vec![p(1), p(2)],
            _ => Vec::new(),
        }
    }

    fn pred(&self, pr: &PredicateAST, obj: ObjectId) -> bool {
        match pr {
            PredicateAST::And(cs) => cs.iter().all(|c| self.pred(c, obj)),
            PredicateAST::Or(cs) => cs.iter().any(|c| self.pred(c, obj)),
            PredicateAST::Not(c) => !self.pred(c, obj),
            PredicateAST::IsCreature => true,
            PredicateAST::HasKeyword { keyword } => {
                self.keywords.get(&obj).is_some_and(|k| k.contains(keyword))
            }
            PredicateAST::HasColor {
                value: WordRef::Name(c),
            } => self.colors.get(&obj).is_some_and(|k| k.contains(c)),
            // Toy: owner = controller.
            PredicateAST::ControlledBy { player } | PredicateAST::OwnedBy { player } => self
                .controller
                .get(&obj)
                .is_some_and(|c| World::players(player).contains(c)),
            _ => false,
        }
    }

    /// Whether the selector JSON `sel` (of an entry whose source is `source`) selects `obj`.
    fn selects(&self, sel: Option<&Value>, source: Option<ObjectId>, obj: ObjectId) -> bool {
        let Some(sel) = sel else { return false };
        match serde_json::from_value::<ObjectSelectorAST>(sel.clone()) {
            Ok(ObjectSelectorAST::Ref(ReferenceAST::SelfRef)) => source == Some(obj),
            Ok(ObjectSelectorAST::Filter(f)) => {
                f.predicate.as_ref().is_none_or(|pr| self.pred(pr, obj))
            }
            _ => false,
        }
    }
}

/// Two players; every player selector matches.
struct Env;

impl PostLayerEnvironment for Env {
    fn players(&self) -> Vec<PlayerId> {
        vec![p(1), p(2)]
    }

    fn matches_player(
        &self,
        _selector: &PlayerSelectorAST,
        _controller: PlayerId,
        _source: Option<ObjectId>,
        _candidate: PlayerId,
    ) -> bool {
        true
    }
}

/// The rule set of the RULE nodes of `keyed` (source object, controller, expansion), each rule
/// modified by `bind` (the instantiation step), applying to both players, timestamps in order.
fn rule_set(
    keyed: &[(u64, u64, Expansion)],
    bind: impl Fn(u64, &RuleModification) -> RuleModification,
) -> RuleSet {
    let mut reg = PostLayerEffects::new();
    let mut n = 0u64;
    for (source, controller, e) in keyed {
        for r in e.rules() {
            n += 1;
            reg.register_rule(
                EffectId::new(n),
                RuleEffect {
                    source: Some(o(*source)),
                    controller: p(*controller),
                    timestamp: Timestamp::new(n),
                    origin: EffectOrigin::Static { granted_at: None },
                    players: PlayerAffected::Fixed([p(1), p(2)].into_iter().collect()),
                    modification: bind(*source, r),
                },
            )
            .expect("register");
        }
    }
    build_rule_set(&reg, &Env)
}

fn unbound(_: u64, r: &RuleModification) -> RuleModification {
    r.clone()
}

// ---------------------------------------------------------------------------------------------
// Block solver: EVASION (flying, reach, menace) and BLOCK_RESTRICTION (protection)
// ---------------------------------------------------------------------------------------------

/// The block seam over a toy world; player 2 defends with every untapped creature it controls.
struct Blocks {
    world: World,
    rules: RuleSet,
    attackers: Vec<ObjectId>,
}

impl BlockHost for Blocks {
    fn rule_set(&self) -> &RuleSet {
        &self.rules
    }

    fn defending_player(&self) -> PlayerId {
        p(2)
    }

    fn candidates(&self) -> Vec<BlockCandidate> {
        self.world
            .controller
            .iter()
            .filter(|(_, c)| **c == p(2))
            .map(|(id, _)| BlockCandidate {
                id: *id,
                tapped: false,
                is_battle: false,
            })
            .collect()
    }

    fn attackers(&self) -> Vec<ObjectId> {
        self.attackers.clone()
    }

    fn blocker_matches(&self, entry: &RuleEntry, blocker: ObjectId) -> bool {
        self.world.selects(
            entry.modification.params.get("blockers"),
            entry.source,
            blocker,
        )
    }

    fn attacker_matches(&self, entry: &RuleEntry, attacker: ObjectId) -> bool {
        self.world.selects(
            entry.modification.params.get("attackers"),
            entry.source,
            attacker,
        )
    }

    fn pair_matches(&self, entry: &RuleEntry, blocker: ObjectId, _attacker: ObjectId) -> bool {
        self.world.selects(
            entry.modification.params.get("blockedOnlyBy"),
            entry.source,
            blocker,
        )
    }
}

/// The block-legality verdict of `blocks` (blocker, attacker) pairs.
fn blocks(host: &Blocks, pairs: &[(u64, u64)]) -> Result<u64, BlockIllegal> {
    let mut d = BlockDeclaration::new();
    for &(b, a) in pairs {
        d.entry(o(b)).or_default().insert(o(a));
    }
    check_block_declaration(host, &d)
}

/// The synthetic board: attacker 11 `test.flier_2_2` (flying), 12 `test.brute_3_2` (menace),
/// 13 `test.knight_2_2` (protection from test_red), 14 `test.saint_1_1` (protection from
/// everything), 15 `test.envoy_1_1` (protection from the chosen player 2), 16
/// `test.plain_2_2`; blockers of player 2: 1 plain, 2 flier, 3 reach, 4 test_red.
fn board() -> Blocks {
    let world = World::default()
        .add(11, 1, &["FLYING"], &[])
        .add(12, 1, &["MENACE"], &[])
        .add(13, 1, &["PROTECTION"], &[])
        .add(14, 1, &["PROTECTION"], &[])
        .add(15, 1, &["PROTECTION"], &[])
        .add(16, 1, &[], &[])
        .add(1, 2, &[], &[])
        .add(2, 2, &["FLYING"], &[])
        .add(3, 2, &["REACH"], &[])
        .add(4, 2, &[], &["test_red"]);
    let red = json!({"pred": "HAS_COLOR", "value": {"name": "test_red"}});
    let keyed = vec![
        (11, 1, expand(&kw("test.flier_2_2", "FLYING", Value::Null))),
        (12, 1, expand(&kw("test.brute_3_2", "MENACE", Value::Null))),
        (
            13,
            1,
            expand(&kw("test.knight_2_2", "PROTECTION", json!({"from": [red]}))),
        ),
        (
            14,
            1,
            expand(&kw(
                "test.saint_1_1",
                "PROTECTION",
                json!({"from": "EVERYTHING"}),
            )),
        ),
        (
            15,
            1,
            expand(&kw(
                "test.envoy_1_1",
                "PROTECTION",
                json!({"from": {"player": {"ref": "CHOSEN", "key": "test_player"}}}),
            )),
        ),
        (3, 2, expand(&kw("test.archer_1_3", "REACH", Value::Null))),
    ];
    Blocks {
        world,
        rules: rule_set(&keyed, unbound),
        attackers: [11, 12, 13, 14, 15, 16].into_iter().map(o).collect(),
    }
}

fn disobeyed(r: Result<u64, BlockIllegal>) -> bool {
    matches!(r, Err(BlockIllegal::RestrictionDisobeyed(_)))
}

/// REQ-DSL-014; CR 702.9b, 702.17b, 509.1b: through the block solver, a flier can be blocked by
/// a flier or a reach creature, not by a plain creature; a flier can block a non-flier.
#[test]
fn req_dsl_014_flying_and_reach_through_block_solver() {
    let h = board();
    assert!(disobeyed(blocks(&h, &[(1, 11)])));
    assert_eq!(blocks(&h, &[(2, 11)]), Ok(0));
    assert_eq!(blocks(&h, &[(3, 11)]), Ok(0));
    assert_eq!(blocks(&h, &[(2, 16)]), Ok(0));
    assert_eq!(blocks(&h, &[(1, 16)]), Ok(0));
}

/// REQ-DSL-014; CR 702.111b, 509.1b: through the block solver, a menace creature can't be
/// blocked by one creature, can by two.
#[test]
fn req_dsl_014_menace_through_block_solver() {
    let h = board();
    assert!(disobeyed(blocks(&h, &[(1, 12)])));
    assert_eq!(blocks(&h, &[(1, 12), (4, 12)]), Ok(0));
    assert_eq!(blocks(&h, &[]), Ok(0));
}

/// REQ-DSL-014; CR 702.16f, 702.16j, 702.16k, 509.1b: through the block solver, protection
/// stops blockers with the quality, every blocker (everything) or the chosen player's
/// creatures.
#[test]
fn req_dsl_014_protection_through_block_solver() {
    let h = board();
    assert!(disobeyed(blocks(&h, &[(4, 13)])));
    assert_eq!(blocks(&h, &[(1, 13)]), Ok(0));
    assert!(disobeyed(blocks(&h, &[(1, 14)])));
    assert!(disobeyed(blocks(&h, &[(4, 14)])));
    // Player 2 (the chosen player) controls every blocker.
    assert!(disobeyed(blocks(&h, &[(1, 15)])));
}

// ---------------------------------------------------------------------------------------------
// Attack solver: ATTACK_RESTRICTION (defender) and the candidate facts
// ---------------------------------------------------------------------------------------------

/// The attack seam: player 1 attacks player 2 with the listed candidates.
struct Attacks {
    world: World,
    rules: RuleSet,
    candidates: Vec<AttackCandidate>,
}

impl AttackHost for Attacks {
    fn rule_set(&self) -> &RuleSet {
        &self.rules
    }

    fn attacking_player(&self) -> PlayerId {
        p(1)
    }

    fn candidates(&self) -> Vec<AttackCandidate> {
        self.candidates.clone()
    }

    fn defending_players(&self) -> BTreeSet<PlayerId> {
        [p(2)].into_iter().collect()
    }

    fn luminaries(&self) -> Vec<(ObjectId, PlayerId)> {
        Vec::new()
    }

    fn battles(&self) -> Vec<(ObjectId, PlayerId)> {
        Vec::new()
    }

    fn goaded_by(&self, _creature: ObjectId) -> BTreeSet<PlayerId> {
        BTreeSet::new()
    }

    fn attacker_matches(&self, entry: &RuleEntry, creature: ObjectId) -> bool {
        self.world.selects(
            entry.modification.params.get("attackers"),
            entry.source,
            creature,
        )
    }

    fn target_matches(&self, _entry: &RuleEntry, _creature: ObjectId, _t: AttackTarget) -> bool {
        true
    }
}

/// An attack candidate whose defender and vigilance come from `e`'s facts.
fn candidate(id: u64, e: &Expansion, use_facts: bool) -> AttackCandidate {
    AttackCandidate {
        id: o(id),
        tapped: false,
        is_battle: false,
        has_haste: false,
        controlled_since_turn_began: true,
        has_defender: use_facts && e.facts.defender,
        has_vigilance: use_facts && e.facts.vigilance,
    }
}

fn attack(id: u64) -> Declaration {
    [(o(id), AttackTarget::Player(p(2)))].into_iter().collect()
}

/// REQ-DSL-014; CR 702.3b, 508.1c: through the attack solver, the DEFENDER restriction alone
/// makes its creature unable to attack (another creature still can); the defender fact alone
/// makes it ineligible.
#[test]
fn req_dsl_014_defender_through_attack_solver() {
    let wall = expand(&kw("test.wall_0_4", "DEFENDER", Value::Null));
    let plain = expand(&kw("test.plain_2_2", "VIGILANCE", Value::Null));
    let world = World::default().add(21, 1, &[], &[]).add(22, 1, &[], &[]);
    let rules = rule_set(&[(21, 1, wall.clone())], unbound);
    // The RULE node only.
    let h = Attacks {
        world: world.clone(),
        rules: rules.clone(),
        candidates: vec![candidate(21, &wall, false), candidate(22, &plain, false)],
    };
    assert!(matches!(
        check_declaration(&h, &attack(21)),
        Err(AttackIllegal::RestrictionDisobeyed(_))
    ));
    assert_eq!(check_declaration(&h, &attack(22)), Ok(0));
    // The fact only.
    let h = Attacks {
        world,
        rules: RuleSet::default(),
        candidates: vec![candidate(21, &wall, true), candidate(22, &plain, true)],
    };
    assert_eq!(
        check_declaration(&h, &attack(21)),
        Err(AttackIllegal::NotEligible(o(21)))
    );
    assert_eq!(check_declaration(&h, &attack(22)), Ok(0));
    assert!(
        h.candidates[1].has_vigilance,
        "CR 702.20b: the vigilance fact"
    );
}

// ---------------------------------------------------------------------------------------------
// Casting procedure: TARGETING_RULE (hexproof, shroud, protection) and ward
// ---------------------------------------------------------------------------------------------

/// The cast seam: one spell or ability with one target slot (0 to 1 of `candidates`).
#[derive(Clone, Debug)]
struct Caster {
    rules: RuleSet,
    world: World,
    candidates: Vec<ChoiceTarget>,
    stack: Vec<ObjectId>,
}

impl Transactional for Caster {
    fn state_hash(&self) -> Digest {
        sha256(format!("{self:?}").as_bytes())
    }

    fn priority_player(&self) -> Option<PlayerId> {
        Some(p(1))
    }

    fn carry_durable(restored: Self, _before: &Self, _after: &Self) -> Self {
        restored
    }
}

impl CastState for Caster {
    fn rule_set(&self) -> &RuleSet {
        &self.rules
    }

    fn are_opponents(&self, a: PlayerId, b: PlayerId) -> bool {
        a != b
    }

    fn target_controller(&self, t: ChoiceTarget) -> PlayerId {
        match t {
            ChoiceTarget::Player(x) => x,
            ChoiceTarget::Object(x) => self.world.controller.get(&x).copied().unwrap_or(p(0)),
        }
    }

    fn mode_spec(&self, _req: &CastRequest) -> Option<ModeSpec> {
        None
    }

    fn cost_spec(&self, _req: &CastRequest, _modes: &[u32]) -> CostSpec {
        CostSpec::default()
    }

    fn target_slots(
        &self,
        _req: &CastRequest,
        _modes: &[u32],
        _costs: &CostChoice,
    ) -> Vec<TargetSlotSpec> {
        vec![TargetSlotSpec {
            distinct_groups: false,
            constraint: None,
            previous: None,
            groups: Vec::new(),
            min: 0,
            max: 1,
            candidates: self.candidates.clone(),
        }]
    }

    fn division_total(&self, _req: &CastRequest, _proposal: &Proposal) -> Option<u64> {
        None
    }

    fn put_on_stack(&mut self, req: &CastRequest) -> ObjectId {
        let id = o(100 + u64::try_from(self.stack.len()).unwrap_or(0));
        self.stack.push(id);
        self.world.controller.insert(id, req.caster);
        if let Some(c) = self.world.colors.get(&req.object).cloned() {
            self.world.colors.insert(id, c);
        }
        id
    }

    /// The quality is the canonical JSON text of a selector (docs/DECISIONS.md); a spell's
    /// quality is read on the stack object, an ability's on its source.
    fn source_has_quality(&self, req: &CastRequest, stack_object: ObjectId, quality: &str) -> bool {
        let holder = match req.kind {
            CastKind::Spell { .. } => stack_object,
            CastKind::Ability { .. } => req.object,
        };
        let Ok(sel) = serde_json::from_str::<Value>(quality) else {
            return false;
        };
        self.world.selects(Some(&sel), None, holder)
    }

    fn prohibition_applies(
        &self,
        _entry: &RuleEntry,
        _req: &CastRequest,
        _stack_object: ObjectId,
        _proposal: &Proposal,
    ) -> bool {
        false
    }

    fn prohibition_could_lapse(&self, _entry: &RuleEntry, _req: &CastRequest) -> bool {
        false
    }
}

/// The instantiation step of these tests: a TARGETING_RULE of a static ability of object
/// `source` protects that object (`target_object`, the casting procedure's key).
fn bind_holder(source: u64, r: &RuleModification) -> RuleModification {
    let mut r = r.clone();
    if r.kind == RuleKind::TargetingRule {
        r.params.insert("target_object".to_owned(), json!(source));
    }
    r
}

/// The legal targets offered when `caster` casts the spell card 50 (or, with `ability`,
/// activates an ability of object 51) with candidates `cands`.
fn legal(h: &Caster, caster: u64, ability: bool, cands: &[u64]) -> Vec<ChoiceTarget> {
    let mut h = h.clone();
    h.candidates = cands.iter().map(|&c| ChoiceTarget::Object(o(c))).collect();
    let req = CastRequest {
        caster: p(caster),
        object: o(if ability { 51 } else { 50 }),
        kind: if ability {
            CastKind::Ability {
                ability_id: "a0".to_owned(),
            }
        } else {
            CastKind::Spell {
                face_index: 0,
                cast_mode: "normal".to_owned(),
            }
        },
    };
    let session = ChoiceSession::replay(
        h,
        move |s: &mut Caster, ctx: &mut ChoiceContext<'_>| announce(s, ctx, &req),
        &[],
    )
    .expect("session");
    match session.status() {
        Status::Pending(r) => match &r.payload {
            ChoicePayload::ChooseTargets { slots, .. } => slots[0].legal.clone(),
            other => panic!("not a target request: {other:?}"),
        },
        Status::Done { output, .. } => match output {
            AnnounceOutcome::Announced { .. } => Vec::new(),
            other => panic!("unexpected outcome {other:?}"),
        },
    }
}

fn objs(ids: &[u64]) -> Vec<ChoiceTarget> {
    ids.iter().map(|&i| ChoiceTarget::Object(o(i))).collect()
}

/// Objects 20 (hexproof), 21 (shroud), 22 (hexproof from test_red), 23 (protection from
/// test_red), 24 (protection from everything), 25 (ward), 26 (plain), all of player 2; spell
/// card 50 and ability source 51 of player 1 are colored as given.
fn caster(spell_color: &str) -> Caster {
    let red = json!({"pred": "HAS_COLOR", "value": {"name": "test_red"}});
    let keyed = vec![
        (20, 2, expand(&kw("test.shy_1_1", "HEXPROOF", Value::Null))),
        (21, 2, expand(&kw("test.veiled_1_1", "SHROUD", Value::Null))),
        (
            22,
            2,
            expand(&kw(
                "test.shy_2_2",
                "HEXPROOF",
                json!({"from": [red.clone()]}),
            )),
        ),
        (
            23,
            2,
            expand(&kw("test.knight_2_2", "PROTECTION", json!({"from": [red]}))),
        ),
        (
            24,
            2,
            expand(&kw(
                "test.saint_1_1",
                "PROTECTION",
                json!({"from": "EVERYTHING"}),
            )),
        ),
        (
            25,
            2,
            expand(&kw(
                "test.warded_2_2",
                "WARD",
                json!({"cost": [{"cost": "PAY_LIFE", "amount": {"LITERAL": 2}}]}),
            )),
        ),
    ];
    let mut world =
        World::default()
            .add(50, 1, &[], &[spell_color])
            .add(51, 1, &[], &[spell_color]);
    for id in 20..=26 {
        world = world.add(id, 2, &[], &[]);
    }
    Caster {
        rules: rule_set(&keyed, bind_holder),
        world,
        candidates: Vec::new(),
        stack: Vec::new(),
    }
}

/// REQ-DSL-014; CR 702.11b, 702.18a, 601.2c: through the casting procedure, hexproof stops only
/// opponents; shroud stops everyone; a ward creature stays a legal target (ward is a trigger,
/// not a targeting restriction).
#[test]
fn req_dsl_014_hexproof_shroud_ward_through_casting() {
    let h = caster("test_blue");
    let all = [20, 21, 25, 26];
    assert_eq!(legal(&h, 1, false, &all), objs(&[25, 26]));
    assert_eq!(legal(&h, 2, false, &all), objs(&[20, 25, 26]));
    assert_eq!(legal(&h, 1, true, &all), objs(&[25, 26]));
}

/// REQ-DSL-014; CR 702.11d, 702.16b, 702.16j: through the casting procedure, hexproof from a
/// quality and protection from it stop spells with it and abilities from sources with it;
/// protection applies even to its controller's spells; protection from everything stops all.
#[test]
fn req_dsl_014_quality_targeting_through_casting() {
    let red = caster("test_red");
    let blue = caster("test_blue");
    let quality = [22, 23, 24];
    assert_eq!(legal(&red, 1, false, &quality), Vec::<ChoiceTarget>::new());
    assert_eq!(legal(&red, 1, true, &quality), Vec::<ChoiceTarget>::new());
    assert_eq!(legal(&blue, 1, false, &quality), objs(&[22, 23]));
    // Player 2's own red spell: hexproof from red allows it, protection does not.
    assert_eq!(legal(&red, 2, false, &quality), objs(&[22]));
}

/// REQ-DSL-014: an unbound TARGETING_RULE (no target_object) is inert in the casting procedure
/// (the seam gap recorded in docs/DECISIONS.md).
#[test]
fn req_dsl_014_unbound_targeting_rule_is_inert() {
    let mut h = caster("test_blue");
    let keyed = vec![(21, 2, expand(&kw("test.veiled_1_1", "SHROUD", Value::Null)))];
    h.rules = rule_set(&keyed, unbound);
    assert_eq!(legal(&h, 1, false, &[21]), objs(&[21]));
}

// ---------------------------------------------------------------------------------------------
// Trigger detection: the ward trigger
// ---------------------------------------------------------------------------------------------

/// The trigger seam: one ward permanent (object 25, player 2); stack objects 100 (player 1) and
/// 101 (player 2).
struct WardEnv {
    reg: TriggerRegistration,
    controller: BTreeMap<ObjectId, PlayerId>,
}

impl TriggerEnv for WardEnv {
    fn registrations(&self, _view: StateView) -> Vec<TriggerRegistration> {
        vec![self.reg.clone()]
    }

    fn object_matches(
        &self,
        _view: StateView,
        reg: &TriggerRegistration,
        object: ObjectId,
        selector: &ObjectSelectorAST,
    ) -> bool {
        *selector == ObjectSelectorAST::Ref(ReferenceAST::SelfRef) && object == reg.source
    }

    fn player_matches(
        &self,
        _view: StateView,
        _reg: &TriggerRegistration,
        _player: PlayerId,
        _group: &PlayerGroup,
    ) -> bool {
        false
    }

    fn predicate_holds(
        &self,
        _view: StateView,
        reg: &TriggerRegistration,
        pred: &PredicateAST,
        field: Option<&EventField>,
    ) -> bool {
        match (pred, field) {
            (
                PredicateAST::ControlledBy {
                    player: PlayerSelectorAST::Ref(ReferenceAST::EachOpponent),
                },
                Some(EventField::Object(x)),
            ) => self.controller.get(x).is_some_and(|c| *c != reg.controller),
            _ => false,
        }
    }

    fn condition_holds(
        &self,
        _view: StateView,
        _reg: &TriggerRegistration,
        _pred: &PredicateAST,
        _bindings: &BTreeMap<String, EventField>,
    ) -> bool {
        true
    }

    fn is_visible_to_all(&self, _object: ObjectId) -> bool {
        true
    }
}

/// The BECAME_TARGET event of `target` targeted by stack object `by` (the field name the ward
/// macro filters on).
fn became_target(target: u64, by: u64) -> TriggerEvent {
    TriggerEvent::new(vec![EventKind::BecameTarget])
        .with_object(Some(o(target)), Some(o(target)))
        .with_field("by", EventField::Object(o(by)))
}

/// REQ-DSL-014; CR 702.21a, 603.2e: through trigger detection, ward triggers when its permanent
/// becomes the target of a spell or ability an opponent controls (binding that object for the
/// counter), not for its controller's own, and not for another object.
#[test]
fn req_dsl_014_ward_through_trigger_detection() {
    let e = expand(&kw(
        "test.warded_2_2",
        "WARD",
        json!({"cost": [{"cost": "PAY_LIFE", "amount": {"LITERAL": 2}}]}),
    ));
    let ability = e.triggered()[0].clone();
    assert!(
        matches!(&ability.trigger, Trigger::Event(m) if m.filters.as_ref().is_some_and(|f| matches!(f.get("by"), Some(FilterValue::Predicate(_)))))
    );
    let env = WardEnv {
        reg: TriggerRegistration {
            source: o(25),
            controller: p(2),
            ability,
        },
        controller: [(o(100), p(1)), (o(101), p(2))].into_iter().collect(),
    };
    let mut memory = MemoryTable::new();
    let fired = detect(&env, &mut memory, 1, &[became_target(25, 100)]);
    assert_eq!(fired.len(), 1);
    assert_eq!(fired[0].ability_id, "test.warded_2_2.a0.k0");
    assert_eq!(
        fired[0].bindings.get("$wardTarget"),
        Some(&EventField::Object(o(100)))
    );
    assert!(detect(&env, &mut memory, 1, &[became_target(25, 101)]).is_empty());
    assert!(detect(&env, &mut memory, 1, &[became_target(26, 100)]).is_empty());
}

// ---------------------------------------------------------------------------------------------
// Combat damage: the deathtouch fact
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-014; CR 702.2c, 702.19b: through the lethal-floor computation, the deathtouch fact
/// makes 1 damage lethal.
#[test]
fn req_dsl_014_deathtouch_fact_through_lethal_floor() {
    let dt = expand(&kw("test.biter_1_1", "DEATHTOUCH", Value::Null));
    let plain = expand(&kw("test.stomper_4_4", "TRAMPLE", Value::Null));
    assert_eq!(lethal_floor(3, 0, 0, dt.facts.deathtouch), 1);
    assert_eq!(lethal_floor(3, 0, 0, plain.facts.deathtouch), 3);
}
