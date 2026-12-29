// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Decision-boundary sandbox checkpoints (SRS 13.3).
use super::super::domain::Marker;
use super::super::host::goes_on;
use super::*;
use crate::sandbox::{SandboxCommand, SandboxRequest};
use crate::view::OmniscientEvent as Event;

fn rejected(error: impl fmt::Display) -> ApiError {
    ApiError::IllegalResponse(error.to_string())
}

/// Whether `r`, asked in the recorded world `w`, is the question `req` of the world `before`.
fn same_question(
    w: &World,
    r: &PendingChoiceRequest,
    before: &World,
    req: &PendingChoiceRequest,
) -> bool {
    (r.chooser, r.choice_type, &r.reason.cr) == (req.chooser, req.choice_type, &req.reason.cr)
        && fork::ordinary(w, r) == fork::ordinary(before, req)
}

/// Checks that `chunk`, the run with a new edit, comes back to the question `req` of `before`
/// once the edits have settled and `resumed`, the answers since the last ordinary decision, are
/// given again. Questions of the edit itself come first and get their default answers here.
fn check_resumed(
    chunk: &Chunk,
    tap: &Tap,
    resumed: &[ChoiceResponse],
    before: &World,
    req: &PendingChoiceRequest,
) -> Result<(), ApiError> {
    let changed = || rejected("edit would change the unfinished action");
    let Some(first) = resumed.first() else {
        // The question came before any answer of the run.
        return Ok(());
    };
    let resolving = *first == ChoiceResponse::PassPriority;
    let mut end = u64::try_from(resumed.len()).map_err(internal)?;
    let suspended = read_tap(tap);
    let mut probe = chunk.snapshot();
    while let Some(id) = probe
        .pending()
        .map(|r| r.request_id)
        .filter(|id| id.get() < end)
    {
        probe.submit_default(id).map_err(|_| changed())?;
        end += 1;
    }
    let same = match probe.status() {
        Status::Done { state, .. } => state.game_over.is_some(),
        Status::Pending(r) => read_tap(tap).is_some_and(|w| {
            let top = |w: &World| w.stack_entries().last().map(|e| e.id);
            // CR 117.4, 608.1. A pass resolves what is on top of the stack now.
            same_question(&w, r, before, req) && (!resolving || top(&w) == top(before))
        }),
    };
    write_tap(tap, suspended);
    if same { Ok(()) } else { Err(changed()) }
}

/// REQ-NET-004. The faults after which the match goes on that an edit of `before` added. The edit
/// can run answers again, which repeats the faults that were reported with them. The next call
/// takes all of them as reported.
fn new_faults(before: &World, after: &World) -> Vec<Marker> {
    let is_fault = |event: &Event| match event {
        Event::EngineFault { kind, .. } => goes_on(kind),
        _ => false,
    };
    let faults = |w: &World| -> Vec<Marker> {
        let all = w.play.domain.iter();
        all.filter(|(_, event)| is_fault(event)).cloned().collect()
    };
    let mut known = faults(before);
    let mut new = faults(after);
    new.retain(|(_, event)| {
        let same = known.iter().position(|(_, e)| e == event);
        same.map(|i| known.remove(i)).is_none()
    });
    new
}

impl RulesEngine {
    pub(super) fn sandbox_command(
        &mut self,
        id: MatchSessionId,
        request: &SandboxRequest,
    ) -> Result<StepResult, ApiError> {
        // R12. Writing a node recurses over its levels.
        request.command.check_nesting().map_err(rejected)?;
        let json = serde_json::to_string(request).map_err(rejected)?;
        // REQ-NFR-006, R12. A save and a replay read the command back from this text, which has
        // limits of its own, such as the nesting of a node.
        serde_json::from_str::<SandboxRequest>(&json).map_err(rejected)?;
        let s = self.sessions.get_mut(&id).ok_or(ApiError::UnknownSession)?;
        let cards = Arc::clone(&s.origin.cards);
        let mut late = Vec::new();
        if let SandboxCommand::SpawnCard { card_def_id, .. } = &request.command
            && !s.origin.cards.contains_key(card_def_id)
            && let Some(def) = self.cards.get(card_def_id)
        {
            let catalog = Arc::make_mut(&mut s.origin.cards);
            catalog.insert(card_def_id.clone(), def.clone());
            World::include_tokens(catalog, &self.cards);
            late.extend(catalog.keys().filter(|k| !cards.contains_key(*k)).cloned());
        }
        let was_sandboxed = s.sandbox.sandboxed();
        let mut step = s.edit(request, json.clone()).inspect_err(|_| {
            s.origin.cards = cards;
            if !was_sandboxed
                && s.sandbox.sandboxed()
                && let Some(journal) = &mut s.journal
            {
                journal.sandbox_latch_at = Some(journal.actions.len());
            }
        })?;
        if !late.is_empty() {
            // An accepted edit is always recorded, so this is its position in `edits`.
            s.late_cards.push((s.edits.len() - 1, late));
        }
        step.domain_events = s.project_delta(id, Viewer::Spectator)?;
        let hash = s.checkpoint();
        let trusted = s.match_checkpoint();
        if let Some(journal) = &mut s.journal {
            journal
                .actions
                .push(ReplayAction::Sandbox { request: json });
            journal.hashes.push(hash);
            journal.match_hashes_v1.push(trusted);
        }
        s.keep_pins();
        Ok(step)
    }
}

/// The run that led to a recorded decision (REQ-API-003). A rewind goes on from here.
#[derive(Debug)]
pub(crate) struct Resume {
    base: World,
    answers: Vec<ChoiceResponse>,
    /// CR 730.1a. The games around the one that decided, outermost first. None until the first
    /// change of the session: then they are those the session opened in.
    parents: Option<Vec<Arc<Parent>>>,
}

/// The suspended games `parents` as they are now.
pub(super) fn share(parents: &[Parent]) -> Vec<Arc<Parent>> {
    parents.iter().map(|p| Arc::new(p.snapshot())).collect()
}

impl Session {
    pub(super) fn record_tick(&mut self) {
        if let Some(chunk) = &self.chunk {
            if self.origin.format.allow_engine_undo {
                let parents = self.opened_in.is_some().then(|| share(&self.parents));
                self.live.play.resume = Some(Arc::new(Resume {
                    base: chunk.base().clone(),
                    answers: chunk.answers().to_vec(),
                    parents,
                }));
            }
            self.sandbox.record_tick(&self.live);
        }
    }

    pub(super) fn edit(
        &mut self,
        request: &SandboxRequest,
        json: String,
    ) -> Result<StepResult, ApiError> {
        if self.shortcut.is_some() {
            return Err(rejected("finish shortcut negotiation before editing"));
        }
        let rewind = matches!(request.command, SandboxCommand::RewindToSnapshot { .. });
        if rewind && !self.origin.format.allow_engine_undo {
            return Err(rejected("engine undo is disabled by this format"));
        }
        if self.terminal.is_some() || (self.is_over() && !rewind) {
            return Err(ApiError::GameOver);
        }
        self.sandbox.latch();
        self.atomically(|s| s.apply_edit(request, json, rewind))
    }

    fn apply_edit(
        &mut self,
        request: &SandboxRequest,
        json: String,
        rewind: bool,
    ) -> Result<StepResult, ApiError> {
        let mut mode = self.sandbox.clone();
        let mut next = self.live.clone();
        next.catalog = Arc::clone(&self.origin.cards);
        let logged = self.live.events.log().len();
        let tap = Arc::new(Mutex::new(None));
        let mut immediate = request.clone();
        immediate.run_sba_and_triggers_after = false;
        let restored = if rewind {
            mode.execute(&mut next, &immediate).map_err(rejected)?;
            let saved = next.play.resume.take().ok_or(ApiError::NoPendingChoice)?;
            // CR 730.1a. The decision belongs to the game it was made in: the rewind can leave a
            // child game, or go back into one that ended.
            let around = saved.parents.as_ref().or(self.opened_in.as_ref());
            let around = around.into_iter().flatten();
            self.parents = around.map(|p| p.snapshot()).collect();
            Some(
                ChoiceSession::replay(
                    saved.base.clone(),
                    procedure(Arc::clone(&tap)),
                    &saved.answers,
                )
                .map_err(rejected)?,
            )
        } else {
            None
        };
        let current = restored
            .as_ref()
            .or(self.chunk.as_ref())
            .ok_or(ApiError::NoPendingChoice)?;
        let req = current.pending().ok_or(ApiError::NoPendingChoice)?;
        let direct = fork::boundary(&next, req)
            || (fork::ordinary(&next, req)
                && matches!(
                    req.choice_type,
                    ChoiceType::MulliganDecision | ChoiceType::PregameAction
                ));
        let movement = matches!(request.command, SandboxCommand::MoveObject { .. });
        let mut fresh_tick = false;
        // Whether the edit ended a child game.
        let mut child_ended = false;
        let chunk = if request.run_sba_and_triggers_after || movement {
            // Replay from a direct turn/opening boundary. A nested cast or
            // resolution supplies only its already accepted action prefix.
            let (mut anchor, answers) = if direct {
                next.play.suspended = next.scheduler.is_some().then_some(req.choice_type);
                (next.clone(), Vec::new())
            } else {
                let (anchor, start) = fork::before_action(current)?;
                (anchor, current.answers()[start..].to_vec())
            };
            anchor.catalog = Arc::clone(&self.origin.cards);
            anchor.play.resume = None;
            if !movement && !rewind {
                mode.execute(&mut anchor, &immediate).map_err(rejected)?;
            }
            // REQ-API-004. Those of a determinized fork that came from the match stay marked.
            let given = std::mem::take(&mut anchor.play.given);
            anchor
                .play
                .interventions
                .push(super::super::host::Intervention {
                    movement: movement.then(|| request.command.clone()),
                    settle: request.run_sba_and_triggers_after,
                    answers,
                    given,
                    of_match: false,
                });
            // Some answers still wait while an earlier edit asks something: then the question
            // is that edit's, which the new one only interrupts.
            let given = |w: &World| -> Vec<ChoiceResponse> {
                let edits = w.play.interventions.iter().rev();
                edits.flat_map(|i| i.answers.clone()).collect()
            };
            let reached = given(current.base()).len() + current.answers().len();
            let check = !direct && u64::try_from(reached).is_ok_and(|n| req.request_id.get() == n);
            let resumed = given(&anchor);
            let chunk =
                ChoiceSession::start(anchor, procedure(Arc::clone(&tap))).map_err(rejected)?;
            if check {
                check_resumed(&chunk, &tap, &resumed, &next, req)?;
            }
            match chunk.status() {
                Status::Pending(r) => {
                    // A movement can interrupt another prompt of exactly
                    // the same kind. Nested prompts are distinct decisions,
                    // even if their text and chooser happen to be identical.
                    next = read_tap(&tap).ok_or(ApiError::NoPendingChoice)?;
                    fresh_tick = r != req || (movement && !fork::boundary(&next, r));
                    Some(chunk)
                }
                Status::Done { state, .. } if state.game_over.is_some() => {
                    next = state.clone();
                    child_ended = !self.parents.is_empty();
                    child_ended.then_some(chunk)
                }
                Status::Done { .. } => return Err(ApiError::NoPendingChoice),
            }
        } else if rewind {
            restored
        } else {
            mode.execute(&mut next, request).map_err(rejected)?;
            next.play.resume = None;
            let answers = current.answers();
            if direct {
                let mut base = current.base().clone();
                let index = req.request_id.get();
                base.play.checkpoints.insert(index, Arc::new(next.clone()));
                let chunk = ChoiceSession::replay(base, procedure(Arc::clone(&tap)), answers)
                    .map_err(rejected)?;
                if !read_tap(&tap)
                    .ok_or(ApiError::NoPendingChoice)?
                    .play
                    .checkpoints
                    .is_empty()
                {
                    return Err(rejected("sandbox checkpoint was not consumed"));
                }
                Some(chunk)
            } else {
                // Only commute a nested edit across an action prefix if doing
                // so reproduces the edited world, and what it remembers.
                use crate::txn::Transactional;
                let (mut anchor, start) = fork::before_action(current)?;
                anchor.catalog = Arc::clone(&self.origin.cards);
                mode.execute(&mut anchor, request).map_err(rejected)?;
                let chunk =
                    ChoiceSession::replay(anchor, procedure(Arc::clone(&tap)), &answers[start..])
                        .map_err(rejected)?;
                let reached = read_tap(&tap).ok_or(ApiError::NoPendingChoice)?;
                if reached.state_hash() != next.state_hash()
                    || !reached.remembers_like(&next)
                    || !chunk
                        .pending()
                        .is_some_and(|r| same_question(&reached, r, &next, req))
                {
                    return Err(rejected("edit would change the unfinished action"));
                }
                next = reached;
                Some(chunk)
            }
        };
        let faults = new_faults(&self.live, &next);
        self.excluded = None;
        self.chunk = chunk;
        self.tap = tap;
        self.sandbox = mode;
        let before = std::mem::replace(&mut self.live, next);
        let settled = if child_ended {
            // CR 730.5, 730.6. The game around the child goes on, as after an answer that ended it.
            let seen = Reported {
                batches: logged,
                markers: self.live.play.domain.len(),
            };
            let mut settled = self.settle(seen)?;
            // Reported before anything of the other game.
            let faults = faults.into_iter().map(|(_, event)| (0, event));
            settled.markers.splice(0..0, faults);
            settled
        } else {
            Settled {
                logged,
                markers: faults,
                ..Settled::default()
            }
        };
        self.control = self.live.play.control.clone();
        if rewind && let Some(journal) = &mut self.journal {
            journal.native_archive.extend(
                before
                    .game
                    .native_records()
                    .iter()
                    .skip(journal.native_start)
                    .cloned(),
            );
            journal.native_start = self.live.game.native_records().len();
            journal.rewound.extend(before.definition_pins());
            journal.rewound_held.extend(before.held_definitions());
        }
        if fresh_tick || child_ended {
            self.record_tick();
        }
        self.edits.push((self.answers.len(), json));
        if rewind {
            self.delta = Vec::new();
            return Ok(self.result(Vec::new()));
        }
        let mut events = settled.before;
        let reported = Reported {
            batches: settled.logged,
            markers: 0,
        };
        events.extend(reported.events(&self.live));
        self.delta =
            super::super::domain::collect(&self.live, settled.logged, settled.markers, Vec::new());
        Ok(self.result(events))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::test_support::*;
    use crate::sandbox::PlayerMutation;
    use crate::zones::ZoneId;
    fn request(command: SandboxCommand) -> SandboxRequest {
        SandboxRequest {
            command,
            run_sba_and_triggers_after: false,
        }
    }
    fn set_life(n: i64) -> SandboxRequest {
        request(SandboxCommand::MutatePlayer {
            player: P1,
            mutations: vec![PlayerMutation::SetLife(n)],
        })
    }
    fn check(e: &RulesEngine, id: MatchSessionId, life: i64) {
        for viewer in [Viewer::Player(P1), Viewer::Player(P2), Viewer::Spectator] {
            assert!(e.get_player_view(id, viewer).expect("view").sandboxed);
        }
        assert!(e.get_omniscient_state(id).expect("omni").sandboxed);
        assert_eq!(
            e.session(id)
                .expect("session")
                .live
                .game
                .player(P1)
                .expect("p1")
                .life(),
            life
        );
    }

    /// REQ-API-005, REQ-NFR-006: a pool edit can leave the projection hash unchanged.
    #[test]
    fn req_api_005_trusted_pool_checkpoint() {
        use crate::mana::{ManaType, ManaUnit};
        let (mut e, id) = started(TimeoutPolicy::AutoPass, 45);
        let edit = |color| {
            request(SandboxCommand::MutatePlayer {
                player: P1,
                mutations: vec![PlayerMutation::SetManaPool(vec![ManaUnit::new(
                    color,
                    fineprint_base::ids::ObjectId::new(5),
                )])],
            })
        };
        let before = e.replay_checkpoint(id).unwrap().unwrap();
        e.execute_sandbox_command(id, &edit(ManaType::Red)).unwrap();
        let after = e.replay_checkpoint(id).unwrap().unwrap();
        assert_ne!(before, after);
        let save = e.serialize_state(id).unwrap();
        let restored = e.deserialize_state(&save).unwrap();
        assert_eq!(e.replay_checkpoint(restored).unwrap(), Some(after.clone()));
        for viewer in [Viewer::Player(P1), Viewer::Player(P2), Viewer::Spectator] {
            assert!(
                !e.get_player_view(id, viewer)
                    .unwrap()
                    .to_json()
                    .unwrap()
                    .contains(&after)
            );
        }
        let log = e.export_replay_log(id).unwrap();
        assert_eq!(log.match_hashes_v1, [before, after]);
        let mut log = ReplayLog::decode(&log.encode().unwrap()).unwrap();
        RulesEngine::new()
            .load_replay_log(&log, &defs(), None)
            .unwrap();
        let valid = log.actions[0].clone();
        log.actions[0] = ReplayAction::Sandbox {
            request: serde_json::to_string(&edit(ManaType::Green)).unwrap(),
        };
        assert!(
            matches!(RulesEngine::new().load_replay_log(&log,&defs(),None),Err(ReplayError::Diverged{applied:1,expected,..}) if expected == log.match_hashes_v1[1])
        );
        log.actions[0] = valid;
        log.match_hashes_v1.pop();
        assert!(log.encode().is_err());
        log.match_hashes_v1.clear();
        let legacy = ReplayLog::decode(&log.encode().unwrap()).unwrap();
        assert!(legacy.match_hashes_v1.is_empty());
        RulesEngine::new()
            .load_replay_log(&legacy, &defs(), None)
            .unwrap();
    }

    /// REQ-CORE-006, REQ-NFR-006: a hidden library reorder changes the trusted
    /// checkpoint without adding a library-order oracle to player views.
    #[test]
    fn req_nfr_006_trusted_library_checkpoint() {
        use crate::zones::{MoveRequest, Position, ZoneKind};
        let (mut e, id) = started(TimeoutPolicy::AutoPass, 45);
        let before = e.replay_checkpoint(id).unwrap().unwrap();
        let public = e.get_player_view(id, Viewer::Spectator).unwrap();
        let w = &mut e.session_mut(id).unwrap().live;
        let top = w.zones.contents(ZoneId::Library(P1))[0];
        w.zones
            .move_object(
                &mut w.ids,
                top,
                MoveRequest {
                    position: Position::Bottom,
                    ..MoveRequest::new(ZoneKind::Library)
                },
            )
            .unwrap();
        assert_ne!(w.zones.contents(ZoneId::Library(P1))[0], top);
        assert_eq!(e.get_player_view(id, Viewer::Spectator).unwrap(), public);
        assert_ne!(e.replay_checkpoint(id).unwrap().unwrap(), before);
    }
    #[test]
    fn req_api_003_sandbox_independent_format_switches() {
        for free in [false, true] {
            for undo in [false, true] {
                let mut engine = engine();
                let mut conf = config(TimeoutPolicy::AutoPass);
                conf.format.free_graveyard_reorder = free;
                conf.format.allow_engine_undo = undo;
                let id = engine.create_match(conf, 73).expect("session");
                let bytes = engine.serialize_state(id).expect("save");
                let copy = engine.deserialize_state(&bytes).expect("load");
                for s in [id, copy] {
                    assert_eq!(
                        engine
                            .session_mut(s)
                            .expect("match")
                            .live
                            .zones
                            .reorder_graveyard(P1, vec![])
                            .is_ok(),
                        free
                    );
                    let rewind = request(SandboxCommand::RewindToSnapshot { ticks: 0 });
                    assert_eq!(engine.execute_sandbox_command(s, &rewind).is_ok(), undo);
                    if undo {
                        check(&engine, s, 20)
                    } else {
                        assert_eq!(engine.serialize_state(s).expect("unchanged"), bytes)
                    }
                }
            }
        }
    }
    #[test]
    fn req_api_003_sandbox_history_round_trip_and_rewind() {
        let mut e = engine();
        let mut conf = config(TimeoutPolicy::AutoPass);
        conf.format.allow_engine_undo = true;
        let id = e.create_match(conf, 45).expect("session");
        e.execute_sandbox_command(id, &set_life(31))
            .expect("mulligan edit");
        play(&mut e, id, 2);
        check(&e, id, 31);
        e.execute_sandbox_command(id, &set_life(44))
            .expect("priority edit");
        play(&mut e, id, 1);
        check(&e, id, 44);
        let rewind = request(SandboxCommand::RewindToSnapshot { ticks: 1 });
        e.execute_sandbox_command(id, &rewind).expect("rewind");
        check(&e, id, 31);
        play(&mut e, id, 1);
        check(&e, id, 31);
        let log = e.export_replay_log(id).expect("export");
        assert!(log.header.sandboxed);
        let log = ReplayLog::decode(&log.encode().expect("encode")).expect("decode");
        let mut loaded = RulesEngine::new();
        let replayed = loaded
            .load_replay_log(&log, &defs(), None)
            .expect("replay")
            .session
            .expect("session");
        check(&loaded, replayed, 31);
        let bytes = e.serialize_state(id).expect("serialize");
        let copy = e.deserialize_state(&bytes).expect("restore");
        check(&e, copy, 31);
        let mut lethal = set_life(0);
        lethal.run_sba_and_triggers_after = true;
        assert!(
            e.execute_sandbox_command(copy, &lethal)
                .expect("settle")
                .game_over
                .is_some()
        );
    }
    #[test]
    fn req_api_003_sandbox_replacement_and_bypass() {
        let (mut e, id) = started(TimeoutPolicy::AutoPass, 23);
        play(&mut e, id, 2);
        e.execute_sandbox_command(
            id,
            &request(SandboxCommand::SpawnCard {
                card_def_id: GREEN.into(),
                zone: ZoneId::Battlefield,
                position: Position::Bottom,
                owner: P1,
                controller: P1,
                face_down: false,
            }),
        )
        .expect("spawn");
        let object = e
            .session(id)
            .expect("session")
            .live
            .zones
            .contents(ZoneId::Battlefield)[0];
        e.execute_sandbox_command(id,&request(SandboxCommand::InjectReplacementEffect{
            node:serde_json::json!({"abilityId":"avoid","kind":"REPLACEMENT","match":{"event":"DIES","affected":{"ref":"SELF"}},"replaceWith":[{"op":"SKIP"}]}),
            controller:P1, source:Some(object)
        })).expect("replacement");
        for bypass in [false, true] {
            e.execute_sandbox_command(
                id,
                &request(SandboxCommand::MoveObject {
                    object,
                    to: ZoneId::Graveyard(P1),
                    position: Position::Top,
                    bypass_replacements: bypass,
                    bypass_triggers: false,
                }),
            )
            .expect("move");
            assert_eq!(
                e.session(id)
                    .expect("session")
                    .live
                    .zones
                    .object(object)
                    .is_none(),
                bypass
            );
        }
    }

    #[test]
    fn req_api_003_sandbox_trigger_bypass_and_live_rules() {
        use crate::turn::HeartbeatHost;
        for bypass in [false, true] {
            let (mut e, id) = started(TimeoutPolicy::AutoPass, 23);
            play(&mut e, id, 2);
            e.execute_sandbox_command(
                id,
                &request(SandboxCommand::SpawnCard {
                    card_def_id: GREEN.into(),
                    zone: ZoneId::Battlefield,
                    position: Position::Bottom,
                    owner: P1,
                    controller: P1,
                    face_down: false,
                }),
            )
            .expect("spawn");
            let object = e
                .session(id)
                .expect("session")
                .live
                .zones
                .contents(ZoneId::Battlefield)[0];
            e.execute_sandbox_command(
                id,
                &request(SandboxCommand::InjectContinuousEffect {
                    node: serde_json::json!({"type":"RULE","kind":"ADDITIONAL_LAND_PLAY"}),
                    controller: P1,
                    source: Some(object),
                }),
            )
            .expect("rule");
            assert_eq!(
                e.session(id)
                    .expect("session")
                    .live
                    .play
                    .rules
                    .land_plays_allowed(P1),
                2
            );
            e.execute_sandbox_command(id,&request(SandboxCommand::InjectTrigger{
                node:serde_json::json!({"abilityId":"dies","kind":"TRIGGERED","trigger":{"mode":"EVENT","event":{"kind":"DIES","subject":{"ref":"SELF"}}},"effect":[{"op":"DRAW","player":{"ref":"CONTROLLER"},"count":{"LITERAL":1}}]}),
                controller:P1,source:Some(object)
            })).expect("trigger");
            let mut move_card = request(SandboxCommand::MoveObject {
                object,
                to: ZoneId::Graveyard(P1),
                position: Position::Top,
                bypass_replacements: true,
                bypass_triggers: bypass,
            });
            move_card.run_sba_and_triggers_after = true;
            e.execute_sandbox_command(id, &move_card).expect("move");
            assert_eq!(
                e.session(id).expect("session").live.stack_is_empty(),
                bypass
            );
        }
    }

    #[test]
    fn req_api_003_optional_move_asks_affected_seat_and_restores() {
        let (mut e, id) = started(TimeoutPolicy::AutoPass, 23);
        play(&mut e, id, 2);
        e.execute_sandbox_command(
            id,
            &request(SandboxCommand::SpawnCard {
                card_def_id: GREEN.into(),
                zone: ZoneId::Battlefield,
                position: Position::Bottom,
                owner: P2,
                controller: P2,
                face_down: false,
            }),
        )
        .unwrap();
        let object = e
            .session(id)
            .unwrap()
            .live
            .zones
            .contents(ZoneId::Battlefield)[0];
        e.execute_sandbox_command(id,&request(SandboxCommand::InjectReplacementEffect{
            node:serde_json::json!({
                "abilityId":"optional","kind":"REPLACEMENT","optional":true,
                "match":{"event":"ZONE_CHANGE","affected":{"ref":"SELF"},"filters":{"to":"GRAVEYARD"}},
                "replaceWith":[{"op":"SKIP"}]
            }), controller:P1, source:Some(object)
        })).unwrap();
        e.execute_sandbox_command(
            id,
            &request(SandboxCommand::MoveObject {
                object,
                to: ZoneId::Graveyard(P2),
                position: Position::Top,
                bypass_replacements: false,
                bypass_triggers: false,
            }),
        )
        .unwrap();
        let q = e.get_pending_choice(id).unwrap().unwrap();
        assert_eq!(q.chooser, P2);
        assert_eq!(q.choice_type, ChoiceType::ChooseOptionalTrigger);
        let saved = e.serialize_state(id).unwrap();
        let copy = e.deserialize_state(&saved).unwrap();
        for (session, response, stays) in [
            (id, ChoiceResponse::Yes, true),
            (copy, ChoiceResponse::No, false),
        ] {
            e.submit_action(
                session,
                P2,
                PlayerAction::Respond {
                    request_id: q.request_id,
                    response,
                },
            )
            .unwrap();
            assert_eq!(
                e.session(session)
                    .unwrap()
                    .live
                    .zones
                    .object(object)
                    .is_some(),
                stays
            );
            assert_eq!(
                e.get_pending_choice(session).unwrap().unwrap().choice_type,
                ChoiceType::PriorityAction
            );
        }
    }

    // REQ-API-003, REQ-EVENT-001. CR 400.5, 608.2c.
    #[test]
    fn req_api_003_sandbox_stack_edits_resolve_in_order() {
        let (mut e, id) = started(TimeoutPolicy::AutoPass, 23);
        play(&mut e, id, 2);
        e.execute_sandbox_command(
            id,
            &request(SandboxCommand::SpawnCard {
                card_def_id: GREEN.into(),
                zone: ZoneId::Stack,
                position: Position::Bottom,
                owner: P1,
                controller: P2,
                face_down: false,
            }),
        )
        .unwrap();
        let object = e.session(id).unwrap().live.zones.contents(ZoneId::Hand(P1))[0];
        e.execute_sandbox_command(
            id,
            &request(SandboxCommand::MoveObject {
                object,
                to: ZoneId::Stack,
                position: Position::Top,
                bypass_replacements: true,
                bypass_triggers: true,
            }),
        )
        .unwrap();
        let w = &e.session(id).unwrap().live;
        assert_eq!(w.stack_entries().len(), 2);
        assert_eq!(w.stack_entries()[0].controller, P2);
        assert_eq!(w.stack_entries()[1].controller, P1);
        assert_eq!(
            w.zones.contents(ZoneId::Stack),
            [w.stack_entries()[1].id, w.stack_entries()[0].id]
        );
        let bytes = e.serialize_state(id).unwrap();
        let copy = e.deserialize_state(&bytes).unwrap();
        assert_eq!(play(&mut e, id, 4), play(&mut e, copy, 4));
        let w = &e.session(id).unwrap().live;
        assert!(w.stack_entries().is_empty());
        assert_eq!(w.zones.contents(ZoneId::Battlefield).len(), 2);
    }

    // REQ-API-003. CR 616.1. Distinct replacements can have identical prompt types.
    #[test]
    fn req_api_003_sandbox_nested_optional_rewind() {
        let mut e = engine();
        let mut cfg = config(TimeoutPolicy::AutoPass);
        cfg.format.allow_engine_undo = true;
        let id = e.create_match(cfg, 23).unwrap();
        play(&mut e, id, 2);
        let mut objects = Vec::new();
        for owner in [P1, P2] {
            e.execute_sandbox_command(
                id,
                &request(SandboxCommand::SpawnCard {
                    card_def_id: GREEN.into(),
                    zone: ZoneId::Battlefield,
                    position: Position::Bottom,
                    owner,
                    controller: owner,
                    face_down: false,
                }),
            )
            .unwrap();
            let object = *e
                .session(id)
                .unwrap()
                .live
                .zones
                .contents(ZoneId::Battlefield)
                .last()
                .unwrap();
            objects.push((object, owner));
            e.execute_sandbox_command(id,&request(SandboxCommand::InjectReplacementEffect{
                node:serde_json::json!({
                    "abilityId":"optional","kind":"REPLACEMENT","optional":true,
                    "match":{"event":"ZONE_CHANGE","affected":{"ref":"SELF"},"filters":{"to":"GRAVEYARD"}},
                    "replaceWith":[{"op":"SKIP"}]
                }),controller:owner,source:Some(object)
            })).unwrap();
        }
        for (object, owner) in objects {
            e.execute_sandbox_command(
                id,
                &request(SandboxCommand::MoveObject {
                    object,
                    to: ZoneId::Graveyard(owner),
                    position: Position::Top,
                    bypass_replacements: false,
                    bypass_triggers: false,
                }),
            )
            .unwrap();
            let q = e.get_pending_choice(id).unwrap().unwrap();
            assert_eq!(q.choice_type, ChoiceType::ChooseOptionalTrigger);
            assert_eq!(q.chooser, owner);
        }
        let bytes = e.serialize_state(id).unwrap();
        let copy = e.deserialize_state(&bytes).unwrap();
        for session in [id, copy] {
            let q = e
                .execute_sandbox_command(
                    session,
                    &request(SandboxCommand::RewindToSnapshot { ticks: 1 }),
                )
                .unwrap()
                .pending
                .unwrap();
            assert_eq!(q.choice_type, ChoiceType::ChooseOptionalTrigger);
            assert_eq!(q.chooser, P1);
        }
    }

    /// REQ-API-002, REQ-API-003. CR 702.106a. A late card's name is offered from its spawn on,
    /// also after a restore, and to no choice made from the opening definitions.
    #[test]
    fn req_api_002_agenda_names_of_late_cards_survive_restore() {
        use fineprint_dsl::card::LayoutBehavior;
        const AGENDA: &str = "test.agenda_hidden";
        // First of all names, so it becomes the default.
        const LATE: &str = "test.a_late_name";
        let named = |id: &str| {
            let mut d = variant(id, SupportStatus::AutoParsed);
            d.faces[0].name = id.into();
            d
        };
        let mut agenda = named(AGENDA);
        agenda.layout = LayoutBehavior::Intrigue;
        let face = &mut agenda.faces[0];
        face.card_types = vec!["Intrigue".into()];
        face.subtypes.clear();
        (face.power, face.toughness, face.mana_cost) = (None, None, None);
        face.abilities = vec![
            serde_json::from_value(serde_json::json!(
                {"kind":"KEYWORD","abilityId":"agenda","keyword":"HIDDEN_AGENDA"}))
            .unwrap(),
        ];
        let mut e = engine();
        e.register_card_definitions(vec![agenda.seal().unwrap()]);
        let mut cfg = config(TimeoutPolicy::AutoPass);
        cfg.format.format_id = "intrigue".into();
        cfg.format.deck.max_sideboard = 5;
        for deck in &mut cfg.decks {
            deck.sideboard = deck_of(AGENDA, 1).main;
        }
        let id = e.create_match(cfg, 23).unwrap();
        let names = |e: &RulesEngine, id| e.session(id).unwrap().live.agenda_names();
        let opening = names(&e, id);
        assert!(!opening.contains(LATE));
        let report = e.register_card_definitions(vec![named(LATE).seal().unwrap()]);
        assert!(report.rejected.is_empty(), "{report:?}");
        let default = |e: &RulesEngine, id| {
            let q = e.get_pending_choice(id).unwrap().unwrap();
            assert_eq!(q.choice_type, ChoiceType::ChooseCardName);
            q.default_on_timeout
        };
        let answer = |name: &str| ChoiceResponse::SubmitCardName { name: name.into() };
        let submit = |e: &mut RulesEngine, id, name: &str| {
            let q = e.get_pending_choice(id).unwrap().unwrap();
            let action = PlayerAction::Respond {
                request_id: q.request_id,
                response: answer(name),
            };
            e.submit_action(id, q.chooser, action)
        };
        let restore = |e: &mut RulesEngine, id| {
            let bytes = e.serialize_state(id).unwrap();
            let copy = e.deserialize_state(&bytes).unwrap();
            assert_eq!(e.serialize_state(copy).unwrap(), bytes);
            assert_eq!(e.get_pending_choice(copy), e.get_pending_choice(id));
            assert_eq!(names(e, copy), names(e, id));
            copy
        };
        // Player 1 chooses from the opening names, although the engine now knows the late card.
        assert_eq!(default(&e, id), answer(AGENDA));
        submit(&mut e, id, LATE).expect_err("not offered yet");
        submit(&mut e, id, GREEN).unwrap();
        assert_eq!(default(&e, id), answer(AGENDA));
        // Player 2 is asked again after the spawn, and may name it.
        let spawn = SandboxRequest {
            command: SandboxCommand::SpawnCard {
                card_def_id: LATE.into(),
                zone: ZoneId::Hand(P1),
                position: Position::Bottom,
                owner: P1,
                controller: P1,
                face_down: false,
            },
            run_sba_and_triggers_after: true,
        };
        e.execute_sandbox_command(id, &spawn).unwrap();
        let copy = restore(&mut e, id);
        // The match below the edit opened with the opening names only, live and restored.
        for session in [id, copy] {
            let s = e.session(session).unwrap();
            let mut cards = (*s.origin.cards).clone();
            for (at, ids) in &s.late_cards {
                assert_eq!((*at, ids.as_slice()), (0, &[LATE.to_owned()][..]));
                cards.retain(|id, _| !ids.contains(id));
            }
            let opened = Session::open(Origin {
                cards: Arc::new(cards),
                ..s.origin.clone()
            })
            .unwrap();
            assert_eq!(opened.live.agenda_names(), opening);
            let mut expected = opening.clone();
            expected.insert(LATE.into());
            assert_eq!(names(&e, session), expected);
            assert_eq!(default(&e, session), answer(LATE));
        }
        for refused in ["test.unknown", ""] {
            assert_eq!(
                submit(&mut e, copy, refused).unwrap_err(),
                submit(&mut e, id, refused).unwrap_err()
            );
        }
        assert_eq!(
            submit(&mut e, copy, LATE).unwrap(),
            submit(&mut e, id, LATE).unwrap()
        );
        assert_eq!(e.serialize_state(copy), e.serialize_state(id));
        let copy = e
            .deserialize_state(&e.serialize_state(id).unwrap())
            .unwrap();
        assert_eq!(play(&mut e, copy, 6), play(&mut e, id, 6));
    }
}
