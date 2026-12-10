// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Combat (REQ-TURN-002): the declare-attackers and declare-blockers constraint solvers, attack
//! and block costs, the `DECLARE_ATTACKERS` and `DECLARE_BLOCKERS` payloads (CR 506, 508.1,
//! 509.1) and the blocking and "becomes blocked" bookkeeping. See [`attack`] and [`block`] for
//! the procedures and the parameter conventions of the attack and block rule effects. There is
//! no damage-assignment-order step (SRS 5.2).

#![deny(missing_docs)]

pub mod attack;
pub mod block;

pub use attack::{
    AttackCandidate, AttackHost, AttackIllegal, AttackOptions, AttackOutcome, AttackState,
    Declaration, apply_protector_changes, attack_costs, attack_options, check_declaration,
    declare_attackers, declare_attackers_payload, max_requirements, requirements_obeyed,
    total_attack_cost,
};
pub use block::{
    BlockCandidate, BlockDeclaration, BlockEvents, BlockHost, BlockIllegal, BlockOptions,
    BlockOutcome, BlockState, apply_blocks, block_costs, block_options, block_requirements_obeyed,
    check_block_declaration, declare_blockers, declare_blockers_payload, max_block_requirements,
    total_block_cost,
};
