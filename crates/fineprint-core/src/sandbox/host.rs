// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The reference sandbox host over the engine's public components (REQ-API-003).
//!
//! [`StateSandboxHost`] applies every [`SandboxCommand`] to real components
//! ([`SandboxComponents`]). Changes that only the event executor can make (counters and damage on
//! objects, face-down status, zone moves with their permanent, marker, memory and last-known
//! information bookkeeping, phase and step) go through [`EventContext`]; every other change uses
//! the component's own public setter. Each event batch the host runs is logged in the event log;
//! only a `MoveObject` with `bypass_triggers == false` adds its batch index to
//! [`StateSandboxHost::trigger_visible_batches`], the batches a trigger-detection settle may
//! read.
//!
//! The host holds no replacement-effect registry, so `bypass_replacements` has nothing to bypass
//! here; injected nodes are validated against the DSL schema and stored in order
//! ([`StateSandboxHost::injected`]) for registration by the match host.

use std::collections::BTreeMap;
use std::fmt;

use crate::format::{CardPolicy, PolicyAction};
use fineprint_base::ids::{CardId, IdGenerator, ObjectId, PlayerId};
use fineprint_dsl::ability::{ReplacementAbilityAST, StaticEffect, TriggeredAbilityAST};
use fineprint_dsl::card::{ColorBitmask, SupportStatus, TextTokenStream};
use serde::Deserialize;

use super::{
    PermanentMutation, PlayerMutation, SandboxApplied, SandboxCommand, SandboxError, SandboxHost,
};
use crate::events::{
    CounterTarget, DamageTarget, EventBatch, EventContext, EventState, ExecutedBatch, GameEvent,
    Outcome, Phase, Step, ZoneChangeCause,
};
use crate::knowledge::Knowledge;
use crate::layers::StampReason;
use crate::mana::{ManaPool, ManaUnit};
use crate::memory::{CharacteristicsProvider, LkiStore, MemoryTable};
use crate::objects::Characteristics;
use crate::permanent::{AttachTarget, Permanents};
use crate::state::GameState;
use crate::zones::{MoveRequest, Position, ZoneId, ZoneKind, Zones, ZonesConfig};

/// The engine components a [`StateSandboxHost`] edits (REQ-API-003). Every field is a cheap
/// structural-sharing clone, so a snapshot is cheap.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SandboxComponents {
    /// The game state (players, life, player counters and designations, turn, ids).
    pub game: GameState,
    /// The zones.
    pub zones: Zones,
    /// The object-id generator `zones` uses.
    pub ids: IdGenerator<ObjectId>,
    /// The battlefield permanents.
    pub permanents: Permanents,
    /// The per-object Memory table.
    pub memories: MemoryTable,
    /// The last-known-information store.
    pub lki: LkiStore,
    /// The events-owned state (object counters, damage, phase and step, log).
    pub events: EventState,
    /// Who knows what.
    pub knowledge: Knowledge,
    /// Each player's mana pool (no engine component holds one yet). Absent means empty.
    pub mana_pools: BTreeMap<PlayerId, ManaPool>,
    /// Lands each player played this turn (no engine component holds this yet). Absent means 0.
    pub lands_played: BTreeMap<PlayerId, u32>,
}

impl SandboxComponents {
    /// Components around `game`: empty zones for the game's players (default configuration), a
    /// fresh object-id generator, and empty permanents, memory, LKI, event state, knowledge,
    /// mana pools and land counts.
    #[must_use]
    pub fn new(game: GameState) -> SandboxComponents {
        let players: Vec<PlayerId> = game.players().map(|p| p.id()).collect();
        SandboxComponents {
            zones: Zones::new(&players, ZonesConfig::default()),
            game,
            ids: IdGenerator::new(),
            permanents: Permanents::new(),
            memories: MemoryTable::new(),
            lki: LkiStore::new(),
            events: EventState::new(),
            knowledge: Knowledge::new(),
            mana_pools: BTreeMap::new(),
            lands_played: BTreeMap::new(),
        }
    }
}

/// Which `Inject*` command stored an [`InjectedNode`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum InjectedKind {
    /// `InjectContinuousEffect` (a static-ability effect node).
    ContinuousEffect,
    /// `InjectReplacementEffect` (a replacement-ability node).
    ReplacementEffect,
    /// `InjectTrigger` (a triggered-ability node).
    Trigger,
}

/// One ad hoc DSL node injected through the sandbox, validated against the DSL schema.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InjectedNode {
    /// The command that injected it.
    pub kind: InjectedKind,
    /// The node as submitted.
    pub node: serde_json::Value,
    /// Its controller.
    pub controller: PlayerId,
    /// Its source object, if any.
    pub source: Option<ObjectId>,
}

/// The snapshot of a [`StateSandboxHost`]: its components and its sandbox bookkeeping (spawned
/// card definitions, injected nodes, trigger-visible log batches).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SandboxHostSnapshot {
    components: SandboxComponents,
    card_defs: BTreeMap<CardId, String>,
    warnings: BTreeMap<CardId, SupportStatus>,
    injected: Vec<InjectedNode>,
    trigger_visible: Vec<u64>,
}

impl SandboxHostSnapshot {
    /// The components in this snapshot.
    #[must_use]
    pub fn components(&self) -> &SandboxComponents {
        &self.components
    }
}

/// The settle hook of a [`StateSandboxHost`]: one SBA-and-trigger-placement run over the host.
pub type SandboxHook = Box<dyn FnMut(&mut StateSandboxHost) -> Result<(), SandboxError>>;

/// The reference [`SandboxHost`] over the engine's public components (REQ-API-003).
///
/// `SpawnCard` needs the definition id registered with [`StateSandboxHost::with_definition`];
/// the host records which definition each spawned card has
/// ([`StateSandboxHost::card_definition_of`]) and uses its characteristics for last known
/// information. It never branches on a definition id's value (R4). Every `apply` is
/// all-or-nothing on its own: a failing command leaves the host unchanged.
pub struct StateSandboxHost {
    state: SandboxHostSnapshot,
    definitions: BTreeMap<String, Characteristics>,
    policy: Option<(CardPolicy, BTreeMap<String, SupportStatus>)>,
    hook: Option<SandboxHook>,
    after_runs: u64,
}

impl fmt::Debug for StateSandboxHost {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StateSandboxHost")
            .field("state", &self.state)
            .field("definitions", &self.definitions.keys().collect::<Vec<_>>())
            .field("hook", &self.hook.is_some())
            .field("after_runs", &self.after_runs)
            .finish()
    }
}

/// Characteristics for an object whose definition the host does not know: everything empty.
pub(super) fn blank_characteristics() -> Characteristics {
    Characteristics {
        names: std::collections::BTreeSet::new(),
        mana_cost: None,
        color_indicator: None,
        colors: ColorBitmask::NONE,
        supertypes: std::collections::BTreeSet::new(),
        card_types: std::collections::BTreeSet::new(),
        subtypes: std::collections::BTreeSet::new(),
        rules_text: TextTokenStream::default(),
        abilities: Vec::new(),
        power: None,
        toughness: None,
        loyalty: None,
        defense: None,
        hand_modifier: None,
        life_modifier: None,
    }
}

/// The characteristics source for last-known-information capture during a host event batch: the
/// registered definition of the object's card, or blank characteristics. Built over a snapshot
/// of the zones taken before the batch.
struct HostProvider<'a> {
    zones: &'a Zones,
    card_defs: &'a BTreeMap<CardId, String>,
    definitions: &'a BTreeMap<String, Characteristics>,
}

impl CharacteristicsProvider for HostProvider<'_> {
    fn characteristics(&self, id: ObjectId) -> Option<Characteristics> {
        let record = self.zones.object(id)?;
        Some(
            self.card_defs
                .get(&record.card)
                .and_then(|def| self.definitions.get(def))
                .cloned()
                .unwrap_or_else(blank_characteristics),
        )
    }
}

/// A rejection with a message.
fn rejected(why: impl fmt::Display) -> SandboxError {
    SandboxError::Rejected(why.to_string())
}

/// Whether a zone of this kind has a controller.
fn controlled_zone(kind: ZoneKind) -> bool {
    matches!(kind, ZoneKind::Battlefield | ZoneKind::Stack)
}

impl StateSandboxHost {
    /// A host over `components`, with no registered definitions, no injected nodes and the
    /// default settle hook (which only counts calls, see [`StateSandboxHost::after_runs`]).
    #[must_use]
    pub fn new(components: SandboxComponents) -> StateSandboxHost {
        StateSandboxHost {
            state: SandboxHostSnapshot {
                components,
                card_defs: BTreeMap::new(),
                warnings: BTreeMap::new(),
                injected: Vec::new(),
                trigger_visible: Vec::new(),
            },
            definitions: BTreeMap::new(),
            policy: None,
            hook: None,
            after_runs: 0,
        }
    }

    /// Registers the definition `card_def_id` with its `characteristics`, so `SpawnCard` can
    /// create it. Registering an id again replaces it.
    #[must_use]
    pub fn with_definition(
        mut self,
        card_def_id: impl Into<String>,
        characteristics: Characteristics,
    ) -> StateSandboxHost {
        self.definitions.insert(card_def_id.into(), characteristics);
        self
    }

    /// Bind this sandbox to a snapshot of the engine's registered definitions and
    /// support policy. Unsupported and partial cards require explicit Warn policy;
    /// their warning badges follow the physical cards through zone changes and rewinds.
    #[must_use]
    pub fn with_card_policy(self, engine: &crate::api::RulesEngine, policy: CardPolicy) -> Self {
        self.with_cards(engine.cards.values(), policy)
    }

    pub(crate) fn with_cards<'a>(
        mut self,
        cards: impl IntoIterator<Item = &'a fineprint_dsl::card::CardDefinitionDSL>,
        policy: CardPolicy,
    ) -> Self {
        self.definitions.clear();
        let mut statuses = BTreeMap::new();
        for def in cards {
            let id = &def.card_def_id;
            if def.digital_only && !policy.allow_digital_only {
                continue;
            }
            let chars = fineprint_dsl::vocab::RulesVocabulary::bundled()
                .ok()
                .and_then(|v| {
                    crate::layouts::base_characteristics(
                        def,
                        &crate::layouts::LayoutQuery::new(ZoneKind::Hand),
                        v,
                    )
                    .ok()
                });
            let Some(chars) = chars.or_else(|| {
                (def.support_status == SupportStatus::Unsupported).then(blank_characteristics)
            }) else {
                continue;
            };
            self.definitions.insert(id.clone(), chars);
            statuses.insert(id.clone(), def.support_status);
        }
        self.policy = Some((policy, statuses));
        self
    }

    /// Forced warning badges for incomplete spawned cards, by physical card.
    #[must_use]
    pub fn support_warnings(&self) -> &BTreeMap<CardId, SupportStatus> {
        &self.state.warnings
    }

    fn spawn_warning(&self, id: &str) -> Result<Option<SupportStatus>, SandboxError> {
        let Some((policy, statuses)) = &self.policy else {
            return Ok(None);
        };
        let status = *statuses
            .get(id)
            .ok_or_else(|| rejected("unknown card support"))?;
        let action = match status {
            SupportStatus::Verified => return Ok(None),
            SupportStatus::AutoParsed if policy.min_support_status != SupportStatus::Verified => {
                return Ok(None);
            }
            SupportStatus::AutoParsed => PolicyAction::Reject,
            SupportStatus::Partial => policy.on_partial,
            SupportStatus::Unsupported => policy.on_unsupported,
        };
        if action == PolicyAction::Reject {
            return Err(rejected(format!("card policy rejects {status:?}")));
        }
        Ok(Some(status))
    }

    /// Replaces the settle hook that [`SandboxHost::run_sba_and_triggers`] runs after counting
    /// the call.
    #[must_use]
    pub fn with_hook(mut self, hook: SandboxHook) -> StateSandboxHost {
        self.hook = Some(hook);
        self
    }

    /// The components.
    #[must_use]
    pub fn components(&self) -> &SandboxComponents {
        &self.state.components
    }

    /// The definition id of a card created by `SpawnCard`.
    #[must_use]
    pub fn card_definition_of(&self, card: CardId) -> Option<&str> {
        self.state.card_defs.get(&card).map(String::as_str)
    }

    /// The injected DSL nodes, in injection order.
    #[must_use]
    pub fn injected(&self) -> &[InjectedNode] {
        &self.state.injected
    }

    /// The event-log batch indices a trigger-detection settle may read: the batches of
    /// `MoveObject` commands that did not bypass triggers, ascending.
    #[must_use]
    pub fn trigger_visible_batches(&self) -> &[u64] {
        &self.state.trigger_visible
    }

    /// How many times [`SandboxHost::run_sba_and_triggers`] was called. Instrumentation: not
    /// part of a snapshot, so a restore does not change it.
    #[must_use]
    pub fn after_runs(&self) -> u64 {
        self.after_runs
    }

    /// `player`'s mana pool (empty if none was set).
    #[must_use]
    pub fn mana_pool(&self, player: PlayerId) -> ManaPool {
        self.state
            .components
            .mana_pools
            .get(&player)
            .cloned()
            .unwrap_or_default()
    }

    /// The number of lands `player` played this turn.
    #[must_use]
    pub fn lands_played_this_turn(&self, player: PlayerId) -> u32 {
        self.state
            .components
            .lands_played
            .get(&player)
            .copied()
            .unwrap_or(0)
    }

    fn require_player(&self, player: PlayerId) -> Result<(), SandboxError> {
        if self.state.components.game.player(player).is_some() {
            Ok(())
        } else {
            Err(rejected(format!("unknown player {}", player.get())))
        }
    }

    fn turn(&self) -> u64 {
        self.state.components.game.turn().turn_number()
    }

    /// Runs one event batch through the event executor (all-or-nothing). If something occurred
    /// and `trigger_visible`, its log index is recorded as trigger-visible.
    fn run_events(
        &mut self,
        events: Vec<GameEvent>,
        trigger_visible: bool,
    ) -> Result<ExecutedBatch, SandboxError> {
        let SandboxHostSnapshot {
            components: c,
            card_defs,
            trigger_visible: visible,
            ..
        } = &mut self.state;
        let zones_before = c.zones.clone();
        let provider = HostProvider {
            zones: &zones_before,
            card_defs,
            definitions: &self.definitions,
        };
        let mut ctx = EventContext {
            game: &mut c.game,
            zones: &mut c.zones,
            ids: &mut c.ids,
            permanents: &mut c.permanents,
            memories: &mut c.memories,
            lki: &mut c.lki,
            events: &mut c.events,
            provider: &provider,
        };
        let batch = ctx
            .execute_batch(&EventBatch::from_events(events))
            .map_err(rejected)?;
        if trigger_visible && !batch.events.is_empty() {
            visible.push(batch.index);
        }
        Ok(batch)
    }

    fn apply_inner(&mut self, command: &SandboxCommand) -> Result<SandboxApplied, SandboxError> {
        match command {
            SandboxCommand::SpawnCard {
                card_def_id,
                zone,
                position,
                owner,
                controller,
                face_down,
            } => self
                .spawn_card(
                    card_def_id,
                    *zone,
                    *position,
                    *owner,
                    *controller,
                    *face_down,
                )
                .map(|id| SandboxApplied { spawned: Some(id) }),
            SandboxCommand::MoveObject {
                object,
                to,
                position,
                bypass_replacements: _,
                bypass_triggers,
            } => self
                .move_object(*object, *to, *position, *bypass_triggers)
                .map(|()| SandboxApplied::default()),
            SandboxCommand::MutatePlayer { player, mutations } => {
                self.require_player(*player)?;
                for m in mutations {
                    self.mutate_player(*player, m)?;
                }
                Ok(SandboxApplied::default())
            }
            SandboxCommand::MutatePermanent { object, mutations } => {
                if self.state.components.permanents.get(*object).is_none() {
                    return Err(rejected(format!("unknown permanent {}", object.get())));
                }
                for m in mutations {
                    if self.state.components.permanents.get(*object).is_none() {
                        return Err(rejected("permanent consumed by an earlier mutation"));
                    }
                    self.mutate_permanent(*object, m)?;
                }
                Ok(SandboxApplied::default())
            }
            SandboxCommand::JumpToPhaseStep {
                phase,
                step,
                clear_stack,
                clear_combat,
            } => self
                .jump(*phase, *step, *clear_stack, *clear_combat)
                .map(|()| SandboxApplied::default()),
            SandboxCommand::InjectContinuousEffect {
                node,
                controller,
                source,
            } => self
                .inject(InjectedKind::ContinuousEffect, node, *controller, *source)
                .map(|()| SandboxApplied::default()),
            SandboxCommand::InjectReplacementEffect {
                node,
                controller,
                source,
            } => self
                .inject(InjectedKind::ReplacementEffect, node, *controller, *source)
                .map(|()| SandboxApplied::default()),
            SandboxCommand::InjectTrigger {
                node,
                controller,
                source,
            } => self
                .inject(InjectedKind::Trigger, node, *controller, *source)
                .map(|()| SandboxApplied::default()),
            SandboxCommand::RewindToSnapshot { .. } => Err(rejected(
                "RewindToSnapshot is handled by the sandbox executor, not the host",
            )),
            SandboxCommand::SetLibraryOrder { player, order } => self
                .set_library_order(*player, order)
                .map(|()| SandboxApplied::default()),
            SandboxCommand::RevealTo { object, viewers } => self
                .reveal_to(*object, viewers)
                .map(|()| SandboxApplied::default()),
        }
    }

    fn spawn_card(
        &mut self,
        card_def_id: &str,
        zone: ZoneId,
        position: Position,
        owner: PlayerId,
        controller: PlayerId,
        face_down: bool,
    ) -> Result<ObjectId, SandboxError> {
        if !self.definitions.contains_key(card_def_id) {
            return Err(rejected(format!("unknown card definition {card_def_id:?}")));
        }
        let warning = self.spawn_warning(card_def_id)?;
        self.require_player(owner)?;
        self.require_player(controller)?;
        if zone.owner().is_some_and(|p| p != owner) {
            return Err(rejected("a per-player zone must be the owner's"));
        }
        let kind = zone.kind();
        let controlled = controlled_zone(kind);
        if !controlled && controller != owner {
            return Err(rejected(
                "a controller other than the owner needs the battlefield or the stack",
            ));
        }
        let turn = self.turn();
        let c = &mut self.state.components;
        let card = c.game.issue_card_id().map_err(rejected)?;
        let request = MoveRequest {
            to: kind,
            position,
            face_down,
            controller: controlled.then_some(controller),
        };
        let id = c
            .zones
            .create_object(&mut c.ids, card, owner, request)
            .map_err(rejected)?;
        match kind {
            ZoneKind::Battlefield => {
                c.permanents.enter(id, controller, turn).map_err(rejected)?;
                c.permanents
                    .set_face_down(id, face_down)
                    .map_err(rejected)?;
            }
            ZoneKind::Library => {
                c.knowledge
                    .on_library_changed(&c.zones, owner)
                    .map_err(rejected)?;
            }
            _ => {}
        }
        if let Some(status) = warning {
            self.state.warnings.insert(card, status);
        }
        self.state.card_defs.insert(card, card_def_id.to_owned());
        Ok(id)
    }

    fn move_object(
        &mut self,
        object: ObjectId,
        to: ZoneId,
        position: Position,
        bypass_triggers: bool,
    ) -> Result<(), SandboxError> {
        let before = *self
            .state
            .components
            .zones
            .object(object)
            .ok_or_else(|| rejected(format!("unknown object {}", object.get())))?;
        if to.owner().is_some_and(|p| p != before.owner) {
            return Err(rejected("a per-player zone must be the object owner's"));
        }
        let keep_controller = controlled_zone(before.zone.kind()) && controlled_zone(to.kind());
        let request = MoveRequest {
            to: to.kind(),
            position,
            face_down: before.zone == to && before.face_down,
            controller: keep_controller.then_some(before.controller),
        };
        let batch = self.run_events(
            vec![GameEvent::ZoneChange {
                object,
                request,
                cause: ZoneChangeCause::Other,
            }],
            !bypass_triggers,
        )?;
        let c = &mut self.state.components;
        for executed in &batch.events {
            if let Outcome::ZoneChange(moved) = &executed.outcome {
                c.knowledge
                    .on_move(&c.zones, &before, moved)
                    .map_err(rejected)?;
            }
        }
        Ok(())
    }

    fn mutate_player(
        &mut self,
        player: PlayerId,
        mutation: &PlayerMutation,
    ) -> Result<(), SandboxError> {
        let c = &mut self.state.components;
        let Some(mut p) = c.game.player_mut(player) else {
            return Err(rejected(format!("unknown player {}", player.get())));
        };
        match mutation {
            PlayerMutation::SetLife(life) => p.set_life(*life),
            PlayerMutation::SetCounter { kind, amount } => {
                check_counter(kind, *amount)?;
                p.set_counter(kind, *amount);
            }
            PlayerMutation::SetManaPool(units) => {
                let mut pool = ManaPool::new();
                for unit in units {
                    pool.add(ManaUnit::clone(unit));
                }
                c.mana_pools.insert(player, pool);
            }
            PlayerMutation::SetDesignation { key, value } => {
                check_key(key)?;
                p.set_designation(key, value.clone());
            }
            PlayerMutation::ClearDesignation { key } => {
                p.clear_designation(key);
            }
            PlayerMutation::SetLandsPlayedThisTurn(n) => {
                if *n == 0 {
                    c.lands_played.remove(&player);
                } else {
                    c.lands_played.insert(player, *n);
                }
            }
        }
        Ok(())
    }

    fn mutate_permanent(
        &mut self,
        id: ObjectId,
        mutation: &PermanentMutation,
    ) -> Result<(), SandboxError> {
        let turn = self.turn();
        match mutation {
            PermanentMutation::SetTapped(v) => {
                self.permanents_mut().set_tapped(id, *v).map_err(rejected)
            }
            PermanentMutation::SetFlipped(v) => {
                self.permanents_mut().set_flipped(id, *v).map_err(rejected)
            }
            PermanentMutation::SetPhasedOut(v) => self
                .permanents_mut()
                .set_phased_out(id, *v)
                .map_err(rejected),
            PermanentMutation::SetFaceDown(v) => {
                let event = if *v {
                    GameEvent::TurnFaceDown { object: id }
                } else {
                    GameEvent::TurnFaceUp { object: id }
                };
                self.run_events(vec![event], false).map(|_| ())
            }
            PermanentMutation::SetCounter { kind, amount } => {
                check_counter(kind, *amount)?;
                let held = self.state.components.events.markers().counter(id, kind);
                let target = CounterTarget::Object(id);
                let event = match amount.cmp(&held) {
                    std::cmp::Ordering::Equal => return Ok(()),
                    std::cmp::Ordering::Greater => GameEvent::AddCounters {
                        target,
                        kind: kind.clone(),
                        amount: amount - held,
                    },
                    std::cmp::Ordering::Less => GameEvent::RemoveCounters {
                        target,
                        kind: kind.clone(),
                        amount: held - amount,
                    },
                };
                self.run_events(vec![event], false).map(|_| ())
            }
            PermanentMutation::SetDamage(amount) => self.set_damage(id, *amount),
            PermanentMutation::SetDesignation { key, value } => {
                check_key(key)?;
                self.permanents_mut()
                    .set_designation(id, key, value.clone())
                    .map_err(rejected)
            }
            PermanentMutation::ClearDesignation { key } => self
                .permanents_mut()
                .clear_designation(id, key)
                .map(|_| ())
                .map_err(rejected),
            PermanentMutation::Attach(target) => {
                if let AttachTarget::Player(p) = target {
                    self.require_player(*p)?;
                }
                if self.state.components.permanents.attached_to(id) == Some(*target) {
                    return Ok(());
                }
                self.permanents_mut()
                    .attach(id, *target)
                    .map_err(rejected)?;
                // CR 613.7e: as for an attach event.
                self.state
                    .components
                    .game
                    .stamp_object(id, StampReason::Attached)
                    .map(|_| ())
                    .map_err(rejected)
            }
            PermanentMutation::Detach => self
                .permanents_mut()
                .detach(id)
                .map(|_| ())
                .map_err(rejected),
            PermanentMutation::SetController(player) => {
                self.require_player(*player)?;
                let c = &mut self.state.components;
                c.zones.set_controller(id, *player).map_err(rejected)?;
                c.permanents
                    .set_controller(id, *player, turn)
                    .map_err(rejected)
            }
            PermanentMutation::SetTransformed(back) => {
                self.permanents_mut()
                    .get_mut(id)
                    .map_err(rejected)?
                    .transformed = *back;
                Ok(())
            }
            PermanentMutation::Meld { partner } => self.combine(id, *partner, true, true),
            PermanentMutation::Merge { onto, under } => self.combine(*onto, id, *under, false),
            PermanentMutation::SetMemoryChoice { key, value } => {
                check_key(key)?;
                self.state
                    .components
                    .memories
                    .get_mut_or_default(id)
                    .set_choice(key, value.clone());
                Ok(())
            }
        }
    }

    fn permanents_mut(&mut self) -> &mut Permanents {
        &mut self.state.components.permanents
    }

    /// Sets the damage marked on `id`. More damage is marked with one non-combat, sourceless
    /// damage event. A decrease edits only the target marker.
    /// Keep the same batch log for sandbox replay. A raw edit also permits a mark on
    /// a noncreature, even though ordinary damage events only mark creatures.
    fn set_damage(&mut self, id: ObjectId, amount: i64) -> Result<(), SandboxError> {
        if amount < 0 {
            return Err(rejected("damage must not be negative"));
        }
        let held = self.state.components.events.markers().damage(id);
        let mark = |target: ObjectId, amount: i64| GameEvent::Damage {
            source: None,
            source_controller: None,
            target: DamageTarget::Object(target),
            amount,
            combat: false,
        };
        if amount == held {
            return Ok(());
        }
        if amount > held {
            self.run_events(vec![mark(id, amount - held)], false)?;
            self.state
                .components
                .events
                .markers_mut()
                .set_damage(id, amount);
            return Ok(());
        }
        let markers = self.state.components.events.markers_mut();
        if amount == 0 {
            markers.heal(id);
        } else {
            markers.set_damage(id, amount);
        }
        Ok(())
    }

    fn jump(
        &mut self,
        phase: Phase,
        step: Option<Step>,
        clear_stack: bool,
        clear_combat: bool,
    ) -> Result<(), SandboxError> {
        if step.is_some_and(|s| s.phase() != phase) {
            return Err(rejected("the step does not belong to the phase"));
        }
        let mut events = vec![GameEvent::PhaseBegins { phase }];
        if let Some(step) = step {
            events.push(GameEvent::StepBegins { step });
        }
        self.run_events(events, false)?;
        let c = &mut self.state.components;
        if clear_stack {
            for id in c.zones.contents(ZoneId::Stack) {
                c.zones.cease_to_exist(id).map_err(rejected)?;
            }
        }
        if clear_combat {
            c.permanents.clear_all_combat();
        }
        Ok(())
    }

    fn combine(
        &mut self,
        host: ObjectId,
        part: ObjectId,
        under: bool,
        meld: bool,
    ) -> Result<(), SandboxError> {
        let c = &mut self.state.components;
        let cards = |id| {
            let p = c
                .permanents
                .get(id)
                .ok_or_else(|| rejected("missing component permanent"))?;
            let obj = c
                .zones
                .object(id)
                .ok_or_else(|| rejected("missing component card"))?;
            if p.melded || (meld && !p.components.is_empty()) {
                return Err(rejected("invalid composite"));
            }
            let ids = if p.components.is_empty() {
                vec![obj.card]
            } else {
                p.components.clone()
            };
            let mut hidden = p.hidden_parts.clone();
            if p.components.is_empty() && p.status().face_down {
                hidden.insert(obj.card);
            }
            Ok((obj.owner, ids, hidden))
        };
        let (owner, mut first, mut hidden) = cards(host)?;
        let (other, mut second, extra) = cards(part)?;
        hidden.extend(extra);
        if host == part || owner != other {
            return Err(rejected("components must be distinct and share an owner"));
        }
        if !under {
            std::mem::swap(&mut first, &mut second)
        }
        first.extend(second);
        c.permanents.leave(part).map_err(rejected)?;
        c.zones.fold_component(part).map_err(rejected)?;
        let p = c.permanents.get_mut(host).map_err(rejected)?;
        p.melded = meld;
        p.components = first;
        p.hidden_parts = hidden;
        p.sync_top_face();
        Ok(())
    }

    fn inject(
        &mut self,
        kind: InjectedKind,
        node: &serde_json::Value,
        controller: PlayerId,
        source: Option<ObjectId>,
    ) -> Result<(), SandboxError> {
        self.require_player(controller)?;
        if let Some(s) = source
            && self.state.components.zones.object(s).is_none()
        {
            return Err(rejected(format!("unknown source object {}", s.get())));
        }
        // Untrusted JSON (R12): the DSL's strict deserializers reject, never panic.
        let parsed = match kind {
            InjectedKind::ContinuousEffect => StaticEffect::deserialize(node).map(|_| ()),
            InjectedKind::ReplacementEffect => ReplacementAbilityAST::deserialize(node).map(|_| ()),
            InjectedKind::Trigger => TriggeredAbilityAST::deserialize(node).map(|_| ()),
        };
        parsed.map_err(|e| rejected(format!("malformed DSL node: {e}")))?;
        self.state.injected.push(InjectedNode {
            kind,
            node: node.clone(),
            controller,
            source,
        });
        Ok(())
    }

    fn set_library_order(
        &mut self,
        player: PlayerId,
        order: &[ObjectId],
    ) -> Result<(), SandboxError> {
        self.require_player(player)?;
        let c = &mut self.state.components;
        let library = ZoneId::Library(player);
        let mut current = c.zones.contents(library);
        let mut wanted = order.to_vec();
        current.sort_unstable();
        wanted.sort_unstable();
        if current != wanted {
            return Err(rejected(
                "the order must list exactly the library's current contents",
            ));
        }
        for (index, &id) in order.iter().enumerate() {
            let face_down = c.zones.object(id).is_some_and(|r| r.face_down);
            // A same-zone reposition: the object keeps its id.
            let request = MoveRequest {
                to: ZoneKind::Library,
                position: Position::Index(index),
                face_down,
                controller: None,
            };
            c.zones
                .move_object(&mut c.ids, id, request)
                .map_err(rejected)?;
        }
        // Nobody knows the new order: drop every position entry for this library.
        c.knowledge
            .on_library_changed(&c.zones, player)
            .map_err(rejected)
    }

    fn reveal_to(&mut self, object: ObjectId, viewers: &[PlayerId]) -> Result<(), SandboxError> {
        let c = &mut self.state.components;
        if c.zones.object(object).is_none() {
            return Err(rejected(format!("unknown object {}", object.get())));
        }
        for &viewer in viewers {
            c.knowledge
                .add_known(&c.zones, object, viewer)
                .map_err(rejected)?;
        }
        Ok(())
    }
}

/// A counter kind must be non-empty and the amount not negative.
fn check_counter(kind: &str, amount: i64) -> Result<(), SandboxError> {
    check_key(kind)?;
    if amount < 0 {
        return Err(rejected("a counter amount must not be negative"));
    }
    Ok(())
}

/// A designation, counter or choice key must be non-empty.
fn check_key(key: &str) -> Result<(), SandboxError> {
    if key.is_empty() {
        Err(rejected("an empty key"))
    } else {
        Ok(())
    }
}

impl SandboxHost for StateSandboxHost {
    type Snapshot = SandboxHostSnapshot;

    fn snapshot(&self) -> SandboxHostSnapshot {
        self.state.clone()
    }

    fn restore(&mut self, snapshot: SandboxHostSnapshot) {
        self.state = snapshot;
    }

    /// Applies one command all-or-nothing: on error the host is restored to its value before the
    /// call.
    fn apply(&mut self, command: &SandboxCommand) -> Result<SandboxApplied, SandboxError> {
        command.check_nesting()?;
        let saved = self.state.clone();
        let result = self.apply_inner(command);
        if result.is_err() {
            self.state = saved;
        }
        result
    }

    /// Counts the call, then runs the settle hook if one was given (the default does nothing
    /// else: the real SBA and trigger environment lives in the facade).
    fn run_sba_and_triggers(&mut self) -> Result<(), SandboxError> {
        self.after_runs += 1;
        match self.hook.take() {
            Some(mut hook) => {
                let result = hook(self);
                self.hook = Some(hook);
                result
            }
            None => Ok(()),
        }
    }
}
