// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The priority-and-SBA heartbeat (REQ-TURN-001, SRS 5.1; CR 117.3-117.5, CR 704.3,
//! CR 603.3b).
//!
//! # Diagram mapping
//!
//! The SRS 5.1 state machine runs whenever a player would receive priority:
//!
//! - **Step 1** (CR 704.3, CR 117.5): [`HeartbeatHost::sba_pass`] performs ONE state-based-action
//!   pass; while it reports [`SbaOutcome::performed`] the pass is repeated (transition T1). A pass
//!   that only *found* something but changed nothing does not repeat (docs/DECISIONS.md "#41
//!   FP-040 — performed means state changed").
//! - **Step 2** (CR 603.3b, T2): when no state-based action was performed,
//!   [`HeartbeatHost::place_triggers`] puts the waiting triggers on the stack in APNAP order. If it
//!   stacked or removed any trigger (CR 603.3c, CR 603.3d: a removed trigger was first put on the
//!   stack), the heartbeat returns to step 1 (T3); an empty placement ends the settle (T4).
//!   [`settle_before_priority`] is steps 1 and 2.
//! - **Step 3** (CR 117.3): the priority player is asked one `PRIORITY_ACTION` request.
//!   - An action (cast, activate, play a land, special action, mana ability) goes to
//!     [`HeartbeatHost::try_take_action`]; the actor keeps priority (CR 117.3c, CR 116.3), the
//!     pass sequence restarts, and the heartbeat returns to step 1 (T5). An action the host
//!     reverses ([`ActionOutcome::RolledBack`], CR 734.1) leaves the game and the pass sequence
//!     unchanged, and the same player is asked again (CR 734.2).
//!   - A pass (CR 117.3d) is recorded as a [`PassRecord`]. If not every player still in the game
//!     has passed in succession, priority moves to the next player in turn order who is still in
//!     the game and step 3 repeats WITHOUT a settle (T6). Otherwise (CR 117.4) the top object of a
//!     non-empty stack resolves through [`HeartbeatHost::resolve_top`], the active player receives
//!     priority (CR 117.3b) and the heartbeat returns to step 1 (T7); with an empty stack the step
//!     or phase ends: [`run_heartbeat`] returns [`HeartbeatOutcome::StepEnds`] with no priority
//!     player (T8).
//!
//! # Pass counting
//!
//! "All players pass in succession" (CR 117.4) is tested against the players still in the game:
//! the heartbeat keeps the set of players who passed since the last action, resolution or step
//! start; a player who left the game no longer counts (docs/DECISIONS.md "#44 FP-043 — Pass
//! counting uses the players still in the game"). [`HeartbeatState::pass_count`] is the size of
//! that set. Every pass is an explicit `PASS_PRIORITY` answer and is logged in
//! [`HeartbeatState::passes`]; there is no yield or auto-pass input (yields are a client
//! convenience, REQ-API-002).
//!
//! # Players who left the game
//!
//! A player who left the game ([`HeartbeatHost::has_left_game`]) is never granted priority,
//! never asked and never counted (CR 800.4j, CR 800.4a). When the active player would receive
//! priority but has left, the next player in turn order who is still in the game receives it
//! (CR 800.4j); APNAP order then starts at that player too. A player who leaves while their
//! actions are collected is not asked (the request is never published). After a departure of
//! the player who would have priority, the CR 117.4 test is applied to the players still in the
//! game before anybody else is asked: if all of them have passed in succession, the top object
//! resolves or the step ends (CR 800.4a, CR 800.4j).
//!
//! # Seams
//!
//! The heartbeat is written against [`HeartbeatHost`]: the stack, resolution, casting,
//! activation, legal-action generation, the waiting-trigger queue and the state-based-action
//! inputs belong to the host. A host's [`HeartbeatHost::sba_pass`] delegates to
//! [`sba_pass_post_batch`], which calls [`sba::perform_all_post_batch`](crate::sba::perform_all_post_batch)
//! with the host's [`PostBatchState`] provider. The heartbeat itself never pushes to or pops
//! from the stack and changes only the priority player
//! ([`GameState::set_priority_player`]).
//!
//! # Out of scope
//!
//! The stack and resolution, casting and activation, legal-action generation, the real-state
//! host (the game-loop integration unit), step and phase sequencing, expiring "until end of
//! step" effects and emptying mana pools when a step ends (CR 500.5: done by the turn sequencer,
//! not here), the procedure of leaving the game (CR 800.4a: the host removes a departed player's
//! objects and waiting triggers), and turn control (CR 724).
//!
//! # Determinism
//!
//! The heartbeat is a pure function of (host, state, answers) (R3, REQ-CORE-001): no clock, no
//! I/O, no global state, ordered containers only, iteration by turn order. Request ids come
//! from [`ChoiceContext::next_request_id`], so a `ChoiceSession` re-run from the same base with
//! the same answers asks the same requests and ends in the same state with the same pass log.

use std::collections::BTreeSet;

use fineprint_base::ids::PlayerId;

use crate::choice::{
    ChoiceContext, ChoiceError, ChoiceOptions, ChoicePayload, ChoiceReason, ChoiceResponse,
    ChoiceType, Interrupt, PendingChoiceRequest, ValidatorContract, ValidatorRule,
};
use crate::events::{EventContext, Phase, Step};
use crate::layers::{ContinuousEffects, LayerEnvironment};
use crate::replacement::{BusInterrupt, ReplacementRegistry};
use crate::sba::{
    LOST_THE_GAME, PostBatchState, SbaEnvironment, SbaOutcome, SbaRegistry, perform_all_post_batch,
};
use crate::state::GameState;
use crate::triggers::TriggerPlacement;

/// The most host calls (state-based-action passes plus trigger placements) one
/// [`settle_before_priority`] makes before it gives up with an error: a guard against a host
/// without a loop detector that never settles (REQ-TURN-001). With a detector, the budget of a
/// run of checks applies instead
/// ([`LoopConfig::run_checks`](crate::loops::LoopConfig::run_checks)).
pub const MAX_SETTLE_ITERATIONS: usize = 10_000;

/// The CR reference of the heartbeat's `PRIORITY_ACTION` request.
const PRIORITY_CR: &str = "CR 117.3";

/// The game as the heartbeat sees it (REQ-TURN-001, SRS 5.1).
///
/// The host owns the stack, resolution, the legal actions, the waiting-trigger queue and the
/// state-based-action inputs; the heartbeat drives them in the order of the SRS 5.1 diagram.
/// Every method must be a deterministic function of the host and the answers (R3): a
/// `ChoiceSession` re-runs the heartbeat from its base state after every accepted answer.
pub trait HeartbeatHost {
    /// REQ-LOOP-001. Only hosts able to describe the whole position participate.
    fn loop_config(&self) -> Option<crate::loops::LoopConfig> {
        None
    }
    /// Non-monotonic rules state beyond GameState, in canonical order.
    fn loop_components(&self) -> crate::loops::LoopComponents {
        Default::default()
    }
    /// Live object addresses in canonical zone order, for dense ranks.
    fn loop_objects(&self) -> Vec<fineprint_base::ids::ObjectId> {
        Vec::new()
    }
    /// REQ-LOOP-001. The exact counts that [`HeartbeatHost::loop_components`] caps, by what is
    /// counted: a position with fewer left than before is no repeat.
    fn loop_reserves(&self) -> std::collections::BTreeMap<Vec<u8>, u64> {
        Default::default()
    }
    /// REQ-LOOP-001; CR 104.4b, 704.3. Judges a run of consecutive checks of state-based actions
    /// in which only numbers grow: called at each check whose position did not repeat, with the
    /// memory of the run, the next request id and the step of the loop detector. The draw, if
    /// this check starts from the position of an earlier one apart from numbers that nothing
    /// reads. A host that can't show that answers `None`, which is always right: the chain then
    /// goes on until it ends or a budget is spent.
    fn loop_growth(
        &self,
        _run: &mut crate::loops::GrowthRun,
        _request: u64,
        _step: u64,
    ) -> Option<crate::loops::LoopDraw> {
        None
    }
    /// Apply a draw or pause. A budget fault is never a game result.
    fn loop_halt(&mut self, _verdict: crate::loops::LoopVerdict) {}

    /// Apply any host checkpoint for this decision before deriving the menu.
    fn before_decision(&mut self, _request: u64) {}

    /// The game state: turn order, active player, player designations.
    fn game(&self) -> &GameState;

    /// Write access to the game state. The heartbeat only calls
    /// [`GameState::set_priority_player`] through it.
    fn game_mut(&mut self) -> &mut GameState;

    /// The current phase and step, copied into each [`PassRecord`]. Default: `(None, None)`.
    fn phase_and_step(&self) -> (Option<Phase>, Option<Step>) {
        (None, None)
    }

    /// Whether `player` has left the game (CR 800.4j). Default: `player` is not a player of
    /// [`HeartbeatHost::game`], or has the [`LOST_THE_GAME`] designation.
    fn has_left_game(&self, player: PlayerId) -> bool {
        self.game()
            .player(player)
            .is_none_or(|p| p.designation(LOST_THE_GAME).is_some())
    }

    /// Step 1 (CR 704.3): ONE state-based-action pass, all applicable actions simultaneously as
    /// one event. The standard body is [`sba_pass_post_batch`]. A [`BusInterrupt::Pending`]
    /// suspends the heartbeat; on an error the host must be unchanged.
    ///
    /// # Errors
    /// Whatever the pass returns.
    fn sba_pass(&mut self, choices: &mut ChoiceContext<'_>) -> Result<SbaOutcome, BusInterrupt>;

    /// REQ-LOOP-001. Whether the last [`HeartbeatHost::sba_pass`] created an object: a token, a
    /// copy of a spell, ability or card, or a conjured, duplicated or drafted card. An object
    /// that only changed zones is not new (docs/DECISIONS.md "#409", "What counts as an object").
    /// A run of consecutive checks may hold fewer of these
    /// ([`LoopConfig::run_creating_checks`](crate::loops::LoopConfig::run_creating_checks)).
    /// Default: `false`.
    fn check_created_objects(&self) -> bool {
        false
    }

    /// Step 2 (CR 603.3b): take the waiting triggers and put them on the stack, the players in
    /// `apnap` order (each player in the game exactly once). The standard body is
    /// [`triggers::place_triggers`](crate::triggers::place_triggers) over the host's queue.
    ///
    /// # Errors
    /// Whatever the placement returns.
    fn place_triggers(
        &mut self,
        apnap: &[PlayerId],
        choices: &mut ChoiceContext<'_>,
    ) -> Result<TriggerPlacement, Interrupt>;

    /// Whether the stack is empty.
    fn stack_is_empty(&self) -> bool;

    /// Resolves the top object of the stack (CR 117.4). Called only when the stack is not
    /// empty.
    ///
    /// # Errors
    /// Whatever resolution returns (a pending choice or a failure).
    fn resolve_top(&mut self, choices: &mut ChoiceContext<'_>) -> Result<(), Interrupt>;

    /// Every legal non-pass action of `player` (who has priority), each as the exact
    /// [`ChoiceResponse`] that takes it (`PLAY_LAND`, `INITIATE_CAST`, `ACTIVATE`,
    /// `SPECIAL_ACTION`), in a deterministic order.
    fn priority_actions(&self, player: PlayerId) -> Vec<ChoiceResponse>;

    /// Takes `action`, one of [`HeartbeatHost::priority_actions`] for `player`, through the
    /// transaction pipeline (SRS 7). Spells and abilities go on the stack here; mana abilities
    /// and special actions do not use the stack (CR 605.3b, CR 116.1).
    ///
    /// # Errors
    /// Whatever the action returns (a pending choice or a failure).
    fn take_action(
        &mut self,
        player: PlayerId,
        action: &ChoiceResponse,
        choices: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt>;

    /// Takes `action` like [`HeartbeatHost::take_action`], and reports whether it was taken or
    /// reversed (REQ-TURN-001, REQ-CORE-005). CR 734.1: "If a player takes an illegal action or
    /// starts to take an action but can't legally complete it, the entire action is reversed";
    /// a host whose transaction pipeline rolls the action back returns
    /// [`ActionOutcome::RolledBack`] with the game state as it was before the action was
    /// proposed (CR 601.2). The heartbeat then gives priority back to the same player
    /// (CR 734.2: "the player who had priority retains it and may take another action or
    /// pass"). An `Err` is still propagated unchanged.
    ///
    /// Default: [`HeartbeatHost::take_action`], then [`ActionOutcome::Taken`].
    ///
    /// # Errors
    /// Whatever the action returns (a pending choice or a failure).
    fn try_take_action(
        &mut self,
        player: PlayerId,
        action: &ChoiceResponse,
        choices: &mut ChoiceContext<'_>,
    ) -> Result<ActionOutcome, Interrupt> {
        self.take_action(player, action, choices)?;
        Ok(ActionOutcome::Taken)
    }
}

/// What became of one priority action (REQ-TURN-001, REQ-CORE-005; CR 734.1, CR 734.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionOutcome {
    /// The action was taken: the actor keeps priority and the pass sequence restarts
    /// (CR 117.3c, CR 117.4).
    Taken,
    /// The action could not be completed and was reversed with the game state unchanged
    /// (CR 734.1, CR 601.2): the player who had priority retains it (CR 734.2) and the pass
    /// sequence is unchanged (docs/DECISIONS.md "Gate 06-turn F44 — Rolled-back cast keeps
    /// priority").
    RolledBack,
}

/// How one pass ended (REQ-TURN-001, CR 117.3d, CR 117.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PassResult {
    /// Not every player still in the game has passed: priority moved to `to`, the next player
    /// in turn order who is still in the game (CR 117.3d).
    PriorityMoved {
        /// The player who receives priority.
        to: PlayerId,
    },
    /// Every player still in the game passed in succession and the stack was not empty: the
    /// top object resolved (CR 117.4).
    TopResolved,
    /// Every player still in the game passed in succession with an empty stack: the step or
    /// phase ends (CR 117.4).
    StepEnds,
}

/// One explicit pass (REQ-TURN-001; SRS 5.1: every pass is recorded so a replay never depends
/// on client yield settings).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PassRecord {
    /// The 0-based position of this pass over the life of the [`HeartbeatState`].
    pub sequence: u64,
    /// The turn number when the pass was made.
    pub turn_number: u64,
    /// The phase, from [`HeartbeatHost::phase_and_step`].
    pub phase: Option<Phase>,
    /// The step, from [`HeartbeatHost::phase_and_step`].
    pub step: Option<Step>,
    /// The player who passed.
    pub player: PlayerId,
    /// [`HeartbeatState::pass_count`] right after this pass.
    pub pass_count: usize,
    /// The number of players still in the game at the pass.
    pub players_in_game: usize,
    /// Whether the stack was empty at the pass.
    pub stack_empty: bool,
    /// What the pass led to.
    pub result: PassResult,
}

/// The heartbeat's own state (REQ-TURN-001): the players who passed in succession and the pass
/// log. It lives next to the host in a `ChoiceSession`'s state.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HeartbeatState {
    /// The players still in the game who passed since the last action, resolution or step
    /// start (ascending ids).
    passed: BTreeSet<PlayerId>,
    /// Every pass, oldest first.
    passes: Vec<PassRecord>,
}

impl HeartbeatState {
    /// An empty state: no pass counted, an empty log.
    #[must_use]
    pub fn new() -> HeartbeatState {
        HeartbeatState::default()
    }

    /// PassCount (SRS 5.1): the number of players still in the game who passed in succession
    /// since the last action, resolution or step start, as of the heartbeat's last look at the
    /// game (CR 117.4; docs/DECISIONS.md "#44 FP-043 — Pass counting uses the players still in
    /// the game").
    #[must_use]
    pub fn pass_count(&self) -> usize {
        self.passed.len()
    }

    /// Every pass ever recorded through this state, oldest first.
    #[must_use]
    pub fn passes(&self) -> &[PassRecord] {
        &self.passes
    }

    /// Forgets the passes of players who left the game (CR 800.4j: they are skipped).
    fn forget_departed<H: HeartbeatHost + ?Sized>(&mut self, host: &H) {
        self.passed.retain(|&p| !host.has_left_game(p));
    }
}

/// How [`run_heartbeat`] ended (REQ-TURN-001).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeartbeatOutcome {
    /// Every player still in the game passed in succession with an empty stack: the current
    /// step or phase ends (CR 117.4). The priority player is `None`; the turn sequencer expires
    /// "until end of step" effects and empties mana pools (CR 500.5).
    StepEnds,
    /// No player is in the game; nobody was asked. The priority player is `None`.
    NoPlayerInGame,
}

/// What one [`settle_before_priority`] did (REQ-TURN-001).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SettleReport {
    /// The number of state-based-action passes made (step 1 calls).
    pub sba_passes: usize,
    /// The number of triggers put on the stack (step 2), removed triggers not included.
    pub triggers_stacked: usize,
}

/// The state-based-action inputs of one heartbeat step 1 (REQ-TURN-001, REQ-SBA-001): the
/// arguments of [`sba::perform_all_post_batch`](crate::sba::perform_all_post_batch) except the
/// choice context.
pub struct SbaStage<'a, 'c> {
    /// The state-based-action registry.
    pub registry: &'a SbaRegistry,
    /// The event context of the game.
    pub ctx: &'a mut EventContext<'c>,
    /// The replacement registry.
    pub replacements: &'a mut ReplacementRegistry,
    /// The continuous effects (before the pass).
    pub effects: &'a ContinuousEffects,
    /// The layer environment (before the pass).
    pub layer_env: &'a dyn LayerEnvironment,
    /// The host's state-based-action environment.
    pub env: &'a mut dyn SbaEnvironment,
    /// The provider of the layer inputs and the read-only protector view of the state after the
    /// batch (docs/DECISIONS.md "Gate 02-state-objects R3c").
    pub post_batch: PostBatchState<'a>,
}

/// One state-based-action pass for heartbeat step 1 (REQ-TURN-001, REQ-SBA-001; CR 704.3: "the
/// game checks for any of the listed conditions for state-based actions, then performs all
/// applicable state-based actions simultaneously as a single event").
///
/// This is the standard body of a host's [`HeartbeatHost::sba_pass`]: a host delegates to it
/// with its [`SbaStage`]. It calls
/// [`sba::perform_all_post_batch`](crate::sba::perform_all_post_batch) with the caller's
/// [`PostBatchState`] provider, never `perform_all` or `perform_all_relayered`, so the protector
/// request of a retained battle sees the state after the batch.
///
/// # Errors
/// As [`sba::perform_all_post_batch`](crate::sba::perform_all_post_batch): a pending choice or a
/// bus failure, with every component restored.
pub fn sba_pass_post_batch(
    stage: SbaStage<'_, '_>,
    choices: &mut ChoiceContext<'_>,
) -> Result<SbaOutcome, BusInterrupt> {
    let SbaStage {
        registry,
        ctx,
        replacements,
        effects,
        layer_env,
        env,
        post_batch,
    } = stage;
    perform_all_post_batch(
        registry,
        ctx,
        replacements,
        effects,
        layer_env,
        env,
        choices,
        post_batch,
    )
}

/// The number of players still in the game (REQ-TURN-001, CR 800.4j: players who left are
/// skipped).
pub fn players_in_game<H: HeartbeatHost + ?Sized>(host: &H) -> usize {
    host.game()
        .turn_order()
        .iter()
        .filter(|&&p| !host.has_left_game(p))
        .count()
}

/// The next player after `after` in turn order (wrapping) who is still in the game
/// (REQ-TURN-001; CR 117.3d, CR 800.4a: "priority passes to the next player in turn order who's
/// still in the game").
///
/// `after` may itself have left the game; it is returned only when it is the only player still
/// in the game. If `after` is not in the turn order, the first player in turn order who is still
/// in the game. `None` if no player is in the game.
pub fn next_player_in_turn_order<H: HeartbeatHost + ?Sized>(
    host: &H,
    after: PlayerId,
) -> Option<PlayerId> {
    let order = host.game().turn_order();
    let Some(seat) = order.iter().position(|&p| p == after) else {
        return first_in_game(host);
    };
    let n = order.len();
    (1..=n)
        .filter_map(|i| order.get((seat + i) % n).copied())
        .find(|&p| !host.has_left_game(p))
}

/// The first player in turn order who is still in the game.
fn first_in_game<H: HeartbeatHost + ?Sized>(host: &H) -> Option<PlayerId> {
    host.game()
        .turn_order()
        .iter()
        .copied()
        .find(|&p| !host.has_left_game(p))
}

/// The player who receives priority when "the active player" would (CR 117.3a, CR 117.3b): the
/// active player if still in the game; if the active player has left, the next player in turn
/// order after their seat who is still in the game (CR 800.4j); with no active player, the first
/// player in turn order who is still in the game (docs/DECISIONS.md "#44 FP-043 — Priority start
/// when the active player has left or is absent"). `None` if no player is in the game.
fn active_or_next<H: HeartbeatHost + ?Sized>(host: &H) -> Option<PlayerId> {
    match host.game().turn().active_player() {
        Some(a) if !host.has_left_game(a) => Some(a),
        Some(a) => next_player_in_turn_order(host, a),
        None => first_in_game(host),
    }
}

/// The players still in the game in APNAP order (CR 603.3b): starting at [`active_or_next`],
/// then turn order, each once.
fn apnap_order<H: HeartbeatHost + ?Sized>(host: &H) -> Vec<PlayerId> {
    let Some(start) = active_or_next(host) else {
        return Vec::new();
    };
    let order = host.game().turn_order();
    let n = order.len();
    let seat = order.iter().position(|&p| p == start).unwrap_or(0);
    (0..n)
        .filter_map(|i| order.get((seat + i) % n).copied())
        .filter(|&p| !host.has_left_game(p))
        .collect()
}

/// The error of a protocol misuse or a failed state write.
fn procedure_error(message: String) -> Interrupt {
    Interrupt::Error(ChoiceError::Procedure(message))
}

/// Counts one host call of the settle loop against [`MAX_SETTLE_ITERATIONS`].
fn tick(iterations: &mut usize) -> Result<(), Interrupt> {
    *iterations += 1;
    if *iterations > MAX_SETTLE_ITERATIONS {
        return Err(procedure_error(format!(
            "heartbeat: state-based actions and triggers did not settle within \
             MAX_SETTLE_ITERATIONS ({MAX_SETTLE_ITERATIONS}) passes and placements"
        )));
    }
    Ok(())
}

/// Steps 1 and 2 of the heartbeat (REQ-TURN-001; CR 117.5, CR 704.3, CR 603.3b).
///
/// CR 117.5: "Each time a player would get priority, the game first performs all applicable
/// state-based actions as a single event ..., then repeats this process until no state-based
/// actions are performed. Then triggered abilities are put on the stack ... These steps repeat
/// in order until no further state-based actions are performed and no abilities trigger."
///
/// Step 1 repeats [`HeartbeatHost::sba_pass`] while it reports `performed` (findings alone do
/// not repeat). Step 2 calls [`HeartbeatHost::place_triggers`] with the players still in the
/// game in APNAP order; a placement that stacked or removed any trigger returns to step 1
/// (CR 603.3c, CR 603.3d: a removed trigger was put on the stack first), an empty placement ends
/// the settle. With no player in the game, the settle ends after step 1 without a placement.
///
/// If the host has a loop detector, the settle also ends when the detector finds a mandatory
/// loop (CR 104.4b) or a budget is used up (SRS 12.1 item 5): `K_max`, or that of a run of
/// consecutive checks. The host hears of it through [`HeartbeatHost::loop_halt`].
///
/// # Errors
/// Any interrupt of the host (propagated unchanged; a [`BusInterrupt`] becomes the matching
/// [`Interrupt`]), or [`ChoiceError::Procedure`] when a host without a loop detector would
/// need more than [`MAX_SETTLE_ITERATIONS`] calls.
pub fn settle_before_priority<H: HeartbeatHost + ?Sized>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
) -> Result<SettleReport, Interrupt> {
    settle_for(host, choices, None)
}

/// What the loop detector says about the position before a check of state-based actions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Observed {
    /// Go on with the check.
    Continue,
    /// Some players left the game through a loop of theirs: observe again.
    Restart,
    /// The game is drawn or the match pauses.
    Halted,
    /// The host has no loop detector, because the game is over or it plays no live match.
    NoDetector,
}

/// Shows the present position to the loop detector (REQ-LOOP-001; CR 104.4b), as if `intended`
/// had priority, and applies its verdict. `run` is the memory of the present run of consecutive
/// checks, in which a number may grow without end (docs/DECISIONS.md "#422 — Endless chains of
/// state-based actions").
pub(super) fn observe_loop<H: HeartbeatHost + ?Sized>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    intended: Option<PlayerId>,
    run: &mut crate::loops::GrowthRun,
) -> Result<Observed, Interrupt> {
    use crate::loops::{LoopDetector, LoopVerdict};
    let Some(config) = host.loop_config() else {
        return Ok(Observed::NoDetector);
    };
    let detector = choices
        .loops
        .get_or_insert_with(|| LoopDetector::new(config));
    detector.set_objects(host.loop_objects());
    detector.set_reserves(host.loop_reserves());
    let components = host.loop_components();
    // The previous passer is not the next holder. Normalize on
    // a snapshot so nobody gains priority during settlement.
    let projection;
    let game = if intended.is_some() && host.game().turn().priority_player() != intended {
        let mut g = host.game().clone();
        g.set_priority_player(intended)
            .map_err(|e| procedure_error(e.to_string()))?;
        projection = g;
        &projection
    } else {
        host.game()
    };
    let mut verdict = detector
        .observe(game, &components)
        .map_err(|e| procedure_error(e.to_string()))?;
    if verdict == LoopVerdict::Continue {
        let request = choices.next_request_id().get();
        // The step that `observe` has just recorded.
        let step = choices
            .loops
            .as_ref()
            .map_or(0, |d| d.steps().saturating_sub(1));
        match host.loop_growth(run, request, step) {
            None => return Ok(Observed::Continue),
            Some(draw) => verdict = LoopVerdict::MandatoryLoop(draw),
        }
    }
    let remaining = players_in_game(host);
    host.loop_halt(verdict);
    // CR 801.16. The mandatory loop may involve only a
    // subset of seats. Restart settlement after their exit.
    let survivors = players_in_game(host);
    if survivors > 1 && survivors < remaining {
        if let Some(detector) = choices.loops.as_mut() {
            detector.reset();
        }
        *run = Default::default();
        return Ok(Observed::Restart);
    }
    choices.loop_halted = true;
    Ok(Observed::Halted)
}

/// Whose checks [`run_of_checks`] makes.
pub(super) enum Checks<'a> {
    /// The heartbeat's, before `intended` gets priority.
    Heartbeat {
        /// The player who will have priority.
        intended: Option<PlayerId>,
        /// The host calls of this settlement so far, for a host without a loop detector.
        iterations: &'a mut usize,
    },
    /// Those of an effect that is "ending the turn" or "ending the combat phase" (CR 725.1c,
    /// CR 725.2c).
    Ending(&'a str),
}

/// One run of checks of state-based actions. CR 704.3: "If any state-based actions are performed
/// as a result of a check, the check is repeated". Adds the checks made to `passes` and returns
/// true once a check performed nothing, false if the game is drawn or the match pauses.
///
/// Before each check the loop detector sees the position (CR 104.4b); then the budget of the run
/// is judged (SRS 12.1 item 5; docs/DECISIONS.md "#436 — A budget for a run of
/// state-based-action checks"). Its limits are those of the detector. Without a detector the
/// heartbeat fails after [`MAX_SETTLE_ITERATIONS`] host calls, and an effect that ends the turn
/// or the phase has the default budget.
pub(super) fn run_of_checks<H: HeartbeatHost + ?Sized>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    mut checks: Checks<'_>,
    passes: &mut usize,
) -> Result<bool, Interrupt> {
    use crate::loops::{CheckRun, GrowthRun, LoopVerdict};
    let (intended, what) = match &checks {
        Checks::Heartbeat { intended, .. } => (*intended, None),
        Checks::Ending(what) => (None, Some(*what)),
    };
    let mut growth = GrowthRun::default();
    let mut run = CheckRun::default();
    loop {
        if choices.loop_halted {
            return Ok(false);
        }
        match (
            observe_loop(host, choices, intended, &mut growth)?,
            &mut checks,
        ) {
            (Observed::Halted, _) => return Ok(false),
            (Observed::Restart, _) => {
                run = CheckRun::default();
                continue;
            }
            (Observed::NoDetector, Checks::Heartbeat { iterations, .. }) => tick(iterations)?,
            (Observed::NoDetector, Checks::Ending(_)) | (Observed::Continue, _) => {
                let limits = choices.loops.as_ref().map(|d| d.config());
                // An answer that no player gave doesn't end the run.
                let request = choices
                    .asks_players()
                    .then(|| choices.next_request_id().get());
                if let Some(fault) = run.before_check(limits.unwrap_or_default(), request, what) {
                    if let Some(detector) = choices.loops.as_mut() {
                        detector.reset();
                    }
                    host.loop_halt(LoopVerdict::StepBudgetExceeded(fault));
                    choices.loop_halted = true;
                    return Ok(false);
                }
            }
        }
        let outcome = host.sba_pass(choices).map_err(Interrupt::from)?;
        *passes += 1;
        if !outcome.performed {
            return Ok(true);
        }
        run.performed(host.check_created_objects());
    }
}

/// REQ-ING-010. Finish the state-based checks of an isolated spell
/// resolution while the live host still owns the replacement effects.
/// Trigger placement and priority remain the caller's responsibility.
pub(crate) fn check_after_resolution<H: HeartbeatHost + ?Sized>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
) -> Result<bool, Interrupt> {
    // CR 725.1c. An instruction can have run its own entire check
    // before resolution completed. The exit of that run is not the
    // start of a repeating cycle. Start a fresh detector for this run
    // while preserving any actual halt and the configured limits.
    if let Some(detector) = choices.loops.as_mut() {
        detector.reset();
    }
    run_of_checks(
        host,
        choices,
        Checks::Heartbeat {
            intended: None,
            iterations: &mut 0,
        },
        &mut 0,
    )
}

fn settle_for<H: HeartbeatHost + ?Sized>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    intended: Option<PlayerId>,
) -> Result<SettleReport, Interrupt> {
    let mut report = SettleReport::default();
    let mut iterations = 0usize;
    loop {
        // Step 1, CR 704.3 (T1); once a check performed nothing go to step 2 (T2). Each round
        // begins a new run.
        let checks = Checks::Heartbeat {
            intended,
            iterations: &mut iterations,
        };
        if !run_of_checks(host, choices, checks, &mut report.sba_passes)? {
            return Ok(report);
        }
        // Step 2, CR 603.3b: "each player, in APNAP order, puts ... triggered abilities they
        // control on the stack ... Then the game once again checks for and performs
        // state-based actions".
        let apnap = apnap_order(host);
        if apnap.is_empty() {
            return Ok(report);
        }
        if host.loop_config().is_none() {
            tick(&mut iterations)?;
        }
        let placement = host.place_triggers(&apnap, choices)?;
        report.triggers_stacked += placement.stacked.len();
        // CR 603.3c, CR 603.3d: a removed trigger went on the stack first, so it counts as
        // processed (T3); only an empty placement goes on to step 3 (T4).
        if placement.stacked.is_empty() && placement.removed.is_empty() {
            return Ok(report);
        }
    }
}

/// Sets the priority player through the host's game state.
fn set_priority<H: HeartbeatHost + ?Sized>(
    host: &mut H,
    player: Option<PlayerId>,
) -> Result<(), Interrupt> {
    host.game_mut()
        .set_priority_player(player)
        .map_err(|e| procedure_error(format!("heartbeat: cannot set the priority player: {e}")))
}

/// What one priority request produced.
enum Asked {
    /// The player answered.
    Answer(ChoiceResponse),
    /// The player left the game while their actions were collected, before the request was
    /// published: nobody was asked (CR 800.4a).
    Left,
}

/// Step 3 (CR 117.3): one `PRIORITY_ACTION` request of `player`.
fn ask_priority<H: HeartbeatHost + ?Sized>(
    host: &mut H,
    player: PlayerId,
    choices: &mut ChoiceContext<'_>,
) -> Result<Asked, Interrupt> {
    host.before_decision(choices.next_request_id().get());
    let actions = host.priority_actions(player);
    // CR 800.4a: a player who left the game while their actions were collected is not asked;
    // "priority passes to the next player in turn order who's still in the game".
    if host.has_left_game(player) {
        return Ok(Asked::Left);
    }
    // A priority menu may expose a card id from hand or face-down exile. Keep the
    // menu private even when empty so its visibility cannot signal a playable card.
    let request = PendingChoiceRequest {
        request_id: choices.next_request_id(),
        chooser: player,
        choice_type: ChoiceType::PriorityAction,
        reason: ChoiceReason {
            cr: PRIORITY_CR.to_owned(),
            source: None,
        },
        min: 1,
        max: 1,
        hidden: true,
        reveal_to: vec![player],
        default_on_timeout: ChoiceResponse::PassPriority,
        // docs/DECISIONS.md "#28 FP-027 — Payloads and responses of the procedure-raised types":
        // the payload carries every legal answer.
        options: ChoiceOptions::Validator(ValidatorContract {
            min: 1,
            max: 1,
            rule: ValidatorRule::Payload,
        }),
        payload: ChoicePayload::PriorityAction {
            can_pass: true,
            can_propose_shortcut: choices.supports_shortcuts,
            actions: actions.clone(),
        },
    };
    let response = if choices.shortcut_passes > 0 {
        choices.shortcut_passes -= 1;
        ChoiceResponse::PassPriority
    } else {
        choices.ask(request)?
    };
    // R12: the session validated the answer; never trust it blindly anyway.
    if response != ChoiceResponse::PassPriority && !actions.contains(&response) {
        return Err(procedure_error(format!(
            "heartbeat: {} is not a legal priority answer",
            response.wire_name()
        )));
    }
    Ok(Asked::Answer(response))
}

/// CR 117.4: the top object resolves, the pass sequence restarts, and the player who receives
/// priority next is returned (CR 117.3b: the active player; CR 800.4j: or the next player in
/// turn order still in the game). `None` if no player is in the game (the priority player is
/// then cleared).
fn resolve_and_restart<H: HeartbeatHost + ?Sized>(
    host: &mut H,
    state: &mut HeartbeatState,
    choices: &mut ChoiceContext<'_>,
) -> Result<Option<PlayerId>, Interrupt> {
    // T7, CR 117.4: "the spell or ability on top of the stack resolves".
    host.resolve_top(choices)?;
    state.passed.clear();
    // CR 117.3b: "The active player receives priority after a spell or ability (other than a
    // mana ability) resolves." CR 800.4j: or the next player.
    let next = active_or_next(host);
    if next.is_none() {
        set_priority(host, None)?;
    }
    Ok(next)
}

/// Runs the priority heartbeat for one step (REQ-TURN-001, SRS 5.1; CR 117.3-117.5, CR 704.3,
/// CR 603.3b, CR 800.4j).
///
/// Entry: PassCount is reset (a new step starts a new count; the pass log keeps growing). The
/// active player is the first to receive priority (CR 117.3a); if they have left the game, the
/// next player in turn order who is still in the game (CR 800.4j). Then, in a loop: settle
/// (steps 1 and 2, [`settle_before_priority`]); grant priority (step 3) by setting the priority
/// player and asking one `PRIORITY_ACTION` request; on an action, the actor keeps priority,
/// PassCount is reset and the loop returns to step 1 (CR 117.3c, CR 116.3); on a pass, the pass
/// is recorded and priority moves on (CR 117.3d) or, once every player still in the game has
/// passed in succession (CR 117.4), the top object resolves and the active player receives
/// priority (CR 117.3b), or with an empty stack the step ends.
///
/// # Errors
/// [`Interrupt::Pending`] (a player must decide: a `PRIORITY_ACTION` or a request raised by the
/// host), any host error, or [`ChoiceError::Procedure`] when the priority player cannot be set,
/// the settle does not converge, or an answer is not a legal priority answer.
pub fn run_heartbeat<H: HeartbeatHost + ?Sized>(
    host: &mut H,
    state: &mut HeartbeatState,
    choices: &mut ChoiceContext<'_>,
) -> Result<HeartbeatOutcome, Interrupt> {
    // A new step starts a new pass sequence.
    choices.loops = None;
    state.passed.clear();
    // CR 117.3a, CR 800.4j: the active player, or the next player still in the game.
    let Some(intended) = active_or_next(host) else {
        set_priority(host, None)?;
        return Ok(HeartbeatOutcome::NoPlayerInGame);
    };
    continue_heartbeat(host, state, choices, intended, true)
}

/// CR 117.3. A resumed grant has already settled and must retain the pass count.
pub(super) fn continue_heartbeat<H: HeartbeatHost + ?Sized>(
    host: &mut H,
    state: &mut HeartbeatState,
    choices: &mut ChoiceContext<'_>,
    mut intended: PlayerId,
    mut settle: bool,
) -> Result<HeartbeatOutcome, Interrupt> {
    loop {
        // CR 725.1c, CR 725.2c. Ending has already settled SBAs without
        // placing triggers. Do not start another settle or priority grant.
        if choices.segment_ended() {
            state.passed.clear();
            set_priority(host, None)?;
            return Ok(HeartbeatOutcome::StepEnds);
        }
        // Steps 1 and 2 (CR 117.5).
        if settle {
            settle_for(host, choices, Some(intended))?;
        }
        if choices.loop_halted {
            set_priority(host, None)?;
            return Ok(HeartbeatOutcome::NoPlayerInGame);
        }
        settle = true;
        state.forget_departed(host);
        let mut player = intended;
        // Step 3, repeated without a settle while passes move priority on (T6).
        'grant: loop {
            // CR 800.4a: "If the player who left the game had priority at the time they left,
            // priority passes to the next player in turn order who's still in the game."
            if host.has_left_game(player) {
                state.forget_departed(host);
                let in_game = players_in_game(host);
                if in_game == 0 {
                    set_priority(host, None)?;
                    return Ok(HeartbeatOutcome::NoPlayerInGame);
                }
                // CR 117.4 applied to the players still in the game (CR 800.4j: "the top object
                // on the stack resolves, or the phase or step ends, whichever is appropriate"):
                // if every one of them has passed in succession, nobody is asked again and no
                // pass is recorded (docs/DECISIONS.md "Gate 06-turn F45 — Departure and the
                // pass log").
                if state.pass_count() >= in_game {
                    if host.stack_is_empty() {
                        // T8, CR 117.4.
                        set_priority(host, None)?;
                        return Ok(HeartbeatOutcome::StepEnds);
                    }
                    match resolve_and_restart(host, state, choices)? {
                        Some(next) => intended = next,
                        None => return Ok(HeartbeatOutcome::NoPlayerInGame),
                    }
                    break 'grant;
                }
                match next_player_in_turn_order(host, player) {
                    Some(next) => player = next,
                    None => {
                        set_priority(host, None)?;
                        return Ok(HeartbeatOutcome::NoPlayerInGame);
                    }
                }
            }
            set_priority(host, Some(player))?;
            let response = match ask_priority(host, player, choices)? {
                Asked::Answer(response) => response,
                // CR 800.4a: the player left before the request was published (F43).
                Asked::Left => continue 'grant,
            };
            if host.has_left_game(player) {
                // CR 800.4a: the player left while deciding (a host that models leaving at any
                // time); their answer is moot and priority passes on at the top of the loop.
                continue 'grant;
            }
            if response != ChoiceResponse::PassPriority {
                // T5, CR 117.3c: "If a player has priority when they cast a spell, activate an
                // ability, or take a special action, that player receives priority afterward."
                // CR 116.3, CR 605.3b: special actions and mana abilities too; any action ends
                // the pass sequence (CR 117.4: "without taking any actions in between").
                match host.try_take_action(player, &response, choices)? {
                    ActionOutcome::Taken => {
                        state.passed.clear();
                        intended = crate::format::paired::primary(host.game(), player);
                        break 'grant;
                    }
                    // CR 734.2: "the player who had priority retains it and may take another
                    // action or pass". CR 734.1, CR 601.2: the game is as it was before the
                    // action was proposed, so there is nothing to settle and the pass sequence
                    // is unchanged (docs/DECISIONS.md "Gate 06-turn F44 — Rolled-back cast keeps
                    // priority").
                    ActionOutcome::RolledBack => continue 'grant,
                }
            }
            // CR 117.3d: "If a player has priority and chooses not to take any actions, that
            // player passes."
            state.passed.insert(player);
            state.forget_departed(host);
            let in_game = players_in_game(host);
            let count = state.pass_count();
            let stack_empty = host.stack_is_empty();
            let result = if count < in_game {
                // CR 117.3d: "Then the next player in turn order receives priority."
                match next_player_in_turn_order(host, player) {
                    Some(to) => PassResult::PriorityMoved { to },
                    None => {
                        return Err(procedure_error(
                            "heartbeat: no next player in turn order after a pass".to_owned(),
                        ));
                    }
                }
            } else if stack_empty {
                PassResult::StepEnds
            } else {
                PassResult::TopResolved
            };
            let (phase, step) = host.phase_and_step();
            state.passes.push(PassRecord {
                sequence: u64::try_from(state.passes.len()).unwrap_or(u64::MAX),
                turn_number: host.game().turn().turn_number(),
                phase,
                step,
                player,
                pass_count: count,
                players_in_game: in_game,
                stack_empty,
                result,
            });
            match result {
                PassResult::PriorityMoved { to } => player = to,
                PassResult::TopResolved => {
                    // T7, CR 117.4, CR 117.3b.
                    match resolve_and_restart(host, state, choices)? {
                        Some(next) => intended = next,
                        None => return Ok(HeartbeatOutcome::NoPlayerInGame),
                    }
                    break 'grant;
                }
                PassResult::StepEnds => {
                    // T8, CR 117.4: "if the stack is empty, the phase or step ends." CR 500.5
                    // belongs to the turn sequencer.
                    set_priority(host, None)?;
                    return Ok(HeartbeatOutcome::StepEnds);
                }
            }
        }
    }
}
