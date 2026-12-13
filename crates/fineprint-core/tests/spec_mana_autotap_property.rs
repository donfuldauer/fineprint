// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Seeded property tests for the auto-tap solver `preview_auto_tap` (REQ-API-002,
//! REQ-CORE-006; CR 106.4, 106.6, 106.6a, 107.4a, 107.4b, 107.4c, 107.4h, 118.3, 118.3a,
//! 601.2g, 601.2h, 605.3a, 605.3b, 605.3c): validity, exactness against a brute-force
//! reference, the unpayable property, and acceptance of every returned solution by the payment
//! procedure `pay_total_cost` on a fake host. Black-box: written from the work-item brief only.
//! Randomness is `Pcg64Dxsm::from_u64_seed` over literal seeds only (R3). Every name is invented
//! and neutral (R5).

#[path = "spec_mana_autotap_support.rs"]
mod support;

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::hash::{Digest, leaf_digest};
use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_core::casting::{
    CostBasis, LockedCost, ManaActivation, ManaComponent, ManaPart, PayError, PayOutcome, PayState,
    PayStopReason, PaymentMethodOffer, determine_total_cost, pay_total_cost,
};
use fineprint_core::choice::{
    ChoiceContext, ChoiceResponse, ChoiceSession, ChoiceType, ChoiceValue, Interrupt, Status,
};
use fineprint_core::layers::CostStages;
use fineprint_core::mana::{
    AutoTapSolution, MAX_SOLUTIONS, ManaPool, ManaSource, ManaUnit, SpendPurpose, plan_payment,
    preview_auto_tap, preview_auto_tap_on,
};
use fineprint_core::memory::SpellHistory;
use fineprint_core::txn::{Transactional, Transactions};
use fineprint_dsl::ability::CostAST;
use fineprint_dsl::mana::ManaCostDSL;
use support::*;

const SEEDS: [u64; 3] = [0x5eed_0001, 0x5eed_0002, 0x5eed_0003];
const P1: PlayerId = PlayerId::new(1);
const SPELL: ObjectId = ObjectId::new(100);

// ---------------------------------------------------------------------------------------------
// Requirement 3 / 12: validity and the unpayable property
// ---------------------------------------------------------------------------------------------

/// REQ-API-002, REQ-CORE-006 (requirements 3, 9, 12): over 3 seeds x 400 random cases (up to 12
/// entries) every returned solution is valid and ranked, the call is deterministic and pure, and
/// when even every output of every entry (ignoring `{T}`) cannot pay, the result is empty
/// (CR 601.2h, 106.6, 107.4a-c, 107.4h, 118.3).
#[test]
fn req_api_002_req_core_006_property_valid_and_unpayable() {
    // CR 601.2h, CR 106.6, CR 107.4a, CR 107.4b, CR 107.4c, CR 107.4h, CR 118.3
    let mut unpayable_cases = 0usize;
    let mut payable_cases = 0usize;
    for seed in SEEDS {
        let mut g = Rng::new(seed);
        for _ in 0..400 {
            let pool = g.pool();
            let sources = g.sources(12);
            let cost = g.cost();
            let p = g.purpose();
            let max = [MAX_SOLUTIONS, 1, 5, 100][g.idx(4)];
            let sols = solve(&pool, &sources, &cost, &p, max);
            assert_eq!(sols, preview_auto_tap(&pool, &sources, &cost, &p, max));
            if plan_payment(&everything(&pool, &sources), &cost, &p).is_none() {
                unpayable_cases += 1;
                assert!(sols.is_empty(), "unpayable but solved: {sols:?}");
            } else if !sols.is_empty() {
                payable_cases += 1;
            }
        }
    }
    assert!(
        unpayable_cases > 50,
        "unpayable cases exercised: {unpayable_cases}"
    );
    assert!(
        payable_cases > 50,
        "payable cases exercised: {payable_cases}"
    );
}

// ---------------------------------------------------------------------------------------------
// Requirement 10: exactness against the reference
// ---------------------------------------------------------------------------------------------

/// REQ-API-002 (requirement 10): for at most 8 entries with at most 2 outputs each, the result
/// equals the brute-force reference (every subset, every output, the `{T}` rule, validity via
/// `plan_payment`, sorted by K1-K4, truncated), over 3 seeds x 300 cases; an empty result means
/// no valid candidate exists (CR 601.2h, 118.3, 605.3b).
#[test]
fn req_api_002_property_exact_against_reference() {
    // CR 601.2h, CR 118.3, CR 605.3b
    let mut nonempty = 0usize;
    let mut multi = 0usize;
    for seed in SEEDS {
        let mut g = Rng::new(seed ^ 0xa11);
        for case in 0..300 {
            let pool = g.pool();
            let sources = g.sources(8);
            let cost = g.cost();
            let p = g.purpose();
            let max = [MAX_SOLUTIONS, 0, 1, 2, 7, 1000][g.idx(6)];
            let got = solve(&pool, &sources, &cost, &p, max);
            let want = reference(&pool, &sources, &cost, &p, max);
            assert_eq!(
                got, want,
                "seed {seed:#x} case {case}: pool {pool:?} sources {sources:?} cost {cost:?} purpose {p:?} max {max}"
            );
            if reference(&pool, &sources, &cost, &p, MAX_SOLUTIONS).is_empty() {
                assert!(preview_auto_tap(&pool, &sources, &cost, &p, MAX_SOLUTIONS).is_empty());
            } else {
                nonempty += 1;
            }
            multi += usize::from(got.len() > 1);
        }
    }
    assert!(nonempty > 100, "non-empty cases exercised: {nonempty}");
    assert!(multi > 30, "multi-solution cases exercised: {multi}");
}

/// REQ-API-002 (requirement 7): the prefix property over random inputs: for every `n < m` in
/// 0..=34, the result for `n` is a prefix of the result for `m` (CR 601.2h).
#[test]
fn req_api_002_property_prefix() {
    // CR 601.2h
    for seed in SEEDS {
        let mut g = Rng::new(seed ^ 0xbee);
        for _ in 0..40 {
            let pool = g.pool();
            let sources = g.sources(8);
            let cost = g.cost();
            let p = g.purpose();
            let all: Vec<Vec<AutoTapSolution>> = (0..=34)
                .map(|n| preview_auto_tap(&pool, &sources, &cost, &p, n))
                .collect();
            for n in 0..all.len() {
                assert!(all[n].len() <= n);
                for m in n + 1..all.len() {
                    assert_eq!(all[n].as_slice(), &all[m][..all[n].len()]);
                    if all[n].len() < n {
                        assert_eq!(all[m].len(), all[n].len(), "a short list is complete");
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Requirement 11: acceptance by the payment procedure
// ---------------------------------------------------------------------------------------------

/// One mana ability of the fake host, fixed per `(source, ability id)` key: the units each
/// activation adds, whether its cost includes `{T}`, whether it can be activated only while its
/// source is untapped (without a `{T}` cost), and another source its activation (or a triggered
/// mana ability it causes, CR 605.4a) also taps.
#[derive(Clone, Debug)]
struct Ability {
    units: Vec<ManaUnit>,
    taps: bool,
    requires_untapped: bool,
    taps_also: Option<ObjectId>,
}

/// The fake host: one player's pool, the spend purpose, and one fixed [`Ability`] per
/// `(source, ability id)` key. It is built from the source list only, never from a solution, so
/// every solution is submitted from the identical starting state (CR-018 point 2 (b)).
#[derive(Clone, Debug)]
struct Host {
    sources: Vec<ManaSource>,
    selectable: bool,
    pool: ManaPool,
    empty: ManaPool,
    purpose: SpendPurpose,
    abilities: BTreeMap<(ObjectId, String), Ability>,
    /// Tapped sources (CR 118.3).
    tapped: BTreeSet<ObjectId>,
    activated: Vec<(ObjectId, String)>,
    cast: bool,
}

impl Host {
    /// The host for `sources`: per key the first entry (in slice order) with at least one output
    /// gives the ability: its first output's units and its `uses_tap`. Keys with no output are
    /// not listed (they are never used). Independent of any solution.
    fn new(pool: &ManaPool, purpose: &SpendPurpose, sources: &[ManaSource]) -> Host {
        let mut abilities = BTreeMap::new();
        for src in sources {
            if src.outputs.is_empty() {
                continue;
            }
            abilities
                .entry((src.source, src.ability_id.clone()))
                .or_insert_with(|| Ability {
                    units: expected_units(src, 0),
                    taps: src.uses_tap,
                    requires_untapped: false,
                    taps_also: None,
                });
        }
        Host {
            pool: pool.clone(),
            sources: sources.to_vec(),
            selectable: false,
            empty: ManaPool::default(),
            purpose: purpose.clone(),
            abilities,
            tapped: BTreeSet::new(),
            activated: Vec::new(),
            cast: false,
        }
    }

    fn ability_mut(&mut self, source: u64, id: &str) -> &mut Ability {
        self.abilities
            .get_mut(&(obj(source), id.to_owned()))
            .expect("a listed key")
    }

    /// The real ability `(source, id)` has no `{T}` in its cost but can be activated only while
    /// its source is untapped (CR 602.5, 118.3).
    fn untapped_only(mut self, source: u64, id: &str) -> Host {
        let a = self.ability_mut(source, id);
        a.taps = false;
        a.requires_untapped = true;
        self
    }

    /// Activating `(source, id)` also taps `other` (a side effect, CR 605.4a).
    fn taps_also(mut self, source: u64, id: &str, other: u64) -> Host {
        self.ability_mut(source, id).taps_also = Some(obj(other));
        self
    }

    fn blocked(&self, key: &(ObjectId, String)) -> bool {
        self.abilities
            .get(key)
            .is_none_or(|a| (a.taps || a.requires_untapped) && self.tapped.contains(&key.0))
    }
}

/// The source list of the documented contract (CR-018 point 2 (a)) for the acceptance property:
/// per `(source, ability id)` key the first entry (in slice order) with at least one output
/// gives every entry of that key its `source_is_snow`, `uses_tap` and `outputs = [its first
/// output]`; entries of a key with no output stay unchanged (they are never used).
fn normalised(sources: &[ManaSource]) -> Vec<ManaSource> {
    let mut first: BTreeMap<(ObjectId, String), &ManaSource> = BTreeMap::new();
    for src in sources {
        if !src.outputs.is_empty() {
            first
                .entry((src.source, src.ability_id.clone()))
                .or_insert(src);
        }
    }
    sources
        .iter()
        .map(
            |src| match first.get(&(src.source, src.ability_id.clone())) {
                Some(f) => ManaSource {
                    source: src.source,
                    ability_id: src.ability_id.clone(),
                    source_is_snow: f.source_is_snow,
                    uses_tap: f.uses_tap,
                    outputs: vec![f.outputs[0].clone()],
                },
                None => src.clone(),
            },
        )
        .collect()
}

impl Transactional for Host {
    fn state_hash(&self) -> Digest {
        leaf_digest(format!("{self:?}").as_bytes())
    }

    fn priority_player(&self) -> Option<PlayerId> {
        Some(P1)
    }

    fn carry_durable(restored: Host, _before: &Host, _after: &Host) -> Host {
        restored
    }
}

impl PayState for Host {
    fn mana_pool(&self, player: PlayerId) -> &ManaPool {
        if player == P1 {
            &self.pool
        } else {
            &self.empty
        }
    }

    fn mana_pool_mut(&mut self, player: PlayerId) -> &mut ManaPool {
        if player == P1 {
            &mut self.pool
        } else {
            &mut self.empty
        }
    }

    fn available_mana_abilities(&self, _player: PlayerId) -> Vec<(ObjectId, String)> {
        self.abilities
            .keys()
            .filter(|k| !self.blocked(k))
            .cloned()
            .collect()
    }

    fn mana_sources(&self, _: PlayerId) -> Vec<ManaSource> {
        self.sources.clone()
    }

    fn mana_output_count(&self, _: PlayerId, source: ObjectId, ability: &str) -> usize {
        if !self.selectable {
            return 1;
        }
        self.sources
            .iter()
            .find(|s| s.source == source && s.ability_id == ability)
            .map_or(0, |s| s.outputs.len())
    }

    fn activate_mana_ability_with_output(
        &mut self,
        player: PlayerId,
        source: ObjectId,
        ability: &str,
        output: usize,
    ) -> Result<ManaActivation, PayError> {
        if self.selectable {
            let src = self
                .sources
                .iter()
                .find(|s| s.source == source && s.ability_id == ability)
                .ok_or(PayError::Unpayable)?;
            if output >= src.outputs.len() {
                return Err(PayError::Unpayable);
            }
            self.abilities
                .get_mut(&(source, ability.to_owned()))
                .unwrap()
                .units = expected_units(src, output);
        } else if output != 0 {
            return Err(PayError::Unpayable);
        }
        self.activate_mana_ability(player, source, ability)
    }

    fn activate_mana_ability(
        &mut self,
        player: PlayerId,
        source: ObjectId,
        ability_id: &str,
    ) -> Result<ManaActivation, PayError> {
        let key = (source, ability_id.to_owned());
        if self.blocked(&key) {
            return Err(PayError::Unpayable);
        }
        let Some(a) = self.abilities.get(&key).cloned() else {
            return Err(PayError::Illegal("test: unknown mana ability".to_owned()));
        };
        if a.taps {
            self.tapped.insert(source);
        }
        if let Some(other) = a.taps_also {
            self.tapped.insert(other);
        }
        let units = a.units;
        self.activated.push(key);
        let pool = self.mana_pool_mut(player);
        for u in units {
            pool.add(u);
        }
        Ok(ManaActivation {
            library_touching: false,
        })
    }

    fn cost_is_late(&self, _player: PlayerId, _item: &CostAST) -> bool {
        false
    }

    fn pay_cost_item(
        &mut self,
        _player: PlayerId,
        _stack_object: ObjectId,
        _item: &CostAST,
    ) -> Result<ManaActivation, PayError> {
        Err(PayError::Illegal("test: no cost items".to_owned()))
    }

    fn pay_life(&mut self, _player: PlayerId, amount: u64) -> Result<(), PayError> {
        if amount == 0 {
            Ok(())
        } else {
            Err(PayError::Unpayable)
        }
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
        Err(PayError::Illegal("test: no payment methods".to_owned()))
    }

    fn record_cast(&mut self, _player: PlayerId, _stack_object: ObjectId, _history: SpellHistory) {
        self.cast = true;
    }

    fn queue_cast_triggers(&mut self, _player: PlayerId, _stack_object: ObjectId) {}

    fn purpose(&self, _player: PlayerId, _stack_object: ObjectId) -> SpendPurpose {
        self.purpose.clone()
    }
}

/// The cost as mana symbols: generic first, then W, U, B, R, G, `{C}`, `{S}`; `{0}` when zero.
fn cost_text(c: &ManaComponent) -> String {
    let mut s = String::new();
    if c.generic > 0 {
        s.push_str(&format!("{{{}}}", c.generic));
    }
    for (n, sym) in [
        (c.white, "{W}"),
        (c.blue, "{U}"),
        (c.black, "{B}"),
        (c.red, "{R}"),
        (c.green, "{G}"),
        (c.colorless, "{C}"),
        (c.snow, "{S}"),
    ] {
        for _ in 0..n {
            s.push_str(sym);
        }
    }
    if s.is_empty() {
        s.push_str("{0}");
    }
    s
}

/// The locked total cost whose mana part is exactly `cost` (CR 601.2f), as `spec_casting_pay.rs`
/// derives it.
fn locked(cost: &ManaComponent) -> LockedCost {
    let mc = ManaCostDSL::parse(&cost_text(cost)).expect("parses");
    let basis = CostBasis::from_mana_cost(Some(&mc), None, &[], Vec::new()).expect("basis");
    let lc = determine_total_cost(&basis, &[], &CostStages::default(), &[]).expect("locked");
    assert_eq!(lc.mana(), &ManaPart::Payable(*cost), "the locked mana part");
    lc
}

/// Submits `s` to `pay_total_cost` on a clone of `start` (so every solution starts from the same
/// host state): activates the solution's mana abilities in order in one answer, then (CR-015)
/// answers the follow-up request with a plain payment. Returns the outcome (`None` for a
/// procedure error) and the final host.
fn submit(start: &Host, cost: &ManaComponent, s: &AutoTapSolution) -> (Option<PayOutcome>, Host) {
    let host = start.clone();
    let lc = locked(cost);
    let procedure = move |st: &mut Host,
                          ctx: &mut ChoiceContext<'_>|
          -> Result<Option<PayOutcome>, Interrupt> {
        let mut txn = Transactions::new(st.clone());
        let cp = txn.checkpoint();
        let r = pay_total_cost(&mut txn, cp, ctx, P1, SPELL, &lc, SpellHistory::default());
        let out = match r {
            Err(Interrupt::Pending(p)) => return Err(Interrupt::Pending(p)),
            Err(_) => None,
            Ok(o) => Some(o),
        };
        *st = txn.state().clone();
        Ok(out)
    };
    let mut session = ChoiceSession::start(host, procedure).expect("starts");
    if let Some(req) = session.pending() {
        let id = req.request_id;
        let answer = ChoiceResponse::PayCosts {
            auto_pay: false,
            methods: Vec::new(),
            mana_abilities: s
                .activations
                .iter()
                .map(|a| (a.source, a.ability_id.clone()))
                .collect(),
        };
        session.submit(id, answer).expect("a valid answer");
        for a in &s.activations {
            if start.mana_output_count(P1, a.source, &a.ability_id) > 1 {
                let req = session.pending().expect("output request");
                assert_eq!(req.choice_type, ChoiceType::ChooseOptionOrValue);
                assert_eq!(req.reason.source, Some(a.source));
                assert_eq!(req.chooser, P1);
                session
                    .submit(
                        req.request_id,
                        ChoiceResponse::SubmitChoiceValue {
                            value: ChoiceValue::Number(i64::try_from(a.output).unwrap()),
                        },
                    )
                    .expect("selected output accepted");
            }
        }
        // CR-015 (CR 601.2g, 605.3a): an answer that activated at least one listed ability is
        // followed by a new PAY_MANA_AND_COSTS request; the plain answer ends the window and pays.
        if !s.activations.is_empty() {
            let id = session
                .pending()
                .expect("CR-015: a second request after the activating answer")
                .request_id;
            let plain = ChoiceResponse::PayCosts {
                auto_pay: false,
                methods: Vec::new(),
                mana_abilities: Vec::new(),
            };
            session.submit(id, plain).expect("a valid answer");
        }
    } else {
        // CR 601.2g: nothing to ask only when there is nothing to pay.
        assert!(cost.is_zero(), "no ask for {cost:?}");
        assert!(s.activations.is_empty());
    }
    match session.status() {
        Status::Done { state, output } => (output.clone(), state.clone()),
        Status::Pending(r) => panic!("still pending: {:?}", r.payload),
    }
}

/// REQ-API-002 (requirement 11, the issue's acceptance property "every returned solution is
/// accepted when submitted"): over 3 seeds x 300 random cases (pools with restricted, snow and
/// plain units, random entries, mixed costs, random purposes), every returned solution, submitted
/// to `pay_total_cost` by listing its activations in order, commits and spends exactly the units
/// `plan.spent` names in `pool_after`, in that order (CR 601.2g, 601.2h, 605.3a, 605.3b, 605.3c,
/// 118.3, 118.3a, 106.6, 106.6a). Tested for the documented contract of CR-018 point 2: the
/// generated sources are normalised to single-output entries with one fixed behaviour per
/// `(source, ability id)` key, and the host is built once from them, never from a solution.
#[test]
fn req_api_002_property_every_solution_accepted_when_submitted() {
    // CR 601.2g, CR 601.2h, CR 605.3a, CR 605.3b, CR 605.3c, CR 118.3, CR 118.3a, CR 106.6,
    // CR 106.6a
    let mut submitted = 0usize;
    let mut with_activations = 0usize;
    for seed in SEEDS {
        let mut g = Rng::new(seed ^ 0xacc);
        for case in 0..300 {
            let pool = g.pool();
            // CR-018 point 2 (a), (b): single-output entries, one fixed ability per key.
            let sources = normalised(&g.sources(7));
            let cost = g.cost();
            let p = g.purpose();
            let sols = solve(&pool, &sources, &cost, &p, MAX_SOLUTIONS);
            // Built ONCE from the sources only: never from a solution.
            let start = Host::new(&pool, &p, &sources);
            for s in &sols {
                let (outcome, host) = submit(&start, &cost, s);
                let after = s.pool_after(&pool);
                let want: Vec<ManaUnit> = s
                    .plan
                    .spent
                    .iter()
                    .map(|&i| after.units()[i].clone())
                    .collect();
                match outcome {
                    Some(PayOutcome::Committed {
                        spent,
                        riders_fired,
                    }) => {
                        assert_eq!(spent, want, "seed {seed:#x} case {case}: {s:?}");
                        let riders: Vec<_> = want.iter().map(|u| u.riders.clone()).collect();
                        assert_eq!(riders_fired, riders, "riders parallel to spent");
                    }
                    other => panic!(
                        "seed {seed:#x} case {case}: not committed {other:?}: pool {pool:?} sources {sources:?} cost {cost:?} solution {s:?}"
                    ),
                }
                assert!(host.cast, "the spell became cast");
                let listed: Vec<(ObjectId, String)> = s
                    .activations
                    .iter()
                    .map(|a| (a.source, a.ability_id.clone()))
                    .collect();
                assert_eq!(host.activated, listed, "each listed ability activated once");
                submitted += 1;
                with_activations += usize::from(!s.activations.is_empty());
            }
        }
    }
    assert!(submitted > 300, "solutions submitted: {submitted}");
    assert!(
        with_activations > 200,
        "with activations: {with_activations}"
    );
}

/// REQ-API-002 (requirement 11): the cost text round-trips through the locked cost for every
/// symbol kind, so the acceptance property pays exactly the cost given to the solver.
#[test]
fn req_api_002_locked_cost_matches_component() {
    // CR 107.4a, CR 107.4b, CR 107.4c, CR 107.4h
    for c in [
        mc(0, 0, 0, 0, 0, 0, 0, 0),
        mc(3, 1, 1, 1, 1, 1, 1, 1),
        mc(0, 2, 0, 0, 0, 0, 2, 2),
        mc(12, 0, 0, 0, 0, 0, 0, 0),
    ] {
        let _ = locked(&c);
    }
}

// ---------------------------------------------------------------------------------------------
// CR-018: what the submission guarantee covers, and what it does not
// ---------------------------------------------------------------------------------------------

/// The answer a solution gives: its `(source, ability id)` list, in order.
fn answer_of(s: &AutoTapSolution) -> Vec<(ObjectId, String)> {
    s.activations
        .iter()
        .map(|a| (a.source, a.ability_id.clone()))
        .collect()
}

/// The units `plan.spent` names in `pool_after`, in order.
fn wanted_spend(pool: &ManaPool, s: &AutoTapSolution) -> Vec<ManaUnit> {
    let after = s.pool_after(pool);
    s.plan
        .spent
        .iter()
        .map(|&i| after.units()[i].clone())
        .collect()
}

/// Submits `s` from `start` and asserts it commits, spends exactly `wanted_spend`, activates
/// exactly the solution's listed abilities and casts the spell.
fn assert_commits(pool: &ManaPool, start: &Host, cost: &ManaComponent, s: &AutoTapSolution) {
    let (outcome, host) = submit(start, cost, s);
    match outcome {
        Some(PayOutcome::Committed { spent, .. }) => {
            assert_eq!(spent, wanted_spend(pool, s), "spent units of {s:?}");
        }
        other => panic!("not committed {other:?}: {s:?}"),
    }
    assert!(host.cast, "the spell became cast");
    assert_eq!(
        host.activated,
        answer_of(s),
        "each listed ability activated once"
    );
}

/// Submits `s` from `start` and asserts it rolls back for unpayable mana with the state of the
/// start (CR 118.3c, CR 734.1).
fn assert_rolls_back_unpayable(start: &Host, cost: &ManaComponent, s: &AutoTapSolution) {
    let (outcome, host) = submit(start, cost, s);
    match outcome {
        Some(PayOutcome::RolledBack(rb)) => {
            assert!(
                matches!(rb.reason, PayStopReason::UnpayableMana),
                "{:?}",
                rb.reason
            );
            assert_eq!(
                rb.state_hash,
                start.state_hash(),
                "the reported hash is the start"
            );
        }
        other => panic!("not rolled back {other:?}: {s:?}"),
    }
    assert_eq!(
        host.state_hash(),
        start.state_hash(),
        "the state is the start"
    );
    assert!(!host.cast);
}

/// REQ-API-002, REQ-CAST-001 (CR-018 convention (i); thread 4761872082): an ability whose
/// controller selects `{W}` or `{U}` is exposed as one entry per output, both `{T}` on one object.
/// For cost `{1}` from an empty pool the two previews have distinct answers and, submitted from
/// the identical starting host, both commit, spending the `{W}` unit and the `{U}` unit
/// respectively (CR 605.3b, 608.2d, 118.3). `{W}{U}` is unpayable (one object, one `{T}`); a
/// pool-only payment still commits.
#[test]
fn req_api_002_two_output_entries_one_per_output_commit_from_the_same_state() {
    // CR 605.3b, CR 608.2d, CR 118.3, CR 601.2h
    let sources = vec![
        entry(1, "test.ability_w", &[W]).taps(),
        entry(1, "test.ability_u", &[U]).taps(),
    ];
    let pool = ManaPool::default();
    let p = any_purpose();
    let one = mc(1, 0, 0, 0, 0, 0, 0, 0);
    let sols = solve(&pool, &sources, &one, &p, MAX_SOLUTIONS);
    assert_eq!(shape(&sols), vec![vec![(0, 0)], vec![(1, 0)]]);
    assert_ne!(answer_of(&sols[0]), answer_of(&sols[1]), "distinct answers");
    let start = Host::new(&pool, &p, &sources);
    let spends: Vec<Vec<ManaUnit>> = sols.iter().map(|s| wanted_spend(&pool, s)).collect();
    assert_eq!(spends[0], vec![ManaUnit::new(W, obj(1))]);
    assert_eq!(spends[1], vec![ManaUnit::new(U, obj(1))]);
    for s in &sols {
        assert_commits(&pool, &start, &one, s);
    }
    // One object, one {T}: {W}{U} cannot be paid from these entries (CR 118.3).
    assert!(
        solve(
            &pool,
            &sources,
            &mc(0, 1, 1, 0, 0, 0, 0, 0),
            &p,
            MAX_SOLUTIONS
        )
        .is_empty()
    );
    // A pool-only payment still commits, with no activation.
    let rich = pool_of(&[ManaUnit::new(G, obj(1000))]);
    let sols = solve(&rich, &sources, &one, &p, MAX_SOLUTIONS);
    assert!(sols[0].activations.is_empty(), "pool-only first: {sols:?}");
    let start = Host::new(&rich, &p, &sources);
    assert_commits(&rich, &start, &one, &sols[0]);
}

/// REQ-API-002, REQ-CAST-001 (CR-018 convention (i), the documented limit; thread 4761872017):
/// On a legacy host without CR-026 selectable outputs, ONE entry with `{W}` and `{U}` is preview-only. The two previews for
/// `{1}` differ only in `output` and in the produced and spent unit, but they give the IDENTICAL
/// `mana_abilities` answer (`PAY_COSTS` carries no output), so from the same starting host both
/// submissions realise the same output: here the host adds the first output, and both commit the
/// first solution's spend (CR 608.2d: the output is chosen as the ability resolves).
#[test]
fn req_api_002_multi_output_entry_is_preview_only() {
    // CR 605.3b, CR 608.2d, CR 601.2h
    let sources = vec![entry_alts(1, "test.ability_wu", &[&[W], &[U]]).taps()];
    let pool = ManaPool::default();
    let p = any_purpose();
    let one = mc(1, 0, 0, 0, 0, 0, 0, 0);
    let sols = solve(&pool, &sources, &one, &p, MAX_SOLUTIONS);
    assert_eq!(shape(&sols), vec![vec![(0, 0)], vec![(0, 1)]]);
    assert_eq!(
        answer_of(&sols[0]),
        answer_of(&sols[1]),
        "identical answers"
    );
    assert_ne!(sols[0].produced, sols[1].produced, "produced units differ");
    let first = wanted_spend(&pool, &sols[0]);
    assert_eq!(first, vec![ManaUnit::new(W, obj(1))]);
    assert_eq!(
        wanted_spend(&pool, &sols[1]),
        vec![ManaUnit::new(U, obj(1))]
    );
    // The host's activation adds the entry's first output.
    let start = Host::new(&pool, &p, &sources);
    for s in &sols {
        let (outcome, host) = submit(&start, &one, s);
        match outcome {
            Some(PayOutcome::Committed { spent, .. }) => {
                assert_eq!(spent, first, "the first solution's spend, for {s:?}");
            }
            other => panic!("not committed {other:?}: {s:?}"),
        }
        assert!(host.cast);
    }
}

const ABILITY_R: &str = "test.ability_r";
const ABILITY_U: &str = "test.ability_u";
const ABILITY_G: &str = "test.ability_g";

/// REQ-API-002, REQ-CAST-001 (CR-018 convention (ii), conservative encoding; thread
/// 4761871993): source 1 has A = `{T}`: add `{R}` and B = add `{U}` with no `{T}` cost, only
/// while the source is untapped, listed with `uses_tap = true`. `{R}{U}` has no preview (A and B
/// share one `{T}`); `{U}` is `[B]`, `{R}` is `[A]`, and each commits (CR 602.5, 118.3).
#[test]
fn req_api_002_untapped_only_ability_conservative_encoding_is_accepted() {
    // CR 602.5, CR 118.3, CR 605.3b
    let sources = vec![
        entry(1, ABILITY_R, &[R]).taps(),
        entry(1, ABILITY_U, &[U]).taps(),
    ];
    let pool = ManaPool::default();
    let p = any_purpose();
    let start = Host::new(&pool, &p, &sources).untapped_only(1, ABILITY_U);
    assert!(
        solve(
            &pool,
            &sources,
            &mc(0, 0, 1, 0, 1, 0, 0, 0),
            &p,
            MAX_SOLUTIONS
        )
        .is_empty()
    );
    for (cost, want) in [
        (mc(0, 0, 1, 0, 0, 0, 0, 0), vec![vec![(1, 0)]]),
        (reds(1), vec![vec![(0, 0)]]),
    ] {
        let sols = solve(&pool, &sources, &cost, &p, MAX_SOLUTIONS);
        assert_eq!(shape(&sols), want, "cost {cost:?}");
        assert_commits(&pool, &start, &cost, &sols[0]);
    }
}

/// REQ-API-002, REQ-CAST-001 (CR-018 convention (ii), ordered encoding; thread 4761871993): the
/// untapped-only B (no `{T}`, `uses_tap = false`) listed BEFORE the `{T}` ability A of the same
/// source: `{R}{U}` previews `[(0, B), (1, A)]` (ascending index order) and it commits: B is
/// activated while the source is untapped, then A taps it (CR 602.5, 118.3, 605.3b).
#[test]
fn req_api_002_untapped_only_ability_listed_first_is_accepted() {
    // CR 602.5, CR 118.3, CR 605.3b
    let sources = vec![entry(1, ABILITY_U, &[U]), entry(1, ABILITY_R, &[R]).taps()];
    let pool = ManaPool::default();
    let p = any_purpose();
    let start = Host::new(&pool, &p, &sources).untapped_only(1, ABILITY_U);
    let cost = mc(0, 0, 1, 0, 1, 0, 0, 0);
    let sols = solve(&pool, &sources, &cost, &p, MAX_SOLUTIONS);
    assert_eq!(shape(&sols), vec![vec![(0, 0), (1, 0)]]);
    assert_commits(&pool, &start, &cost, &sols[0]);
}

/// REQ-API-002, REQ-CAST-001 (CR-018 point 2 (c) and convention (ii): this documents the limit;
/// thread 4761871993): the untapped-only B listed AFTER the `{T}` ability A with
/// `uses_tap = false` is the encoding CR-018 excludes. `{R}{U}` previews `[(0, A), (1, B)]`, a
/// VALID preview, but submitting it rolls back: A taps the source, so B can no longer be
/// activated and payment skips it (CR 602.5, 118.3, 118.3c), leaving `{U}` unpaid (CR 734.1).
#[test]
fn req_api_002_untapped_only_ability_after_tap_is_outside_the_guarantee() {
    // CR 602.5, CR 118.3, CR 118.3c, CR 734.1
    let sources = vec![entry(1, ABILITY_R, &[R]).taps(), entry(1, ABILITY_U, &[U])];
    let pool = ManaPool::default();
    let p = any_purpose();
    let start = Host::new(&pool, &p, &sources).untapped_only(1, ABILITY_U);
    let cost = mc(0, 0, 1, 0, 1, 0, 0, 0);
    let sols = solve(&pool, &sources, &cost, &p, MAX_SOLUTIONS);
    assert_eq!(shape(&sols), vec![vec![(0, 0), (1, 0)]]);
    assert_rolls_back_unpayable(&start, &cost, &sols[0]);
    assert!(preview_auto_tap_on(&start, P1, (SPELL, &cost), MAX_SOLUTIONS).is_empty());
}

/// REQ-API-002, REQ-CAST-001 (CR-018 point 2 (c) and convention (iii): this documents the
/// limit; thread 4761872158): A (source 1, `{T}`: add `{R}`) whose activation also taps source 2
/// (as a triggered mana ability would, CR 605.4a), and B (source 2, `{T}`: add `{U}`). `{U}{R}`
/// previews `[(0, A), (1, B)]`, a VALID preview, but submitting it rolls back: B's source is
/// already tapped (CR 118.3, 118.3c, 734.1).
#[test]
fn req_api_002_triggered_mana_ability_that_taps_another_source_is_outside_the_guarantee() {
    // CR 605.4a, CR 118.3, CR 118.3c, CR 734.1
    let sources = vec![
        entry(1, ABILITY_R, &[R]).taps(),
        entry(2, ABILITY_U, &[U]).taps(),
    ];
    let pool = ManaPool::default();
    let p = any_purpose();
    let start = Host::new(&pool, &p, &sources).taps_also(1, ABILITY_R, 2);
    let cost = mc(0, 0, 1, 0, 1, 0, 0, 0);
    let sols = solve(&pool, &sources, &cost, &p, MAX_SOLUTIONS);
    assert_eq!(shape(&sols), vec![vec![(0, 0), (1, 0)]]);
    assert_rolls_back_unpayable(&start, &cost, &sols[0]);
    assert!(preview_auto_tap_on(&start, P1, (SPELL, &cost), MAX_SOLUTIONS).is_empty());
}

/// REQ-API-002, REQ-CAST-001 (CR-018 convention (ii), last sentence; thread 4761871993): a
/// non-tap ability C that stays available on a tapped source is listed with `uses_tap = false`.
/// With A (source 1, `{T}`: add `{R}`) before it, `{R}{G}` previews `[(0, A), (1, C)]` and it
/// commits (CR 605.3b, 118.3).
#[test]
fn req_api_002_non_tap_ability_available_on_a_tapped_source_is_accepted() {
    // CR 605.3b, CR 118.3
    let sources = vec![entry(1, ABILITY_R, &[R]).taps(), entry(1, ABILITY_G, &[G])];
    let pool = ManaPool::default();
    let p = any_purpose();
    let start = Host::new(&pool, &p, &sources);
    let cost = mc(0, 0, 0, 0, 1, 1, 0, 0);
    let sols = solve(&pool, &sources, &cost, &p, MAX_SOLUTIONS);
    assert_eq!(shape(&sols), vec![vec![(0, 0), (1, 0)]]);
    assert_commits(&pool, &start, &cost, &sols[0]);
}

/// REQ-API-002, REQ-CAST-001 (CR-026). Two alternatives of one ability from one state.
/// The initial PAY_COSTS is identical. The output request selects the exact unit spent.
#[test]
fn req_api_002_selectable_outputs_commit_from_identical_state() {
    let sources = vec![entry_alts(1, "test.alternatives", &[&[W], &[U]]).taps()];
    let pool = ManaPool::default();
    let mut start = Host::new(&pool, &any_purpose(), &sources);
    let one = mc(1, 0, 0, 0, 0, 0, 0, 0);
    let checked = |host: &Host| preview_auto_tap_on(host, P1, (SPELL, &one), usize::MAX);
    assert_eq!(
        shape(&checked(&start)),
        vec![vec![(0, 0)]],
        "legacy host only accepts index zero"
    );
    start.selectable = true;
    let before = start.state_hash();
    let previews = checked(&start);
    assert_eq!(shape(&previews), vec![vec![(0, 0)], vec![(0, 1)]]);
    assert_eq!(answer_of(&previews[0]), answer_of(&previews[1]));
    for (s, t) in previews.iter().zip([W, U]) {
        assert_eq!(wanted_spend(&pool, s), vec![ManaUnit::new(t, obj(1))]);
        assert_commits(&pool, &start, &one, s);
    }
    assert_eq!(start.state_hash(), before);
}

/// REQ-API-002, REQ-CAST-001 (CR-026). Skipping a high-ranked conflict must still find
/// later payments, with an identical prefix at every limit. Include pool-only payment.
#[test]
fn req_api_002_filtered_prefix_and_overfetch() {
    let sources = vec![
        entry(1, ABILITY_R, &[R]).taps(),
        entry(2, ABILITY_U, &[U]).taps(),
        entry(3, ABILITY_U, &[U]).taps(),
        entry(4, ABILITY_U, &[U]).taps(),
    ];
    let pool = ManaPool::default();
    let start = Host::new(&pool, &any_purpose(), &sources).taps_also(1, ABILITY_R, 2);
    let cost = mc(0, 0, 1, 0, 1, 0, 0, 0);
    let checked = |n| preview_auto_tap_on(&start, P1, (SPELL, &cost), n);
    let all = checked(MAX_SOLUTIONS);
    assert_eq!(
        shape(&all),
        vec![vec![(0, 0), (2, 0)], vec![(0, 0), (3, 0)]]
    );
    for n in 0..=MAX_SOLUTIONS + 1 {
        assert_eq!(checked(n), all[..n.min(2)]);
    }
    for s in all {
        assert_commits(&pool, &start, &cost, &s);
    }
    let rich = pool_of(&[ManaUnit::new(R, obj(9)), ManaUnit::new(U, obj(8))]);
    let start = Host::new(&rich, &any_purpose(), &[]);
    let first = preview_auto_tap_on(&start, P1, (SPELL, &cost), 1);
    assert!(first[0].activations.is_empty());
    assert_commits(&rich, &start, &cost, &first[0]);
}

/// REQ-API-002, REQ-CAST-001. Every checked answer must submit on an untouched clone,
/// including repeated keys and conflicting source declarations.
#[test]
fn req_api_002_property_checked_preview_is_submittable() {
    let mut successes = 0;
    for seed in SEEDS {
        let mut g = Rng::new(seed);
        for _ in 0..100 {
            let pool = g.pool();
            let sources = g.sources(8);
            let cost = g.cost();
            let mut start = Host::new(&pool, &g.purpose(), &sources);
            start.selectable = true;
            let checked = preview_auto_tap_on(&start, P1, (SPELL, &cost), MAX_SOLUTIONS);
            for s in &checked {
                assert_commits(&pool, &start, &cost, s);
                successes += 1;
            }
        }
    }
    assert!(successes > 20);
}
