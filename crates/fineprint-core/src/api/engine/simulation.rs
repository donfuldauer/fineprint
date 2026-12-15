// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Synchronous bot driver for disposable simulations (REQ-TEST-001).
use super::{
    ApiError, ChoiceError, ChoiceResponse, MAX_RUNS, MatchSessionId, PendingChoiceRequest,
    RequestId, RulesEngine, internal,
};
use crate::api::{GameOver, UNSUPPORTED, host::advance};
use crate::choice::{ChoiceContext, Interrupt};
use fineprint_base::hash::Digest;

impl RulesEngine {
    /// Simulate a fresh match without mutating it or publishing events. Only for trusted
    /// local bots that answer every seat. Uses the normal game-start and turn procedures.
    ///
    /// # Errors
    /// An unknown or already played session, exhausted budget, unanswered request or rules error.
    pub fn simulate_match(
        &self,
        session: MatchSessionId,
        mut budget: usize,
        mut answer: impl FnMut(&PendingChoiceRequest) -> Option<ChoiceResponse> + Send + Sync,
    ) -> Result<GameOver, ApiError> {
        let s = self.session(session)?;
        if s.state_version() != 0 || s.sandbox.sandboxed() || s.shortcut.is_some() {
            return Err(internal("simulation requires a fresh match"));
        }
        let mut world = s
            .chunk
            .as_ref()
            .ok_or(ApiError::NoPendingChoice)?
            .base()
            .clone();
        let mut offset = 0_u64;
        let mut recorded: Vec<(Digest, ChoiceResponse)> = Vec::new();
        for _ in 0..MAX_RUNS {
            let mut next = world.clone();
            let previous = recorded.len();
            let mut index = 0;
            let mut choose = |q: &PendingChoiceRequest| {
                let digest = q.digest();
                if let Some((expected, response)) = recorded.get(index) {
                    if digest != *expected {
                        return Err(ChoiceError::Divergence { index });
                    }
                    index += 1;
                    return Ok(response.clone());
                }
                let request =
                    s.project_request(q.clone(), RequestId::new(offset + q.request_id.get()));
                s.control
                    .check_answerer(&request, request.chooser)
                    .map_err(|_| ChoiceError::NotPending)?;
                loop {
                    budget = budget.checked_sub(1).ok_or_else(|| ChoiceError::Invalid {
                        request_id: request.request_id,
                        explanation: "simulation budget exceeded".into(),
                    })?;
                    let response = answer(&request).ok_or_else(|| ChoiceError::Invalid {
                        request_id: request.request_id,
                        explanation: "bot cannot answer".into(),
                    })?;
                    if request.validate(&response).is_ok() {
                        recorded.push((digest, response.clone()));
                        index += 1;
                        return Ok(response);
                    }
                }
            };
            let mut ctx = ChoiceContext::inline(&mut choose);
            next.play.inline_subgames = true;
            let result = advance(&mut next, &mut ctx);
            if let Some(err) = ctx.protocol_error() {
                return Err(internal(err));
            }
            if index < previous {
                return Err(internal(ChoiceError::Divergence { index }));
            }
            match result {
                Ok(()) => {
                    if next.play.loop_paused {
                        return Err(ApiError::Internal(
                            crate::loops::STEP_BUDGET_EXCEEDED.into(),
                        ));
                    }
                    if let Some(over) = next.game_over {
                        return Ok(over);
                    }
                    world = next;
                    offset += recorded.len() as u64;
                    recorded.clear();
                }
                // An answer can validate individually but fail a combined constraint.
                // Replay only on rejection, omitting exactly the last proposal.
                Err(Interrupt::Error(ChoiceError::Procedure(message)))
                    if recorded.len() > previous && !message.starts_with(UNSUPPORTED) =>
                {
                    recorded.pop();
                }
                Err(err) => return Err(internal(err)),
            }
        }
        Err(internal("simulation exceeded run limit"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{
        IRulesEngine, PlayerAction,
        test_support::{scripted, started},
    };
    use crate::format::TimeoutPolicy;

    #[test]
    fn seeded_decisions_match_interactive_engine_including_rejections() {
        for seed in [0, 17] {
            let (engine, id) = started(TimeoutPolicy::AutoPass, seed);
            let original = engine.serialize_state(id).unwrap();
            let (mut live, other) = started(TimeoutPolicy::AutoPass, seed);
            let mut tries = 0;
            let result = engine
                .simulate_match(id, 500, |request| {
                    let pending = live.get_pending_choice(other).unwrap().unwrap();
                    assert_eq!(*request, pending);
                    tries += 1;
                    let (player, mut action) = scripted(&live, other).unwrap();
                    let reject = tries == 1 || tries == 6;
                    if reject {
                        action = PlayerAction::Respond {
                            request_id: pending.request_id,
                            response: ChoiceResponse::CancelAndRollback,
                        };
                    }
                    let PlayerAction::Respond { response, .. } = action.clone();
                    let outcome = live.submit_action(other, player, action);
                    if reject {
                        assert!(matches!(outcome, Err(ApiError::IllegalResponse(_))));
                    } else {
                        outcome.unwrap();
                    }
                    Some(response)
                })
                .unwrap();
            assert!(tries > 6);
            assert_eq!(live.game_over(other).unwrap(), Some(result));
            assert_eq!(original, engine.serialize_state(id).unwrap());
            assert!(live.simulate_match(other, 10, |_| None).is_err());
        }
    }

    #[test]
    fn rejected_answers_count_against_budget() {
        let (engine, id) = started(TimeoutPolicy::AutoPass, 45);
        let mut tries = 0;
        assert!(
            engine
                .simulate_match(id, 3, |_| {
                    tries += 1;
                    Some(ChoiceResponse::CancelAndRollback)
                })
                .is_err()
        );
        assert_eq!(tries, 3);
        assert!(engine.simulate_match(id, 1, |_| None).is_err());
    }
}
