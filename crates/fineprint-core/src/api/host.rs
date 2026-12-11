// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The engine-side host adapter of the API (REQ-API-001, REQ-API-002).
//!
//! [`World`] composes the real engine components ([`GameState`], [`Zones`], [`Permanents`],
//! [`EventState`], the replacement registry and the state-based-action environment), the same
//! ones the reference scenario host composes, and implements the [`GameStartHost`],
//! [`HeartbeatHost`] and [`TurnHost`] seams over them. [`advance`] is the procedure a
//! `ChoiceSession` runs: the game start first, then one whole turn per run
//! ([`TurnScheduler::next_turn`] and [`run_planned_turn`]).
//!
//! # Scope
//!
//! Supported: the game start (starting player, shuffles, starting life, opening hands,
//! mulligans), the turn structure, untapping, drawing, the cleanup discard, priority passing,
//! the real state-based-action pass before every priority, and the end of the game.
//!
//! Not supported yet, and refused with a message that starts [`UNSUPPORTED`]: playing a land,
//! casting a spell, activating an ability, special actions, resolving a stack object, pregame
//! actions, lore counters and turn-skip follow-ups. None of these can arise from a game the
//! API creates until the first four are wired; the API refuses those four answers before they
//! reach the host.
//!
//! # Game end
//!
//! A game of two ends as soon as at most one player has not lost (`LOST_THE_GAME`). From then
//! on every player counts as having left the game (no one is asked anything) and every host
//! operation is a no-op, so the rest of the turn runs without events and the run finishes.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use fineprint_base::encode::CanonicalEncode;
use fineprint_base::hash::{Digest, sha256};
use fineprint_base::ids::{CardId, IdGenerator, ObjectId, PlayerId};
use fineprint_dsl::card::CardDefinitionDSL;
use fineprint_dsl::expr::ObjectSelectorAST;
use fineprint_dsl::vocab::RulesVocabulary;

use super::types::{GameOver, GameOverReason};
use crate::choice::{ChoiceContext, ChoiceError, ChoiceResponse, Interrupt};
use crate::events::{
    EventBatch, EventContext, EventInstance, EventState, GameEvent, Phase, Step, ZoneChangeCause,
};
use crate::format::{FirstTurnDrawRule, FormatConfig};
use crate::layers::{
    ContinuousEffects, DEFAULT_MAX_HAND_SIZE, LayerEnvironment, LayeredProvider, MatchContext,
    ObjectBase,
};
use crate::layouts::{LayoutQuery, LayoutStatus, base_characteristics};
use crate::memory::{LkiStore, MemoryTable};
use crate::permanent::{AttachTarget, Permanents};
use crate::replacement::{BusInterrupt, ReplacementRegistry};
use crate::sba::{LOST_THE_GAME, SbaEnvironment, SbaOutcome, SbaRegistry, StoredSbaEnvironment};
use crate::state::{GameEnvironment, GameState, ObjectWorld};
use crate::triggers::TriggerPlacement;
use crate::turn::{
    ExpiryPoint, FollowUpId, GameStartHost, HeartbeatHost, SbaStage, StartOptions,
    TurnBasedRegistry, TurnHost, TurnScheduler, TurnState, UntapOptions, run_game_start,
    run_planned_turn, sba_pass_post_batch,
};
use crate::txn::Transactional;
use crate::zones::{MoveRequest, Position, ZoneId, ZoneKind, Zones};

/// The prefix of every message about an operation the engine host cannot perform yet.
pub const UNSUPPORTED: &str = "unsupported by the engine host: ";

/// A procedure error carrying [`UNSUPPORTED`] and `what`.
fn unsupported(what: &str) -> Interrupt {
    Interrupt::Error(ChoiceError::Procedure(format!("{UNSUPPORTED}{what}")))
}

/// A procedure error carrying `message`.
fn failure(message: String) -> Interrupt {
    Interrupt::Error(ChoiceError::Procedure(format!("engine host: {message}")))
}

/// Every engine component of one match (REQ-API-002).
#[derive(Clone, Debug)]
pub(super) struct World {
    /// The root game state.
    pub(super) game: GameState,
    /// The zones.
    pub(super) zones: Zones,
    /// The object id generator of the zones.
    pub(super) ids: IdGenerator<ObjectId>,
    /// The permanents.
    pub(super) permanents: Permanents,
    /// Per-object memory.
    pub(super) memories: MemoryTable,
    /// Last known information.
    pub(super) lki: LkiStore,
    /// Object markers, the executed-event log, history, phase and step.
    pub(super) events: EventState,
    /// The replacement registry (empty: nothing registers effects yet).
    pub(super) replacements: ReplacementRegistry,
    /// The state-based-action environment.
    pub(super) sba_env: StoredSbaEnvironment,
    /// The card definition of every card of the match.
    pub(super) defs: Arc<BTreeMap<CardId, CardDefinitionDSL>>,
    /// The format.
    pub(super) format: Arc<FormatConfig>,
    /// The game-start options.
    pub(super) start: StartOptions,
    /// The player who plays first, once the game start chose them.
    pub(super) starting_player: Option<PlayerId>,
    /// The turn sequencer's own state.
    pub(super) turn_state: TurnState,
    /// The turn scheduler; `None` until the game start finished.
    pub(super) scheduler: Option<TurnScheduler>,
    /// The end of the game, once it ended inside a run.
    pub(super) game_over: Option<GameOver>,
}

/// The objects as the layer system and LKI read them.
struct Board<'a> {
    zones: &'a Zones,
    permanents: &'a Permanents,
    events: &'a EventState,
    defs: &'a BTreeMap<CardId, CardDefinitionDSL>,
    vocab: Option<&'static RulesVocabulary>,
}

impl<'a> Board<'a> {
    fn of(w: &'a World) -> Board<'a> {
        Board {
            zones: &w.zones,
            permanents: &w.permanents,
            events: &w.events,
            defs: &w.defs,
            vocab: RulesVocabulary::bundled().ok(),
        }
    }
}

impl ObjectWorld for Board<'_> {
    fn objects(&self) -> Vec<ObjectId> {
        self.zones.all_object_ids()
    }

    fn base(&self, id: ObjectId) -> Option<ObjectBase> {
        let record = self.zones.object(id)?;
        let def = self.defs.get(&record.card)?;
        let permanent = self.permanents.get(id);
        let status = LayoutStatus {
            flipped: permanent.is_some_and(|p| p.status().flipped),
            ..LayoutStatus::default()
        };
        let kind = record.zone.kind();
        let query = LayoutQuery::new(kind).with_status(status);
        let characteristics = base_characteristics(def, &query, self.vocab?).ok()?;
        let controller = match permanent {
            Some(p) => Some(p.controller()),
            None => record.rules_controller(),
        };
        Some(ObjectBase {
            characteristics,
            controller,
            on_battlefield: kind == ZoneKind::Battlefield,
        })
    }

    fn counters(&self, id: ObjectId) -> BTreeMap<String, i64> {
        self.events.markers().counters(id)
    }

    fn attached_here(&self, id: ObjectId) -> Vec<ObjectId> {
        self.permanents.attachments_of(AttachTarget::Permanent(id))
    }

    /// No continuous effect is ever registered by this host, so no selector is asked.
    fn matches(&self, _selector: &ObjectSelectorAST, _ctx: &MatchContext<'_>) -> bool {
        false
    }
}

impl World {
    /// Runs `f` with an event context over this world (the LKI provider is the layer-evaluated
    /// view of a snapshot taken first, as `EventContext` documents).
    fn with_context<T>(&mut self, f: impl FnOnce(&mut EventContext<'_>) -> T) -> T {
        let snap = self.clone();
        let board = Board::of(&snap);
        let env = GameEnvironment::new(&snap.game, &board);
        let provider = LayeredProvider::new(snap.game.effects(), &env);
        let mut ctx = EventContext {
            game: &mut self.game,
            zones: &mut self.zones,
            ids: &mut self.ids,
            permanents: &mut self.permanents,
            memories: &mut self.memories,
            lki: &mut self.lki,
            events: &mut self.events,
            provider: &provider,
        };
        f(&mut ctx)
    }

    /// Executes `events` as one simultaneous batch (nothing when empty).
    fn execute(&mut self, events: Vec<GameEvent>) -> Result<(), Interrupt> {
        if events.is_empty() {
            return Ok(());
        }
        let batch = EventBatch::from_events(events);
        self.with_context(|ctx| ctx.execute_batch(&batch).map(|_| ()))
            .map_err(|e| failure(format!("event: {e}")))
    }

    /// Executes one event.
    fn execute_one(&mut self, event: GameEvent) -> Result<(), Interrupt> {
        self.with_context(|ctx| ctx.execute(EventInstance::new(event)).map(|_| ()))
            .map_err(|e| failure(format!("event: {e}")))
    }

    /// Whether `player` has lost the game (the `LOST_THE_GAME` designation).
    fn has_lost(&self, player: PlayerId) -> bool {
        self.game
            .player(player)
            .is_none_or(|p| p.designation(LOST_THE_GAME).is_some())
    }

    /// Records the end of the game when at most one player has not lost (a game of two).
    fn check_game_over(&mut self) {
        if self.game_over.is_some() {
            return;
        }
        let order = self.game.turn_order().to_vec();
        let (losers, remaining): (Vec<PlayerId>, Vec<PlayerId>) =
            order.iter().partition(|&&p| self.has_lost(p));
        if remaining.len() > 1 {
            return;
        }
        let mut winners = remaining;
        let mut losers = losers;
        winners.sort_unstable();
        losers.sort_unstable();
        let reason = if winners.is_empty() {
            GameOverReason::Draw
        } else {
            GameOverReason::StateBasedAction
        };
        self.game_over = Some(GameOver {
            winners,
            losers,
            reason,
        });
    }

    /// Ends the game outside a run: `loser` loses (CR 104.3a for a concession; a timeout under
    /// the game-loss policy alike) and, in a game of two, the other player wins at once.
    pub(super) fn end_by_loss(&mut self, loser: PlayerId, reason: GameOverReason) {
        if let Some(mut p) = self.game.player_mut(loser) {
            p.set_designation(LOST_THE_GAME, crate::state::DesignationValue::Flag);
        }
        // Nobody holds priority after the game ended; a failure leaves the old value, which
        // nothing reads any more.
        let _ = self.game.set_priority_player(None);
        let mut winners: Vec<PlayerId> = self
            .game
            .turn_order()
            .iter()
            .copied()
            .filter(|&p| !self.has_lost(p))
            .collect();
        winners.sort_unstable();
        let mut losers: Vec<PlayerId> = self
            .game
            .turn_order()
            .iter()
            .copied()
            .filter(|&p| self.has_lost(p))
            .collect();
        losers.sort_unstable();
        self.game_over = Some(GameOver {
            winners,
            losers,
            reason,
        });
    }

    /// Moves `cards` (in this order) to the bottom of their owners' libraries as one batch.
    fn put_library_bottom(&mut self, cards: &[ObjectId]) -> Result<(), Interrupt> {
        let events = cards
            .iter()
            .map(|&object| GameEvent::ZoneChange {
                object,
                request: MoveRequest {
                    position: Position::Bottom,
                    ..MoveRequest::new(ZoneKind::Library)
                },
                cause: ZoneChangeCause::Other,
            })
            .collect();
        self.execute(events)
    }
}

impl Transactional for World {
    fn state_hash(&self) -> Digest {
        let mut out = Vec::new();
        self.game.state_hash().encode_canonical(&mut out);
        self.zones.encode_canonical(&mut out);
        self.permanents.encode_canonical(&mut out);
        self.events.encode_canonical(&mut out);
        sha256(&out)
    }

    fn priority_player(&self) -> Option<PlayerId> {
        self.game.turn().priority_player()
    }

    fn carry_durable(restored: Self, _before: &Self, _after: &Self) -> Self {
        restored
    }
}

impl GameStartHost for World {
    fn game(&self) -> &GameState {
        &self.game
    }

    fn game_mut(&mut self) -> &mut GameState {
        &mut self.game
    }

    fn format(&self) -> &FormatConfig {
        &self.format
    }

    fn library(&self, player: PlayerId) -> Vec<ObjectId> {
        self.zones.contents(ZoneId::Library(player))
    }

    /// Repositions every card (a library reposition keeps the object, no zone change).
    fn set_library(&mut self, player: PlayerId, order: Vec<ObjectId>) -> Result<(), Interrupt> {
        let mut current = self.zones.contents(ZoneId::Library(player));
        let mut sorted = order.clone();
        current.sort_unstable();
        sorted.sort_unstable();
        if current != sorted {
            return Err(failure(
                "the new library order is not a permutation".to_owned(),
            ));
        }
        for object in order {
            let request = MoveRequest {
                position: Position::Bottom,
                ..MoveRequest::new(ZoneKind::Library)
            };
            self.zones
                .move_object(&mut self.ids, object, request)
                .map_err(|e| failure(format!("library order: {e}")))?;
        }
        Ok(())
    }

    fn hand(&self, player: PlayerId) -> Vec<ObjectId> {
        self.zones.contents(ZoneId::Hand(player))
    }

    fn draw_cards(
        &mut self,
        player: PlayerId,
        count: u32,
        _choices: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt> {
        for _ in 0..count {
            self.execute_one(GameEvent::Draw { player })?;
        }
        Ok(())
    }

    fn return_hand_to_library(&mut self, player: PlayerId) -> Result<(), Interrupt> {
        let hand = self.zones.contents(ZoneId::Hand(player));
        self.put_library_bottom(&hand)
    }

    fn put_on_library_bottom(
        &mut self,
        _player: PlayerId,
        cards: &[ObjectId],
    ) -> Result<(), Interrupt> {
        self.put_library_bottom(cards)
    }

    fn set_starting_player(&mut self, player: PlayerId) -> Result<(), Interrupt> {
        self.starting_player = Some(player);
        Ok(())
    }

    fn set_player_life(&mut self, player: PlayerId, life: i64) -> Result<(), Interrupt> {
        let mut p = self
            .game
            .player_mut(player)
            .ok_or_else(|| failure("unknown player".to_owned()))?;
        p.set_life(life);
        Ok(())
    }

    fn pregame_eligible(&self, _player: PlayerId) -> Vec<ObjectId> {
        Vec::new()
    }

    fn perform_pregame_actions(
        &mut self,
        _player: PlayerId,
        _cards: &[ObjectId],
        _choices: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt> {
        Err(unsupported("pregame actions"))
    }
}

/// A state-based-action pass that found and did nothing.
fn idle_sba() -> SbaOutcome {
    SbaOutcome {
        performed: false,
        findings: Vec::new(),
        executed: Vec::new(),
        lost_players: Vec::new(),
        loss_reasons: BTreeMap::new(),
        ceased: Vec::new(),
        unattached: Vec::new(),
        removed_from_game: Vec::new(),
        protectors_chosen: Vec::new(),
        speed_set: Vec::new(),
    }
}

impl HeartbeatHost for World {
    fn game(&self) -> &GameState {
        &self.game
    }

    fn game_mut(&mut self) -> &mut GameState {
        &mut self.game
    }

    fn phase_and_step(&self) -> (Option<Phase>, Option<Step>) {
        (self.events.phase(), self.events.step())
    }

    /// CR 800.4 (a player who left the game is skipped): once the game is over, every player
    /// counts as having left it.
    fn has_left_game(&self, player: PlayerId) -> bool {
        self.game_over.is_some() || self.has_lost(player)
    }

    /// One real state-based-action pass through [`sba_pass_post_batch`], then the game-end
    /// check. Nothing once the game is over.
    fn sba_pass(&mut self, choices: &mut ChoiceContext<'_>) -> Result<SbaOutcome, BusInterrupt> {
        if self.game_over.is_some() {
            return Ok(idle_sba());
        }
        let snap = self.clone();
        let board = Board::of(&snap);
        let env = GameEnvironment::new(&snap.game, &board);
        let provider = LayeredProvider::new(snap.game.effects(), &env);
        let registry = SbaRegistry::standard();
        let effects = snap.game.effects().clone();
        let defs = Arc::clone(&self.defs);
        let view_env = self.sba_env.clone();
        let mut post = |ctx: &EventContext<'_>,
                        view: &mut dyn FnMut(
            &ContinuousEffects,
            &dyn LayerEnvironment,
            &dyn SbaEnvironment,
        )| {
            let after = Board {
                zones: ctx.zones,
                permanents: ctx.permanents,
                events: ctx.events,
                defs: &defs,
                vocab: RulesVocabulary::bundled().ok(),
            };
            let env = GameEnvironment::new(ctx.game, &after);
            view(ctx.game.effects(), &env, &view_env);
        };
        let out = {
            let mut ctx = EventContext {
                game: &mut self.game,
                zones: &mut self.zones,
                ids: &mut self.ids,
                permanents: &mut self.permanents,
                memories: &mut self.memories,
                lki: &mut self.lki,
                events: &mut self.events,
                provider: &provider,
            };
            sba_pass_post_batch(
                SbaStage {
                    registry: &registry,
                    ctx: &mut ctx,
                    replacements: &mut self.replacements,
                    effects: &effects,
                    layer_env: &env,
                    env: &mut self.sba_env,
                    post_batch: &mut post,
                },
                choices,
            )
        };
        if out.as_ref().is_ok_and(|o| !o.lost_players.is_empty()) {
            self.check_game_over();
        }
        out
    }

    /// No waiting-trigger queue is wired: no object with a triggered ability can reach the
    /// battlefield or the stack through this host, so nothing ever waits.
    fn place_triggers(
        &mut self,
        _apnap: &[PlayerId],
        _choices: &mut ChoiceContext<'_>,
    ) -> Result<TriggerPlacement, Interrupt> {
        Ok(TriggerPlacement::default())
    }

    fn stack_is_empty(&self) -> bool {
        self.zones.is_empty(ZoneId::Stack)
    }

    fn resolve_top(&mut self, _choices: &mut ChoiceContext<'_>) -> Result<(), Interrupt> {
        Err(unsupported("resolving the top object of the stack"))
    }

    /// No action is offered yet: playing lands, casting and activating are not wired.
    fn priority_actions(&self, _player: PlayerId) -> Vec<ChoiceResponse> {
        Vec::new()
    }

    fn take_action(
        &mut self,
        _player: PlayerId,
        action: &ChoiceResponse,
        _choices: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt> {
        Err(unsupported(&format!(
            "the priority action {}",
            action.wire_name()
        )))
    }
}

impl TurnHost for World {
    fn begin_turn(&mut self, active: PlayerId) -> Result<(), Interrupt> {
        if self.game_over.is_some() {
            return Ok(());
        }
        self.execute_one(GameEvent::TurnBegins { player: active })
    }

    fn begin_phase(&mut self, phase: Phase) -> Result<(), Interrupt> {
        if self.game_over.is_some() {
            return Ok(());
        }
        self.execute_one(GameEvent::PhaseBegins { phase })
    }

    fn begin_step(&mut self, step: Step) -> Result<(), Interrupt> {
        if self.game_over.is_some() {
            return Ok(());
        }
        self.execute_one(GameEvent::StepBegins { step })
    }

    /// No continuous effect can exist yet (nothing resolves), so nothing expires.
    fn expire_effects(&mut self, _at: ExpiryPoint) -> Result<(), Interrupt> {
        Ok(())
    }

    /// No mana can be produced yet (no ability activates), so the pools are always empty.
    fn empty_mana_pools(&mut self) -> Result<(), Interrupt> {
        Ok(())
    }

    /// No permanent can phase yet (the battlefield only ever holds what effects put there,
    /// and none resolve).
    fn apply_phasing(&mut self, _active: PlayerId) -> Result<(), Interrupt> {
        Ok(())
    }

    /// It is never day or night through this host, so the check does nothing.
    fn check_day_night(&mut self, _previous_active: Option<PlayerId>) -> Result<(), Interrupt> {
        Ok(())
    }

    /// Every tapped permanent `active` controls untaps; none is optional.
    fn untap_options(&self, active: PlayerId) -> UntapOptions {
        if self.game_over.is_some() {
            return UntapOptions::default();
        }
        let forced = self
            .permanents
            .ids()
            .into_iter()
            .filter(|&id| {
                self.permanents
                    .get(id)
                    .is_some_and(|p| p.controller() == active && p.status().tapped)
            })
            .collect();
        UntapOptions {
            forced,
            choosable: Vec::new(),
        }
    }

    fn untap(
        &mut self,
        _active: PlayerId,
        permanents: &[ObjectId],
        _choices: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt> {
        let events = permanents
            .iter()
            .map(|&object| GameEvent::Untap { object })
            .collect();
        self.execute(events)
    }

    fn first_turn_draw_rule(&self) -> FirstTurnDrawRule {
        self.format.first_turn_draw_rule
    }

    fn starting_player(&self) -> Option<PlayerId> {
        self.starting_player
    }

    fn draw_card(
        &mut self,
        player: PlayerId,
        _choices: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt> {
        if self.game_over.is_some() {
            return Ok(());
        }
        self.execute_one(GameEvent::Draw { player })
    }

    fn hand(&self, player: PlayerId) -> Vec<ObjectId> {
        self.zones.contents(ZoneId::Hand(player))
    }

    /// The default maximum hand size of the layer system's rule set (no effect changes it
    /// yet); none once the game is over.
    fn max_hand_size(&self, _player: PlayerId) -> Option<u64> {
        if self.game_over.is_some() {
            return None;
        }
        u64::try_from(DEFAULT_MAX_HAND_SIZE).ok()
    }

    fn discard_cards(
        &mut self,
        _player: PlayerId,
        cards: &[ObjectId],
        _choices: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt> {
        let events = cards
            .iter()
            .map(|&object| GameEvent::ZoneChange {
                object,
                request: MoveRequest::new(ZoneKind::Graveyard),
                cause: ZoneChangeCause::Discard,
            })
            .collect();
        self.execute(events)
    }

    /// Removes all marked damage; no "this turn" effect can exist yet.
    fn end_of_turn_cleanup(&mut self) -> Result<(), Interrupt> {
        self.events.markers_mut().clear_all_damage();
        Ok(())
    }

    fn sagas_with_chapter_abilities(&self, _player: PlayerId) -> Vec<ObjectId> {
        Vec::new()
    }

    fn add_lore_counters(
        &mut self,
        _sagas: &[ObjectId],
        _choices: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt> {
        Err(unsupported("lore counters"))
    }

    /// No attack declaration is wired yet, so no creature ever attacks.
    fn attackers_declared(&self) -> bool {
        false
    }

    fn perform_follow_up(
        &mut self,
        _follow_up: FollowUpId,
        _choices: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt> {
        Err(unsupported("turn-skip follow-up actions"))
    }
}

/// One run of the match procedure (REQ-API-001): the game start when it has not happened,
/// otherwise one whole turn; nothing once the game is over.
///
/// # Errors
/// `Interrupt::Pending` when a player must decide, or any error of the game start or the turn.
pub(super) fn advance(w: &mut World, choices: &mut ChoiceContext<'_>) -> Result<(), Interrupt> {
    if w.game_over.is_some() {
        return Ok(());
    }
    let Some(mut scheduler) = w.scheduler.take() else {
        let options = w.start.clone();
        let report = run_game_start(w, &options, choices)?;
        w.scheduler = Some(TurnScheduler::new(report.starting_player));
        return Ok(());
    };
    let order = w.game.turn_order().to_vec();
    let planned = {
        let view: &World = w;
        scheduler.next_turn(&order, &|p| !view.has_left_game(p), false)
    };
    let Some(planned) = planned else {
        w.scheduler = Some(scheduler);
        w.check_game_over();
        return Ok(());
    };
    let registry = TurnBasedRegistry::standard();
    let mut turn_state = std::mem::take(&mut w.turn_state);
    let result = run_planned_turn(
        w,
        &mut turn_state,
        &registry,
        &mut scheduler,
        &planned,
        choices,
    );
    w.turn_state = turn_state;
    w.scheduler = Some(scheduler);
    result.map(|_| ())
}

/// The world a run suspended in: the live state while a choice is pending (a `ChoiceSession`
/// shows its base state then).
pub(super) type Tap = Arc<Mutex<Option<World>>>;

/// The procedure type of a session's `ChoiceSession`.
pub(super) type Procedure =
    Box<dyn Fn(&mut World, &mut ChoiceContext<'_>) -> Result<(), Interrupt> + Send + Sync>;

/// Reads the tap.
pub(super) fn read_tap(tap: &Tap) -> Option<World> {
    tap.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

/// Writes the tap.
pub(super) fn write_tap(tap: &Tap, world: Option<World>) {
    *tap.lock().unwrap_or_else(PoisonError::into_inner) = world;
}

/// The match procedure: [`advance`], recording the live world in `tap` when it suspends.
pub(super) fn procedure(tap: Tap) -> Procedure {
    Box::new(move |w: &mut World, choices: &mut ChoiceContext<'_>| {
        let result = advance(w, choices);
        if matches!(result, Err(Interrupt::Pending(_))) {
            write_tap(&tap, Some(w.clone()));
        }
        result
    })
}

#[cfg(test)]
#[path = "host_tests.rs"]
mod host_tests;
