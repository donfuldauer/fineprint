// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The suspend/resume driver (REQ-NET-003, REQ-CORE-001): deterministic re-execution of a
//! synchronous procedure from a base checkpoint with the recorded answer list (docs/DECISIONS.md,
//! "#28 FP-027 — Suspension design: deterministic re-execution with a recorded answer list").

use core::fmt;
use std::sync::Arc;

use fineprint_base::ids::{ObjectId, PlayerId};

use fineprint_base::hash::Digest;

use super::ChoiceType;
use super::{
    ChoiceError, ChoiceOptions, ChoicePayload, ChoiceResponse, PendingChoiceRequest, RequestId,
};
use crate::txn::Transactional;

/// Why a procedure stopped before producing its output (REQ-NET-003).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Interrupt {
    /// A player must decide: the request returned by [`ChoiceContext::ask`]. Propagate it with
    /// `?` unchanged.
    Pending(Box<PendingChoiceRequest>),
    /// The procedure failed.
    Error(ChoiceError),
}

impl From<ChoiceError> for Interrupt {
    fn from(e: ChoiceError) -> Interrupt {
        Interrupt::Error(e)
    }
}

impl fmt::Display for Interrupt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Interrupt::Pending(r) => write!(
                f,
                "suspended on request {} ({})",
                r.request_id, r.choice_type
            ),
            Interrupt::Error(e) => write!(f, "{e}"),
        }
    }
}

#[cfg(feature = "simulation")]
type Answerer<'a> =
    dyn FnMut(&PendingChoiceRequest) -> Result<ChoiceResponse, ChoiceError> + Send + Sync + 'a;

#[cfg(feature = "simulation")]
struct Inline<'a>(&'a mut Answerer<'a>);

#[cfg(feature = "simulation")]
impl fmt::Debug for Inline<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Inline")
    }
}

/// CR 800.4f-h. A player can leave while a procedure is suspended.
#[derive(Debug, Default)]
pub(crate) struct Departures {
    pub(crate) order: Vec<PlayerId>,
    pub(crate) losses: Vec<(u64, PlayerId)>,
    pub(crate) controllers: std::collections::BTreeMap<ObjectId, PlayerId>,
}

/// The ask channel of one procedure run (REQ-NET-003).
///
/// It replays the recorded answers in order and suspends at the first unanswered ask. A
/// procedure gets it from a [`ChoiceSession`]; it holds no global state (R3).
#[derive(Debug)]
pub struct ChoiceContext<'a> {
    pub(crate) departures: Departures,
    answers: &'a [ChoiceResponse],
    capture: Vec<ChoiceTrace>,
    replay_ids: &'a [RequestId],
    digests: &'a [Digest],
    /// Previously accepted choices inside an action interrupted by a sandbox
    /// edit. Revalidate them without consuming new replies or request ids.
    interrupted: std::collections::VecDeque<(ChoiceResponse, bool)>,
    /// Already validated local asks, excluded from the new answer list.
    resumed: usize,
    /// New answers consumed so far in this run.
    position: usize,
    /// Every answer consumed so far in this run, resumed ones included. The answer to the
    /// question with id `n` is at index `n`.
    consumed: Vec<ChoiceResponse>,
    /// In a determinized fork, how many of the new answers were given in the match (REQ-API-004).
    given: Option<usize>,
    /// In a determinized fork, the question of each consumed answer.
    asked: Vec<Asked>,
    /// The digest of the request this run suspended on, once it has.
    suspended: Option<Digest>,
    /// A protocol misuse seen in this run (reported even if the procedure swallows it).
    misuse: Option<ChoiceError>,
    #[cfg(feature = "simulation")]
    inline: Option<Inline<'a>>,
    /// Sandbox settlement and test hook (F95): answer every unrecorded ask with its `default_on_timeout` instead of
    /// suspending, so a unit test can drive a long procedure in one run.
    auto_default: bool,
    pub(crate) loops: Option<crate::loops::LoopDetector>,
    pub(crate) supports_shortcuts: bool,
    pub(crate) shortcut_passes: u64,
    pub(crate) paying_unless: bool,
    pub(crate) loop_halted: bool,
    pub(crate) plan: Option<crate::turn::TurnScheduler>,
}

// A local replay of a procedure already completed on scratch. Only the
// enclosing session consumes real answers, routes seats, or records loops.
// Preserve each original request id because a routed prompt can consume
// zero or multiple external replies, including during a sandbox resume.
#[derive(Debug, Default)]
pub(crate) struct ChoiceTrace {
    ids: Vec<RequestId>,
    digests: Vec<Digest>,
    answers: Vec<ChoiceResponse>,
}

impl ChoiceTrace {
    pub(crate) fn replay<T>(
        &self,
        run: impl FnOnce(&mut ChoiceContext<'_>) -> Result<T, Interrupt>,
    ) -> Result<T, Interrupt> {
        let mut local = ChoiceContext::new(&self.answers, &self.digests);
        local.replay_ids = &self.ids;
        let result = run(&mut local);
        if local.position != self.answers.len()
            || local.suspended.is_some()
            || local.misuse.is_some()
        {
            return Err(ChoiceError::Divergence {
                index: local.position,
            }
            .into());
        }
        result
    }
}

impl<'a> ChoiceContext<'a> {
    fn new(answers: &'a [ChoiceResponse], digests: &'a [Digest]) -> ChoiceContext<'a> {
        ChoiceContext {
            answers,
            capture: Vec::new(),
            replay_ids: &[],
            digests,
            interrupted: Default::default(),
            resumed: 0,
            position: 0,
            consumed: Vec::new(),
            given: None,
            asked: Vec::new(),
            departures: Departures::default(),
            suspended: None,
            misuse: None,
            #[cfg(feature = "simulation")]
            inline: None,
            auto_default: false,
            loops: None,
            supports_shortcuts: false,
            shortcut_passes: 0,
            paying_unless: false,
            loop_halted: false,
            plan: None,
        }
    }

    /// Drive the same asks synchronously in a disposable simulation.
    #[cfg(feature = "simulation")]
    pub(crate) fn inline(answer: &'a mut Answerer<'a>) -> Self {
        Self {
            inline: Some(Inline(answer)),
            ..Self::new(&[], &[])
        }
    }

    #[cfg(feature = "simulation")]
    pub(crate) fn protocol_error(&self) -> Option<ChoiceError> {
        self.misuse.clone()
    }

    /// A component-only call can report a pending decision to its caller,
    /// but cannot supply a player response. The facade uses a ChoiceSession.
    pub(crate) fn interactive() -> ChoiceContext<'static> {
        ChoiceContext::new(&[], &[])
    }

    /// Test and noninteractive procedure hook (F95): a context with no recorded answers that answers every ask with the
    /// request's `default_on_timeout` instead of suspending. Asks are checked exactly as on the
    /// live path (id, well-formedness, valid default); nothing is recorded. Not part of any
    /// session: [`ChoiceSession`] never builds one.
    pub(crate) fn auto_default() -> ChoiceContext<'static> {
        ChoiceContext {
            auto_default: true,
            ..ChoiceContext::new(&[], &[])
        }
    }
}

impl ChoiceContext<'_> {
    pub(crate) fn capture<T>(&mut self, run: impl FnOnce(&mut Self) -> T) -> (T, ChoiceTrace) {
        self.capture.push(ChoiceTrace::default());
        let result = run(self);
        (result, self.capture.pop().unwrap_or_default())
    }

    /// Gives these answers again. The first `given` were given in the match of which this is a
    /// determinized fork.
    pub(crate) fn resume_interrupted(&mut self, answers: Vec<ChoiceResponse>, given: usize) {
        let answers = answers.into_iter().enumerate();
        self.interrupted
            .extend(answers.map(|(n, answer)| (answer, n < given)));
    }

    /// The id the next [`ChoiceContext::ask`] must carry: the 0-based position of that ask in
    /// this run's ask sequence (REQ-NET-003).
    #[must_use]
    pub fn next_request_id(&self) -> RequestId {
        if let Some(&id) = self.replay_ids.get(self.position) {
            return id;
        }
        RequestId::new(
            u64::try_from(self.position.saturating_add(self.resumed)).unwrap_or(u64::MAX),
        )
    }

    /// The answers this run consumed from the question `from` on.
    pub(crate) fn answers_since(&self, from: u64) -> &[ChoiceResponse] {
        usize::try_from(from)
            .ok()
            .and_then(|from| self.consumed.get(from..))
            .unwrap_or_default()
    }

    /// Records from now on what is asked. The first `given` new answers were given in the match
    /// of which this is a determinized fork (REQ-API-004).
    pub(crate) fn watch(&mut self, given: usize) {
        self.given = Some(given);
    }

    /// How many answers given in the match are still to come, without the resumed ones.
    pub(crate) fn given_left(&self) -> usize {
        self.given.unwrap_or(0).saturating_sub(self.position)
    }

    fn consume(&mut self, request: &PendingChoiceRequest, answer: &ChoiceResponse, given: bool) {
        self.consumed.push(answer.clone());
        if self.given.is_some() {
            self.asked.push(Asked::of(request, answer, given));
        }
    }

    /// The questions of [`Self::answers_since`] in a determinized fork.
    pub(crate) fn asked_since(&self, from: u64) -> &[Asked] {
        usize::try_from(from)
            .ok()
            .and_then(|from| self.asked.get(from..))
            .unwrap_or_default()
    }

    /// Whether questions go to players. A context that answers each one by its default asks nobody,
    /// although its request ids move too.
    pub(crate) fn asks_players(&self) -> bool {
        !self.auto_default
    }

    /// The id of the last question this run asked, whose answer is the one to refuse.
    pub(crate) fn last_request_id(&self) -> RequestId {
        let last = self.position.saturating_sub(1);
        if let Some(&id) = self.replay_ids.get(last) {
            return id;
        }
        RequestId::new(u64::try_from(last.saturating_add(self.resumed)).unwrap_or(u64::MAX))
    }

    /// Asks a player to decide (REQ-NET-003).
    ///
    /// If this ask already has a recorded answer, returns it (after checking that `request`
    /// equals the request that answer was accepted for); otherwise returns
    /// [`Interrupt::Pending`], which the procedure must propagate with `?`.
    ///
    /// # Errors
    /// [`Interrupt::Pending`] (suspend here), or [`Interrupt::Error`] with
    /// [`ChoiceError::RequestIdMismatch`] (the id is not [`ChoiceContext::next_request_id`]),
    /// [`ChoiceError::Divergence`] (the request differs from the recorded one),
    /// [`ChoiceError::Procedure`] (asking again after a suspension, or a malformed request whose
    /// [`ValidatorContract`](super::ValidatorContract) `min`/`max` differ from the request's
    /// `min`/`max`) or [`ChoiceError::InvalidDefault`] (the request's `default_on_timeout` does
    /// not pass [`PendingChoiceRequest::validate`]). A malformed request is never published,
    /// whether the ask is replayed or live.
    pub fn ask(&mut self, request: PendingChoiceRequest) -> Result<ChoiceResponse, Interrupt> {
        self.ask_related(request, false)
    }

    pub(crate) fn ask_related(
        &mut self,
        request: PendingChoiceRequest,
        unless: bool,
    ) -> Result<ChoiceResponse, Interrupt> {
        let forced = matches!(&request.options, ChoiceOptions::Enumerated(options) if options.len()==1 && request.min==1 && request.max==1);
        let captured = (!self.capture.is_empty()).then(|| (request.request_id, request.digest()));
        let answer = if self.departures.losses.is_empty() {
            self.ask_inner(request)?
        } else {
            self.ask_remaining(request)?
        };
        if let Some((id, digest)) = captured {
            for trace in &mut self.capture {
                trace.ids.push(id);
                trace.digests.push(digest);
                trace.answers.push(answer.clone());
            }
        }
        if let Some(detector) = self.loops.as_mut() {
            use crate::loops::AnswerRelation::*;
            // CR 733.5, 733.6. A pass and declining the alternative continue the
            // current procedure. Taking an outside action starts a new window.
            let relation = match answer {
                ChoiceResponse::PassPriority => CalledForByLoop,
                ChoiceResponse::No if unless => CalledForByLoop,
                ChoiceResponse::Yes if unless => UnlessAlternative,
                ChoiceResponse::DeclineOptionalPayment if self.paying_unless => CalledForByLoop,
                ChoiceResponse::PayCosts { .. } if self.paying_unless => UnlessAlternative,
                _ if forced => CalledForByLoop,
                _ => Unrelated,
            };
            detector.record_continuation(relation);
        }
        Ok(answer)
    }

    fn ask_remaining(
        &mut self,
        mut request: PendingChoiceRequest,
    ) -> Result<ChoiceResponse, Interrupt> {
        use super::{ChoicePayload, ChoiceReason, ChoiceType, ValidatorContract, ValidatorRule};
        let at = self.next_request_id().get();
        let departed = |p| {
            self.departures
                .losses
                .iter()
                .any(|&(index, player)| index <= at && player == p)
        };
        if !departed(request.chooser) {
            return self.ask_inner(request);
        }
        // CR 800.4f. No one pays a departed player's optional costs.
        if matches!(
            request.payload,
            ChoicePayload::PayManaAndCosts { optional: true, .. }
        ) {
            return Ok(ChoiceResponse::DeclineOptionalPayment);
        }
        if request.hidden
            || matches!(
                request.choice_type,
                ChoiceType::PriorityAction
                    | ChoiceType::MulliganDecision
                    | ChoiceType::DeclareAttackers
                    | ChoiceType::DeclareBlockers
                    | ChoiceType::PayManaAndCosts
            )
        {
            return Ok(request.default_on_timeout);
        }
        let order = &self.departures.order;
        let start = order
            .iter()
            .position(|&p| p == request.chooser)
            .unwrap_or_default();
        let mut players: Vec<_> = order
            .iter()
            .cycle()
            .skip(start)
            .take(order.len())
            .copied()
            .filter(|&p| !departed(p))
            .collect();
        let Some(&next) = players.first() else {
            return Ok(request.default_on_timeout);
        };
        request.chooser = next;
        // CR 800.4g. The object controller chooses a replacement opponent.
        // A rule choice instead passes directly to the next seat (CR 800.4h).
        if let Some(controller) = request
            .reason
            .source
            .and_then(|id| self.departures.controllers.get(&id).copied())
            .filter(|&p| !departed(p))
        {
            if players.len() > 1 {
                players.retain(|&p| p != controller);
            }
            let selection = PendingChoiceRequest {
                request_id: self.next_request_id(),
                chooser: controller,
                choice_type: ChoiceType::ChoosePlayer,
                reason: ChoiceReason {
                    cr: "CR 800.4g".to_string(),
                    source: request.reason.source,
                },
                min: 1,
                max: 1,
                hidden: false,
                reveal_to: vec![],
                default_on_timeout: ChoiceResponse::SubmitPlayer { player: players[0] },
                options: ChoiceOptions::Validator(ValidatorContract {
                    min: 1,
                    max: 1,
                    rule: ValidatorRule::Payload,
                }),
                payload: ChoicePayload::ChoosePlayer { players },
            };
            if let ChoiceResponse::SubmitPlayer { player } = self.ask_inner(selection)? {
                request.chooser = player;
                request.request_id = self.next_request_id();
            }
        }
        self.ask_inner(request)
    }
    fn ask_inner(&mut self, request: PendingChoiceRequest) -> Result<ChoiceResponse, Interrupt> {
        if self.suspended.is_some() {
            let e = ChoiceError::Procedure(
                "ask called after the run suspended: propagate Interrupt::Pending".to_owned(),
            );
            self.misuse.get_or_insert_with(|| e.clone());
            return Err(Interrupt::Error(e));
        }
        let expected = self.next_request_id();
        if request.request_id != expected {
            let e = ChoiceError::RequestIdMismatch {
                expected,
                got: request.request_id,
            };
            self.misuse.get_or_insert_with(|| e.clone());
            return Err(Interrupt::Error(e));
        }
        if let Err(e) = well_formed(&request) {
            self.misuse.get_or_insert_with(|| e.clone());
            return Err(Interrupt::Error(e));
        }
        if let Some((answer, given)) = self.interrupted.pop_front() {
            request.validate(&answer).map_err(ChoiceError::Procedure)?;
            self.resumed += 1;
            self.consume(&request, &answer, given);
            return Ok(answer);
        }
        let index = self.position;
        match (self.answers.get(index), self.digests.get(index)) {
            (Some(answer), Some(digest)) => {
                if request.digest() != *digest {
                    let e = ChoiceError::Divergence { index };
                    self.misuse.get_or_insert_with(|| e.clone());
                    return Err(Interrupt::Error(e));
                }
                let given = self.given.is_some_and(|given| index < given);
                self.position += 1;
                self.consume(&request, answer, given);
                Ok(answer.clone())
            }
            #[cfg(feature = "simulation")]
            _ if self.inline.is_some() => {
                let inline = self.inline.as_mut().ok_or(ChoiceError::NotPending)?;
                let response = (inline.0)(&request)?;
                self.position += 1;
                Ok(response)
            }
            _ if self.auto_default => {
                self.position += 1;
                Ok(request.default_on_timeout)
            }
            _ => {
                self.suspended = Some(request.digest());
                Err(Interrupt::Pending(Box::new(request)))
            }
        }
    }
}

/// Who could see an answer (REQ-API-004, CR-098): the parts of its question that tell this.
#[derive(Clone, Debug)]
pub(crate) struct Asked {
    pub(crate) chooser: PlayerId,
    /// Whether it was given in the match, and not in the determinized fork itself.
    pub(crate) given: bool,
    hidden: bool,
    reveal_to: Vec<PlayerId>,
    /// The objects that it let the chooser pick.
    offered: Vec<ObjectId>,
}

impl Asked {
    pub(crate) fn of(r: &PendingChoiceRequest, answer: &ChoiceResponse, given: bool) -> Asked {
        let offered = match &r.payload {
            ChoicePayload::SelectObjectsFromZone { candidates } => candidates.clone(),
            ChoicePayload::OrderCards { cards, .. } => cards.clone(),
            ChoicePayload::PregameAction { eligible } => eligible.clone(),
            ChoicePayload::PayManaAndCosts { methods, .. } => {
                methods.iter().flat_map(|(_, o)| o.clone()).collect()
            }
            _ => Vec::new(),
        };
        Asked {
            chooser: r.chooser,
            given,
            hidden: r.hidden && !openly_done(r, answer),
            reveal_to: r.reveal_to.clone(),
            offered,
        }
    }

    /// Whether someone who sees what `subjects` see isn't told the answer: another player gave
    /// it, it wasn't revealed to them, and the choice was hidden or among objects of which one
    /// isn't `public`.
    pub(crate) fn secret(
        &self,
        subjects: &std::collections::BTreeSet<PlayerId>,
        public: impl Fn(ObjectId) -> bool,
    ) -> bool {
        !subjects.contains(&self.chooser)
            && self.reveal_to.iter().all(|p| !subjects.contains(p))
            && (self.hidden || self.offered.iter().any(|&o| !public(o)))
    }
}

/// Whether `answer` is something that everyone sees a player do with priority. The request is
/// hidden only because it lists what else they could do. Not seen are: which card is foretold
/// (CR 116.2h) or cast face down, and that a window of CR 734.1 was passed.
fn openly_done(r: &PendingChoiceRequest, answer: &ChoiceResponse) -> bool {
    r.choice_type == ChoiceType::PriorityAction
        && match answer {
            ChoiceResponse::PassPriority => r.reason.cr != "CR 734.1",
            ChoiceResponse::InitiateCast { cast_mode, .. } => {
                !matches!(cast_mode.as_str(), "MORPH" | "DISGUISE")
            }
            ChoiceResponse::SpecialAction { kind, .. } => kind != "FORETELL",
            _ => true,
        }
}

/// The request well-formedness checked by [`ChoiceContext::ask`] before it publishes or replays
/// a request (REQ-NET-003): the default validates, and a validator contract carries the
/// request's bounds.
fn well_formed(request: &PendingChoiceRequest) -> Result<(), ChoiceError> {
    request
        .validate(&request.default_on_timeout)
        .map_err(ChoiceError::InvalidDefault)?;
    if let ChoiceOptions::Validator(c) = &request.options
        && (c.min != request.min || c.max != request.max)
    {
        return Err(ChoiceError::Procedure(format!(
            "malformed request: validator contract bounds {}..{} differ from the request bounds {}..{}",
            c.min, c.max, request.min, request.max
        )));
    }
    Ok(())
}

/// Where a [`ChoiceSession`] stands (REQ-NET-003).
#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(
    clippy::large_enum_variant,
    reason = "the variant layout is the pinned public API (FP-027); values are short-lived"
)]
pub enum Status<S, O> {
    /// Waiting for an answer to this request. The visible state is the base state.
    Pending(PendingChoiceRequest),
    /// The procedure finished.
    Done {
        /// The final state.
        state: S,
        /// The procedure's output.
        output: O,
    },
}

/// A suspendable run of one procedure over a base state (REQ-NET-003, REQ-CORE-001).
///
/// The session keeps the base state, the accepted answers and, per answer, the digest of the
/// request it answered. Every accepted answer re-runs the procedure from a fresh clone of the
/// base with all answers, so the same base and the same answers always give the same final
/// state and hash, whether the answers came one by one through [`ChoiceSession::submit`] or all
/// at once through [`ChoiceSession::replay`]. A call that returns an error changes nothing.
pub struct ChoiceSession<S, O, F>
where
    S: Transactional,
    F: Fn(&mut S, &mut ChoiceContext<'_>) -> Result<O, Interrupt>,
{
    // Shared, so that `snapshot` costs no copy of the state.
    base: Arc<S>,
    procedure: Arc<F>,
    control: Option<crate::turn::PlayerControl>,
    answers: Vec<ChoiceResponse>,
    digests: Vec<Digest>,
    status: Status<S, O>,
}

impl<S, O, F> fmt::Debug for ChoiceSession<S, O, F>
where
    S: Transactional + fmt::Debug,
    O: fmt::Debug,
    F: Fn(&mut S, &mut ChoiceContext<'_>) -> Result<O, Interrupt>,
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ChoiceSession")
            .field("base", &self.base)
            .field("answers", &self.answers)
            .field("status", &self.status)
            .finish_non_exhaustive()
    }
}

/// One run of `procedure` from a fresh clone of `base` with `answers`.
fn run<S, O, F>(
    base: &S,
    procedure: &F,
    answers: &[ChoiceResponse],
    digests: &[Digest],
) -> Result<Status<S, O>, ChoiceError>
where
    S: Transactional,
    F: Fn(&mut S, &mut ChoiceContext<'_>) -> Result<O, Interrupt>,
{
    let mut state = base.clone();
    let mut ctx = ChoiceContext::new(answers, digests);
    let result = procedure(&mut state, &mut ctx);
    if let Some(e) = ctx.misuse {
        return Err(e);
    }
    match result {
        Ok(output) => {
            if ctx.suspended.is_some() {
                return Err(ChoiceError::Procedure(
                    "the procedure finished after a suspension: propagate Interrupt::Pending"
                        .to_owned(),
                ));
            }
            if ctx.position < answers.len() || !ctx.interrupted.is_empty() {
                // A recorded answer was never asked for again.
                return Err(ChoiceError::Divergence {
                    index: ctx.position,
                });
            }
            Ok(Status::Done { state, output })
        }
        Err(Interrupt::Pending(request)) => {
            if ctx.suspended != Some(request.digest()) {
                return Err(ChoiceError::Procedure(
                    "the procedure returned a pending request that ask did not return".to_owned(),
                ));
            }
            Ok(Status::Pending(*request))
        }
        Err(Interrupt::Error(e)) => Err(e),
    }
}

impl<S, O, F> ChoiceSession<S, O, F>
where
    S: Transactional,
    F: Fn(&mut S, &mut ChoiceContext<'_>) -> Result<O, Interrupt>,
{
    /// Runs `procedure` on a clone of `base` with no answers (REQ-NET-003).
    ///
    /// # Errors
    /// Any error of the run ([`ChoiceError::Procedure`], [`ChoiceError::RequestIdMismatch`], or
    /// an error the procedure returned).
    pub fn start(base: S, procedure: F) -> Result<Self, ChoiceError> {
        let status = run(&base, &procedure, &[], &[])?;
        Ok(ChoiceSession {
            base: Arc::new(base),
            procedure: Arc::new(procedure),
            control: None,
            answers: Vec::new(),
            digests: Vec::new(),
            status,
        })
    }

    /// Start a session with enforced player control for this turn (CR 724.5).
    /// Only authenticated submission is allowed on these sessions.
    ///
    /// # Errors
    /// Any error of the initial run.
    pub fn start_controlled(
        base: S,
        procedure: F,
        control: crate::turn::PlayerControl,
    ) -> Result<Self, ChoiceError> {
        let mut session = Self::start(base, procedure)?;
        session.control = Some(control);
        Ok(session)
    }

    /// Route a decision while preserving the original acting player (CR 724.3).
    #[must_use]
    pub fn routed_pending(&self) -> Option<crate::turn::RoutedRequest> {
        let request = self.pending()?;
        Some(
            self.control
                .as_ref()
                .unwrap_or(&crate::turn::PlayerControl::new())
                .route(request),
        )
    }

    /// Answer from an authenticated seat (CR 724.5).
    ///
    /// # Errors
    /// Rejects anyone except the decider, plus all errors of ordinary submission.
    pub fn submit_by(
        &mut self,
        actor: fineprint_base::ids::PlayerId,
        id: RequestId,
        response: ChoiceResponse,
    ) -> Result<(), ChoiceError> {
        let pending = self.pending().ok_or(ChoiceError::NotPending)?;
        self.control
            .as_ref()
            .unwrap_or(&crate::turn::PlayerControl::new())
            .check_answerer(pending, actor)
            .map_err(|e| ChoiceError::Procedure(e.to_string()))?;
        self.accept(id, response)
    }

    /// Starts a session and submits `answers` in order, each to the request pending at that
    /// point (REQ-NET-003). Equivalent to [`ChoiceSession::start`] followed by one
    /// [`ChoiceSession::submit`] per answer.
    ///
    /// # Errors
    /// The first error: of the start, of an answer ([`ChoiceError::Invalid`]), or
    /// [`ChoiceError::NotPending`] if answers remain after the procedure finished.
    pub fn replay(base: S, procedure: F, answers: &[ChoiceResponse]) -> Result<Self, ChoiceError> {
        let mut session = ChoiceSession::start(base, procedure)?;
        for answer in answers {
            let id = session
                .pending()
                .map(|r| r.request_id)
                .ok_or(ChoiceError::NotPending)?;
            session.submit(id, answer.clone())?;
        }
        Ok(session)
    }

    /// The same session at this point, sharing its base state and procedure (REQ-API-002).
    pub(crate) fn snapshot(&self) -> Self
    where
        O: Clone,
    {
        ChoiceSession {
            base: Arc::clone(&self.base),
            procedure: Arc::clone(&self.procedure),
            control: self.control.clone(),
            answers: self.answers.clone(),
            digests: self.digests.clone(),
            status: self.status.clone(),
        }
    }

    /// The current status.
    #[must_use]
    pub fn status(&self) -> &Status<S, O> {
        &self.status
    }

    /// The pending request, if the procedure is suspended.
    #[must_use]
    pub fn pending(&self) -> Option<&PendingChoiceRequest> {
        match &self.status {
            Status::Pending(r) => Some(r),
            Status::Done { .. } => None,
        }
    }

    /// Answers the pending request `id` with `response` and resumes (REQ-NET-003). Read the
    /// outcome through [`ChoiceSession::status`].
    ///
    /// # Errors
    /// [`ChoiceError::NotPending`] (the procedure is done), [`ChoiceError::StaleRequest`]
    /// (`id` is not the pending request), [`ChoiceError::Invalid`] (the answer fails
    /// [`PendingChoiceRequest::validate`]), or an error of the re-run (for example
    /// [`ChoiceError::Divergence`]). On any error the session is unchanged.
    pub fn submit(&mut self, id: RequestId, response: ChoiceResponse) -> Result<(), ChoiceError> {
        if self.control.is_some() {
            return Err(ChoiceError::Procedure(
                "controlled sessions require authenticated answers".to_owned(),
            ));
        }
        self.accept(id, response)
    }

    fn accept(&mut self, id: RequestId, response: ChoiceResponse) -> Result<(), ChoiceError> {
        let pending = match &self.status {
            Status::Pending(r) => r,
            Status::Done { .. } => return Err(ChoiceError::NotPending),
        };
        if pending.request_id != id {
            return Err(ChoiceError::StaleRequest {
                submitted: id,
                pending: Some(pending.request_id),
            });
        }
        pending
            .validate(&response)
            .map_err(|explanation| ChoiceError::Invalid {
                request_id: id,
                explanation,
            })?;
        let mut answers = self.answers.clone();
        let mut digests = self.digests.clone();
        answers.push(response);
        digests.push(pending.digest());
        let status = run(&*self.base, &*self.procedure, &answers, &digests)?;
        self.answers = answers;
        self.digests = digests;
        self.status = status;
        Ok(())
    }

    /// Answers the pending request `id` with its `default_on_timeout` (REQ-NET-003): exactly
    /// `submit(id, pending.default_on_timeout.clone())`. The engine never reads a clock; calling
    /// this is how the caller applies a timeout (R3, R7).
    ///
    /// # Errors
    /// As [`ChoiceSession::submit`].
    pub fn submit_default(&mut self, id: RequestId) -> Result<(), ChoiceError> {
        let default = match &self.status {
            Status::Pending(r) => r.default_on_timeout.clone(),
            Status::Done { .. } => return Err(ChoiceError::NotPending),
        };
        self.submit(id, default)
    }

    /// The accepted answers, in order.
    #[must_use]
    pub fn answers(&self) -> &[ChoiceResponse] {
        &self.answers
    }

    /// The base state the procedure runs from (the visible state while pending).
    #[must_use]
    pub fn base(&self) -> &S {
        &self.base
    }

    /// When done, the final state's hash; while pending, the base state's hash.
    #[must_use]
    pub fn state_hash(&self) -> Digest {
        match &self.status {
            Status::Done { state, .. } => state.state_hash(),
            Status::Pending(_) => self.base.state_hash(),
        }
    }
}
