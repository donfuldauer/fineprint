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

mod ability_copies;
mod action_native;
mod activated_keywords;
mod announced;
mod assist;
pub(super) mod card_texts;
pub(super) mod live_memo;
pub(crate) use activated_keywords::names_activated_keyword;
pub(crate) use inline_tokens::check_inline_tokens;
pub(crate) use keyword_grants::{conditional_ability, unplayable_keyword};
pub(crate) use payments::check_cost_sizes;
pub(crate) use silent_shapes::check_mode_counts;
mod awaken;
mod event_details;
pub(crate) use event_details::TURN_DEEDS;
mod carnival;
mod cast_grants;
mod casual;
#[cfg(test)]
mod checkpoint_tests;
mod combat;
mod companion;
mod cost_laws;
mod cycling;
mod damage_rules;
mod digital;
mod leader;
mod subgame;
mod variants;
pub(super) use leader::Command;
mod become_copy;
mod cast_facts;
mod entry_ban;
mod extra_turns;
mod layouts;
mod loop_growth;
mod loop_reads;
mod loop_state;
mod loyalty_window;
mod melding;
mod multiplayer;
mod offers;
mod opening;
mod outside;
mod past_events;
pub(crate) use layouts::room_base;
pub(crate) use undefined_x_limits::check_chosen_x;
#[path = "../turn/control_host.rs"]
mod control_host;
mod designation;
mod entry_choices;
mod environment;
mod event_clauses;
mod fixed_refs;
mod flow;
#[cfg(test)]
mod flow_tests;
mod inline_tokens;
mod instructions;
mod kept_natives;
mod keyword_grants;
mod keyword_links;
mod keywords_payments;
mod payments;
mod play;
mod player_subjects;
mod prevention;
mod procedures;
pub(super) use play::Intervention;
pub(crate) use player_subjects::check_event_subjects;
mod open_zones;
mod puzzle;
mod replacement;
#[cfg(test)]
mod report_fixes_tests;
mod resolve;
mod reveal_windows;
mod rules;
#[cfg(test)]
mod rules_tests;
mod sagas;
mod sandbox;
mod sba_facts;
mod shared_natives;
mod silent_shapes;
pub(crate) mod smoke;
mod special_natives;
mod specials;
mod spell_keywords;
mod splice;
mod stack;
mod state;
mod stickers;
mod symbols;
mod table_natives;
mod tokens;
mod top_reveals;
mod trigger_keywords;
mod triggers;
mod undefined_x;
mod undefined_x_limits;
pub(in crate::api) mod veil;
mod work_limits;

use super::types::{GameOver, GameOverReason};
use crate::choice::{ChoiceContext, ChoiceError, ChoiceResponse, Interrupt};
use crate::events::{
    EventBatch, EventContext, EventInstance, EventState, GameEvent, Phase, Step, ZoneChangeCause,
};
use crate::format::{FirstTurnDrawRule, FormatConfig};
use crate::layers::{
    CachedProvider as LayeredProvider, ContinuousEffects, LayerEnvironment, MatchContext,
    ObjectBase,
};
use crate::layouts::{LayoutQuery, LayoutStatus, base_characteristics};
use crate::memory::{LkiRecord, LkiStore, MemoryTable};
use crate::permanent::{AttachTarget, Permanent, Permanents};
use crate::replacement::{BusInterrupt, ReplacementRegistry};
use crate::sba::{
    LOST_THE_GAME, SbaEnvironment, SbaOutcome, SbaRegistry, StoredSbaEnvironment,
    perform_all_replaced,
};
use crate::state::{GameEnvironment, GameState, ObjectWorld};
use crate::triggers::TriggerPlacement;
use crate::turn::{
    ExpiryPoint, FollowUpId, GameStartHost, HeartbeatHost, StartOptions, TurnBasedRegistry,
    TurnHost, TurnScheduler, TurnState, UntapOptions, run_planned_turn,
};
use crate::txn::Transactional;
use crate::view::OmniscientEvent as Domain;
use crate::zones::{MoveRequest, Position, ZoneId, ZoneKind, Zones};
pub(in crate::api) use play::Deals;
use play::Play;
use work_limits::fault_in;
pub(in crate::api) use work_limits::goes_on;

/// The prefix of every message about an operation the engine host cannot perform yet.
pub const UNSUPPORTED: &str = "unsupported by the engine host: ";

/// A definition error carrying [`UNSUPPORTED`] and `what`: part of a definition can't be carried
/// out (REQ-API-002).
fn unsupported(what: &str) -> Interrupt {
    crate::choice::DefinitionError::new(format!("{UNSUPPORTED}{what}")).into()
}

/// The caller asked for an operation that has no place in the state of the match: a broken
/// invariant, not a matter of a definition.
fn misplaced(what: &str) -> Interrupt {
    Interrupt::Error(ChoiceError::Procedure(format!("{UNSUPPORTED}{what}")))
}

/// The last answer is illegal: it is refused and the same question stays open (REQ-API-002).
fn refused(choices: &ChoiceContext<'_>, why: &str) -> Interrupt {
    Interrupt::Error(ChoiceError::Invalid {
        request_id: choices.last_request_id(),
        explanation: why.into(),
    })
}

/// A definition error carrying `message`: raised where a definition is read and never for an
/// answer or a broken invariant (REQ-API-002).
fn broken(message: impl std::fmt::Display) -> Interrupt {
    crate::choice::DefinitionError::new(format!("engine host: {message}")).into()
}

/// A procedure error carrying `message`: a broken invariant, never the fault of a definition.
fn failure(message: String) -> Interrupt {
    Interrupt::Error(ChoiceError::Procedure(format!("engine host: {message}")))
}

/// Every engine component of one match (REQ-API-002).
#[derive(Clone, Debug)]
pub(super) struct World {
    pub(super) catalog: Arc<BTreeMap<String, CardDefinitionDSL>>,
    pub(super) vocabulary: &'static RulesVocabulary,
    pub(super) play: Play,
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
    /// Registered replacement and prevention effects.
    pub(super) replacements: ReplacementRegistry,
    /// The state-based-action environment.
    pub(super) sba_env: StoredSbaEnvironment,
    /// The card definition of every card of the match.
    pub(super) defs: Arc<BTreeMap<CardId, CardDefinitionDSL>>,
    /// Which words the abilities of `defs` have.
    pub(super) texts: card_texts::CardTexts,
    /// What was evaluated of this world while it is only read.
    pub(super) live: live_memo::LiveMemo,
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

impl crate::layers::statics::StaticFacts for World {
    fn command_casts(&self, player: PlayerId) -> i64 {
        self.leader_cast_count(player)
    }
    fn card_names(
        &self,
        filter: &fineprint_dsl::expr::PredicateAST,
    ) -> std::collections::BTreeSet<String> {
        self.registered_face_names(Some(filter))
    }
    fn leader_identity(&self, player: PlayerId) -> u8 {
        World::leader_identity(self, player)
    }
    fn unspent_mana(&self, player: PlayerId, kind: Option<&str>) -> i64 {
        World::unspent_mana(self, player, kind)
    }
    fn greatest_noted(&self, source: ObjectId, key: &str) -> i64 {
        let noted = self.play.used_turn.get(&(source, key.to_owned()));
        i64::from(noted.copied().unwrap_or_default())
    }
    fn noted_fact(&self, player: PlayerId, key: &str) -> Option<i64> {
        match key {
            "controller.boons" => Some(self.play.hooks.flow.delayed.boons(player)),
            "controller.spellsCastNotFromStartingDeck" => Some(self.foreign_casts(player)),
            "controller.unlockedDoors" => Some(self.unlocked_doors(player)),
            "controller.greatestLeaderManaValue" => Some(self.greatest_leader(player)),
            "controller.dungeonsCompleted" => Some(self.dungeons_completed(player)),
            "controller.diceRolledThisTurn" => {
                let rolled = &self.play.chronicle.dice;
                Some(rolled.get(&player).copied().unwrap_or(0))
            }
            "controller.energyLostThisTurn" => Some(self.energy_lost(player)),
            "controller.venuesVisitedThisTurn" => {
                let visited = &self.play.chronicle.venues;
                Some(visited.get(&player).copied().unwrap_or(0))
            }
            "controller.graveyardAbilitiesThisTurn" => {
                Some(self.play.chronicle.graveyard_activations(player))
            }
            "controller.handAtTurnStart" => Some(self.turn_start_count(player, key)),
            "activePlayer.untappedLandsAtTurnStart" => {
                let active = self.game.turn().active_player()?;
                Some(self.turn_start_count(active, key))
            }
            _ if key.starts_with(crate::interp::ROLLED) => Some(self.turn_start_count(player, key)),
            _ if TURN_DEEDS.contains(&key) => self.deed_count(player, key),
            // CR 104. Everyone who has lost, also those who have left the game.
            "game.playersLost" => {
                let lost = |p: &&crate::state::PlayerState| p.designation(LOST_THE_GAME).is_some();
                i64::try_from(self.game.players().filter(lost).count()).ok()
            }
            _ if key.starts_with("controller.attackedWith") => self.attack_fact(player, key),
            "controller.startingDeckSize" => Some(self.starting_deck_size(player)),
            _ => None,
        }
    }
    fn marks(&self, id: ObjectId) -> Vec<&'static str> {
        let mut out = Vec::new();
        if self.events.markers().damage(id) > 0 {
            out.push("MARKED_DAMAGE");
        }
        // CR 702.143. Which cards in exile are foretold is public.
        if self
            .play
            .exiled
            .get(&id)
            .is_some_and(|(_, _, how)| how == "FORETELL")
            && self
                .zones
                .object(id)
                .is_some_and(|o| o.zone == ZoneId::Exile)
        {
            out.push(crate::layers::statics::FORETOLD);
        }
        // CR 702.158. The sector its controller chose for a creature.
        if let Some(crate::state::DesignationValue::Text(sector)) = self
            .permanents
            .get(id)
            .and_then(|p| p.designation("sector"))
        {
            let known = [
                ("alpha", "SECTOR_ALPHA"),
                ("beta", "SECTOR_BETA"),
                ("gamma", "SECTOR_GAMMA"),
            ];
            out.extend(
                known
                    .iter()
                    .filter(|(s, _)| s == sector)
                    .map(|(_, mark)| *mark),
            );
        }
        if let Some(o) = self.zones.object(id) {
            let holder = match o.zone {
                ZoneId::Stack => self
                    .play
                    .stack
                    .iter()
                    .find(|e| e.id == id)
                    .map(|e| e.controller),
                ZoneId::Battlefield => self.permanents.get(id).map(|p| p.controller()),
                _ => None,
            };
            if holder.is_none_or(|p| p == o.owner) && self.in_starting_deck(o.card) {
                out.push("STARTING_DECK");
            }
        }
        out
    }
    fn crime_this_turn(&self, player: PlayerId) -> bool {
        self.play.crimes.contains(&player)
    }
    fn declared_attacker(&self, id: ObjectId) -> bool {
        self.play.attacked.contains(&id)
    }
    fn chronicle(&self) -> &crate::interp::Chronicle {
        &self.play.chronicle
    }
    fn sacrifices(&self) -> &[crate::interp::ObjectView] {
        &self.play.sacrificed
    }
    fn spells_cast(&self) -> &[(PlayerId, crate::interp::ObjectView)] {
        &self.play.cast
    }
    fn turn_events(&self) -> &crate::events::EventLog {
        self.events.log()
    }
    fn departed(&self, id: ObjectId) -> Option<crate::interp::ObjectView> {
        crate::interp::InterpEnv::lki(self, id)
    }
    fn cards_moved_with(&self, id: ObjectId) -> &[ObjectId] {
        self.events.other_cards(id)
    }
    fn turn_window(&self, player: PlayerId, key: &str) -> Option<i64> {
        crate::interp::InterpEnv::condition_fact(self, player, key)
    }
    fn revealed_top(&self, player: PlayerId) -> Option<ObjectId> {
        self.revealed_library_top(player)
    }
    fn linked_exiles(&self, source: ObjectId, link: &str) -> Vec<ObjectId> {
        let named = self.play.hooks.flow.links.get(&source);
        let mut ids = match (
            named.and_then(|names| names.get(link)),
            self.memories.get(source),
        ) {
            (Some(id), Some(memory)) => {
                memory
                    .linked()
                    .resolve_objects(*id, &self.zones, Some(ZoneKind::Exile))
            }
            _ => Vec::new(),
        };
        // CR 702.167c. The cards that were exiled to craft the permanent.
        ids.extend_from_slice(self.play.links.crafted_with(source, link));
        ids.retain(|&id| {
            let card = self.zones.object(id);
            card.is_some_and(|o| o.zone == ZoneId::Exile && !o.face_down)
        });
        ids.sort_unstable();
        ids.dedup();
        ids
    }
    // CR 103.1. Later turns do not change the recorded starter.
    fn day_night_fact(&self) -> i64 {
        use crate::designations::{DayNight, DesignationHost};
        match self.day_night() {
            DayNight::Neither => 0,
            DayNight::Day => 1,
            DayNight::Night => 2,
        }
    }
    fn started_game(&self, player: PlayerId) -> Option<i64> {
        self.starting_player.map(|first| i64::from(first == player))
    }
    fn starting_life(&self, player: PlayerId) -> i64 {
        self.initial_life(player, self.format.starting_life)
    }
}

impl World {
    pub(super) fn command_leaders(&self) -> &BTreeMap<CardId, PlayerId> {
        &self.play.command.leaders
    }

    // CR 103.4, 902.4. One computation for setup and later comparisons.
    fn initial_life(&self, player: PlayerId, base: i64) -> i64 {
        if crate::format::raid_boss::enabled(&self.format) && player.get() == 1 {
            40
        } else {
            // CR 903.12. More than two players start at 30 instead of the preset's 25.
            let preset = crate::format::short_leader();
            let more = self.format.format_id == preset.format_id
                && base == preset.starting_life
                && self.game.player_count() > 2;
            let base = if more { 30 } else { base };
            base.saturating_add(self.persona_modifiers(player).1)
        }
    }
}

/// The objects as the layer system and LKI read them.
pub(super) struct Board<'a> {
    memories: &'a MemoryTable,
    leaders: &'a BTreeMap<CardId, PlayerId>,
    entered: &'a [crate::interp::ObjectView],
    starting: &'a World,
    planar: Option<(ObjectId, PlayerId)>,
    game: &'a GameState,
    zones: &'a Zones,
    permanents: &'a Permanents,
    base_controllers: &'a BTreeMap<ObjectId, PlayerId>,
    events: &'a EventState,
    defs: &'a BTreeMap<CardId, CardDefinitionDSL>,
    back_faces: &'a std::collections::BTreeSet<ObjectId>,
    vocab: Option<&'static RulesVocabulary>,
    /// One object that left its zone, read as it last existed there (CR 608.2h).
    departed: Option<Departed<'a>>,
    /// The object whose copiable values are read: its flipped status isn't one (CR 707.2).
    copied: Option<ObjectId>,
}

/// The last known information of one object, with the permanent state to read it in.
#[derive(Clone, Copy)]
struct Departed<'a> {
    record: &'a LkiRecord,
    permanent: Option<&'a Permanent>,
}

impl<'a> Board<'a> {
    pub(super) fn of(w: &'a World) -> Board<'a> {
        Board {
            memories: &w.memories,
            leaders: &w.play.command.leaders,
            entered: &w.play.entered,
            starting: w,
            planar: w.play.variants.planar(),
            game: &w.game,
            zones: &w.zones,
            permanents: &w.permanents,
            base_controllers: &w.play.hooks.flow.base_controllers,
            events: &w.events,
            defs: &w.defs,
            back_faces: &w.play.back_faces,
            vocab: RulesVocabulary::bundled().ok(),
            departed: None,
            copied: None,
        }
    }

    /// The board to read the copiable values of `original` in.
    pub(super) fn copying(w: &'a World, original: ObjectId) -> Board<'a> {
        Board {
            copied: Some(original),
            ..Board::of(w)
        }
    }
}

/// Apply the face selected by a modal play in zones where it matters.
pub(crate) fn modal_query(
    def: &CardDefinitionDSL,
    mut query: LayoutQuery,
    back: bool,
) -> LayoutQuery {
    use crate::layouts::{CastChoice, FaceUp};
    if def.layout == fineprint_dsl::card::LayoutBehavior::Split && query.zone == ZoneKind::Stack {
        use crate::objects::SplitHalf;
        query.cast = CastChoice::SplitHalf(if back {
            SplitHalf::Right
        } else {
            SplitHalf::Left
        });
    }
    if def.layout == fineprint_dsl::card::LayoutBehavior::Prototype
        && back
        && matches!(query.zone, ZoneKind::Stack | ZoneKind::Battlefield)
    {
        query.cast = CastChoice::Prototype;
    }
    if back && query.zone == ZoneKind::Stack {
        use fineprint_dsl::card::LayoutBehavior;
        match def.layout {
            LayoutBehavior::Adventurer => query.cast = CastChoice::Adventure,
            LayoutBehavior::Omen => query.cast = CastChoice::Omen,
            // CR 712.6b, 712.8a. Only a cast marked transformed puts one here.
            LayoutBehavior::DfcNonmodal => query.cast = CastChoice::Transformed,
            _ => (),
        }
    }
    if def.layout == fineprint_dsl::card::LayoutBehavior::DfcModal {
        let face = if back { FaceUp::Back } else { FaceUp::Front };
        match query.zone {
            ZoneKind::Stack => query.cast = CastChoice::ModalFace(face),
            ZoneKind::Battlefield => query.status.face_up = face,
            _ => (),
        }
    }
    query
}

/// CR 202.3b, 712.6b, 712.6d. How the mana value of an object with the definition `def` is
/// derived: its back face uses the mana cost of the front face. `back` is the face of a spell and
/// `permanent` the state of a permanent. That of a `copy` is 0, even if the copy has both faces.
pub(crate) fn mana_value_source(
    def: &CardDefinitionDSL,
    kind: ZoneKind,
    back: bool,
    permanent: Option<&Permanent>,
    copy: bool,
) -> crate::layers::ManaValueProvenance {
    use fineprint_dsl::card::LayoutBehavior;
    let up = match kind {
        ZoneKind::Stack => back,
        ZoneKind::Battlefield => {
            permanent.is_some_and(|p| p.transformed && p.components.is_empty())
        }
        _ => false,
    };
    // A double-faced token that is no copy follows the first sentence of CR 202.3b.
    if up
        && matches!(
            def.layout,
            LayoutBehavior::DfcNonmodal | LayoutBehavior::DfcToken
        )
    {
        let face = def.faces.first().filter(|_| !copy);
        let front = face.and_then(|f| f.mana_cost.as_ref());
        return crate::layers::ManaValueProvenance::nonmodal_back_face(front);
    }
    crate::layers::ManaValueProvenance::plain()
}

/// CR 202.3c, 713.5c. How the mana value of a melded permanent is derived: from both front faces.
pub(crate) fn melded_value_source(
    permanent: Option<&Permanent>,
    defs: &BTreeMap<CardId, CardDefinitionDSL>,
    vocab: Option<&RulesVocabulary>,
) -> Option<crate::layers::ManaValueProvenance> {
    let parts = &permanent.filter(|p| p.melded)?.components;
    let pair = crate::layouts::MeldedPair::new(defs.get(parts.first()?)?, defs.get(parts.get(1)?)?);
    let values = crate::layers::CopiableValues::melded(&pair.ok()?, vocab?);
    Some(values.ok()?.provenance())
}

/// Whether a card with this layout has a face on each side. A meld card has not.
pub(super) fn two_sided(layout: fineprint_dsl::card::LayoutBehavior) -> bool {
    use fineprint_dsl::card::LayoutBehavior;
    matches!(
        layout,
        LayoutBehavior::DfcNonmodal | LayoutBehavior::DfcModal | LayoutBehavior::DfcToken
    )
}

impl ObjectWorld for Board<'_> {
    fn is_double_faced(&self, id: ObjectId) -> bool {
        self.zones
            .object(id)
            .and_then(|o| self.defs.get(&o.card))
            .is_some_and(|d| two_sided(d.layout))
    }

    fn has_adventure(&self, id: ObjectId) -> bool {
        self.zones
            .object(id)
            .and_then(|o| self.defs.get(&o.card))
            .is_some_and(|d| {
                d.faces
                    .iter()
                    .any(|f| f.face_kind == fineprint_dsl::card::FaceKind::Adventure)
            })
    }

    fn layer_memories(&self) -> Option<&crate::memory::MemoryTable> {
        Some(self.memories)
    }

    fn layer_history(&self) -> Option<&crate::events::History> {
        Some(self.events.history())
    }

    fn base_mana_value_provenance(&self, id: ObjectId) -> crate::layers::ManaValueProvenance {
        let departed = self.departed.filter(|d| d.record.object() == id);
        let (card, zone, permanent) = match (self.zones.object(id), departed) {
            (Some(o), _) => (o.card, o.zone, self.permanents.get(id)),
            (None, Some(d)) => (d.record.card(), d.record.zone(), d.permanent),
            (None, None) => return crate::layers::ManaValueProvenance::plain(),
        };
        if let Some(melded) = melded_value_source(permanent, self.defs, self.vocab) {
            return melded;
        }
        self.defs
            .get(&card)
            .map_or_else(crate::layers::ManaValueProvenance::plain, |def| {
                let back = self.back_faces.contains(&id);
                let copy = self.events.markers().is_copy(card);
                mana_value_source(def, zone.kind(), back, permanent, copy)
            })
    }

    fn layer_inputs(&self) -> Option<crate::layers::LayerInputs<'_>> {
        Some((self.zones, self.permanents, self.events.markers()))
    }

    fn objects(&self) -> Vec<ObjectId> {
        self.zones.all_object_ids()
    }

    fn base(&self, id: ObjectId) -> Option<ObjectBase> {
        let departed = self.departed.filter(|d| d.record.object() == id);
        let (card, zone, permanent) = match (self.zones.object(id), departed) {
            (Some(o), _) => (o.card, o.zone, self.permanents.get(id)),
            (None, Some(d)) => (d.record.card(), d.record.zone(), d.permanent),
            (None, None) => return None,
        };
        let def = self.defs.get(&card)?;
        let status = LayoutStatus {
            face_up: if permanent.is_some_and(|p| p.transformed) {
                crate::layouts::FaceUp::Back
            } else {
                crate::layouts::FaceUp::Front
            },
            flipped: self.copied != Some(id) && permanent.is_some_and(|p| p.status().flipped),
            ..LayoutStatus::default()
        };
        let kind = zone.kind();
        let query = modal_query(
            def,
            LayoutQuery::new(kind).with_status(status),
            self.back_faces.contains(&id),
        );
        let mut characteristics = if self.events.markers().is_prepare_spell(card) {
            crate::layouts::prepare_spell_characteristics(def, self.vocab?).ok()?
        } else if def.layout == fineprint_dsl::card::LayoutBehavior::Venue {
            // CR 718.1. A single printed face, including the face-up junkyard.
            crate::objects::Characteristics::from_face(def.faces.first()?, self.vocab?).ok()?
        } else if def.layout == fineprint_dsl::card::LayoutBehavior::DfcToken
            && permanent.is_some_and(|p| p.transformed && p.components.is_empty())
        {
            // CR 707.8a. Layer one must see the selected token face, even
            // while computing the other face of a transforming copy.
            crate::objects::Characteristics::from_face(def.faces.get(1)?, self.vocab?).ok()?
        } else if def.layout == fineprint_dsl::card::LayoutBehavior::Room
            && permanent.is_none_or(|p| p.components.is_empty())
        {
            crate::api::room_base(
                def,
                kind,
                self.back_faces.contains(&id),
                permanent,
                self.vocab?,
            )?
        } else if let Some(p) = permanent.filter(|p| !p.components.is_empty()) {
            crate::sandbox::combined(p, self.defs, query, self.vocab?)?
        } else {
            base_characteristics(def, &query, self.vocab?)
                .ok()
                .or_else(|| crate::support::smoke::characteristics(def, kind).ok())?
        };
        // A leader has the color chosen before the game (CR 903.4). A copy of its card has none.
        if self.copied != Some(id)
            && permanent.is_none_or(|p| p.components.is_empty())
            && let Some(color) = self.starting.play.command.colors.get(&card)
            && let Some(color) = fineprint_dsl::card::ColorBitmask::new(*color)
        {
            characteristics.colors = color;
        }
        let controller = match permanent {
            Some(p) => Some(
                self.base_controllers
                    .get(&id)
                    .copied()
                    .unwrap_or_else(|| p.controller()),
            ),
            // CR 108.4, 109.4, 309.4c. The dungeon is uncontrolled.
            // Its owner controls its room abilities.
            None if kind == ZoneKind::Command
                && def.layout == fineprint_dsl::card::LayoutBehavior::Dungeon =>
            {
                None
            }
            None if kind == ZoneKind::Command => self
                .planar
                .filter(|&(plane, _)| plane == id)
                .map(|(_, p)| p)
                .or_else(|| self.zones.object(id).map(|o| o.owner)),
            None => match self.zones.object(id) {
                Some(o) => o.rules_controller(),
                None => departed.and_then(|d| d.record.controller()),
            },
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

    fn owner(&self, id: ObjectId) -> Option<PlayerId> {
        self.zones.object(id).map(|o| o.owner)
    }

    fn matches(&self, selector: &ObjectSelectorAST, ctx: &MatchContext<'_>) -> bool {
        crate::layers::statics::matches(&self.static_inputs(), selector, ctx)
    }
}

impl Board<'_> {
    fn evaluated(&self, id: ObjectId) -> Option<crate::layers::Evaluated> {
        let effects = self.game.effects();
        if effects.is_empty() {
            return crate::layers::evaluate(effects, &GameEnvironment::new(self.game, self), id)
                .ok();
        }
        crate::layers::evaluate_live(&self.static_inputs(), &[id], Some(id))
            .remove(&id)
            .map(|(v, _)| v)
    }

    fn static_inputs(&self) -> crate::layers::statics::Board<'_> {
        crate::layers::statics::Board {
            world: self,
            game: self.game,
            zones: self.zones,
            permanents: self.permanents,
            memories: Some(self.memories),
            leaders: Some(self.leaders),
            entered: self.entered,
            starting: Some(self.starting),
            history: self.events.history(),
        }
    }
}

impl World {
    fn resolve_host_top(
        &mut self,
        choices: &mut ChoiceContext<'_>,
    ) -> Result<crate::resolve::ResolveOutcome, Interrupt> {
        // A pass that a shortcut supplied leaves its id to the first question of the resolution.
        self.play.decision = None;
        let plan = choices.plan.clone();
        let result = self.work_scope(|w| {
            let guard = w.guard(choices);
            let log = w.events.log().len();
            w.play.hooks.flow.begin_resolution(log);
            w.play.hooks.resolving_x = None;
            if let Some(top) = w.play.stack.last().map(|e| e.id) {
                let waiting: std::collections::BTreeSet<_> =
                    w.play.stack.iter().map(|e| e.id).collect();
                (w.play.control).begin_resolution(top, |id| waiting.contains(&id));
                choices.resolution_control = w.play.control.resolution();
            }
            let result = fault_in(w.resolve_entry(choices)).unwrap_or_else(|fault| {
                // No smaller unit could be left out, so the whole resolution is. The object is
                // not countered (CR 608.2n, 608.3e by analogy).
                w.leave_out(choices, Some(guard), fault, None, None);
                w.play.hooks.flow.end_resolution();
                let outcome = crate::resolve::abandon_top(w, choices)?;
                w.check_action()?;
                Ok(outcome)
            });
            w.play.hooks.flow.end_resolution();
            w.play.hooks.resolving_x = None;
            // A question leaves the control as it is for the player who answers it.
            if result.is_ok() {
                w.play.control.end_resolution();
                choices.resolution_control = None;
            }
            result
        });
        if result.is_err() {
            // CR 500.7, 500.8, 500.9. The next run resolves the object again from its start, so
            // the turns, phases and steps it added so far go with the rest of its effects.
            choices.plan = plan;
        }
        result
    }

    fn resolve_entry(
        &mut self,
        choices: &mut ChoiceContext<'_>,
    ) -> Result<crate::resolve::ResolveOutcome, Interrupt> {
        let top = self
            .play
            .stack
            .last()
            .ok_or_else(|| misplaced("no stack object"))?;
        let controller = top.controller;
        if self.game.player_count() > 2 {
            choices.departures.controllers.insert(top.id, controller);
        }
        let trigger = match &top.kind {
            crate::resolve::EntryKind::Triggered(t) => {
                t.source.map(|id| (id, t.ability_id.clone()))
            }
            _ => None,
        };
        let spell = matches!(top.kind, crate::resolve::EntryKind::Spell(_)).then_some(top.id);
        let mut unattached = false;
        let entrant = match &top.kind {
            crate::resolve::EntryKind::Spell(facts) => {
                use crate::resolve::PermanentSpellKind as Kind;
                let check = crate::resolve::recheck_targets(self, top);
                // CR 608.3b, 702.103e, 702.140b. Without a legal target a bestowed or mutating
                // spell enters as a creature. With one a mutating spell merges.
                let enters = match facts.permanent {
                    None => false,
                    Some(Kind::Plain | Kind::Aura) => !check.all_illegal(),
                    Some(Kind::BestowedAura) => {
                        unattached = check.all_illegal();
                        true
                    }
                    Some(Kind::Mutating) => check.legal.is_empty(),
                };
                let record = self.zones.object(top.id).filter(|_| enters);
                record.map(|r| (top.id, r.card))
            }
            _ => None,
        };
        if unattached
            && let Some((id, _)) = entrant
            && let Some((_, effect)) = self.play.cost_layers.remove(&id)
        {
            // CR 702.103e. It is no longer an Aura, also for what looks at how it enters.
            self.game.remove_effect(effect);
        }
        let named = match spell {
            Some(id) => self.begin_paradigm_name(id, controller),
            None => vec![],
        };
        if let Some((id, _)) = entrant {
            self.play.entry = self.plan_entry(choices, id, controller)?;
        }
        if let Some(crate::resolve::EntryKind::Triggered(t)) =
            self.play.stack.last().map(|e| &e.kind)
            && matches!(t.origin, crate::triggers::TriggerOrigin::Sourceless(_))
        {
            self.resolve_designation(choices, &t.clone())?;
        }
        let outcome = if let Some((_, card)) = entrant {
            let before = self.clone();
            let outcome = self.assemble_entry(&before, |w| {
                let outcome = crate::resolve::resolve_top(w, choices)?;
                let plan = std::mem::take(&mut w.play.entry);
                let hidden = plan.enters_face_down();
                if let Some(id) = w.zones.object_of_card(card)
                    && w.permanents
                        .get(id)
                        .is_some_and(|p| p.status().face_down == hidden)
                {
                    w.complete_entry(choices, id, plan)?;
                }
                Ok(outcome)
            })?;
            self.place_entry_lore(choices)?;
            outcome
        } else {
            crate::resolve::resolve_top(self, choices)?
        };
        match outcome {
            crate::resolve::ResolveOutcome::Resolved { object, .. } => {
                self.play.hooks.resolved_names.extend(named);
                self.publish(Domain::StackResolved { controller, object })
            }
            crate::resolve::ResolveOutcome::DidNotResolve { reason, .. } => {
                use crate::resolve::NoResolveReason;
                use crate::view::TriggerRemovedReason;
                let reason = match reason {
                    NoResolveReason::InterveningIfFalse => {
                        Some(TriggerRemovedReason::InterveningIfFalse)
                    }
                    NoResolveReason::AllTargetsIllegal => {
                        Some(TriggerRemovedReason::NoLegalTargets)
                    }
                    NoResolveReason::OptionalDeclined | NoResolveReason::NotCarriedOut => None,
                };
                if let (Some((source, ability_id)), Some(reason)) = (trigger, reason) {
                    self.publish(Domain::TriggerRemoved {
                        controller,
                        source,
                        ability_id,
                        reason,
                    });
                }
            }
            crate::resolve::ResolveOutcome::EmptyStack => {
                return Err(misplaced("no stack object"));
            }
        }
        self.check_action()?;
        Ok(outcome)
    }
}

impl World {
    /// Resolution order is last-in first-out, including abilities without cards.
    pub(super) fn stack_entries(&self) -> &[crate::resolve::StackEntry] {
        &self.play.stack
    }

    /// Runs `f` with an event context over this world (the LKI provider is the layer-evaluated
    /// view of a snapshot taken first, as `EventContext` documents).
    fn with_context<T>(&mut self, f: impl FnOnce(&mut EventContext<'_>) -> T) -> T {
        let snap = self.clone();
        let board = Board::of(&snap);
        let env = GameEnvironment::new(&snap.game, &board);
        let life_rule = |p, delta| snap.life_prohibited(p, delta);
        let loss_rule = |p, amount| snap.loss_from_damage(p, amount);
        let floor_rule = |p, life| snap.damage_floor(p, life);
        let life_instead = |p| Some(snap.saving_life(p)?.0);
        let provider = LayeredProvider::new(snap.game.effects(), &env)
            .with_life_rule(&life_rule)
            .with_floor_rule(&floor_rule)
            .with_life_instead(&life_instead)
            .with_loss_rule(&loss_rule);
        // CR 120.4c. `apply_damage_results` puts these counters through the live replacements.
        self.events.defer_damage_counters();
        self.events.saturate();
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
        let result = f(&mut ctx);
        for player in self.events.take_life_saved() {
            if let Some((_, then)) = snap.saving_life(player) {
                self.play.hooks.life_saved.push(then);
            }
        }
        self.report_saturation();
        result
    }

    /// Executes `events` as one simultaneous batch (nothing when empty).
    fn execute(&mut self, mut events: Vec<GameEvent>) -> Result<(), Interrupt> {
        events.retain(|e| self.permits_counter_event(e));
        if events.is_empty() {
            return Ok(());
        }
        self.unmask_unprompted(&events)?;
        let before = self.clone();
        let batch = EventBatch::from_events(events);
        self.with_context(|ctx| ctx.execute_batch(&batch).map(|_| ()))
            .map_err(|e| failure(format!("event: {e}")))?;
        self.observe_batches(&before)?;
        // No choices can be asked here, so the entry lore of a Saga is put directly.
        let lore = std::mem::take(&mut self.play.hooks.entry_lore);
        self.execute(lore)
    }

    /// Executes one event.
    fn execute_one(&mut self, event: GameEvent) -> Result<(), Interrupt> {
        if !self.permits_counter_event(&event) {
            return Ok(());
        }
        if let GameEvent::Draw { player } = event
            && self.draw_prohibited(player)
        {
            return Ok(());
        }
        self.unmask_unprompted(std::slice::from_ref(&event))?;
        let before = self.clone();
        self.with_context(|ctx| ctx.execute(EventInstance::new(event)).map(|_| ()))
            .map_err(|e| failure(format!("event: {e}")))?;
        self.observe_batches(&before)?;
        // No choices can be asked here, so the entry lore of a Saga is put directly.
        let lore = std::mem::take(&mut self.play.hooks.entry_lore);
        self.execute(lore)
    }

    /// Whether `player` has lost the game (the `LOST_THE_GAME` designation).
    fn has_lost(&self, player: PlayerId) -> bool {
        self.game
            .player(player)
            .is_none_or(|p| p.designation(LOST_THE_GAME).is_some())
    }

    /// Records the end of the game when at most one player has not lost (a game of two).
    fn check_game_over(&mut self) {
        self.check_result_after_losses(GameOverReason::StateBasedAction);
    }

    fn check_result_after_losses(&mut self, reason: GameOverReason) {
        if self.game_over.is_some() {
            return;
        }
        let order = self.game.turn_order().to_vec();
        let (losers, remaining): (Vec<PlayerId>, Vec<PlayerId>) =
            order.iter().partition(|&&p| self.has_lost(p));
        if remaining.len() > 1
            && !(crate::format::raid_boss::enabled(&self.format)
                && losers.iter().any(|p| p.get() == 1))
            && !(crate::format::paired::enabled(&self.format)
                && remaining.len() == 2
                && crate::format::paired::partner(&self.game, remaining[0]) == Some(remaining[1]))
        {
            return;
        }
        let winners = remaining;
        let mut losers = losers;
        losers.retain(|p| !self.play.drawn.contains(p));
        let reason = if winners.is_empty() {
            GameOverReason::Draw
        } else {
            reason
        };
        self.finish_loss(winners, losers, reason);
    }

    fn finish_loss(
        &mut self,
        mut winners: Vec<PlayerId>,
        mut losers: Vec<PlayerId>,
        reason: GameOverReason,
    ) {
        // CR 904.2, 104.2c. Earlier losses do not exclude members of the winning team.
        if crate::format::raid_boss::enabled(&self.format) && winners.iter().any(|p| p.get() != 1) {
            winners = self
                .game
                .turn_order()
                .iter()
                .copied()
                .filter(|p| p.get() != 1)
                .collect();
            losers.retain(|p| p.get() == 1);
        }
        winners.sort_unstable();
        losers.sort_unstable();
        self.disclose_faces(None);
        self.game_over = Some(GameOver {
            winners,
            losers,
            reason,
        });
    }

    /// Ends the game outside a run: `loser` loses (CR 104.3a for a concession; a timeout under
    /// the game-loss policy alike) and, in a game of two, the other player wins at once.
    pub(super) fn end_by_loss(&mut self, loser: PlayerId, reason: GameOverReason) {
        for loser in std::iter::once(loser).chain(crate::format::paired::partner(&self.game, loser))
        {
            if let Some(mut p) = self.game.player_mut(loser) {
                p.set_designation(LOST_THE_GAME, crate::state::DesignationValue::Flag);
            }
        }
        // Nobody holds priority after the game ended; a failure leaves the old value, which
        // nothing reads any more.
        let _ = self.game.set_priority_player(None);
        let winners: Vec<PlayerId> = self
            .game
            .turn_order()
            .iter()
            .copied()
            .filter(|&p| !self.has_lost(p))
            .collect();
        let losers: Vec<PlayerId> = self
            .game
            .turn_order()
            .iter()
            .copied()
            .filter(|&p| self.has_lost(p) && !self.play.drawn.contains(&p))
            .collect();
        self.finish_loss(winners, losers, reason);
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

impl World {
    /// The state hash in the match checkpoint and in the key of a determinized fork, and so in its
    /// save. For a determinized fork it leaves out what its viewers aren't told of the abilities on
    /// the stack (REQ-API-004, CR-098). What stays inside the engine compares the full
    /// [`Transactional::state_hash`].
    pub(super) fn checkpoint_hash(&self) -> Digest {
        self.hash_state(self.play.viewers.is_some())
    }

    fn hash_state(&self, sampled: bool) -> Digest {
        let mut out = Vec::new();
        self.game.state_hash().encode_canonical(&mut out);
        self.zones.encode_canonical(&mut out);
        self.permanents.encode_records(&mut out);
        self.events.encode_canonical(&mut out);
        if sampled {
            self.play.encode_told(&self.permanents, &mut out);
        } else {
            self.play.encode(&self.permanents, &mut out);
        }
        // CR 615.7. A shield keeps its remaining amount only in the registry.
        if !self.replacements.is_empty() {
            out.extend_from_slice(b"replacements");
            self.replacements.encode_canonical(&mut out);
        }
        // CR 310.9. The protector of a battle decides who can attack it.
        if !self.sba_env.battle_protectors.is_empty() {
            out.extend_from_slice(b"battle-protectors");
            self.sba_env.battle_protectors.encode_canonical(&mut out);
        }
        if let Some(scheduler) = &self.scheduler {
            scheduler.encode_pending(&mut out);
            // CR 103.8a. The skip matters only while a draw step can still come this turn.
            if self.turn_state.first_turn_draw_skip_used() && scheduler.draw_step_to_come() {
                out.extend_from_slice(b"first-draw-skip");
                true.encode_canonical(&mut out);
            }
        }
        sha256(&out)
    }
}

impl Transactional for World {
    fn state_hash(&self) -> Digest {
        self.hash_state(false)
    }

    fn priority_player(&self) -> Option<PlayerId> {
        self.game.turn().priority_player()
    }

    fn carry_durable(mut restored: Self, before: &Self, after: &Self) -> Self {
        // CR 734.1. Carry only the committed payment into the restored
        // world, independent of reversible payments made before it.
        restored.carry_payment(before, after);
        restored
    }
}

impl GameStartHost for World {
    fn before_shuffle(&mut self, choices: &mut ChoiceContext<'_>) -> Result<(), Interrupt> {
        self.choose_companions(choices)?;
        self.setup_variants(choices)
    }
    // CR 902.5, 902.5a. Recompute the same size for every mulligan.
    fn starting_hand_size(&self, p: PlayerId) -> u32 {
        self.format
            .starting_hand_size
            .saturating_add_signed(self.persona_modifiers(p).0)
    }
    fn before_decision(&mut self, request: u64) {
        self.restore_edit(request);
        if let Err(e) = self.apply_nested_losses(request) {
            self.play.error = Some(e);
        }
    }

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
        for object in self.deal_again(player, order) {
            let request = MoveRequest {
                position: Position::Bottom,
                ..MoveRequest::new(ZoneKind::Library)
            };
            self.zones
                .move_object(&mut self.ids, object, request)
                .map_err(|e| failure(format!("library order: {e}")))?;
        }
        self.play
            .knowledge
            .shuffle_library(&self.zones, player, &[])
            .map_err(|e| failure(format!("{e:?}")))?;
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

    fn before_mulligan(
        &mut self,
        player: PlayerId,
        choices: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt> {
        self.offer_new_hand(player, choices)
    }

    fn return_hand_to_library(&mut self, player: PlayerId) -> Result<(), Interrupt> {
        let hand = self.zones.contents(ZoneId::Hand(player));
        self.put_library_bottom(&hand)
    }

    fn put_on_library_bottom(
        &mut self,
        player: PlayerId,
        cards: &[ObjectId],
    ) -> Result<(), Interrupt> {
        let physical: Vec<_> = cards
            .iter()
            .filter_map(|&id| self.zones.object(id).map(|r| r.card))
            .collect();
        self.put_library_bottom(cards)?;
        let library = self.library(player);
        for card in physical {
            if let Some(id) = self.zones.object_of_card(card)
                && let Some(index) = library.iter().position(|&o| o == id)
            {
                self.play
                    .knowledge
                    .set_position_known(&self.zones, player, player, index, id)
                    .map_err(|e| failure(format!("bottom: {e:?}")))?;
            }
        }
        Ok(())
    }

    fn set_starting_player(&mut self, player: PlayerId) -> Result<(), Interrupt> {
        self.starting_player = Some(player);
        // CR 103.2d, 123.2. No RNG consumption in a game without
        // constructed sheets. Distinct limited copies keep separate slots.
        for (&owner, sheets) in &self.play.sticker_sheets {
            let mut chosen = sheets.clone();
            if !self.format.deck.limited {
                self.game.prng_mut().shuffle(&mut chosen);
                chosen.truncate(3);
                chosen.sort();
            }
            self.play.chosen_sheets.insert(owner, chosen);
        }
        Ok(())
    }

    fn set_player_life(&mut self, player: PlayerId, life: i64) -> Result<(), Interrupt> {
        let life = self.initial_life(player, life);
        let mut p = self
            .game
            .player_mut(player)
            .ok_or_else(|| failure("unknown player".to_owned()))?;
        p.set_life(life);
        Ok(())
    }

    fn pregame_eligible(&self, player: PlayerId) -> Vec<ObjectId> {
        self.pregame(player)
    }

    fn perform_pregame_actions(
        &mut self,
        player: PlayerId,
        cards: &[ObjectId],
        choices: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt> {
        self.pregame_action(player, cards, choices)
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
    fn loop_config(&self) -> Option<crate::loops::LoopConfig> {
        if self.game_over.is_some() || self.play.loop_paused {
            None
        } else {
            let config = crate::loops::LoopConfig::default();
            #[cfg(test)]
            let config = work_limits::with_test_limits(config);
            Some(config)
        }
    }
    fn loop_objects(&self) -> Vec<ObjectId> {
        self.position_order()
            .into_iter()
            .flat_map(|zone| self.zones.contents(zone))
            .chain(self.play.stack.iter().map(|e| e.id))
            .collect()
    }
    fn loop_components(&self) -> crate::loops::LoopComponents {
        self.loop_position()
    }
    fn loop_reserves(&self) -> BTreeMap<Vec<u8>, u64> {
        self.reserves()
    }
    fn loop_growth(
        &self,
        run: &mut crate::loops::GrowthRun,
        request: u64,
        step: u64,
    ) -> Option<crate::loops::LoopDraw> {
        self.judge_growth(run, request, step)
    }
    fn loop_halt(&mut self, verdict: crate::loops::LoopVerdict) {
        use crate::loops::LoopVerdict;
        match verdict {
            LoopVerdict::Continue => (),
            // CR 104.4b. No player loses because of a mandatory loop.
            LoopVerdict::MandatoryLoop(draw) => {
                if self.exit_loop_group(draw.first_seen_step) {
                    return;
                }

                self.disclose_faces(None);
                self.game_over = Some(GameOver {
                    winners: Vec::new(),
                    losers: Vec::new(),
                    reason: GameOverReason::Draw,
                })
            }
            LoopVerdict::StepBudgetExceeded(fault) => {
                self.play.loop_paused = true;
                self.publish(crate::view::OmniscientEvent::EngineFault {
                    kind: fault.kind,
                    details: fault.details,
                });
            }
        }
    }
    fn before_decision(&mut self, request: u64) {
        self.restore_edit(request);
        if let Err(e) = self.apply_nested_losses(request) {
            self.play.error = Some(e);
        }
    }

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
        self.play.loop_paused || self.game_over.is_some() || self.has_lost(player)
    }

    /// One real state-based-action pass through [`perform_all_replaced`], then the game-end
    /// check. Nothing once the game is over.
    fn sba_pass(&mut self, choices: &mut ChoiceContext<'_>) -> Result<SbaOutcome, BusInterrupt> {
        self.work_scope(|w| w.note_created(|w| w.run_sba_pass(choices)))
    }

    fn check_created_objects(&self) -> bool {
        self.last_check_created()
    }

    fn place_triggers(
        &mut self,
        apnap: &[PlayerId],
        choices: &mut ChoiceContext<'_>,
    ) -> Result<TriggerPlacement, Interrupt> {
        self.check_action()?;
        self.refresh_rules()?;
        let placement = self.stack_waiting(apnap, choices)?;
        self.priority_nears();
        Ok(placement)
    }

    fn stack_is_empty(&self) -> bool {
        self.play.stack.is_empty()
    }

    fn resolve_top(&mut self, choices: &mut ChoiceContext<'_>) -> Result<(), Interrupt> {
        self.resolve_host_top(choices).map(|_| ())
    }

    fn priority_actions(&self, player: PlayerId) -> Vec<ChoiceResponse> {
        self.remembering(|| crate::actions::priority_actions(self, player))
    }

    fn take_action(
        &mut self,
        player: PlayerId,
        action: &ChoiceResponse,
        choices: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt> {
        self.perform(player, action, choices)?;
        self.return_exiled(choices)
    }
    fn try_take_action(
        &mut self,
        player: PlayerId,
        action: &ChoiceResponse,
        choices: &mut ChoiceContext<'_>,
    ) -> Result<crate::turn::ActionOutcome, Interrupt> {
        self.play.reversed = false;
        self.take_action(player, action, choices)?;
        Ok(if self.play.reversed {
            // CR 734.1, 734.2. The player acts again at once, but a mana ability that was not
            // reversed can have changed the top card they may look at.
            self.refresh_library_look()?;
            crate::turn::ActionOutcome::RolledBack
        } else {
            crate::turn::ActionOutcome::Taken
        })
    }
}

impl World {
    fn run_sba_pass(
        &mut self,
        choices: &mut ChoiceContext<'_>,
    ) -> Result<SbaOutcome, BusInterrupt> {
        use replacement::LiveRedirects;
        if self.game_over.is_some() {
            return Ok(idle_sba());
        }
        self.after_life_saved(choices)?;
        if self.format.players.range_of_influence.is_some()
            || !self.format.players.seat_ranges.is_empty()
        {
            let step = choices
                .loops
                .as_ref()
                .map_or(0, |d| d.steps().saturating_sub(1));
            if step == 0 {
                self.play.involved.clear();
            }
            for player in self
                .play
                .stack
                .last()
                .map(|e| e.controller)
                .into_iter()
                .chain(self.play.waiting.iter().map(|(t, _)| t.controller))
                .chain(self.play.inherent.iter().map(|t| t.controller))
            {
                self.play.involved.insert(player, step);
            }
        }
        self.return_exiled(choices)?;
        self.apply_daybound(choices)?;
        let returned =
            self.carnival_sba(choices)? | self.variant_sba()? | self.command_returns(choices)?;
        self.refresh_dungeons();
        self.refresh_chapters();
        self.refresh_attachments();
        self.refresh_battles();
        self.refresh_counts()?;
        // CR 506.4. Before the checks and before anyone gets priority.
        self.leave_combat_by_type()?;
        self.refresh_worlds();
        let snap = self.clone();
        let board = Board::of(&snap);
        let env = GameEnvironment::new(&snap.game, &board);
        let life_rule = |p, delta| snap.life_prohibited(p, delta);
        let provider = LayeredProvider::new(snap.game.effects(), &env).with_life_rule(&life_rule);
        let mut registry = SbaRegistry::standard();
        if self.format.players.range_of_influence.is_some()
            || !self.format.players.seat_ranges.is_empty()
        {
            let mut pairs = std::collections::BTreeSet::new();
            for &source in self.game.turn_order() {
                for &other in self.game.turn_order() {
                    if self.influence(source, other) {
                        pairs.insert((source, other));
                    }
                }
            }
            registry.scope_worlds(pairs);
        }
        let effects = snap.game.effects().clone();
        let defs = Arc::clone(&self.defs);
        let old_aura = self.sba_env.illegal_aura_targets.clone();
        let old_equip = self.sba_env.illegal_equipment_targets.clone();
        for id in self.permanents.ids() {
            if let Some(target) = self.permanents.attached_to(id)
                && !self.attachment_rules_allow(id, target)
            {
                self.sba_env.illegal_aura_targets.insert((id, target));
                self.sba_env.illegal_equipment_targets.insert((id, target));
            }
        }
        let rules = snap.live_rules()?;
        // CR 101.2, 704.5j.
        self.sba_env.legend_exempt = rules
            .entries(fineprint_dsl::ability::RuleKind::SbaRule)
            .iter()
            .filter(|r| {
                let rule = r.modification.params.get("rule");
                rule.is_some_and(|v| v == "NO_LEGEND_RULE")
            })
            .flat_map(|r| {
                let ids = snap.permanents.ids().into_iter();
                ids.filter(|&id| snap.combat_selects(r, "objects", id))
            })
            .collect();
        let mut old_limits = None;
        for rule in rules.entries(fineprint_dsl::ability::RuleKind::SbaRule) {
            let params = &rule.modification.params;
            let named = |v: &str| params.get("rule").is_some_and(|r| r == v);
            // CR 101.2, 704.5i.
            let stays = named("NO_ZERO_LOYALTY");
            // CR 704.5r.
            let limit = named("COUNTER_LIMIT").then(|| {
                let kind = params.get("counterKind")?.as_str()?;
                Some((kind.to_owned(), params.get("limit")?.as_i64()?))
            });
            let limit = limit.flatten();
            // CR 704.5g.
            let by_power = named(sba_facts::LETHAL_BY_POWER);
            let single = named(sba_facts::LETHAL_SINGLE_SOURCE);
            if !stays && limit.is_none() && !by_power && !single {
                continue;
            }
            for id in snap.permanents.ids() {
                if !snap.combat_selects(rule, "objects", id) {
                    continue;
                }
                if stays {
                    self.sba_env.loyalty_exempt.insert(id);
                }
                if by_power && let Some(n) = snap.lethal_power(id) {
                    self.sba_env.lethal_sizes.insert(id, n);
                }
                if single {
                    let most = snap.damage_of_one_source(id);
                    self.sba_env.lethal_marks.insert(id, most);
                }
                if let Some((kind, most)) = &limit {
                    old_limits.get_or_insert_with(|| self.sba_env.counter_limits.clone());
                    let limits = self.sba_env.counter_limits.entry(id).or_default();
                    let least = limits.entry(kind.clone()).or_insert(*most);
                    *least = (*least).min(*most);
                }
            }
        }
        self.sba_env.cannot_lose = snap.exempt_players(&rules, "CANT_LOSE");
        let mut life_only = snap.exempt_players(&rules, "IGNORE_NONPOSITIVE_LIFE");
        if crate::format::paired::enabled(&self.format) {
            self.sba_env.variant = crate::sba::GameVariant::PairedTeams;
            registry.team_losses();
            for seat in life_only.clone() {
                life_only.extend(crate::format::paired::partner(&self.game, seat));
            }
            for seat in self.sba_env.cannot_lose.clone() {
                self.sba_env
                    .cannot_lose
                    .extend(crate::format::paired::partner(&self.game, seat));
            }
        }
        registry.ignore_nonpositive_life(life_only);
        let view_env = self.sba_env.clone();
        let mut post = |ctx: &EventContext<'_>,
                        view: &mut dyn FnMut(
            &ContinuousEffects,
            &dyn LayerEnvironment,
            &dyn SbaEnvironment,
        )| {
            let after = Board {
                memories: ctx.memories,
                leaders: &snap.play.command.leaders,
                entered: &snap.play.entered,
                starting: &snap,
                planar: snap.play.variants.planar(),
                game: ctx.game,
                zones: ctx.zones,
                permanents: ctx.permanents,
                base_controllers: &snap.play.hooks.flow.base_controllers,
                events: ctx.events,
                defs: &defs,
                back_faces: &snap.play.back_faces,
                vocab: RulesVocabulary::bundled().ok(),
                departed: None,
                copied: None,
            };
            let env = GameEnvironment::new(ctx.game, &after);
            view(ctx.game.effects(), &env, &view_env);
        };
        self.replacements.command_choices = self.command_choices();
        // CR 704.5g, 704.5h. Only marked damage makes a state-based action destroy.
        let destruction = if self
            .permanents
            .ids()
            .into_iter()
            .any(|id| self.events.markers().damage(id) > 0)
        {
            let mut registry = std::mem::take(&mut self.replacements);
            let added = self.destruction_effects(&mut registry);
            self.replacements = registry;
            added?
        } else {
            vec![]
        };
        // CR 614.1, 614.4. The live zone-change abilities, as they were before the pass.
        let mut live = LiveRedirects::new(&snap);
        self.events.saturate();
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
            perform_all_replaced(
                &registry,
                &mut ctx,
                &mut self.replacements,
                &effects,
                &env,
                &mut self.sba_env,
                choices,
                &mut post,
                &mut live,
            )
        };
        if let Ok(result) = &out {
            for e in live.left_out_of(&result.executed) {
                self.report_definition(&e);
            }
        }
        for limit in &live.limits {
            self.report_limit(limit);
        }
        self.report_saturation();
        self.replacements.command_choices.clear();
        self.replacements.blocked_regeneration.clear();
        // An applied effect used itself up; the others last for this pass only.
        let mut instead = vec![];
        for (id, saved) in destruction {
            if self.replacements.remove(id).is_none() && out.is_ok() {
                instead.extend(saved.instead);
                for object in saved.healed {
                    self.events.markers_mut().heal(object);
                }
                for object in saved.regenerated {
                    use crate::effects::EffectHost;
                    if let Err(e) = self.clear_damage_and_remove_from_combat(object) {
                        self.play.error = Some(Interrupt::Error(e));
                    }
                }
            }
        }
        let mut out = out;
        if let Ok(result) = &mut out {
            result.performed |= returned;
            self.command_losses(result, &mut live);
        }
        let followups = live.followups;
        self.sba_env.cannot_lose.clear();
        self.sba_env.legend_exempt.clear();
        self.sba_env.loyalty_exempt.clear();
        self.sba_env.lethal_sizes.clear();
        self.sba_env.lethal_marks.clear();
        if let Some(old) = old_limits {
            self.sba_env.counter_limits = old;
        }
        if out.is_ok() {
            use crate::designations::{DesignationChange, DesignationHost};
            for p in snap.game.turn_order().iter().copied() {
                if let Some(progress) = snap.dungeon_progress(p)
                    && self.dungeon_progress(p).is_none()
                {
                    self.set_player_designation(p, "ventureMarker", None);
                    self.record(DesignationChange::DungeonCompleted {
                        player: p,
                        dungeon: progress.dungeon,
                    });
                }
            }
        }
        // CR 701.19a, 704.5g-h. Only consumed regeneration shields
        // remove damage and take their permanent out of combat.
        if out.is_ok() {
            use crate::effects::EffectHost;
            for id in snap.replacements.ids() {
                if let Some(shield) = snap.replacements.get(id)
                    && shield.description == crate::effects::REGENERATION_SHIELD
                    && self.replacements.get(id).is_none()
                    && let Some(object) = shield.matcher.affected_object
                    && let Err(e) = self.clear_damage_and_remove_from_combat(object)
                {
                    self.play.error = Some(Interrupt::Error(e));
                }
            }
            let left: std::collections::BTreeSet<_> = self.replacements.ids().into_iter().collect();
            if let Err(e) = self.regeneration_followups(&snap, |id| !left.contains(&id)) {
                self.play.error = Some(e);
            }
        }
        self.sba_env.illegal_aura_targets = old_aura;
        self.sba_env.illegal_equipment_targets = old_equip;
        if out.is_ok()
            && let Err(e) = self
                .split_stickers(&snap, choices)
                .and_then(|()| self.observe_batches(&snap))
                .and_then(|()| self.place_entry_lore(choices))
        {
            self.play.error = Some(e);
        }
        if out.as_ref().is_ok_and(|o| !o.lost_players.is_empty()) {
            if crate::format::paired::enabled(&self.format) {
                for p in snap.game.turn_order().iter().copied() {
                    if self.has_lost(p)
                        && let Some(mate) = crate::format::paired::partner(&self.game, p)
                        && let Some(mut player) = self.game.player_mut(mate)
                    {
                        player.set_designation(LOST_THE_GAME, crate::state::DesignationValue::Flag);
                    }
                }
            } else if self.game.player_count() > 2
                && let Err(e) = self.departures()
            {
                self.play.error = Some(e);
            }
            if self.game.player_count() <= 2 || crate::format::paired::enabled(&self.format) {
                for &p in snap.game.turn_order() {
                    if self.has_lost(p) && !snap.has_lost(p) {
                        self.publish_loss(p);
                    }
                }
            }
            self.check_game_over();
        }
        if let Ok(result) = &out
            && self.play.error.is_none()
        {
            self.return_exiled(choices)?;
            let followed = self
                .clear_returned_leaders(choices, &result.executed)
                .and_then(|()| self.finish_instead(choices, followups))
                .and_then(|()| {
                    let mut instead = instead.iter();
                    instead.try_for_each(|done| self.instead_of_destruction(choices, done))
                });
            if let Err(e) = followed {
                // REQ-API-001. The pass is one procedure: none of it stays while a choice of
                // what follows the event is open.
                *self = snap.clone();
                return Err(e.into());
            }
        }
        out
    }
}

impl TurnHost for World {
    fn begin_turn(&mut self, active: PlayerId) -> Result<(), Interrupt> {
        if self.game_over.is_some() {
            return Ok(());
        }
        self.play.hooks.flow.delayed.expire_turn();
        self.forget_tapped_for().map_err(Interrupt::Error)?;
        self.planar_turn(active)?;
        self.play.seats_at_turn_start = self
            .game
            .turn_order()
            .iter()
            .copied()
            .filter(|&p| !self.has_lost(p))
            .collect();
        self.play.lands.clear();
        self.play.previous_casts.clear();
        for (p, _) in &self.play.cast {
            *self.play.previous_casts.entry(*p).or_default() += 1;
        }
        self.play.track_previous_casts =
            !self.play.previous_casts.is_empty() && self.uses_turn_fact("turn.lastMaxSpells");
        self.end_chronicle_turn();
        self.play.attack_history.clear();
        self.play.assailants.clear();
        self.play.block_pairs.clear();
        self.play.combat_power.clear();
        self.play.attacking_players.clear();
        self.play.crimes.clear();
        self.play.dilemmas.clear();
        self.play.ability_resolutions.clear();
        self.play.first_combat_finished = false;
        self.play.targeted_by.clear();
        self.play
            .chosen_modes
            .retain(|(object, _, _), turn| !*turn && self.zones.object(*object).is_some());
        self.play.cast.clear();
        self.play.read_ahead.clear();
        self.play.grave_count = 0;
        self.play.prowl.clear();
        self.play.freerunning.clear();
        self.play.discarded.clear();
        self.play.died.clear();
        self.play.sacrificed.clear();
        self.play.entered_last = std::mem::take(&mut self.play.entered);
        if !self.play.entered_last.is_empty()
            && !(self.uses_turn_fact("PERMANENTS_ENTERED_THIS_TURN")
                && self.uses_turn_fact("LAST_TURN"))
        {
            self.play.entered_last.clear();
        }
        self.play.used_turn.clear();
        self.play.kind_uses.clear();
        self.play.attacked.clear();
        self.play.combat_declarations.clear();
        self.record_untapped_start();
        self.play.loyalty.clear();
        self.play.loyalty_again.clear();
        // CR 302.6, 500.1. Advance the shared turn clock once before
        // recording each member's control cutoff and expiring effects.
        self.execute_one(GameEvent::TurnBegins { player: active })?;
        let team: Vec<_> = crate::format::paired::members(&self.game, active).collect();
        // CR 805.8, 724.1. The members take one turn, so one effect controls them all.
        self.play.control.begin_team_turn(&team);
        for active in team {
            self.fire_hooks(crate::effects::TurnEvent::TurnBegins {
                player: active,
                turn: self.game.turn().turn_number(),
            })?;
            self.return_exiled_unprompted()?;
            self.play
                .turns
                .insert(active, self.game.turn().turn_number());
        }
        // CR 800.4m. What lasts until the next turn of a member who left ends as the team's begins.
        let seats = self.game.turn_order().to_vec();
        for player in seats {
            if self.has_lost(player) && crate::format::paired::allied(&self.game, active, player) {
                self.fire_hooks(crate::effects::TurnEvent::TurnBegins {
                    player,
                    turn: self.game.turn().turn_number(),
                })?;
                self.return_exiled_unprompted()?;
            }
        }
        Ok(())
    }

    fn begin_phase(&mut self, phase: Phase) -> Result<(), Interrupt> {
        if self.game_over.is_some() {
            return Ok(());
        }
        self.end_upkeep_reveals(None);
        if self.events.phase() == Some(Phase::Combat) {
            self.end_combat_choices();
        }
        // CR 506.8c–e. Unqualified "before" refers to the first
        // combat, even if another combat immediately follows.
        if self.events.phase() == Some(Phase::Combat)
            && !self.play.first_combat_finished
            && (self.uses_turn_fact("castOnly")
                || self.uses_turn_fact("turn.firstCombat")
                || self.uses_text(&["\"timing\":\"BEFORE_", "\"timing\":\"OPPONENT_BEFORE_"]))
        {
            self.play.first_combat_finished = true;
        }
        if let Some(active) = self.game.turn().active_player() {
            let team: Vec<_> = crate::format::paired::members(&self.game, active).collect();
            self.play.control.begin_phase(&team, phase == Phase::Combat);
        }
        if phase == Phase::Combat {
            self.play.chronicle.old_blocks = self.play.block_pairs.len();
        }
        self.execute_one(GameEvent::PhaseBegins { phase })?;
        self.refresh_turn_windows()?;
        self.scheme_phase(phase)?;
        self.carnival_phase(phase)
    }

    fn begin_step(&mut self, step: Step) -> Result<(), Interrupt> {
        if self.game_over.is_some() {
            return Ok(());
        }
        self.play.combat.attacked_this_step.clear();
        self.count_step(step);
        if step == Step::DeclareBlockers && self.uses_turn_fact("COMBAT_AFTER_BLOCKERS") {
            self.play.combat.blockers_step_begun = true;
        }
        self.end_upkeep_reveals(Some(step));
        self.execute_one(GameEvent::StepBegins { step })?;
        self.refresh_turn_windows()?;
        self.carnival_step(step);
        Ok(())
    }

    fn expire_effects(&mut self, at: ExpiryPoint) -> Result<(), Interrupt> {
        self.expire(at)
    }

    fn empty_mana_pools(&mut self) -> Result<(), Interrupt> {
        if self.play.pools.is_empty() {
            return Ok(());
        }
        let rules = self.live_rules()?;
        // CR 106.4, 500.5, 514.2. A delayed loss applies only to the
        // units it granted. Strip expired riders even if a static rule
        // independently keeps a unit through the boundary.
        let combat = self.events.phase() == Some(Phase::Combat)
            && self.events.step() != Some(Step::EndOfCombat);
        let turn = self.events.step() != Some(Step::Cleanup);
        let mut lost = BTreeMap::new();
        self.play.pools.retain(|&p, pool| {
            for mut unit in pool.empty() {
                let mut retained = false;
                unit.riders.retain(|r| {
                    let active = match r.id.as_str() {
                        "keep_until_end_of_combat" => combat,
                        "keep_until_end_of_turn" => turn,
                        _ => return true,
                    };
                    retained |= active;
                    active
                });
                if retained || Self::keep_mana(&rules, p, Some(unit.mana_type)) {
                    pool.add(unit);
                } else if let Some(mana) = cost_laws::lost_becomes(&rules, p) {
                    // CR 106.4. It isn't lost, so it stays with what else is said about it.
                    unit.mana_type = mana;
                    pool.add(unit);
                } else {
                    let n: &mut i64 = lost.entry(p).or_default();
                    *n = n.saturating_add(1);
                }
            }
            // Preserve the canonical empty-pool entries of the existing
            // combat and unrestricted retention paths.
            combat || !pool.is_empty() || Self::keep_mana(&rules, p, None)
        });
        self.refresh_unspent()?;
        self.lose_life_for_mana(&rules, lost)
    }

    fn apply_phasing(&mut self, active: PlayerId) -> Result<(), Interrupt> {
        self.phasing_step(active)
    }

    fn check_day_night(&mut self, previous_active: Option<PlayerId>) -> Result<(), Interrupt> {
        self.check_day_night_asking(previous_active, &mut ChoiceContext::auto_default())
    }

    fn check_day_night_asking(
        &mut self,
        previous_active: Option<PlayerId>,
        choices: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt> {
        if let Some(player) = previous_active {
            // CR 502.2a. One count per member of the previous active team, also of a member
            // who has lost since. A player without an entry cast nothing.
            let counts: Vec<_> = self
                .play
                .previous_casts
                .iter()
                .filter(|&(&p, _)| crate::format::paired::allied(&self.game, player, p))
                .map(|(_, &n)| n)
                .collect();
            crate::designations::apply_untap_day_night_check(self, &counts);
            self.apply_daybound(choices)?;
        }
        self.check_action()
    }

    /// CR 701.43a. Exertions end at the next actual untap step of the exerting player.
    fn untap_options(&self, active: PlayerId) -> UntapOptions {
        if self.game_over.is_some() {
            return UntapOptions::default();
        }
        let rules = self.live_rules().ok();
        let (choosable, forced) = self
            .permanents
            .ids()
            .into_iter()
            .filter(|&id| {
                self.permanents.get(id).is_some_and(|p| {
                    let Some(controller) = self.live_controller(id) else {
                        return false;
                    };
                    let allowed = if controller == active {
                        p.designation("skipUntap").is_none()
                            && rules
                                .as_ref()
                                .is_none_or(|rules| self.can_untap_in_step(rules, id))
                    } else {
                        rules.as_ref().is_some_and(|rules| {
                            self.untaps_on_other_step(rules, active, controller, id)
                        })
                    };
                    allowed
                        && p.status().tapped
                        && !p.status().phased_out
                        && p.designation(&format!("skipUntap:{}", active.get()))
                            .is_none()
                        && p.designation(&format!("exertedBy:{}", active.get()))
                            .is_none()
                })
            })
            .partition(|&id| {
                self.live_controller(id) == Some(active)
                    && rules
                        .as_ref()
                        .is_some_and(|rules| self.may_skip_untap(rules, id))
            });
        UntapOptions { forced, choosable }
    }

    fn untap(
        &mut self,
        active: PlayerId,
        permanents: &[ObjectId],
        choices: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt> {
        let permanents = self.limit_untaps(active, permanents, choices)?;
        let back = self.untap_returns(active);
        self.return_exiled(choices)?;
        self.clear_untap_restrictions(active)?;
        // CR 614.6. "Would untap during your untap step": what happens instead comes first.
        let mut permanents = permanents;
        let untapped = fineprint_dsl::ability::EventKind::Untapped;
        if self.replaces(untapped, |_| true) {
            let mut left = Vec::new();
            for id in permanents {
                if self.live_controller(id) != Some(active)
                    || !self.action_instead(choices, untapped, Some(id), active)?
                {
                    left.push(id);
                }
            }
            permanents = left;
        }
        let rules = self.live_rules()?;
        let events = permanents
            .iter()
            .filter(|id| !back.contains(id))
            .flat_map(|&object| {
                let instead = self.counters_instead_of_untap(&rules, active, object);
                if instead.is_empty() {
                    return vec![GameEvent::Untap { object }];
                }
                instead
            })
            .chain(back.iter().map(|&object| GameEvent::ZoneChange {
                object,
                request: MoveRequest::new(ZoneKind::Hand),
                cause: ZoneChangeCause::Other,
            }))
            .collect::<Vec<_>>();
        if events.is_empty() {
            return Ok(());
        }
        // CR 502.3, 122.1d. Replacements apply to this untapping as to any other.
        crate::effects::EffectHost::emit(self, choices, EventBatch::from_events(events)).map(|_| ())
    }

    fn skip_untap_step(&self, active: PlayerId) -> Result<bool, Interrupt> {
        self.skips_step(active, "UNTAP")
    }

    fn skip_upkeep_step(&self, active: PlayerId) -> Result<bool, Interrupt> {
        self.skips_step(active, "UPKEEP")
    }

    fn skip_draw_step(&self, active: PlayerId) -> Result<bool, Interrupt> {
        self.skips_step(active, "DRAW")
    }

    fn skip_step_by_choice(
        &mut self,
        active: PlayerId,
        step: Step,
        choices: &mut ChoiceContext<'_>,
    ) -> Result<bool, Interrupt> {
        let step = match step {
            Step::Draw => "DRAW",
            Step::Upkeep => "UPKEEP",
            _ => return Ok(false),
        };
        self.skips_by_choice(active, Some(step), choices)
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
        choices: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt> {
        if self.game_over.is_some() || self.has_lost(player) {
            return Ok(());
        }
        for _ in 0..self.whole_draw(player, 1) {
            crate::effects::EffectHost::emit(
                self,
                choices,
                EventBatch::from_events(vec![GameEvent::Draw { player }]),
            )?;
        }
        self.draw_along(player, choices)
    }

    fn hand(&self, player: PlayerId) -> Vec<ObjectId> {
        self.zones.contents(ZoneId::Hand(player))
    }

    /// The evaluated hand size limit, or no limit after the game ends.
    fn max_hand_size(&self, player: PlayerId) -> Option<u64> {
        if self.game_over.is_some() {
            return None;
        }
        // CR 402.2, 514.1. A turn that an effect ended comes here without another refresh.
        let live = self.live_rules().ok();
        live.as_ref()
            .unwrap_or(&self.play.rules)
            .hand_limit_from(player, 7 + i64::from(self.persona_modifiers(player).0))
            .and_then(|n| u64::try_from(n).ok())
    }

    fn discard_cards(
        &mut self,
        _player: PlayerId,
        cards: &[ObjectId],
        choices: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt> {
        if cards.is_empty() {
            return Ok(());
        }
        let events = cards
            .iter()
            .map(|&object| GameEvent::ZoneChange {
                object,
                request: MoveRequest::new(ZoneKind::Graveyard),
                cause: ZoneChangeCause::Discard,
            })
            .collect();
        // CR 514.1, 614.6, 702.35a. Replacements apply to this discard as to any other.
        crate::effects::EffectHost::emit(self, choices, EventBatch::from_events(events)).map(|_| ())
    }

    /// Clears damage and expires effects that end in cleanup.
    fn end_of_turn_cleanup(&mut self) -> Result<(), Interrupt> {
        // CR 702.171b. Saddled expires even if the permanent phased out.
        for id in self.permanents.ids() {
            self.permanents
                .clear_designation(id, "saddled")
                .map_err(|e| failure(format!("saddle cleanup: {e:?}")))?;
            for marker in ["exileIfDies", "exileIfCreatureDies"] {
                self.permanents
                    .clear_designation(id, marker)
                    .map_err(|e| failure(format!("departure replacement cleanup: {e:?}")))?;
            }
        }
        let kept = self.damage_kept();
        self.events.markers_mut().clear_damage_except(&kept);
        let turn_of = self.game.turn().active_player();
        let active = self
            .game
            .turn_order()
            .iter()
            .copied()
            // CR 800.4j, 805.4. The turn of a player who left during it is still that player's,
            // and the team's.
            .filter(|&p| turn_of.is_some_and(|t| crate::format::paired::allied(&self.game, t, p)))
            .collect();
        self.fire_hooks(crate::effects::TurnEvent::PlayerCleanup {
            active,
            turn: self.game.turn().turn_number(),
        })?;
        self.end_brief_emblems()?;
        self.return_exiled_unprompted()
    }

    fn sagas_with_chapter_abilities(&self, player: PlayerId) -> Vec<ObjectId> {
        self.sagas(player)
    }

    fn add_lore_counters(
        &mut self,
        sagas: &[ObjectId],
        choices: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt> {
        use crate::effects::EffectHost;
        // CR 715.3c. Unlike the entry counter, this applies with read ahead too.
        if !sagas.iter().all(|&id| self.is_saga(id)) {
            return Err(misplaced("lore counters on non-Saga"));
        }
        let events: Vec<_> = sagas.iter().copied().map(sagas::lore).collect();
        if !events.is_empty() {
            self.emit(choices, EventBatch::from_events(events))?;
        }
        Ok(())
    }

    fn first_strike_damage_step(&self) -> bool {
        self.needs_first_strike()
    }

    fn combat_step_actions(
        &mut self,
        step: Step,
        choices: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt> {
        if self.game_over.is_some() {
            return Ok(());
        }
        let active = self
            .game
            .turn()
            .active_player()
            .ok_or_else(|| failure("missing active player".into()))?;
        self.return_exiled(choices)?;
        self.combat_step(step, active, choices)
    }

    fn attackers_declared(&self) -> bool {
        self.has_attackers()
    }

    fn perform_follow_up(
        &mut self,
        follow_up: FollowUpId,
        choices: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt> {
        // CR 614.10b. Exactly once on the first boundary that actually occurs.
        if choices.plan.is_none() {
            return Err(misplaced("turn-skip follow-up outside a scheduled turn"));
        }
        let (ctx, effect) = choices.edit_turn(|plan, _| {
            plan.take_follow_up(follow_up)
                .ok_or_else(|| failure("unbound skip follow-up".into()))
        })?;
        for instruction in &effect {
            self.instruction(choices, &ctx, instruction)?;
        }
        Ok(())
    }
}

/// One run of the match procedure (REQ-API-001): the game start when it has not happened,
/// otherwise one whole turn; nothing once the game is over.
///
/// # Errors
/// `Interrupt::Pending` when a player must decide, or any error of the game start or the turn.
pub(super) fn advance(w: &mut World, choices: &mut ChoiceContext<'_>) -> Result<(), Interrupt> {
    // The newest command temporarily interrupts the previous decision.
    // Resume the unfinished action after its edits have settled.
    w.play.open.edits = std::mem::take(&mut w.play.interventions);
    while let Some(edit) = w.play.open.edits.last().cloned() {
        w.intervene(&edit, choices)?;
        if w.game_over.is_some() {
            return Ok(());
        }
        choices.resume_interrupted(edit.answers, &edit.given);
        w.play.open.edits.pop();
    }
    if w.game_over.is_some() {
        return Ok(());
    }
    let Some(scheduler) = w.scheduler.take() else {
        let options = w.start.clone();
        let mut cursor = w.play.opening.take();
        let result = crate::turn::start::run_from_cursor(w, &options, choices, &mut cursor);
        if result.is_err() {
            w.play.opening = cursor;
        }
        let report = result?;
        w.scheduler = Some(TurnScheduler::new(report.starting_player));
        return Ok(());
    };
    // REQ-NFR-006, CR 614.10. A question asked between two turns belongs to no turn. The next run
    // selects the turn again, so the recorded world has the turns and skips as they were before.
    let before = w.play.suspended.is_none().then(|| scheduler.clone());
    let result = take_turn(w, scheduler, choices);
    if result.is_err() && w.scheduler.is_none() {
        w.scheduler = before;
    }
    result
}

/// The rest of the current turn if it was suspended, otherwise the next one. Puts the scheduler
/// back once a turn began or none is left.
fn take_turn(
    w: &mut World,
    mut scheduler: TurnScheduler,
    choices: &mut ChoiceContext<'_>,
) -> Result<(), Interrupt> {
    scheduler.set_teams(crate::format::paired::teams(&w.game));
    let registry = TurnBasedRegistry::standard();
    if let Some(choice) = w.play.suspended.take() {
        let mut turn_state = std::mem::take(&mut w.turn_state);
        let result = crate::turn::control::resume_turn(
            w,
            &mut turn_state,
            &registry,
            &mut scheduler,
            choice,
            choices,
        );
        w.turn_state = turn_state;
        w.scheduler = Some(scheduler);
        return result.map(|_| ());
    }
    let order: Vec<_> = w
        .game
        .turn_order()
        .iter()
        .copied()
        .filter(|&p| crate::format::paired::primary(&w.game, p) == p)
        .collect();
    let mut dropped = vec![];
    let planned = {
        let view: &World = w;
        scheduler.next_turn_recording_departures(
            &order,
            &|p| !view.has_left_game(p),
            false,
            choices,
            &mut dropped,
            &|p| view.skips_extra_turns(p),
        )?
    };
    for player in dropped {
        w.fire_hooks(crate::effects::TurnEvent::TurnBegins {
            player,
            turn: w.game.turn().turn_number().saturating_add(1),
        })?;
        w.return_exiled(choices)?;
    }
    let Some(planned) = planned else {
        w.scheduler = Some(scheduler);
        w.check_game_over();
        return Ok(());
    };
    if w.skips_by_choice(planned.player, None, choices)? {
        // CR 614.10. The turn never begins; the next run selects the turn after it.
        scheduler.forgo_turn();
        w.scheduler = Some(scheduler);
        return Ok(());
    }
    w.note_extra_turn(&planned);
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

impl World {
    /// Whether this recorded world of a run from `base` is all that the rest of the run depends on:
    /// no subgame, sampled fork or sandbox edit, and nobody left the game during the run.
    pub(super) fn tells_all_since(&self, base: &World) -> bool {
        let simple = |p: &Play| {
            p.viewers.is_none()
                && p.given.is_empty()
                && p.interventions.is_empty()
                && p.checkpoints.is_empty()
                && p.nested_departures.is_empty()
        };
        !crate::format::subgames::enabled(&self.format)
            && simple(&self.play)
            && simple(&base.play)
            && self.play.departed == base.play.departed
    }
}

/// The procedure type of a session's `ChoiceSession`.
pub(super) type Procedure =
    Box<dyn Fn(&mut World, &mut ChoiceContext<'_>) -> Result<(), Interrupt> + Send + Sync>;

/// Reads the tap.
pub(super) fn read_tap(tap: &Tap) -> Option<World> {
    tap.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

/// Who decides at the question for `chooser` whose world the tap holds (CR 724.5).
pub(super) fn decided(tap: &Tap, chooser: PlayerId) -> crate::choice::Decided {
    let world = tap.lock().unwrap_or_else(PoisonError::into_inner);
    let control = world.as_ref().map(|w| &w.play.control);
    let decider = control.map_or(chooser, |control| control.controller_of(chooser));
    crate::choice::Decided { chooser, decider }
}

/// Empties the tap.
pub(super) fn take_tap(tap: &Tap) -> Option<World> {
    tap.lock().unwrap_or_else(PoisonError::into_inner).take()
}

/// Writes the tap.
pub(super) fn write_tap(tap: &Tap, world: Option<World>) {
    *tap.lock().unwrap_or_else(PoisonError::into_inner) = world;
}

/// CR 733.2a. Initialize each top-level run, including replays and simulations.
/// Nested decisions retain their own restrictions on shortcut proposals.
pub(super) fn initialize_match_choices(w: &World, choices: &mut ChoiceContext<'_>) {
    choices.supports_shortcuts = true;
    if w.game.player_count() > 2 {
        choices.departures.order = w.game.turn_order().to_vec();
        choices.departures.losses = w.play.nested_departures.clone();
        choices
            .departures
            .losses
            .extend(w.play.departed.iter().map(|&p| (0, p)));
    }
}

/// The match procedure: [`advance`], recording the live world in `tap` when it suspends.
pub(super) fn procedure(tap: Tap) -> Procedure {
    Box::new(move |w: &mut World, choices: &mut ChoiceContext<'_>| {
        initialize_match_choices(w, choices);
        // CR 730.2. A checkpoint is local to this execution, never shared
        // with a replay, a rejected submission or a fork of the session.
        w.play.child_checkpoint =
            crate::format::subgames::enabled(&w.format).then(|| Arc::new(Mutex::new(None)));
        w.play.unfinished = Some(Default::default());
        w.play.decision = None;
        w.play.last_decision = None;
        w.play.open = Default::default();
        w.play.decided = Vec::new();
        let left = w.play.nested_departures.clone();
        let given = std::mem::take(&mut w.play.given);
        let sampled = w.play.viewers.is_some();
        if sampled {
            choices.watch(given);
        }
        let result = advance(w, choices);
        let checkpoint = w.play.child_checkpoint.take();
        let now = choices.next_request_id().get();
        w.apply_nested_losses(now)?;
        let edits = std::mem::take(&mut w.play.open.edits);
        if matches!(result, Err(Interrupt::Pending(_))) {
            let mut pending = checkpoint
                .as_ref()
                .and_then(read_tap)
                .unwrap_or_else(|| w.clone());
            // REQ-NFR-006. A departure at the decision itself is in the world already.
            // The world is the one before the resolution that asks.
            if let Some((controlled, controller)) = choices.resolution_control {
                pending
                    .play
                    .control
                    .control_resolution(controlled, controller);
            }
            let last = w.play.last_decision;
            let from = last.unwrap_or(0);
            pending.play.open = play::OpenAction {
                answers: choices.answers_since(from).to_vec(),
                departures: left
                    .into_iter()
                    .filter(|&(at, _)| at <= now && last.is_none_or(|last| at > last))
                    .map(|(at, p)| (at - from, p))
                    .collect(),
                edits,
            };
            if sampled {
                pending.play.decided = choices.decided_since(from).to_vec();
                // A run that begins at this question gets the answers that are still to come.
                pending.play.given = choices.given_left().to_vec();
            }
            write_tap(&tap, Some(pending));
        }
        result
    })
}

#[cfg(test)]
#[path = "host_tests.rs"]
mod host_tests;
#[cfg(test)]
mod lead_tests;

#[cfg(test)]
mod symbols_tests;

#[cfg(test)]
mod event_clauses_tests;

#[cfg(test)]
mod interaction_tests;

#[cfg(test)]
mod state_tests;

#[cfg(test)]
mod token_entry_tests;

#[cfg(test)]
mod token_entry_replacement_tests;

#[cfg(test)]
mod transformed_tests;

#[cfg(test)]
mod back_face_entry_tests;
#[cfg(test)]
mod feat_11_tests;
#[cfg(test)]
mod feat_12_tests;
#[cfg(test)]
mod feat_13_tests;
#[cfg(test)]
mod feat_14_tests;
#[cfg(test)]
mod feat_15_tests;
#[cfg(test)]
mod feat_1_tests;
#[cfg(test)]
mod feat_21_tests;
#[cfg(test)]
mod feat_22_tests;
#[cfg(test)]
mod feat_23_tests;
#[cfg(test)]
mod feat_24_tests;
#[cfg(test)]
mod feat_25_tests;
#[cfg(test)]
mod feat_26_tests;
#[cfg(test)]
mod feat_27_tests;
#[cfg(test)]
mod feat_2_tests;
#[cfg(test)]
mod feat_31_tests;
#[cfg(test)]
mod feat_32_tests;
#[cfg(test)]
mod feat_33_tests;
#[cfg(test)]
mod feat_34_tests;
#[cfg(test)]
mod feat_35_tests;
#[cfg(test)]
mod feat_36_tests;
#[cfg(test)]
mod feat_37_tests;
#[cfg(test)]
mod feat_38_tests;
#[cfg(test)]
mod feat_3_tests;
#[cfg(test)]
mod feat_41_tests;
#[cfg(test)]
mod feat_42_tests;
#[cfg(test)]
mod feat_43_tests;
#[cfg(test)]
mod feat_44_tests;
#[cfg(test)]
mod feat_45_tests;
#[cfg(test)]
mod feat_46_tests;
#[cfg(test)]
mod feat_47_tests;
#[cfg(test)]
mod feat_48_tests;
#[cfg(test)]
mod feat_4_tests;
#[cfg(test)]
mod feat_51_tests;
#[cfg(test)]
mod feat_52_tests;
#[cfg(test)]
mod feat_53_tests;
#[cfg(test)]
mod feat_54_tests;
#[cfg(test)]
mod feat_55_tests;
#[cfg(test)]
mod feat_56_tests;
#[cfg(test)]
mod feat_57_tests;
#[cfg(test)]
mod feat_58_tests;
#[cfg(test)]
mod feat_5_tests;
#[cfg(test)]
mod feat_61_tests;
#[cfg(test)]
mod feat_62_tests;
#[cfg(test)]
mod feat_63_tests;
#[cfg(test)]
mod feat_64_tests;
#[cfg(test)]
mod feat_65_tests;
#[cfg(test)]
mod feat_66_tests;
#[cfg(test)]
mod feat_67_tests;
#[cfg(test)]
mod feat_68_tests;
#[cfg(test)]
mod feat_6_tests;
#[cfg(test)]
mod feat_71_tests;
#[cfg(test)]
mod feat_72_tests;
#[cfg(test)]
mod feat_73_tests;
#[cfg(test)]
mod feat_74_tests;
#[cfg(test)]
mod feat_75_tests;
#[cfg(test)]
mod feat_76_tests;
#[cfg(test)]
mod feat_77_tests;
#[cfg(test)]
mod feat_78_tests;
#[cfg(test)]
mod feat_7_tests;
#[cfg(test)]
mod feat_83_tests;
#[cfg(test)]
mod feat_84_tests;
#[cfg(test)]
mod feat_85_tests;
#[cfg(test)]
mod feat_86_tests;
#[cfg(test)]
mod feat_88_tests;
#[cfg(test)]
mod feat_89_tests;
#[cfg(test)]
mod feat_8_tests;
#[cfg(test)]
mod feat_90_tests;
#[cfg(test)]
mod feat_91_tests;
#[cfg(test)]
mod feat_9_tests;
#[cfg(test)]
mod shared_shapes_tests;

#[cfg(test)]
mod casting_leads_tests;
#[cfg(test)]
mod cost_default_tests;
#[cfg(test)]
mod cost_work_tests;
#[cfg(test)]
mod definition_tests;
#[cfg(test)]
mod growing_loops_tests;
#[cfg(test)]
mod injected_rules_tests;
#[cfg(test)]
mod inline_tokens_tests;
#[cfg(test)]
mod limited_uses_tests;
#[cfg(test)]
mod rules_turn_tests;
#[cfg(test)]
mod short_forms_tests;
#[cfg(test)]
mod splice_tests;
#[cfg(test)]
mod undefined_x_tests;
#[cfg(test)]
mod unrunnable_tests;
