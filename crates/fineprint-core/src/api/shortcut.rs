// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Match-level shortcut protocol (REQ-LOOP-001, REQ-API-002).
use std::collections::BTreeSet;

use fineprint_base::ids::{ObjectId, PlayerId};

use super::super::wire::ShortcutWire;
use super::{
    AnswerWire, ApiError, ChoiceResponse, ExecutedEvent, PendingChoiceRequest, RequestId, Session,
    StepResult,
};
use crate::choice::{
    ChoiceOption, ChoiceOptions, ChoicePayload, ChoiceReason, ChoiceType, ShortcutUntil,
};
use crate::loops::{
    RoundStatus, ShortcutCursor, ShortcutItem, ShortcutProposal, ShortcutResponse, ShortcutRound,
    ShortcutStep, propose_shortcut,
};
use crate::view::OmniscientEvent;

const LIMIT: usize = 256;

fn invalid(e: impl std::fmt::Display) -> ApiError {
    ApiError::IllegalResponse(e.to_string())
}

/// Where an agreed shortcut ends at the latest ([`ShortcutUntil`]), as facts of its first step.
struct LatestEnd {
    until: Option<ShortcutUntil>,
    proposer: PlayerId,
    turn: u64,
    /// How many games are around the one it was proposed in (CR 730.1a).
    games: usize,
    stack: BTreeSet<ObjectId>,
}

impl LatestEnd {
    fn of(session: &Session, proposal: &ShortcutProposal) -> Self {
        Self {
            until: proposal.until(),
            proposer: proposal.proposer(),
            turn: session.live.game.turn().turn_number(),
            games: session.parents.len(),
            stack: session.live.stack_entries().iter().map(|e| e.id).collect(),
        }
    }

    /// Whether the turn ended, another game goes on, or the stack has a new object that another
    /// player than the proposer controls.
    fn reached(&self, session: &Session) -> bool {
        match self.until {
            None => false,
            Some(ShortcutUntil::EndOfTurn) => {
                let stack = session.live.stack_entries();
                session.parents.len() != self.games
                    || session.live.game.turn().turn_number() != self.turn
                    || stack
                        .iter()
                        .any(|e| e.controller != self.proposer && !self.stack.contains(&e.id))
            }
        }
    }
}

impl Session {
    pub(super) fn facade_request(&self, request_id: RequestId) -> Option<PendingChoiceRequest> {
        if let Some(round) = &self.shortcut {
            let mut payload = round.proposal().to_payload(LIMIT).ok()?;
            if let ChoicePayload::ShortcutResponse { sequence, .. } = &mut payload {
                sequence.truncate(usize::try_from(round.current_end()).ok()?);
            }
            // CR 733.2b. Only offer earlier choices made by this responder.
            // Accept remains available even for an empty prefix.
            let chooser = round.next_responder()?;
            let mut options = vec![ChoiceOption::Yes];
            let mut default_on_timeout = ChoiceResponse::Accept;
            for at_index in 0..round.current_end() {
                if round.proposal().step_at(at_index)?.player == chooser {
                    // A timeout never takes an action for the player, and choosing something else
                    // than a pass would be one.
                    let step = &round.proposal().step_at(at_index)?.choice;
                    let passes = serde_json::from_str::<ChoiceResponse>(step)
                        .is_ok_and(|a| a == ChoiceResponse::PassPriority);
                    if !passes && default_on_timeout == ChoiceResponse::Accept {
                        default_on_timeout = ChoiceResponse::Shorten { at_index };
                    }
                    options.push(ChoiceOption::Number(i64::try_from(at_index).ok()?));
                }
            }
            return Some(PendingChoiceRequest {
                request_id,
                chooser,
                choice_type: ChoiceType::ShortcutResponse,
                reason: ChoiceReason {
                    cr: "CR 733.2b".into(),
                    source: None,
                },
                min: 1,
                max: 1,
                hidden: false,
                reveal_to: round.turn_order().to_vec(),
                default_on_timeout,
                options: ChoiceOptions::Enumerated(options),
                payload,
            });
        }
        Some(self.project_request(self.chunk.as_ref()?.pending()?.clone(), request_id))
    }

    /// Use the same public request shape for interactive answers and local bots.
    pub(super) fn project_request(
        &self,
        mut request: PendingChoiceRequest,
        request_id: RequestId,
    ) -> PendingChoiceRequest {
        request.request_id = request_id;
        // REQ-CORE-004, CR 400.2. A cycled card can trigger from a library (CR 702.29c). The
        // player asked learns neither its id nor, later, which card it is.
        if let Some(id) = request.reason.source.filter(|&id| self.live.in_library(id)) {
            request.reason.source = None;
            // CR 614.12a. A card that enters from a library asks for a value before anyone can
            // see it: the question names it if the chooser knows it, and otherwise the spell or
            // ability that is resolving.
            if matches!(
                request.payload,
                ChoicePayload::ChooseOptionOrValue { .. } | ChoicePayload::ChooseCardName
            ) {
                let resolving = self.live.stack_entries().last();
                request.reason.source = if self.live.identifies(request.chooser, id) {
                    Some(id)
                } else {
                    resolving.map(|entry| entry.source.unwrap_or(entry.id))
                };
            }
            if let ChoicePayload::ChooseOptionalTrigger { description } = &mut request.payload
                && let Some(ability) = description.strip_prefix(&format!("object {} ", id.get()))
            {
                *description = format!("hidden card {ability}");
            }
        }
        if !self.parents.is_empty() {
            request.reason.cr = format!("Subgame {} · {}", self.parents.len(), request.reason.cr);
        }
        if let ChoicePayload::PriorityAction {
            can_pass,
            can_propose_shortcut,
            actions,
        } = &mut request.payload
        {
            *can_propose_shortcut &= self.excluded.is_none();
            if let Some(excluded) = &self.excluded {
                if *excluded == ChoiceResponse::PassPriority {
                    if let Some(alternative) = actions.first() {
                        *can_pass = false;
                        request.default_on_timeout = alternative.clone();
                    }
                } else {
                    actions.retain(|a| a != excluded);
                }
            }
        }
        request
    }

    pub(super) fn propose(
        &mut self,
        player: PlayerId,
        sequence: &[(PlayerId, ChoiceResponse)],
        until: Option<ShortcutUntil>,
    ) -> Result<StepResult, ApiError> {
        let request = self.pending().ok_or(ApiError::NoPendingChoice)?;
        if self.control.check_answerer(&request, player).is_err() {
            return Err(ApiError::NotYourChoice);
        }
        // CR 724.5, 733.2a. The player who decides proposes for the seat that has priority,
        // which is another one under player control.
        let seat = request.chooser;
        if !matches!(
            request.payload,
            ChoicePayload::PriorityAction {
                can_propose_shortcut: true,
                ..
            }
        ) {
            return Err(invalid("shortcut requires priority"));
        }
        if sequence.len() > LIMIT {
            return Err(invalid("shortcut exceeds 256 steps"));
        }
        // CR 800.4, 733.2a–b: keep the original seats for replay, but only
        // players still in the game can act in or negotiate a shortcut.
        let turn_order: Vec<_> = self
            .live
            .game
            .turn_order()
            .iter()
            .copied()
            .filter(|&p| !self.live.eliminated(p))
            .collect();
        let mut items = Vec::with_capacity(sequence.len());
        for (p, response) in sequence {
            self.check_player(*p)?;
            if !turn_order.contains(p) {
                return Err(invalid("shortcut actor has left the game"));
            }
            if response.choice_type() != ChoiceType::PriorityAction {
                return Err(invalid("expected a priority action"));
            }
            if until.is_some() && *response != ChoiceResponse::PassPriority {
                return Err(invalid("a shortcut until a point in time has only passes"));
            }
            items.push(ShortcutItem::Step(ShortcutStep {
                player: *p,
                choice: serde_json::to_string(response).map_err(super::internal)?,
            }));
        }
        let proposal = propose_shortcut(seat, items, None)
            .map_err(invalid)?
            .with_until(until);
        let (first, response) = sequence.first().ok_or_else(|| invalid("empty shortcut"))?;
        if *first != seat {
            return Err(ApiError::NotYourChoice);
        }
        request.validate(response).map_err(invalid)?;
        let round = ShortcutRound::new(proposal, turn_order).map_err(invalid)?;
        self.shortcut = Some(round);
        self.shortcuts.push((
            self.departures.len(),
            ShortcutWire {
                cancelled_by_departure: None,
                at: self.answers.len(),
                player: player.get(),
                sequence: sequence
                    .iter()
                    .map(|(p, a)| (p.get(), AnswerWire::from(a)))
                    .collect(),
                until,
            },
        ));
        self.delta = vec![OmniscientEvent::ChoiceMade { player }];
        Ok(self.result(Vec::new()))
    }

    pub(super) fn respond_shortcut(
        &mut self,
        player: PlayerId,
        answer: &ChoiceResponse,
    ) -> Result<Vec<ExecutedEvent>, ApiError> {
        let response = match answer {
            ChoiceResponse::Accept => ShortcutResponse::Accept,
            ChoiceResponse::Shorten { at_index } => ShortcutResponse::Shorten {
                at_index: *at_index,
            },
            _ => return Err(invalid("expected accept or shorten")),
        };
        let round = self.shortcut.as_mut().ok_or(ApiError::NoPendingChoice)?;
        let status = round.respond(player, response).map_err(invalid)?;
        self.delta = vec![OmniscientEvent::ChoiceMade { player }];
        let RoundStatus::Agreed(outcome) = status else {
            return Ok(Vec::new());
        };
        let round = self.shortcut.take().ok_or(ApiError::NoPendingChoice)?;
        let mut cursor = ShortcutCursor::new(round.proposal(), &outcome);
        let mut delta = std::mem::take(&mut self.delta);
        let mut events = Vec::new();
        let mut iterations = 0;
        let latest = LatestEnd::of(self, round.proposal());
        // Only inspect the next actual menu after agreement. No speculative
        // validation of opponents' private menus. Keep the completed prefix.
        while let Some(step) = cursor.next_step() {
            if latest.reached(self) {
                cursor.interrupt();
                break;
            }
            let answer: ChoiceResponse =
                serde_json::from_str(&step.choice).map_err(super::internal)?;
            if !self
                .pending()
                .is_some_and(|q| q.chooser == step.player && q.validate(&answer).is_ok())
            {
                cursor.interrupt();
                break;
            }
            match self.play_answer(answer) {
                Ok(batch) => events.extend(batch),
                Err(ApiError::IllegalResponse(_)) => {
                    cursor.interrupt();
                    break;
                }
                Err(e) => return Err(e),
            }
            iterations += 1;
            delta.append(&mut self.delta);
        }
        // CR 733.2c. After the latest end, the place that a player named was not reached.
        if iterations == outcome.end_index
            && !latest.reached(self)
            && let Some(different) = outcome.must_differ
        {
            let answer: ChoiceResponse =
                serde_json::from_str(&different.proposed.choice).map_err(super::internal)?;
            if self
                .pending()
                .is_some_and(|q| q.chooser == different.player && q.validate(&answer).is_ok())
            {
                self.excluded = Some(answer);
            }
        }
        delta.push(OmniscientEvent::ShortcutApplied {
            player: round.proposal().proposer(),
            iterations,
        });
        self.delta = delta;
        Ok(events)
    }
}
