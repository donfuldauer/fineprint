// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Combat (REQ-TURN-002): the declare-attackers constraint solver, attack costs and the
//! `DECLARE_ATTACKERS` payload (CR 506, 508.1). See [`attack`] for the procedure and the
//! parameter conventions of the attack rule effects.

#![deny(missing_docs)]

pub mod attack;

pub use attack::{
    AttackCandidate, AttackHost, AttackIllegal, AttackOptions, AttackOutcome, AttackState,
    Declaration, apply_protector_changes, attack_costs, attack_options, check_declaration,
    declare_attackers, declare_attackers_payload, max_requirements, requirements_obeyed,
    total_attack_cost,
};
