// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Deterministic rules engine core of Fine Print (rules crate).

#![forbid(unsafe_code)]

/// Legal-action generation for the priority player: land plays, casts, activations and special actions, prohibitions evaluated last (REQ-DSL-013, REQ-ARCH-002).
pub mod actions;
/// The public engine API facade: `IRulesEngine` and `RulesEngine`, a synchronous state-transition library with no I/O (REQ-API-001, REQ-API-002, REQ-ARCH-000).
pub mod api;
/// Casting a spell and activating an ability, steps 0-5: checkpoint, announce, modes, costs, targets, division and the legality check, with rollback (REQ-CAST-001).
pub mod casting;
/// The choice protocol: pending choice requests, responses, generation from choice specs, validation and deterministic suspend/resume (REQ-NET-003, REQ-DSL-011).
pub mod choice;
/// Combat: the declare-attackers constraint solver, attack costs and the DECLARE_ATTACKERS payload (REQ-TURN-002).
pub mod combat;
/// Game, player and permanent designations: monarch, initiative, dungeons and venture, day/night, the Ring, speed, the city's blessing (REQ-SUB-003).
pub mod designations;
/// Effect instructions: the zone family and the damage, life and removal family over an effect host, every change through the replacement bus (REQ-DSL-010, REQ-DSL-011).
pub mod effects;
/// Game events, execution primitives, the executed-event log and the history ledger (REQ-EVENT-001, REQ-DSL-003).
pub mod events;
/// Determinized forking: a deep copy, or a copy in which everything one player cannot know is resampled consistently with what they observed, reseeded from the fork salt (REQ-API-004, REQ-CORE-004).
pub mod fork;
/// Match configuration: FormatConfig, versioned ban-list references, constructed presets and deck validation (REQ-FMT-001, REQ-ING-008, REQ-FMT-004).
pub mod format;
/// The DSL interpreter's expression layer: references, selectors, predicates and integer value expressions (REQ-DSL-003, REQ-ARCH-002).
pub mod interp;
pub mod interp_env;
/// The keyword macro registry: keywords defined once as parameterized macros with their CR reference, expanding into generic AST nodes and keyword facts; the evergreen keywords (REQ-DSL-014).
pub mod keywords;
/// Who knows what, shuffle knowledge and the redacted per-player zones view (REQ-CORE-004).
pub mod knowledge;
/// The layer system: continuous-effect registry, evaluation through layers 1a-7d and timestamps (REQ-LAYER-001, REQ-CORE-002).
pub mod layers;
/// Base characteristics per card layout and zone, and mana value per layout (REQ-OBJ-002).
pub mod layouts;
/// Loop detection: the rules-relevant incremental Merkle hash, mandatory-loop draws, choices that cannot break a loop and the K_max step budget (REQ-LOOP-001).
pub mod loops;
/// Mana: the per-player mana pool with per-unit restrictions and riders, and the payment planner (REQ-CAST-001).
pub mod mana;
/// Last known information, per-object Memory and the Linked Store (REQ-CORE-003, REQ-CORE-007).
pub mod memory;
/// Native effects: the registry keyed by `id@version`, the invocation contract over the effect host, conservative declarations, load-time rejection and usage counts (REQ-DSL-015).
pub mod native;
/// Object characteristics, mana value, colors, color identity and type validation (REQ-OBJ-001).
pub mod objects;
/// Permanent state on the battlefield: status, designations, control, attachments, combat (REQ-ZONE-001).
pub mod permanent;
/// New names for every id in a state, for determinized forks (REQ-API-004).
pub(crate) mod rename;
/// The replacement and prevention bus: collection, precedence tiers, choice, shields, child events (REQ-EVENT-001).
pub mod replacement;
/// Replay logs: the `.fpreplay` format and header, the recording engine wrapper, drift detection and strict replay, and the golden-replay harness (REQ-API-005).
pub mod replay;
/// Resolution of the top object of the stack: target and intervening-if rechecks, instructions and the final step (REQ-CAST-002).
pub mod resolve;
/// Sandbox commands: developer and puzzle controls, the always-on `sandboxed` flag and snapshot rewind (REQ-API-003).
pub mod sandbox;
/// State-based actions: the data-driven registry of CR 704.5a-704.5i and the simultaneous check-and-perform pass (REQ-SBA-001).
pub mod sba;
/// The `.pzl` scenario format, its defensive loader, the runner and the reference host (REQ-TEST-001).
pub mod scenario;
/// The root game-state value: players, turn position, PRNG, ID generators (REQ-CORE-001).
pub mod state;
pub mod support;
/// Trigger detection: look-back classification, event matching, intervening-if, trigger limits and the waiting-trigger queue (REQ-EVENT-002).
pub mod triggers;
/// The turn structure: the priority-and-SBA heartbeat (REQ-TURN-001).
pub mod turn;
/// Checkpoints, rollback, nested durable sub-transactions and the sandbox snapshot store (REQ-CORE-005).
pub mod txn;
/// Redacted player and spectator views, the omniscient state and their wire schema (REQ-NET-001, REQ-NET-002, REQ-CORE-004).
pub mod view;
/// Zones, the zone-move primitive and the CR 400.7 exception registry (REQ-ZONE-001, REQ-CORE-002).
pub mod zones;
