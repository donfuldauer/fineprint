// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Loop detection and shortcuts (REQ-LOOP-001 items 1 to 6; REQ-NFR-006; REQ-NET-003;
//! SRS 12.1): the canonical rules-relevant hash, mandatory-loop detection, choices that cannot
//! break a loop, the `K_max` step budget, the budget of a run of checks, the shortcut protocol, fragmented loops,
//! fast-forwarding and the tournament loop policy.
//!
//! **The rules-relevant hash** ([`rules_relevant_hash`], [`rules_relevant_tree`]) is the root
//! of a Merkle tree over the rules-relevant parts of the [`GameState`](crate::state::GameState)
//! (PRNG, turn position, players' life, counters and designations, continuous effects,
//! generating-ability links, relative timestamp order) plus the host's [`LoopComponents`]. It
//! excludes monotonic bookkeeping (the `/ids/*` generators, absolute timestamps and effect
//! ids, which are replaced by dense ranks). The layout is in the `hash` submodule
//! documentation. [`LoopDetector`] keeps the tree across calls and rehashes only the leaves
//! whose payloads changed; [`LoopDetector::hash_of`] always equals [`rules_relevant_hash`].
//!
//! **Observe** (once per choice-free heartbeat iteration):
//!
//! ```text
//!   host: settle / act / resolve (no choice pending)
//!             |
//!             v
//!   h = hash_of(game, components)
//!             |
//!   h in visited window? --yes--> MandatoryLoop(LoopDraw)   (CR 104.4b, CR 733.4)
//!             | no                  window unchanged; the host makes the game a draw
//!             v
//!   visited[h] = steps; steps += 1
//!             |
//!   steps > K_max? -------yes--> StepBudgetExceeded(EngineFault)   (SRS 12.1 item 5)
//!             | no                  window cleared; NOT a game result; the host decides
//!             v
//!          Continue
//! ```
//!
//! **Growing numbers.** A chain of state-based actions that only gains life or puts counters on
//! objects never repeats its hash. If nothing reads those numbers, it is a mandatory loop all
//! the same (CR 104.4b): while the state-based actions are checked again and again, the
//! heartbeat keeps a [`GrowthRun`] and asks the host through
//! [`HeartbeatHost::loop_growth`](crate::turn::HeartbeatHost::loop_growth) (docs/DECISIONS.md
//! "#422 — Endless chains of state-based actions").
//!
//! **Runs of checks.** Consecutive checks of state-based actions that each perform something
//! (CR 704.3) are a run with a budget of its own: [`LoopConfig::run_checks`] checks, of which
//! [`LoopConfig::run_creating_checks`] may create objects. The heartbeat and the check while an
//! effect ends the turn or the combat phase judge it after `observe` said `Continue`:
//!
//! ```text
//!   Continue
//!      |
//!   a limit of the run used up? --yes--> StepBudgetExceeded(EngineFault)   (SRS 12.1 item 5)
//!      | no                               window cleared; NOT a game result; the host decides
//!      v
//!   check; it performed nothing? --yes--> the run ends
//!      | no
//!      v
//!   count the check, and whether it created an object; observe again
//! ```
//!
//! So a draw and a smaller `K_max` come first. A question to a player and the placement of
//! triggers also end a run (docs/DECISIONS.md "#436 — A budget for a run of state-based-action
//! checks").
//!
//! **Choices.** When a player must answer a choice, the host lists every possible answer as a
//! [`ChoiceAnswer`] (the hash of the state it leads to, from [`LoopDetector::hash_of`] on a
//! sandbox copy, and its [`AnswerRelation`]) and calls [`LoopDetector::choice_answered`]. The
//! choice counts as mandatory (window kept) only when every answer the loop calls for leads
//! back into the window and the player took one of them; anything else clears the window.
//! Answers the loop does not call for (CR 733.5) and the "[B]" of "[A] unless [B]" (CR 733.6)
//! never make a choice optional. The engine reading "a choice whose every answer leads back
//! into the same repeating cycle counts as mandatory" is SRS 12.1 item 3, not CR text
//! (docs/DECISIONS.md "#77 FP-075 — Choice classification").
//!
//! **What the host must supply.**
//! - [`LoopComponents`]: every rules-relevant part the game state does not hold, each under a
//!   stable name (non-empty, no `/`) as canonical bytes: zones and their order, objects and
//!   their evaluated characteristics, counters and designations on objects, the stack,
//!   pending triggers, the step and phase. Payloads must not contain monotonic bookkeeping
//!   (replay indices, event counters) or the loop can never repeat.
//! - For each choice, the [`AnswerRelation`] of each answer: `CalledForByLoop` for answers the
//!   loop's own objects call for (a pass, declining "[B]", a forced option); `Unrelated` for
//!   actions of objects not involved in the loop (CR 733.5); `UnlessAlternative` for the "[B]"
//!   of "[A] unless [B]" (CR 733.6). A "[B]" the player cannot perform is not offered at all
//!   (it is left out of the answers), so it counts as not chosen.
//!
//! **Shortcuts** (REQ-LOOP-001 item 4, CR 733.1b, CR 733.2, CR 733.3):
//!
//! ```text
//!   propose_shortcut(proposer, items, policy)          (CR 733.2a: no conditional actions;
//!             |                                          CR 733.1c: an enabled policy applies)
//!             v
//!   ShortcutRound::new(proposal, turn_order)
//!             |  each other player in turn order, starting after the proposer (CR 733.2b):
//!             |  respond(Accept) or respond(Shorten { at_index < current end })
//!             v
//!   RoundStatus::Agreed(ShortcutOutcome { end_index, shortened, must_differ })   (CR 733.2c)
//!             |  ShortcutCursor yields steps 0..end_index; the host takes them
//!             |  (interrupt() at a choice the proposal does not contain, or at game end)
//!             v
//!   must_differ: Some(proposed step)  -> check_choice / forbidden_choice: the player now with
//!                                        priority must make a different game choice
//! ```
//!
//! A proposal can also have a latest end ([`ShortcutProposal::until`]). The host stops there, for
//! example when the turn ends, however many steps are left.
//!
//! A fragmented loop (CR 733.3) is broken by [`fragmented_loop_chooser`] and
//! [`check_different_choice`]. A known loop is fast-forwarded by [`fast_forward_linear`] (closed
//! form over a linear per-iteration [`StateDelta`]) or [`fast_forward_iterative`] (bounded by a
//! step count, not a clock). [`TournamentLoopPolicy`] is a separate configuration layer, not
//! part of [`LoopConfig`]; all of its limits are host-supplied (CR 733.1c, REQ-LOOP-001 item 6).
//! The `SHORTCUT_RESPONSE` choice (REQ-NET-003) maps to [`ShortcutResponse`] and
//! [`ShortcutProposal::to_payload`].
//!
//! **Scope.** Only games without the limited range of influence option (including two-player
//! games) are handled: a mandatory loop is a draw for the game (CR 104.4b, CR 733.4). The
//! limited-range variant (CR 104.4f: a draw only for the players involved and those within
//! their range of influence) is NOT handled (M1 is 1v1).
//! The heartbeat asks the host for a projection before each settlement iteration.
//! Its detector is local to the choice protocol run, so suspension and replay
//! reconstruct the same observation window. The API host publishes a fault on
//! budget exhaustion, while a mandatory loop ends the game as a draw.
//!
//! **Determinism.** SHA-256 digests through `fineprint_base`, ordered containers only, no
//! floats, clock, globals or I/O; a bad component name is an error, never a panic
//! (REQ-CORE-001, REQ-CORE-006).

#![deny(missing_docs)]

mod detector;
mod growth;
mod hash;
mod run;
mod shortcut;
mod types;

#[cfg(test)]
mod detector_tests;
#[cfg(test)]
mod hash_tests;

pub use detector::LoopDetector;
pub use growth::GrowthRun;
pub(crate) use growth::Seen;
pub use hash::{rules_relevant_hash, rules_relevant_tree};
pub(crate) use run::CheckRun;
pub use shortcut::{
    FastForwardError, MAX_NESTING_DEPTH, MustDiffer, PolicyViolation, RoundStatus, ShortcutCursor,
    ShortcutError, ShortcutItem, ShortcutOutcome, ShortcutProposal, ShortcutResponse,
    ShortcutRound, ShortcutStep, StateDelta, TournamentLoopPolicy, check_different_choice,
    fast_forward_iterative, fast_forward_linear, fragmented_loop_chooser, propose_shortcut,
};
pub use types::{
    AnswerRelation, ChoiceAnswer, ChoiceClass, DEFAULT_K_MAX, DEFAULT_RUN_CHECKS,
    DEFAULT_RUN_CREATING_CHECKS, DEFINITION_ERROR, EngineFault, LoopComponents, LoopConfig,
    LoopDraw, LoopError, LoopVerdict, STEP_BUDGET_EXCEEDED, WORK_LIMIT_EXCEEDED,
};
