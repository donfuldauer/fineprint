// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Unit tests of the declare-attackers solver (REQ-TURN-002; CR 506.2-506.5, 508.1, 701.15,
// 702.3b, 702.20b, 734.1, 802.3). Synthetic creatures (plain ids), synthetic rule effects and a
// test host whose selectors are `{"ids": [...]}` and `{"players": [...], "objects": [...]}`
// (R5: no card data).

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::hash::{Digest, leaf_digest};
use fineprint_base::ids::{EffectId, ObjectId, PlayerId, Timestamp};
use fineprint_dsl::ability::{CostAST, RuleKind, RuleModification};
use fineprint_dsl::expr::PlayerSelectorAST;
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Value, json};

use super::*;
use crate::casting::{ManaActivation, ManaComponent, PayError, PayState, PayStopReason};
use crate::choice::{
    ChoiceContext, ChoiceOptions, ChoicePayload, ChoiceReason, ChoiceResponse, ChoiceSession,
    ChoiceTarget, ChoiceType, Interrupt, PendingChoiceRequest, RequestId, Status,
    ValidatorContract, ValidatorRule,
};
use crate::layers::{
    EffectOrigin, PlayerAffected, PostLayerEffects, PostLayerEnvironment, RuleEffect, RuleSet,
    build_rule_set,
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

fn pl(n: u64) -> AttackTarget {
    AttackTarget::Player(p(n))
}

fn pm(n: u64) -> AttackTarget {
    AttackTarget::Permanent(o(n))
}

/// Four players; every player selector matches.
struct Env;

impl PostLayerEnvironment for Env {
    fn players(&self) -> Vec<PlayerId> {
        vec![p(1), p(2), p(3), p(4)]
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

/// One synthetic rule effect.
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
        players: vec![1],
    }
}

impl Fx {
    fn with(mut self, key: &str, v: Value) -> Fx {
        self.params.push((key.to_owned(), v));
        self
    }

    fn attackers(self, ids: &[u64]) -> Fx {
        self.with("attackers", json!({ "ids": ids }))
    }

    fn target_players(self, players: &[u64]) -> Fx {
        self.with("attackTarget", json!({ "players": players }))
    }

    fn target_objects(self, objects: &[u64]) -> Fx {
        self.with("attackTarget", json!({ "objects": objects }))
    }

    fn cost(mut self, items: Vec<CostAST>) -> Fx {
        self.cost = Some(items);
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
                controller: p(2),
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

/// A ready creature: untapped, controlled since the turn began, no keywords.
fn ready(id: u64) -> AttackCandidate {
    AttackCandidate {
        id: o(id),
        tapped: false,
        is_battle: false,
        has_haste: false,
        controlled_since_turn_began: true,
        has_defender: false,
        has_vigilance: false,
    }
}

/// The test host: the attack seam and a minimal payment state.
#[derive(Clone, Debug)]
struct H {
    rules: RuleSet,
    attacker: PlayerId,
    cands: Vec<AttackCandidate>,
    defenders: BTreeSet<PlayerId>,
    pws: Vec<(ObjectId, PlayerId)>,
    battles: Vec<(ObjectId, PlayerId)>,
    goad: BTreeMap<ObjectId, BTreeSet<PlayerId>>,
    pool: ManaPool,
    tapped: BTreeSet<ObjectId>,
    attacking: BTreeMap<ObjectId, AttackTarget>,
    triggers: Vec<Vec<ObjectId>>,
    items_unpayable: bool,
    paid_items: Vec<String>,
    tap_fails: bool,
    /// Creatures whose control is lost when the payment commits (before CR 508.1k).
    lose_on_pay: Vec<ObjectId>,
    lost: BTreeSet<ObjectId>,
    /// Calls of the cast hooks (must stay 0: no spell is cast).
    cast_hooks: u32,
    selectable: bool,
    /// A cost item paid durably (library-touching, CR 734.1): it mills one card.
    durable_item: Option<CostAST>,
    /// A cost item that can't be paid.
    unpayable_item: Option<CostAST>,
    milled: u32,
}

impl H {
    /// Player 1 attacks, player 2 defends, creatures `ids` ready.
    fn two(ids: &[u64]) -> H {
        H {
            rules: RuleSet::default(),
            attacker: p(1),
            cands: ids.iter().map(|&i| ready(i)).collect(),
            defenders: [p(2)].into_iter().collect(),
            pws: Vec::new(),
            battles: Vec::new(),
            goad: BTreeMap::new(),
            pool: ManaPool::new(),
            tapped: BTreeSet::new(),
            attacking: BTreeMap::new(),
            triggers: Vec::new(),
            items_unpayable: false,
            paid_items: Vec::new(),
            tap_fails: false,
            lose_on_pay: Vec::new(),
            lost: BTreeSet::new(),
            cast_hooks: 0,
            selectable: false,
            durable_item: None,
            unpayable_item: None,
            milled: 0,
        }
    }

    /// Player 1 attacks, players 2, 3 and 4 defend (CR 802.2).
    fn four(ids: &[u64]) -> H {
        let mut h = H::two(ids);
        h.defenders = [p(2), p(3), p(4)].into_iter().collect();
        h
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
}

fn ids_of(v: &Value, key: &str) -> Option<Vec<u64>> {
    v.get(key)?
        .as_array()?
        .iter()
        .map(Value::as_u64)
        .collect::<Option<Vec<u64>>>()
}

impl AttackHost for H {
    fn rule_set(&self) -> &RuleSet {
        &self.rules
    }

    fn attacking_player(&self) -> PlayerId {
        self.attacker
    }

    fn candidates(&self) -> Vec<AttackCandidate> {
        self.cands
            .iter()
            .filter(|c| !self.lost.contains(&c.id))
            .map(|c| AttackCandidate {
                tapped: c.tapped || self.tapped.contains(&c.id),
                ..*c
            })
            .collect()
    }

    fn defending_players(&self) -> BTreeSet<PlayerId> {
        self.defenders.clone()
    }

    fn luminaries(&self) -> Vec<(ObjectId, PlayerId)> {
        self.pws.clone()
    }

    fn battles(&self) -> Vec<(ObjectId, PlayerId)> {
        self.battles.clone()
    }

    fn goaded_by(&self, creature: ObjectId) -> BTreeSet<PlayerId> {
        self.goad.get(&creature).cloned().unwrap_or_default()
    }

    fn attacker_matches(&self, entry: &RuleEntry, creature: ObjectId) -> bool {
        entry
            .modification
            .params
            .get("attackers")
            .and_then(|v| ids_of(v, "ids"))
            .is_some_and(|ids| ids.contains(&creature.get()))
    }

    fn target_matches(&self, entry: &RuleEntry, _creature: ObjectId, target: AttackTarget) -> bool {
        let Some(sel) = entry.modification.params.get("attackTarget") else {
            return false;
        };
        match target {
            AttackTarget::Player(q) => ids_of(sel, "players").is_some_and(|v| v.contains(&q.get())),
            AttackTarget::Permanent(x) => {
                ids_of(sel, "objects").is_some_and(|v| v.contains(&x.get()))
            }
        }
    }
}

impl Transactional for H {
    fn state_hash(&self) -> Digest {
        leaf_digest(format!("{self:?}").as_bytes())
    }

    fn priority_player(&self) -> Option<PlayerId> {
        Some(self.attacker)
    }

    /// CR 734.1: carries the milled cards of a durable step.
    fn carry_durable(mut restored: H, before: &H, after: &H) -> H {
        restored.milled += after.milled - before.milled;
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
        if self.selectable && self.pool.units().is_empty() {
            return vec![(o(500), "produce".into())];
        }
        Vec::new()
    }

    fn mana_output_count(&self, player: PlayerId, source: ObjectId, ability_id: &str) -> usize {
        assert_eq!((player, source, ability_id), (p(1), o(500), "produce"));
        2
    }

    fn activate_mana_with_choices(
        &mut self,
        ctx: &mut ChoiceContext<'_>,
        player: PlayerId,
        source: ObjectId,
        ability_id: &str,
        output: usize,
    ) -> Result<Result<ManaActivation, PayError>, Interrupt> {
        assert_eq!((player, source, ability_id), (p(1), o(500), "produce"));
        if !crate::effects::ask_yes_no(
            ctx,
            &crate::interp::EvalContext::new(player),
            player,
            "CR 601.2g",
        )? {
            return Ok(Err(PayError::Unpayable));
        }
        self.pool.add(ManaUnit::new(
            [ManaType::Red, ManaType::Blue][output],
            source,
        ));
        Ok(Ok(ManaActivation::default()))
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
        _player: PlayerId,
        _stack_object: ObjectId,
        item: &CostAST,
    ) -> Result<ManaActivation, PayError> {
        if self.items_unpayable || self.unpayable_item.as_ref() == Some(item) {
            return Err(PayError::Unpayable);
        }
        self.paid_items.push(item.name().to_owned());
        // A cost that makes the payer lose control of a creature (before CR 508.1k).
        for c in std::mem::take(&mut self.lose_on_pay) {
            self.lost.insert(c);
        }
        if self.durable_item.as_ref() == Some(item) {
            self.milled += 1;
            return Ok(ManaActivation {
                library_touching: true,
            });
        }
        Ok(ManaActivation::default())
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
        if self.selectable {
            return vec![PaymentMethodOffer {
                label: "tap".into(),
                eligible: vec![o(22)],
            }];
        }
        Vec::new()
    }

    fn apply_payment_method_with_choices(
        &mut self,
        ctx: &mut ChoiceContext<'_>,
        player: PlayerId,
        stack_object: ObjectId,
        offer: &PaymentMethodOffer,
        objects: &[ObjectId],
        remaining: &ManaComponent,
    ) -> Result<Result<ManaComponent, PayError>, Interrupt> {
        assert_eq!(
            (player, stack_object, offer.label.as_str()),
            (p(1), o(1), "tap")
        );
        assert_eq!(objects, &[o(22)]);
        if !crate::effects::ask_yes_no(
            ctx,
            &crate::interp::EvalContext::new(player),
            player,
            "CR 601.2h",
        )? {
            return Ok(Err(PayError::Unpayable));
        }
        self.tapped.insert(objects[0]);
        let mut after = *remaining;
        after.generic -= 1;
        Ok(Ok(after))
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
        SpendPurpose::new(["attack"])
    }
}

impl AttackState for H {
    fn tap_creature(&mut self, id: ObjectId) -> Result<(), PayError> {
        if self.tap_fails {
            return Err(PayError::Illegal("refused".to_owned()));
        }
        self.tapped.insert(id);
        Ok(())
    }

    fn set_attacking(&mut self, id: ObjectId, target: AttackTarget) {
        self.attacking.insert(id, target);
    }

    fn queue_attack_triggers(&mut self, declaration: &Declaration) {
        self.triggers.push(declaration.keys().copied().collect());
    }
}

fn decl(pairs: &[(u64, AttackTarget)]) -> Declaration {
    pairs.iter().map(|&(c, t)| (o(c), t)).collect()
}

fn legal(h: &H, pairs: &[(u64, AttackTarget)]) -> bool {
    check_declaration(h, &decl(pairs)).is_ok()
}

fn listed(h: &H) -> Vec<(u64, Vec<AttackTarget>)> {
    attack_options(h)
        .attackers
        .into_iter()
        .map(|(c, t)| (c.get(), t))
        .collect()
}

/// Runs `declare_attackers` with the auto-default test context; checks no checkpoint is open.
fn run(h: H, d: &Declaration) -> (H, Result<AttackOutcome, Interrupt>) {
    let mut txn = Transactions::new(h);
    let mut ctx = ChoiceContext::auto_default();
    let out = declare_attackers(&mut txn, &mut ctx, d);
    assert_eq!(txn.depth(), 0, "a checkpoint was left open");
    (txn.into_state().expect("closed"), out)
}

// ---------------------------------------------------------------------------------------------
// Eligibility (CR 508.1a, 302.6, 702.3b, 702.20b)
// ---------------------------------------------------------------------------------------------

#[test]
fn req_turn_002_eligibility_508_1a() {
    // REQ-TURN-002; CR 508.1a, 302.6, 702.3b.
    let mut h = H::two(&[1, 2, 3, 4, 5, 6]);
    h.cands[1].tapped = true; // 2: tapped
    h.cands[2].is_battle = true; // 3: a battle
    h.cands[3].controlled_since_turn_began = false; // 4: summoning sick
    h.cands[4].controlled_since_turn_began = false; // 5: sick with haste
    h.cands[4].has_haste = true;
    h.cands[5].has_defender = true; // 6: defender
    let got: Vec<u64> = listed(&h).into_iter().map(|(c, _)| c).collect();
    assert_eq!(got, vec![1, 5]);
    for bad in [2, 3, 4, 6] {
        assert_eq!(
            check_declaration(&h, &decl(&[(bad, pl(2))])),
            Err(AttackIllegal::NotEligible(o(bad)))
        );
    }
    assert_eq!(
        check_declaration(&h, &decl(&[(99, pl(2))])),
        Err(AttackIllegal::NotEligible(o(99)))
    );
    assert!(legal(&h, &[(1, pl(2)), (5, pl(2))]));
}

#[test]
fn req_turn_002_attack_as_though_ignores_defender() {
    // REQ-TURN-002; CR 702.3b (the bar is removed only for the selected creatures).
    let mut h = H::two(&[1, 2]);
    h.cands[0].has_defender = true;
    h.cands[1].has_defender = true;
    let h = h.with_rules(&[
        fx(1, RuleKind::AttackAsThough)
            .attackers(&[1])
            .with("ignore", json!("DEFENDER")),
        fx(2, RuleKind::AttackAsThough).with("ignore", json!("HASTE")),
        fx(3, RuleKind::AttackAsThough).with("ignore", json!(7)),
        fx(4, RuleKind::AttackRestriction)
            .attackers(&[1, 2])
            .with("keyword", json!("DEFENDER")),
    ]);
    let got: Vec<u64> = listed(&h).into_iter().map(|(c, _)| c).collect();
    assert_eq!(got, vec![1]);
    // Absent selector: every creature.
    let mut h2 = H::two(&[1, 2]);
    h2.cands[1].has_defender = true;
    let h2 = h2.with_rules(&[fx(1, RuleKind::AttackAsThough).with("ignore", json!("DEFENDER"))]);
    assert_eq!(listed(&h2).len(), 2);
}

#[test]
fn req_turn_002_duplicate_candidates_merge_conservatively() {
    // REQ-TURN-002; CR 508.1a; R3: the result does not depend on the listing order.
    let mut h = H::two(&[1, 1]);
    h.cands[1].tapped = true;
    assert!(listed(&h).is_empty());
    h.cands.reverse();
    assert!(listed(&h).is_empty());
}

// ---------------------------------------------------------------------------------------------
// Targets (CR 506.3, 508.1b, 310.9b, 802.3)
// ---------------------------------------------------------------------------------------------

#[test]
fn req_turn_002_targets_players_luminaries_battles() {
    // REQ-TURN-002; CR 506.2, 506.3, 508.1b, 310.9b.
    let mut h = H::two(&[1]);
    h.pws = vec![(o(30), p(2)), (o(31), p(1))];
    // 40: protected by the defender; 41: protected by the attacker (CR 310.9b).
    h.battles = vec![(o(41), p(1)), (o(40), p(2))];
    assert_eq!(listed(&h), vec![(1, vec![pl(2), pm(30), pm(40)])]);
    assert_eq!(
        check_declaration(&h, &decl(&[(1, pm(41))])),
        Err(AttackIllegal::IllegalTarget(o(1), pm(41)))
    );
    assert_eq!(
        check_declaration(&h, &decl(&[(1, pm(31))])),
        Err(AttackIllegal::IllegalTarget(o(1), pm(31)))
    );
    assert_eq!(
        check_declaration(&h, &decl(&[(1, pl(1))])),
        Err(AttackIllegal::IllegalTarget(o(1), pl(1)))
    );
    for t in [pl(2), pm(30), pm(40)] {
        assert!(legal(&h, &[(1, t)]));
    }
}

#[test]
fn req_turn_002_four_player_targets() {
    // REQ-TURN-002; CR 802.2, 802.3: every defending player, their luminaries and battles;
    // the attacker is never a target, even if the host lists it.
    let mut h = H::four(&[1, 2]);
    h.defenders.insert(p(1));
    h.pws = vec![(o(33), p(3))];
    h.battles = vec![(o(44), p(4)), (o(45), p(1))];
    let want = vec![pl(2), pl(3), pl(4), pm(33), pm(44)];
    assert_eq!(listed(&h), vec![(1, want.clone()), (2, want)]);
    assert!(legal(&h, &[(1, pl(3)), (2, pm(44))]));
    // A range-of-influence host lists fewer defenders (CR 801.2): player 4 out of range.
    h.defenders.remove(&p(4));
    assert_eq!(listed(&h)[0].1, vec![pl(2), pl(3), pm(33)]);
}

#[test]
fn req_turn_002_no_target_not_listed() {
    // REQ-TURN-002; CR 506.3: no defending player, nothing to attack.
    let mut h = H::two(&[1]);
    h.defenders.clear();
    assert!(listed(&h).is_empty());
    assert_eq!(max_requirements(&h), 0);
}

// ---------------------------------------------------------------------------------------------
// Restrictions (CR 508.1c, 506.5, 802.3a)
// ---------------------------------------------------------------------------------------------

#[test]
fn req_turn_002_pair_restrictions() {
    // REQ-TURN-002; CR 508.1c: "can't attack" and "can't attack [target]".
    let mut h = H::four(&[1, 2, 3]);
    h.pws = vec![(o(30), p(2))];
    let h = h.with_rules(&[
        fx(1, RuleKind::AttackRestriction).attackers(&[1]),
        fx(2, RuleKind::AttackRestriction)
            .attackers(&[2])
            .target_players(&[3]),
        fx(3, RuleKind::AttackRestriction).target_objects(&[30]),
    ]);
    assert_eq!(
        listed(&h),
        vec![(2, vec![pl(2), pl(4)]), (3, vec![pl(2), pl(3), pl(4)])]
    );
    assert_eq!(
        check_declaration(&h, &decl(&[(1, pl(2))])),
        Err(AttackIllegal::RestrictionDisobeyed(e(1)))
    );
    assert_eq!(
        check_declaration(&h, &decl(&[(2, pl(3))])),
        Err(AttackIllegal::RestrictionDisobeyed(e(2)))
    );
    assert_eq!(
        check_declaration(&h, &decl(&[(3, pm(30))])),
        Err(AttackIllegal::RestrictionDisobeyed(e(3)))
    );
    assert!(legal(&h, &[(2, pl(4)), (3, pl(3))]));
}

#[test]
fn req_turn_002_restriction_reported_in_application_order() {
    // REQ-TURN-002; CR 508.1c: the first disobeyed restriction in application order.
    let h = H::two(&[1]).with_rules(&[
        fx(7, RuleKind::AttackRestriction),
        fx(3, RuleKind::AttackRestriction),
    ]);
    assert_eq!(
        check_declaration(&h, &decl(&[(1, pl(2))])),
        Err(AttackIllegal::RestrictionDisobeyed(e(7)))
    );
}

#[test]
fn req_turn_002_max_attackers() {
    // REQ-TURN-002; CR 508.1c: "no more than n creatures can attack".
    let h = H::two(&[1, 2, 3])
        .with_rules(&[fx(1, RuleKind::AttackRestriction).with("maxAttackers", json!(2))]);
    assert_eq!(
        listed(&h).len(),
        3,
        "group restrictions are not pre-applied"
    );
    assert!(legal(&h, &[(1, pl(2)), (2, pl(2))]));
    assert_eq!(
        check_declaration(&h, &decl(&[(1, pl(2)), (2, pl(2)), (3, pl(2))])),
        Err(AttackIllegal::RestrictionDisobeyed(e(1)))
    );
    // Counting only selected creatures, and with a target selector only those attacking it
    // (CR 802.3a).
    let h = H::four(&[1, 2, 3]).with_rules(&[fx(1, RuleKind::AttackRestriction)
        .attackers(&[1, 2])
        .target_players(&[3])
        .with("maxAttackers", json!(1))]);
    assert!(legal(&h, &[(1, pl(3)), (2, pl(2)), (3, pl(3))]));
    assert!(!legal(&h, &[(1, pl(3)), (2, pl(3))]));
}

#[test]
fn req_turn_002_not_alone_example_508_1c() {
    // REQ-TURN-002; CR 508.1c example, 506.5: two creatures that can't attack alone may attack
    // together.
    let h = H::two(&[1, 2]).with_rules(&[
        fx(1, RuleKind::AttackRestriction)
            .attackers(&[1])
            .with("notAlone", json!(true)),
        fx(2, RuleKind::AttackRestriction)
            .attackers(&[2])
            .with("notAlone", json!(true)),
    ]);
    assert!(legal(&h, &[(1, pl(2)), (2, pl(2))]));
    assert!(legal(&h, &[]));
    assert_eq!(
        check_declaration(&h, &decl(&[(1, pl(2))])),
        Err(AttackIllegal::RestrictionDisobeyed(e(1)))
    );
    assert_eq!(
        check_declaration(&h, &decl(&[(2, pl(2))])),
        Err(AttackIllegal::RestrictionDisobeyed(e(2)))
    );
    // With another creature, 1 is not alone.
    let h3 = H::two(&[1, 3]).with_rules(&[fx(1, RuleKind::AttackRestriction)
        .attackers(&[1])
        .with("notAlone", json!(true))]);
    assert!(legal(&h3, &[(1, pl(2)), (3, pl(2))]));
    assert!(legal(&h3, &[(3, pl(2))]));
}

#[test]
fn req_turn_002_not_alone_with_target_and_max_together() {
    // REQ-TURN-002; CR 506.5, 802.3a: an entry with a target selector counts only the creatures
    // attacking a selected target; both group params apply.
    let h = H::four(&[1, 2, 3]).with_rules(&[fx(1, RuleKind::AttackRestriction)
        .target_players(&[3])
        .with("notAlone", json!(true))
        .with("maxAttackers", json!(2))]);
    assert!(!legal(&h, &[(1, pl(3)), (2, pl(2))]));
    assert!(legal(&h, &[(1, pl(3)), (2, pl(3))]));
    assert!(!legal(&h, &[(1, pl(3)), (2, pl(3)), (3, pl(3))]));
    assert!(legal(&h, &[(1, pl(2)), (2, pl(2)), (3, pl(4))]));
}

#[test]
fn req_turn_002_malformed_group_restriction_ignored() {
    // REQ-TURN-002; R12: a malformed group param makes the whole entry ignored.
    for bad in [
        json!(-1),
        json!("2"),
        json!(1.5),
        json!(null),
        json!([1]),
        json!({ "n": 1 }),
    ] {
        let h = H::two(&[1, 2]).with_rules(&[fx(1, RuleKind::AttackRestriction)
            .with("maxAttackers", bad)
            .with("notAlone", json!(true))]);
        assert!(legal(&h, &[(1, pl(2))]));
    }
    for bad in [json!(false), json!(1), json!("true")] {
        let h = H::two(&[1]).with_rules(&[fx(1, RuleKind::AttackRestriction)
            .with("notAlone", bad)
            .with("maxAttackers", json!(0))]);
        assert!(legal(&h, &[(1, pl(2))]));
    }
    // Huge limits never bind.
    let h = H::two(&[1, 2])
        .with_rules(&[fx(1, RuleKind::AttackRestriction).with("maxAttackers", json!(u64::MAX))]);
    assert!(legal(&h, &[(1, pl(2)), (2, pl(2))]));
}

// ---------------------------------------------------------------------------------------------
// Requirements and the maximum (CR 508.1d)
// ---------------------------------------------------------------------------------------------

#[test]
fn req_turn_002_must_attack() {
    // REQ-TURN-002; CR 508.1d: a creature that attacks if able must attack.
    let h = H::two(&[1, 2]).with_rules(&[fx(1, RuleKind::AttackRequirement).attackers(&[1])]);
    assert_eq!(max_requirements(&h), 1);
    assert_eq!(attack_options(&h).max_requirements, 1);
    assert_eq!(
        check_declaration(&h, &decl(&[])),
        Err(AttackIllegal::FewerRequirementsThanMax { obeyed: 0, max: 1 })
    );
    assert_eq!(
        check_declaration(&h, &decl(&[(2, pl(2))])),
        Err(AttackIllegal::FewerRequirementsThanMax { obeyed: 0, max: 1 })
    );
    assert_eq!(check_declaration(&h, &decl(&[(1, pl(2))])), Ok(1));
    assert_eq!(
        check_declaration(&h, &decl(&[(1, pl(2)), (2, pl(2))])),
        Ok(1)
    );
    assert_eq!(requirements_obeyed(&h, &decl(&[(1, pl(2))])), 1);
}

#[test]
fn req_turn_002_example_508_1d_no_more_than_one() {
    // REQ-TURN-002; CR 508.1d example: A attacks if able, B has no abilities, "no more than one
    // creature can attack each turn": only {A} is legal.
    let h = H::two(&[1, 2]).with_rules(&[
        fx(1, RuleKind::AttackRequirement).attackers(&[1]),
        fx(2, RuleKind::AttackRestriction).with("maxAttackers", json!(1)),
    ]);
    assert_eq!(max_requirements(&h), 1);
    assert_eq!(check_declaration(&h, &decl(&[(1, pl(2))])), Ok(1));
    assert_eq!(
        check_declaration(&h, &decl(&[(2, pl(2))])),
        Err(AttackIllegal::FewerRequirementsThanMax { obeyed: 0, max: 1 })
    );
    assert_eq!(
        check_declaration(&h, &decl(&[(1, pl(2)), (2, pl(2))])),
        Err(AttackIllegal::RestrictionDisobeyed(e(2)))
    );
    assert_eq!(
        check_declaration(&h, &decl(&[])),
        Err(AttackIllegal::FewerRequirementsThanMax { obeyed: 0, max: 1 })
    );
}

#[test]
fn req_turn_002_requirement_with_target() {
    // REQ-TURN-002; CR 508.1d: "attacks [that player] if able".
    let h = H::four(&[1]).with_rules(&[fx(1, RuleKind::AttackRequirement)
        .attackers(&[1])
        .target_players(&[3])]);
    assert_eq!(max_requirements(&h), 1);
    assert!(legal(&h, &[(1, pl(3))]));
    assert!(!legal(&h, &[(1, pl(2))]));
    assert!(!legal(&h, &[]));
}

#[test]
fn req_turn_002_unobeyable_requirements_do_not_count() {
    // REQ-TURN-002; CR 508.1d: a requirement that can't be obeyed without breaking a
    // restriction does not count.
    let mut h = H::two(&[1, 2]);
    h.cands[1].tapped = true;
    let h = h.with_rules(&[
        fx(1, RuleKind::AttackRequirement).attackers(&[1, 2]),
        fx(2, RuleKind::AttackRestriction).attackers(&[1]),
        // A requirement to attack a player who is not defending.
        fx(3, RuleKind::AttackRequirement).target_players(&[4]),
    ]);
    assert_eq!(max_requirements(&h), 0);
    assert!(legal(&h, &[]));
}

#[test]
fn req_turn_002_requirement_not_applying_to_attacker_ignored() {
    // REQ-TURN-002; CR 508.1d: only entries that modify the attacking player's rules count.
    let mut fxr = fx(1, RuleKind::AttackRequirement);
    fxr.players = vec![2];
    let h = H::two(&[1]).with_rules(&[fxr]);
    assert_eq!(max_requirements(&h), 0);
}

// ---------------------------------------------------------------------------------------------
// Cost-gated requirements (CR 508.1d second sentence)
// ---------------------------------------------------------------------------------------------

#[test]
fn req_turn_002_cost_gated_must_attack_may_stay_home() {
    // REQ-TURN-002; CR 508.1d: a creature that can't attack unless a cost is paid is not
    // required to attack; paying voluntarily is legal too.
    let h = H::two(&[1]).with_rules(&[
        fx(1, RuleKind::AttackRequirement).attackers(&[1]),
        fx(2, RuleKind::AttackCost)
            .with("per", json!("EACH_ATTACKER"))
            .cost(vec![mana("{2}")]),
    ]);
    assert_eq!(max_requirements(&h), 0);
    assert_eq!(check_declaration(&h, &decl(&[])), Ok(0));
    assert_eq!(check_declaration(&h, &decl(&[(1, pl(2))])), Ok(1));
}

#[test]
fn req_turn_002_cost_gated_only_for_matching_target() {
    // REQ-TURN-002; CR 508.1d: a tax on attacking player 3 leaves player 2 free, so the
    // requirement is still an obligation.
    let h = H::four(&[1]).with_rules(&[
        fx(1, RuleKind::AttackRequirement).attackers(&[1]),
        fx(2, RuleKind::AttackCost)
            .target_players(&[3])
            .cost(vec![mana("{1}")]),
    ]);
    assert_eq!(max_requirements(&h), 1);
    assert!(!legal(&h, &[]));
    assert!(legal(&h, &[(1, pl(2))]));
    assert!(legal(&h, &[(1, pl(3))]), "paying the tax voluntarily");
    // An ATTACK_COST entry without a cost list has no effect.
    let h = H::two(&[1]).with_rules(&[
        fx(1, RuleKind::AttackRequirement).attackers(&[1]),
        fx(2, RuleKind::AttackCost),
    ]);
    assert_eq!(max_requirements(&h), 1);
    assert!(attack_costs(&h, &decl(&[(1, pl(2))])).is_empty());
}

#[test]
fn req_turn_002_paying_raises_obeyed_above_cost_free_max() {
    // REQ-TURN-002; CR 508.1d: the maximum is the cost-free one; a paid declaration may obey
    // more and is legal.
    let h = H::two(&[1, 2]).with_rules(&[
        fx(1, RuleKind::AttackRequirement).attackers(&[1, 2]),
        fx(2, RuleKind::AttackCost)
            .attackers(&[2])
            .cost(vec![mana("{1}")]),
    ]);
    assert_eq!(max_requirements(&h), 1);
    assert_eq!(
        check_declaration(&h, &decl(&[(1, pl(2)), (2, pl(2))])),
        Ok(2)
    );
    assert_eq!(check_declaration(&h, &decl(&[(1, pl(2))])), Ok(1));
    assert_eq!(
        check_declaration(&h, &decl(&[(2, pl(2))])),
        Ok(1),
        "the paid creature obeys as many as the cost-free maximum"
    );
}

// ---------------------------------------------------------------------------------------------
// Goad (CR 701.15b-d)
// ---------------------------------------------------------------------------------------------

#[test]
fn req_turn_002_static_and_temporary_goad_share_a_controller() {
    // CR 701.15b-d. A repeated goad by one player does not multiply requirements.
    let mut h = H::four(&[1, 2]).with_rules(&[
        fx(1, RuleKind::AttackRequirement)
            .attackers(&[1])
            .with("goaded", json!(true)),
        fx(2, RuleKind::AttackRequirement)
            .attackers(&[1])
            .with("goaded", json!(true)),
    ]);
    assert_eq!(max_requirements(&h), 2);
    assert_eq!(check_declaration(&h, &decl(&[(1, pl(4))])), Ok(2));
    assert!(!legal(&h, &[(1, pl(2))]));
    h.goad.insert(o(1), [p(2)].into_iter().collect());
    assert_eq!(max_requirements(&h), 2);
    h.goad.insert(o(1), [p(3)].into_iter().collect());
    assert_eq!(max_requirements(&h), 4);
    assert_eq!(check_declaration(&h, &decl(&[(1, pl(4))])), Ok(4));
}

#[test]
fn req_turn_002_goad_one_goader() {
    // REQ-TURN-002; CR 701.15b: attacks each combat if able, and a player other than the
    // goader if able.
    let mut h = H::four(&[1]);
    h.goad.insert(o(1), [p(2)].into_iter().collect());
    assert_eq!(max_requirements(&h), 2);
    assert_eq!(check_declaration(&h, &decl(&[(1, pl(3))])), Ok(2));
    assert_eq!(
        check_declaration(&h, &decl(&[(1, pl(2))])),
        Err(AttackIllegal::FewerRequirementsThanMax { obeyed: 1, max: 2 })
    );
    assert!(!legal(&h, &[]));
}

#[test]
fn req_turn_002_goad_two_goaders_four_players() {
    // REQ-TURN-002; CR 701.15b, 701.15c: goaded by players 2 and 3 in a four-player game.
    let mut h = H::four(&[1]);
    h.goad.insert(o(1), [p(2), p(3)].into_iter().collect());
    assert_eq!(max_requirements(&h), 4);
    assert_eq!(check_declaration(&h, &decl(&[(1, pl(4))])), Ok(4));
    assert_eq!(
        check_declaration(&h, &decl(&[(1, pl(2))])),
        Err(AttackIllegal::FewerRequirementsThanMax { obeyed: 3, max: 4 })
    );
    assert_eq!(
        check_declaration(&h, &decl(&[(1, pl(3))])),
        Err(AttackIllegal::FewerRequirementsThanMax { obeyed: 3, max: 4 })
    );
}

#[test]
fn req_turn_002_goad_only_goaders_attackable() {
    // REQ-TURN-002; CR 701.15b: if no player other than a goader can be attacked, attacking
    // either goader is legal.
    let mut h = H::four(&[1]);
    h.defenders = [p(2), p(3)].into_iter().collect();
    h.goad.insert(o(1), [p(2), p(3)].into_iter().collect());
    assert_eq!(max_requirements(&h), 3);
    assert_eq!(check_declaration(&h, &decl(&[(1, pl(2))])), Ok(3));
    assert_eq!(check_declaration(&h, &decl(&[(1, pl(3))])), Ok(3));
    assert!(!legal(&h, &[]));
    // Two-player game: the only defender is the goader.
    let mut h = H::two(&[1]);
    h.goad.insert(o(1), [p(2)].into_iter().collect());
    assert_eq!(max_requirements(&h), 1);
    assert!(legal(&h, &[(1, pl(2))]));
}

#[test]
fn req_turn_002_goad_same_goader_twice_adds_none() {
    // REQ-TURN-002; CR 701.15d: the goader set is a set.
    let mut h = H::four(&[1]);
    let mut set = BTreeSet::new();
    set.insert(p(2));
    set.insert(p(2));
    h.goad.insert(o(1), set);
    assert_eq!(max_requirements(&h), 2);
}

#[test]
fn req_turn_002_goad_luminary_obeys_only_first() {
    // REQ-TURN-002; CR 701.15b: attacking a luminary is not attacking a player.
    let mut h = H::four(&[1]);
    h.pws = vec![(o(30), p(3))];
    h.goad.insert(o(1), [p(2)].into_iter().collect());
    assert!(!legal(&h, &[(1, pm(30))]));
    assert_eq!(requirements_obeyed(&h, &decl(&[(1, pm(30))])), 1);
}

// ---------------------------------------------------------------------------------------------
// Costs (CR 508.1h)
// ---------------------------------------------------------------------------------------------

fn locked_mana(items: &[CostAST]) -> ManaComponent {
    match total_attack_cost(items).expect("lockable").mana() {
        crate::casting::ManaPart::Payable(m) => *m,
        crate::casting::ManaPart::Unpayable => panic!("unpayable"),
    }
}

#[test]
fn req_turn_002_tax_per_attacker() {
    // REQ-TURN-002; CR 508.1h: {2} for each attacker, two attackers: {4}.
    let h = H::two(&[1, 2, 3]).with_rules(&[fx(1, RuleKind::AttackCost)
        .with("per", json!("EACH_ATTACKER"))
        .attackers(&[1, 2, 3])
        .target_players(&[2])
        .cost(vec![mana("{2}")])]);
    let items = attack_costs(&h, &decl(&[(1, pl(2)), (2, pl(2))]));
    assert_eq!(items, vec![mana("{2}"), mana("{2}")]);
    assert_eq!(locked_mana(&items).generic, 4);
    assert!(attack_costs(&h, &decl(&[])).is_empty());
}

#[test]
fn req_turn_002_costs_non_mana_and_order() {
    // REQ-TURN-002; CR 508.1h: non-mana items, entry application order then ascending
    // attacker id; per-target matching; an unknown "per" is EACH_ATTACKER.
    let h = H::four(&[1, 2]).with_rules(&[
        fx(1, RuleKind::AttackCost)
            .with("per", json!("SOMETHING_ELSE"))
            .cost(vec![CostAST::TapSource]),
        fx(2, RuleKind::AttackCost)
            .target_players(&[3])
            .cost(vec![CostAST::UntapSource, mana("{1}")]),
    ]);
    let items = attack_costs(&h, &decl(&[(2, pl(3)), (1, pl(2))]));
    assert_eq!(
        items,
        vec![
            CostAST::TapSource,
            CostAST::TapSource,
            CostAST::UntapSource,
            mana("{1}")
        ]
    );
    let locked = total_attack_cost(&items).expect("lockable");
    assert_eq!(
        locked.other(),
        &[CostAST::TapSource, CostAST::TapSource, CostAST::UntapSource]
    );
    assert_eq!(locked_mana(&items).generic, 1);
}

#[test]
fn req_turn_002_cost_needing_a_choice_is_not_lockable() {
    // REQ-TURN-002; CR 508.1h: {X} has no announced value here.
    assert!(total_attack_cost(&[mana("{X}")]).is_err());
    assert!(total_attack_cost(&[]).is_ok());
}

// ---------------------------------------------------------------------------------------------
// declare_attackers (CR 508.1f-m, 734.1)
// ---------------------------------------------------------------------------------------------

fn taxed(ids: &[u64]) -> H {
    H::two(ids).with_rules(&[fx(1, RuleKind::AttackCost)
        .with("per", json!("EACH_ATTACKER"))
        .cost(vec![mana("{2}")])])
}

#[test]
fn req_turn_002_declare_no_cost() {
    // REQ-TURN-002; CR 508.1f, 508.1k, 508.1m, 702.20b.
    let mut h = H::two(&[1, 2, 3]);
    h.cands[1].has_vigilance = true;
    let d = decl(&[(1, pl(2)), (2, pl(2))]);
    let (h, out) = run(h, &d);
    assert_eq!(out, Ok(AttackOutcome::Declared { tapped: vec![o(1)] }));
    assert_eq!(h.tapped, [o(1)].into_iter().collect());
    assert_eq!(h.attacking, d);
    assert_eq!(h.triggers, vec![vec![o(1), o(2)]]);
}

#[test]
fn req_turn_002_declare_empty() {
    // REQ-TURN-002; CR 508.1: declaring no attackers is legal; nothing triggers.
    let (h, out) = run(H::two(&[1]), &decl(&[]));
    assert_eq!(out, Ok(AttackOutcome::Declared { tapped: vec![] }));
    assert!(h.triggers.is_empty());
}

#[test]
fn req_turn_002_declare_payable_tax() {
    // REQ-TURN-002; CR 508.1f-k: {2} per attacker paid, the attacker tapped (vigilance not),
    // attacking, one trigger batch.
    let mut h = taxed(&[1, 2]);
    h.cands[1].has_vigilance = true;
    h.add_mana(4);
    let d = decl(&[(1, pl(2)), (2, pl(2))]);
    let (h, out) = run(h, &d);
    assert_eq!(out, Ok(AttackOutcome::Declared { tapped: vec![o(1)] }));
    assert_eq!(h.pool.units().len(), 0);
    assert_eq!(h.cast_hooks, 0, "no spell: the cast hooks are never called");
    assert_eq!(h.tapped, [o(1)].into_iter().collect());
    assert_eq!(h.attacking, d);
    assert_eq!(h.triggers.len(), 1);
}

#[test]
fn req_turn_002_declare_unpayable_rolls_back() {
    // REQ-TURN-002; CR 508.1, 734.1: an unpayable tax reverses the whole declaration, the tap
    // included; nothing attacks, nothing is queued.
    let mut h =
        H::two(&[1]).with_rules(&[fx(1, RuleKind::AttackCost).cost(vec![CostAST::TapSource])]);
    h.items_unpayable = true;
    let before = h.state_hash();
    let (after, out) = run(h, &decl(&[(1, pl(2))]));
    match out {
        Ok(AttackOutcome::RolledBack(r)) => {
            assert_eq!(r.reason, PayStopReason::UnpayableMana);
            assert_eq!(r.state_hash, before);
        }
        other => panic!("expected RolledBack, got {other:?}"),
    }
    assert!(after.tapped.is_empty());
    assert!(after.attacking.is_empty());
    assert!(after.triggers.is_empty());
    assert_eq!(after.state_hash(), before);
}

#[test]
fn req_turn_002_declare_unpayable_mana_rolls_back_via_session() {
    // REQ-TURN-002; CR 508.1i-j, 734.1: the player answers the payment window, the pool can't
    // pay, the declaration is reversed; nothing changes while the request is pending (R3).
    let h = taxed(&[1]);
    let base_hash = h.state_hash();
    let d = decl(&[(1, pl(2))]);
    let procedure = move |s: &mut H, ctx: &mut ChoiceContext<'_>| {
        let mut txn = Transactions::new(s.clone());
        let out = declare_attackers(&mut txn, ctx, &d)?;
        assert_eq!(txn.depth(), 0);
        *s = txn.into_state().expect("closed");
        Ok(out)
    };
    let session = ChoiceSession::start(h.clone(), procedure.clone()).expect("start");
    let pending = session.pending().expect("asks to pay");
    assert_eq!(pending.choice_type, ChoiceType::PayManaAndCosts);
    assert_eq!(
        session.state_hash(),
        base_hash,
        "nothing changed while pending"
    );
    let answer = ChoiceResponse::PayCosts {
        auto_pay: false,
        methods: Vec::new(),
        mana_abilities: Vec::new(),
    };
    let session = ChoiceSession::replay(h, procedure, &[answer]).expect("replay");
    match session.status() {
        Status::Done { state, output } => {
            match output {
                AttackOutcome::RolledBack(r) => {
                    assert_eq!(r.reason, PayStopReason::UnpayableMana);
                }
                other => panic!("expected RolledBack, got {other:?}"),
            }
            assert!(state.tapped.is_empty());
            assert!(state.attacking.is_empty());
            assert!(state.triggers.is_empty());
            assert_eq!(state.state_hash(), base_hash);
        }
        Status::Pending(r) => panic!("still pending: {r:?}"),
    }
}

#[test]
fn req_turn_002_declare_pending_leaves_no_checkpoint() {
    // REQ-TURN-002; CR 508.1i: Interrupt::Pending is propagated with nothing changed and no
    // checkpoint open.
    let h = taxed(&[1]);
    let before = h.state_hash();
    let procedure = |s: &mut H, ctx: &mut ChoiceContext<'_>| {
        let mut inner = Transactions::new(s.clone());
        let r = declare_attackers(&mut inner, ctx, &decl(&[(1, pl(2))]));
        assert!(matches!(r, Err(Interrupt::Pending(_))));
        assert_eq!(inner.depth(), 0, "no checkpoint left open on Pending");
        assert_eq!(inner.state().state_hash(), before);
        r
    };
    let session = ChoiceSession::start(h, procedure).expect("start");
    assert!(session.pending().is_some());
    assert_eq!(session.state_hash(), before);
}

#[test]
fn req_turn_002_declare_cancelled() {
    // REQ-TURN-002; CR 734.1: cancelling in the payment window reverses everything (the
    // auto-default answer of an unpayable window is CANCEL_AND_ROLLBACK).
    let h = taxed(&[1]);
    let before = h.state_hash();
    let (after, out) = run(h, &decl(&[(1, pl(2))]));
    match out {
        Ok(AttackOutcome::Cancelled(r)) => assert_eq!(r.reason, PayStopReason::Cancelled),
        other => panic!("expected Cancelled, got {other:?}"),
    }
    assert_eq!(after.state_hash(), before);
    assert!(after.tapped.is_empty() && after.attacking.is_empty() && after.triggers.is_empty());
}

#[test]
fn req_turn_002_declare_illegal_changes_nothing() {
    // REQ-TURN-002; CR 508.1, 734.1: an illegal declaration changes nothing.
    let h = H::two(&[1, 2]).with_rules(&[fx(1, RuleKind::AttackRequirement).attackers(&[1])]);
    let before = h.state_hash();
    let (after, out) = run(h, &decl(&[(2, pl(2))]));
    assert_eq!(
        out,
        Ok(AttackOutcome::Illegal(
            AttackIllegal::FewerRequirementsThanMax { obeyed: 0, max: 1 }
        ))
    );
    assert_eq!(after.state_hash(), before);
    assert!(after.tapped.is_empty() && after.triggers.is_empty());
}

#[test]
fn req_turn_002_declare_undeterminable_cost_rolls_back() {
    // REQ-TURN-002; CR 508.1h, 734.1: a total cost that can't be determined reverses the
    // declaration.
    let h = H::two(&[1]).with_rules(&[fx(1, RuleKind::AttackCost).cost(vec![mana("{X}")])]);
    let before = h.state_hash();
    let (after, out) = run(h, &decl(&[(1, pl(2))]));
    match out {
        Ok(AttackOutcome::RolledBack(r)) => assert_eq!(r.reason, PayStopReason::UnpayableCost),
        other => panic!("expected RolledBack, got {other:?}"),
    }
    assert_eq!(after.state_hash(), before);
}

#[test]
fn req_turn_002_declare_tap_failure_reverses() {
    // REQ-TURN-002; CR 734.1: a host failure while tapping reverses everything.
    let mut h = H::two(&[1]);
    h.tap_fails = true;
    let before = h.state_hash();
    let (after, out) = run(h, &decl(&[(1, pl(2))]));
    assert!(matches!(out, Err(Interrupt::Error(_))));
    assert_eq!(after.state_hash(), before);
}

#[test]
fn req_turn_002_declare_skips_creature_no_longer_controlled() {
    // REQ-TURN-002; CR 508.1k: only creatures still controlled by the active player become
    // attacking creatures.
    let mut h = H::two(&[1, 2]).with_rules(&[fx(1, RuleKind::AttackCost)
        .attackers(&[1])
        .cost(vec![CostAST::TapSource])]);
    h.lose_on_pay = vec![o(2)];
    let (after, out) = run(h, &decl(&[(1, pl(2)), (2, pl(2))]));
    assert_eq!(
        out,
        Ok(AttackOutcome::Declared {
            tapped: vec![o(1), o(2)]
        })
    );
    assert_eq!(after.attacking, decl(&[(1, pl(2))]));
    assert_eq!(after.triggers, vec![vec![o(1)]]);
    assert_eq!(after.paid_items, vec!["TAP_SOURCE".to_owned()]);
    assert_eq!(after.cast_hooks, 0);
}

#[test]
fn req_turn_002_durable_cost_survives_reversal() {
    // REQ-TURN-002; CR 734.1: a library-touching cost item paid before another item fails is
    // not reversed with the declaration; the tap is.
    let mut h = H::two(&[1]).with_rules(&[
        fx(1, RuleKind::AttackCost).cost(vec![CostAST::UntapSource, CostAST::TapSource])
    ]);
    h.durable_item = Some(CostAST::UntapSource);
    h.unpayable_item = Some(CostAST::TapSource);
    let (after, out) = run(h, &decl(&[(1, pl(2))]));
    match out {
        Ok(AttackOutcome::RolledBack(r)) => {
            assert_eq!(r.reason, PayStopReason::UnpayableMana);
            assert_eq!(r.state_hash, after.state_hash());
        }
        other => panic!("expected RolledBack, got {other:?}"),
    }
    assert_eq!(after.milled, 1);
    assert!(after.tapped.is_empty() && after.attacking.is_empty() && after.triggers.is_empty());
    assert_eq!(after.cast_hooks, 0);
}

#[test]
fn req_turn_002_durable_cost_survives_outer_rollback() {
    // REQ-TURN-002; CR 734.1: after a successful declaration, a library-touching cost item
    // stays durable for the caller's own checkpoints.
    let mut h =
        H::two(&[1]).with_rules(&[fx(1, RuleKind::AttackCost).cost(vec![CostAST::UntapSource])]);
    h.durable_item = Some(CostAST::UntapSource);
    let mut txn = Transactions::new(h);
    let outer = txn.checkpoint();
    let mut ctx = ChoiceContext::auto_default();
    let out = declare_attackers(&mut txn, &mut ctx, &decl(&[(1, pl(2))]));
    assert_eq!(out, Ok(AttackOutcome::Declared { tapped: vec![o(1)] }));
    assert_eq!(txn.state().milled, 1);
    assert_eq!(txn.state().attacking, decl(&[(1, pl(2))]));
    assert_eq!(txn.depth(), 1);
    txn.rollback(outer).expect("outer");
    assert_eq!(txn.state().milled, 1, "durable");
    assert!(txn.state().tapped.is_empty() && txn.state().attacking.is_empty());
}

#[test]
fn req_turn_002_rules_example_paid_tax_counts() {
    // REQ-TURN-002; CR 508.1d (rules-researcher reading): A attacks if able; attacking player 2
    // is taxed, player 3 is not. Cost-free maximum 1. "A attacks 2, paying" is legal (obeys 1),
    // "A attacks 3" is legal, no attack is illegal. With only player 2 attackable, the player
    // need not pay: no attack is legal.
    let h = H::four(&[1]).with_rules(&[
        fx(1, RuleKind::AttackRequirement).attackers(&[1]),
        fx(2, RuleKind::AttackCost)
            .target_players(&[2])
            .cost(vec![mana("{1}")]),
    ]);
    let mut h = h;
    h.defenders = [p(2), p(3)].into_iter().collect();
    assert_eq!(max_requirements(&h), 1);
    assert_eq!(check_declaration(&h, &decl(&[(1, pl(2))])), Ok(1));
    assert_eq!(check_declaration(&h, &decl(&[(1, pl(3))])), Ok(1));
    assert_eq!(
        check_declaration(&h, &decl(&[])),
        Err(AttackIllegal::FewerRequirementsThanMax { obeyed: 0, max: 1 })
    );
    h.defenders = [p(2)].into_iter().collect();
    assert_eq!(max_requirements(&h), 0);
    assert_eq!(check_declaration(&h, &decl(&[])), Ok(0));
    assert_eq!(check_declaration(&h, &decl(&[(1, pl(2))])), Ok(1));
}

#[test]
fn req_turn_002_declare_keeps_outer_checkpoint() {
    // REQ-TURN-002; CR 734.1: an outer checkpoint stays open and untouched; the procedure's own
    // checkpoint is closed.
    let h = H::two(&[1]);
    let mut txn = Transactions::new(h);
    let outer = txn.checkpoint();
    let mut ctx = ChoiceContext::auto_default();
    let out = declare_attackers(&mut txn, &mut ctx, &decl(&[(5, pl(2))]));
    assert_eq!(
        out,
        Ok(AttackOutcome::Illegal(AttackIllegal::NotEligible(o(5))))
    );
    assert_eq!(txn.depth(), 1);
    txn.commit(outer).expect("outer is innermost");
}

// ---------------------------------------------------------------------------------------------
// Payload (SRS 15.3)
// ---------------------------------------------------------------------------------------------

#[test]
fn req_turn_002_payload_validates_legal_submission() {
    // REQ-TURN-002; CR 508.1: the DECLARE_ATTACKERS payload accepts a legal declaration.
    let mut h = H::four(&[1, 2, 3]);
    h.pws = vec![(o(30), p(4))];
    h.goad.insert(o(2), [p(2)].into_iter().collect());
    let h = h.with_rules(&[fx(1, RuleKind::AttackRestriction)
        .attackers(&[3])
        .target_players(&[2])]);
    let options = attack_options(&h);
    assert_eq!(options.max_requirements, 2);
    let payload = declare_attackers_payload(&options);
    match &payload {
        ChoicePayload::DeclareAttackers {
            attackers,
            max_requirements,
        } => {
            assert_eq!(*max_requirements, 2);
            assert_eq!(attackers.len(), 3);
            assert_eq!(
                attackers[2].1,
                vec![
                    ChoiceTarget::Player(p(3)),
                    ChoiceTarget::Player(p(4)),
                    ChoiceTarget::Object(o(30))
                ]
            );
        }
        other => panic!("wrong payload {other:?}"),
    }
    let request = PendingChoiceRequest {
        request_id: RequestId::new(0),
        chooser: p(1),
        choice_type: ChoiceType::DeclareAttackers,
        reason: ChoiceReason {
            cr: "CR 508.1".to_owned(),
            source: None,
        },
        min: 0,
        max: 3,
        hidden: false,
        reveal_to: Vec::new(),
        default_on_timeout: ChoiceResponse::SubmitAttackers {
            attacks: Vec::new(),
        },
        options: ChoiceOptions::Validator(ValidatorContract {
            min: 0,
            max: 3,
            rule: ValidatorRule::Payload,
        }),
        payload,
    };
    let d = decl(&[(1, pm(30)), (2, pl(4)), (3, pl(3))]);
    assert!(check_declaration(&h, &d).is_ok());
    let response = ChoiceResponse::SubmitAttackers {
        attacks: d.iter().map(|(&c, &t)| (c, choice_target(t))).collect(),
    };
    assert_eq!(request.validate(&response), Ok(()));
}

// ---------------------------------------------------------------------------------------------
// apply_protector_changes (CR 506.4, 506.4c)
// ---------------------------------------------------------------------------------------------

#[test]
fn req_turn_002_protector_change_removes_battle_from_combat() {
    // REQ-TURN-002; CR 506.4, 506.4c.
    let mut perms = Permanents::new();
    for id in [1, 2, 3, 40, 41] {
        perms.enter(o(id), p(1), 1).expect("enter");
    }
    perms
        .set_attack(o(1), PermAttack::Attacking(Some(pm(40))))
        .expect("attack");
    perms
        .set_attack(o(2), PermAttack::Attacking(Some(pm(40))))
        .expect("attack");
    perms
        .set_attack(o(3), PermAttack::Attacking(Some(pl(2))))
        .expect("attack");
    let untouched = perms.get(o(41)).expect("41").clone();
    apply_protector_changes(&mut perms, &[(o(41), p(3)), (o(40), p(3))]).expect("apply");
    assert_eq!(
        perms.get(o(1)).expect("1").combat().attack,
        PermAttack::Attacking(None)
    );
    assert_eq!(
        perms.get(o(2)).expect("2").combat().attack,
        PermAttack::Attacking(None)
    );
    assert_eq!(
        perms.get(o(3)).expect("3").combat().attack,
        PermAttack::Attacking(Some(pl(2)))
    );
    assert!(perms.get(o(40)).expect("40").combat().removed_from_combat);
    assert_eq!(perms.get(o(41)).expect("41"), &untouched);
    // Nothing listed: nothing changes.
    let snapshot = perms.clone();
    apply_protector_changes(&mut perms, &[]).expect("apply");
    assert_eq!(perms, snapshot);
}

// ---------------------------------------------------------------------------------------------
// Exactness at size (requirement 10)
// ---------------------------------------------------------------------------------------------

#[test]
fn req_turn_002_forty_creatures_four_targets_exact() {
    // REQ-TURN-002; CR 508.1c-d, 701.15b: 40 creatures, 4 targets; every creature attacks if
    // able, 1-10 goaded by player 2, at most 20 attackers, at most 5 attacking players 3 and 4.
    // Optimum: 20 attackers (1 each) + 10 goaded (+1 each) + 5 goaded at players 3/4 (+1 each).
    let ids: Vec<u64> = (1..=40).collect();
    let mut h = H::four(&ids);
    h.pws = vec![(o(100), p(2))];
    for c in 1..=10 {
        h.goad.insert(o(c), [p(2)].into_iter().collect());
    }
    let h = h.with_rules(&[
        fx(1, RuleKind::AttackRequirement),
        fx(2, RuleKind::AttackRestriction).with("maxAttackers", json!(20)),
        fx(3, RuleKind::AttackRestriction)
            .target_players(&[3, 4])
            .with("maxAttackers", json!(5)),
        fx(4, RuleKind::AttackRestriction)
            .attackers(&[40])
            .with("notAlone", json!(true)),
    ]);
    assert_eq!(max_requirements(&h), 35);
    let mut pairs: Vec<(u64, AttackTarget)> = Vec::new();
    for c in 1..=5 {
        pairs.push((c, pl(3)));
    }
    for c in 6..=20 {
        pairs.push((c, pl(2)));
    }
    assert_eq!(check_declaration(&h, &decl(&pairs)), Ok(35));
    pairs[0].1 = pl(2);
    assert_eq!(
        check_declaration(&h, &decl(&pairs)),
        Err(AttackIllegal::FewerRequirementsThanMax {
            obeyed: 34,
            max: 35
        })
    );
}

// ---------------------------------------------------------------------------------------------
// Property tests: brute force against the solver (hand-rolled deterministic generator)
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

#[derive(Clone, Debug)]
enum Group {
    Pair,
    Max(u64),
    Alone,
    MaxAlone(u64),
}

/// An independently evaluated selector pair (None = absent).
#[derive(Clone, Debug)]
struct Spec {
    attackers: Option<Vec<u64>>,
    targets: Option<(Vec<u64>, Vec<u64>)>,
}

impl Spec {
    fn sel_a(&self, c: u64) -> bool {
        self.attackers.as_ref().is_none_or(|v| v.contains(&c))
    }

    fn sel_t(&self, t: AttackTarget) -> bool {
        match (&self.targets, t) {
            (None, _) => true,
            (Some((ps, _)), AttackTarget::Player(q)) => ps.contains(&q.get()),
            (Some((_, os)), AttackTarget::Permanent(x)) => os.contains(&x.get()),
        }
    }

    fn apply(&self, mut f: Fx) -> Fx {
        if let Some(a) = &self.attackers {
            f = f.attackers(a);
        }
        if let Some((ps, os)) = &self.targets {
            f = f.with("attackTarget", json!({ "players": ps, "objects": os }));
        }
        f
    }
}

struct Instance {
    host: H,
    creatures: Vec<u64>,
    targets: Vec<AttackTarget>,
    restrictions: Vec<(Spec, Group)>,
    requirements: Vec<Spec>,
    costs: Vec<Spec>,
    goads: BTreeMap<u64, Vec<u64>>,
}

fn gen_spec(rng: &mut Rng, creatures: &[u64]) -> Spec {
    let attackers = rng.coin().then(|| rng.subset(creatures));
    let targets = rng
        .coin()
        .then(|| (rng.subset(&[2, 3, 4]), rng.subset(&[30])));
    Spec { attackers, targets }
}

fn gen_instance(rng: &mut Rng) -> Instance {
    let n = 1 + rng.below(5);
    let creatures: Vec<u64> = (1..=n).collect();
    let mut host = H::four(&creatures);
    // 1 or 2 defending players and an optional luminary: at most 3 targets.
    let first = 2 + rng.below(3);
    let mut defenders: BTreeSet<PlayerId> = [p(first)].into_iter().collect();
    if rng.coin() {
        defenders.insert(p(2 + (first - 1) % 3));
    }
    host.defenders = defenders.clone();
    if rng.coin() {
        let owner = *defenders.iter().next().expect("one defender");
        host.pws = vec![(o(30), owner)];
    }
    // An ineligible creature: never listed, never declared by the enumerator.
    host.cands.push(AttackCandidate {
        tapped: true,
        ..ready(9)
    });
    let mut fxs = Vec::new();
    let mut next_id = 1;
    let mut restrictions = Vec::new();
    for _ in 0..rng.below(3) {
        let spec = gen_spec(rng, &creatures);
        let group = match rng.below(4) {
            0 => Group::Pair,
            1 => Group::Max(rng.below(4)),
            2 => Group::Alone,
            _ => Group::MaxAlone(rng.below(4)),
        };
        let mut f = spec.apply(fx(next_id, RuleKind::AttackRestriction));
        match group {
            Group::Pair => {}
            Group::Max(k) => f = f.with("maxAttackers", json!(k)),
            Group::Alone => f = f.with("notAlone", json!(true)),
            Group::MaxAlone(k) => {
                f = f
                    .with("maxAttackers", json!(k))
                    .with("notAlone", json!(true));
            }
        }
        fxs.push(f);
        next_id += 1;
        restrictions.push((spec, group));
    }
    let mut requirements = Vec::new();
    for _ in 0..rng.below(4) {
        let spec = gen_spec(rng, &creatures);
        fxs.push(spec.apply(fx(next_id, RuleKind::AttackRequirement)));
        next_id += 1;
        requirements.push(spec);
    }
    let mut costs = Vec::new();
    for _ in 0..rng.below(2) {
        let spec = gen_spec(rng, &creatures);
        fxs.push(spec.apply(fx(next_id, RuleKind::AttackCost).cost(vec![CostAST::TapSource])));
        next_id += 1;
        costs.push(spec);
    }
    let mut goads = BTreeMap::new();
    for &c in &creatures {
        let g = rng.subset(&[2, 3, 4]);
        if !g.is_empty() {
            host.goad.insert(o(c), g.iter().map(|&q| p(q)).collect());
            goads.insert(c, g);
        }
    }
    host.rules = rules(&fxs);
    let mut targets: Vec<AttackTarget> =
        defenders.iter().map(|&q| AttackTarget::Player(q)).collect();
    targets.extend(host.pws.iter().map(|&(x, _)| AttackTarget::Permanent(x)));
    Instance {
        host,
        creatures,
        targets,
        restrictions,
        requirements,
        costs,
        goads,
    }
}

fn count(n: usize) -> u64 {
    u64::try_from(n).unwrap()
}

impl Instance {
    fn restrictions_ok(&self, d: &[(u64, AttackTarget)]) -> bool {
        self.restrictions.iter().all(|(s, g)| {
            let counted: Vec<u64> = d
                .iter()
                .filter(|(_, t)| s.sel_t(*t))
                .map(|(c, _)| *c)
                .collect();
            let selected = count(counted.iter().filter(|&&c| s.sel_a(c)).count());
            let alone = counted.len() == 1 && s.sel_a(counted[0]);
            match g {
                Group::Pair => !d.iter().any(|(c, t)| s.sel_a(*c) && s.sel_t(*t)),
                Group::Max(k) => selected <= *k,
                Group::Alone => !alone,
                Group::MaxAlone(k) => selected <= *k && !alone,
            }
        })
    }

    fn score(&self, d: &[(u64, AttackTarget)]) -> u64 {
        let mut n = 0;
        for &(c, t) in d {
            n += count(
                self.requirements
                    .iter()
                    .filter(|s| s.sel_a(c) && s.sel_t(t))
                    .count(),
            );
            for &g in self.goads.get(&c).map_or(&[][..], Vec::as_slice) {
                n += 1;
                if matches!(t, AttackTarget::Player(q) if q.get() != g) {
                    n += 1;
                }
            }
        }
        n
    }

    fn gated(&self, d: &[(u64, AttackTarget)]) -> bool {
        d.iter()
            .any(|&(c, t)| self.costs.iter().any(|s| s.sel_a(c) && s.sel_t(t)))
    }

    /// Every declaration over the eligible creatures and the legal targets.
    fn all(&self) -> Vec<Vec<(u64, AttackTarget)>> {
        let mut out = vec![Vec::new()];
        for &c in &self.creatures {
            let mut next = Vec::new();
            for d in &out {
                next.push(d.clone());
                for &t in &self.targets {
                    let mut x = d.clone();
                    x.push((c, t));
                    next.push(x);
                }
            }
            out = next;
        }
        out
    }
}

#[test]
fn req_turn_002_property_solver_matches_brute_force() {
    // REQ-TURN-002; CR 508.1c-d, 701.15: for random small instances check_declaration accepts
    // exactly the declarations that obey every restriction and reach the cost-free maximum, and
    // max_requirements equals the brute-force maximum.
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let (mut with_max, mut with_restriction, mut with_paid) = (0, 0, 0);
    for round in 0..250 {
        let inst = gen_instance(&mut rng);
        let all = inst.all();
        let max = all
            .iter()
            .filter(|d| inst.restrictions_ok(d) && !inst.gated(d))
            .map(|d| inst.score(d))
            .max()
            .unwrap_or(0);
        assert_eq!(max_requirements(&inst.host), max, "round {round}");
        with_max += usize::from(max > 0);
        with_restriction += usize::from(all.iter().any(|d| !inst.restrictions_ok(d)));
        for d in &all {
            let want = inst.restrictions_ok(d) && inst.score(d) >= max;
            let got = check_declaration(&inst.host, &decl(d));
            assert_eq!(got.is_ok(), want, "round {round}: {d:?} -> {got:?}");
            assert_eq!(requirements_obeyed(&inst.host, &decl(d)), inst.score(d));
            with_paid += usize::from(got.is_ok_and(|n| n > max));
        }
    }
    // The generator is not vacuous.
    assert!(with_max > 50, "{with_max}");
    assert!(with_restriction > 50, "{with_restriction}");
    assert!(with_paid > 0, "{with_paid}");
}

#[test]
fn req_turn_002_property_accepted_declaration_reaches_max() {
    // REQ-TURN-002; CR 508.1d (issue #67 acceptance criterion): any accepted declaration obeys
    // the maximum number of requirements; exactly the maximum when it needs no cost.
    let mut rng = Rng(0x0123_4567_89AB_CDEF);
    for round in 0..250 {
        let inst = gen_instance(&mut rng);
        let max = max_requirements(&inst.host);
        for d in inst.all() {
            if let Ok(obeyed) = check_declaration(&inst.host, &decl(&d)) {
                assert_eq!(obeyed, requirements_obeyed(&inst.host, &decl(&d)));
                if attack_costs(&inst.host, &decl(&d)).is_empty() {
                    assert_eq!(obeyed, max, "round {round}: {d:?}");
                } else {
                    assert!(obeyed >= max, "round {round}: {d:?}");
                }
            }
        }
        // Deterministic across runs (R3).
        assert_eq!(attack_options(&inst.host), attack_options(&inst.host));
    }
}

fn random_json(rng: &mut Rng, depth: u32) -> Value {
    match rng.below(if depth == 0 { 6 } else { 8 }) {
        0 => Value::Null,
        1 => Value::Bool(rng.coin()),
        2 => json!(rng.next()),
        3 => json!(rng.below(5)),
        4 => json!(["DEFENDER", "EACH_ATTACKER", "x", ""][rng.pick(4)]),
        5 => json!(-1 - i64::try_from(rng.below(3)).unwrap()),
        6 => Value::Array(
            (0..rng.below(4))
                .map(|_| random_json(rng, depth - 1))
                .collect(),
        ),
        _ => {
            let keys = ["ids", "players", "objects", "n", "attackers"];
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
fn req_turn_002_random_params_never_panic() {
    // REQ-TURN-002; R12: random untrusted params of every attack kind are ignored or applied,
    // never a panic; results are deterministic.
    let keys = [
        "attackers",
        "attackTarget",
        "maxAttackers",
        "notAlone",
        "per",
        "ignore",
        "other",
    ];
    let kinds = [
        RuleKind::AttackRestriction,
        RuleKind::AttackRequirement,
        RuleKind::AttackCost,
        RuleKind::AttackAsThough,
    ];
    let mut rng = Rng(0xDEAD_BEEF_CAFE_F00D);
    for _ in 0..300 {
        let mut fxs = Vec::new();
        for id in 1..=1 + rng.below(4) {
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
        let mut h = H::four(&[1, 2, 3]).with_rules(&fxs);
        h.cands[2].has_defender = true;
        h.pws = vec![(o(30), p(3))];
        h.goad.insert(o(1), [p(2)].into_iter().collect());
        let options = attack_options(&h);
        assert_eq!(options, attack_options(&h));
        let _ = declare_attackers_payload(&options);
        for d in [
            decl(&[]),
            decl(&[(1, pl(2))]),
            decl(&[(1, pl(3)), (2, pm(30))]),
            decl(&[(1, pl(4)), (2, pl(4)), (3, pl(2))]),
        ] {
            let r = check_declaration(&h, &d);
            assert_eq!(r, check_declaration(&h, &d));
            let items = attack_costs(&h, &d);
            let _ = total_attack_cost(&items);
            let _ = requirements_obeyed(&h, &d);
        }
    }
}

#[test]
fn req_turn_002_attack_payment_forwards_nested_choices() {
    // REQ-TURN-002, REQ-CAST-001, REQ-CORE-005, REQ-NET-003.
    let mut h = H::two(&[1]).with_rules(&[fx(1, RuleKind::AttackCost).cost(vec![mana("{1}{U}")])]);
    h.selectable = true;
    let before = h.state_hash();
    let procedure = |s: &mut H, ctx: &mut ChoiceContext<'_>| {
        let mut txn = Transactions::new(s.clone());
        let out = declare_attackers(&mut txn, ctx, &decl(&[(1, pl(2))]))?;
        *s = txn.into_state().expect("closed");
        Ok(out)
    };
    let output = |n| ChoiceResponse::SubmitChoiceValue {
        value: crate::choice::ChoiceValue::Number(n),
    };
    let answers = [
        ChoiceResponse::PayCosts {
            auto_pay: false,
            methods: vec![],
            mana_abilities: vec![(o(500), "produce".into())],
        },
        output(1),
        ChoiceResponse::Yes,
        ChoiceResponse::PayCosts {
            auto_pay: false,
            methods: vec![(0, vec![o(22)])],
            mana_abilities: vec![],
        },
        ChoiceResponse::Yes,
    ];
    let mut session = ChoiceSession::start(h.clone(), procedure).expect("start");
    for (i, answer) in answers.iter().enumerate() {
        let request = session.pending().expect("next choice").clone();
        assert_eq!(request.chooser, p(1));
        if i == 1 {
            assert!(session.submit(request.request_id, output(2)).is_err());
            assert_eq!(session.pending(), Some(&request));
        }
        assert_eq!(session.state_hash(), before);
        session
            .submit(request.request_id, answer.clone())
            .expect("valid answer");
    }
    let replay = ChoiceSession::replay(h, procedure, &answers).expect("replay");
    assert_eq!(session.state_hash(), replay.state_hash());
    let Status::Done {
        state,
        output: AttackOutcome::Declared { .. },
    } = session.status()
    else {
        panic!("attack failed")
    };
    assert!(state.pool.units().is_empty());
    assert_eq!(state.tapped, [o(1), o(22)].into_iter().collect());
    assert_eq!(state.cast_hooks, 0);
}

#[test]
fn req_turn_002_at_least_one_is_a_single_requirement_per_declaration() {
    let group = fx(1, RuleKind::AttackRequirement)
        .target_players(&[3])
        .with("perDeclaration", json!(true));
    let h = H::four(&[1, 2, 3]).with_rules(&[
        group,
        fx(2, RuleKind::AttackRequirement)
            .target_players(&[2])
            .attackers(&[1]),
        fx(3, RuleKind::AttackRestriction).with("maxAttackers", json!(2)),
    ]);
    assert_eq!(max_requirements(&h), 2);
    assert_eq!(requirements_obeyed(&h, &decl(&[(1, pl(3)), (2, pl(3))])), 1);
    assert!(!legal(&h, &[(1, pl(3)), (2, pl(3))]));
    assert!(legal(&h, &[(1, pl(2)), (2, pl(3))]));
    assert!(legal(&h, &[(1, pl(2)), (3, pl(3))]));
    assert!(!legal(&h, &[(1, pl(2)), (2, pl(4))]));
    let h = H::four(&[1, 2]).with_rules(&[
        fx(1, RuleKind::AttackRequirement)
            .with("perDeclaration", json!(true))
            .target_players(&[3]),
        fx(2, RuleKind::AttackCost)
            .target_players(&[3])
            .cost(vec![mana("{1}")]),
        fx(3, RuleKind::AttackRequirement).with("perDeclaration", json!(false)),
    ]);
    assert_eq!(max_requirements(&h), 0);
    assert!(legal(&h, &[]));
    assert_eq!(check_declaration(&h, &decl(&[(1, pl(3))])), Ok(1));
}

/// REQ-TURN-002, CR 302.6, 508.1a, 609.4.
#[test]
fn req_turn_002_attack_only_haste_leaves_defender_and_tap_unchanged() {
    let mut h = H::two(&[1, 2, 3, 4]);
    for candidate in &mut h.cands {
        candidate.controlled_since_turn_began = false;
    }
    h.cands[1].has_defender = true;
    h.cands[2].tapped = true;
    let h = h.with_rules(&[fx(1, RuleKind::AttackAsThough)
        .attackers(&[1, 2, 3])
        .with("ignore", json!("SUMMONING_SICKNESS"))]);
    assert_eq!(
        listed(&h).into_iter().map(|(c, _)| c).collect::<Vec<_>>(),
        vec![1]
    );
    assert!(legal(&h, &[(1, pl(2))]));
    assert!(!h.cands[0].has_haste);
}
