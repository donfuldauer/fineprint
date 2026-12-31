// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Independent spec tests of the declare-blockers solver (REQ-TURN-002, REQ-TEST-001; CR 506.4,
// 506.5, 509.1, 509.1a-i, 509.2a, 509.3a-d, 702.9b, 702.14c, 702.16f, 702.28b, 702.111b,
// 702.118b, 734.1, 802.4a). Written from the issue #68 brief only (black box). Synthetic
// creatures (plain ids: blockers 1-9, attackers 11-19), synthetic rule effects and a test host
// whose selectors are `{"ids": [...]}` and, for `"blockedOnlyBy"`, `{"ids": [...]}` (the
// blockers allowed) or `{"pairs": [[blocker, attacker], ...]}` (R5: no card data).

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::hash::{Digest, leaf_digest};
use fineprint_base::ids::{EffectId, ObjectId, PlayerId, Timestamp};
use fineprint_dsl::ability::{CostAST, RuleKind, RuleModification};
use fineprint_dsl::expr::PlayerSelectorAST;
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Value, json};

use super::*;
use crate::casting::{
    LockedCost, ManaActivation, ManaComponent, PayError, PayState, PayStopReason,
};
use crate::choice::{
    ChoiceContext, ChoiceOptions, ChoicePayload, ChoiceReason, ChoiceResponse, ChoiceSession,
    ChoiceType, Interrupt, PendingChoiceRequest, RequestId, Status, ValidatorContract,
    ValidatorRule,
};
use crate::combat::attack::total_attack_cost;
use crate::layers::{
    EffectOrigin, PlayerAffected, PostLayerEffects, PostLayerEnvironment, RuleEffect, RuleEntry,
    RuleSet, build_rule_set,
};
use crate::mana::{ManaPool, ManaType, ManaUnit, PaymentMethodOffer, SpendPurpose};
use crate::memory::SpellHistory;
use crate::permanent::{AttackState as PermAttack, AttackTarget, Permanents};
use crate::txn::{Transactional, Transactions};

// ---------------------------------------------------------------------------------------------
// Fixtures
// ---------------------------------------------------------------------------------------------

fn p(n: u64) -> PlayerId {
    PlayerId::new(n)
}

fn o(n: u64) -> ObjectId {
    ObjectId::new(n)
}

fn e(n: u64) -> EffectId {
    EffectId::new(n)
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

/// One synthetic rule effect. `players` are the players whose rules it modifies (the defending
/// player is 2).
#[derive(Clone, Debug)]
struct Fx {
    id: u64,
    kind: RuleKind,
    params: Vec<(String, Value)>,
    cost: Option<Vec<CostAST>>,
    players: Vec<u64>,
}

fn fx(id: u64, kind: RuleKind) -> Fx {
    Fx {
        id,
        kind,
        params: Vec::new(),
        cost: None,
        players: vec![2],
    }
}

impl Fx {
    fn with(mut self, key: &str, v: Value) -> Fx {
        self.params.push((key.to_owned(), v));
        self
    }

    fn blockers(self, ids: &[u64]) -> Fx {
        self.with("blockers", json!({ "ids": ids }))
    }

    fn attackers(self, ids: &[u64]) -> Fx {
        self.with("attackers", json!({ "ids": ids }))
    }

    /// EVASION `"blockedOnlyBy"`: only these blockers (a flying/reach- or shadow-style quality).
    fn only_by(self, ids: &[u64]) -> Fx {
        self.with("blockedOnlyBy", json!({ "ids": ids }))
    }

    /// EVASION `"blockedOnlyBy"` read in the context of both creatures (skulk-style).
    fn only_pairs(self, pairs: &[(u64, u64)]) -> Fx {
        let list: Vec<Vec<u64>> = pairs.iter().map(|&(b, a)| vec![b, a]).collect();
        self.with("blockedOnlyBy", json!({ "pairs": list }))
    }

    fn cost(mut self, items: Vec<CostAST>) -> Fx {
        self.cost = Some(items);
        self
    }

    fn for_players(mut self, players: &[u64]) -> Fx {
        self.players = players.to_vec();
        self
    }
}

fn rules(list: &[Fx]) -> RuleSet {
    let mut reg = PostLayerEffects::new();
    for (i, f) in list.iter().enumerate() {
        let mut m = RuleModification::new(f.kind);
        for (k, v) in &f.params {
            m.params.insert(k.clone(), v.clone());
        }
        m.cost = f.cost.clone();
        reg.register_rule(
            e(f.id),
            RuleEffect {
                source: Some(o(900)),
                controller: p(1),
                timestamp: Timestamp::new(u64::try_from(i).unwrap() + 1),
                origin: EffectOrigin::Static { granted_at: None },
                players: PlayerAffected::Fixed(f.players.iter().map(|&n| p(n)).collect()),
                modification: m,
            },
        )
        .expect("register rule");
    }
    build_rule_set(&reg, &Env)
}

fn mana(text: &str) -> CostAST {
    CostAST::PayMana {
        mana: ManaCostDSL::parse(text).expect("mana cost"),
    }
}

/// An untapped creature that is not a battle.
fn ready(id: u64) -> BlockCandidate {
    BlockCandidate {
        id: o(id),
        tapped: false,
        is_battle: false,
    }
}

/// Counts of the host's selector calls. Not part of the state hash.
#[derive(Clone, Debug, Default)]
struct Calls {
    blocker: Cell<u32>,
    attacker: Cell<u32>,
    pair: Cell<u32>,
    /// Calls for an entry that does not carry the selector param (must stay 0).
    absent: Cell<u32>,
}

fn bump(c: &Cell<u32>) {
    c.set(c.get() + 1);
}

/// The test host: the block seam and a minimal payment state. Player 2 defends.
#[derive(Clone, Debug)]
struct H {
    rules: RuleSet,
    defender: PlayerId,
    cands: Vec<BlockCandidate>,
    atks: Vec<ObjectId>,
    pool: ManaPool,
    blocking: BTreeMap<ObjectId, BTreeSet<ObjectId>>,
    blocking_calls: Vec<ObjectId>,
    blocked_calls: Vec<(ObjectId, bool)>,
    triggers: Vec<BlockEvents>,
    items_unpayable: bool,
    /// (player, stack_object, item) of every cost item paid.
    paid: Vec<(PlayerId, ObjectId, String)>,
    /// Creatures whose control is lost when a cost item is paid (before CR 509.1g).
    lose_on_pay: Vec<ObjectId>,
    lost: BTreeSet<ObjectId>,
    cast_hooks: u32,
    confirm_item: bool,
    calls: Calls,
}

impl H {
    fn new(blockers: &[u64], attackers: &[u64]) -> H {
        H {
            rules: RuleSet::default(),
            defender: p(2),
            cands: blockers.iter().map(|&i| ready(i)).collect(),
            atks: attackers.iter().map(|&i| o(i)).collect(),
            pool: ManaPool::new(),
            blocking: BTreeMap::new(),
            blocking_calls: Vec::new(),
            blocked_calls: Vec::new(),
            triggers: Vec::new(),
            items_unpayable: false,
            paid: Vec::new(),
            lose_on_pay: Vec::new(),
            lost: BTreeSet::new(),
            cast_hooks: 0,
            confirm_item: false,
            calls: Calls::default(),
        }
    }

    fn with_rules(mut self, list: &[Fx]) -> H {
        self.rules = rules(list);
        self
    }

    fn add_mana(&mut self, n: usize) {
        for _ in 0..n {
            self.pool.add(ManaUnit::new(ManaType::Colorless, o(500)));
        }
    }

    fn blocked_map(&self) -> BTreeMap<ObjectId, bool> {
        self.blocked_calls.iter().copied().collect()
    }

    fn select(&self, entry: &RuleEntry, key: &str, id: ObjectId) -> bool {
        match entry.modification.params.get(key) {
            None => {
                bump(&self.calls.absent);
                false
            }
            Some(v) => ids_of(v, "ids").is_some_and(|ids| ids.contains(&id.get())),
        }
    }
}

fn ids_of(v: &Value, key: &str) -> Option<Vec<u64>> {
    v.get(key)?
        .as_array()?
        .iter()
        .map(Value::as_u64)
        .collect::<Option<Vec<u64>>>()
}

fn pairs_of(v: &Value) -> Option<Vec<(u64, u64)>> {
    v.get("pairs")?
        .as_array()?
        .iter()
        .map(|x| match x.as_array()?.as_slice() {
            [b, a] => Some((b.as_u64()?, a.as_u64()?)),
            _ => None,
        })
        .collect()
}

impl BlockHost for H {
    fn rule_set(&self) -> &RuleSet {
        &self.rules
    }

    fn defending_player(&self) -> PlayerId {
        self.defender
    }

    fn candidates(&self) -> Vec<BlockCandidate> {
        self.cands
            .iter()
            .filter(|c| !self.lost.contains(&c.id))
            .copied()
            .collect()
    }

    fn attackers(&self) -> Vec<ObjectId> {
        self.atks.clone()
    }

    fn blocker_matches(&self, entry: &RuleEntry, blocker: ObjectId) -> bool {
        bump(&self.calls.blocker);
        self.select(entry, "blockers", blocker)
    }

    fn attacker_matches(&self, entry: &RuleEntry, attacker: ObjectId) -> bool {
        bump(&self.calls.attacker);
        self.select(entry, "attackers", attacker)
    }

    fn pair_matches(&self, entry: &RuleEntry, blocker: ObjectId, attacker: ObjectId) -> bool {
        bump(&self.calls.pair);
        let Some(v) = entry.modification.params.get("blockedOnlyBy") else {
            bump(&self.calls.absent);
            return false;
        };
        if let Some(pairs) = pairs_of(v) {
            return pairs.contains(&(blocker.get(), attacker.get()));
        }
        ids_of(v, "ids").is_some_and(|ids| ids.contains(&blocker.get()))
    }
}

impl Transactional for H {
    fn state_hash(&self) -> Digest {
        let observable = (
            (
                &self.rules,
                self.defender,
                &self.cands,
                &self.atks,
                &self.pool,
            ),
            (&self.blocking, &self.blocking_calls, &self.blocked_calls),
            (&self.triggers, &self.paid, &self.lose_on_pay, &self.lost),
            self.cast_hooks,
        );
        leaf_digest(format!("{observable:?}").as_bytes())
    }

    fn priority_player(&self) -> Option<PlayerId> {
        Some(p(1))
    }

    fn carry_durable(restored: H, _before: &H, _after: &H) -> H {
        restored
    }
}

impl PayState for H {
    fn mana_pool(&self, _player: PlayerId) -> &ManaPool {
        &self.pool
    }

    fn mana_pool_mut(&mut self, _player: PlayerId) -> &mut ManaPool {
        &mut self.pool
    }

    fn available_mana_abilities(&self, _player: PlayerId) -> Vec<(ObjectId, String)> {
        Vec::new()
    }

    fn activate_mana_ability(
        &mut self,
        _player: PlayerId,
        _source: ObjectId,
        _ability_id: &str,
    ) -> Result<ManaActivation, PayError> {
        Err(PayError::Illegal("none".to_owned()))
    }

    fn cost_is_late(&self, _player: PlayerId, _item: &CostAST) -> bool {
        false
    }

    fn pay_cost_item(
        &mut self,
        player: PlayerId,
        stack_object: ObjectId,
        item: &CostAST,
    ) -> Result<ManaActivation, PayError> {
        if self.items_unpayable {
            return Err(PayError::Unpayable);
        }
        self.paid
            .push((player, stack_object, item.name().to_owned()));
        for c in std::mem::take(&mut self.lose_on_pay) {
            self.lost.insert(c);
        }
        Ok(ManaActivation::default())
    }

    fn pay_cost_item_with_choices(
        &mut self,
        ctx: &mut ChoiceContext<'_>,
        player: PlayerId,
        stack_object: ObjectId,
        item: &CostAST,
    ) -> Result<Result<ManaActivation, PayError>, Interrupt> {
        if self.confirm_item
            && !crate::effects::ask_yes_no(
                ctx,
                &crate::interp::EvalContext::new(player),
                player,
                "CR 601.2h",
            )?
        {
            return Ok(Err(PayError::Unpayable));
        }
        Ok(self.pay_cost_item(player, stack_object, item))
    }

    fn pay_life(&mut self, _player: PlayerId, _amount: u64) -> Result<(), PayError> {
        Err(PayError::Unpayable)
    }

    fn payment_methods(
        &self,
        _player: PlayerId,
        _stack_object: ObjectId,
        _cost: &LockedCost,
    ) -> Vec<PaymentMethodOffer> {
        Vec::new()
    }

    fn apply_payment_method(
        &mut self,
        _player: PlayerId,
        _stack_object: ObjectId,
        _offer: &PaymentMethodOffer,
        _objects: &[ObjectId],
        _remaining: &ManaComponent,
    ) -> Result<ManaComponent, PayError> {
        Err(PayError::Unpayable)
    }

    // Counted: the declaration must never reach the cast hooks.
    fn record_cast(&mut self, _player: PlayerId, _stack_object: ObjectId, _h: SpellHistory) {
        self.cast_hooks += 1;
    }

    fn queue_cast_triggers(&mut self, _player: PlayerId, _stack_object: ObjectId) {
        self.cast_hooks += 1;
    }

    fn purpose(&self, _player: PlayerId, _stack_object: ObjectId) -> SpendPurpose {
        SpendPurpose::new(["block"])
    }
}

impl BlockState for H {
    fn set_blocking(&mut self, blocker: ObjectId, attackers: &BTreeSet<ObjectId>) {
        self.blocking_calls.push(blocker);
        self.blocking.insert(blocker, attackers.clone());
    }

    fn set_blocked(&mut self, attacker: ObjectId, blocked: bool) {
        self.blocked_calls.push((attacker, blocked));
    }

    fn queue_block_triggers(&mut self, events: &BlockEvents) {
        self.triggers.push(events.clone());
    }
}

fn set(ids: &[u64]) -> BTreeSet<ObjectId> {
    ids.iter().map(|&i| o(i)).collect()
}

fn decl(pairs: &[(u64, &[u64])]) -> BlockDeclaration {
    pairs.iter().map(|&(b, a)| (o(b), set(a))).collect()
}

fn check(h: &H, pairs: &[(u64, &[u64])]) -> Result<u64, BlockIllegal> {
    check_block_declaration(h, &decl(pairs))
}

fn legal(h: &H, pairs: &[(u64, &[u64])]) -> bool {
    check(h, pairs).is_ok()
}

/// `block_options` as plain numbers.
fn listed(h: &H) -> Vec<(u64, Vec<u64>, u64)> {
    block_options(h)
        .blockers
        .into_iter()
        .map(|(b, a, c)| (b.get(), a.into_iter().map(ObjectId::get).collect(), c))
        .collect()
}

fn ids(v: &[u64]) -> Vec<ObjectId> {
    v.iter().map(|&i| o(i)).collect()
}

/// Runs `declare_blockers` with the auto-default test context; checks no checkpoint is open.
fn run(h: H, d: &BlockDeclaration) -> (H, Result<BlockOutcome, Interrupt>) {
    let mut txn = Transactions::new(h);
    let mut ctx = ChoiceContext::auto_default();
    let out = declare_blockers(&mut txn, &mut ctx, d);
    assert_eq!(txn.depth(), 0, "a checkpoint was left open");
    (txn.into_state().expect("closed"), out)
}

/// A DECLARE_BLOCKERS request carrying `declare_blockers_payload(options)`.
fn blockers_request(options: &BlockOptions) -> PendingChoiceRequest {
    let payload = declare_blockers_payload(options);
    let n = u64::try_from(options.blockers.len()).unwrap();
    PendingChoiceRequest {
        request_id: RequestId::new(0),
        chooser: p(2),
        choice_type: ChoiceType::DeclareBlockers,
        reason: ChoiceReason {
            cr: "CR 509.1".to_owned(),
            source: None,
        },
        min: 0,
        max: n,
        hidden: false,
        reveal_to: Vec::new(),
        default_on_timeout: ChoiceResponse::SubmitBlockers { blocks: Vec::new() },
        options: ChoiceOptions::Validator(ValidatorContract {
            min: 0,
            max: n,
            rule: ValidatorRule::Payload,
        }),
        payload,
    }
}

/// The SUBMIT_BLOCKERS response of a declaration (non-empty entries only).
fn submit(d: &BlockDeclaration) -> ChoiceResponse {
    ChoiceResponse::SubmitBlockers {
        blocks: d
            .iter()
            .filter(|(_, a)| !a.is_empty())
            .map(|(&b, a)| (b, a.iter().copied().collect()))
            .collect(),
    }
}

// ---------------------------------------------------------------------------------------------
// 1. Eligibility (CR 509.1a, 802.4a)
// ---------------------------------------------------------------------------------------------

#[test]
fn req_turn_002_spec_eligibility_509_1a() {
    // REQ-TURN-002; CR 509.1a: blockers must be untapped, not battles, and controlled by the
    // defending player (a candidate, CR 802.4a).
    let mut h = H::new(&[1, 2, 3], &[11]);
    h.cands[1].tapped = true; // 2: tapped
    h.cands[2].is_battle = true; // 3: a battle
    assert_eq!(listed(&h), vec![(1, vec![11], 1)]);
    for bad in [2, 3, 7] {
        assert_eq!(
            check(&h, &[(bad, &[11])]),
            Err(BlockIllegal::NotEligible(o(bad))),
            "blocker {bad}"
        );
    }
    assert!(legal(&h, &[(1, &[11])]));
    assert!(legal(&h, &[]));
    // An empty set means "not blocking" and is ignored: an ineligible creature may be listed.
    assert_eq!(check(&h, &[(2, &[]), (3, &[]), (7, &[])]), Ok(0));
}

#[test]
fn req_turn_002_spec_attacker_must_be_listed_509_1a() {
    // REQ-TURN-002; CR 509.1a, 802.4a: only creatures in `attackers()` can be blocked.
    let h = H::new(&[1, 2], &[11, 12]);
    assert_eq!(
        check(&h, &[(1, &[99])]),
        Err(BlockIllegal::IllegalAttacker(o(1), o(99)))
    );
    // Another candidate (not an attacker) can't be blocked either.
    assert_eq!(
        check(&h, &[(1, &[2])]),
        Err(BlockIllegal::IllegalAttacker(o(1), o(2)))
    );
    assert_eq!(listed(&h), vec![(1, vec![11, 12], 1), (2, vec![11, 12], 1)]);
}

#[test]
fn req_turn_002_spec_duplicate_candidates_merge_conservatively() {
    // REQ-TURN-002; CR 509.1a; R3: a creature listed twice is eligible only if every listing
    // is, in either listing order.
    for flaw in 0..2 {
        let mut h = H::new(&[1, 1, 2], &[11]);
        if flaw == 0 {
            h.cands[1].tapped = true;
        } else {
            h.cands[1].is_battle = true;
        }
        for _ in 0..2 {
            assert_eq!(listed(&h), vec![(2, vec![11], 1)]);
            assert_eq!(
                check(&h, &[(1, &[11])]),
                Err(BlockIllegal::NotEligible(o(1)))
            );
            h.cands.reverse();
        }
    }
    // Two identical eligible listings: eligible.
    let h = H::new(&[1, 1], &[11]);
    assert_eq!(listed(&h), vec![(1, vec![11], 1)]);
}

#[test]
fn req_turn_002_spec_failure_order_509_1() {
    // REQ-TURN-002; CR 509.1, 509.1a-c: the first failure is reported in the order eligibility
    // (ascending blocker), attacker legality (ascending blocker then attacker), capacity
    // (ascending blocker), restrictions, requirements.
    let mut h = H::new(&[1, 2, 3, 4], &[11, 12]);
    h.cands[3].tapped = true; // 4
    let h = h.with_rules(&[
        fx(1, RuleKind::BlockRestriction).blockers(&[1]),
        fx(2, RuleKind::BlockRequirement).blockers(&[2]),
    ]);
    // Eligibility first, even when a lower blocker has an illegal attacker.
    assert_eq!(
        check(&h, &[(1, &[99]), (4, &[11]), (9, &[11])]),
        Err(BlockIllegal::NotEligible(o(4)))
    );
    // Attacker legality before capacity of a lower blocker; ascending attacker.
    assert_eq!(
        check(&h, &[(1, &[11, 12]), (3, &[98, 99])]),
        Err(BlockIllegal::IllegalAttacker(o(3), o(98)))
    );
    // Capacity before restrictions; ascending blocker.
    assert_eq!(
        check(&h, &[(1, &[11]), (2, &[11, 12]), (3, &[11, 12])]),
        Err(BlockIllegal::OverCapacity {
            blocker: o(2),
            capacity: 1
        })
    );
    // Restrictions before requirements.
    assert_eq!(
        check(&h, &[(1, &[11])]),
        Err(BlockIllegal::RestrictionDisobeyed(e(1)))
    );
    assert_eq!(
        check(&h, &[(3, &[11])]),
        Err(BlockIllegal::FewerRequirementsThanMax { obeyed: 0, max: 1 })
    );
    assert_eq!(check(&h, &[(2, &[12]), (3, &[11])]), Ok(1));
}

// ---------------------------------------------------------------------------------------------
// 2. Pair and group restrictions (CR 509.1b, 506.5, 702.16f)
// ---------------------------------------------------------------------------------------------

#[test]
fn req_turn_002_spec_pair_restrictions_509_1b() {
    // REQ-TURN-002; CR 509.1b ("can't block", "can't block [attacker]"), 702.16f
    // (protection-style: the selected blockers can't block the protected attacker).
    let h = H::new(&[1, 2, 3], &[11, 12, 13]).with_rules(&[
        fx(1, RuleKind::BlockRestriction)
            .blockers(&[1])
            .with("rule", json!("CANT_BLOCK")),
        fx(2, RuleKind::BlockRestriction)
            .blockers(&[2])
            .attackers(&[12]),
        fx(3, RuleKind::BlockRestriction).attackers(&[13]),
    ]);
    assert_eq!(
        listed(&h),
        vec![(2, vec![11], 1), (3, vec![11, 12], 1)],
        "1 can't block; 2 can't block 12; nobody can block 13"
    );
    assert_eq!(
        check(&h, &[(1, &[11])]),
        Err(BlockIllegal::RestrictionDisobeyed(e(1)))
    );
    assert_eq!(
        check(&h, &[(2, &[12])]),
        Err(BlockIllegal::RestrictionDisobeyed(e(2)))
    );
    assert_eq!(
        check(&h, &[(3, &[13])]),
        Err(BlockIllegal::RestrictionDisobeyed(e(3)))
    );
    assert!(legal(&h, &[(2, &[11]), (3, &[12])]));
    // Both selectors absent: no creature can block anything.
    let h = H::new(&[1, 2], &[11]).with_rules(&[fx(1, RuleKind::BlockRestriction)]);
    assert!(listed(&h).is_empty());
    assert!(legal(&h, &[]));
    assert!(!legal(&h, &[(2, &[11])]));
}

#[test]
fn req_turn_002_spec_selectors_absent_not_called_509_1b() {
    // REQ-TURN-002; CR 509.1b-d: a selector param that is absent selects every creature and the
    // host is never asked about it; a present one is asked.
    let h = H::new(&[1, 2], &[11, 12]).with_rules(&[
        fx(1, RuleKind::BlockRestriction).with("other", json!(1)),
        fx(2, RuleKind::BlockRestriction).with("notAlone", json!(true)),
        fx(3, RuleKind::Evasion).with("minBlockers", json!(1)),
        fx(4, RuleKind::Evasion),
        fx(5, RuleKind::BlockRequirement),
        fx(6, RuleKind::BlockCost).cost(vec![CostAST::TapSource]),
        fx(7, RuleKind::BlockCapacity).with("additional", json!(1)),
    ]);
    let _ = block_options(&h);
    let _ = max_block_requirements(&h);
    for d in [
        decl(&[]),
        decl(&[(1, &[11])]),
        decl(&[(1, &[11, 12]), (2, &[12])]),
    ] {
        let _ = check_block_declaration(&h, &d);
        let _ = block_requirements_obeyed(&h, &d);
        let _ = block_costs(&h, &d);
    }
    let (after, _) = run(h.clone(), &decl(&[(1, &[11]), (2, &[11])]));
    assert_eq!(h.calls.absent.get(), 0, "selector asked though absent");
    assert_eq!(after.calls.absent.get(), 0, "selector asked though absent");
    // Absent means every creature: the requirement binds each blocker; the costs apply to all.
    let h = H::new(&[1, 2], &[11, 12]).with_rules(&[
        fx(1, RuleKind::BlockRequirement),
        fx(2, RuleKind::BlockCost)
            .with("per", json!("EACH_BLOCK"))
            .cost(vec![CostAST::TapSource]),
    ]);
    assert_eq!(max_block_requirements(&h), 0, "every block is cost-gated");
    assert_eq!(block_costs(&h, &decl(&[(1, &[11]), (2, &[12])])).len(), 2);
    let h = H::new(&[1, 2], &[11, 12]).with_rules(&[fx(1, RuleKind::BlockRequirement)]);
    assert_eq!(max_block_requirements(&h), 2);
    assert_eq!(h.calls.absent.get(), 0);
    // Present selectors are evaluated by the host.
    let h = H::new(&[1, 2], &[11, 12]).with_rules(&[fx(1, RuleKind::BlockRestriction)
        .blockers(&[1])
        .attackers(&[11])]);
    assert_eq!(listed(&h), vec![(1, vec![12], 1), (2, vec![11, 12], 1)]);
    assert!(h.calls.blocker.get() > 0 && h.calls.attacker.get() > 0);
    assert_eq!(h.calls.absent.get(), 0);
}

#[test]
fn req_turn_002_spec_not_alone_506_5() {
    // REQ-TURN-002; CR 506.5, 509.1b: a selected blocker can't be declared if it would be the
    // only declared blocker; group restrictions are not pre-applied to the options.
    let h = H::new(&[1, 2, 3], &[11, 12]).with_rules(&[fx(1, RuleKind::BlockRestriction)
        .blockers(&[1])
        .attackers(&[12]) // ignored in the notAlone form
        .with("notAlone", json!(true))]);
    assert_eq!(
        listed(&h),
        vec![
            (1, vec![11, 12], 1),
            (2, vec![11, 12], 1),
            (3, vec![11, 12], 1)
        ]
    );
    assert_eq!(
        check(&h, &[(1, &[11])]),
        Err(BlockIllegal::RestrictionDisobeyed(e(1)))
    );
    // An empty set is not a declared blocker: 1 is still alone.
    assert_eq!(
        check(&h, &[(1, &[11]), (2, &[])]),
        Err(BlockIllegal::RestrictionDisobeyed(e(1)))
    );
    assert!(legal(&h, &[(1, &[11]), (2, &[12])]));
    assert!(legal(&h, &[(1, &[12]), (3, &[12])]));
    assert!(legal(&h, &[(2, &[11])]), "2 alone is not selected");
    assert!(legal(&h, &[]));
    // Two creatures that can't block alone may block together.
    let h = H::new(&[1, 2], &[11]).with_rules(&[
        fx(1, RuleKind::BlockRestriction)
            .blockers(&[1])
            .with("notAlone", json!(true)),
        fx(2, RuleKind::BlockRestriction)
            .blockers(&[2])
            .with("notAlone", json!(true)),
    ]);
    assert!(legal(&h, &[(1, &[11]), (2, &[11])]));
    assert_eq!(
        check(&h, &[(2, &[11])]),
        Err(BlockIllegal::RestrictionDisobeyed(e(2)))
    );
}

#[test]
fn req_turn_002_spec_malformed_not_alone_ignored() {
    // REQ-TURN-002; CR 509.1b; R12: a "notAlone" that is not `true` makes the whole entry
    // ignored (neither a group nor a pair restriction).
    for bad in [
        json!(false),
        json!(1),
        json!("true"),
        json!(null),
        json!([true]),
    ] {
        let h = H::new(&[1], &[11]).with_rules(&[fx(1, RuleKind::BlockRestriction)
            .blockers(&[1])
            .with("notAlone", bad.clone())]);
        assert_eq!(check(&h, &[(1, &[11])]), Ok(0), "notAlone {bad}");
        assert_eq!(listed(&h), vec![(1, vec![11], 1)]);
    }
}

#[test]
fn req_turn_002_spec_restriction_application_order_509_1b() {
    // REQ-TURN-002; CR 509.1b: the first disobeyed restriction in application order.
    let h = H::new(&[1], &[11]).with_rules(&[
        fx(7, RuleKind::BlockRestriction),
        fx(3, RuleKind::BlockRestriction),
    ]);
    assert_eq!(
        check(&h, &[(1, &[11])]),
        Err(BlockIllegal::RestrictionDisobeyed(e(7)))
    );
    let h = H::new(&[1], &[11]).with_rules(&[
        fx(3, RuleKind::BlockRestriction),
        fx(7, RuleKind::BlockRestriction),
    ]);
    assert_eq!(
        check(&h, &[(1, &[11])]),
        Err(BlockIllegal::RestrictionDisobeyed(e(3)))
    );
}

#[test]
fn req_turn_002_blocked_by_every_creature_or_by_none() {
    // REQ-TURN-002; CR 509.1b: an attacker that can't be blocked unless all creatures block it.
    let h = H::new(&[1, 2], &[11])
        .with_rules(&[fx(1, RuleKind::Evasion).with("blockedByAll", json!(true))]);
    assert!(legal(&h, &[]));
    assert!(!legal(&h, &[(1, &[11])]));
    assert!(legal(&h, &[(1, &[11]), (2, &[11])]));
}

#[test]
fn req_turn_002_spec_block_kinds_apply_to_defending_player() {
    // REQ-TURN-002; CR 509.1b-d: BLOCK_* entries count only when they modify the defending
    // player's rules, and so does EVASION (REQ-DSL-013).
    let h = H::new(&[1, 2], &[11]).with_rules(&[
        fx(1, RuleKind::BlockRestriction).for_players(&[1]),
        fx(2, RuleKind::BlockRequirement).for_players(&[1]),
        fx(3, RuleKind::BlockCost)
            .for_players(&[1])
            .cost(vec![CostAST::TapSource]),
        fx(4, RuleKind::BlockCapacity)
            .for_players(&[1])
            .with("max", json!("UNBOUNDED")),
    ]);
    assert_eq!(listed(&h), vec![(1, vec![11], 1), (2, vec![11], 1)]);
    assert_eq!(max_block_requirements(&h), 0);
    assert!(block_costs(&h, &decl(&[(1, &[11])])).is_empty());
    assert!(legal(&h, &[(1, &[11])]));
    let h = H::new(&[1, 2], &[11])
        .with_rules(&[fx(1, RuleKind::Evasion).for_players(&[1]).only_by(&[2])]);
    assert_eq!(listed(&h), vec![(1, vec![11], 1), (2, vec![11], 1)]);
    let h = H::new(&[1, 2], &[11]).with_rules(&[fx(1, RuleKind::Evasion).only_by(&[2])]);
    assert_eq!(listed(&h), vec![(2, vec![11], 1)]);
    assert_eq!(
        check(&h, &[(1, &[11])]),
        Err(BlockIllegal::RestrictionDisobeyed(e(1)))
    );
}

// ---------------------------------------------------------------------------------------------
// 3. Evasion (CR 509.1b, 702.9b, 702.14c, 702.28b, 702.111b, 702.118b)
// ---------------------------------------------------------------------------------------------

#[test]
fn req_turn_002_spec_evasion_flying_reach_style_702_9b() {
    // REQ-TURN-002; CR 509.1b, 702.9b: attacker 11 can be blocked only by blockers 2 (flying)
    // and 3 (reach); attacker 12 has no evasion.
    let h = H::new(&[1, 2, 3], &[11, 12])
        .with_rules(&[fx(1, RuleKind::Evasion).attackers(&[11]).only_by(&[2, 3])]);
    assert_eq!(
        listed(&h),
        vec![(1, vec![12], 1), (2, vec![11, 12], 1), (3, vec![11, 12], 1)]
    );
    assert_eq!(
        check(&h, &[(1, &[11])]),
        Err(BlockIllegal::RestrictionDisobeyed(e(1)))
    );
    assert!(legal(&h, &[(1, &[12]), (2, &[11]), (3, &[11])]));
}

#[test]
fn req_turn_002_spec_evasion_shadow_skulk_landwalk_style() {
    // REQ-TURN-002; CR 509.1b, 702.28b (shadow both ways), 702.118b (skulk: decided by the host
    // in the context of both creatures), 702.14c (landwalk: no blocker allowed).
    // Blocker 3 has shadow; attacker 11 has shadow; 12 has skulk; 13 has landwalk; 14 and 12
    // lack shadow.
    let h = H::new(&[1, 2, 3], &[11, 12, 13, 14]).with_rules(&[
        fx(1, RuleKind::Evasion).attackers(&[11]).only_by(&[3]),
        fx(2, RuleKind::Evasion)
            .attackers(&[12, 14])
            .only_by(&[1, 2]),
        fx(3, RuleKind::Evasion)
            .attackers(&[12])
            .only_pairs(&[(1, 12)]),
        fx(4, RuleKind::Evasion).attackers(&[13]).only_by(&[]),
    ]);
    assert_eq!(
        listed(&h),
        vec![(1, vec![12, 14], 1), (2, vec![14], 1), (3, vec![11], 1)]
    );
    assert_eq!(
        check(&h, &[(3, &[14])]),
        Err(BlockIllegal::RestrictionDisobeyed(e(2)))
    );
    assert_eq!(
        check(&h, &[(2, &[12])]),
        Err(BlockIllegal::RestrictionDisobeyed(e(3)))
    );
    assert_eq!(
        check(&h, &[(1, &[13])]),
        Err(BlockIllegal::RestrictionDisobeyed(e(4)))
    );
    assert!(h.calls.pair.get() > 0);
    assert!(legal(&h, &[(1, &[12]), (2, &[14]), (3, &[11])]));
}

#[test]
fn req_turn_002_spec_evasion_cumulative_509_1b_example() {
    // REQ-TURN-002; CR 509.1b example: an attacker with flying and shadow can't be blocked by a
    // creature with flying but without shadow. 1: flying; 2: flying and shadow; 3: shadow.
    let h = H::new(&[1, 2, 3], &[11]).with_rules(&[
        fx(1, RuleKind::Evasion).attackers(&[11]).only_by(&[1, 2]),
        fx(2, RuleKind::Evasion).attackers(&[11]).only_by(&[2, 3]),
    ]);
    assert_eq!(listed(&h), vec![(2, vec![11], 1)]);
    assert_eq!(
        check(&h, &[(1, &[11])]),
        Err(BlockIllegal::RestrictionDisobeyed(e(2)))
    );
    assert_eq!(
        check(&h, &[(3, &[11])]),
        Err(BlockIllegal::RestrictionDisobeyed(e(1)))
    );
    assert!(legal(&h, &[(2, &[11])]));
}

#[test]
fn req_turn_002_spec_menace_min_blockers_702_111b() {
    // REQ-TURN-002; CR 702.111b: minBlockers 2; default attackers selector is every attacker.
    let h = H::new(&[1, 2, 3], &[11, 12])
        .with_rules(&[fx(1, RuleKind::Evasion).with("minBlockers", json!(2))]);
    assert_eq!(
        listed(&h).len(),
        3,
        "group restrictions are not pre-applied"
    );
    assert_eq!(
        check(&h, &[(1, &[11])]),
        Err(BlockIllegal::RestrictionDisobeyed(e(1)))
    );
    assert_eq!(
        check(&h, &[(1, &[11]), (2, &[12])]),
        Err(BlockIllegal::RestrictionDisobeyed(e(1)))
    );
    assert!(legal(&h, &[(1, &[11]), (2, &[11])]));
    assert!(legal(&h, &[(1, &[11]), (2, &[11]), (3, &[11])]));
    assert!(legal(&h, &[]), "zero blockers never violates");
    // Only the selected attacker has menace.
    let h = H::new(&[1, 2], &[11, 12]).with_rules(&[fx(1, RuleKind::Evasion)
        .attackers(&[11])
        .with("minBlockers", json!(2))]);
    assert!(legal(&h, &[(1, &[12])]));
    assert!(!legal(&h, &[(1, &[11])]));
}

#[test]
fn req_turn_002_spec_max_blockers_509_1b() {
    // REQ-TURN-002; CR 509.1b: "can't be blocked by more than one creature" (maxBlockers 1).
    let h = H::new(&[1, 2], &[11, 12]).with_rules(&[fx(1, RuleKind::Evasion)
        .attackers(&[11])
        .with("maxBlockers", json!(1))]);
    assert_eq!(listed(&h), vec![(1, vec![11, 12], 1), (2, vec![11, 12], 1)]);
    assert!(legal(&h, &[(1, &[11])]));
    assert!(legal(&h, &[(1, &[11]), (2, &[12])]));
    assert!(legal(&h, &[(1, &[12]), (2, &[12])]));
    assert_eq!(
        check(&h, &[(1, &[11]), (2, &[11])]),
        Err(BlockIllegal::RestrictionDisobeyed(e(1)))
    );
    // maxBlockers 0 with zero blockers is never in violation.
    let h = H::new(&[1], &[11, 12]).with_rules(&[fx(1, RuleKind::Evasion)
        .attackers(&[11])
        .with("maxBlockers", json!(0))]);
    assert!(legal(&h, &[]));
    assert!(legal(&h, &[(1, &[12])]));
    assert!(!legal(&h, &[(1, &[11])]));
}

#[test]
fn req_turn_002_spec_malformed_min_max_ignored() {
    // REQ-TURN-002; CR 509.1b; R12: a min/max that is not an unsigned integer makes the whole
    // entry ignored, its "blockedOnlyBy" and its other bound included.
    for (key, other) in [
        ("minBlockers", "maxBlockers"),
        ("maxBlockers", "minBlockers"),
    ] {
        for bad in [
            json!(-1),
            json!("2"),
            json!(1.5),
            json!(null),
            json!(true),
            json!([2]),
            json!({ "n": 2 }),
        ] {
            let h = H::new(&[1, 2], &[11]).with_rules(&[fx(1, RuleKind::Evasion)
                .with(key, bad.clone())
                .with(other, json!(2))
                .only_by(&[2])]);
            assert!(legal(&h, &[(1, &[11])]), "{key} {bad}");
            assert_eq!(listed(&h), vec![(1, vec![11], 1), (2, vec![11], 1)]);
        }
    }
    // Huge bounds: a huge max never binds, a huge min forbids any block of that attacker.
    let h = H::new(&[1, 2], &[11])
        .with_rules(&[fx(1, RuleKind::Evasion).with("maxBlockers", json!(u64::MAX))]);
    assert!(legal(&h, &[(1, &[11]), (2, &[11])]));
    let h = H::new(&[1, 2], &[11])
        .with_rules(&[fx(1, RuleKind::Evasion).with("minBlockers", json!(u64::MAX))]);
    assert!(!legal(&h, &[(1, &[11]), (2, &[11])]));
    assert!(legal(&h, &[]));
}

// ---------------------------------------------------------------------------------------------
// 4. Menace with requirements (CR 509.1c example; REQ-TEST-001)
// ---------------------------------------------------------------------------------------------

#[test]
fn req_turn_002_req_test_001_menace_with_requirements_509_1c() {
    // REQ-TURN-002, REQ-TEST-001 ("menace with requirements"); CR 509.1c example, 702.111b:
    // creature 1 blocks if able, creature 2 has no abilities, attacker 11 has menace. Only the
    // declaration in which both block is legal.
    let h = H::new(&[1, 2], &[11]).with_rules(&[
        fx(1, RuleKind::Evasion)
            .attackers(&[11])
            .with("minBlockers", json!(2)),
        fx(2, RuleKind::BlockRequirement).blockers(&[1]),
    ]);
    assert_eq!(max_block_requirements(&h), 1);
    assert_eq!(block_options(&h).max_requirements, 1);
    assert_eq!(check(&h, &[(1, &[11]), (2, &[11])]), Ok(1));
    // Only the first: violates the menace restriction.
    assert_eq!(
        check(&h, &[(1, &[11])]),
        Err(BlockIllegal::RestrictionDisobeyed(e(1)))
    );
    // Only the second: violates the restriction (and the requirement).
    assert_eq!(
        check(&h, &[(2, &[11])]),
        Err(BlockIllegal::RestrictionDisobeyed(e(1)))
    );
    // Neither: fulfils the restriction but not the requirement.
    assert_eq!(
        check(&h, &[]),
        Err(BlockIllegal::FewerRequirementsThanMax { obeyed: 0, max: 1 })
    );
    // declare_blockers accepts exactly the legal one.
    let (after, out) = run(h.clone(), &decl(&[(1, &[11]), (2, &[11])]));
    assert_eq!(
        out,
        Ok(BlockOutcome::Declared {
            blocked: ids(&[11]),
            unblocked: vec![]
        })
    );
    assert_eq!(after.blocked_map(), [(o(11), true)].into_iter().collect());
    let (after, out) = run(h, &decl(&[(1, &[11])]));
    assert_eq!(
        out,
        Ok(BlockOutcome::Illegal(BlockIllegal::RestrictionDisobeyed(
            e(1)
        )))
    );
    assert!(after.blocked_calls.is_empty());
}

// ---------------------------------------------------------------------------------------------
// 5. Requirements (CR 509.1c)
// ---------------------------------------------------------------------------------------------

#[test]
fn req_turn_002_spec_requirements_per_entry_and_blocker_509_1c() {
    // REQ-TURN-002; CR 509.1c: one requirement per (entry, selected eligible blocker); duplicate
    // entries count separately; obeyed iff the blocker blocks a selected attacker.
    let h = H::new(&[1, 2, 3], &[11, 12]).with_rules(&[
        fx(1, RuleKind::BlockRequirement).blockers(&[1]),
        fx(2, RuleKind::BlockRequirement).blockers(&[1]),
        fx(3, RuleKind::BlockRequirement)
            .blockers(&[2, 3])
            .attackers(&[12]),
    ]);
    assert_eq!(max_block_requirements(&h), 4);
    assert_eq!(
        block_requirements_obeyed(&h, &decl(&[(1, &[11]), (2, &[11]), (3, &[12])])),
        3
    );
    assert_eq!(
        check(&h, &[(1, &[11]), (2, &[11]), (3, &[12])]),
        Err(BlockIllegal::FewerRequirementsThanMax { obeyed: 3, max: 4 })
    );
    assert_eq!(check(&h, &[(1, &[12]), (2, &[12]), (3, &[12])]), Ok(4));
    assert_eq!(check(&h, &[(1, &[11]), (2, &[12]), (3, &[12])]), Ok(4));
    assert_eq!(
        block_requirements_obeyed(&h, &decl(&[(1, &[]), (2, &[])])),
        0,
        "empty sets block nothing"
    );
}

#[test]
fn req_turn_002_spec_unobeyable_requirements_do_not_count_509_1c() {
    // REQ-TURN-002; CR 509.1c: requirements that can't be obeyed without disobeying a
    // restriction (tapped, can't block, evasion, attacker not blockable) are not in the maximum.
    let mut h = H::new(&[1, 2, 3, 4], &[11]);
    h.cands[0].tapped = true;
    let h = h.with_rules(&[
        fx(1, RuleKind::BlockRequirement).blockers(&[1, 2, 3]),
        fx(2, RuleKind::BlockRestriction).blockers(&[2]),
        fx(3, RuleKind::Evasion).attackers(&[11]).only_by(&[4]),
        fx(4, RuleKind::BlockRequirement)
            .blockers(&[4])
            .attackers(&[99]),
    ]);
    assert_eq!(max_block_requirements(&h), 0);
    assert_eq!(check(&h, &[]), Ok(0));
    assert_eq!(check(&h, &[(4, &[11])]), Ok(0));
}

#[test]
fn req_turn_002_spec_requirements_compete_509_1c() {
    // REQ-TURN-002; CR 509.1c: the maximum respects restrictions jointly: two "must block 11"
    // requirements, but 11 can't be blocked by more than one creature.
    let h = H::new(&[1, 2], &[11, 12]).with_rules(&[
        fx(1, RuleKind::BlockRequirement)
            .blockers(&[1, 2])
            .attackers(&[11]),
        fx(2, RuleKind::Evasion)
            .attackers(&[11])
            .with("maxBlockers", json!(1)),
    ]);
    assert_eq!(max_block_requirements(&h), 1);
    assert_eq!(check(&h, &[(1, &[11])]), Ok(1));
    assert_eq!(check(&h, &[(2, &[11]), (1, &[12])]), Ok(1));
    assert!(!legal(&h, &[(1, &[12])]));
}

#[test]
fn req_turn_002_spec_must_be_blocked_if_able_509_1c() {
    // REQ-TURN-002; CR 509.1c ("must be blocked if able", logged modelling decision): an
    // attackers selector without a blockers selector is a requirement on each able blocker.
    let h = H::new(&[1, 2], &[11, 12])
        .with_rules(&[fx(1, RuleKind::BlockRequirement).attackers(&[11])]);
    assert_eq!(max_block_requirements(&h), 2);
    assert_eq!(
        check(&h, &[(1, &[11])]),
        Err(BlockIllegal::FewerRequirementsThanMax { obeyed: 1, max: 2 })
    );
    assert_eq!(
        check(&h, &[(1, &[11]), (2, &[12])]),
        Err(BlockIllegal::FewerRequirementsThanMax { obeyed: 1, max: 2 })
    );
    assert_eq!(check(&h, &[(1, &[11]), (2, &[11])]), Ok(2));
    // With "can't be blocked by more than one creature" only one blocker can obey.
    let h = H::new(&[1, 2], &[11, 12]).with_rules(&[
        fx(1, RuleKind::BlockRequirement).attackers(&[11]),
        fx(2, RuleKind::Evasion)
            .attackers(&[11])
            .with("maxBlockers", json!(1)),
    ]);
    assert_eq!(max_block_requirements(&h), 1);
    assert!(legal(&h, &[(2, &[11])]));
    assert!(!legal(&h, &[]));
}

// ---------------------------------------------------------------------------------------------
// 6. Cost-gated requirements (CR 509.1c, 509.1d)
// ---------------------------------------------------------------------------------------------

#[test]
fn req_turn_002_spec_cost_gated_requirement_not_obligation_509_1c() {
    // REQ-TURN-002; CR 509.1c: a creature that can't block unless a cost is paid is not
    // required to block; paying voluntarily is legal and may obey more than the maximum.
    let h = H::new(&[1], &[11]).with_rules(&[
        fx(1, RuleKind::BlockRequirement).blockers(&[1]),
        fx(2, RuleKind::BlockCost)
            .blockers(&[1])
            .cost(vec![mana("{1}")]),
    ]);
    assert_eq!(max_block_requirements(&h), 0);
    assert_eq!(check(&h, &[]), Ok(0));
    assert_eq!(check(&h, &[(1, &[11])]), Ok(1));
    let h = H::new(&[1, 2], &[11]).with_rules(&[
        fx(1, RuleKind::BlockRequirement).blockers(&[1, 2]),
        fx(2, RuleKind::BlockCost)
            .blockers(&[2])
            .cost(vec![mana("{1}")]),
    ]);
    assert_eq!(max_block_requirements(&h), 1);
    assert_eq!(check(&h, &[(1, &[11]), (2, &[11])]), Ok(2));
    assert_eq!(check(&h, &[(2, &[11])]), Ok(1));
    assert_eq!(check(&h, &[(1, &[11])]), Ok(1));
    assert_eq!(
        check(&h, &[]),
        Err(BlockIllegal::FewerRequirementsThanMax { obeyed: 0, max: 1 })
    );
}

#[test]
fn req_turn_002_spec_cost_only_for_selected_attacker_509_1c() {
    // REQ-TURN-002; CR 509.1c-d: a cost on blocking attacker 12 leaves 11 free, so the
    // requirement is still an obligation; a BLOCK_COST without a cost list has no effect.
    let h = H::new(&[1], &[11, 12]).with_rules(&[
        fx(1, RuleKind::BlockRequirement).blockers(&[1]),
        fx(2, RuleKind::BlockCost)
            .attackers(&[12])
            .cost(vec![mana("{1}")]),
    ]);
    assert_eq!(max_block_requirements(&h), 1);
    assert!(!legal(&h, &[]));
    assert!(legal(&h, &[(1, &[11])]));
    assert!(legal(&h, &[(1, &[12])]), "paying voluntarily");
    let h = H::new(&[1], &[11]).with_rules(&[
        fx(1, RuleKind::BlockRequirement).blockers(&[1]),
        fx(2, RuleKind::BlockCost).blockers(&[1]),
    ]);
    assert_eq!(max_block_requirements(&h), 1);
    assert!(block_costs(&h, &decl(&[(1, &[11])])).is_empty());
    // Cost-gated pairs are still listed.
    let h = H::new(&[1], &[11]).with_rules(&[fx(1, RuleKind::BlockCost).cost(vec![mana("{1}")])]);
    assert_eq!(listed(&h), vec![(1, vec![11], 1)]);
}

// ---------------------------------------------------------------------------------------------
// 7. Capacity (CR 509.1a; BLOCK_CAPACITY is data)
// ---------------------------------------------------------------------------------------------

#[test]
fn req_turn_002_spec_capacity_default_one_509_1a() {
    // REQ-TURN-002; CR 509.1a ("chooses one creature for it to block"): default capacity 1.
    let h = H::new(&[1], &[11, 12]);
    assert_eq!(
        check(&h, &[(1, &[11, 12])]),
        Err(BlockIllegal::OverCapacity {
            blocker: o(1),
            capacity: 1
        })
    );
    assert_eq!(listed(&h), vec![(1, vec![11, 12], 1)]);
}

/// The capacity `check_block_declaration` gives `blocker` among five attackers (None: it can't
/// block even one).
fn capacity_of(list: &[Fx], blocker: u64) -> Option<u64> {
    let atk = [11, 12, 13, 14, 15];
    let h = H::new(&[1, 2], &atk).with_rules(list);
    let mut best = None;
    for n in 1..=atk.len() {
        match check_block_declaration(&h, &decl(&[(blocker, &atk[..n])])) {
            Ok(_) => best = Some(u64::try_from(n).unwrap()),
            Err(BlockIllegal::OverCapacity {
                blocker: b,
                capacity,
            }) => {
                assert_eq!(b, o(blocker));
                assert_eq!(Some(capacity), best, "reported capacity");
                return best;
            }
            Err(other) => panic!("{other:?}"),
        }
    }
    best
}

#[test]
fn req_turn_002_spec_capacity_params_509_1a() {
    // REQ-TURN-002; CR 509.1a (capacity as data): "additional" adds to 1, "max" sets it, the
    // greater wins, "UNBOUNDED" is any number, and the blockers selector limits the entry.
    let add = |id: u64, n: Value| fx(id, RuleKind::BlockCapacity).with("additional", n);
    let max = |id: u64, n: Value| fx(id, RuleKind::BlockCapacity).with("max", n);
    assert_eq!(capacity_of(&[], 1), Some(1));
    assert_eq!(capacity_of(&[add(1, json!(1))], 1), Some(2));
    assert_eq!(
        capacity_of(&[add(1, json!(1)), add(2, json!(2))], 1),
        Some(4)
    );
    assert_eq!(capacity_of(&[max(1, json!(3))], 1), Some(3));
    assert_eq!(
        capacity_of(&[max(1, json!(0))], 1),
        Some(1),
        "never below 1"
    );
    assert_eq!(
        capacity_of(&[max(1, json!(3)), add(2, json!(1))], 1),
        Some(3)
    );
    assert_eq!(
        capacity_of(&[max(1, json!(2)), add(2, json!(2))], 1),
        Some(3)
    );
    assert_eq!(
        capacity_of(&[max(1, json!(2)), max(2, json!(4))], 1),
        Some(4)
    );
    assert_eq!(
        capacity_of(&[max(1, json!("UNBOUNDED")), max(2, json!(2))], 1),
        Some(5)
    );
    // Selector: only blocker 2 gets the extra capacity.
    assert_eq!(capacity_of(&[add(1, json!(1)).blockers(&[2])], 1), Some(1));
    assert_eq!(capacity_of(&[add(1, json!(1)).blockers(&[2])], 2), Some(2));
    // Malformed values: the whole entry is ignored.
    for bad in [
        json!(-1),
        json!("2"),
        json!(1.5),
        json!(null),
        json!(true),
        json!("unbounded"),
        json!([3]),
    ] {
        assert_eq!(capacity_of(&[max(1, bad.clone())], 1), Some(1), "max {bad}");
        assert_eq!(
            capacity_of(&[add(1, bad.clone())], 1),
            Some(1),
            "additional {bad}"
        );
    }
    assert_eq!(
        capacity_of(&[max(1, json!(3)).with("additional", json!("x"))], 1),
        Some(1),
        "a malformed additional voids the max too"
    );
    assert_eq!(
        capacity_of(&[add(1, json!(1)).with("max", json!(-2))], 1),
        Some(1),
        "a malformed max voids the additional too"
    );
    // Huge values never panic and never bind.
    assert_eq!(capacity_of(&[add(1, json!(u64::MAX))], 1), Some(5));
    assert_eq!(
        capacity_of(&[add(1, json!(u64::MAX)), add(2, json!(u64::MAX))], 1),
        Some(5)
    );
    assert_eq!(capacity_of(&[max(1, json!(u64::MAX))], 1), Some(5));
}

#[test]
fn req_turn_002_spec_capacity_in_options_capped_at_list_509_1a() {
    // REQ-TURN-002; CR 509.1a: the capacity element of `block_options` is capped at the length
    // of the blocker's list (unbounded -> that length).
    let h = H::new(&[1, 2, 3], &[11, 12, 13]).with_rules(&[
        fx(1, RuleKind::BlockCapacity)
            .blockers(&[1])
            .with("max", json!("UNBOUNDED")),
        fx(2, RuleKind::BlockCapacity)
            .blockers(&[2])
            .with("max", json!(5)),
        fx(3, RuleKind::BlockCapacity)
            .blockers(&[3])
            .with("additional", json!(1)),
        fx(4, RuleKind::BlockRestriction)
            .blockers(&[1, 2])
            .attackers(&[13]),
    ]);
    assert_eq!(
        listed(&h),
        vec![
            (1, vec![11, 12], 2),
            (2, vec![11, 12], 2),
            (3, vec![11, 12, 13], 2)
        ]
    );
    assert!(legal(&h, &[(1, &[11, 12]), (2, &[11, 12]), (3, &[12, 13])]));
}

// ---------------------------------------------------------------------------------------------
// 8. Costs (CR 509.1d-f, 734.1)
// ---------------------------------------------------------------------------------------------

fn locked_generic(items: &[CostAST]) -> u64 {
    match total_block_cost(items).expect("lockable").mana() {
        crate::casting::ManaPart::Payable(m) => m.generic,
        crate::casting::ManaPart::Unpayable => panic!("unpayable"),
    }
}

#[test]
fn req_turn_002_spec_costs_per_blocker_and_per_block_509_1d() {
    // REQ-TURN-002; CR 509.1d: EACH_BLOCKER (default; an unrecognised "per" is read as it)
    // charges once per selected blocker blocking a selected attacker; EACH_BLOCK once per pair.
    let d = decl(&[(1, &[11, 12]), (2, &[11]), (3, &[13])]);
    let base = H::new(&[1, 2, 3], &[11, 12, 13]);
    let wide = |f: Fx| {
        base.clone().with_rules(&[
            f,
            fx(9, RuleKind::BlockCapacity).with("max", json!("UNBOUNDED")),
        ])
    };
    let c = fx(1, RuleKind::BlockCost).cost(vec![mana("{2}")]);
    assert!(check_block_declaration(&wide(c.clone()), &d).is_ok());
    assert_eq!(block_costs(&wide(c.clone()), &d).len(), 3);
    assert_eq!(locked_generic(&block_costs(&wide(c.clone()), &d)), 6);
    for per in [json!("EACH_BLOCKER"), json!("SOMETHING_ELSE"), json!(7)] {
        let f = c.clone().with("per", per.clone());
        assert_eq!(block_costs(&wide(f), &d).len(), 3, "per {per}");
    }
    let each_block = c.clone().with("per", json!("EACH_BLOCK"));
    assert_eq!(block_costs(&wide(each_block.clone()), &d).len(), 4);
    assert_eq!(locked_generic(&block_costs(&wide(each_block), &d)), 8);
    // Selectors: only blocker 1 blocking attacker 12 is charged.
    let sel = c.clone().blockers(&[1, 3]).attackers(&[12]);
    assert_eq!(block_costs(&wide(sel.clone()), &d).len(), 1);
    assert!(block_costs(&wide(sel), &decl(&[(1, &[11])])).is_empty());
    let sel_pairs = c
        .blockers(&[1, 2])
        .attackers(&[11, 12])
        .with("per", json!("EACH_BLOCK"));
    assert_eq!(block_costs(&wide(sel_pairs), &d).len(), 3);
    assert!(block_costs(&base, &d).is_empty());
    assert!(block_costs(&wide(fx(1, RuleKind::BlockCost)), &d).is_empty());
    // An empty declaration costs nothing.
    let h = base.with_rules(&[fx(1, RuleKind::BlockCost).cost(vec![mana("{2}")])]);
    assert!(block_costs(&h, &decl(&[])).is_empty());
    assert!(block_costs(&h, &decl(&[(1, &[])])).is_empty());
}

#[test]
fn req_turn_002_spec_cost_order_509_1d() {
    // REQ-TURN-002; CR 509.1d: entries in application order, blocker then attacker ascending.
    let h = H::new(&[1, 2], &[11, 12]).with_rules(&[
        fx(5, RuleKind::BlockCost).cost(vec![CostAST::TapSource]),
        fx(2, RuleKind::BlockCost)
            .with("per", json!("EACH_BLOCK"))
            .cost(vec![CostAST::UntapSource, mana("{1}")]),
        fx(9, RuleKind::BlockCapacity).with("additional", json!(1)),
    ]);
    let items = block_costs(&h, &decl(&[(2, &[11, 12]), (1, &[12])]));
    assert_eq!(
        items,
        vec![
            CostAST::TapSource,
            CostAST::TapSource,
            CostAST::UntapSource,
            mana("{1}"),
            CostAST::UntapSource,
            mana("{1}"),
            CostAST::UntapSource,
            mana("{1}"),
        ]
    );
    assert_eq!(total_block_cost(&items), total_attack_cost(&items));
    assert_eq!(locked_generic(&items), 3);
}

#[test]
fn req_turn_002_spec_total_block_cost_matches_attack_509_1d() {
    // REQ-TURN-002; CR 509.1d: total_block_cost has the semantics of total_attack_cost.
    let cases = vec![
        vec![],
        vec![mana("{2}")],
        vec![mana("{X}")],
        vec![CostAST::TapSource, mana("{1}"), mana("{3}")],
        vec![CostAST::UntapSource],
    ];
    for items in cases {
        assert_eq!(
            total_block_cost(&items),
            total_attack_cost(&items),
            "{items:?}"
        );
    }
    assert!(total_block_cost(&[mana("{X}")]).is_err());
}

fn taxed(blockers: &[u64], attackers: &[u64]) -> H {
    H::new(blockers, attackers).with_rules(&[fx(1, RuleKind::BlockCost).cost(vec![mana("{1}")])])
}

#[test]
fn req_turn_002_spec_declare_payable_cost_509_1d_g() {
    // REQ-TURN-002; CR 509.1d-h: the cost is paid, the creatures block, the flags are set.
    let mut h = taxed(&[1, 2], &[11, 12]);
    h.add_mana(2);
    let (after, out) = run(h, &decl(&[(1, &[11]), (2, &[11])]));
    assert_eq!(
        out,
        Ok(BlockOutcome::Declared {
            blocked: ids(&[11]),
            unblocked: ids(&[12])
        })
    );
    assert_eq!(after.pool.units().len(), 0);
    assert_eq!(after.cast_hooks, 0, "no spell is cast");
    assert_eq!(
        after.blocking,
        [(o(1), set(&[11])), (o(2), set(&[11]))]
            .into_iter()
            .collect()
    );
    assert_eq!(
        after.blocked_map(),
        [(o(11), true), (o(12), false)].into_iter().collect()
    );
    assert_eq!(after.triggers.len(), 1);
}

#[test]
fn req_turn_002_spec_declare_cost_payer_and_stack_object_509_1d() {
    // REQ-TURN-002; CR 509.1d-f: the defending player pays; the lowest declared blocker id is
    // the stack object (an empty set is not a declared blocker).
    let h = H::new(&[1, 2, 3], &[11, 12]).with_rules(&[fx(1, RuleKind::BlockCost)
        .blockers(&[3])
        .cost(vec![CostAST::TapSource])]);
    let (after, out) = run(h, &decl(&[(1, &[]), (3, &[11]), (2, &[12])]));
    assert!(matches!(out, Ok(BlockOutcome::Declared { .. })), "{out:?}");
    assert_eq!(after.paid, vec![(p(2), o(2), "TAP_SOURCE".to_owned())]);
}

#[test]
fn req_turn_002_spec_declare_unpayable_rolls_back_509_1() {
    // REQ-TURN-002; CR 509.1, 509.1f, 734.1: an unpayable cost reverses the whole declaration.
    let mut h = H::new(&[1, 2], &[11])
        .with_rules(&[fx(1, RuleKind::BlockCost).cost(vec![CostAST::TapSource])]);
    h.items_unpayable = true;
    let before = h.state_hash();
    let (after, out) = run(h, &decl(&[(1, &[11]), (2, &[11])]));
    match out {
        Ok(BlockOutcome::RolledBack(r)) => assert_eq!(r.state_hash, before),
        other => panic!("expected RolledBack, got {other:?}"),
    }
    assert_eq!(after.state_hash(), before);
    assert!(after.blocking_calls.is_empty());
    assert!(after.blocked_calls.is_empty());
    assert!(after.triggers.is_empty());
}

#[test]
fn req_turn_002_spec_declare_undeterminable_cost_rolls_back_509_1d() {
    // REQ-TURN-002; CR 509.1d, 734.1: a total cost that can't be determined rolls back with
    // UnpayableCost.
    let h = H::new(&[1], &[11]).with_rules(&[fx(1, RuleKind::BlockCost).cost(vec![mana("{X}")])]);
    let before = h.state_hash();
    let (after, out) = run(h, &decl(&[(1, &[11])]));
    match out {
        Ok(BlockOutcome::RolledBack(r)) => assert_eq!(r.reason, PayStopReason::UnpayableCost),
        other => panic!("expected RolledBack, got {other:?}"),
    }
    assert_eq!(after.state_hash(), before);
}

#[test]
fn req_turn_002_spec_declare_cancelled_734_1() {
    // REQ-TURN-002; CR 509.1e-f, 734.1: the auto-default answer of an unpayable payment window
    // cancels; everything is reversed.
    let h = taxed(&[1], &[11]);
    let before = h.state_hash();
    let (after, out) = run(h, &decl(&[(1, &[11])]));
    match out {
        Ok(BlockOutcome::Cancelled(r)) => assert_eq!(r.reason, PayStopReason::Cancelled),
        other => panic!("expected Cancelled, got {other:?}"),
    }
    assert_eq!(after.state_hash(), before);
    assert!(after.blocking.is_empty() && after.blocked_calls.is_empty());
    assert!(after.triggers.is_empty());
}

#[test]
fn req_turn_002_spec_declare_pending_is_replay_safe_509_1e() {
    // REQ-TURN-002; CR 509.1e: the payment window propagates as Interrupt::Pending with nothing
    // changed and no checkpoint open; a replayed answer finishes the declaration.
    let h = taxed(&[1], &[11, 12]);
    let before = h.state_hash();
    let d = decl(&[(1, &[11])]);
    let probe = |s: &mut H, ctx: &mut ChoiceContext<'_>| {
        let mut inner = Transactions::new(s.clone());
        let r = declare_blockers(&mut inner, ctx, &d);
        assert!(matches!(r, Err(Interrupt::Pending(_))));
        assert_eq!(inner.depth(), 0, "no checkpoint left open on Pending");
        assert_eq!(inner.state().state_hash(), before);
        r
    };
    let session = ChoiceSession::start(h.clone(), probe).expect("start");
    let pending = session.pending().expect("asks to pay");
    assert_eq!(pending.choice_type, ChoiceType::PayManaAndCosts);
    assert_eq!(session.state_hash(), before);
    // Replay: the pool is empty, so the answer rolls everything back.
    let procedure = |s: &mut H, ctx: &mut ChoiceContext<'_>| {
        let mut txn = Transactions::new(s.clone());
        let out = declare_blockers(&mut txn, ctx, &d)?;
        assert_eq!(txn.depth(), 0);
        *s = txn.into_state().expect("closed");
        Ok(out)
    };
    let answer = ChoiceResponse::PayCosts {
        auto_pay: false,
        methods: Vec::new(),
        mana_abilities: Vec::new(),
    };
    let session = ChoiceSession::replay(h, procedure, &[answer]).expect("replay");
    match session.status() {
        Status::Done { state, output } => {
            assert!(matches!(output, BlockOutcome::RolledBack(_)), "{output:?}");
            assert_eq!(state.state_hash(), before);
            assert!(state.blocked_calls.is_empty() && state.triggers.is_empty());
        }
        Status::Pending(r) => panic!("still pending: {r:?}"),
    }
}

// ---------------------------------------------------------------------------------------------
// 9. declare_blockers bookkeeping (CR 509.1g-i, 509.2a, 509.3a-d)
// ---------------------------------------------------------------------------------------------

#[test]
fn req_turn_002_req_test_001_division_among_blockers_509_1g_h() {
    // REQ-TURN-002, REQ-TEST-001 ("division among multiple blockers"); CR 509.1g, 509.1h,
    // 509.1i, 509.3a-d: two blockers on attacker 11, one of them also on 12; 13 unblocked.
    let h = H::new(&[1, 2, 3], &[11, 12, 13]).with_rules(&[fx(1, RuleKind::BlockCapacity)
        .blockers(&[2])
        .with("additional", json!(1))]);
    let d = decl(&[(1, &[11]), (2, &[11, 12])]);
    let (after, out) = run(h, &d);
    assert_eq!(
        out,
        Ok(BlockOutcome::Declared {
            blocked: ids(&[11, 12]),
            unblocked: ids(&[13])
        })
    );
    // CR 509.1g: one set_blocking per declared blocker, with its attackers.
    let mut calls = after.blocking_calls.clone();
    calls.sort();
    assert_eq!(calls, ids(&[1, 2]));
    assert_eq!(after.blocking, d);
    // CR 509.1h: every attacker exactly once; the true ones and the false ones each ascending.
    assert_eq!(after.blocked_calls.len(), 3);
    assert_eq!(
        after.blocked_map(),
        [(o(11), true), (o(12), true), (o(13), false)]
            .into_iter()
            .collect()
    );
    for flag in [true, false] {
        let seq: Vec<ObjectId> = after
            .blocked_calls
            .iter()
            .filter(|(_, v)| *v == flag)
            .map(|(a, _)| *a)
            .collect();
        let mut sorted = seq.clone();
        sorted.sort();
        assert_eq!(seq, sorted);
    }
    // CR 509.1i, 509.2a, 509.3a-d: one trigger batch.
    assert_eq!(
        after.triggers,
        vec![BlockEvents {
            blocks: ids(&[1, 2]),
            blocks_creature: vec![(o(1), o(11)), (o(2), o(11)), (o(2), o(12))],
            becomes_blocked: ids(&[11, 12]),
            blocked_by: vec![(o(11), o(1)), (o(11), o(2)), (o(12), o(2))],
        }]
    );
}

#[test]
fn req_turn_002_spec_events_two_by_two_509_3() {
    // REQ-TURN-002; CR 509.3a-d: a 2-blocker / 2-attacker example with crossing blocks; every
    // list ascending even though the host lists creatures in descending order.
    let h = H::new(&[4, 3], &[12, 11])
        .with_rules(&[fx(1, RuleKind::BlockCapacity).with("additional", json!(1))]);
    let (after, out) = run(h, &decl(&[(4, &[11, 12]), (3, &[12])]));
    assert_eq!(
        out,
        Ok(BlockOutcome::Declared {
            blocked: ids(&[11, 12]),
            unblocked: vec![]
        })
    );
    assert_eq!(
        after.triggers,
        vec![BlockEvents {
            blocks: ids(&[3, 4]),
            blocks_creature: vec![(o(3), o(12)), (o(4), o(11)), (o(4), o(12))],
            becomes_blocked: ids(&[11, 12]),
            blocked_by: vec![(o(11), o(4)), (o(12), o(3)), (o(12), o(4))],
        }]
    );
}

#[test]
fn req_turn_002_spec_blocker_leaving_during_payment_509_1g_h() {
    // REQ-TURN-002; CR 509.1g (only creatures still controlled block), 509.1h (an attacker with
    // a declared blocker is blocked even if that blocker left).
    let mut h = H::new(&[1, 2], &[11, 12, 13]).with_rules(&[fx(1, RuleKind::BlockCost)
        .blockers(&[1])
        .cost(vec![CostAST::TapSource])]);
    h.lose_on_pay = vec![o(2)];
    let (after, out) = run(h, &decl(&[(1, &[11]), (2, &[12])]));
    assert_eq!(
        out,
        Ok(BlockOutcome::Declared {
            blocked: ids(&[11, 12]),
            unblocked: ids(&[13])
        })
    );
    assert_eq!(after.blocking_calls, ids(&[1]));
    assert_eq!(after.blocking, decl(&[(1, &[11])]));
    assert_eq!(
        after.blocked_map(),
        [(o(11), true), (o(12), true), (o(13), false)]
            .into_iter()
            .collect()
    );
    // Events are built from the declaration.
    assert_eq!(after.triggers.len(), 1);
    assert_eq!(after.triggers[0].blocks, ids(&[1, 2]));
    assert_eq!(after.triggers[0].becomes_blocked, ids(&[11, 12]));
    assert_eq!(after.cast_hooks, 0);
}

#[test]
fn req_turn_002_spec_declare_empty_509_1h() {
    // REQ-TURN-002; CR 509.1h: an empty declaration (maximum 0) leaves every attacker
    // unblocked; nothing triggers. Empty sets count as not blocking.
    for d in [decl(&[]), decl(&[(1, &[]), (2, &[])])] {
        let (after, out) = run(H::new(&[1, 2], &[11, 12]), &d);
        assert_eq!(
            out,
            Ok(BlockOutcome::Declared {
                blocked: vec![],
                unblocked: ids(&[11, 12])
            })
        );
        assert!(after.blocking_calls.is_empty());
        assert_eq!(after.blocked_calls, vec![(o(11), false), (o(12), false)]);
        assert!(after.triggers.is_empty());
    }
    // No attackers at all.
    let (after, out) = run(H::new(&[1], &[]), &decl(&[]));
    assert_eq!(
        out,
        Ok(BlockOutcome::Declared {
            blocked: vec![],
            unblocked: vec![]
        })
    );
    assert!(after.blocked_calls.is_empty() && after.triggers.is_empty());
}

#[test]
fn req_turn_002_spec_declare_illegal_changes_nothing_509_1() {
    // REQ-TURN-002; CR 509.1, 734.1: an illegal declaration changes nothing.
    let h = H::new(&[1, 2], &[11]).with_rules(&[fx(1, RuleKind::BlockRequirement).blockers(&[1])]);
    let before = h.state_hash();
    for (d, want) in [
        (
            decl(&[(2, &[11])]),
            BlockIllegal::FewerRequirementsThanMax { obeyed: 0, max: 1 },
        ),
        (decl(&[(5, &[11])]), BlockIllegal::NotEligible(o(5))),
        (
            decl(&[(1, &[11, 99])]),
            BlockIllegal::IllegalAttacker(o(1), o(99)),
        ),
    ] {
        let (after, out) = run(h.clone(), &d);
        assert_eq!(out, Ok(BlockOutcome::Illegal(want)));
        assert_eq!(after.state_hash(), before);
        assert!(after.blocked_calls.is_empty() && after.triggers.is_empty());
    }
}

#[test]
fn req_turn_002_spec_declare_keeps_outer_checkpoint_734_1() {
    // REQ-TURN-002; CR 734.1: an outer checkpoint stays open; the procedure's own is closed.
    let mut txn = Transactions::new(H::new(&[1], &[11]));
    let outer = txn.checkpoint();
    let mut ctx = ChoiceContext::auto_default();
    let out = declare_blockers(&mut txn, &mut ctx, &decl(&[(1, &[11])]));
    assert_eq!(
        out,
        Ok(BlockOutcome::Declared {
            blocked: ids(&[11]),
            unblocked: vec![]
        })
    );
    assert_eq!(txn.depth(), 1);
    txn.rollback(outer).expect("outer is innermost");
    assert!(txn.state().blocked_calls.is_empty());
}

// ---------------------------------------------------------------------------------------------
// 10. No damage-assignment-order prompt (REQ-TEST-001; SRS 5.2 declare-blockers step 4)
// ---------------------------------------------------------------------------------------------

#[test]
fn req_turn_002_req_test_001_no_damage_assignment_order_prompt() {
    // REQ-TURN-002, REQ-TEST-001 ("division among multiple blockers with no
    // damage-assignment-order prompt"); CR 509.1g-h; SRS 5.2 step 4: three blockers on one
    // attacker, no costs: Declared, with no choice raised.
    let h = H::new(&[1, 2, 3], &[11]);
    let d = decl(&[(1, &[11]), (2, &[11]), (3, &[11])]);
    let procedure = |s: &mut H, ctx: &mut ChoiceContext<'_>| {
        let mut txn = Transactions::new(s.clone());
        let out = declare_blockers(&mut txn, ctx, &d)?;
        assert_eq!(txn.depth(), 0);
        *s = txn.into_state().expect("closed");
        Ok(out)
    };
    let session = ChoiceSession::start(h.clone(), procedure).expect("start");
    assert!(session.pending().is_none(), "no prompt may be raised");
    match session.status() {
        Status::Done { state, output } => {
            assert_eq!(
                output,
                &BlockOutcome::Declared {
                    blocked: ids(&[11]),
                    unblocked: vec![]
                }
            );
            assert_eq!(state.blocking, d);
            assert_eq!(state.triggers.len(), 1);
            assert_eq!(state.triggers[0].blocked_by.len(), 3);
        }
        Status::Pending(r) => panic!("unexpected prompt: {r:?}"),
    }
    // Directly, too: no Interrupt.
    let (_, out) = run(h.clone(), &d);
    assert!(matches!(out, Ok(BlockOutcome::Declared { .. })));
    // The only choice type of the declaration is DECLARE_BLOCKERS.
    let options = block_options(&h);
    let payload = declare_blockers_payload(&options);
    assert_eq!(payload.choice_type(), ChoiceType::DeclareBlockers);
    assert_eq!(
        payload,
        ChoicePayload::DeclareBlockers {
            blockers: options.blockers.clone()
        }
    );
    // The accepted declaration validates against the payload.
    assert!(check_block_declaration(&h, &d).is_ok());
    assert_eq!(blockers_request(&options).validate(&submit(&d)), Ok(()));
}

#[test]
fn req_turn_002_spec_payload_validates_accepted_declarations_509_1() {
    // REQ-TURN-002; CR 509.1a-c: SUBMIT_BLOCKERS built from accepted declarations validates
    // against the DECLARE_BLOCKERS payload; one beyond the listed capacity does not.
    let h = H::new(&[1, 2, 3], &[11, 12, 13]).with_rules(&[
        fx(1, RuleKind::BlockCapacity)
            .blockers(&[1])
            .with("max", json!("UNBOUNDED")),
        fx(2, RuleKind::BlockRestriction)
            .blockers(&[3])
            .attackers(&[11]),
        fx(3, RuleKind::Evasion)
            .attackers(&[13])
            .with("minBlockers", json!(2)),
    ]);
    let options = block_options(&h);
    assert_eq!(
        options.blockers,
        vec![
            (o(1), ids(&[11, 12, 13]), 3),
            (o(2), ids(&[11, 12, 13]), 1),
            (o(3), ids(&[12, 13]), 1)
        ]
    );
    let request = blockers_request(&options);
    for d in [
        decl(&[(1, &[11, 12, 13]), (2, &[13])]),
        decl(&[(1, &[12]), (3, &[13]), (2, &[13])]),
        decl(&[]),
    ] {
        assert!(check_block_declaration(&h, &d).is_ok(), "{d:?}");
        assert_eq!(request.validate(&submit(&d)), Ok(()), "{d:?}");
    }
    assert!(request.validate(&submit(&decl(&[(2, &[11, 12])]))).is_err());
}

// ---------------------------------------------------------------------------------------------
// 11. apply_blocks and persistence (CR 509.1g, 509.1h, 506.4)
// ---------------------------------------------------------------------------------------------

fn combat_of(perms: &Permanents, id: u64) -> crate::permanent::CombatState {
    perms.get(o(id)).expect("held").combat().clone()
}

#[test]
fn req_turn_002_spec_apply_blocks_persistence_509_1h() {
    // REQ-TURN-002; CR 509.1g, 509.1h, 506.4: blockers removed from combat leave the attacker
    // blocked; its unblocked siblings stay unblocked.
    let mut perms = Permanents::new();
    for id in [1, 2, 3, 11, 12, 13] {
        perms.enter(o(id), p(1), 1).expect("enter");
    }
    for a in [11, 12, 13] {
        perms
            .set_attack(
                o(a),
                PermAttack::Attacking(Some(AttackTarget::Player(p(2)))),
            )
            .expect("attack");
    }
    // 13 was marked blocked earlier (stale); apply_blocks resets it.
    perms.set_blocked(o(13), true).expect("blocked");
    let d = decl(&[(1, &[11]), (2, &[11]), (3, &[])]);
    apply_blocks(&mut perms, &ids(&[11, 12, 13]), &d).expect("apply");
    assert_eq!(combat_of(&perms, 1).blocking, set(&[11]));
    assert_eq!(combat_of(&perms, 2).blocking, set(&[11]));
    assert!(combat_of(&perms, 3).blocking.is_empty());
    assert!(combat_of(&perms, 11).blocked);
    assert!(!combat_of(&perms, 12).blocked);
    assert!(!combat_of(&perms, 13).blocked);
    for b in [1, 2] {
        perms.remove_from_combat(o(b)).expect("remove");
    }
    assert!(combat_of(&perms, 11).blocked, "CR 509.1h: stays blocked");
    assert!(!combat_of(&perms, 12).blocked);
    assert!(!combat_of(&perms, 13).blocked);
    assert!(combat_of(&perms, 1).blocking.is_empty());
}

#[test]
fn req_turn_002_spec_apply_blocks_multiple_attackers_509_1g() {
    // REQ-TURN-002; CR 509.1g-h: a blocker blocking two attackers; only the listed attackers'
    // flags change.
    let mut perms = Permanents::new();
    for id in [1, 2, 11, 12, 13] {
        perms.enter(o(id), p(1), 1).expect("enter");
    }
    perms.set_blocked(o(13), true).expect("blocked");
    apply_blocks(&mut perms, &ids(&[11, 12]), &decl(&[(1, &[11, 12])])).expect("apply");
    assert_eq!(combat_of(&perms, 1).blocking, set(&[11, 12]));
    assert!(combat_of(&perms, 11).blocked && combat_of(&perms, 12).blocked);
    assert!(
        combat_of(&perms, 13).blocked,
        "not in `attackers`: untouched"
    );
    assert!(combat_of(&perms, 2).blocking.is_empty());
    // An unknown object is an error.
    let mut perms2 = perms.clone();
    assert!(apply_blocks(&mut perms2, &ids(&[11]), &decl(&[(77, &[11])])).is_err());
}

// ---------------------------------------------------------------------------------------------
// 12. Property test: brute force against the solver (hand-rolled deterministic generator)
// ---------------------------------------------------------------------------------------------

/// xorshift64 (test-only generator, not the engine PRNG).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    fn coin(&mut self) -> bool {
        self.next() & 1 == 1
    }

    fn subset(&mut self, from: &[u64]) -> Vec<u64> {
        from.iter().copied().filter(|_| self.coin()).collect()
    }

    fn pick(&mut self, len: usize) -> usize {
        usize::try_from(self.below(u64::try_from(len).unwrap())).unwrap()
    }
}

fn sel(s: Option<&Vec<u64>>, x: u64) -> bool {
    s.is_none_or(|v| v.contains(&x))
}

#[derive(Clone, Copy, Debug)]
enum CapKind {
    Max(u64),
    Unbounded,
    Additional(u64),
}

#[derive(Clone, Debug)]
struct CapSpec {
    blockers: Option<Vec<u64>>,
    kind: CapKind,
    applies: bool,
}

#[derive(Clone, Debug)]
struct RestrSpec {
    blockers: Option<Vec<u64>>,
    attackers: Option<Vec<u64>>,
    not_alone: bool,
    applies: bool,
}

#[derive(Clone, Debug)]
struct EvSpec {
    attackers: Option<Vec<u64>>,
    only: Option<Vec<(u64, u64)>>,
    min: Option<u64>,
    max: Option<u64>,
}

/// A BLOCK_REQUIREMENT or BLOCK_COST entry.
#[derive(Clone, Debug)]
struct PairSpec {
    blockers: Option<Vec<u64>>,
    attackers: Option<Vec<u64>>,
    applies: bool,
}

impl PairSpec {
    fn hit(&self, b: u64, s: &BTreeSet<u64>) -> bool {
        self.applies
            && sel(self.blockers.as_ref(), b)
            && s.iter().any(|&a| sel(self.attackers.as_ref(), a))
    }
}

type Decl = BTreeMap<u64, BTreeSet<u64>>;

struct Instance {
    host: H,
    fxs: Vec<Fx>,
    blockers: Vec<u64>,
    attackers: Vec<u64>,
    caps: Vec<CapSpec>,
    restrs: Vec<RestrSpec>,
    evs: Vec<EvSpec>,
    reqs: Vec<PairSpec>,
    costs: Vec<PairSpec>,
}

/// Whether a BLOCK_* entry modifies the defending player's rules (mostly yes).
fn applies_players(rng: &mut Rng) -> (bool, Vec<u64>) {
    if rng.below(6) == 0 {
        (false, vec![1])
    } else {
        (true, vec![2])
    }
}

fn opt_sel(rng: &mut Rng, from: &[u64]) -> Option<Vec<u64>> {
    rng.coin().then(|| rng.subset(from))
}

fn with_sel(mut f: Fx, key: &str, s: Option<&Vec<u64>>) -> Fx {
    if let Some(v) = s {
        f = f.with(key, json!({ "ids": v }));
    }
    f
}

fn gen_pair_spec(rng: &mut Rng, f: Fx, sel_b: &[u64], sel_a: &[u64]) -> (Fx, PairSpec) {
    let (applies, players) = applies_players(rng);
    let blockers = opt_sel(rng, sel_b);
    let attackers = opt_sel(rng, sel_a);
    let mut f = with_sel(f, "blockers", blockers.as_ref());
    f = with_sel(f, "attackers", attackers.as_ref());
    (
        f.for_players(&players),
        PairSpec {
            blockers,
            attackers,
            applies,
        },
    )
}

fn gen_instance(rng: &mut Rng) -> Instance {
    // At most 5 blockers and 4 attackers, with at most 2^12 declarations to enumerate.
    let nb = 1 + rng.below(5);
    let na = 1 + rng.below((12 / nb).min(4));
    let blockers: Vec<u64> = (1..=nb).collect();
    let attackers: Vec<u64> = (11..=10 + na).collect();
    let mut host = H::new(&blockers, &attackers);
    // Ineligible creatures: never listed, never declared by the enumerator.
    host.cands.push(BlockCandidate {
        tapped: true,
        ..ready(9)
    });
    host.cands.push(BlockCandidate {
        is_battle: true,
        ..ready(8)
    });
    let mut sel_b = blockers.clone();
    sel_b.push(9);
    let mut sel_a = attackers.clone();
    sel_a.push(19);
    let mut fxs = Vec::new();
    let mut next = 1;
    let mut caps = Vec::new();
    for _ in 0..rng.below(3) {
        let (applies, players) = applies_players(rng);
        let blockers = opt_sel(rng, &sel_b);
        let base = fx(next, RuleKind::BlockCapacity);
        let (kind, f) = match rng.below(3) {
            0 => {
                let n = rng.below(4);
                (CapKind::Max(n), base.with("max", json!(n)))
            }
            1 => (CapKind::Unbounded, base.with("max", json!("UNBOUNDED"))),
            _ => {
                let n = rng.below(3);
                (CapKind::Additional(n), base.with("additional", json!(n)))
            }
        };
        fxs.push(with_sel(f, "blockers", blockers.as_ref()).for_players(&players));
        next += 1;
        caps.push(CapSpec {
            blockers,
            kind,
            applies,
        });
    }
    let mut restrs = Vec::new();
    for _ in 0..rng.below(3) {
        let not_alone = rng.below(3) == 0;
        let mut f = fx(next, RuleKind::BlockRestriction);
        if not_alone {
            f = f.with("notAlone", json!(true));
        }
        let (f, spec) = gen_pair_spec(rng, f, &sel_b, &sel_a);
        fxs.push(f);
        next += 1;
        restrs.push(RestrSpec {
            blockers: spec.blockers,
            attackers: spec.attackers,
            not_alone,
            applies: spec.applies,
        });
    }
    let mut evs = Vec::new();
    for _ in 0..rng.below(4) {
        let attackers_sel = opt_sel(rng, &sel_a);
        let only = rng.coin().then(|| {
            let mut v = Vec::new();
            for &b in &blockers {
                for &a in &attackers {
                    if rng.below(3) != 0 {
                        v.push((b, a));
                    }
                }
            }
            v
        });
        let min = (rng.below(3) == 0).then(|| rng.below(4));
        let max = (rng.below(3) == 0).then(|| rng.below(4));
        let mut f = with_sel(
            fx(next, RuleKind::Evasion),
            "attackers",
            attackers_sel.as_ref(),
        );
        if let Some(pairs) = &only {
            f = f.only_pairs(pairs);
        }
        if let Some(n) = min {
            f = f.with("minBlockers", json!(n));
        }
        if let Some(n) = max {
            f = f.with("maxBlockers", json!(n));
        }
        // The affected players of an EVASION are the defending players that it binds.
        let (applies, players) = applies_players(rng);
        fxs.push(f.for_players(&players));
        next += 1;
        if !applies {
            continue;
        }
        evs.push(EvSpec {
            attackers: attackers_sel,
            only,
            min,
            max,
        });
    }
    let mut reqs = Vec::new();
    for _ in 0..rng.below(4) {
        let (f, spec) = gen_pair_spec(rng, fx(next, RuleKind::BlockRequirement), &sel_b, &sel_a);
        fxs.push(f);
        next += 1;
        reqs.push(spec);
    }
    let mut costs = Vec::new();
    for _ in 0..rng.below(2) {
        let mut f = fx(next, RuleKind::BlockCost).cost(vec![CostAST::TapSource]);
        if rng.coin() {
            f = f.with("per", json!("EACH_BLOCK"));
        }
        let (f, spec) = gen_pair_spec(rng, f, &sel_b, &sel_a);
        fxs.push(f);
        next += 1;
        costs.push(spec);
    }
    host.rules = rules(&fxs);
    Instance {
        host,
        fxs,
        blockers,
        attackers,
        caps,
        restrs,
        evs,
        reqs,
        costs,
    }
}

fn n64(n: usize) -> u64 {
    u64::try_from(n).unwrap()
}

impl Instance {
    fn capacity(&self, b: u64) -> u64 {
        let mut add = 0;
        let mut max = 0;
        for c in self
            .caps
            .iter()
            .filter(|c| c.applies && sel(c.blockers.as_ref(), b))
        {
            match c.kind {
                CapKind::Unbounded => return u64::MAX,
                CapKind::Max(n) => max = max.max(n),
                CapKind::Additional(n) => add += n,
            }
        }
        (1 + add).max(max)
    }

    fn pair_ok(&self, b: u64, a: u64) -> bool {
        let restricted = self.restrs.iter().any(|r| {
            r.applies && !r.not_alone && sel(r.blockers.as_ref(), b) && sel(r.attackers.as_ref(), a)
        });
        let evaded = self.evs.iter().any(|v| {
            sel(v.attackers.as_ref(), a)
                && v.only
                    .as_ref()
                    .is_some_and(|pairs| !pairs.contains(&(b, a)))
        });
        !restricted && !evaded
    }

    /// CR 509.1a-b: capacity and every restriction.
    fn ok_ab(&self, d: &Decl) -> bool {
        if d.iter().any(|(&b, s)| n64(s.len()) > self.capacity(b)) {
            return false;
        }
        if d.iter()
            .any(|(&b, s)| s.iter().any(|&a| !self.pair_ok(b, a)))
        {
            return false;
        }
        // CR 506.5: a selected creature that would block alone.
        if let (1, Some(&only)) = (d.len(), d.keys().next())
            && self
                .restrs
                .iter()
                .any(|r| r.applies && r.not_alone && sel(r.blockers.as_ref(), only))
        {
            return false;
        }
        for &a in &self.attackers {
            let cnt = n64(d.values().filter(|s| s.contains(&a)).count());
            if cnt == 0 {
                continue;
            }
            let bad = self.evs.iter().any(|v| {
                sel(v.attackers.as_ref(), a)
                    && (v.min.is_some_and(|m| cnt < m) || v.max.is_some_and(|m| cnt > m))
            });
            if bad {
                return false;
            }
        }
        true
    }

    fn score(&self, d: &Decl) -> u64 {
        let hits = self
            .reqs
            .iter()
            .flat_map(|r| d.iter().filter(move |(b, s)| r.hit(**b, s)))
            .count();
        n64(hits)
    }

    fn gated(&self, d: &Decl) -> bool {
        self.costs
            .iter()
            .any(|c| d.iter().any(|(&b, s)| c.hit(b, s)))
    }

    fn expected_options(&self) -> Vec<(u64, Vec<u64>, u64)> {
        self.blockers
            .iter()
            .filter_map(|&b| {
                let list: Vec<u64> = self
                    .attackers
                    .iter()
                    .copied()
                    .filter(|&a| self.pair_ok(b, a))
                    .collect();
                (!list.is_empty()).then(|| {
                    let cap = self.capacity(b).min(n64(list.len()));
                    (b, list, cap)
                })
            })
            .collect()
    }

    /// Every declaration over the eligible blockers and the legal attackers.
    fn all(&self) -> Vec<Decl> {
        let na = self.attackers.len();
        let mut out: Vec<Decl> = vec![BTreeMap::new()];
        for &b in &self.blockers {
            let mut next = Vec::new();
            for d in &out {
                for mask in 0..(1usize << na) {
                    let mut x = d.clone();
                    if mask != 0 {
                        let s: BTreeSet<u64> = (0..na)
                            .filter(|i| mask & (1 << i) != 0)
                            .map(|i| self.attackers[i])
                            .collect();
                        x.insert(b, s);
                    }
                    next.push(x);
                }
            }
            out = next;
        }
        out
    }

    /// The same board with candidates and attackers listed in another order.
    fn shuffled_lists(&self) -> H {
        let mut h = self.host.clone();
        h.cands.reverse();
        h.cands.rotate_left(1);
        h.atks.reverse();
        h
    }

    /// The same board with the rules registered in reverse order too.
    fn shuffled_rules(&self) -> H {
        let mut h = self.shuffled_lists();
        let mut fxs = self.fxs.clone();
        fxs.reverse();
        h.rules = rules(&fxs);
        h
    }
}

fn to_decl(d: &Decl) -> BlockDeclaration {
    d.iter()
        .map(|(&b, s)| (o(b), s.iter().map(|&a| o(a)).collect()))
        .collect()
}

#[test]
fn req_turn_002_spec_property_solver_matches_brute_force_509_1c() {
    // REQ-TURN-002; CR 509.1a-c, 506.5, 702.111b (issue #68 acceptance criterion: "Solver
    // property test as for attackers"). Random small boards (at most 5 blockers, 4 attackers),
    // brute-force enumeration of every declaration:
    // (a) max_block_requirements is the cost-free maximum over declarations obeying 509.1a-b;
    // (b) check_block_declaration accepts exactly the declarations obeying 509.1a-b with
    //     obeyed >= max (cost-free and paid alike);
    // (c) block_options lists every pair of an accepted declaration within capacity, and the
    //     SubmitBlockers of every accepted declaration validates;
    // (d) R3: the outputs do not depend on the host's list order.
    let mut rng = Rng(0x5EED_0068_B10C_0001);
    let (mut with_max, mut with_illegal, mut with_paid, mut accepted) = (0, 0, 0, 0);
    for round in 0..160 {
        let inst = gen_instance(&mut rng);
        let all = inst.all();
        let max = all
            .iter()
            .filter(|d| inst.ok_ab(d) && !inst.gated(d))
            .map(|d| inst.score(d))
            .max()
            .unwrap_or(0);
        let rules_dbg = &inst.fxs;
        // (a)
        assert_eq!(
            max_block_requirements(&inst.host),
            max,
            "round {round}: {rules_dbg:?}"
        );
        let options = block_options(&inst.host);
        assert_eq!(options.max_requirements, max, "round {round}");
        assert_eq!(
            listed(&inst.host),
            inst.expected_options(),
            "round {round}: {rules_dbg:?}"
        );
        let request = blockers_request(&options);
        // (d)
        let by_lists = inst.shuffled_lists();
        let by_rules = inst.shuffled_rules();
        assert_eq!(block_options(&by_lists), options, "round {round}");
        assert_eq!(block_options(&by_rules), options, "round {round}");
        assert_eq!(max_block_requirements(&by_rules), max, "round {round}");
        with_max += usize::from(max > 0);
        for d in &all {
            let bd = to_decl(d);
            let score = inst.score(d);
            let want = inst.ok_ab(d) && score >= max;
            let got = check_block_declaration(&inst.host, &bd);
            // (b)
            assert_eq!(
                got.is_ok(),
                want,
                "round {round}: {d:?} -> {got:?}; rules {rules_dbg:?}"
            );
            if let Ok(n) = got {
                assert_eq!(n, score, "round {round}: {d:?}");
            }
            assert_eq!(block_requirements_obeyed(&inst.host, &bd), score);
            assert_eq!(block_costs(&inst.host, &bd).is_empty(), !inst.gated(d));
            with_illegal += usize::from(got.is_err());
            // (d)
            assert_eq!(
                check_block_declaration(&by_lists, &bd),
                got,
                "round {round}"
            );
            assert_eq!(block_costs(&by_lists, &bd), block_costs(&inst.host, &bd));
            let r = check_block_declaration(&by_rules, &bd);
            assert_eq!(r.is_ok(), got.is_ok(), "round {round}: {d:?}");
            assert_eq!(r.ok(), got.clone().ok());
            assert_eq!(block_requirements_obeyed(&by_rules, &bd), score);
            if got.is_ok() {
                accepted += 1;
                with_paid += usize::from(inst.gated(d) && score > max);
                // (c)
                for (b, s) in d {
                    let entry = options
                        .blockers
                        .iter()
                        .find(|(x, _, _)| x.get() == *b)
                        .unwrap_or_else(|| panic!("round {round}: blocker {b} not listed"));
                    assert!(n64(s.len()) <= entry.2, "round {round}: {d:?}");
                    for &a in s {
                        assert!(entry.1.contains(&o(a)), "round {round}: {d:?}");
                    }
                }
                assert_eq!(
                    request.validate(&submit(&bd)),
                    Ok(()),
                    "round {round}: {d:?}"
                );
            }
        }
        assert_eq!(inst.host.calls.absent.get(), 0, "round {round}");
    }
    // The generator is not vacuous.
    assert!(with_max > 30, "{with_max}");
    assert!(with_illegal > 1000, "{with_illegal}");
    assert!(with_paid > 0, "{with_paid}");
    assert!(accepted > 1000, "{accepted}");
}

// ---------------------------------------------------------------------------------------------
// 13. Robustness: random untrusted params never panic (R12)
// ---------------------------------------------------------------------------------------------

fn random_json(rng: &mut Rng, depth: u32) -> Value {
    match rng.below(if depth == 0 { 7 } else { 9 }) {
        0 => Value::Null,
        1 => Value::Bool(rng.coin()),
        2 => json!(rng.next()),
        3 => json!(rng.below(5)),
        4 => json!(["UNBOUNDED", "EACH_BLOCK", "EACH_BLOCKER", "x", ""][rng.pick(5)]),
        5 => json!(-1 - i64::try_from(rng.below(3)).unwrap()),
        6 => json!(0.5),
        7 => Value::Array(
            (0..rng.below(4))
                .map(|_| random_json(rng, depth - 1))
                .collect(),
        ),
        _ => {
            let keys = ["ids", "pairs", "n", "blockers", "attackers"];
            let mut m = serde_json::Map::new();
            for _ in 0..rng.below(4) {
                let k = keys[rng.pick(keys.len())];
                m.insert(k.to_owned(), random_json(rng, depth - 1));
            }
            Value::Object(m)
        }
    }
}

#[test]
fn req_turn_002_spec_random_params_never_panic_r12() {
    // REQ-TURN-002; CR 509.1b-d; R12: random untrusted params of every block kind (wrong types,
    // huge numbers, nested garbage) never panic any public function; results are deterministic.
    let keys = [
        "blockers",
        "attackers",
        "blockedOnlyBy",
        "minBlockers",
        "maxBlockers",
        "notAlone",
        "per",
        "max",
        "additional",
        "other",
    ];
    let kinds = [
        RuleKind::BlockRestriction,
        RuleKind::BlockRequirement,
        RuleKind::BlockCost,
        RuleKind::BlockCapacity,
        RuleKind::Evasion,
    ];
    let mut rng = Rng(0xB10C_DEAD_BEEF_0068);
    for _ in 0..300 {
        let mut fxs = Vec::new();
        for id in 1..=1 + rng.below(5) {
            let mut f = fx(id, kinds[rng.pick(kinds.len())]);
            for _ in 0..rng.below(5) {
                let k = keys[rng.pick(keys.len())];
                f = f.with(k, random_json(&mut rng, 3));
            }
            if rng.coin() {
                f = f.cost(vec![mana("{1}")]);
            }
            fxs.push(f);
        }
        let mut h = H::new(&[1, 2, 3], &[11, 12]).with_rules(&fxs);
        h.cands[2].tapped = true;
        h.add_mana(2);
        let options = block_options(&h);
        assert_eq!(options, block_options(&h));
        let _ = declare_blockers_payload(&options);
        assert_eq!(max_block_requirements(&h), options.max_requirements);
        for d in [
            decl(&[]),
            decl(&[(1, &[11])]),
            decl(&[(1, &[11]), (2, &[11])]),
            decl(&[(1, &[11, 12]), (2, &[12]), (3, &[11])]),
            decl(&[(1, &[99])]),
        ] {
            let r = check_block_declaration(&h, &d);
            assert_eq!(r, check_block_declaration(&h, &d));
            let items = block_costs(&h, &d);
            let _ = total_block_cost(&items);
            let _ = block_requirements_obeyed(&h, &d);
            let _ = run(h.clone(), &d);
            let mut perms = Permanents::new();
            for id in [1, 2, 3, 11, 12, 99] {
                perms.enter(o(id), p(2), 1).expect("enter");
            }
            apply_blocks(&mut perms, &ids(&[11, 12]), &d).expect("apply");
        }
    }
}

#[test]
fn req_turn_002_block_payment_forwards_item_choice() {
    // REQ-TURN-002, REQ-CAST-001, REQ-CORE-005, REQ-NET-003.
    let mut h = H::new(&[1], &[11])
        .with_rules(&[fx(1, RuleKind::BlockCost).cost(vec![CostAST::TapSource])]);
    h.confirm_item = true;
    let before = h.state_hash();
    let procedure = |s: &mut H, ctx: &mut ChoiceContext<'_>| {
        let mut txn = Transactions::new(s.clone());
        let out = declare_blockers(&mut txn, ctx, &decl(&[(1, &[11])]))?;
        *s = txn.into_state().expect("closed");
        Ok(out)
    };
    let mut session = ChoiceSession::start(h.clone(), procedure).expect("start");
    let request = session.pending().expect("confirm item").clone();
    assert_eq!(request.chooser, p(2));
    assert_eq!(session.state_hash(), before);
    session
        .submit(request.request_id, ChoiceResponse::Yes)
        .expect("confirm");
    let Status::Done {
        state,
        output: BlockOutcome::Declared { .. },
    } = session.status()
    else {
        panic!("block failed")
    };
    assert_eq!(state.paid, vec![(p(2), o(1), "TAP_SOURCE".to_owned())]);
    assert_eq!(state.cast_hooks, 0);
    let decline = ChoiceSession::replay(h, procedure, &[ChoiceResponse::No]).expect("decline");
    assert!(matches!(
        decline.status(),
        Status::Done {
            output: BlockOutcome::RolledBack(_),
            ..
        }
    ));
    assert_eq!(decline.state_hash(), before);
}
