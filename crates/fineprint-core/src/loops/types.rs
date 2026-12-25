// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The value types of the loop detector: configuration, errors, verdicts and choice answers
//! (REQ-LOOP-001 items 2, 3 and 5).

use std::fmt;

use fineprint_base::hash::Digest;

/// The kind of the engine fault raised when the step budget runs out (SRS 12.1 item 5). Not a
/// game result.
pub const STEP_BUDGET_EXCEEDED: &str = "STEP_BUDGET_EXCEEDED";

/// The fault kind of a work limit (SRS 15.4): part of an effect was left out and the match goes
/// on (docs/DECISIONS.md "#409 — What a match does when a work limit is exceeded").
pub const WORK_LIMIT_EXCEEDED: &str = "WORK_LIMIT_EXCEEDED";

/// The fault kind of a definition that can't be carried out (SRS 15.4): the smallest unit that
/// contains it was left out and the match goes on (docs/DECISIONS.md "#412 — What a match does
/// when a definition can't be carried out").
pub const DEFINITION_ERROR: &str = "DEFINITION_ERROR";

/// The default step budget `K_max` (SRS 12.1 item 5: 10^6).
pub const DEFAULT_K_MAX: u64 = 1_000_000;

/// The default number of checks of state-based actions in one run (SRS 12.1 item 5: 10^4). A
/// run is a sequence of consecutive checks that each performed something (CR 704.3).
pub const DEFAULT_RUN_CHECKS: u64 = 10_000;

/// The default number of checks in one run that may create objects (SRS 12.1 item 5: 500).
pub const DEFAULT_RUN_CREATING_CHECKS: u64 = 500;

/// Extra rules-relevant components the HOST supplies (zones and their order, stack, pending
/// triggers, evaluated characteristics, counters on objects, designations on objects, ...):
/// name -> canonical bytes. A name is non-empty and contains no `/`.
pub type LoopComponents = std::collections::BTreeMap<String, Vec<u8>>;

/// The configuration of a [`LoopDetector`](super::LoopDetector): the step budget `K_max`, and the
/// budget of a run of consecutive checks of state-based actions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LoopConfig {
    /// The largest number of choice-free steps a window may record without a repeat.
    k_max: u64,
    /// The most checks of state-based actions in one run.
    run_checks: u64,
    /// The most checks in one run that create objects.
    run_creating_checks: u64,
}

impl LoopConfig {
    /// A configuration with step budget `k_max` and the default limits of a run:
    /// [`DEFAULT_RUN_CHECKS`] and [`DEFAULT_RUN_CREATING_CHECKS`].
    ///
    /// # Errors
    /// [`LoopError::ZeroBudget`] if `k_max` is 0.
    pub fn new(k_max: u64) -> Result<LoopConfig, LoopError> {
        if k_max == 0 {
            Err(LoopError::ZeroBudget)
        } else {
            Ok(LoopConfig {
                k_max,
                ..LoopConfig::default()
            })
        }
    }

    /// This configuration with other limits of a run of consecutive checks of state-based actions
    /// (SRS 12.1 item 5; CR 704.3): at most `checks` checks, of which at most `creating` create
    /// objects. When a limit is used up and the run would go on, the match pauses with
    /// [`STEP_BUDGET_EXCEEDED`] before the next check.
    ///
    /// # Errors
    /// [`LoopError::ZeroBudget`] if `checks` or `creating` is 0.
    pub fn with_run_limits(self, checks: u64, creating: u64) -> Result<LoopConfig, LoopError> {
        if checks == 0 || creating == 0 {
            Err(LoopError::ZeroBudget)
        } else {
            Ok(LoopConfig {
                run_checks: checks,
                run_creating_checks: creating,
                ..self
            })
        }
    }

    /// The step budget `K_max`.
    #[must_use]
    pub fn k_max(&self) -> u64 {
        self.k_max
    }

    /// The most checks of state-based actions in one run.
    #[must_use]
    pub fn run_checks(&self) -> u64 {
        self.run_checks
    }

    /// The most checks in one run that create objects.
    #[must_use]
    pub fn run_creating_checks(&self) -> u64 {
        self.run_creating_checks
    }
}

impl Default for LoopConfig {
    /// [`DEFAULT_K_MAX`], [`DEFAULT_RUN_CHECKS`] and [`DEFAULT_RUN_CREATING_CHECKS`].
    fn default() -> Self {
        LoopConfig {
            k_max: DEFAULT_K_MAX,
            run_checks: DEFAULT_RUN_CHECKS,
            run_creating_checks: DEFAULT_RUN_CREATING_CHECKS,
        }
    }
}

/// An error of the loop module; the detector is unchanged when one is returned.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoopError {
    /// A budget of 0 was requested: `K_max` or a limit of a run.
    ZeroBudget,
    /// A host component name is empty or contains `/`.
    InvalidComponentName(String),
    /// The chosen answer index is not below the number of answers.
    ChosenOutOfRange {
        /// The index given.
        chosen: usize,
        /// The number of answers.
        len: usize,
    },
}

impl fmt::Display for LoopError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LoopError::ZeroBudget => {
                f.write_str("the step budget K_max and the limits of a run must be at least 1")
            }
            LoopError::InvalidComponentName(name) => write!(
                f,
                "invalid loop component name {name:?}: it must be non-empty and contain no '/'"
            ),
            LoopError::ChosenOutOfRange { chosen, len } => {
                write!(
                    f,
                    "chosen answer {chosen} is out of range for {len} answers"
                )
            }
        }
    }
}

impl std::error::Error for LoopError {}

/// An engine fault (SRS 12.1 item 5): not a game result; the host decides what to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EngineFault {
    /// The fault kind; [`STEP_BUDGET_EXCEEDED`] for the step budget.
    pub kind: String,
    /// A deterministic description naming the budget and the count reached.
    pub details: String,
}

impl EngineFault {
    /// The step-budget fault for budget `k_max` after `steps` choice-free steps.
    #[must_use]
    pub fn step_budget_exceeded(k_max: u64, steps: u64) -> EngineFault {
        EngineFault {
            kind: STEP_BUDGET_EXCEEDED.to_owned(),
            details: format!(
                "k_max={k_max} steps={steps}: {steps} choice-free steps without a repeated rules-relevant hash"
            ),
        }
    }

    /// The fault of a run of consecutive checks of state-based actions (SRS 12.1 item 5,
    /// CR 704.3) that used up `budget`, a name and a limit, after `count` checks; `what` says
    /// what the checks belong to, if not to the heartbeat.
    pub(crate) fn run_budget_exceeded(
        budget: (&str, u64),
        count: u64,
        what: Option<&str>,
    ) -> EngineFault {
        let (name, limit) = budget;
        let place = what.map(|w| format!(" while {w}")).unwrap_or_default();
        EngineFault {
            kind: STEP_BUDGET_EXCEEDED.to_owned(),
            details: format!(
                "{name}={limit} count={count}: consecutive checks of state-based actions{place} \
                 did not settle"
            ),
        }
    }
}

/// A repeated rules-relevant hash with no breaking choice in between: a mandatory loop
/// (CR 104.4b, CR 733.4). The cycle length is `repeated_at_step - first_seen_step`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoopDraw {
    /// The repeated hash.
    pub hash: Digest,
    /// The 0-based step index (within the current window) where it was first recorded.
    pub first_seen_step: u64,
    /// The 0-based step index of the repeat (the number of steps recorded so far).
    pub repeated_at_step: u64,
}

/// The verdict of [`LoopDetector::observe`](super::LoopDetector::observe).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoopVerdict {
    /// No repeat and the budget holds: keep advancing.
    Continue,
    /// A mandatory loop (CR 104.4b, CR 733.4); making the game a draw is the caller's job.
    MandatoryLoop(LoopDraw),
    /// The step budget ran out without a repeat; NOT a game result (SRS 12.1 item 5).
    StepBudgetExceeded(EngineFault),
}

/// How one possible answer to a pending choice relates to the loop (CR 733.5, CR 733.6).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnswerRelation {
    /// An answer the loop's own objects call for (a pass, declining "[B]", the forced option).
    CalledForByLoop,
    /// An action not called for by objects in the loop (CR 733.5): nobody is forced to take it.
    Unrelated,
    /// The "[B]" of "[A] unless [B]" (CR 733.6): nobody is forced to take it.
    UnlessAlternative,
}

/// One possible answer to a pending choice: the rules-relevant hash it leads to and its
/// relation to the loop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChoiceAnswer {
    /// The rules-relevant hash of the state this answer leads to.
    pub resulting_hash: Digest,
    /// How the answer relates to the loop.
    pub relation: AnswerRelation,
}

/// Whether a choice counts as mandatory for loop detection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChoiceClass {
    /// The choice cannot break the loop; the window is kept.
    Mandatory,
    /// The choice can break the loop; the window restarts.
    Optional,
}
