// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Spec tests for the budget of a run of state-based-action checks (issue #436; REQ-LOOP-001,
//! REQ-TURN-001, REQ-TURN-003, REQ-API-002, REQ-CORE-001, REQ-CORE-006; CR 704.3, 117.5,
//! 603.3b, 104.4b, 725.1c, 725.2c). A *run* is a sequence of consecutive checks of one
//! settlement that each performed something. It may hold 10,000 checks, or 500 that created
//! objects. Black-box: written from the work-item brief only, through the public API, with
//! synthetic hosts and cards.

#[path = "spec_turn_steps_support.rs"]
mod steps;

use fineprint_base::hash::{Digest, sha256};
use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_core::choice::{
    ChoiceContext, ChoiceError, ChoiceOption, ChoiceOptions, ChoicePayload, ChoiceReason,
    ChoiceResponse, ChoiceSession, ChoiceType, Interrupt, PendingChoiceRequest, Status,
};
use fineprint_core::events::{Phase, Step};
use fineprint_core::format::FirstTurnDrawRule;
use fineprint_core::loops::{
    DEFAULT_K_MAX, DEFAULT_RUN_CHECKS, DEFAULT_RUN_CREATING_CHECKS, EngineFault, LoopComponents,
    LoopConfig, LoopError, LoopVerdict, STEP_BUDGET_EXCEEDED,
};
use fineprint_core::replacement::BusInterrupt;
use fineprint_core::sba::SbaOutcome;
use fineprint_core::state::GameState;
use fineprint_core::triggers::{PendingTrigger, StackedTrigger, TriggerOrigin, TriggerPlacement};
use fineprint_core::turn::{
    EndTurnHost, ExpiryPoint, FollowUpId, HeartbeatHost, HeartbeatState, PlanItem, Segment,
    TurnHost, TurnScheduler, UntapOptions, end_the_combat_phase, end_the_turn, run_heartbeat,
    settle_before_priority,
};
use fineprint_core::txn::Transactional;
use std::collections::BTreeMap;
use steps::{P1, P2, TurnFake};

// ---------------------------------------------------------------------------------------------
// The scripted host.
// ---------------------------------------------------------------------------------------------

/// What one `sba_pass` does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum K {
    /// Performs something, creates nothing.
    Plain,
    /// Performs something and creates an object.
    Creating,
    /// Performs nothing.
    Idle,
    /// Performs nothing, although an object was created.
    IdleCreating,
    /// Asks a player, then performs something.
    Ask,
    /// Asks a player, then performs something and creates an object.
    AskCreating,
}

/// `n` calls that cycle through `cycle`.
#[derive(Clone, Debug)]
struct Seg {
    n: usize,
    cycle: Vec<K>,
}

fn seg(n: usize, k: K) -> Seg {
    Seg { n, cycle: vec![k] }
}

/// A chain that goes on for ever with this cycle.
fn forever(cycle: &[K]) -> Seg {
    Seg {
        n: usize::MAX,
        cycle: cycle.to_vec(),
    }
}

#[derive(Clone, Debug)]
struct Host {
    t: TurnFake,
    script: Vec<Seg>,
    /// Triggers stacked by the n-th `place_triggers` call (default 0).
    stacks: Vec<usize>,
    /// The loop detector's limits; `None`: the host has no detector.
    config: Option<LoopConfig>,
    /// With `Some(p)` the loop position repeats every `p` checks.
    period: Option<usize>,
    /// Report `check_created_objects` as true after every check, whatever the script says.
    always_creates: bool,
    sba_calls: usize,
    place_calls: usize,
    last_created: bool,
    /// `(sba_pass calls made, verdict)` per `loop_halt`.
    halts: Vec<(usize, LoopVerdict)>,
    end_log: Vec<&'static str>,
}

impl Host {
    fn new(script: Vec<Seg>) -> Host {
        Host {
            t: TurnFake::new(2).at(1, Some(P1)),
            script,
            stacks: Vec::new(),
            config: Some(LoopConfig::default()),
            period: None,
            always_creates: false,
            sba_calls: 0,
            place_calls: 0,
            last_created: false,
            halts: Vec::new(),
            end_log: Vec::new(),
        }
    }

    fn limits(mut self, checks: u64, creating: u64) -> Host {
        self.config = Some(
            LoopConfig::default()
                .with_run_limits(checks, creating)
                .expect("non-zero limits"),
        );
        self
    }

    fn kind(&self, call: usize) -> K {
        let mut i = call;
        for s in &self.script {
            if i < s.n {
                return s.cycle[i % s.cycle.len()];
            }
            i -= s.n;
        }
        K::Idle
    }
}

fn outcome(performed: bool) -> SbaOutcome {
    SbaOutcome {
        performed,
        findings: Vec::new(),
        executed: Vec::new(),
        lost_players: Vec::new(),
        loss_reasons: BTreeMap::new(),
        ceased: Vec::new(),
        unattached: Vec::new(),
        removed_from_game: Vec::new(),
        protectors_chosen: Vec::new(),
        speed_set: Vec::new(),
    }
}

fn question(choices: &ChoiceContext<'_>) -> PendingChoiceRequest {
    PendingChoiceRequest {
        request_id: choices.next_request_id(),
        chooser: P1,
        choice_type: ChoiceType::ChoosePlayer,
        reason: ChoiceReason {
            cr: "CR 704.3".to_string(),
            source: None,
        },
        min: 1,
        max: 1,
        hidden: false,
        reveal_to: Vec::new(),
        default_on_timeout: ChoiceResponse::SubmitPlayer { player: P1 },
        options: ChoiceOptions::Enumerated(vec![ChoiceOption::Player(P1)]),
        payload: ChoicePayload::ChoosePlayer { players: vec![P1] },
    }
}

impl HeartbeatHost for Host {
    fn game(&self) -> &GameState {
        self.t.game()
    }
    fn game_mut(&mut self) -> &mut GameState {
        self.t.game_mut()
    }
    fn phase_and_step(&self) -> (Option<Phase>, Option<Step>) {
        self.t.phase_and_step()
    }
    fn has_left_game(&self, player: PlayerId) -> bool {
        self.t.has_left_game(player)
    }
    fn loop_config(&self) -> Option<LoopConfig> {
        self.config
    }
    fn loop_components(&self) -> LoopComponents {
        let at = self.period.map_or(self.sba_calls, |p| self.sba_calls % p);
        let mut c = LoopComponents::new();
        let mut bytes = (at as u64).to_le_bytes().to_vec();
        bytes.extend((self.place_calls as u64).to_le_bytes());
        c.insert("test.position".to_string(), bytes);
        c
    }
    fn loop_halt(&mut self, verdict: LoopVerdict) {
        self.halts.push((self.sba_calls, verdict));
    }
    fn check_created_objects(&self) -> bool {
        self.last_created
    }
    fn sba_pass(&mut self, choices: &mut ChoiceContext<'_>) -> Result<SbaOutcome, BusInterrupt> {
        let k = self.kind(self.sba_calls);
        if matches!(k, K::Ask | K::AskCreating) {
            choices.ask(question(choices)).map_err(|i| match i {
                Interrupt::Pending(r) => BusInterrupt::Pending(r),
                Interrupt::Error(e) => {
                    BusInterrupt::Error(fineprint_core::replacement::BusError::Choice(e))
                }
            })?;
        }
        self.sba_calls += 1;
        // A test that never pauses must fail, not run for ever.
        assert!(self.sba_calls <= 60_000, "no pause after 60,000 checks");
        self.last_created =
            self.always_creates || matches!(k, K::Creating | K::IdleCreating | K::AskCreating);
        Ok(outcome(!matches!(k, K::Idle | K::IdleCreating)))
    }
    fn place_triggers(
        &mut self,
        _apnap: &[PlayerId],
        _choices: &mut ChoiceContext<'_>,
    ) -> Result<TriggerPlacement, Interrupt> {
        let n = self.stacks.get(self.place_calls).copied().unwrap_or(0);
        self.place_calls += 1;
        let stacked = (0..n)
            .map(|i| StackedTrigger {
                trigger: PendingTrigger {
                    snapshot: None,
                    occurrences: Vec::new(),
                    origin: TriggerOrigin::Event,
                    controller: P1,
                    source: Some(ObjectId::new(900 + i as u64)),
                    ability_id: format!("test.trigger_{i}"),
                    bindings: BTreeMap::new(),
                    optional: false,
                    responds_to_trigger: false,
                    targets: Vec::new(),
                    modes: None,
                },
                modes: Vec::new(),
                targets: Vec::new(),
            })
            .collect();
        Ok(TriggerPlacement {
            stacked,
            removed: Vec::new(),
        })
    }
    fn stack_is_empty(&self) -> bool {
        self.t.stack_is_empty()
    }
    fn resolve_top(&mut self, choices: &mut ChoiceContext<'_>) -> Result<(), Interrupt> {
        self.t.resolve_top(choices)
    }
    fn priority_actions(&self, player: PlayerId) -> Vec<ChoiceResponse> {
        self.t.priority_actions(player)
    }
    fn take_action(
        &mut self,
        player: PlayerId,
        action: &ChoiceResponse,
        choices: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt> {
        self.t.take_action(player, action, choices)
    }
}

impl TurnHost for Host {
    fn begin_turn(&mut self, active: PlayerId) -> Result<(), Interrupt> {
        self.t.begin_turn(active)
    }
    fn begin_phase(&mut self, phase: Phase) -> Result<(), Interrupt> {
        self.t.begin_phase(phase)
    }
    fn begin_step(&mut self, step: Step) -> Result<(), Interrupt> {
        self.t.begin_step(step)
    }
    fn expire_effects(&mut self, at: ExpiryPoint) -> Result<(), Interrupt> {
        self.t.expire_effects(at)
    }
    fn empty_mana_pools(&mut self) -> Result<(), Interrupt> {
        self.t.empty_mana_pools()
    }
    fn apply_phasing(&mut self, active: PlayerId) -> Result<(), Interrupt> {
        self.t.apply_phasing(active)
    }
    fn check_day_night(&mut self, previous_active: Option<PlayerId>) -> Result<(), Interrupt> {
        self.t.check_day_night(previous_active)
    }
    fn untap_options(&self, active: PlayerId) -> UntapOptions {
        self.t.untap_options(active)
    }
    fn untap(
        &mut self,
        active: PlayerId,
        permanents: &[ObjectId],
        choices: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt> {
        self.t.untap(active, permanents, choices)
    }
    fn first_turn_draw_rule(&self) -> FirstTurnDrawRule {
        self.t.first_turn_draw_rule()
    }
    fn starting_player(&self) -> Option<PlayerId> {
        self.t.starting_player()
    }
    fn draw_card(
        &mut self,
        player: PlayerId,
        choices: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt> {
        self.t.draw_card(player, choices)
    }
    fn hand(&self, player: PlayerId) -> Vec<ObjectId> {
        self.t.hand(player)
    }
    fn max_hand_size(&self, player: PlayerId) -> Option<u64> {
        self.t.max_hand_size(player)
    }
    fn discard_cards(
        &mut self,
        player: PlayerId,
        cards: &[ObjectId],
        choices: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt> {
        self.t.discard_cards(player, cards, choices)
    }
    fn end_of_turn_cleanup(&mut self) -> Result<(), Interrupt> {
        self.t.end_of_turn_cleanup()
    }
    fn sagas_with_chapter_abilities(&self, player: PlayerId) -> Vec<ObjectId> {
        self.t.sagas_with_chapter_abilities(player)
    }
    fn add_lore_counters(
        &mut self,
        sagas: &[ObjectId],
        choices: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt> {
        self.t.add_lore_counters(sagas, choices)
    }
    fn first_strike_damage_step(&self) -> bool {
        self.t.first_strike_damage_step()
    }
    fn attackers_declared(&self) -> bool {
        self.t.attackers_declared()
    }
    fn perform_follow_up(
        &mut self,
        follow_up: FollowUpId,
        choices: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt> {
        self.t.perform_follow_up(follow_up, choices)
    }
    fn combat_step_actions(
        &mut self,
        step: Step,
        choices: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt> {
        self.t.combat_step_actions(step, choices)
    }
}

impl EndTurnHost for Host {
    fn cease_pending_triggers(&mut self) -> Result<(), Interrupt> {
        self.end_log.push("cease");
        Ok(())
    }
    fn exile_stack(&mut self) -> Result<(), Interrupt> {
        self.end_log.push("exile_stack");
        Ok(())
    }
    fn remove_all_from_combat(&mut self) -> Result<(), Interrupt> {
        self.end_log.push("remove_combat");
        Ok(())
    }
}

// ---------------------------------------------------------------------------------------------
// Running the three entry points.
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Entry {
    Settle,
    EndTurn,
    EndCombat,
}
use Entry::{EndCombat, EndTurn, Settle};
const ENTRIES: [Entry; 3] = [Settle, EndTurn, EndCombat];
const ENDING: [Entry; 2] = [EndTurn, EndCombat];

#[derive(Clone, Debug)]
struct World {
    host: Host,
    sched: TurnScheduler,
}

impl Transactional for World {
    fn state_hash(&self) -> Digest {
        sha256(format!("{self:?}").as_bytes())
    }
    fn priority_player(&self) -> Option<PlayerId> {
        self.host.t.game.turn().priority_player()
    }
    fn carry_durable(restored: Self, _before: &Self, _after: &Self) -> Self {
        restored
    }
}

/// A scheduler in P1's first turn whose last yielded item is where `entry` is applied.
fn scheduler(entry: Entry) -> TurnScheduler {
    let mut s = TurnScheduler::new(P1);
    s.next_turn(&[P1, P2], &|_| true, false)
        .expect("a player is in the game");
    // Both endings run during combat, so that removal from combat is due (CR 725.1d, 725.2d).
    let at = match entry {
        Settle => PlanItem::Segment(Segment::PrecombatMain),
        EndTurn | EndCombat => PlanItem::Segment(Segment::Step(Step::DeclareAttackers)),
    };
    for _ in 0..100 {
        if s.next_item() == Some(at) {
            return s;
        }
    }
    panic!("{at:?} never came");
}

fn remaining(mut s: TurnScheduler) -> Vec<PlanItem> {
    let mut v = Vec::new();
    while let Some(i) = s.next_item() {
        v.push(i);
        assert!(v.len() < 200);
    }
    v
}

struct Run {
    world: World,
    /// The error the entry point returned, if any.
    error: Option<ChoiceError>,
    /// The number of questions that were asked and answered.
    asked: usize,
}

fn run(entry: Entry, host: Host) -> Run {
    let mut host = host;
    host.t.phase = match entry {
        Settle => (Some(Phase::PrecombatMain), None),
        EndTurn | EndCombat => (Some(Phase::Combat), Some(Step::DeclareAttackers)),
    };
    let base = World {
        host,
        sched: scheduler(entry),
    };
    let procedure = move |w: &mut World, c: &mut ChoiceContext<'_>| {
        let r = match entry {
            Settle => settle_before_priority(&mut w.host, c).map(drop),
            EndTurn => end_the_turn(&mut w.host, &mut w.sched, c).map(drop),
            EndCombat => end_the_combat_phase(&mut w.host, &mut w.sched, c).map(drop),
        };
        match r {
            Ok(()) => Ok(None),
            Err(Interrupt::Error(e)) => Ok(Some(e)),
            Err(other) => Err(other),
        }
    };
    let mut session = ChoiceSession::start(base, procedure).expect("the session starts");
    let mut asked = 0;
    while let Some(q) = session.pending().cloned() {
        asked += 1;
        assert!(asked < 20, "endless questions");
        session
            .submit(q.request_id, q.default_on_timeout.clone())
            .expect("a legal answer");
    }
    match session.status() {
        Status::Done { state, output } => Run {
            world: state.clone(),
            error: output.clone(),
            asked,
        },
        Status::Pending(_) => unreachable!("no question is left"),
    }
}

/// Every digit group of `text`, reading `10_000` and `10,000` as `10000`.
fn numbers(text: &str) -> Vec<u64> {
    let chars: Vec<char> = text.chars().collect();
    let mut joined = String::new();
    for (i, &c) in chars.iter().enumerate() {
        let separator = (c == ',' || c == '_')
            && i > 0
            && chars[i - 1].is_ascii_digit()
            && chars.get(i + 1).is_some_and(char::is_ascii_digit);
        if !separator {
            joined.push(c);
        }
    }
    joined
        .split(|c: char| !c.is_ascii_digit())
        .filter_map(|s| s.parse().ok())
        .collect()
}

/// Which limit a pause reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Budget {
    Checks,
    Creating,
}

fn fault_of(verdict: &LoopVerdict) -> &EngineFault {
    match verdict {
        LoopVerdict::StepBudgetExceeded(f) => f,
        other => panic!("expected StepBudgetExceeded, got {other:?}"),
    }
}

/// The run paused exactly once, after exactly `calls` checks, on `budget` with `number` checks
/// used; nothing was done afterwards. Gives the fault.
fn assert_paused(r: &Run, entry: Entry, calls: usize, budget: Budget, number: u64) -> EngineFault {
    let h = &r.world.host;
    assert_eq!(r.error, None, "{entry:?}");
    assert_eq!(h.halts.len(), 1, "{entry:?}: {:?}", h.halts);
    let fault = fault_of(&h.halts[0].1).clone();
    assert_eq!(fault.kind, STEP_BUDGET_EXCEEDED, "{entry:?}");
    assert_eq!(h.halts[0].0, calls, "{entry:?}: paused at another check");
    assert_eq!(h.sba_calls, calls, "{entry:?}: a check after the pause");
    let details = fault.details.to_lowercase();
    match budget {
        Budget::Checks => {
            assert!(details.contains("check"), "{entry:?}: {details}");
            assert!(!details.contains("creat"), "{entry:?}: {details}");
        }
        Budget::Creating => assert!(details.contains("creat"), "{entry:?}: {details}"),
    }
    assert!(numbers(&details).contains(&number), "{entry:?}: {details}");
    assert_nothing_later(r, entry);
    fault
}

/// CR 725.1c, 725.2c, 117.5: after a pause no trigger is put on the stack by the ending, nothing
/// later of the ending is done, and the turn or combat phase has not ended.
fn assert_nothing_later(r: &Run, entry: Entry) {
    let h = &r.world.host;
    if entry == Settle {
        return;
    }
    assert!(!h.end_log.contains(&"remove_combat"), "{entry:?}");
    assert_eq!(h.place_calls, 0, "{entry:?}: CR 725.1c");
    assert_eq!(
        remaining(r.world.sched.clone()),
        remaining(scheduler(entry)),
        "{entry:?}: the segments are still planned"
    );
}

/// The run settled with no pause after `calls` checks.
fn assert_settled(r: &Run, entry: Entry, calls: usize) {
    let h = &r.world.host;
    assert_eq!(r.error, None, "{entry:?}");
    assert!(h.halts.is_empty(), "{entry:?}: {:?}", h.halts);
    assert_eq!(h.sba_calls, calls, "{entry:?}");
    if entry != Settle {
        assert!(h.end_log.contains(&"remove_combat"), "{entry:?}");
        assert_ne!(
            remaining(r.world.sched.clone()),
            remaining(scheduler(entry)),
            "{entry:?}: the turn or phase ended"
        );
    }
}

fn ending_what(entry: Entry) -> Option<&'static str> {
    match entry {
        Settle => None,
        EndTurn => Some("ending the turn"),
        EndCombat => Some("ending the combat phase"),
    }
}

// ---------------------------------------------------------------------------------------------
// 1. The configuration.
// ---------------------------------------------------------------------------------------------

/// REQ-LOOP-001 (SRS 12.1 item 5): the defaults are 10^4 checks, or 500 that create objects.
#[test]
fn req_loop_001_run_limit_defaults() {
    assert_eq!(DEFAULT_RUN_CHECKS, 10_000);
    assert_eq!(DEFAULT_RUN_CREATING_CHECKS, 500);
    assert_eq!(DEFAULT_K_MAX, 1_000_000);
    for c in [LoopConfig::default(), LoopConfig::new(77).unwrap()] {
        assert_eq!(c.run_checks(), 10_000);
        assert_eq!(c.run_creating_checks(), 500);
    }
    assert_eq!(LoopConfig::default().k_max(), 1_000_000);
}

/// REQ-LOOP-001: `with_run_limits` sets both, keeps `k_max` and refuses a zero budget.
#[test]
fn req_loop_001_run_limits_are_set_and_zero_is_refused() {
    let base = LoopConfig::new(77).unwrap();
    let c = base.with_run_limits(9, 4).unwrap();
    assert_eq!(
        (c.k_max(), c.run_checks(), c.run_creating_checks()),
        (77, 9, 4)
    );
    let c = base.with_run_limits(1, u64::MAX).unwrap();
    assert_eq!((c.run_checks(), c.run_creating_checks()), (1, u64::MAX));
    for (a, b) in [(0, 1), (1, 0), (0, 0)] {
        assert_eq!(
            base.with_run_limits(a, b),
            Err(LoopError::ZeroBudget),
            "{a} {b}"
        );
    }
}

// ---------------------------------------------------------------------------------------------
// 2, 3, 6, 7. Defaults and boundaries, in all three entry points.
// ---------------------------------------------------------------------------------------------

/// REQ-LOOP-001, REQ-TURN-001, REQ-TURN-003; CR 704.3, 117.5, 725.1c, 725.2c: a chain that
/// creates nothing pauses after exactly 10,000 checks.
#[test]
fn req_loop_001_a_chain_that_creates_nothing_pauses_at_10000() {
    for entry in ENTRIES {
        let r = run(entry, Host::new(vec![forever(&[K::Plain])]));
        let f = assert_paused(&r, entry, 10_000, Budget::Checks, 10_000);
        if let Some(what) = ending_what(entry) {
            assert!(f.details.contains(what), "{entry:?}: {}", f.details);
        }
        assert_eq!(r.asked, 0);
        assert_eq!(r.world.host.place_calls, 0, "{entry:?}");
    }
}

/// REQ-LOOP-001, REQ-TURN-001, REQ-TURN-003; CR 704.3: a chain that creates an object on every
/// check pauses after exactly 500.
#[test]
fn req_loop_001_a_creating_chain_pauses_at_500() {
    for entry in ENTRIES {
        let r = run(entry, Host::new(vec![forever(&[K::Creating])]));
        let f = assert_paused(&r, entry, 500, Budget::Creating, 500);
        if let Some(what) = ending_what(entry) {
            assert!(f.details.contains(what), "{entry:?}: {}", f.details);
        }
        assert_eq!(r.asked, 0);
        assert_eq!(r.world.host.place_calls, 0, "{entry:?}");
    }
}

/// REQ-LOOP-001; CR 704.3: 9,000 performing checks and then a check that performs nothing
/// settle (as losing 9,000 life one at a time does).
#[test]
fn req_loop_001_9000_checks_finish() {
    for entry in ENTRIES {
        let r = run(entry, Host::new(vec![seg(9_000, K::Plain)]));
        assert_settled(&r, entry, 9_001);
    }
}

/// REQ-LOOP-001; CR 704.3: the limit-th check performing nothing ends the run without a pause;
/// the limit-th check performing something pauses before the next one.
#[test]
fn req_loop_001_boundary_of_the_checks_budget() {
    for entry in ENTRIES {
        let r = run(entry, Host::new(vec![seg(9_999, K::Plain)]));
        assert_settled(&r, entry, 10_000);
        let r = run(entry, Host::new(vec![seg(10_000, K::Plain)]));
        assert_paused(&r, entry, 10_000, Budget::Checks, 10_000);
    }
}

/// REQ-LOOP-001: the same at the 500th creating check.
#[test]
fn req_loop_001_boundary_of_the_creating_budget() {
    for entry in ENTRIES {
        let script = vec![seg(499, K::Creating), seg(1, K::IdleCreating)];
        let r = run(entry, Host::new(script));
        assert_settled(&r, entry, 500);
        let r = run(entry, Host::new(vec![seg(499, K::Creating)]));
        assert_settled(&r, entry, 500);
        let r = run(entry, Host::new(vec![seg(500, K::Creating)]));
        assert_paused(&r, entry, 500, Budget::Creating, 500);
    }
}

// ---------------------------------------------------------------------------------------------
// 4. Mixed runs.
// ---------------------------------------------------------------------------------------------

/// REQ-LOOP-001: creating checks count over the whole run, consecutive or not; the limit that
/// is used up first pauses.
#[test]
fn req_loop_001_creating_checks_count_cumulatively_and_the_first_limit_wins() {
    use K::{Creating as C, Plain as N};
    // Every fourth check creates: the 500th is the 2,000th check.
    let r = run(Settle, Host::new(vec![forever(&[N, N, N, C])]));
    assert_paused(&r, Settle, 2_000, Budget::Creating, 500);
    // Every tenth: the 500th is the 5,000th check.
    let mut tenth = vec![N; 9];
    tenth.push(C);
    let r = run(EndTurn, Host::new(vec![forever(&tenth)]));
    assert_paused(&r, EndTurn, 5_000, Budget::Creating, 500);
    // Every twenty-fifth: only 400 creating checks in 10,000.
    let mut rare = vec![N; 24];
    rare.push(C);
    let r = run(Settle, Host::new(vec![forever(&rare)]));
    assert_paused(&r, Settle, 10_000, Budget::Checks, 10_000);
    // The same with small limits, in each entry point: the second creating check is the sixth.
    for entry in ENTRIES {
        let r = run(entry, Host::new(vec![forever(&[N, N, C])]).limits(20, 2));
        assert_paused(&r, entry, 6, Budget::Creating, 2);
        let r = run(entry, Host::new(vec![forever(&[N, N, C])]).limits(5, 2));
        assert_paused(&r, entry, 5, Budget::Checks, 5);
    }
}

// ---------------------------------------------------------------------------------------------
// 5. Where a new run begins.
// ---------------------------------------------------------------------------------------------

/// REQ-LOOP-001, REQ-TURN-001; CR 117.5, 603.3b, 704.3: a check that performs nothing followed
/// by a trigger placement that stacks something restarts both counts.
#[test]
fn req_loop_001_a_run_restarts_after_an_idle_check_and_a_placement() {
    let mut h = Host::new(vec![
        seg(9_999, K::Plain),
        seg(1, K::Idle),
        seg(9_999, K::Plain),
    ]);
    h.stacks = vec![1];
    let r = run(Settle, h);
    assert_settled(&r, Settle, 20_000);
    assert_eq!(r.world.host.place_calls, 2);

    let mut h = Host::new(vec![
        seg(499, K::Creating),
        seg(1, K::Idle),
        forever(&[K::Creating]),
    ]);
    h.stacks = vec![1];
    let r = run(Settle, h);
    assert_paused(&r, Settle, 1_000, Budget::Creating, 500);
    assert_eq!(r.world.host.place_calls, 1);

    let mut h = Host::new(vec![
        seg(3, K::Plain),
        seg(1, K::Idle),
        forever(&[K::Plain]),
    ])
    .limits(4, 100);
    h.stacks = vec![1];
    let r = run(Settle, h);
    assert_paused(&r, Settle, 8, Budget::Checks, 4);
}

/// REQ-LOOP-001, REQ-TURN-003, REQ-API-002: a question asked to a player during a check ends
/// the run; counting starts with the next check. The asking check itself uses no budget.
#[test]
fn req_loop_001_a_question_ends_the_run() {
    for entry in ENTRIES {
        let script = vec![seg(5_000, K::Plain), seg(1, K::Ask), forever(&[K::Plain])];
        let r = run(entry, Host::new(script));
        assert_eq!(r.asked, 1, "{entry:?}");
        assert_paused(&r, entry, 5_000 + 1 + 10_000, Budget::Checks, 10_000);

        let script = vec![
            seg(499, K::Creating),
            seg(1, K::AskCreating),
            forever(&[K::Creating]),
        ];
        let r = run(entry, Host::new(script));
        assert_eq!(r.asked, 1, "{entry:?}");
        assert_paused(&r, entry, 499 + 1 + 500, Budget::Creating, 500);
    }
}

/// REQ-LOOP-001: a question in what would be the 10,000th or the 500th check keeps the match
/// going; two questions restart twice.
#[test]
fn req_loop_001_a_question_at_the_limit_prevents_the_pause() {
    for entry in ENTRIES {
        let r = run(entry, Host::new(vec![seg(9_999, K::Plain), seg(1, K::Ask)]));
        assert_eq!(r.asked, 1);
        assert_settled(&r, entry, 10_001);

        let script = vec![seg(499, K::Creating), seg(1, K::AskCreating)];
        let r = run(entry, Host::new(script));
        assert_settled(&r, entry, 501);

        let script = vec![
            seg(2, K::Plain),
            seg(1, K::Ask),
            seg(2, K::Plain),
            seg(1, K::Ask),
            forever(&[K::Plain]),
        ];
        let r = run(entry, Host::new(script).limits(3, 100));
        assert_eq!(r.asked, 2);
        assert_paused(&r, entry, 9, Budget::Checks, 3);
    }
}

/// REQ-LOOP-001, REQ-TURN-001: a new settlement starts a new run.
#[test]
fn req_loop_001_each_settlement_has_its_own_run() {
    let host = Host::new(vec![
        seg(6, K::Plain),
        seg(1, K::Idle),
        seg(6, K::Plain),
        seg(1, K::Idle),
        seg(6, K::Plain),
    ])
    .limits(7, 100);
    let base = World {
        host,
        sched: scheduler(Settle),
    };
    let session = ChoiceSession::start(base, |w: &mut World, c: &mut ChoiceContext<'_>| {
        for _ in 0..3 {
            settle_before_priority(&mut w.host, c)?;
        }
        Ok(())
    })
    .expect("the session starts");
    assert!(session.pending().is_none());
    match session.status() {
        Status::Done { state, .. } => {
            assert!(state.host.halts.is_empty(), "{:?}", state.host.halts);
            assert_eq!(state.host.sba_calls, 21);
        }
        Status::Pending(_) => unreachable!(),
    }
}

// ---------------------------------------------------------------------------------------------
// 6. Nothing is asked after the pause.
// ---------------------------------------------------------------------------------------------

/// REQ-LOOP-001, REQ-TURN-001; CR 117.5: the paused heartbeat asks nobody and places nothing.
#[test]
fn req_loop_001_req_turn_001_a_paused_heartbeat_asks_nobody() {
    let base = World {
        host: Host::new(vec![forever(&[K::Plain])]).limits(7, 3),
        sched: scheduler(Settle),
    };
    let session = ChoiceSession::start(base, |w: &mut World, c: &mut ChoiceContext<'_>| {
        let mut hb = HeartbeatState::new();
        run_heartbeat(&mut w.host, &mut hb, c).map(drop)
    })
    .expect("the session starts");
    assert!(session.pending().is_none(), "{:?}", session.pending());
    match session.status() {
        Status::Done { state, .. } => {
            let h = &state.host;
            assert_eq!((h.sba_calls, h.place_calls), (7, 0));
            assert_eq!(h.halts.len(), 1);
            assert_eq!(fault_of(&h.halts[0].1).kind, STEP_BUDGET_EXCEEDED);
        }
        Status::Pending(_) => unreachable!(),
    }
}

// ---------------------------------------------------------------------------------------------
// 8. Order against the loop detector and K_max.
// ---------------------------------------------------------------------------------------------

/// REQ-LOOP-001 items 2 and 5; CR 104.4b: a repeated position is a draw even when the run
/// budget is used up at the same check or a later one.
#[test]
fn req_loop_001_a_draw_wins_over_the_run_budget() {
    for entry in ENTRIES {
        for k in [K::Plain, K::Creating] {
            let repeating = || {
                let mut h = Host::new(vec![forever(&[k])]);
                h.period = Some(5);
                h
            };
            let free = run(entry, repeating().limits(1_000, 1_000));
            let halts = &free.world.host.halts;
            assert_eq!(halts.len(), 1, "{entry:?}: {halts:?}");
            assert!(
                matches!(halts[0].1, LoopVerdict::MandatoryLoop(_)),
                "{entry:?}: {halts:?}"
            );
            let at = halts[0].0 as u64;
            assert!((5..=8).contains(&at), "{entry:?}: repeat after {at}");
            for limit in [at, at + 1, at + 100] {
                let (checks, creating) = match k {
                    K::Creating => (1_000, limit),
                    _ => (limit, 1_000),
                };
                let r = run(entry, repeating().limits(checks, creating));
                let halts = &r.world.host.halts;
                assert_eq!(halts.len(), 1, "{entry:?} {limit}: {halts:?}");
                assert!(
                    matches!(halts[0].1, LoopVerdict::MandatoryLoop(_)),
                    "{entry:?} {limit}: {halts:?}"
                );
                assert_eq!(halts[0].0 as u64, at, "{entry:?} {limit}");
                assert_nothing_later(&r, entry);
            }
            // A budget used up before the position repeats pauses the match.
            let (checks, creating) = match k {
                K::Creating => (1_000, at - 1),
                _ => (at - 1, 1_000),
            };
            let r = run(entry, repeating().limits(checks, creating));
            let budget = if k == K::Creating {
                Budget::Creating
            } else {
                Budget::Checks
            };
            assert_paused(&r, entry, (at - 1) as usize, budget, at - 1);
        }
    }
}

/// REQ-LOOP-001 item 5: a `K_max` smaller than the run limits pauses first, with its own fault.
#[test]
fn req_loop_001_a_smaller_k_max_pauses_first() {
    for entry in ENTRIES {
        for k in [K::Plain, K::Creating] {
            let mut h = Host::new(vec![forever(&[k])]);
            h.config = Some(LoopConfig::new(100).unwrap());
            let r = run(entry, h);
            let halts = &r.world.host.halts;
            assert_eq!(halts.len(), 1, "{entry:?}: {halts:?}");
            let f = fault_of(&halts[0].1);
            assert_eq!(f.kind, STEP_BUDGET_EXCEEDED);
            let n = numbers(&f.details);
            assert!(
                n.contains(&100) && n.contains(&101),
                "{entry:?}: {}",
                f.details
            );
            assert!(
                (99..=101).contains(&halts[0].0),
                "{entry:?}: {}",
                halts[0].0
            );
            assert_eq!(r.world.host.sba_calls, halts[0].0);
            assert_nothing_later(&r, entry);
        }
        // Between the two run limits.
        let mut h = Host::new(vec![forever(&[K::Plain])]);
        h.config = Some(LoopConfig::new(2_000).unwrap());
        let r = run(entry, h);
        let f = fault_of(&r.world.host.halts[0].1);
        assert!(numbers(&f.details).contains(&2_000), "{}", f.details);
        assert!((1_999..=2_001).contains(&r.world.host.sba_calls));
    }
}

// ---------------------------------------------------------------------------------------------
// 9. Custom limits.
// ---------------------------------------------------------------------------------------------

/// REQ-LOOP-001, REQ-TURN-001, REQ-TURN-003: limits from `loop_config` are honoured everywhere.
#[test]
fn req_loop_001_custom_limits_are_honoured() {
    for entry in ENTRIES {
        for checks in [1, 2, 7] {
            let r = run(
                entry,
                Host::new(vec![forever(&[K::Plain])]).limits(checks, 3),
            );
            assert_paused(&r, entry, checks as usize, Budget::Checks, checks);
        }
        for creating in [1, 3] {
            let h = Host::new(vec![forever(&[K::Creating])]).limits(50, creating);
            let r = run(entry, h);
            assert_paused(&r, entry, creating as usize, Budget::Creating, creating);
        }
        // Under the limits, and limits above the defaults.
        let r = run(entry, Host::new(vec![seg(6, K::Plain)]).limits(7, 3));
        assert_settled(&r, entry, 7);
        let r = run(
            entry,
            Host::new(vec![forever(&[K::Plain])]).limits(10_005, 3),
        );
        assert_paused(&r, entry, 10_005, Budget::Checks, 10_005);
        let r = run(
            entry,
            Host::new(vec![forever(&[K::Creating])]).limits(1_000, 501),
        );
        assert_paused(&r, entry, 501, Budget::Creating, 501);
    }
}

// ---------------------------------------------------------------------------------------------
// 10. A host without a detector.
// ---------------------------------------------------------------------------------------------

/// REQ-TURN-001; CR 117.5: without a detector the settle guard is the procedure error as before.
#[test]
fn req_turn_001_without_a_detector_settling_still_errors() {
    for k in [K::Plain, K::Creating] {
        let mut h = Host::new(vec![forever(&[k])]);
        h.config = None;
        let r = run(Settle, h);
        assert!(
            matches!(r.error, Some(ChoiceError::Procedure(_))),
            "{k:?}: {:?}",
            r.error
        );
        assert!(r.world.host.halts.is_empty(), "{:?}", r.world.host.halts);
        assert!((10_000..=10_001).contains(&r.world.host.sba_calls));
    }
}

/// REQ-LOOP-001, REQ-TURN-003; CR 725.1c, 725.2c: without a detector the check while ending the
/// turn or the combat phase has the default run budget.
#[test]
fn req_turn_003_without_a_detector_ending_has_the_run_budget() {
    for entry in ENDING {
        for (k, calls, budget) in [
            (K::Plain, 10_000_u64, Budget::Checks),
            (K::Creating, 500, Budget::Creating),
        ] {
            let mut h = Host::new(vec![forever(&[k])]);
            h.config = None;
            let r = run(entry, h);
            let f = assert_paused(&r, entry, calls as usize, budget, calls);
            assert!(
                f.details.contains(ending_what(entry).unwrap()),
                "{}",
                f.details
            );
        }
        // The same through `check_created_objects` alone.
        let mut h = Host::new(vec![forever(&[K::Plain])]);
        h.config = None;
        h.always_creates = true;
        assert_paused(&run(entry, h), entry, 500, Budget::Creating, 500);
    }
}

// ---------------------------------------------------------------------------------------------
// 11. Determinism.
// ---------------------------------------------------------------------------------------------

/// REQ-CORE-001, REQ-CORE-006, R3: the same chain pauses at the same check with equal details.
#[test]
fn req_core_001_req_core_006_the_pause_is_reproducible() {
    for entry in ENTRIES {
        let chain = || {
            let script = vec![
                seg(17, K::Plain),
                seg(1, K::Ask),
                forever(&[K::Plain, K::Creating, K::Plain]),
            ];
            run(entry, Host::new(script).limits(40, 9))
        };
        let (a, b) = (chain(), chain());
        assert_eq!(a.world.host.halts, b.world.host.halts, "{entry:?}");
        assert_eq!(a.world.host.halts.len(), 1);
        assert_eq!(a.world.host.sba_calls, b.world.host.sba_calls);
    }
}
