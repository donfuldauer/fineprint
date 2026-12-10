// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Independent spec tests of combat damage assignment and dealing (REQ-TURN-002, REQ-NET-003;
// CR 120.6, 120.8, 506.4c, 509.1h, 510.1, 510.1a-e, 510.2, 510.4, 511.3, 702.2c, 702.4c,
// 702.4d, 702.7c, 702.19a-f, 702.22j, 702.22k, 734.1, 802.5). Written from the issue #69 brief
// only (black box). Synthetic creatures only (R5): plain ids, blockers 1-9, attackers 11-19,
// planeswalkers 50-59, battles 60-69; player 1 is the active player, players 2 (and 3) defend.
// The test host lists combatants and their facts directly and records every
// `deal_combat_damage` call. No .pzl scenario: the scenario host has no combat wiring.

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::hash::{Digest, leaf_digest};
use fineprint_base::ids::{ObjectId, PlayerId};

use super::*;
use crate::choice::{
    ChoiceContext, ChoicePayload, ChoiceResponse, ChoiceSession, ChoiceTarget, ChoiceType,
    Interrupt, PendingChoiceRequest, Status,
};
use crate::events::DamageTarget;
use crate::permanent::{AttackState as PermAttack, AttackTarget, CombatState, Permanents};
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

/// `DamageTarget::Player`.
fn dp(n: u64) -> DamageTarget {
    DamageTarget::Player(p(n))
}

/// `DamageTarget::Object`.
fn dob(n: u64) -> DamageTarget {
    DamageTarget::Object(o(n))
}

/// `ChoiceTarget::Player`.
fn cp(n: u64) -> ChoiceTarget {
    ChoiceTarget::Player(p(n))
}

/// `ChoiceTarget::Object`.
fn co(n: u64) -> ChoiceTarget {
    ChoiceTarget::Object(o(n))
}

fn cd(source: u64, target: DamageTarget, amount: u64) -> CombatDamage {
    CombatDamage {
        source: o(source),
        target,
        amount,
    }
}

fn set(ids: &[u64]) -> BTreeSet<ObjectId> {
    ids.iter().map(|&i| o(i)).collect()
}

/// A plain creature: no keywords, no marked damage.
fn cr(controller: u64, power: i64, toughness: i64) -> CombatantFacts {
    CombatantFacts {
        controller: p(controller),
        power,
        toughness,
        marked_damage: 0,
        first_strike: false,
        double_strike: false,
        deathtouch: false,
        trample: Trample::None,
    }
}

/// An attacker (player 1) with `power`, toughness 5.
fn atk(power: i64) -> CombatantFacts {
    cr(1, power, 5)
}

/// An attacker (player 1) with trample.
fn tr(power: i64) -> CombatantFacts {
    CombatantFacts {
        trample: Trample::Trample,
        ..atk(power)
    }
}

/// An attacker (player 1) with trample over planeswalkers.
fn tpw(power: i64) -> CombatantFacts {
    CombatantFacts {
        trample: Trample::OverPlaneswalkers,
        ..atk(power)
    }
}

/// With first strike.
fn fs(f: CombatantFacts) -> CombatantFacts {
    CombatantFacts {
        first_strike: true,
        ..f
    }
}

/// With double strike.
fn ds(f: CombatantFacts) -> CombatantFacts {
    CombatantFacts {
        double_strike: true,
        ..f
    }
}

/// With deathtouch.
fn dt(f: CombatantFacts) -> CombatantFacts {
    CombatantFacts {
        deathtouch: true,
        ..f
    }
}

/// A blocker (player 2) with power 0 (assigns nothing), `toughness` and `marked` damage.
fn wall(toughness: i64, marked: u64) -> CombatantFacts {
    CombatantFacts {
        marked_damage: marked,
        ..cr(2, 0, toughness)
    }
}

fn at_p2() -> Attacked {
    Attacked::Player(p(2))
}

/// Attacking planeswalker 50 (controlled by player 2).
fn pw50(loyalty: u64) -> Attacked {
    Attacked::Planeswalker {
        id: o(50),
        loyalty,
        controller: p(2),
    }
}

/// The test host: listed combatants and their facts; records every damage call.
#[derive(Clone, Debug)]
struct H {
    active: PlayerId,
    defenders: Vec<PlayerId>,
    /// The listing order of `attackers()` / `blockers()` (may be permuted or repeat ids).
    atks: Vec<ObjectId>,
    blks: Vec<ObjectId>,
    facts: BTreeMap<ObjectId, CombatantFacts>,
    attacked: BTreeMap<ObjectId, Attacked>,
    blocked: BTreeSet<ObjectId>,
    /// blocker -> the attackers it blocks.
    blocks: BTreeMap<ObjectId, BTreeSet<ObjectId>>,
    banding: BTreeMap<ObjectId, PlayerId>,
    band_blockers: BTreeSet<ObjectId>,
    calls: Vec<Vec<CombatDamage>>,
}

impl H {
    fn new() -> H {
        H {
            active: p(1),
            defenders: vec![p(2)],
            atks: Vec::new(),
            blks: Vec::new(),
            facts: BTreeMap::new(),
            attacked: BTreeMap::new(),
            blocked: BTreeSet::new(),
            blocks: BTreeMap::new(),
            banding: BTreeMap::new(),
            band_blockers: BTreeSet::new(),
            calls: Vec::new(),
        }
    }

    fn attacker(mut self, id: u64, f: CombatantFacts, at: Attacked) -> H {
        self.atks.push(o(id));
        self.facts.insert(o(id), f);
        self.attacked.insert(o(id), at);
        self
    }

    /// A blocker blocking `attackers` (which become blocked, CR 509.1h).
    fn blocker(mut self, id: u64, f: CombatantFacts, attackers: &[u64]) -> H {
        self.blks.push(o(id));
        self.facts.insert(o(id), f);
        self.blocks.insert(o(id), set(attackers));
        for &a in attackers {
            self.blocked.insert(o(a));
        }
        self
    }

    /// Marks `id` blocked with no blockers left (CR 509.1h).
    fn blocked_alone(mut self, id: u64) -> H {
        self.blocked.insert(o(id));
        self
    }

    fn set_facts(&mut self, id: u64, f: CombatantFacts) {
        self.facts.insert(o(id), f);
    }
}

impl DamageHost for H {
    fn active_player(&self) -> PlayerId {
        self.active
    }

    fn defending_players(&self) -> Vec<PlayerId> {
        self.defenders.clone()
    }

    fn attackers(&self) -> Vec<ObjectId> {
        self.atks.clone()
    }

    fn blockers(&self) -> Vec<ObjectId> {
        self.blks.clone()
    }

    fn facts(&self, creature: ObjectId) -> Option<CombatantFacts> {
        self.facts.get(&creature).copied()
    }

    fn attacked(&self, attacker: ObjectId) -> Attacked {
        self.attacked
            .get(&attacker)
            .copied()
            .unwrap_or(Attacked::Nothing)
    }

    fn is_blocked(&self, attacker: ObjectId) -> bool {
        self.blocked.contains(&attacker)
    }

    fn blockers_of(&self, attacker: ObjectId) -> BTreeSet<ObjectId> {
        self.blks
            .iter()
            .filter(|b| self.blocks.get(b).is_some_and(|s| s.contains(&attacker)))
            .copied()
            .collect()
    }

    fn blocking(&self, blocker: ObjectId) -> BTreeSet<ObjectId> {
        if !self.blks.contains(&blocker) {
            return BTreeSet::new();
        }
        self.blocks
            .get(&blocker)
            .map(|s| {
                s.iter()
                    .filter(|a| self.atks.contains(a))
                    .copied()
                    .collect()
            })
            .unwrap_or_default()
    }

    fn banding_chooser(&self, attacker: ObjectId) -> Option<PlayerId> {
        self.banding.get(&attacker).copied()
    }

    fn blocks_banding(&self, blocker: ObjectId) -> bool {
        self.band_blockers.contains(&blocker)
    }
}

impl DamageState for H {
    fn deal_combat_damage(&mut self, damage: &[CombatDamage]) {
        self.calls.push(damage.to_vec());
    }
}

impl Transactional for H {
    fn state_hash(&self) -> Digest {
        leaf_digest(format!("{self:?}").as_bytes())
    }

    fn priority_player(&self) -> Option<PlayerId> {
        Some(self.active)
    }

    fn carry_durable(restored: H, _before: &H, _after: &H) -> H {
        restored
    }
}

type Division = Vec<(ChoiceTarget, u64)>;

/// One driven damage step.
struct Run {
    requests: Vec<PendingChoiceRequest>,
    state: H,
    out: DamageOutcome,
}

/// Runs `combat_damage_step` in a `ChoiceSession`, answering every request with `answer`.
/// While a request is pending, the host must not have been called (CR 510.2: every player
/// assigns first, then all damage is dealt at once).
fn drive(
    h: &H,
    start: &DamageStart,
    step: DamageStep,
    mut answer: impl FnMut(&PendingChoiceRequest) -> Division,
) -> Run {
    let procedure = |s: &mut H, ctx: &mut ChoiceContext<'_>| {
        let mut txn = Transactions::new(s.clone());
        match combat_damage_step(&mut txn, ctx, start, step) {
            Ok(out) => {
                assert_eq!(txn.depth(), 0, "a checkpoint was left open");
                *s = txn.into_state().expect("closed");
                Ok(out)
            }
            Err(Interrupt::Pending(r)) => {
                assert_eq!(
                    txn.state().calls.len(),
                    s.calls.len(),
                    "damage dealt before every request was answered"
                );
                Err(Interrupt::Pending(r))
            }
            Err(e) => Err(e),
        }
    };
    let mut session = ChoiceSession::start(h.clone(), procedure).expect("start");
    let mut requests = Vec::new();
    for _ in 0..64 {
        if let Some(r) = session.pending().cloned() {
            let response = ChoiceResponse::SubmitDivision {
                assignments: answer(&r),
            };
            session
                .submit(r.request_id, response)
                .expect("answer accepted");
            requests.push(r);
            continue;
        }
        match session.status() {
            Status::Done { state, output } => {
                return Run {
                    requests,
                    state: state.clone(),
                    out: output.clone(),
                };
            }
            Status::Pending(r) => panic!("unreachable: {r:?}"),
        }
    }
    panic!("more than 64 requests");
}

/// A one-step board (no first or double strike).
fn run_only(h: &H, answer: impl FnMut(&PendingChoiceRequest) -> Division) -> Run {
    let start = begin_damage(h);
    assert!(!start.two_steps, "test board must have one step");
    drive(h, &start, DamageStep::Only, answer)
}

/// Fails on any request.
fn no_request(r: &PendingChoiceRequest) -> Division {
    panic!("unexpected request: {r:?}")
}

/// The DIVIDE_VALUE payload of a request.
fn division(r: &PendingChoiceRequest) -> (u64, Division) {
    assert_eq!(r.choice_type, ChoiceType::DivideValue);
    match &r.payload {
        ChoicePayload::DivideValue { total, recipients } => (*total, recipients.clone()),
        other => panic!("not DIVIDE_VALUE: {other:?}"),
    }
}

/// Every recipient its minimum; the remainder to the first recipient.
fn floors_first(r: &PendingChoiceRequest) -> Division {
    let (total, recipients) = division(r);
    let floors = recipients
        .iter()
        .fold(0u64, |acc, (_, m)| acc.saturating_add(*m));
    let mut out = recipients;
    if let Some(first) = out.first_mut() {
        first.1 = first.1.saturating_add(total.saturating_sub(floors));
    }
    out
}

/// Answers the requests with `answers` in order.
fn script(answers: Vec<Division>) -> impl FnMut(&PendingChoiceRequest) -> Division {
    let mut i = 0;
    move |r| {
        let a = answers
            .get(i)
            .unwrap_or_else(|| panic!("no scripted answer for request {r:?}"))
            .clone();
        i += 1;
        a
    }
}

fn submission(list: &[(ChoiceTarget, u64)]) -> ChoiceResponse {
    ChoiceResponse::SubmitDivision {
        assignments: list.to_vec(),
    }
}

/// Checks B8 on a finished one-step run: one call equal to `dealt`, sorted, no zero entries;
/// no call when nothing was dealt.
fn assert_dealt(run: &Run, expected: &[CombatDamage]) {
    assert_eq!(run.out.dealt, expected);
    assert!(run.out.dealt.windows(2).all(|w| w[0] < w[1]), "not sorted");
    assert!(run.out.dealt.iter().all(|d| d.amount > 0), "zero entry");
    if expected.is_empty() {
        assert!(
            run.state.calls.is_empty(),
            "host called with nothing to deal"
        );
    } else {
        assert_eq!(run.state.calls, vec![expected.to_vec()]);
    }
}

fn assignment(list: &[(u64, &[(DamageTarget, u64)])]) -> Assignment {
    list.iter().map(|(c, v)| (o(*c), v.to_vec())).collect()
}

// ---------------------------------------------------------------------------------------------
// 1. Step membership (CR 510.4, 702.4c, 702.4d, 702.7c)
// ---------------------------------------------------------------------------------------------

#[test]
fn req_turn_002_spec_single_step_510_4() {
    // REQ-TURN-002; CR 510.4: no first or double strike: one step, every combatant with facts.
    let h = H::new()
        .attacker(11, atk(2), at_p2())
        .attacker(12, atk(1), at_p2())
        .blocker(1, cr(2, 1, 1), &[12]);
    let start = begin_damage(&h);
    assert!(!start.two_steps);
    assert!(start.first_or_double_at_start.is_empty());
    assert_eq!(
        participants(&h, &start, DamageStep::Only),
        set(&[1, 11, 12])
    );
}

#[test]
fn req_turn_002_spec_two_steps_by_first_strike_510_4() {
    // REQ-TURN-002; CR 510.4, 702.7c: a first striker (attacker or blocker) makes two steps.
    let h = H::new()
        .attacker(11, fs(atk(2)), at_p2())
        .attacker(12, atk(1), at_p2())
        .blocker(1, cr(2, 1, 1), &[12]);
    let start = begin_damage(&h);
    assert!(start.two_steps);
    assert_eq!(start.first_or_double_at_start, set(&[11]));
    assert_eq!(participants(&h, &start, DamageStep::First), set(&[11]));
    assert_eq!(participants(&h, &start, DamageStep::Second), set(&[1, 12]));
    // A blocker alone with first strike also makes two steps.
    let h2 = H::new()
        .attacker(11, atk(2), at_p2())
        .blocker(1, fs(cr(2, 1, 1)), &[11]);
    let start2 = begin_damage(&h2);
    assert!(start2.two_steps);
    assert_eq!(start2.first_or_double_at_start, set(&[1]));
    assert_eq!(participants(&h2, &start2, DamageStep::First), set(&[1]));
    assert_eq!(participants(&h2, &start2, DamageStep::Second), set(&[11]));
}

#[test]
fn req_turn_002_spec_two_steps_by_double_strike_510_4() {
    // REQ-TURN-002; CR 510.4: double strike alone makes two steps; the double striker is in
    // both.
    let h = H::new()
        .attacker(11, ds(atk(2)), at_p2())
        .attacker(12, atk(1), at_p2());
    let start = begin_damage(&h);
    assert!(start.two_steps);
    assert_eq!(start.first_or_double_at_start, set(&[11]));
    assert_eq!(participants(&h, &start, DamageStep::First), set(&[11]));
    assert_eq!(participants(&h, &start, DamageStep::Second), set(&[11, 12]));
}

#[test]
fn req_turn_002_spec_second_step_membership_table_510_4() {
    // REQ-TURN-002; CR 510.4, 702.7c, 702.4c, 702.4d (brief B2 table). Damage dealt in step 1
    // is not a criterion.
    let h0 = H::new()
        .attacker(11, fs(atk(2)), at_p2()) // first strike; gains double strike after step 1
        .attacker(12, ds(atk(2)), at_p2()) // double strike; loses it during step 1
        .attacker(13, atk(2), at_p2()) // neither; gains first strike after step 1
        .attacker(14, fs(atk(0)), at_p2()) // first strike, deals nothing
        .attacker(15, atk(2), at_p2()) // neither; leaves combat between the steps
        .attacker(16, atk(2), at_p2()) // neither; gains double strike after step 1
        .blocker(1, cr(2, 1, 1), &[13]); // neither
    let start = begin_damage(&h0);
    assert!(start.two_steps);
    assert_eq!(start.first_or_double_at_start, set(&[11, 12, 14]));
    assert_eq!(
        participants(&h0, &start, DamageStep::First),
        set(&[11, 12, 14])
    );
    let mut h1 = h0.clone();
    h1.set_facts(11, ds(fs(atk(2)))); // CR 702.4d
    h1.set_facts(12, atk(2)); // CR 702.4c
    h1.set_facts(13, fs(atk(2))); // CR 702.7c
    h1.set_facts(16, ds(atk(2)));
    h1.atks.retain(|&a| a != o(15));
    assert_eq!(
        participants(&h1, &start, DamageStep::Second),
        set(&[1, 11, 13, 16])
    );
    // CR 510.4: a first striker without double strike never assigns in step 2, even if it
    // dealt nothing.
    assert_eq!(
        participants(&h0, &start, DamageStep::Second),
        set(&[1, 12, 13, 15, 16])
    );
}

#[test]
fn req_turn_002_spec_double_strike_gained_mid_combat_702_4d() {
    // REQ-TURN-002 (acceptance criterion "Double strike gained mid-combat"); CR 510.4, 702.4d:
    // a first striker that gains double strike after the first step deals damage in both.
    let h = H::new()
        .attacker(11, fs(atk(2)), at_p2())
        .attacker(12, atk(3), at_p2());
    let start = begin_damage(&h);
    assert!(start.two_steps);
    let first = drive(&h, &start, DamageStep::First, no_request);
    assert_dealt(&first, &[cd(11, dp(2), 2)]);
    // Control: without the gain, 11 does not deal damage in the second step (CR 510.4).
    let control = drive(&first.state, &start, DamageStep::Second, no_request);
    assert_eq!(control.out.dealt, vec![cd(12, dp(2), 3)]);
    let mut h1 = first.state;
    h1.set_facts(11, ds(fs(atk(2))));
    let second = drive(&h1, &start, DamageStep::Second, no_request);
    assert_eq!(second.out.dealt, vec![cd(11, dp(2), 2), cd(12, dp(2), 3)]);
    assert_eq!(
        second.state.calls,
        vec![vec![cd(11, dp(2), 2)], second.out.dealt.clone()]
    );
}

#[test]
fn req_turn_002_spec_double_strike_lost_during_first_step_702_4c() {
    // REQ-TURN-002; CR 702.4c: a double striker that loses double strike during the first
    // step does not deal damage in the second step.
    let h = H::new().attacker(11, ds(atk(2)), at_p2());
    let start = begin_damage(&h);
    let first = drive(&h, &start, DamageStep::First, no_request);
    assert_dealt(&first, &[cd(11, dp(2), 2)]);
    let mut h1 = first.state;
    h1.set_facts(11, atk(2));
    let second = drive(&h1, &start, DamageStep::Second, no_request);
    assert!(second.out.dealt.is_empty());
    assert_eq!(second.state.calls.len(), 1, "no second call");
}

// ---------------------------------------------------------------------------------------------
// 2. Unblocked and blocked basics (CR 510.1a-d, 120.8, 506.4c, 509.1h)
// ---------------------------------------------------------------------------------------------

#[test]
fn req_turn_002_spec_unblocked_targets_510_1b() {
    // REQ-TURN-002; CR 510.1b, 506.4c: all to what it attacks; nothing when attacking nothing.
    let h = H::new()
        .attacker(11, atk(2), at_p2())
        .attacker(12, atk(3), pw50(4))
        .attacker(13, atk(4), Attacked::Battle { id: o(60) })
        .attacker(14, atk(5), Attacked::Nothing)
        .attacker(
            15,
            atk(6),
            Attacked::RemovedPlaneswalker {
                defending_player: p(2),
            },
        );
    let run = run_only(&h, no_request);
    assert_dealt(
        &run,
        &[cd(11, dp(2), 2), cd(12, dob(50), 3), cd(13, dob(60), 4)],
    );
}

#[test]
fn req_turn_002_spec_power_zero_or_negative_510_1a() {
    // REQ-TURN-002; CR 510.1a, 120.8: power 0 or less assigns nothing; no host call and no
    // request, even with two blockers.
    let h = H::new()
        .attacker(11, atk(0), at_p2())
        .attacker(12, atk(-3), at_p2())
        .attacker(13, atk(0), at_p2())
        .blocker(1, wall(2, 0), &[13])
        .blocker(2, cr(2, -1, 2), &[13]);
    let run = run_only(&h, no_request);
    assert!(run.requests.is_empty());
    assert_dealt(&run, &[]);
}

#[test]
fn req_turn_002_spec_blocked_no_blockers_deals_nothing_509_1h() {
    // REQ-TURN-002; CR 509.1h, 510.1c: a blocked non-trampler with no blockers left deals no
    // damage, not even to the player.
    let h = H::new().attacker(11, atk(3), at_p2()).blocked_alone(11);
    let run = run_only(&h, no_request);
    assert_dealt(&run, &[]);
}

#[test]
fn req_turn_002_spec_one_blocker_no_request_510_1c() {
    // REQ-TURN-002; CR 510.1c, 510.1d: exactly one blocker / one blocked attacker: everything
    // to it, no request.
    let h = H::new()
        .attacker(11, atk(3), at_p2())
        .blocker(1, cr(2, 2, 4), &[11]);
    let run = run_only(&h, no_request);
    assert_dealt(&run, &[cd(1, dob(11), 2), cd(11, dob(1), 3)]);
}

#[test]
fn req_turn_002_req_net_003_many_blockers_free_division_510_1c() {
    // REQ-TURN-002, REQ-NET-003; CR 510.1c: two or more blockers: a DIVIDE_VALUE request by the
    // attacker's controller, all minimums 0; any split is legal, including all to one.
    let h = H::new()
        .attacker(11, atk(4), at_p2())
        .blocker(1, wall(1, 0), &[11])
        .blocker(2, wall(1, 0), &[11])
        .blocker(3, wall(1, 0), &[11]);
    let run = run_only(&h, script(vec![vec![(co(1), 0), (co(2), 4), (co(3), 0)]]));
    assert_eq!(run.requests.len(), 1);
    let r = &run.requests[0];
    assert_eq!(r.chooser, p(1));
    assert_eq!(division(r), (4, vec![(co(1), 0), (co(2), 0), (co(3), 0)]));
    for ok in [
        vec![(co(1), 4), (co(2), 0), (co(3), 0)],
        vec![(co(1), 1), (co(2), 1), (co(3), 2)],
        vec![(co(1), 0), (co(2), 0), (co(3), 4)],
    ] {
        assert_eq!(r.validate(&submission(&ok)), Ok(()), "{ok:?}");
    }
    assert_dealt(&run, &[cd(11, dob(2), 4)]);
}

#[test]
fn req_turn_002_req_net_003_blocker_blocking_two_510_1d() {
    // REQ-TURN-002, REQ-NET-003; CR 510.1d: a blocker blocking one attacker deals all to it; one
    // blocking two asks its controller to divide (minimums 0).
    let h = H::new()
        .attacker(11, atk(0), at_p2())
        .attacker(12, atk(0), at_p2())
        .attacker(13, atk(0), at_p2())
        .blocker(1, cr(2, 3, 3), &[11, 12])
        .blocker(2, cr(2, 2, 3), &[13]);
    let run = run_only(&h, script(vec![vec![(co(11), 1), (co(12), 2)]]));
    assert_eq!(run.requests.len(), 1);
    assert_eq!(run.requests[0].chooser, p(2));
    assert_eq!(
        division(&run.requests[0]),
        (3, vec![(co(11), 0), (co(12), 0)])
    );
    assert_dealt(
        &run,
        &[cd(1, dob(11), 1), cd(1, dob(12), 2), cd(2, dob(13), 2)],
    );
}

// ---------------------------------------------------------------------------------------------
// 3. Trample (CR 702.19a-f, 702.2c)
// ---------------------------------------------------------------------------------------------

#[test]
fn req_turn_002_req_net_003_trample_floor_marked_damage_702_19b() {
    // REQ-TURN-002, REQ-NET-003; CR 702.19b, 120.6: 5-power trampler vs a 3-toughness blocker
    // with 1 marked damage: floor 2; 2 to the blocker + 3 to the player is legal.
    let h = H::new()
        .attacker(11, tr(5), at_p2())
        .blocker(1, wall(3, 1), &[11]);
    let run = run_only(&h, script(vec![vec![(co(1), 2), (cp(2), 3)]]));
    let r = &run.requests[0];
    assert_eq!(r.chooser, p(1));
    assert_eq!(division(r), (5, vec![(co(1), 2), (cp(2), 0)]));
    assert_eq!(r.validate(&submission(&[(co(1), 5), (cp(2), 0)])), Ok(()));
    assert!(r.validate(&submission(&[(co(1), 1), (cp(2), 4)])).is_err());
    assert_dealt(&run, &[cd(11, dp(2), 3), cd(11, dob(1), 2)]);
    assert_eq!(
        check_assignment(&h, &assignment(&[(11, &[(dob(1), 2), (dp(2), 3)])])),
        Ok(())
    );
}

#[test]
fn req_turn_002_req_net_003_trample_floor_deathtouch_702_2c() {
    // REQ-TURN-002, REQ-NET-003; CR 702.2c, 702.19b: with deathtouch the floor is 1.
    let h = H::new()
        .attacker(11, dt(tr(5)), at_p2())
        .blocker(1, wall(3, 1), &[11]);
    let run = run_only(&h, script(vec![vec![(co(1), 1), (cp(2), 4)]]));
    assert_eq!(
        division(&run.requests[0]),
        (5, vec![(co(1), 1), (cp(2), 0)])
    );
    assert!(
        run.requests[0]
            .validate(&submission(&[(co(1), 0), (cp(2), 5)]))
            .is_err()
    );
    assert_dealt(&run, &[cd(11, dp(2), 4), cd(11, dob(1), 1)]);
}

#[test]
fn req_turn_002_req_net_003_trample_floors_multiple_blockers_and_deathtouch_702_19b() {
    // REQ-TURN-002, REQ-NET-003 (acceptance criterion "Trample floors with multiple blockers
    // and deathtouch"); CR 702.19b, 702.2c, 120.6: three blockers with mixed toughness and
    // marked damage, one already lethal (floor 0); recipients: blockers ascending, then the
    // player.
    let board = |f: CombatantFacts| {
        H::new()
            .attacker(11, f, at_p2())
            .blocker(3, wall(3, 3), &[11]) // already lethal
            .blocker(1, wall(2, 0), &[11])
            .blocker(2, wall(4, 1), &[11])
    };
    let run = run_only(&board(tr(7)), floors_first);
    assert_eq!(
        division(&run.requests[0]),
        (7, vec![(co(1), 2), (co(2), 3), (co(3), 0), (cp(2), 0)])
    );
    let h = board(dt(tr(7)));
    let run = run_only(
        &h,
        script(vec![vec![(co(1), 1), (co(2), 1), (co(3), 0), (cp(2), 5)]]),
    );
    let r = &run.requests[0];
    assert_eq!(
        division(r),
        (7, vec![(co(1), 1), (co(2), 1), (co(3), 0), (cp(2), 0)])
    );
    assert!(
        r.validate(&submission(&[
            (co(1), 1),
            (co(2), 0),
            (co(3), 0),
            (cp(2), 6)
        ]))
        .is_err()
    );
    assert_dealt(
        &run,
        &[cd(11, dp(2), 5), cd(11, dob(1), 1), cd(11, dob(2), 1)],
    );
    // CR 510.1e: the dealt assignment is legal as a whole.
    assert_eq!(
        check_assignment(
            &h,
            &assignment(&[(11, &[(dob(1), 1), (dob(2), 1), (dp(2), 5)])])
        ),
        Ok(())
    );
}

#[test]
fn req_turn_002_req_net_003_earlier_damage_lowers_floor_702_19b() {
    // REQ-TURN-002, REQ-NET-003; CR 702.19b (damage from other creatures assigned in the same
    // step), decision D6: an earlier attacker's damage on a shared blocker lowers a later
    // trampler's floor; check_assignment counts all creatures regardless of order.
    let h = H::new()
        .attacker(11, atk(2), at_p2())
        .attacker(12, tr(4), at_p2())
        .blocker(1, wall(3, 0), &[11, 12]);
    let run = run_only(&h, script(vec![vec![(co(1), 1), (cp(2), 3)]]));
    assert_eq!(run.requests.len(), 1);
    assert_eq!(
        division(&run.requests[0]),
        (4, vec![(co(1), 1), (cp(2), 0)])
    );
    assert_dealt(
        &run,
        &[cd(11, dob(1), 2), cd(12, dp(2), 3), cd(12, dob(1), 1)],
    );
    assert_eq!(
        check_assignment(
            &h,
            &assignment(&[(11, &[(dob(1), 2)]), (12, &[(dob(1), 1), (dp(2), 3)])])
        ),
        Ok(())
    );
    // Swapped ids: the trampler is assigned first, its request floor is 3 (earlier creatures
    // only), but check_assignment still accepts 1 + 3 because the later creature's 2 counts.
    let h2 = H::new()
        .attacker(11, tr(4), at_p2())
        .attacker(12, atk(2), at_p2())
        .blocker(1, wall(3, 0), &[11, 12]);
    let run2 = run_only(&h2, floors_first);
    assert_eq!(
        division(&run2.requests[0]),
        (4, vec![(co(1), 3), (cp(2), 0)])
    );
    assert_eq!(
        check_assignment(
            &h2,
            &assignment(&[(11, &[(dob(1), 1), (dp(2), 3)]), (12, &[(dob(1), 2)])])
        ),
        Ok(())
    );
}

#[test]
fn req_turn_002_req_net_003_power_below_floors_all_zero_and_redo_510_1e() {
    // REQ-TURN-002, REQ-NET-003; CR 702.19b, 510.1e, 734.1, decision D8: power below the sum of
    // floors: every minimum 0; damage to the player is rejected after the fact and redone.
    let h = H::new()
        .attacker(11, tr(2), at_p2())
        .blocker(1, wall(3, 0), &[11]);
    let run = run_only(
        &h,
        script(vec![
            vec![(co(1), 0), (cp(2), 2)],
            vec![(co(1), 2), (cp(2), 0)],
        ]),
    );
    assert_eq!(run.requests.len(), 2);
    for r in &run.requests {
        assert_eq!(division(r), (2, vec![(co(1), 0), (cp(2), 0)]));
        assert_eq!(r.chooser, p(1));
    }
    assert_ne!(run.requests[0].request_id, run.requests[1].request_id);
    assert_eq!(
        check_assignment(&h, &assignment(&[(11, &[(dp(2), 2)])])),
        Err(DamageIllegal::TrampleFloorNotMet(o(11)))
    );
    assert_dealt(&run, &[cd(11, dob(1), 2)]);
}

#[test]
fn req_turn_002_req_net_003_blocker_already_lethal_702_19b() {
    // REQ-TURN-002, REQ-NET-003; CR 702.19b, 120.6: marked damage already lethal: floor 0.
    let h = H::new()
        .attacker(11, tr(4), at_p2())
        .blocker(1, wall(3, 3), &[11]);
    let run = run_only(&h, script(vec![vec![(co(1), 0), (cp(2), 4)]]));
    assert_eq!(
        division(&run.requests[0]),
        (4, vec![(co(1), 0), (cp(2), 0)])
    );
    assert_dealt(&run, &[cd(11, dp(2), 4)]);
}

#[test]
fn req_turn_002_req_net_003_blocked_trampler_no_blockers_702_19d() {
    // REQ-TURN-002, REQ-NET-003; CR 702.19d, 509.1h: blocked, no blockers left: as though all
    // blockers were assigned lethal damage.
    let h = H::new().attacker(11, tr(3), at_p2()).blocked_alone(11);
    assert_dealt(&run_only(&h, no_request), &[cd(11, dp(2), 3)]);
    // Plain trample at a planeswalker: everything to it, nothing to its controller (702.19f).
    let h = H::new().attacker(11, tr(3), pw50(2)).blocked_alone(11);
    assert_dealt(&run_only(&h, no_request), &[cd(11, dob(50), 3)]);
    // Over planeswalkers (702.19c): planeswalker (minimum its loyalty), then its controller.
    let h = H::new().attacker(11, tpw(3), pw50(2)).blocked_alone(11);
    let run = run_only(&h, script(vec![vec![(co(50), 2), (cp(2), 1)]]));
    assert_eq!(run.requests.len(), 1);
    assert_eq!(run.requests[0].chooser, p(1));
    assert_eq!(
        division(&run.requests[0]),
        (3, vec![(co(50), 2), (cp(2), 0)])
    );
    assert!(
        run.requests[0]
            .validate(&submission(&[(co(50), 1), (cp(2), 2)]))
            .is_err()
    );
    assert_dealt(&run, &[cd(11, dp(2), 1), cd(11, dob(50), 2)]);
}

#[test]
fn req_turn_002_req_net_003_trample_over_planeswalkers_702_19c() {
    // REQ-TURN-002, REQ-NET-003; CR 702.19c: blocker floors, then the planeswalker's loyalty,
    // then its controller.
    let h = H::new()
        .attacker(11, tpw(6), pw50(3))
        .blocker(1, wall(2, 0), &[11]);
    let run = run_only(&h, script(vec![vec![(co(1), 2), (co(50), 3), (cp(2), 1)]]));
    let r = &run.requests[0];
    assert_eq!(division(r), (6, vec![(co(1), 2), (co(50), 3), (cp(2), 0)]));
    assert!(
        r.validate(&submission(&[(co(1), 2), (co(50), 2), (cp(2), 2)]))
            .is_err()
    );
    assert_dealt(
        &run,
        &[cd(11, dp(2), 1), cd(11, dob(1), 2), cd(11, dob(50), 3)],
    );
    // Damage assigned to the planeswalker by an earlier creature lowers its minimum.
    let h = H::new()
        .attacker(11, atk(2), pw50(3))
        .attacker(12, tpw(5), pw50(3))
        .blocker(1, wall(1, 0), &[12]);
    let run = run_only(&h, floors_first);
    assert_eq!(
        division(&run.requests[0]),
        (5, vec![(co(1), 1), (co(50), 1), (cp(2), 0)])
    );
}

#[test]
fn req_turn_002_req_net_003_plain_trample_on_planeswalker_702_19f() {
    // REQ-TURN-002, REQ-NET-003; CR 702.19f: plain trample at a planeswalker: its controller is
    // not a recipient.
    let h = H::new()
        .attacker(11, tr(5), pw50(3))
        .blocker(1, wall(2, 0), &[11]);
    let run = run_only(&h, script(vec![vec![(co(1), 2), (co(50), 3)]]));
    assert_eq!(
        division(&run.requests[0]),
        (5, vec![(co(1), 2), (co(50), 0)])
    );
    assert!(
        run.requests[0]
            .validate(&submission(&[(co(1), 2), (co(50), 2), (cp(2), 1)]))
            .is_err()
    );
    assert_dealt(&run, &[cd(11, dob(1), 2), cd(11, dob(50), 3)]);
    let bad = assignment(&[(11, &[(dob(1), 2), (dob(50), 2), (dp(2), 1)])]);
    assert_eq!(
        check_assignment(&h, &bad),
        Err(DamageIllegal::BadRecipientOrTotal(o(11)))
    );
}

#[test]
fn req_turn_002_req_net_003_removed_planeswalker_702_19e_f() {
    // REQ-TURN-002, REQ-NET-003; CR 702.19e vs 702.19f, 506.4c.
    let removed = Attacked::RemovedPlaneswalker {
        defending_player: p(2),
    };
    // 702.19e: over planeswalkers may assign the excess to the defending player.
    let h = H::new()
        .attacker(11, tpw(4), removed)
        .blocker(1, wall(2, 0), &[11]);
    let run = run_only(&h, script(vec![vec![(co(1), 2), (cp(2), 2)]]));
    assert_eq!(
        division(&run.requests[0]),
        (4, vec![(co(1), 2), (cp(2), 0)])
    );
    assert_dealt(&run, &[cd(11, dp(2), 2), cd(11, dob(1), 2)]);
    // 702.19e: no blockers left: all to the defending player.
    let h = H::new().attacker(11, tpw(4), removed).blocked_alone(11);
    assert_dealt(&run_only(&h, no_request), &[cd(11, dp(2), 4)]);
    // 702.19f: plain trample: only the blocker (a single recipient, no request).
    let h = H::new()
        .attacker(11, tr(4), removed)
        .blocker(1, wall(2, 0), &[11]);
    assert_dealt(&run_only(&h, no_request), &[cd(11, dob(1), 4)]);
    assert_eq!(
        check_assignment(&h, &assignment(&[(11, &[(dob(1), 2), (dp(2), 2)])])),
        Err(DamageIllegal::BadRecipientOrTotal(o(11)))
    );
    // 702.19f: plain trample, no blockers left: nothing.
    let h = H::new().attacker(11, tr(4), removed).blocked_alone(11);
    assert_dealt(&run_only(&h, no_request), &[]);
}

#[test]
fn req_turn_002_req_net_003_trample_at_battle_702_19b() {
    // REQ-TURN-002, REQ-NET-003; CR 702.19b, 510.1b: a battle is the attacked object: minimum
    // 0, no recipient beyond it.
    let h = H::new()
        .attacker(11, tr(5), Attacked::Battle { id: o(60) })
        .blocker(1, wall(2, 0), &[11]);
    let run = run_only(&h, script(vec![vec![(co(1), 2), (co(60), 3)]]));
    assert_eq!(
        division(&run.requests[0]),
        (5, vec![(co(1), 2), (co(60), 0)])
    );
    assert_dealt(&run, &[cd(11, dob(1), 2), cd(11, dob(60), 3)]);
}

#[test]
fn req_turn_002_spec_trample_on_blocker_no_effect_702_19a() {
    // REQ-TURN-002; CR 702.19a: a blocker's trample has no effect.
    let tb = CombatantFacts {
        trample: Trample::Trample,
        ..cr(2, 3, 3)
    };
    let h = H::new().attacker(11, atk(0), at_p2()).blocker(1, tb, &[11]);
    assert_dealt(&run_only(&h, no_request), &[cd(1, dob(11), 3)]);
    let h = H::new()
        .attacker(11, atk(0), at_p2())
        .attacker(12, atk(0), at_p2())
        .blocker(1, tb, &[11, 12]);
    let run = run_only(&h, script(vec![vec![(co(11), 3), (co(12), 0)]]));
    assert_eq!(
        division(&run.requests[0]),
        (3, vec![(co(11), 0), (co(12), 0)])
    );
    assert_dealt(&run, &[cd(1, dob(11), 3)]);
}

// ---------------------------------------------------------------------------------------------
// 4. REQ-NET-003 payload (SRS 15.3 DIVIDE_VALUE)
// ---------------------------------------------------------------------------------------------

#[test]
fn req_net_003_divide_value_payload_with_floors_702_19b() {
    // REQ-NET-003, REQ-TURN-002; CR 510.1c, 702.19b; SRS 15.3, 5.2: the pending DIVIDE_VALUE
    // request carries the lethal floor of each blocker; validate rejects a division below a
    // floor and accepts the legal ones.
    let h = H::new()
        .attacker(11, tr(6), at_p2())
        .blocker(1, wall(2, 0), &[11])
        .blocker(2, wall(3, 1), &[11]);
    let start = begin_damage(&h);
    let procedure = |s: &mut H, ctx: &mut ChoiceContext<'_>| {
        let mut txn = Transactions::new(s.clone());
        combat_damage_step(&mut txn, ctx, &start, DamageStep::Only)
    };
    let session = ChoiceSession::start(h.clone(), procedure).expect("start");
    let r = session.pending().expect("a request").clone();
    assert_eq!(r.choice_type, ChoiceType::DivideValue);
    assert_eq!(r.chooser, p(1));
    assert_eq!(
        r.payload,
        ChoicePayload::DivideValue {
            total: 6,
            recipients: vec![(co(1), 2), (co(2), 2), (cp(2), 0)],
        }
    );
    for ok in [
        vec![(co(1), 2), (co(2), 4), (cp(2), 0)],
        vec![(co(1), 3), (co(2), 3), (cp(2), 0)],
        vec![(co(1), 2), (co(2), 2), (cp(2), 2)],
    ] {
        assert_eq!(r.validate(&submission(&ok)), Ok(()), "{ok:?}");
    }
    for bad in [
        vec![(co(1), 1), (co(2), 2), (cp(2), 3)],
        vec![(co(1), 2), (co(2), 1), (cp(2), 3)],
        vec![(co(1), 0), (co(2), 0), (cp(2), 6)],
        vec![(co(1), 2), (co(2), 2), (cp(2), 1)],
    ] {
        assert!(r.validate(&submission(&bad)).is_err(), "{bad:?}");
    }
}

// ---------------------------------------------------------------------------------------------
// 5. Banding (CR 702.22j, 702.22k)
// ---------------------------------------------------------------------------------------------

#[test]
fn req_turn_002_req_net_003_banding_choosers_702_22j_k() {
    // REQ-TURN-002, REQ-NET-003; CR 702.22j, 702.22k, decisions D4, D5.
    let mut h = H::new()
        .attacker(11, tr(5), at_p2())
        .attacker(12, atk(0), at_p2())
        .blocker(1, wall(2, 0), &[11])
        .blocker(2, wall(2, 0), &[11])
        .blocker(3, cr(2, 2, 2), &[11, 12]);
    // Control: no banding.
    let plain = run_only(&h, floors_first);
    assert_eq!(plain.requests.len(), 2);
    assert_eq!(plain.requests[0].chooser, p(1));
    assert_eq!(plain.requests[1].chooser, p(2));
    // 702.22j: the defending player divides the attacker's damage among its blockers only,
    // even though it has trample (D5).
    h.banding.insert(o(11), p(2));
    // 702.22k: the active player divides blocker 3's damage.
    h.band_blockers.insert(o(3));
    let run = run_only(
        &h,
        script(vec![
            vec![(co(1), 5), (co(2), 0), (co(3), 0)],
            vec![(co(11), 0), (co(12), 2)],
        ]),
    );
    assert_eq!(run.requests.len(), 2);
    // D4: the order is unchanged: the attacker first, then the blocker.
    let (a, b) = (&run.requests[0], &run.requests[1]);
    assert_eq!(a.chooser, p(2));
    assert_eq!(division(a), (5, vec![(co(1), 0), (co(2), 0), (co(3), 0)]));
    assert_eq!(b.chooser, p(1));
    assert_eq!(division(b), (2, vec![(co(11), 0), (co(12), 0)]));
    assert!(a.request_id < b.request_id);
    assert_dealt(&run, &[cd(3, dob(12), 2), cd(11, dob(1), 5)]);
}

// ---------------------------------------------------------------------------------------------
// 6. Order (CR 510.1, 802.5)
// ---------------------------------------------------------------------------------------------

#[test]
fn req_turn_002_req_net_003_apnap_order_802_5() {
    // REQ-TURN-002, REQ-NET-003; CR 510.1, 802.5: attackers ascending, then blockers grouped by
    // controller in APNAP order (active player, then defending_players() order), ascending id
    // within a controller; the listing order of ids does not matter (B11).
    let mut h = H::new()
        .attacker(12, atk(2), at_p2())
        .attacker(11, atk(2), Attacked::Player(p(3)))
        .blocker(2, cr(2, 1, 5), &[11, 12])
        .blocker(5, cr(3, 1, 5), &[11, 12])
        .blocker(9, cr(1, 1, 5), &[11, 12])
        .blocker(1, cr(2, 1, 5), &[11, 12]);
    h.defenders = vec![p(3), p(2)];
    let run = run_only(&h, floors_first);
    let ids: Vec<u64> = run.requests.iter().map(|r| r.request_id.get()).collect();
    assert_eq!(ids, vec![0, 1, 2, 3, 4, 5]);
    let choosers: Vec<PlayerId> = run.requests.iter().map(|r| r.chooser).collect();
    assert_eq!(choosers, vec![p(1), p(1), p(1), p(3), p(2), p(2)]);
    let a_rec = vec![(co(1), 0), (co(2), 0), (co(5), 0), (co(9), 0)];
    let b_rec = vec![(co(11), 0), (co(12), 0)];
    let expected = [
        (2, a_rec.clone()),
        (2, a_rec),
        (1, b_rec.clone()),
        (1, b_rec.clone()),
        (1, b_rec.clone()),
        (1, b_rec),
    ];
    for (r, e) in run.requests.iter().zip(expected) {
        assert_eq!(division(r), e);
    }
    assert_dealt(
        &run,
        &[
            cd(1, dob(11), 1),
            cd(2, dob(11), 1),
            cd(5, dob(11), 1),
            cd(9, dob(11), 1),
            cd(11, dob(1), 2),
            cd(12, dob(1), 2),
        ],
    );
    // B11: the listing order does not matter.
    let mut h2 = h.clone();
    h2.atks.reverse();
    h2.blks.reverse();
    let run2 = run_only(&h2, floors_first);
    assert_eq!(run2.requests, run.requests);
    assert_eq!(run2.out, run.out);
}

#[test]
fn req_turn_002_spec_apnap_order_identifies_creatures_802_5() {
    // REQ-TURN-002; CR 510.1, 802.5: blocker requests told apart by their totals (distinct
    // powers): 9 (active player), 5 (player 3), then 1 and 2 (player 2).
    let mut h = H::new()
        .attacker(11, atk(0), at_p2())
        .attacker(12, atk(0), at_p2())
        .blocker(2, cr(2, 2, 5), &[11, 12])
        .blocker(5, cr(3, 5, 5), &[11, 12])
        .blocker(9, cr(1, 9, 5), &[11, 12])
        .blocker(1, cr(2, 1, 5), &[11, 12]);
    h.defenders = vec![p(3), p(2)];
    let run = run_only(&h, floors_first);
    let totals: Vec<u64> = run.requests.iter().map(|r| division(r).0).collect();
    assert_eq!(totals, vec![9, 5, 1, 2]);
    let choosers: Vec<PlayerId> = run.requests.iter().map(|r| r.chooser).collect();
    assert_eq!(choosers, vec![p(1), p(3), p(2), p(2)]);
    // Two attackers told apart by power: ascending id first.
    let h = H::new()
        .attacker(12, atk(3), at_p2())
        .attacker(11, atk(4), at_p2())
        .blocker(1, wall(9, 0), &[11, 12])
        .blocker(2, wall(9, 0), &[11, 12]);
    let run = run_only(&h, floors_first);
    let totals: Vec<u64> = run.requests.iter().map(|r| division(r).0).collect();
    assert_eq!(totals, vec![4, 3]);
}

// ---------------------------------------------------------------------------------------------
// 7. Validation and redo (CR 510.1e, 734.1)
// ---------------------------------------------------------------------------------------------

#[test]
fn req_turn_002_req_net_003_redo_two_tramplers_510_1e() {
    // REQ-TURN-002, REQ-NET-003; CR 510.1e, 734.1, 702.19b: two tramplers share blocker 1;
    // the later answer leaves 11's damage to the player without lethal on 1: the whole
    // assignment is discarded and asked again from the first creature with fresh ids.
    let h = H::new()
        .attacker(11, tr(2), at_p2())
        .attacker(12, tr(3), at_p2())
        .blocker(1, wall(3, 0), &[11, 12])
        .blocker(2, wall(1, 0), &[12]);
    let first_try = assignment(&[(11, &[(dp(2), 2)]), (12, &[(dob(2), 3)])]);
    assert_eq!(
        check_assignment(&h, &first_try),
        Err(DamageIllegal::TrampleFloorNotMet(o(11)))
    );
    let run = run_only(
        &h,
        script(vec![
            vec![(co(1), 0), (cp(2), 2)],
            vec![(co(1), 0), (co(2), 3), (cp(2), 0)],
            vec![(co(1), 0), (cp(2), 2)],
            vec![(co(1), 3), (co(2), 0), (cp(2), 0)],
        ]),
    );
    assert_eq!(run.requests.len(), 4);
    let ids: Vec<u64> = run.requests.iter().map(|r| r.request_id.get()).collect();
    assert_eq!(ids, vec![0, 1, 2, 3], "fresh request ids");
    assert_eq!(
        division(&run.requests[0]),
        (2, vec![(co(1), 0), (cp(2), 0)])
    );
    assert_eq!(
        division(&run.requests[1]),
        (3, vec![(co(1), 0), (co(2), 0), (cp(2), 0)])
    );
    assert_eq!(run.requests[2].payload, run.requests[0].payload);
    assert_eq!(run.requests[3].payload, run.requests[1].payload);
    assert!(run.requests.iter().all(|r| r.chooser == p(1)));
    // Nothing of the discarded assignment is dealt; one call.
    assert_dealt(&run, &[cd(11, dp(2), 2), cd(12, dob(1), 3)]);
}

#[test]
fn req_turn_002_spec_check_assignment_cases_510_1e() {
    // REQ-TURN-002; CR 510.1e, 510.1b-d, 702.19b.
    let h = H::new()
        .attacker(11, tr(5), at_p2())
        .attacker(12, atk(2), at_p2())
        .attacker(13, atk(1), at_p2())
        .blocker(1, wall(3, 0), &[11])
        .blocker(2, wall(3, 0), &[12])
        .blocker(3, cr(2, 2, 3), &[13]);
    let good: &[(u64, &[(DamageTarget, u64)])] = &[
        (3, &[(dob(13), 2)]),
        (11, &[(dob(1), 3), (dp(2), 2)]),
        (12, &[(dob(2), 2)]),
        (13, &[(dob(3), 1)]),
    ];
    assert_eq!(check_assignment(&h, &assignment(good)), Ok(()));
    let with = |c: u64, v: &[(DamageTarget, u64)]| {
        let mut a = assignment(good);
        a.insert(o(c), v.to_vec());
        a
    };
    // Trample floor not met.
    assert_eq!(
        check_assignment(&h, &with(11, &[(dob(1), 2), (dp(2), 3)])),
        Err(DamageIllegal::TrampleFloorNotMet(o(11)))
    );
    // Total mismatch.
    assert_eq!(
        check_assignment(&h, &with(11, &[(dob(1), 3), (dp(2), 1)])),
        Err(DamageIllegal::BadRecipientOrTotal(o(11)))
    );
    assert_eq!(
        check_assignment(&h, &with(12, &[(dob(2), 3)])),
        Err(DamageIllegal::BadRecipientOrTotal(o(12)))
    );
    // Unknown recipient.
    assert_eq!(
        check_assignment(&h, &with(11, &[(dob(1), 3), (dob(99), 2)])),
        Err(DamageIllegal::BadRecipientOrTotal(o(11)))
    );
    // A blocked non-trampler may not damage the player.
    assert_eq!(
        check_assignment(&h, &with(12, &[(dp(2), 2)])),
        Err(DamageIllegal::BadRecipientOrTotal(o(12)))
    );
    // Not its blocker: a creature that blocks something else.
    assert_eq!(
        check_assignment(&h, &with(12, &[(dob(1), 2)])),
        Err(DamageIllegal::BadRecipientOrTotal(o(12)))
    );
    // A blocker may only damage the attacker it blocks.
    assert_eq!(
        check_assignment(&h, &with(3, &[(dob(12), 2)])),
        Err(DamageIllegal::BadRecipientOrTotal(o(3)))
    );
    // An unblocked attacker may not damage another player.
    let h2 = H::new().attacker(11, atk(2), at_p2());
    assert_eq!(
        check_assignment(&h2, &assignment(&[(11, &[(dp(3), 2)])])),
        Err(DamageIllegal::BadRecipientOrTotal(o(11)))
    );
    assert_eq!(
        check_assignment(&h2, &assignment(&[(11, &[(dp(2), 2)])])),
        Ok(())
    );
    // The lowest creature id is reported first.
    let mut two = with(12, &[(dp(2), 2)]);
    two.insert(o(13), vec![(dp(2), 1)]);
    assert_eq!(
        check_assignment(&h, &two),
        Err(DamageIllegal::BadRecipientOrTotal(o(12)))
    );
    let mut three = with(11, &[(dob(1), 2), (dp(2), 3)]);
    three.insert(o(3), vec![(dob(11), 2)]);
    assert_eq!(
        check_assignment(&h, &three),
        Err(DamageIllegal::BadRecipientOrTotal(o(3)))
    );
}

#[test]
fn req_turn_002_spec_check_assignment_other_deathtouch_by_amount_702_2c() {
    // REQ-TURN-002; CR 702.2c, 702.19b, decision D10: another creature's deathtouch damage
    // counts by amount only toward a trampler's floor.
    let h = H::new()
        .attacker(11, dt(atk(1)), at_p2())
        .attacker(12, tr(4), at_p2())
        .blocker(1, wall(3, 0), &[11, 12]);
    let bad = assignment(&[(11, &[(dob(1), 1)]), (12, &[(dob(1), 1), (dp(2), 3)])]);
    assert_eq!(
        check_assignment(&h, &bad),
        Err(DamageIllegal::TrampleFloorNotMet(o(12)))
    );
    let ok = assignment(&[(11, &[(dob(1), 1)]), (12, &[(dob(1), 2), (dp(2), 2)])]);
    assert_eq!(check_assignment(&h, &ok), Ok(()));
}

// ---------------------------------------------------------------------------------------------
// 8. Dealing (CR 510.2, 120.8)
// ---------------------------------------------------------------------------------------------

#[test]
fn req_turn_002_spec_one_call_sorted_510_2() {
    // REQ-TURN-002; CR 510.2, 120.8: one host call with every non-zero damage, sorted by
    // (source, target); two sources to one recipient are two entries.
    let h = H::new()
        .attacker(13, atk(1), at_p2())
        .attacker(12, atk(2), at_p2())
        .attacker(11, atk(3), at_p2())
        .blocker(1, cr(2, 4, 9), &[13]);
    let run = run_only(&h, no_request);
    assert_dealt(
        &run,
        &[
            cd(1, dob(13), 4),
            cd(11, dp(2), 3),
            cd(12, dp(2), 2),
            cd(13, dob(1), 1),
        ],
    );
}

#[test]
fn req_turn_002_spec_no_facts_skipped_510_1() {
    // REQ-TURN-002; CR 510.1: a combatant without facts (not on the battlefield) is skipped
    // as a source and is never a recipient.
    let mut h = H::new()
        .attacker(11, atk(3), at_p2())
        .attacker(12, atk(4), at_p2())
        .blocker(1, wall(5, 0), &[11])
        .blocker(2, cr(2, 3, 5), &[11]);
    h.facts.remove(&o(12));
    h.facts.remove(&o(2));
    let start = begin_damage(&h);
    assert_eq!(participants(&h, &start, DamageStep::Only), set(&[1, 11]));
    let run = run_only(&h, |r| {
        let (_, recipients) = division(r);
        assert!(
            recipients.iter().all(|(t, _)| *t != co(2)),
            "a creature without facts is a recipient: {r:?}"
        );
        floors_first(r)
    });
    assert_dealt(&run, &[cd(11, dob(1), 3)]);
}

#[test]
fn req_turn_002_spec_empty_step_no_call_120_8() {
    // REQ-TURN-002; CR 120.8: nothing to deal: no host call, empty outcome.
    let run = run_only(&H::new(), no_request);
    assert_dealt(&run, &[]);
    let run = run_only(&H::new().attacker(11, atk(0), at_p2()), no_request);
    assert_dealt(&run, &[]);
}

// ---------------------------------------------------------------------------------------------
// 9. A battle that stops being attacked (CR 506.4c)
// ---------------------------------------------------------------------------------------------

#[test]
fn req_turn_002_spec_attacking_nothing_506_4c() {
    // REQ-TURN-002; CR 506.4c, 510.1b, 510.1c: an unblocked attacker attacking nothing deals no
    // damage; a blocked trampler attacking nothing assigns only to its blockers.
    let h = H::new()
        .attacker(11, atk(3), Attacked::Nothing)
        .attacker(12, tr(3), Attacked::Nothing)
        .blocker(1, wall(1, 0), &[12]);
    assert_dealt(&run_only(&h, no_request), &[cd(12, dob(1), 3)]);
    let h = H::new()
        .attacker(12, tr(3), Attacked::Nothing)
        .blocker(1, wall(1, 0), &[12])
        .blocker(2, wall(1, 0), &[12]);
    let run = run_only(&h, script(vec![vec![(co(1), 1), (co(2), 2)]]));
    let (total, recipients) = division(&run.requests[0]);
    assert_eq!(total, 3);
    let targets: Vec<ChoiceTarget> = recipients.iter().map(|(t, _)| *t).collect();
    assert_eq!(targets, vec![co(1), co(2)]);
    assert_dealt(&run, &[cd(12, dob(1), 1), cd(12, dob(2), 2)]);
    assert_eq!(
        check_assignment(&h, &assignment(&[(12, &[(dob(1), 1), (dp(2), 2)])])),
        Err(DamageIllegal::BadRecipientOrTotal(o(12)))
    );
}

// ---------------------------------------------------------------------------------------------
// 10. end_combat (CR 511.3)
// ---------------------------------------------------------------------------------------------

#[test]
fn req_turn_002_spec_end_combat_clears_511_3() {
    // REQ-TURN-002; CR 511.3: after the end of combat step no permanent is attacking,
    // blocking, blocked or removed from combat.
    let mut perms = Permanents::new();
    for id in [1, 2, 3, 11, 12, 50, 70] {
        perms.enter(o(id), p(1), 1).expect("enter");
    }
    perms
        .set_attack(
            o(11),
            PermAttack::Attacking(Some(AttackTarget::Player(p(2)))),
        )
        .expect("attack");
    perms
        .set_attack(
            o(12),
            PermAttack::Attacking(Some(AttackTarget::Permanent(o(50)))),
        )
        .expect("attack");
    perms.set_blocking(o(1), &[o(11)]).expect("block");
    perms.set_blocking(o(2), &[o(11), o(12)]).expect("block");
    perms.set_blocked(o(11), true).expect("blocked");
    perms.set_blocked(o(12), true).expect("blocked");
    perms.remove_from_combat(o(3)).expect("removed");
    perms.remove_from_combat(o(50)).expect("removed");
    end_combat(&mut perms);
    for id in [1, 2, 3, 11, 12, 50, 70] {
        assert_eq!(
            perms.get(o(id)).expect("held").combat(),
            &CombatState::default(),
            "{id}"
        );
    }
}

// ---------------------------------------------------------------------------------------------
// 11. lethal_floor, robustness and determinism (R12, R3)
// ---------------------------------------------------------------------------------------------

#[test]
fn req_turn_002_spec_lethal_floor_cases_702_19b() {
    // REQ-TURN-002; CR 702.19b, 702.2c, 120.6.
    assert_eq!(lethal_floor(3, 1, 0, false), 2);
    assert_eq!(lethal_floor(3, 1, 0, true), 1);
    assert_eq!(lethal_floor(3, 0, 2, false), 1);
    assert_eq!(lethal_floor(3, 3, 0, false), 0);
    assert_eq!(lethal_floor(3, 3, 0, true), 0);
    assert_eq!(lethal_floor(3, 1, 2, true), 0);
    assert_eq!(lethal_floor(3, 2, 2, false), 0);
    assert_eq!(lethal_floor(0, 0, 0, false), 0);
    assert_eq!(lethal_floor(0, 0, 0, true), 0);
    assert_eq!(lethal_floor(-5, 0, 0, true), 0);
    assert_eq!(lethal_floor(i64::MIN, 0, 0, false), 0);
    assert_eq!(lethal_floor(i64::MAX, 0, 0, false), i64::MAX.unsigned_abs());
    assert_eq!(lethal_floor(i64::MAX, 0, 0, true), 1);
    assert_eq!(lethal_floor(i64::MAX, u64::MAX, 0, false), 0);
    assert_eq!(lethal_floor(i64::MAX, u64::MAX, u64::MAX, false), 0);
    assert_eq!(lethal_floor(5, 1, u64::MAX, false), 0);
}

#[test]
fn req_turn_002_spec_robustness_no_panic_r12() {
    // REQ-TURN-002; CR 510.1a, 510.4, R12: extreme and malformed host data never panics.
    let huge = CombatantFacts {
        marked_damage: u64::MAX,
        ..cr(2, i64::MAX, i64::MAX)
    };
    let mut no_facts = H::new()
        .attacker(11, tr(4), at_p2())
        .blocker(1, wall(2, 0), &[11])
        .blocker(2, cr(2, 3, 2), &[11, 12]);
    no_facts.facts.remove(&o(11));
    let boards = vec![
        H::new().attacker(11, atk(i64::MAX), at_p2()),
        H::new().attacker(11, atk(i64::MIN), at_p2()),
        H::new()
            .attacker(11, tr(i64::MAX), at_p2())
            .blocker(1, huge, &[11])
            .blocker(2, cr(2, i64::MIN, i64::MIN), &[11]),
        H::new()
            .attacker(11, tpw(i64::MAX), pw50(u64::MAX))
            .blocker(1, wall(i64::MAX, 0), &[11]),
        H::new().attacker(11, tpw(5), pw50(0)).blocked_alone(11),
        H::new()
            .attacker(11, tpw(5), pw50(0))
            .blocker(1, wall(-3, 0), &[11]),
        H::new()
            .attacker(11, tr(4), at_p2())
            .attacker(11, tr(4), at_p2())
            .blocker(1, wall(2, 0), &[11])
            .blocker(1, wall(2, 0), &[11]),
        no_facts,
        H::new().attacker(11, ds(fs(atk(i64::MAX))), pw50(u64::MAX)),
    ];
    for h in boards {
        let start = begin_damage(&h);
        let steps: &[DamageStep] = if start.two_steps {
            &[DamageStep::First, DamageStep::Second]
        } else {
            &[DamageStep::Only]
        };
        let mut state = h.clone();
        for &step in steps {
            let _ = participants(&state, &start, step);
            let run = drive(&state, &start, step, floors_first);
            assert!(run.out.dealt.iter().all(|d| d.amount > 0));
            state = run.state;
        }
        let a: Assignment = [(o(11), vec![(dp(2), u64::MAX), (dob(1), u64::MAX)])]
            .into_iter()
            .collect();
        let _ = check_assignment(&h, &a);
    }
}

// ---------------------------------------------------------------------------------------------
// 12. Property tests (hand-rolled deterministic generator, brute force)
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

    /// Uniform in `lo..=hi` (small ranges).
    fn range(&mut self, lo: i64, hi: i64) -> i64 {
        let span = (hi - lo + 1).unsigned_abs();
        lo + i64::try_from(self.below(span)).expect("small")
    }

    fn shuffle<T>(&mut self, v: &mut [T]) {
        for i in (1..v.len()).rev() {
            let j =
                usize::try_from(self.below(u64::try_from(i + 1).expect("small"))).expect("small");
            v.swap(i, j);
        }
    }
}

/// A random board: 1-3 attackers (11-13) at player 2, 0-3 blockers (1-3) of player 2, each
/// blocking one or two attackers; random power, toughness, marked damage, deathtouch, trample.
fn random_board(rng: &mut Rng) -> H {
    let n_atk = 1 + rng.below(3);
    let n_blk = rng.below(4);
    let mut h = H::new();
    for i in 0..n_atk {
        let f = CombatantFacts {
            deathtouch: rng.below(4) == 0,
            trample: if rng.coin() {
                Trample::Trample
            } else {
                Trample::None
            },
            ..cr(1, rng.range(-1, 4), rng.range(1, 4))
        };
        h = h.attacker(11 + i, f, at_p2());
    }
    let atk_ids: Vec<u64> = (11..11 + n_atk).collect();
    for b in 0..n_blk {
        let mut blocks: Vec<u64> = atk_ids.iter().copied().filter(|_| rng.coin()).collect();
        if blocks.is_empty() {
            blocks.push(atk_ids[usize::try_from(rng.below(n_atk)).expect("small")]);
        }
        blocks.truncate(2);
        let f = CombatantFacts {
            marked_damage: rng.below(4),
            deathtouch: rng.below(4) == 0,
            ..cr(2, rng.range(-1, 3), rng.range(-1, 4))
        };
        h = h.blocker(1 + b, f, &blocks);
    }
    for &a in &atk_ids {
        if h.blockers_of(o(a)).is_empty() && rng.below(5) == 0 {
            h = h.blocked_alone(a);
        }
    }
    h
}

/// The oracle floor (CR 702.19b, 702.2c, 120.6), written independently.
fn oracle_floor(toughness: i64, marked: u64, other: u64, deathtouch: bool) -> u64 {
    if toughness <= 0 {
        return 0;
    }
    let t = toughness.unsigned_abs();
    let have = marked.saturating_add(other);
    if have >= t {
        0
    } else if deathtouch {
        1
    } else {
        t - have
    }
}

/// The recipients creature `c` may assign to (CR 510.1b-d, 702.19b, 702.19d), for a creature
/// with power > 0. Property boards attack player 2 only.
fn allowed(h: &H, c: ObjectId) -> Vec<DamageTarget> {
    let f = h.facts[&c];
    if h.atks.contains(&c) {
        if !h.is_blocked(c) {
            return vec![dp(2)];
        }
        let mut v: Vec<DamageTarget> = h
            .blockers_of(c)
            .into_iter()
            .map(DamageTarget::Object)
            .collect();
        if f.trample != Trample::None {
            v.push(dp(2));
        }
        v
    } else {
        h.blocking(c)
            .into_iter()
            .map(DamageTarget::Object)
            .collect()
    }
}

/// The creatures of a property board in ascending id.
fn creatures(h: &H) -> Vec<ObjectId> {
    let mut v: Vec<ObjectId> = h.atks.iter().chain(&h.blks).copied().collect();
    v.sort();
    v.dedup();
    v
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Verdict {
    Ok,
    Bad,
    Floor,
    Either,
}

/// Brute-force verdict per creature of a whole assignment (CR 510.1e, 702.19b, D10).
fn oracle(h: &H, a: &Assignment) -> Vec<(ObjectId, Verdict)> {
    let mut to_obj: BTreeMap<(ObjectId, ObjectId), u64> = BTreeMap::new();
    for (&src, v) in a {
        for (t, amt) in v {
            if let DamageTarget::Object(x) = t {
                *to_obj.entry((src, *x)).or_default() += amt;
            }
        }
    }
    let mut out = Vec::new();
    for c in creatures(h) {
        let f = h.facts[&c];
        let given = a.get(&c).cloned().unwrap_or_default();
        let power = u64::try_from(f.power).unwrap_or(0);
        let ok_rec = allowed(h, c);
        let bad = if power == 0 || ok_rec.is_empty() {
            !given.is_empty()
        } else {
            given.iter().any(|(t, _)| !ok_rec.contains(t))
                || given.iter().map(|(_, n)| *n).sum::<u64>() != power
        };
        let to_player: u64 = given
            .iter()
            .filter(|(t, _)| *t == dp(2))
            .map(|(_, n)| *n)
            .sum();
        let floor = h.atks.contains(&c)
            && f.trample != Trample::None
            && to_player > 0
            && h.blockers_of(c).into_iter().any(|b| {
                let bf = h.facts[&b];
                let mine = to_obj.get(&(c, b)).copied().unwrap_or(0);
                let others: u64 = to_obj
                    .iter()
                    .filter(|((s, x), _)| *x == b && *s != c)
                    .map(|(_, n)| *n)
                    .sum();
                mine < oracle_floor(bf.toughness, bf.marked_damage, others, f.deathtouch)
            });
        let v = match (bad, floor) {
            (false, false) => Verdict::Ok,
            (true, false) => Verdict::Bad,
            (false, true) => Verdict::Floor,
            (true, true) => Verdict::Either,
        };
        out.push((c, v));
    }
    out
}

/// Every split of `total` among `n` slots.
fn splits(total: u64, n: usize) -> Vec<Vec<u64>> {
    if n == 0 {
        return if total == 0 {
            vec![Vec::new()]
        } else {
            Vec::new()
        };
    }
    if n == 1 {
        return vec![vec![total]];
    }
    let mut out = Vec::new();
    for first in 0..=total {
        for mut rest in splits(total - first, n - 1) {
            rest.insert(0, first);
            out.push(rest);
        }
    }
    out
}

type Entry = Option<Vec<(DamageTarget, u64)>>;

/// Candidate entries for creature `c`: every split of its power among its allowed recipients
/// plus player 2 (so some are illegal) and one over-total entry; `None` = no entry.
fn candidates(h: &H, c: ObjectId) -> Vec<Entry> {
    let f = h.facts[&c];
    let power = u64::try_from(f.power).unwrap_or(0);
    if power == 0 {
        return vec![None];
    }
    let ok_rec = allowed(h, c);
    let mut targets = ok_rec.clone();
    if h.atks.contains(&c) && !targets.contains(&dp(2)) {
        targets.push(dp(2));
    }
    let mut out = Vec::new();
    if ok_rec.is_empty() {
        out.push(None);
    }
    for s in splits(power, targets.len()) {
        let v: Vec<(DamageTarget, u64)> = targets
            .iter()
            .zip(s)
            .filter(|(_, n)| *n > 0)
            .map(|(t, n)| (*t, n))
            .collect();
        out.push(Some(v));
    }
    out.push(Some(vec![(targets[0], power + 1)]));
    out
}

#[test]
fn req_turn_002_property_check_assignment_matches_brute_force_510_1e() {
    // REQ-TURN-002; CR 510.1e, 510.1a-d, 702.19b, 702.2c: (a) every division legal by the
    // brute-force definition passes check_assignment and sums to power; (b) every division
    // check_assignment accepts is legal by brute force; the lowest illegal creature is named.
    let mut rng = Rng(0x0D15_EA5E_1234_5678);
    let mut tested_boards = 0u32;
    let mut accepted = 0u64;
    let mut rejected = 0u64;
    for _ in 0..400 {
        let h = random_board(&mut rng);
        let cs = creatures(&h);
        let options: Vec<Vec<Entry>> = cs.iter().map(|&c| candidates(&h, c)).collect();
        let product: usize = options.iter().map(Vec::len).product();
        if product > 3000 {
            continue;
        }
        tested_boards += 1;
        let mut idx = vec![0usize; cs.len()];
        loop {
            let a: Assignment = cs
                .iter()
                .enumerate()
                .filter_map(|(k, &c)| options[k][idx[k]].clone().map(|v| (c, v)))
                .collect();
            let verdicts = oracle(&h, &a);
            let first_bad = verdicts.iter().find(|(_, v)| *v != Verdict::Ok);
            let got = check_assignment(&h, &a);
            match first_bad {
                None => {
                    assert_eq!(got, Ok(()), "legal by brute force: {a:?} on {h:?}");
                    for (&c, v) in &a {
                        let power = u64::try_from(h.facts[&c].power).unwrap_or(0);
                        assert_eq!(v.iter().map(|(_, n)| *n).sum::<u64>(), power);
                    }
                    accepted += 1;
                }
                Some(&(c, verdict)) => {
                    let named = match (&got, verdict) {
                        (Err(DamageIllegal::BadRecipientOrTotal(x)), Verdict::Bad)
                        | (Err(DamageIllegal::TrampleFloorNotMet(x)), Verdict::Floor)
                        | (
                            Err(
                                DamageIllegal::BadRecipientOrTotal(x)
                                | DamageIllegal::TrampleFloorNotMet(x),
                            ),
                            Verdict::Either,
                        ) => *x == c,
                        _ => false,
                    };
                    assert!(
                        named,
                        "expected {verdict:?} on {c:?}, got {got:?}: {a:?} on {h:?}"
                    );
                    rejected += 1;
                }
            }
            // The next combination (odometer).
            let mut k = 0;
            while k < idx.len() {
                idx[k] += 1;
                if idx[k] < options[k].len() {
                    break;
                }
                idx[k] = 0;
                k += 1;
            }
            if k == idx.len() {
                break;
            }
        }
    }
    assert!(tested_boards >= 100, "only {tested_boards} boards tested");
    assert!(accepted > 200 && rejected > 200, "{accepted} / {rejected}");
}

#[test]
fn req_turn_002_property_lethal_floor_monotone_702_19b() {
    // REQ-TURN-002; CR 702.19b, 702.2c, 120.6: (c) lethal_floor equals the independent oracle,
    // is non-increasing in marked and other damage, is 0 or at least 1, and with deathtouch is
    // at most 1.
    for t in -2..=7i64 {
        for deathtouch in [false, true] {
            for m in 0..=8u64 {
                for x in 0..=8u64 {
                    let v = lethal_floor(t, m, x, deathtouch);
                    assert_eq!(v, oracle_floor(t, m, x, deathtouch), "({t},{m},{x})");
                    assert!(lethal_floor(t, m + 1, x, deathtouch) <= v);
                    assert!(lethal_floor(t, m, x + 1, deathtouch) <= v);
                    if deathtouch {
                        assert!(v <= 1);
                    }
                    if t > 0 && m + x < t.unsigned_abs() {
                        assert!(v >= 1);
                    } else {
                        assert_eq!(v, 0);
                    }
                }
            }
        }
    }
}

#[test]
fn req_turn_002_req_net_003_property_driven_step_legal_and_deterministic_510_2() {
    // REQ-TURN-002, REQ-NET-003; CR 510.1e, 510.2, 802.5, R3: (d) with the floors-then-first
    // answerer, `dealt` passes check_assignment, sums per source to power, and is identical
    // across runs and under any permutation of the host's listing order.
    let mut rng = Rng(0xC0FF_EE00_DEAD_BEEF);
    for _ in 0..300 {
        let h = random_board(&mut rng);
        let run = run_only(&h, floors_first);
        assert_eq!(
            run.state.calls.len(),
            usize::from(!run.out.dealt.is_empty())
        );
        if let Some(call) = run.state.calls.first() {
            assert_eq!(call, &run.out.dealt);
        }
        let mut a: Assignment = BTreeMap::new();
        for d in &run.out.dealt {
            assert!(d.amount > 0);
            a.entry(d.source).or_default().push((d.target, d.amount));
        }
        assert_eq!(check_assignment(&h, &a), Ok(()), "{a:?} on {h:?}");
        for c in creatures(&h) {
            let power = u64::try_from(h.facts[&c].power).unwrap_or(0);
            let expected = if allowed(&h, c).is_empty() { 0 } else { power };
            let sum: u64 = a.get(&c).map_or(0, |v| v.iter().map(|(_, n)| *n).sum());
            assert_eq!(sum, expected, "{c:?} on {h:?}");
        }
        // Identical across runs.
        let again = run_only(&h, floors_first);
        assert_eq!(again.requests, run.requests);
        assert_eq!(again.out, run.out);
        // Identical under a permutation of the listing order.
        let mut h2 = h.clone();
        rng.shuffle(&mut h2.atks);
        rng.shuffle(&mut h2.blks);
        let permuted = run_only(&h2, floors_first);
        assert_eq!(permuted.requests, run.requests);
        assert_eq!(permuted.out, run.out);
        assert_eq!(permuted.state.calls, run.state.calls);
    }
}
