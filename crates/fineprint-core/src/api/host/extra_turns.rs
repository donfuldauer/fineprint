// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Extra turns as the rest of the game sees them (CR 500.7, 614.10; REQ-TURN-003): the facts
//! `turn.extra` and `controller.begunExtraTurn`, and the rule `SKIP` with `turn: EXTRA`, which makes
//! players skip every extra turn.

use super::*;
use crate::choice::{ChoicePayload, ChoiceResponse};
use crate::turn::PlannedTurn;
use fineprint_base::encode::CanonicalEncode;
use fineprint_dsl::ability::{RuleKind, RuleModification};
use fineprint_dsl::effect::Instruction;
use std::collections::BTreeSet;

const TURN: &str = "turn";
const EXTRA: &str = "EXTRA";
/// Any turn, which its player may skip as it would begin.
const ANY: &str = "ANY";
/// The players may skip it; `then` is what follows if they do.
const OPTIONAL: &str = "optional";
const THEN: &str = "then";

/// What the game remembers about extra turns.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::api) struct ExtraTurns {
    /// The current turn is an extra turn.
    pub(super) now: bool,
    /// The players who began an extra turn in this game.
    pub(super) begun: BTreeSet<PlayerId>,
}

impl ExtraTurns {
    /// REQ-CORE-006. Writes nothing before the first extra turn.
    pub(super) fn encode_pending(&self, out: &mut Vec<u8>) {
        if !self.begun.is_empty() {
            out.extend_from_slice(b"extra-turns-begun");
            self.now.encode_canonical(out);
            self.begun.encode_canonical(out);
        }
    }
}

/// REQ-ING-008. What keeps a `SKIP` rule from being carried out: only the untap, upkeep and
/// draw steps and extra turns can be skipped by a rule.
pub(super) fn skipped_turn_fault(rule: &RuleModification) -> Option<String> {
    if rule.kind != RuleKind::Skip {
        return None;
    }
    if rule.params.contains_key(OPTIONAL) || rule.params.contains_key(THEN) {
        let param = |key: &str| rule.params.get(key);
        let window = match (param(TURN), param("step")) {
            (Some(turn), None) => turn == ANY,
            (None, Some(step)) => step == "DRAW" || step == "UPKEEP",
            _ => false,
        };
        let known = [OPTIONAL, THEN, TURN, "step", "players"];
        let sound = window
            && rule.cost.is_none()
            && param(OPTIONAL).is_some_and(|v| v == true)
            && param("players").is_some()
            && param(THEN).is_none_or(|v| {
                serde_json::from_value::<Vec<Instruction>>(v.clone()).is_ok_and(|then| {
                    !then.is_empty() && then.iter().all(super::instructions::supported)
                })
            })
            && rule.params.keys().all(|k| known.contains(&k.as_str()));
        return (!sound).then(|| {
            "SKIP by choice: optional true, players, step DRAW or UPKEEP or turn ANY, and then"
                .into()
        });
    }
    let Some(turn) = rule.params.get(TURN) else {
        let known = rule
            .params
            .get("step")
            .is_some_and(|s| s == "DRAW" || s == "UPKEEP" || s == "UNTAP");
        return (!known).then(|| "SKIP: it needs step UNTAP, UPKEEP or DRAW, or turn EXTRA".into());
    };
    let mut keys = rule.params.keys();
    let sound = turn == EXTRA && keys.all(|k| matches!(k.as_str(), TURN | "players"));
    (!sound).then(|| "SKIP of turns: it needs turn EXTRA and players, and nothing else".into())
}

impl World {
    /// CR 614.10. Whether an effect makes `player` skip every extra turn.
    pub(super) fn skips_extra_turns(&self, player: PlayerId) -> bool {
        self.live_rules().is_ok_and(|rules| {
            rules
                .applying(RuleKind::Skip, player)
                .any(|e| e.modification.params.get(TURN).is_some_and(|t| t == EXTRA))
        })
    }

    /// CR 614.10. Whether an effect makes `active` skip each `step`. CR 805.8: the team skips it if
    /// any member does.
    pub(in crate::api) fn skips_step(
        &self,
        active: PlayerId,
        step: &str,
    ) -> Result<bool, Interrupt> {
        let rules = self.live_rules()?;
        Ok(crate::format::paired::members(&self.game, active).any(|p| {
            rules.applying(RuleKind::Skip, p).any(|e| {
                let params = &e.modification.params;
                params.get("step").is_some_and(|v| v == step) && !params.contains_key(OPTIONAL)
            })
        }))
    }

    /// CR 614.1b, 614.10. Whether the player of the step `step` of `active`, or of their turn
    /// without a step, skips it by a rule that lets them. What the rule adds has happened then.
    pub(super) fn skips_by_choice(
        &mut self,
        active: PlayerId,
        step: Option<&str>,
        choices: &mut ChoiceContext<'_>,
    ) -> Result<bool, Interrupt> {
        let rules = self.live_rules()?;
        let (key, value) = step.map_or((TURN, ANY), |step| ("step", step));
        let members: Vec<_> = crate::format::paired::members(&self.game, active).collect();
        for p in members {
            for entry in rules.applying(RuleKind::Skip, p) {
                let params = &entry.modification.params;
                let Some(source) = entry.source else {
                    continue;
                };
                if !params.contains_key(OPTIONAL) || params.get(key).is_none_or(|v| v != value) {
                    continue;
                }
                let answer = super::replacement::ask_with_reason(
                    choices,
                    p,
                    source,
                    ChoicePayload::ChooseOptionalTrigger {
                        description: "skip".into(),
                    },
                    ChoiceResponse::No,
                    "CR 614.10",
                )?;
                if answer != ChoiceResponse::Yes {
                    continue;
                }
                let then = params.get(THEN).cloned();
                let then = then.and_then(|v| serde_json::from_value::<Vec<Instruction>>(v).ok());
                if let Some(then) = then {
                    let mut ctx = self.linked_context(entry.controller, source);
                    ctx.that_player = Some(p);
                    self.perform_replacement(choices, ctx, "rule.skip", &then)?;
                }
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Notes whether the turn that is about to begin is an extra turn.
    pub(super) fn note_extra_turn(&mut self, turn: &PlannedTurn) {
        let extra = &mut self.play.extra_turns;
        extra.now = turn.extra;
        if turn.extra {
            let team = crate::format::paired::members(&self.game, turn.player);
            extra.begun.extend(team);
        }
    }
}
