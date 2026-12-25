// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Unit tests of the budget of a run of consecutive state-based-action checks: REQ-LOOP-001,
// REQ-TURN-001, REQ-TURN-003 (SRS 12.1 item 5; CR 704.3, CR 725.1c, CR 725.2c; docs/DECISIONS.md
// "#436 — A budget for a run of state-based-action checks"). A fake host whose
// position never repeats, so that only the budgets end a chain. No card data (R5).

use std::collections::BTreeMap;

use fineprint_base::hash::Digest;
use fineprint_base::ids::PlayerId;

use super::*;
use crate::choice::{
    ChoiceContext, ChoiceOption, ChoiceOptions, ChoicePayload, ChoiceReason, ChoiceResponse,
    ChoiceSession, ChoiceType, Interrupt, PendingChoiceRequest, Status,
};
use crate::events::Step;
use crate::loops::{
    DEFAULT_RUN_CHECKS, DEFAULT_RUN_CREATING_CHECKS, GrowthRun, LoopComponents, LoopConfig,
    LoopDraw, LoopVerdict, STEP_BUDGET_EXCEEDED,
};
use crate::replacement::BusInterrupt;
use crate::sba::{LOST_THE_GAME, SbaOutcome};
use crate::state::{DesignationValue, GameState};
use crate::triggers::{
    PendingTrigger, RemovedReason, RemovedTrigger, TriggerOrigin, TriggerPlacement,
};
use crate::txn::Transactional;

/// What one check does.
#[derive(Clone, Copy, Debug, Default)]
struct Check {
    performs: bool,
    creates: bool,
    asks: bool,
    /// Every player loses the game in this check.
    loses_all: bool,
}

const IDLE: Check = Check {
    performs: false,
    creates: false,
    asks: false,
    loses_all: false,
};
const QUIET: Check = Check {
    performs: true,
    ..IDLE
};
const CREATING: Check = Check {
    creates: true,
    ..QUIET
};
const ASKING: Check = Check {
    asks: true,
    ..QUIET
};

#[derive(Clone)]
struct Host {
    game: GameState,
    /// `None`: no loop detector.
    config: Option<LoopConfig>,
    /// What the check with this 0-based number does.
    plan: fn(usize) -> Check,
    /// From this check on the position stays the same.
    frozen: usize,
    /// Before this check, one of the players leaves the game through a loop of theirs.
    leaves: Option<usize>,
    /// How many placements put a trigger on the stack, or remove one.
    placing: usize,
    checks: usize,
    created: bool,
    /// The stack never gets empty.
    stack_remains: bool,
    /// How often all creatures were removed from combat.
    removals: usize,
    halts: Vec<LoopVerdict>,
}

impl Host {
    /// With the default limits.
    fn new(plan: fn(usize) -> Check) -> Host {
        Host {
            game: GameState::new(1, 3, 20).unwrap(),
            config: Some(LoopConfig::default()),
            plan,
            frozen: usize::MAX,
            leaves: None,
            placing: 0,
            checks: 0,
            created: false,
            stack_remains: false,
            removals: 0,
            halts: Vec::new(),
        }
    }

    fn limits(mut self, checks: u64, creating: u64) -> Host {
        let config = self.config.unwrap_or_default();
        self.config = Some(config.with_run_limits(checks, creating).unwrap());
        self
    }

    /// The fault of the pause, if the match paused.
    fn fault(&self) -> Option<&str> {
        match &self.halts[..] {
            [] => None,
            [.., LoopVerdict::StepBudgetExceeded(fault)] => {
                assert_eq!(fault.kind, STEP_BUDGET_EXCEEDED);
                Some(&fault.details)
            }
            other => panic!("{other:?}"),
        }
    }
}

impl Transactional for Host {
    fn state_hash(&self) -> Digest {
        self.game.state_hash()
    }
    fn priority_player(&self) -> Option<PlayerId> {
        None
    }
    fn carry_durable(restored: Self, _: &Self, _: &Self) -> Self {
        restored
    }
}

impl HeartbeatHost for Host {
    fn loop_config(&self) -> Option<LoopConfig> {
        self.config
    }
    fn loop_components(&self) -> LoopComponents {
        let position = self.checks.min(self.frozen);
        BTreeMap::from([("test".to_owned(), position.to_string().into_bytes())])
    }
    fn loop_growth(&self, _: &mut GrowthRun, _: u64, step: u64) -> Option<LoopDraw> {
        (self.leaves == Some(self.checks)).then(|| LoopDraw {
            hash: Digest::from_bytes([0; 32]),
            first_seen_step: 0,
            repeated_at_step: step,
        })
    }
    fn loop_halt(&mut self, verdict: LoopVerdict) {
        if self.leaves.take().is_some() {
            let last = self.game.turn_order()[2];
            let mut player = self.game.player_mut(last).unwrap();
            player.set_designation(LOST_THE_GAME, DesignationValue::Flag);
        } else {
            self.halts.push(verdict);
        }
    }
    fn game(&self) -> &GameState {
        &self.game
    }
    fn game_mut(&mut self) -> &mut GameState {
        &mut self.game
    }
    fn sba_pass(&mut self, choices: &mut ChoiceContext<'_>) -> Result<SbaOutcome, BusInterrupt> {
        let check = (self.plan)(self.checks);
        if check.asks {
            choices.ask(question(choices, self.game.turn_order()[0]))?;
        }
        self.checks += 1;
        self.created = check.creates;
        if check.loses_all {
            for player in self.game.turn_order().to_vec() {
                let mut player = self.game.player_mut(player).unwrap();
                player.set_designation(LOST_THE_GAME, DesignationValue::Flag);
            }
        }
        Ok(SbaOutcome {
            performed: check.performs,
            findings: Vec::new(),
            executed: Vec::new(),
            lost_players: Vec::new(),
            loss_reasons: BTreeMap::new(),
            ceased: Vec::new(),
            unattached: Vec::new(),
            removed_from_game: Vec::new(),
            protectors_chosen: Vec::new(),
            speed_set: Vec::new(),
        })
    }
    fn check_created_objects(&self) -> bool {
        self.created
    }
    fn place_triggers(
        &mut self,
        apnap: &[PlayerId],
        _: &mut ChoiceContext<'_>,
    ) -> Result<TriggerPlacement, Interrupt> {
        let mut placement = TriggerPlacement::default();
        if self.placing > 0 {
            self.placing -= 1;
            placement.removed.push(RemovedTrigger {
                trigger: PendingTrigger {
                    snapshot: None,
                    occurrences: Vec::new(),
                    origin: TriggerOrigin::Event,
                    controller: apnap[0],
                    source: None,
                    ability_id: "test.removed".to_owned(),
                    bindings: BTreeMap::new(),
                    optional: false,
                    responds_to_trigger: false,
                    targets: Vec::new(),
                    modes: None,
                },
                reason: RemovedReason::NoLegalTargets,
            });
        }
        Ok(placement)
    }
    fn stack_is_empty(&self) -> bool {
        !self.stack_remains
    }
    fn resolve_top(&mut self, _: &mut ChoiceContext<'_>) -> Result<(), Interrupt> {
        Ok(())
    }
    fn priority_actions(&self, _: PlayerId) -> Vec<ChoiceResponse> {
        Vec::new()
    }
    fn take_action(
        &mut self,
        _: PlayerId,
        _: &ChoiceResponse,
        _: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt> {
        Ok(())
    }
}

impl EndTurnHost for Host {
    fn cease_pending_triggers(&mut self) -> Result<(), Interrupt> {
        Ok(())
    }
    fn exile_stack(&mut self) -> Result<(), Interrupt> {
        Ok(())
    }
    fn remove_all_from_combat(&mut self) -> Result<(), Interrupt> {
        self.removals += 1;
        Ok(())
    }
}

fn question(choices: &ChoiceContext<'_>, chooser: PlayerId) -> PendingChoiceRequest {
    PendingChoiceRequest {
        request_id: choices.next_request_id(),
        chooser,
        choice_type: ChoiceType::ChooseOptionalTrigger,
        reason: ChoiceReason {
            cr: "test.question".to_owned(),
            source: None,
        },
        min: 1,
        max: 1,
        hidden: false,
        reveal_to: Vec::new(),
        default_on_timeout: ChoiceResponse::No,
        options: ChoiceOptions::Enumerated(vec![ChoiceOption::Yes, ChoiceOption::No]),
        payload: ChoicePayload::ChooseOptionalTrigger {
            description: "test.question".to_owned(),
        },
    }
}

/// The procedures that check state-based actions again and again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Entry {
    Heartbeat,
    EndTurn,
    EndCombat,
}

const ENTRIES: [Entry; 3] = [Entry::Heartbeat, Entry::EndTurn, Entry::EndCombat];

/// A scheduler at the beginning of combat.
fn in_combat(host: &Host) -> TurnScheduler {
    let order = host.game.turn_order().to_vec();
    let mut turns = TurnScheduler::new(order[0]);
    turns.next_turn(&order, &|_| true, false).unwrap();
    let combat = PlanItem::Segment(Segment::Step(Step::BeginningOfCombat));
    while turns.next_item().unwrap() != combat {}
    turns
}

fn enter(host: &mut Host, c: &mut ChoiceContext<'_>, entry: Entry) -> Result<(), Interrupt> {
    let mut turns = in_combat(host);
    match entry {
        Entry::Heartbeat => settle_before_priority(host, c).map(|_| ()),
        Entry::EndTurn => end_the_turn(host, &mut turns, c).map(|_| ()),
        Entry::EndCombat => end_the_combat_phase(host, &mut turns, c).map(|_| ()),
    }
}

/// Runs `host` through `entry` with a context that answers questions itself.
fn run(mut host: Host, entry: Entry) -> Host {
    let mut c = ChoiceContext::auto_default();
    enter(&mut host, &mut c, entry).unwrap();
    assert_eq!(c.loop_halted, !host.halts.is_empty());
    // The window is cleared, as after the fault of `K_max`.
    let paused = matches!(host.halts.last(), Some(LoopVerdict::StepBudgetExceeded(_)));
    if let (true, Some(detector)) = (paused, &c.loops) {
        assert_eq!((detector.steps(), detector.visited_len()), (0, 0));
    }
    host
}

/// REQ-LOOP-001, REQ-TURN-001, REQ-TURN-003; SRS 12.1 item 5; CR 704.3, 725.1c, 725.2c: with the
/// default limits a run pauses after exactly 10,000 checks, or 500 that create objects.
#[test]
fn req_loop_001_a_run_pauses_at_the_default_limits() {
    assert_eq!(
        (DEFAULT_RUN_CHECKS, DEFAULT_RUN_CREATING_CHECKS),
        (10_000, 500)
    );
    for entry in ENTRIES {
        let host = run(Host::new(|_| QUIET), entry);
        assert_eq!((host.checks, host.halts.len()), (10_000, 1), "{entry:?}");
        let fault = host.fault().unwrap();
        assert!(fault.contains("run_checks=10000 count=10000"), "{fault}");
        // The heartbeat names no place.
        assert_eq!(
            fault.contains(" while "),
            entry != Entry::Heartbeat,
            "{fault}"
        );
        let host = run(Host::new(|_| CREATING), entry);
        assert_eq!((host.checks, host.halts.len()), (500, 1), "{entry:?}");
        let fault = host.fault().unwrap();
        assert!(
            fault.contains("run_creating_checks=500 count=500"),
            "{fault}"
        );
        let place = ["ending the turn", "ending the combat phase"].map(|p| fault.contains(p));
        let expected = [entry == Entry::EndTurn, entry == Entry::EndCombat];
        assert_eq!(place, expected, "{fault}");
    }
}

/// REQ-LOOP-001; CR 704.3: a long run that ends by itself is allowed to finish.
#[test]
fn req_loop_001_a_long_finite_run_settles() {
    for entry in ENTRIES {
        let host = run(Host::new(|n| if n < 9_000 { QUIET } else { IDLE }), entry);
        assert_eq!((host.checks, host.fault()), (9_001, None), "{entry:?}");
    }
}

/// REQ-LOOP-001; CR 704.3: checks that create objects are counted wherever they are in the run,
/// and they count as checks too.
#[test]
fn req_loop_001_a_mixed_run_counts_both() {
    // Every third check creates something.
    let mixed = |n: usize| if n % 3 == 2 { CREATING } else { QUIET };
    for entry in ENTRIES {
        let host = run(Host::new(mixed).limits(100, 5), entry);
        assert_eq!(host.checks, 15);
        let fault = host.fault().unwrap();
        assert!(fault.contains("run_creating_checks=5 count=5:"), "{fault}");
        let host = run(Host::new(mixed).limits(14, 5), entry);
        assert_eq!(host.checks, 14);
        assert!(host.fault().unwrap().contains("run_checks=14 "));
        // Both limits are used up at the same check: the check limit is named.
        let host = run(Host::new(mixed).limits(15, 5), entry);
        assert_eq!(host.checks, 15);
        let fault = host.fault().unwrap();
        assert!(fault.contains("run_checks=15 count=15:"), "{fault}");
    }
}

/// REQ-LOOP-001; CR 704.3: the check that uses a limit up is followed by the pause only if it
/// performed something. One that performs nothing ends the run.
#[test]
fn req_loop_001_the_last_check_may_end_the_run() {
    for entry in ENTRIES {
        let host = run(
            Host::new(|n| if n < 9 { QUIET } else { IDLE }).limits(10, 5),
            entry,
        );
        assert_eq!((host.checks, host.fault()), (10, None), "{entry:?}");
        let host = run(
            Host::new(|n| if n < 10 { QUIET } else { IDLE }).limits(10, 5),
            entry,
        );
        assert_eq!((host.checks, host.halts.len()), (10, 1), "{entry:?}");
        let host = run(
            Host::new(|n| if n < 4 { CREATING } else { IDLE }).limits(10, 5),
            entry,
        );
        assert_eq!((host.checks, host.fault()), (5, None), "{entry:?}");
        let host = run(
            Host::new(|n| if n < 5 { CREATING } else { IDLE }).limits(10, 5),
            entry,
        );
        assert_eq!((host.checks, host.halts.len()), (5, 1), "{entry:?}");
    }
}

/// REQ-LOOP-001, REQ-TURN-001; CR 704.3, 603.3b: a check that performs nothing ends the run, so
/// the counts start again after the triggers are placed.
#[test]
fn req_loop_001_the_placement_of_triggers_begins_a_new_run() {
    // Runs of 9 checks, 4 of which create something, each followed by an idle check.
    let plan = |n: usize| match n % 10 {
        9 => IDLE,
        n if n < 4 => CREATING,
        _ => QUIET,
    };
    let mut host = Host::new(plan).limits(10, 5);
    host.placing = 6;
    let host = run(host, Entry::Heartbeat);
    assert_eq!((host.checks, host.fault()), (70, None));
}

/// REQ-LOOP-001; SRS 12.1 item 5: a question to a player ends the run, and the counts start again
/// from the next check on, also when the answers are replayed.
#[test]
fn req_loop_001_a_question_begins_a_new_run() {
    fn start(
        host: Host,
        entry: Entry,
    ) -> ChoiceSession<
        Host,
        Host,
        impl Fn(&mut Host, &mut ChoiceContext<'_>) -> Result<Host, Interrupt>,
    > {
        ChoiceSession::start(host, move |h: &mut Host, c: &mut ChoiceContext<'_>| {
            enter(h, c, entry)?;
            Ok(h.clone())
        })
        .unwrap()
    }
    let asks_once = |n: usize| if n == 9 { ASKING } else { QUIET };
    let creates = |n: usize| Check {
        creates: true,
        ..if n == 4 { ASKING } else { QUIET }
    };
    for entry in ENTRIES {
        // The question comes in the last check that the limit allows: 10 checks, then 10 more.
        for (host, expected) in [
            (Host::new(asks_once).limits(10, 5), 20),
            (Host::new(creates).limits(100, 5), 10),
        ] {
            let mut session = start(host, entry);
            let id = session.pending().expect("asked").request_id;
            session.submit(id, ChoiceResponse::Yes).unwrap();
            let Status::Done { output, .. } = session.status() else {
                panic!("asked again");
            };
            assert_eq!((output.checks, output.halts.len()), (expected, 1));
        }
        // A run in which each check asks never uses up its budget.
        let mut session = start(Host::new(|_| ASKING).limits(3, 1), entry);
        for _ in 0..20 {
            let id = session.pending().expect("asked").request_id;
            session.submit(id, ChoiceResponse::No).unwrap();
        }
        assert!(session.pending().is_some());
    }
}

/// REQ-LOOP-001, REQ-TURN-003; CR 725.1c: a context that answers for the players asks nobody, so
/// its answers don't end the run.
#[test]
fn req_loop_001_an_automatic_answer_does_not_begin_a_new_run() {
    for entry in ENTRIES {
        let asks = |n: usize| if n < 50 { ASKING } else { IDLE };
        let host = run(Host::new(asks).limits(10, 5), entry);
        assert_eq!((host.checks, host.halts.len()), (10, 1), "{entry:?}");
    }
}

/// REQ-LOOP-001; CR 801.16: when some players leave the game through a loop of theirs, the others
/// begin a new run.
#[test]
fn req_loop_001_a_partial_draw_begins_a_new_run() {
    for entry in ENTRIES {
        for (limits, plan) in [
            ((10, 5), (|_| QUIET) as fn(usize) -> Check),
            ((100, 10), |_| CREATING),
        ] {
            let mut host = Host::new(plan).limits(limits.0, limits.1);
            host.leaves = Some(7);
            let host = run(host, entry);
            assert_eq!((host.checks, host.halts.len()), (17, 1), "{entry:?}");
            assert_eq!(players_in_game(&host), 2);
        }
    }
}

/// REQ-LOOP-001; CR 104.4b; SRS 12.1 items 2 and 5: a draw comes before the budget of the run, and
/// so does a smaller `K_max`.
#[test]
fn req_loop_001_a_draw_and_k_max_come_before_the_run() {
    for entry in ENTRIES {
        // Before the 11th check the position repeats and the limit is used up.
        let mut host = Host::new(|_| QUIET).limits(10, 5);
        host.frozen = 9;
        let host = run(host, entry);
        assert_eq!(host.checks, 10);
        assert!(
            matches!(&host.halts[..], [LoopVerdict::MandatoryLoop(_)]),
            "{entry:?} {:?}",
            host.halts
        );
        // `K_max` = 10 allows 10 checks as well.
        let mut host = Host::new(|_| QUIET);
        host.config = LoopConfig::new(10).ok();
        let host = run(host.limits(10, 5), entry);
        assert_eq!(host.checks, 10);
        assert!(host.fault().unwrap().starts_with("k_max=10 "), "{entry:?}");
    }
}

/// REQ-LOOP-001, REQ-TURN-001, REQ-TURN-003: a host without a loop detector keeps the error of the
/// heartbeat, and has the default budget while the turn or the combat phase ends.
#[test]
fn req_loop_001_a_host_without_a_detector() {
    for entry in ENTRIES {
        for (plan, checks) in [
            ((|_| QUIET) as fn(usize) -> Check, 10_000),
            (|_| CREATING, 500),
        ] {
            let mut host = Host::new(plan);
            host.config = None;
            let mut c = ChoiceContext::auto_default();
            let result = enter(&mut host, &mut c, entry);
            if entry == Entry::Heartbeat {
                assert!(matches!(result, Err(Interrupt::Error(_))));
                assert_eq!((host.checks, host.halts.len()), (MAX_SETTLE_ITERATIONS, 0));
            } else {
                assert!(result.is_ok() && c.loop_halted);
                assert_eq!((host.checks, host.halts.len()), (checks, 1));
            }
        }
    }
}

/// REQ-TURN-003, REQ-LOOP-001; CR 725.1c, 725.2c: if the check leaves nobody in the game, the
/// rest of ending the turn or the combat phase is not done.
#[test]
fn req_turn_003_nothing_more_is_done_without_players() {
    let plan = |_| Check {
        loses_all: true,
        ..IDLE
    };
    let mut c = ChoiceContext::auto_default();
    let mut host = Host::new(plan);
    let mut turns = in_combat(&host);
    let before = turns.clone();
    end_the_turn(&mut host, &mut turns, &mut c).unwrap();
    assert_eq!((host.checks, host.removals), (1, 0));
    assert_eq!(turns, before, "the turn was ended");

    let mut c = ChoiceContext::auto_default();
    let mut host = Host::new(plan);
    let mut turns = in_combat(&host);
    let ended = end_the_combat_phase(&mut host, &mut turns, &mut c).unwrap();
    assert_eq!((ended, host.checks, host.removals), (false, 1, 0));
}

/// REQ-LOOP-001; CR 704.3: a context that has already halted makes no check.
#[test]
fn req_loop_001_a_halted_context_makes_no_check() {
    for entry in ENTRIES {
        let mut host = Host::new(|_| IDLE);
        let mut c = ChoiceContext::auto_default();
        c.loop_halted = true;
        enter(&mut host, &mut c, entry).unwrap();
        assert_eq!((host.checks, host.removals), (0, 0), "{entry:?}");
    }
}

/// REQ-LOOP-001; CR 104.4b, 801.16: after a partial draw the detector sees the position again
/// before the next check.
#[test]
fn req_loop_001_the_position_after_a_partial_draw_is_observed() {
    for entry in ENTRIES {
        // From the 8th check on the position stays the same.
        let mut host = Host::new(|_| QUIET);
        host.leaves = Some(7);
        host.frozen = 7;
        let host = run(host, entry);
        assert_eq!(host.checks, 8, "{entry:?}");
        assert!(
            matches!(&host.halts[..], [LoopVerdict::MandatoryLoop(_)]),
            "{entry:?} {:?}",
            host.halts
        );
    }
}

/// REQ-LOOP-001, REQ-TURN-001; CR 104.4b, 117.4: the heartbeat shows the detector each position
/// with the player who will have priority, not the one who passed last. So a resolution that
/// changes nothing is a loop at the next check.
#[test]
fn req_loop_001_the_heartbeat_observes_the_intended_priority_player() {
    let mut host = Host::new(|_| IDLE);
    host.stack_remains = true;
    host.frozen = 0;
    let mut c = ChoiceContext::auto_default();
    run_heartbeat(&mut host, &mut HeartbeatState::new(), &mut c).unwrap();
    assert_eq!(host.checks, 1);
    assert!(
        matches!(&host.halts[..], [LoopVerdict::MandatoryLoop(_)]),
        "{:?}",
        host.halts
    );
}
