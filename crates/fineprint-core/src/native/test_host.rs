// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Test doubles of the native module (REQ-DSL-015, REQ-EVENT-001, REQ-TURN-003): `Host`
// implements `EffectHost` over the real GameState, Zones, Permanents, EventState, MemoryTable,
// LkiStore, Knowledge and ReplacementRegistry, and its `emit` runs the real
// `replacement::process_batch`; `RHost` is a `RestartHost` that logs its calls. No card data
// (R5): the host has no cards at all.

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::hash::{Digest, sha256};
use fineprint_base::ids::{EffectId, IdGenerator, ObjectId, PlayerId};
use fineprint_dsl::ability::CostAST;
use fineprint_dsl::effect::DurationAST;
use fineprint_dsl::expr::Zone;

use super::NativeHost;
use crate::choice::{ChoiceContext, ChoiceError, Interrupt};
use crate::effects::{EffectHost, ExileReturn, PlayPermission, Prohibited};
use crate::events::{EventBatch, EventContext, EventState, History};
use crate::format::{FormatConfig, PRESET_IDS, preset};
use crate::interp::{InterpEnv, ObjectView, PlayerStat, Referent};
use crate::knowledge::Knowledge;
use crate::memory::{CharacteristicsProvider, LkiStore, Memory, MemoryTable};
use crate::objects::Characteristics;
use crate::permanent::Permanents;
use crate::replacement::{BusReport, ReplacementEffect, ReplacementRegistry, process_batch};
use crate::state::GameState;
use crate::turn::{GameStartHost, PlayerControl, RestartHost};
use crate::txn::Transactional;
use crate::zones::{Zones, ZonesConfig};

pub(super) fn p(n: u64) -> PlayerId {
    PlayerId::new(n)
}

/// No characteristics: the host has no objects.
struct NoProvider;

impl CharacteristicsProvider for NoProvider {
    fn characteristics(&self, _id: ObjectId) -> Option<Characteristics> {
        None
    }
}

/// A `RestartHost` that logs every call (as the `turn::control` tests' double).
#[derive(Clone, Debug)]
pub(super) struct RHost {
    pub(super) game: GameState,
    pub(super) format: FormatConfig,
    pub(super) libs: BTreeMap<PlayerId, Vec<ObjectId>>,
    pub(super) hands: BTreeMap<PlayerId, Vec<ObjectId>>,
    pub(super) log: Vec<String>,
}

impl RHost {
    /// `n` players, five library cards each, hand size 2.
    pub(super) fn new(n: usize) -> RHost {
        let game = GameState::new(77, n, 20).unwrap();
        let mut format = preset(PRESET_IDS[0]).unwrap();
        format.starting_hand_size = 2;
        let libs = game
            .turn_order()
            .iter()
            .enumerate()
            .map(|(i, q)| {
                let base = 100 * (u64::try_from(i).unwrap() + 1);
                (*q, (1..=5).map(|k| ObjectId::new(base + k)).collect())
            })
            .collect();
        RHost {
            game,
            format,
            libs,
            hands: BTreeMap::new(),
            log: Vec::new(),
        }
    }
}

impl Transactional for RHost {
    fn state_hash(&self) -> Digest {
        sha256(format!("{self:?}").as_bytes())
    }
    fn priority_player(&self) -> Option<PlayerId> {
        None
    }
    fn carry_durable(restored: Self, _before: &Self, _after: &Self) -> Self {
        restored
    }
}

impl GameStartHost for RHost {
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
        self.libs.get(&player).cloned().unwrap_or_default()
    }
    fn set_library(&mut self, player: PlayerId, order: Vec<ObjectId>) -> Result<(), Interrupt> {
        self.libs.insert(player, order);
        Ok(())
    }
    fn hand(&self, player: PlayerId) -> Vec<ObjectId> {
        self.hands.get(&player).cloned().unwrap_or_default()
    }
    fn draw_cards(
        &mut self,
        player: PlayerId,
        count: u32,
        _choices: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt> {
        let lib = self.libs.entry(player).or_default();
        let n = usize::try_from(count).unwrap().min(lib.len());
        let drawn: Vec<ObjectId> = lib.drain(..n).collect();
        let hand = self.hands.entry(player).or_default();
        hand.extend(drawn);
        hand.sort_unstable();
        Ok(())
    }
    fn return_hand_to_library(&mut self, player: PlayerId) -> Result<(), Interrupt> {
        let hand = self.hands.remove(&player).unwrap_or_default();
        self.libs.entry(player).or_default().extend(hand);
        Ok(())
    }
    fn put_on_library_bottom(
        &mut self,
        player: PlayerId,
        cards: &[ObjectId],
    ) -> Result<(), Interrupt> {
        self.hands
            .entry(player)
            .or_default()
            .retain(|c| !cards.contains(c));
        self.libs
            .entry(player)
            .or_default()
            .extend_from_slice(cards);
        Ok(())
    }
    fn set_starting_player(&mut self, player: PlayerId) -> Result<(), Interrupt> {
        self.log.push(format!("starting {}", player.get()));
        Ok(())
    }
    fn set_player_life(&mut self, player: PlayerId, life: i64) -> Result<(), Interrupt> {
        self.game.player_mut(player).unwrap().set_life(life);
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
        Ok(())
    }
}

impl RestartHost for RHost {
    fn end_game_without_result(&mut self) -> Result<(), Interrupt> {
        self.log.push("end".to_owned());
        Ok(())
    }
    fn restart_exempt_cards(&self) -> BTreeSet<ObjectId> {
        BTreeSet::new()
    }
    fn reset_for_new_game(&mut self, exempt: &BTreeSet<ObjectId>) -> Result<(), Interrupt> {
        self.log.push(format!("reset {}", exempt.len()));
        Ok(())
    }
    fn finish_restarting_effect(
        &mut self,
        _choices: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt> {
        self.log.push("finish".to_owned());
        Ok(())
    }
}

/// The real components plus the seams and records the tests inspect.
#[derive(Clone, Debug)]
pub(super) struct Host {
    pub(super) game: GameState,
    pub(super) zones: Zones,
    pub(super) ids: IdGenerator<ObjectId>,
    pub(super) permanents: Permanents,
    pub(super) memories: MemoryTable,
    pub(super) lki: LkiStore,
    pub(super) events: EventState,
    pub(super) registry: ReplacementRegistry,
    pub(super) knowledge: Knowledge,
    /// Every batch given to `emit`, in order.
    pub(super) emitted: Vec<EventBatch>,
    /// The player-control seam, if offered.
    pub(super) control: Option<PlayerControl>,
    /// The restart seam, if offered.
    pub(super) restart: Option<RHost>,
}

impl Host {
    /// Two players at 20 life, player 1 active, no seams.
    pub(super) fn new() -> Host {
        let mut game = GameState::new(7, 2, 20).unwrap();
        game.set_turn_number(1);
        game.set_active_player(Some(p(1))).unwrap();
        let players: Vec<PlayerId> = game.turn_order().to_vec();
        Host {
            game,
            zones: Zones::new(&players, ZonesConfig::default()),
            ids: IdGenerator::new(),
            permanents: Permanents::new(),
            memories: MemoryTable::new(),
            lki: LkiStore::new(),
            events: EventState::new(),
            registry: ReplacementRegistry::new(),
            knowledge: Knowledge::new(),
            emitted: Vec::new(),
            control: None,
            restart: None,
        }
    }

    /// Adds a replacement effect to the bus registry.
    pub(super) fn add(&mut self, effect: ReplacementEffect) {
        self.registry.add(effect).unwrap();
    }

    /// The life total of player `n`.
    pub(super) fn life(&self, n: u64) -> i64 {
        self.game.player(p(n)).unwrap().life()
    }
}

impl Transactional for Host {
    fn state_hash(&self) -> Digest {
        sha256(format!("{self:?}").as_bytes())
    }
    fn priority_player(&self) -> Option<PlayerId> {
        None
    }
    fn carry_durable(restored: Self, _before: &Self, _after: &Self) -> Self {
        restored
    }
}

impl InterpEnv for Host {
    fn players(&self) -> Vec<PlayerId> {
        self.game.turn_order().to_vec()
    }
    fn active_player(&self) -> Option<PlayerId> {
        self.game.turn().active_player()
    }
    fn turn_number(&self) -> u64 {
        self.game.turn().turn_number()
    }
    fn objects_in(&self, _zone: Zone) -> Vec<ObjectId> {
        Vec::new()
    }
    fn object(&self, _id: ObjectId) -> Option<ObjectView> {
        None
    }
    fn lki(&self, _id: ObjectId) -> Option<ObjectView> {
        None
    }
    fn player_stat(&self, player: PlayerId, stat: &PlayerStat) -> Option<i64> {
        let pl = self.game.player(player)?;
        match stat {
            PlayerStat::Life => Some(pl.life()),
            _ => Some(0),
        }
    }
    fn devotion(&self, _player: PlayerId, _colors: &[String]) -> i64 {
        0
    }
    fn has_max_speed(&self, _player: PlayerId) -> bool {
        false
    }
    fn history(&self) -> &History {
        self.events.history()
    }
    fn attached_to(&self, _object: ObjectId) -> Option<Referent> {
        None
    }
    fn defending_player(&self, _attacker: ObjectId) -> Option<PlayerId> {
        None
    }
    fn memory(&self, _object: ObjectId) -> Option<&Memory> {
        None
    }
    fn spells_cast_this_turn(&self) -> Vec<(PlayerId, ObjectView)> {
        Vec::new()
    }
    fn creatures_died_this_turn(&self) -> Vec<ObjectView> {
        Vec::new()
    }
    fn mana_spent_to_cast(&self, _spell: ObjectId, _color: Option<&str>) -> i64 {
        0
    }
    fn text_token_value(&self, _source: ObjectId, _token_id: &str) -> Option<String> {
        None
    }
}

impl EffectHost for Host {
    fn zones(&self) -> &Zones {
        &self.zones
    }
    fn knowledge(&self) -> &Knowledge {
        &self.knowledge
    }
    fn knowledge_mut(&mut self) -> &mut Knowledge {
        &mut self.knowledge
    }
    fn emit(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        batch: EventBatch,
    ) -> Result<BusReport, Interrupt> {
        self.emitted.push(batch.clone());
        let provider = NoProvider;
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
        process_batch(&mut ctx, &mut self.registry, &batch, false, choices).map_err(Interrupt::from)
    }
    fn registry_mut(&mut self) -> &mut ReplacementRegistry {
        &mut self.registry
    }
    fn next_effect_id(&mut self) -> EffectId {
        EffectId::new(1000)
    }
    fn random_below(&mut self, n: u64) -> u64 {
        self.game.prng_mut().next_bounded(n).unwrap_or(0)
    }
    fn shuffle_library(&mut self, _player: PlayerId) -> Result<(), ChoiceError> {
        Ok(())
    }
    fn prohibited(&self, _what: &Prohibited) -> bool {
        false
    }
    fn duration_already_ended(&self, _duration: &DurationAST, _source: Option<ObjectId>) -> bool {
        false
    }
    fn grant_play_permission(
        &mut self,
        _grant: PlayPermission,
        _duration: &DurationAST,
    ) -> Result<(), ChoiceError> {
        Ok(())
    }
    fn schedule_exile_return(
        &mut self,
        _ret: ExileReturn,
        _duration: &DurationAST,
    ) -> Result<(), ChoiceError> {
        Ok(())
    }
    fn expire_effect(
        &mut self,
        _effect: EffectId,
        _duration: &DurationAST,
    ) -> Result<(), ChoiceError> {
        Ok(())
    }
    fn clear_damage_and_remove_from_combat(
        &mut self,
        _object: ObjectId,
    ) -> Result<(), ChoiceError> {
        Ok(())
    }
    fn pay_unless_cost(
        &mut self,
        _choices: &mut ChoiceContext<'_>,
        _payer: PlayerId,
        _cost: &[CostAST],
        _source: Option<ObjectId>,
    ) -> Result<bool, Interrupt> {
        Ok(false)
    }
}

impl NativeHost for Host {
    fn player_control_mut(&mut self) -> Option<&mut PlayerControl> {
        self.control.as_mut()
    }
    fn restart_host(&mut self) -> Option<&mut dyn RestartHost> {
        self.restart.as_mut().map(|r| r as &mut dyn RestartHost)
    }
}

/// A host that offers no seam: the trait's default methods.
#[derive(Clone, Debug)]
pub(super) struct BareHost(pub(super) Host);

impl InterpEnv for BareHost {
    fn players(&self) -> Vec<PlayerId> {
        self.0.players()
    }
    fn active_player(&self) -> Option<PlayerId> {
        self.0.active_player()
    }
    fn turn_number(&self) -> u64 {
        self.0.turn_number()
    }
    fn objects_in(&self, zone: Zone) -> Vec<ObjectId> {
        self.0.objects_in(zone)
    }
    fn object(&self, id: ObjectId) -> Option<ObjectView> {
        self.0.object(id)
    }
    fn lki(&self, id: ObjectId) -> Option<ObjectView> {
        self.0.lki(id)
    }
    fn player_stat(&self, player: PlayerId, stat: &PlayerStat) -> Option<i64> {
        self.0.player_stat(player, stat)
    }
    fn devotion(&self, player: PlayerId, colors: &[String]) -> i64 {
        self.0.devotion(player, colors)
    }
    fn has_max_speed(&self, player: PlayerId) -> bool {
        self.0.has_max_speed(player)
    }
    fn history(&self) -> &History {
        self.0.history()
    }
    fn attached_to(&self, object: ObjectId) -> Option<Referent> {
        self.0.attached_to(object)
    }
    fn defending_player(&self, attacker: ObjectId) -> Option<PlayerId> {
        self.0.defending_player(attacker)
    }
    fn memory(&self, object: ObjectId) -> Option<&Memory> {
        self.0.memory(object)
    }
    fn spells_cast_this_turn(&self) -> Vec<(PlayerId, ObjectView)> {
        self.0.spells_cast_this_turn()
    }
    fn creatures_died_this_turn(&self) -> Vec<ObjectView> {
        self.0.creatures_died_this_turn()
    }
    fn mana_spent_to_cast(&self, spell: ObjectId, color: Option<&str>) -> i64 {
        self.0.mana_spent_to_cast(spell, color)
    }
    fn text_token_value(&self, source: ObjectId, token_id: &str) -> Option<String> {
        self.0.text_token_value(source, token_id)
    }
}

impl EffectHost for BareHost {
    fn zones(&self) -> &Zones {
        self.0.zones()
    }
    fn knowledge(&self) -> &Knowledge {
        self.0.knowledge()
    }
    fn knowledge_mut(&mut self) -> &mut Knowledge {
        self.0.knowledge_mut()
    }
    fn emit(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        batch: EventBatch,
    ) -> Result<BusReport, Interrupt> {
        self.0.emit(choices, batch)
    }
    fn registry_mut(&mut self) -> &mut ReplacementRegistry {
        self.0.registry_mut()
    }
    fn next_effect_id(&mut self) -> EffectId {
        self.0.next_effect_id()
    }
    fn random_below(&mut self, n: u64) -> u64 {
        self.0.random_below(n)
    }
    fn shuffle_library(&mut self, player: PlayerId) -> Result<(), ChoiceError> {
        self.0.shuffle_library(player)
    }
    fn prohibited(&self, what: &Prohibited) -> bool {
        self.0.prohibited(what)
    }
    fn duration_already_ended(&self, duration: &DurationAST, source: Option<ObjectId>) -> bool {
        self.0.duration_already_ended(duration, source)
    }
    fn grant_play_permission(
        &mut self,
        grant: PlayPermission,
        duration: &DurationAST,
    ) -> Result<(), ChoiceError> {
        self.0.grant_play_permission(grant, duration)
    }
    fn schedule_exile_return(
        &mut self,
        ret: ExileReturn,
        duration: &DurationAST,
    ) -> Result<(), ChoiceError> {
        self.0.schedule_exile_return(ret, duration)
    }
    fn expire_effect(
        &mut self,
        effect: EffectId,
        duration: &DurationAST,
    ) -> Result<(), ChoiceError> {
        self.0.expire_effect(effect, duration)
    }
    fn clear_damage_and_remove_from_combat(&mut self, object: ObjectId) -> Result<(), ChoiceError> {
        self.0.clear_damage_and_remove_from_combat(object)
    }
    fn pay_unless_cost(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        payer: PlayerId,
        cost: &[CostAST],
        source: Option<ObjectId>,
    ) -> Result<bool, Interrupt> {
        self.0.pay_unless_cost(choices, payer, cost, source)
    }
}

/// Only the defaults.
impl NativeHost for BareHost {}
