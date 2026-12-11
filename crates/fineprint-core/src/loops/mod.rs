// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Loop detection (REQ-LOOP-001 items 1, 2, 3 and 5; REQ-NFR-006; SRS 12.1): the canonical
//! rules-relevant hash, mandatory-loop detection, choices that cannot break a loop and the
//! `K_max` step budget.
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
//! **Scope.** Only games without the limited range of influence option (including two-player
//! games) are handled: a mandatory loop is a draw for the game (CR 104.4b, CR 733.4). The
//! limited-range variant (CR 104.4f: a draw only for the players involved and those within
//! their range of influence) is NOT handled (M1 is 1v1). Out of scope as well: the shortcut
//! protocol and fragmented loops (CR 733.2, CR 733.3; plan issue #78 FP-076), fast-forwarding
//! a known loop, wiring the detector into `crate::turn::run_heartbeat`, the game-result draw
//! itself (CR 104.1) and the `EngineFaultEvent` emission (a follow-up wiring issue).
//!
//! **Determinism.** SHA-256 digests through `fineprint_base`, ordered containers only, no
//! floats, clock, globals or I/O; a bad component name is an error, never a panic
//! (REQ-CORE-001, REQ-CORE-006).

#![deny(missing_docs)]

mod detector;
mod hash;
mod types;

#[cfg(test)]
mod detector_tests;
#[cfg(test)]
mod hash_tests;

pub use detector::LoopDetector;
pub use hash::{rules_relevant_hash, rules_relevant_tree};
pub use types::{
    AnswerRelation, ChoiceAnswer, ChoiceClass, DEFAULT_K_MAX, EngineFault, LoopComponents,
    LoopConfig, LoopDraw, LoopError, LoopVerdict, STEP_BUDGET_EXCEEDED,
};
