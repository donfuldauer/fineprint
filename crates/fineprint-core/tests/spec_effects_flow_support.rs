// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Shared helpers for the control-flow spec tests of `fineprint_core::effects`
//! (`execute_flow_instruction`; REQ-DSL-010, REQ-DSL-011, REQ-CORE-006). Black-box: written
//! from the #63 FP-061 brief only.
//!
//! The `spec_effects_flow*.rs` files include this file with `mod spec_effects_flow_support;`;
//! on its own it is an empty test target. It reuses the continuous-unit host
//! (`spec_effects_continuous_support.rs`, whose [`CHost`] implements `ContinuousHost` and
//! `FlowHost`, routes `execute_nested` to the real entry points and records every seam call)
//! and adds flow builders and answer helpers. Every card is synthetic and neutrally named (R5).

#![allow(dead_code, unused_imports)]

#[path = "spec_effects_continuous_support.rs"]
pub mod cbase;

pub use cbase::*;

/// Runs a flow instruction expecting no question.
pub fn frun(base: CHost, ctx: &EvalContext, instr: &Instruction) -> CRun {
    crun(base, Entry::Flow, ctx, instr)
}

/// Runs a flow instruction answering `answers` in order (exactly that many).
pub fn frun_with(
    base: CHost,
    ctx: &EvalContext,
    instr: &Instruction,
    answers: &[ChoiceResponse],
) -> CRun {
    crun_with(base, Entry::Flow, ctx, instr, answers)
}

/// `IF{cond, then, else?}`.
pub fn if_(
    cond: PredicateAST,
    then: Vec<Instruction>,
    otherwise: Option<Vec<Instruction>>,
) -> Instruction {
    Instruction::If {
        cond,
        then,
        otherwise,
    }
}

/// `FOR_EACH{iterator, bind?, body}`.
pub fn for_each(iterator: EventSubject, bind: Option<&str>, body: Vec<Instruction>) -> Instruction {
    Instruction::ForEach {
        include_gone: false,
        iterator,
        bind: bind.map(str::to_owned),
        body,
    }
}

/// `REPEAT{times, body}`.
pub fn repeat(times: ValueExpressionAST, body: Vec<Instruction>) -> Instruction {
    Instruction::Repeat {
        times,
        body,
        with_x: None,
    }
}

/// `REPEAT_WHILE{cond, maxIter, body}`.
pub fn repeat_while(cond: PredicateAST, max_iter: u32, body: Vec<Instruction>) -> Instruction {
    Instruction::RepeatWhile {
        cond,
        max_iter: std::num::NonZeroU32::new(max_iter).expect("maxIter >= 1"),
        body,
    }
}

/// `MAY{player, body}`.
pub fn may(player: PlayerSelectorAST, body: Vec<Instruction>) -> Instruction {
    Instruction::May {
        player,
        bind: None,
        body,
    }
}

/// `UNLESS{payer, cost, body}`.
pub fn unless(payer: PlayerSelectorAST, cost: Vec<CostAST>, body: Vec<Instruction>) -> Instruction {
    Instruction::Unless {
        mandatory: None,
        first_payer: None,
        cost_x: None,
        cost_times: None,
        unpaid_bind: None,
        mana_cost_of: None,
        mana_cost_less: None,
        if_paid: None,
        payer,
        cost,
        body,
    }
}

/// `PAY_LIFE{n}`.
pub fn pay_life(n: i64) -> CostAST {
    CostAST::PayLife { amount: lit(n) }
}

/// A mode `id` running `effect`.
pub fn mode(id: &str, effect: Vec<Instruction>) -> InstructionMode {
    InstructionMode {
        id: id.to_owned(),
        condition: None,
        targets: None,
        effect,
    }
}

/// `CHOOSE_MODE{chooser, min, max, modes}`.
pub fn choose_mode(
    chooser: PlayerSelectorAST,
    min: u32,
    max: u32,
    modes: Vec<InstructionMode>,
) -> Instruction {
    Instruction::ChooseMode {
        random: None,
        hidden: None,
        chooser,
        min,
        max,
        modes,
    }
}

/// `VOTE{voters, choice, store}`.
pub fn vote(voters: PlayerSelectorAST, choice: ChoiceSpec, store: &str) -> Instruction {
    Instruction::Vote {
        controller_first: None,
        voter_bind: None,
        voters,
        choice,
        store: store.to_owned(),
    }
}

/// `REMEMBER{key, into, value | objects}`.
pub fn remember(key: &str, into: MemoryStore, source: RememberSource) -> Instruction {
    Instruction::Remember {
        key: key.to_owned(),
        into,
        source,
    }
}

/// `SELECT_MODES{modes}`.
pub fn modes(m: &[u32]) -> ChoiceResponse {
    ChoiceResponse::SelectModes { modes: m.to_vec() }
}

/// `SUBMIT_PLAYER{player}`.
pub fn submit_player(p: PlayerId) -> ChoiceResponse {
    ChoiceResponse::SubmitPlayer { player: p }
}

/// The amounts of the `GAIN_LIFE` instructions among `nested`, in order (other instructions
/// give `None`).
pub fn gained(
    nested: &[(
        Instruction,
        std::collections::BTreeMap<String, Vec<Referent>>,
    )],
) -> Vec<Option<i64>> {
    nested
        .iter()
        .map(|(i, _)| match i {
            Instruction::GainLife {
                amount: ValueExpressionAST::Literal(n),
                ..
            } => Some(*n),
            _ => None,
        })
        .collect()
}

/// The value bound to `key` in each nested call's bindings.
pub fn bound(
    nested: &[(
        Instruction,
        std::collections::BTreeMap<String, Vec<Referent>>,
    )],
    key: &str,
) -> Vec<Option<Vec<Referent>>> {
    nested.iter().map(|(_, b)| b.get(key).cloned()).collect()
}
