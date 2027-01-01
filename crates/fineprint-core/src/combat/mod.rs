// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Combat (REQ-TURN-002): the declare-attackers and declare-blockers constraint solvers, attack
//! and block costs, the `DECLARE_ATTACKERS` and `DECLARE_BLOCKERS` payloads (CR 506, 508.1,
//! 509.1), the blocking and "becomes blocked" bookkeeping, and the combat damage step(s) with
//! trample lethal floors, validation and simultaneous dealing, and the end-of-combat removal
//! (CR 510, 511.3). See [`attack`], [`block`] and [`damage`] for the procedures and the
//! parameter conventions of the attack and block rule effects. There is no
//! damage-assignment-order step (SRS 5.2).

#![deny(missing_docs)]

pub mod attack;
pub mod block;
pub mod damage;

pub use attack::{
    AttackCandidate, AttackHost, AttackIllegal, AttackOptions, AttackOutcome, AttackState,
    Declaration, apply_protector_changes, attack_costs, attack_options, attack_witness,
    check_declaration, declare_attackers, declare_attackers_payload, max_requirements,
    requirements_obeyed, total_attack_cost,
};
pub(crate) use block::could_block_all;
pub use block::{
    BlockCandidate, BlockDeclaration, BlockEvents, BlockHost, BlockIllegal, BlockOptions,
    BlockOutcome, BlockState, apply_blocks, block_costs, block_options, block_requirements_obeyed,
    block_witness, check_block_declaration, declare_blockers, declare_blockers_payload,
    max_block_requirements, total_block_cost,
};
pub(crate) use damage::assigning;
pub use damage::{
    Assignment, Attacked, CombatDamage, CombatantFacts, DamageHost, DamageIllegal, DamageOutcome,
    DamageStart, DamageState, DamageStep, MAX_ASSIGNMENT_ATTEMPTS, Trample, begin_damage,
    check_assignment, combat_damage_step, end_combat, lethal_floor, participants,
};
