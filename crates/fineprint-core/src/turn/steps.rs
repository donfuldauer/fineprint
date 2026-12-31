// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The turn sequencer: phases, steps and the turn-based actions outside combat (REQ-TURN-002,
//! SRS 5.2; CR 500-505, CR 514, CR 703).
//!
//! # Structure
//!
//! [`run_turn`] takes one turn through the five phases in order (CR 500.1): beginning,
//! precombat main, combat, postcombat main and ending. [`run_phase`] runs one phase: the phase
//! boundary work and every [`Segment`] of [`segments_of`] the phase. [`run_segment`] runs one
//! segment, a step or a main phase (a main phase has no steps, CR 505.2), with its step boundary
//! work and its turn-based actions (CR 703.1: they do not use the stack; CR 703.2: no player
//! controls them).
//!
//! # Boundaries
//!
//! As a step or phase begins, effects that last until it expire (CR 500.4); as it ends, effects
//! that last until its end expire and then every mana pool empties (CR 500.5, CR 703.4q,
//! CR 106.4). "Until end of combat" effects expire at the end of the combat phase
//! ([`ExpiryPoint::EndPhase`] of [`Phase::Combat`], CR 500.5a). The end-of-turn expiry of
//! CR 514.2 is [`TurnHost::end_of_turn_cleanup`], not an [`ExpiryPoint`].
//!
//! # Steps
//!
//! - Untap (CR 502): phasing (CR 502.1), the day/night check (CR 502.2), then the untap
//!   (CR 502.3), with one `CHOOSE_UNTAP_SET` request when an effect lets the active player
//!   choose. No player receives priority (CR 502.4): triggers wait.
//! - Draw (CR 504): the active player draws (CR 504.1), then the heartbeat (CR 504.2). When the
//!   first-turn rule skips the draw step ([`first_turn_draw_skipped`], CR 103.8a-c) the whole
//!   step is passed over before it begins (CR 500.11): no boundary work, no draw, no priority.
//! - Main phases: the [`TurnBasedRegistry`] entries of the segment (lore counters at the
//!   precombat main only, CR 505.4, CR 715.3c, CR 505.1a), then the heartbeat.
//! - Combat steps: [`TurnHost::combat_step_actions`] (other units), then the heartbeat.
//! - Cleanup (CR 514): discard to the maximum hand size with one `SELECT_OBJECTS_FROM_ZONE`
//!   request (CR 514.1), then damage removal and "until end of turn" expiry (CR 514.2), then the
//!   CR 514.3a check: with nothing to do the step ends without priority; otherwise the heartbeat
//!   runs and another cleanup step begins, unless no player is left in the game.
//!
//! # Seams and determinism
//!
//! Every game-state change goes through [`TurnHost`], a supertrait of
//! [`HeartbeatHost`](crate::turn::heartbeat::HeartbeatHost): the sequencer holds no game state
//! beyond [`TurnState`] (docs/DECISIONS.md "#46 FP-045 — TurnHost seam"). It is a pure function
//! of (host, state, answers) (R3, REQ-CORE-001): no clock, no I/O, ordered containers only;
//! request ids come from [`ChoiceContext::next_request_id`], so a `ChoiceSession` re-run from the
//! same base with the same answers gives the same requests and the same final state.

use std::hash::{Hash, Hasher};

use fineprint_base::ids::{ObjectId, PlayerId};

use crate::choice::{
    ChoiceContext, ChoiceError, ChoiceOptions, ChoicePayload, ChoiceReason, ChoiceResponse,
    ChoiceType, Interrupt, PendingChoiceRequest, ValidatorContract, ValidatorRule,
};
use crate::events::{Phase, Step};
use crate::format::FirstTurnDrawRule;
use crate::loops::{EngineFault, LoopVerdict};
use crate::turn::control::FollowUpId;
use crate::turn::heartbeat::{
    HeartbeatHost, HeartbeatOutcome, HeartbeatState, run_heartbeat, settle_before_priority,
};

/// The CR reference of the `CHOOSE_UNTAP_SET` request.
const UNTAP_CR: &str = "CR 502.3";

/// The CR reference of the cleanup discard request.
const DISCARD_CR: &str = "CR 514.1";

/// One unit the sequencer runs: a step, or a main phase (a main phase has no steps, CR 505.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Segment {
    /// A step of the beginning, combat or ending phase.
    Step(Step),
    /// The precombat main phase: only the first main phase of the turn (CR 505.1a).
    PrecombatMain,
    /// A postcombat main phase (CR 505.1a).
    PostcombatMain,
}

// `Phase` and `Step` do not implement `Hash`; hash the enum discriminants, which identify the
// fieldless variants exactly, so `Hash` agrees with the derived `Eq` (docs/DECISIONS.md "#46
// FP-045 — Hash of Segment and ExpiryPoint").
impl Hash for Segment {
    fn hash<S: Hasher>(&self, state: &mut S) {
        std::mem::discriminant(self).hash(state);
        if let Segment::Step(step) = self {
            std::mem::discriminant(step).hash(state);
        }
    }
}

impl Segment {
    /// The phase the segment belongs to (CR 500.1): a step's [`Step::phase`], or the main phase
    /// itself.
    #[must_use]
    pub fn phase(self) -> Phase {
        match self {
            Segment::Step(step) => step.phase(),
            Segment::PrecombatMain => Phase::PrecombatMain,
            Segment::PostcombatMain => Phase::PostcombatMain,
        }
    }
}

/// The segments of `phase` in order (CR 500.1). Beginning: untap, upkeep, draw. Precombat main:
/// itself. Combat: beginning of combat, declare attackers, declare blockers, the first-strike
/// combat damage step only if `first_strike_damage_step`, combat damage, end of combat.
/// Postcombat main: itself. Ending: end, cleanup.
#[must_use]
pub fn segments_of(phase: Phase, first_strike_damage_step: bool) -> Vec<Segment> {
    // CR 500.1: "The beginning, combat, and ending phases are further broken down into steps,
    // which proceed in order."
    match phase {
        Phase::Beginning => vec![
            Segment::Step(Step::Untap),
            Segment::Step(Step::Upkeep),
            Segment::Step(Step::Draw),
        ],
        Phase::PrecombatMain => vec![Segment::PrecombatMain],
        Phase::Combat => {
            let mut steps = vec![
                Segment::Step(Step::BeginningOfCombat),
                Segment::Step(Step::DeclareAttackers),
                Segment::Step(Step::DeclareBlockers),
            ];
            if first_strike_damage_step {
                steps.push(Segment::Step(Step::FirstStrikeDamage));
            }
            steps.push(Segment::Step(Step::CombatDamage));
            steps.push(Segment::Step(Step::EndOfCombat));
            steps
        }
        Phase::PostcombatMain => vec![Segment::PostcombatMain],
        Phase::Ending => vec![Segment::Step(Step::End), Segment::Step(Step::Cleanup)],
    }
}

/// A point at which "until ..." effects expire (CR 500.4, CR 500.5, CR 500.5a). The end-of-turn
/// expiry of CR 514.2 is NOT one of these (see [`TurnHost::end_of_turn_cleanup`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ExpiryPoint {
    /// The step begins (CR 500.4).
    BeginStep(Step),
    /// The step ends (CR 500.5).
    EndStep(Step),
    /// The phase begins (CR 500.4).
    BeginPhase(Phase),
    /// The phase ends (CR 500.5; "until end of combat" at the end of [`Phase::Combat`],
    /// CR 500.5a).
    EndPhase(Phase),
}

impl Hash for ExpiryPoint {
    fn hash<S: Hasher>(&self, state: &mut S) {
        std::mem::discriminant(self).hash(state);
        match self {
            ExpiryPoint::BeginStep(s) | ExpiryPoint::EndStep(s) => {
                std::mem::discriminant(s).hash(state);
            }
            ExpiryPoint::BeginPhase(p) | ExpiryPoint::EndPhase(p) => {
                std::mem::discriminant(p).hash(state);
            }
        }
    }
}

/// Which permanents the active player's untap step may untap (CR 502.3).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UntapOptions {
    /// Permanents that untap with no decision (ascending ids): already excludes "doesn't untap"
    /// ones.
    pub forced: Vec<ObjectId>,
    /// Permanents that an effect lets the player choose whether to untap (ascending ids;
    /// disjoint from `forced`).
    pub choosable: Vec<ObjectId>,
}

/// Upcasts a [`TurnHost`] to `&mut dyn TurnHost`, so that a generic (possibly unsized) host can
/// be handed to a [`TurnBasedAction::run`]. Implemented for every sized [`TurnHost`] and, through
/// the supertrait, for `dyn TurnHost`; implementors of [`TurnHost`] never implement it by hand
/// (docs/DECISIONS.md "#46 FP-045 — Registry actions take &mut dyn TurnHost").
pub trait AsDynTurnHost {
    /// This host as a trait object.
    fn as_dyn_turn_host(&mut self) -> &mut dyn TurnHost;
}

impl<T: TurnHost> AsDynTurnHost for T {
    fn as_dyn_turn_host(&mut self) -> &mut dyn TurnHost {
        self
    }
}

/// The game as the turn sequencer sees it (REQ-TURN-002, SRS 5.2). Every method must be a
/// deterministic function of the host and the answers (R3): a `ChoiceSession` re-runs the whole
/// procedure from its base state after every accepted answer.
///
/// The host owns the turn number, the current phase and step, effect durations, mana pools,
/// the day/night designation, hands and hand sizes (docs/DECISIONS.md "#46 FP-045 — Host-owned
/// turn state").
pub trait TurnHost: HeartbeatHost + AsDynTurnHost {
    /// A new turn begins for `active`: the host increments the turn number, sets the active
    /// player and records TurnBegins (CR 500.1). Called once by [`run_turn`], first.
    ///
    /// # Errors
    /// Whatever the host returns.
    fn begin_turn(&mut self, active: PlayerId) -> Result<(), Interrupt>;

    /// A phase begins (CR 500.6): record it (current phase, PhaseBegins).
    ///
    /// # Errors
    /// Whatever the host returns.
    fn begin_phase(&mut self, phase: Phase) -> Result<(), Interrupt>;

    /// A step begins (CR 500.6): record it (current step, StepBegins).
    ///
    /// # Errors
    /// Whatever the host returns.
    fn begin_step(&mut self, step: Step) -> Result<(), Interrupt>;

    /// Expire the effects that last until `at` (CR 500.4 for the `Begin*` points, CR 500.5 and
    /// CR 500.5a for the `End*` points).
    ///
    /// # Errors
    /// Whatever the host returns.
    fn expire_effects(&mut self, at: ExpiryPoint) -> Result<(), Interrupt>;

    /// Empty every player's mana pool (CR 500.5, CR 106.4), honouring rule modifications of how
    /// mana empties (SRS 613.11). Always called AFTER the `EndStep`/`EndPhase` expiry.
    ///
    /// # Errors
    /// Whatever the host returns.
    fn empty_mana_pools(&mut self) -> Result<(), Interrupt>;

    /// CR 502.1: phase `active`'s permanents in and out, simultaneously.
    ///
    /// # Errors
    /// Whatever the host returns.
    fn apply_phasing(&mut self, active: PlayerId) -> Result<(), Interrupt>;

    /// CR 502.2: the day/night check. `previous_active` is the previous turn's active player
    /// (`None` on the first turn). The host decides from its own cast-spell history; if it is
    /// neither day nor night nothing happens.
    ///
    /// # Errors
    /// Whatever the host returns.
    fn check_day_night(&mut self, previous_active: Option<PlayerId>) -> Result<(), Interrupt>;

    /// [`TurnHost::check_day_night`] with the choices that a permanent asks for as it turns to
    /// its other face (CR 614.1e).
    ///
    /// # Errors
    /// As the check, and what the choices raise.
    fn check_day_night_asking(
        &mut self,
        previous_active: Option<PlayerId>,
        _choices: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt> {
        self.check_day_night(previous_active)
    }

    /// CR 502.3: which permanents `active` may untap.
    fn untap_options(&self, active: PlayerId) -> UntapOptions;

    /// CR 502.3 and CR 122.1d: untap exactly `permanents` (ascending ids) simultaneously (the
    /// host applies the stun-counter replacement).
    ///
    /// # Errors
    /// Whatever the host returns (a pending choice or a failure).
    fn untap(
        &mut self,
        active: PlayerId,
        permanents: &[ObjectId],
        choices: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt>;

    /// CR 614.10. Live effects may skip an untap step before it starts.
    ///
    /// # Errors
    /// Whatever the host returns.
    fn skip_untap_step(&self, _active: PlayerId) -> Result<bool, Interrupt> {
        Ok(false)
    }

    /// CR 614.10. Live effects may skip an upkeep step before it starts.
    ///
    /// # Errors
    /// Whatever the host returns.
    fn skip_upkeep_step(&self, _active: PlayerId) -> Result<bool, Interrupt> {
        Ok(false)
    }

    /// CR 614.10. Live effects may skip a draw step before it starts.
    ///
    /// # Errors
    /// Whatever the host returns.
    fn skip_draw_step(&self, _active: PlayerId) -> Result<bool, Interrupt> {
        Ok(false)
    }

    /// CR 614.10. Whether the players skip an upkeep or draw step that a rule lets them skip.
    ///
    /// # Errors
    /// Whatever the host returns.
    fn skip_step_by_choice(
        &mut self,
        _active: PlayerId,
        _step: Step,
        _choices: &mut ChoiceContext<'_>,
    ) -> Result<bool, Interrupt> {
        Ok(false)
    }

    /// The format's first-turn draw rule (`FormatConfig.first_turn_draw_rule`).
    fn first_turn_draw_rule(&self) -> FirstTurnDrawRule;

    /// The player who plays first, if known.
    fn starting_player(&self) -> Option<PlayerId>;

    /// CR 504.1: `player` draws one card (a Draw event).
    ///
    /// # Errors
    /// Whatever the host returns (a pending choice or a failure).
    fn draw_card(
        &mut self,
        player: PlayerId,
        choices: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt>;

    /// The cards in `player`'s hand, ascending ids.
    fn hand(&self, player: PlayerId) -> Vec<ObjectId>;

    /// CR 402.2: `player`'s maximum hand size; `None` means no maximum.
    fn max_hand_size(&self, player: PlayerId) -> Option<u64>;

    /// CR 514.1: `player` discards exactly `cards` (ascending ids) from hand as a discard.
    ///
    /// # Errors
    /// Whatever the host returns (a pending choice or a failure).
    fn discard_cards(
        &mut self,
        player: PlayerId,
        cards: &[ObjectId],
        choices: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt>;

    /// CR 514.2: simultaneously remove all marked damage (phased-out permanents included) and
    /// end every "until end of turn" and "this turn" effect.
    ///
    /// # Errors
    /// Whatever the host returns.
    fn end_of_turn_cleanup(&mut self) -> Result<(), Interrupt>;

    /// CR 505.4, CR 715.3c: the Sagas `player` controls with one or more chapter abilities,
    /// ascending ids.
    fn sagas_with_chapter_abilities(&self, player: PlayerId) -> Vec<ObjectId>;

    /// CR 505.4: put one lore counter on each of `sagas` simultaneously.
    ///
    /// # Errors
    /// Whatever the host returns (a pending choice or a failure).
    fn add_lore_counters(
        &mut self,
        sagas: &[ObjectId],
        choices: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt>;

    /// Whether at least one attacking or blocking creature has first strike or double strike
    /// now, so that the combat damage step about to begin is the first of two (CR 510.4: "as
    /// the combat damage step begins"). The sequencer asks once per combat phase, after the
    /// declare blockers step has ended and before the first combat damage step begins, and
    /// keeps the answer for the rest of that phase (docs/DECISIONS.md "Gate 06-turn F49 —
    /// First-strike decision at the damage boundary"). Default: `false`.
    fn first_strike_damage_step(&self) -> bool {
        false
    }

    /// Whether any creature was declared as an attacker or put onto the battlefield attacking
    /// in the current combat phase (CR 508.8). The sequencer asks once per combat phase, after
    /// the declare attackers step has ended (so after its priority, during which a creature
    /// may be put onto the battlefield attacking); `false` skips the declare blockers and
    /// combat damage steps (CR 508.8, CR 506.1) while the end of combat step still runs
    /// (docs/DECISIONS.md "Gate 06-turn F46 — No attackers skips to end of combat"). Default:
    /// `true` (the steps run).
    fn attackers_declared(&self) -> bool {
        true
    }

    /// Performs `follow_up`, the "then take another action" part of a skip effect whose turn
    /// was skipped (CR 614.10b: "That action is considered to be the first thing that happens
    /// during the next step, phase, or turn to actually occur"). Called by
    /// [`run_planned_turn`](crate::turn::control::run_planned_turn) for each entry of
    /// [`PlannedTurn::follow_ups`](crate::turn::control::PlannedTurn::follow_ups), in order,
    /// after [`TurnHost::begin_turn`] and before the first phase begins (docs/DECISIONS.md
    /// "Gate 06-turn F40 — Follow-up dispatch").
    ///
    /// # Errors
    /// Whatever the host returns (a pending choice or a failure).
    fn perform_follow_up(
        &mut self,
        follow_up: FollowUpId,
        choices: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt>;

    /// The turn-based action of a combat step (declare attackers or blockers, combat damage).
    /// Default: nothing. Called for the six combat steps, after the begin-step expiry and
    /// before the heartbeat.
    ///
    /// # Errors
    /// Whatever the host returns (a pending choice or a failure).
    fn combat_step_actions(
        &mut self,
        _step: Step,
        _choices: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt> {
        Ok(())
    }
}

/// One registered turn-based action of a segment (REQ-TURN-002, CR 703.1). Entries of the same
/// segment run in registration order.
#[derive(Clone, Copy)]
pub struct TurnBasedAction {
    /// Stable id, for example `"lore_counters"`.
    pub id: &'static str,
    /// The CR rule it implements, for example `"CR 505.4"`.
    pub cr: &'static str,
    /// The segment whose start runs it.
    pub segment: Segment,
    /// The action, for the active player.
    pub run: fn(&mut dyn TurnHost, PlayerId, &mut ChoiceContext<'_>) -> Result<(), Interrupt>,
}

/// The registry of segment turn-based actions (REQ-TURN-002): the turn-based actions that are
/// not built into the sequencer, for example the lore counters of CR 505.4.
///
/// In a main phase the entries run before the heartbeat. In a step they run after the step's
/// built-in turn-based actions and before the priority (or CR 514.3a) check (docs/DECISIONS.md
/// "#46 FP-045 — Registry entries of steps").
#[derive(Clone, Default)]
pub struct TurnBasedRegistry {
    /// The entries, in registration order.
    entries: Vec<TurnBasedAction>,
}

/// CR 505.4, CR 715.3c: as the active player's precombat main phase begins, they put a lore
/// counter on each Saga they control with one or more chapter abilities (a turn-based action,
/// CR 703.4f).
fn lore_counters(
    host: &mut dyn TurnHost,
    active: PlayerId,
    choices: &mut ChoiceContext<'_>,
) -> Result<(), Interrupt> {
    let sagas = host.sagas_with_chapter_abilities(active);
    if sagas.is_empty() {
        return Ok(());
    }
    host.add_lore_counters(&sagas, choices)
}

impl TurnBasedRegistry {
    /// An empty registry.
    #[must_use]
    pub fn new() -> TurnBasedRegistry {
        TurnBasedRegistry::default()
    }

    /// The standard registry: exactly one entry, `"lore_counters"` (CR 505.4) at
    /// [`Segment::PrecombatMain`]. It calls [`TurnHost::sagas_with_chapter_abilities`] for the
    /// active player and, only if that is non-empty, [`TurnHost::add_lore_counters`] once.
    #[must_use]
    pub fn standard() -> TurnBasedRegistry {
        TurnBasedRegistry {
            // CR 505.1a: only the first main phase of the turn is a precombat main phase.
            entries: vec![TurnBasedAction {
                id: "lore_counters",
                cr: "CR 505.4",
                segment: Segment::PrecombatMain,
                run: lore_counters,
            }],
        }
    }

    /// Appends `action`.
    ///
    /// # Errors
    /// [`ChoiceError::Procedure`] if an entry with the same id is already registered; the
    /// registry is then unchanged.
    pub fn register(&mut self, action: TurnBasedAction) -> Result<(), ChoiceError> {
        if self.entries.iter().any(|e| e.id == action.id) {
            return Err(ChoiceError::Procedure(format!(
                "turn-based action {:?} is already registered",
                action.id
            )));
        }
        self.entries.push(action);
        Ok(())
    }

    /// The entries for `segment`, in registration order.
    #[must_use]
    pub fn entries_for(&self, segment: Segment) -> Vec<TurnBasedAction> {
        self.entries
            .iter()
            .filter(|e| e.segment == segment)
            .copied()
            .collect()
    }

    /// The number of entries.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether there are no entries.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Sequencer state that lives next to the host in a `ChoiceSession`'s state (REQ-TURN-002). It
/// is not part of the canonical game-state hash; the trusted match checkpoint covers the used
/// draw-step skip while it matters.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TurnState {
    /// The heartbeat state shared by every heartbeat the sequencer runs.
    heartbeat: HeartbeatState,
    /// The previous turn's active player.
    previous_active: Option<PlayerId>,
    /// Whether the current turn's first-turn draw-step skip (CR 103.8a) has been applied: only
    /// the first draw step run in that turn is skipped; a later (added) draw step of the same
    /// turn runs (Gate 06-turn R9). Reset when a turn starts ([`run_turn`]) and when one ends
    /// ([`TurnState::record_turn_taken`]).
    first_turn_draw_skip_used: bool,
}

impl TurnState {
    /// A fresh state: an empty heartbeat state, no previous turn.
    #[must_use]
    pub fn new() -> TurnState {
        TurnState::default()
    }

    /// The heartbeat state (pass log) used by every heartbeat the sequencer runs.
    #[must_use]
    pub fn heartbeat(&self) -> &HeartbeatState {
        &self.heartbeat
    }

    /// The previous turn's active player (`None` before the first turn finishes).
    #[must_use]
    pub fn previous_active_player(&self) -> Option<PlayerId> {
        self.previous_active
    }

    /// Whether the current turn's first-turn draw-step skip (CR 103.8a) has been applied.
    pub(crate) fn first_turn_draw_skip_used(&self) -> bool {
        self.first_turn_draw_skip_used
    }

    /// A state in which the current turn's first-turn draw-step skip has been applied.
    #[cfg(test)]
    pub(crate) fn with_draw_skip_used() -> TurnState {
        TurnState {
            first_turn_draw_skip_used: true,
            ..TurnState::default()
        }
    }

    /// Records the active player of a turn that finished; the next turn's CR 502.2 day/night
    /// check reads it (REQ-TURN-002, REQ-TURN-003).
    pub(crate) fn record_turn_taken(&mut self, active: PlayerId) {
        self.previous_active = Some(active);
        // Gate 06-turn R9: the next turn starts with its CR 103.8a skip unconsumed.
        self.first_turn_draw_skip_used = false;
    }
}

/// What one segment did (REQ-TURN-002).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SegmentReport {
    /// The segment.
    pub segment: Segment,
    /// True if `run_heartbeat` ran in this segment; false for the untap step; for the cleanup
    /// step true if any cleanup step gave priority.
    pub heartbeat_ran: bool,
    /// The number of cleanup steps run (at least 1 for `Segment::Step(Step::Cleanup)`; 0 for
    /// every other segment).
    pub cleanup_steps: u32,
}

/// What one turn did (REQ-TURN-002).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TurnReport {
    /// The turn's active player.
    pub active_player: PlayerId,
    /// One entry per segment, in order (the cleanup step appears once, with its
    /// `cleanup_steps`).
    pub segments: Vec<SegmentReport>,
}

/// The most cleanup steps one cleanup segment runs (CR 514.3a). A match that needs more is paused
/// with a `STEP_BUDGET_EXCEEDED` fault, as when the step budget of SRS 12.1 is used up.
pub const MAX_CLEANUP_STEPS: u32 = 10_000;

/// The error of a protocol misuse or an untrusted answer.
fn procedure_error(message: String) -> Interrupt {
    Interrupt::Error(ChoiceError::Procedure(message))
}

/// The current turn's active player, or an error naming `what`.
fn active_player<H: TurnHost + ?Sized>(host: &H, what: &str) -> Result<PlayerId, Interrupt> {
    host.game()
        .turn()
        .active_player()
        .ok_or_else(|| procedure_error(format!("turn sequencer: {what} without an active player")))
}

/// CR 103.8: whether `active`'s normal draw step of the current turn is skipped. True only on the first turn (turn number
/// 1), when `active` is [`TurnHost::starting_player`] and the rule says skip: `AlwaysSkip`
/// skips; `NeverSkip` does not; `CrDefault` skips only in a two-player game (CR 103.8a; the
/// Paired Teams rule CR 103.8b is out of scope; CR 103.8c: other multiplayer games never
/// skip). This is a pure query: [`run_segment`] applies the skip to the first draw step run in
/// the turn only, so a draw step added to that turn by an effect still draws (Gate 06-turn R9).
#[must_use]
pub fn first_turn_draw_skipped<H: TurnHost + ?Sized>(host: &H, active: PlayerId) -> bool {
    if host.game().turn().turn_number() != 1 || host.starting_player() != Some(active) {
        return false;
    }
    match host.first_turn_draw_rule() {
        FirstTurnDrawRule::AlwaysSkip => true,
        FirstTurnDrawRule::NeverSkip => false,
        // CR 103.8a: "In a two-player game, the player who plays first skips the draw step";
        // CR 103.8c: "In all other multiplayer games, no player skips".
        FirstTurnDrawRule::CrDefault => host.game().player_count() == 2,
    }
}

/// Runs one whole turn for `active` (REQ-TURN-002; CR 500.1): [`TurnHost::begin_turn`], then
/// [`run_phase`] for each of the five phases in order; finally `active` becomes the previous
/// turn's active player.
///
/// # Errors
/// [`Interrupt::Pending`] (a player must decide), any host error, or
/// [`ChoiceError::Procedure`] (no active player after `begin_turn`, or an untrusted answer). The
/// [`MAX_CLEANUP_STEPS`] guard is no error: it pauses the match.
pub fn run_turn<H: TurnHost + ?Sized>(
    host: &mut H,
    state: &mut TurnState,
    registry: &TurnBasedRegistry,
    active: PlayerId,
    choices: &mut ChoiceContext<'_>,
) -> Result<TurnReport, Interrupt> {
    // Gate 06-turn R9: a new turn starts with its CR 103.8a skip unconsumed.
    state.first_turn_draw_skip_used = false;
    // CR 500.1. A caller supplying the active seat requests a single normal plan.
    let mut scheduler = super::TurnScheduler::new(active);
    let turn = scheduler
        .next_turn(&[active], &|_| true, false)
        .ok_or_else(|| procedure_error("missing normal turn".to_owned()))?;
    super::run_planned_turn(host, state, registry, &mut scheduler, &turn, choices)
}

/// Runs one phase of the current turn (REQ-TURN-002): [`TurnHost::begin_phase`], the
/// [`ExpiryPoint::BeginPhase`] expiry (CR 500.4), each segment of
/// [`segments_of`]`(phase, false)` through [`run_segment`], then the
/// [`ExpiryPoint::EndPhase`] expiry and [`TurnHost::empty_mana_pools`] (CR 500.5, CR 500.5a).
/// The active player is the game's; this does not call [`TurnHost::begin_turn`].
///
/// In the combat phase two decisions are made as the steps run: once the declare attackers
/// step has ended, [`TurnHost::attackers_declared`] `false` drops the declare blockers and
/// combat damage steps (CR 508.8); once the declare blockers step has ended,
/// [`TurnHost::first_strike_damage_step`] `true` inserts the first-strike combat damage step
/// before the combat damage step (CR 510.4), and the decision is kept for the rest of the
/// phase.
///
/// # Errors
/// As [`run_turn`]; [`ChoiceError::Procedure`] if the game has no active player.
pub fn run_phase<H: TurnHost + ?Sized>(
    host: &mut H,
    state: &mut TurnState,
    registry: &TurnBasedRegistry,
    phase: Phase,
    choices: &mut ChoiceContext<'_>,
) -> Result<Vec<SegmentReport>, Interrupt> {
    active_player(host, "a phase")?;
    // CR 500.6, CR 500.4.
    host.begin_phase(phase)?;
    host.expire_effects(ExpiryPoint::BeginPhase(phase))?;
    let mut segments = segments_of(phase, false);
    let mut reports = Vec::with_capacity(segments.len() + 1);
    let mut next = 0;
    while let Some(&segment) = segments.get(next) {
        reports.push(run_segment(host, state, registry, segment, choices)?);
        next += 1;
        match segment {
            // CR 508.8: "If no creatures are declared as attackers or put onto the battlefield
            // attacking, skip the declare blockers and combat damage steps."
            Segment::Step(Step::DeclareAttackers) if !host.attackers_declared() => {
                segments.retain(|s| !is_blockers_or_damage(*s));
            }
            // CR 510.4: decided "as the combat damage step begins"; the second combat damage
            // step then follows without a new check.
            Segment::Step(Step::DeclareBlockers) if host.first_strike_damage_step() => {
                segments.insert(next, Segment::Step(Step::FirstStrikeDamage));
            }
            _ => {}
        }
    }
    // CR 500.5: expiry first, then the mana pools empty (CR 703.4q); "until end of combat"
    // expires here at the end of the combat phase (CR 500.5a).
    host.expire_effects(ExpiryPoint::EndPhase(phase))?;
    host.empty_mana_pools()?;
    Ok(reports)
}

/// Whether `segment` is a step that CR 508.8 skips: declare blockers or a combat damage step.
pub(crate) fn is_blockers_or_damage(segment: Segment) -> bool {
    matches!(
        segment,
        Segment::Step(Step::DeclareBlockers | Step::FirstStrikeDamage | Step::CombatDamage)
    )
}

/// Runs the registry entries of `segment` for `active`, in registration order.
fn run_registry<H: TurnHost + ?Sized>(
    host: &mut H,
    registry: &TurnBasedRegistry,
    segment: Segment,
    active: PlayerId,
    choices: &mut ChoiceContext<'_>,
) -> Result<(), Interrupt> {
    for entry in registry.entries_for(segment) {
        (entry.run)(host.as_dyn_turn_host(), active, choices)?;
    }
    Ok(())
}

/// Runs the heartbeat of the current step (CR 117.3a) and returns how it ended;
/// [`HeartbeatOutcome::NoPlayerInGame`] also ends the step.
fn heartbeat<H: TurnHost + ?Sized>(
    host: &mut H,
    state: &mut TurnState,
    choices: &mut ChoiceContext<'_>,
) -> Result<HeartbeatOutcome, Interrupt> {
    run_heartbeat(host, &mut state.heartbeat, choices)
}

/// Runs one segment (a step, or a main phase) of the current turn (REQ-TURN-002) with NO phase
/// boundary work (no [`TurnHost::begin_phase`], no phase-level expiry or mana emptying).
///
/// A step: [`TurnHost::begin_step`], the [`ExpiryPoint::BeginStep`] expiry (CR 500.4), the
/// step's turn-based actions and priority, the [`ExpiryPoint::EndStep`] expiry and
/// [`TurnHost::empty_mana_pools`] (CR 500.5); the cleanup step repeats this whole sequence per
/// cleanup step (CR 514.3a). A main phase: its registry entries, then the heartbeat.
///
/// # Errors
/// As [`run_turn`]; [`ChoiceError::Procedure`] if the game has no active player.
pub fn run_segment<H: TurnHost + ?Sized>(
    host: &mut H,
    state: &mut TurnState,
    registry: &TurnBasedRegistry,
    segment: Segment,
    choices: &mut ChoiceContext<'_>,
) -> Result<SegmentReport, Interrupt> {
    let active = active_player(host, "a segment")?;
    let step = match segment {
        Segment::PrecombatMain | Segment::PostcombatMain => {
            // CR 505.4, CR 703.4f: the main-phase turn-based actions, then priority (CR 505.2,
            // CR 117.3a).
            run_registry(host, registry, segment, active, choices)?;
            heartbeat(host, state, choices)?;
            return Ok(SegmentReport {
                segment,
                heartbeat_ran: true,
                cleanup_steps: 0,
            });
        }
        Segment::Step(step) => step,
    };
    if step == Step::Cleanup {
        return run_cleanup(host, state, registry, active, choices);
    }
    // CR 103.8a: "the player who plays first skips the draw step ... of their first turn";
    // CR 500.11: "To skip a step ... is to proceed past it as though it didn't exist", so the
    // step never begins: no begin-step event or expiry, no draw, no registry entry, no
    // priority, no end-step expiry or mana emptying (CR 614.10a). The rule names "the draw
    // step" of that turn, so only the first draw step run in the turn is skipped; a draw step
    // an effect adds to it (CR 500.9, CR 500.10) still runs (Gate 06-turn R9).
    if step == Step::Draw
        && !state.first_turn_draw_skip_used
        && first_turn_draw_skipped(host, active)
    {
        state.first_turn_draw_skip_used = true;
        return Ok(SegmentReport {
            segment,
            heartbeat_ran: false,
            cleanup_steps: 0,
        });
    }
    if step == Step::Draw && host.skip_draw_step(active)?
        || step == Step::Upkeep && host.skip_upkeep_step(active)?
        || step == Step::Untap && host.skip_untap_step(active)?
        || matches!(step, Step::Draw | Step::Upkeep)
            && host.skip_step_by_choice(active, step, choices)?
    {
        return Ok(SegmentReport {
            segment,
            heartbeat_ran: false,
            cleanup_steps: 0,
        });
    }
    // CR 500.6, CR 500.4.
    host.begin_step(step)?;
    host.expire_effects(ExpiryPoint::BeginStep(step))?;
    let heartbeat_ran = match step {
        Step::Untap => {
            run_untap(host, state, active, choices)?;
            run_registry(host, registry, segment, active, choices)?;
            // CR 502.4: no player receives priority during the untap step; triggers wait.
            false
        }
        Step::Draw => {
            // CR 504.1, CR 703.4d (a skipped first draw step returned above, CR 103.8).
            for p in crate::format::paired::members(host.game(), active) {
                host.draw_card(p, choices)?;
            }
            run_registry(host, registry, segment, active, choices)?;
            // CR 504.2.
            heartbeat(host, state, choices)?;
            true
        }
        Step::Upkeep | Step::End => {
            run_registry(host, registry, segment, active, choices)?;
            heartbeat(host, state, choices)?;
            true
        }
        Step::BeginningOfCombat
        | Step::DeclareAttackers
        | Step::DeclareBlockers
        | Step::FirstStrikeDamage
        | Step::CombatDamage
        | Step::EndOfCombat => {
            host.combat_step_actions(step, choices)?;
            run_registry(host, registry, segment, active, choices)?;
            heartbeat(host, state, choices)?;
            true
        }
        // Handled above.
        Step::Cleanup => false,
    };
    // CR 500.5, CR 703.4q: expiry first, then the mana pools empty.
    host.expire_effects(ExpiryPoint::EndStep(step))?;
    host.empty_mana_pools()?;
    Ok(SegmentReport {
        segment,
        heartbeat_ran,
        cleanup_steps: 0,
    })
}

/// The untap step's turn-based actions (CR 502.1-502.3, CR 703.4a-c), no priority (CR 502.4).
fn run_untap<H: TurnHost + ?Sized>(
    host: &mut H,
    state: &TurnState,
    active: PlayerId,
    choices: &mut ChoiceContext<'_>,
) -> Result<(), Interrupt> {
    // CR 502.1: first, phasing.
    for p in crate::format::paired::members(host.game(), active) {
        host.apply_phasing(p)?;
    }
    // CR 502.2, CR 732.2: second, the day/night check against the previous turn.
    host.check_day_night_asking(state.previous_active, choices)?;
    // CR 502.3: third, the active player determines which permanents untap, then untaps them
    // all simultaneously.
    for p in crate::format::paired::members(host.game(), active) {
        untap_player(host, p, choices)?;
    }
    Ok(())
}
fn untap_player<H: TurnHost + ?Sized>(
    host: &mut H,
    active: PlayerId,
    choices: &mut ChoiceContext<'_>,
) -> Result<(), Interrupt> {
    let options = host.untap_options(active);
    if options.choosable.is_empty() {
        // No decision: the host's forced list, as given; nothing to untap, no call
        // (docs/DECISIONS.md "#46 FP-045 — Untap call without a choice").
        if options.forced.is_empty() {
            return Ok(());
        }
        return host.untap(active, &options.forced, choices);
    }
    host.before_decision(choices.next_request_id().get());
    let chosen = ask_untap_set(active, &options.choosable, choices)?;
    let mut untapping = options.forced;
    untapping.extend(chosen);
    untapping.sort_unstable();
    untapping.dedup();
    if untapping.is_empty() {
        return Ok(());
    }
    host.untap(active, &untapping, choices)
}

/// Checks that `objects` are distinct members of `candidates`, `count` of them if given (R12).
fn check_selection(
    objects: &[ObjectId],
    candidates: &[ObjectId],
    count: Option<usize>,
    what: &str,
) -> Result<(), Interrupt> {
    let mut sorted = objects.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    let valid = sorted.len() == objects.len()
        && objects.iter().all(|o| candidates.contains(o))
        && count.is_none_or(|k| objects.len() == k);
    if valid {
        Ok(())
    } else {
        Err(procedure_error(format!(
            "turn sequencer: the {what} answer is not a valid selection"
        )))
    }
}

/// CR 502.3: the one `CHOOSE_UNTAP_SET` request of the untap step.
fn ask_untap_set(
    active: PlayerId,
    choosable: &[ObjectId],
    choices: &mut ChoiceContext<'_>,
) -> Result<Vec<ObjectId>, Interrupt> {
    let max = u64::try_from(choosable.len()).unwrap_or(u64::MAX);
    let request = PendingChoiceRequest {
        request_id: choices.next_request_id(),
        chooser: active,
        choice_type: ChoiceType::ChooseUntapSet,
        reason: ChoiceReason {
            cr: UNTAP_CR.to_owned(),
            source: None,
        },
        min: 0,
        max,
        hidden: false,
        reveal_to: Vec::new(),
        default_on_timeout: ChoiceResponse::SubmitSet {
            objects: choosable.to_vec(),
        },
        options: ChoiceOptions::Validator(ValidatorContract {
            min: 0,
            max,
            rule: ValidatorRule::Subset {
                candidates: choosable.to_vec(),
            },
        }),
        payload: ChoicePayload::ChooseUntapSet {
            permanents: choosable.to_vec(),
        },
    };
    let ChoiceResponse::SubmitSet { objects } = choices.ask(request)? else {
        return Err(procedure_error(
            "turn sequencer: the untap answer is not SUBMIT_SET".to_owned(),
        ));
    };
    // R12: the session validated the answer; never trust it blindly anyway.
    check_selection(&objects, choosable, None, "untap")?;
    Ok(objects)
}

/// CR 514.1: the cleanup discard. With more cards in hand than the maximum, one
/// `SELECT_OBJECTS_FROM_ZONE` request for exactly the excess, then one discard.
fn cleanup_discard<H: TurnHost + ?Sized>(
    host: &mut H,
    active: PlayerId,
    choices: &mut ChoiceContext<'_>,
) -> Result<(), Interrupt> {
    let Some(max_size) = host.max_hand_size(active) else {
        return Ok(());
    };
    let mut hand = host.hand(active);
    hand.sort_unstable();
    hand.dedup();
    let size = u64::try_from(hand.len()).unwrap_or(u64::MAX);
    if size <= max_size {
        return Ok(());
    }
    host.before_decision(choices.next_request_id().get());
    let excess = size - max_size;
    let k = usize::try_from(excess).unwrap_or(usize::MAX);
    let request = PendingChoiceRequest {
        request_id: choices.next_request_id(),
        chooser: active,
        choice_type: ChoiceType::SelectObjectsFromZone,
        reason: ChoiceReason {
            cr: DISCARD_CR.to_owned(),
            source: None,
        },
        min: excess,
        max: excess,
        hidden: false,
        reveal_to: Vec::new(),
        default_on_timeout: ChoiceResponse::SubmitObjectSelection {
            objects: hand.iter().take(k).copied().collect(),
        },
        options: ChoiceOptions::Validator(ValidatorContract {
            min: excess,
            max: excess,
            rule: ValidatorRule::Subset {
                candidates: hand.clone(),
            },
        }),
        payload: ChoicePayload::SelectObjectsFromZone {
            candidates: hand.clone(),
        },
    };
    let ChoiceResponse::SubmitObjectSelection { mut objects } = choices.ask(request)? else {
        return Err(procedure_error(
            "turn sequencer: the discard answer is not SUBMIT_OBJECT_SELECTION".to_owned(),
        ));
    };
    // R12: re-check the count and the membership.
    check_selection(&objects, &hand, Some(k), "discard")?;
    objects.sort_unstable();
    host.discard_cards(active, &objects, choices)
}

/// The cleanup step (CR 514), repeated while CR 514.3a gives priority.
fn run_cleanup<H: TurnHost + ?Sized>(
    host: &mut H,
    state: &mut TurnState,
    registry: &TurnBasedRegistry,
    active: PlayerId,
    choices: &mut ChoiceContext<'_>,
) -> Result<SegmentReport, Interrupt> {
    cleanup(host, state, registry, active, choices, false)
}

fn cleanup<H: TurnHost + ?Sized>(
    host: &mut H,
    state: &mut TurnState,
    registry: &TurnBasedRegistry,
    active: PlayerId,
    choices: &mut ChoiceContext<'_>,
    mut entered: bool,
) -> Result<SegmentReport, Interrupt> {
    let segment = Segment::Step(Step::Cleanup);
    let mut steps: u32 = 0;
    let mut heartbeat_ran = false;
    loop {
        if steps >= MAX_CLEANUP_STEPS {
            // SRS 12.1: a pause for the host to decide, never a game result.
            let mut fault =
                EngineFault::step_budget_exceeded(u64::from(MAX_CLEANUP_STEPS), u64::from(steps));
            fault.details = format!(
                "MAX_CLEANUP_STEPS={MAX_CLEANUP_STEPS}: the cleanup step did not end within \
                 {steps} cleanup steps"
            );
            host.loop_halt(LoopVerdict::StepBudgetExceeded(fault));
            choices.loop_halted = true;
            return Ok(SegmentReport {
                segment,
                heartbeat_ran,
                cleanup_steps: steps,
            });
        }
        steps += 1;
        // CR 500.6, CR 500.4.
        if !entered {
            host.begin_step(Step::Cleanup)?;
            host.expire_effects(ExpiryPoint::BeginStep(Step::Cleanup))?;
        }
        entered = false;
        // CR 514.1, CR 703.4n.
        for p in crate::format::paired::members(host.game(), active) {
            cleanup_discard(host, p, choices)?;
        }
        // CR 514.2, CR 703.4p: always, even if nothing was discarded.
        host.end_of_turn_cleanup()?;
        run_registry(host, registry, segment, active, choices)?;
        // CR 514.3a: "the game checks to see if any state-based actions would be performed
        // and/or any triggered abilities are waiting to be put onto the stack". A settle that
        // repeated (sba_passes > 1) performed an action or stacked or removed a trigger
        // (docs/DECISIONS.md "#46 FP-045 — CR 514.3a needs-priority test").
        let report = settle_before_priority(host, choices)?;
        let needs_priority =
            report.sba_passes > 1 || report.triggers_stacked > 0 || !host.stack_is_empty();
        let mut nobody_left = false;
        if needs_priority {
            // CR 514.3a: "then the active player gets priority".
            nobody_left = heartbeat(host, state, choices)? == HeartbeatOutcome::NoPlayerInGame;
            heartbeat_ran = true;
        }
        // CR 500.5, CR 703.4q.
        host.expire_effects(ExpiryPoint::EndStep(Step::Cleanup))?;
        host.empty_mana_pools()?;
        // With no player in the game no pass cycle can complete, so CR 514.3a never starts
        // another cleanup step: the step ends here (F47).
        if !needs_priority || nobody_left || choices.segment_ended() {
            return Ok(SegmentReport {
                segment,
                heartbeat_ran,
                cleanup_steps: steps,
            });
        }
        // CR 514.3a: "Once the stack is empty and all players pass in succession, another
        // cleanup step begins."
    }
}

/// Resume only the interrupted work of an entered segment (REQ-API-004).
pub(super) fn resume_segment<H: TurnHost + ?Sized>(
    host: &mut H,
    state: &mut TurnState,
    registry: &TurnBasedRegistry,
    segment: Segment,
    choice: ChoiceType,
    choices: &mut ChoiceContext<'_>,
) -> Result<(), Interrupt> {
    let active = active_player(host, "a suspended segment")?;
    match (choice, segment) {
        (ChoiceType::PriorityAction, _) => {
            let player = host
                .game()
                .turn()
                .priority_player()
                .ok_or_else(|| procedure_error("missing priority player".into()))?;
            let outcome = super::heartbeat::continue_heartbeat(
                host,
                &mut state.heartbeat,
                choices,
                player,
                false,
            )?;
            if segment == Segment::Step(Step::Cleanup) && outcome == HeartbeatOutcome::StepEnds {
                host.expire_effects(ExpiryPoint::EndStep(Step::Cleanup))?;
                host.empty_mana_pools()?;
                return run_cleanup(host, state, registry, active, choices).map(|_| ());
            }
        }
        (ChoiceType::DeclareAttackers | ChoiceType::DeclareBlockers, Segment::Step(step)) => {
            host.combat_step_actions(step, choices)?;
            run_registry(host, registry, segment, active, choices)?;
            heartbeat(host, state, choices)?;
        }
        (ChoiceType::SelectObjectsFromZone, Segment::Step(Step::Cleanup)) => {
            return cleanup(host, state, registry, active, choices, true).map(|_| ());
        }
        _ => {
            return Err(procedure_error(
                "cannot resume inside a nested instruction".into(),
            ));
        }
    }
    if let Segment::Step(step) = segment {
        host.expire_effects(ExpiryPoint::EndStep(step))?;
        host.empty_mana_pools()?;
    }
    Ok(())
}
