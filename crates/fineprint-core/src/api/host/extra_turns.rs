// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Extra turns as the rest of the game sees them (CR 500.7, 614.10; REQ-TURN-003): the facts
//! `turn.extra` and `controller.begunExtraTurn`, and the rule `SKIP` with `turn: EXTRA`, which makes
//! players skip every extra turn.

use super::*;
use crate::turn::PlannedTurn;
use fineprint_base::encode::CanonicalEncode;
use fineprint_dsl::ability::{RuleKind, RuleModification};
use std::collections::BTreeSet;

const TURN: &str = "turn";
const EXTRA: &str = "EXTRA";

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
            rules
                .applying(RuleKind::Skip, p)
                .any(|e| e.modification.params.get("step").is_some_and(|v| v == step))
        }))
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
