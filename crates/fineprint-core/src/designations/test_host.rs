// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! A synthetic [`DesignationHost`] for the unit tests (REQ-SUB-003): plain ordered maps, no
//! card data (R5), every setter logged so tests can check call order.

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::hash::{Digest, leaf_digest};
use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_dsl::card::{ColorBitmask, TextTokenStream};
use fineprint_dsl::expr::{ValueExpressionAST, Zone};

use super::{
    DayNight, DesignationChange, DesignationHost, DungeonLayout, DungeonProgress, DungeonRoom,
};
use crate::choice::{
    ChoiceContext, ChoiceResponse, ChoiceSession, Interrupt, PendingChoiceRequest, Status,
};
use crate::events::History;
use crate::interp::{InterpEnv, ObjectView, PlayerStat, Referent};
use crate::memory::Memory;
use crate::objects::Characteristics;
use crate::state::DesignationValue;
use crate::triggers::SourcelessTriggers;
use crate::txn::Transactional;

/// Player `n`.
pub(super) fn p(n: u64) -> PlayerId {
    PlayerId::new(n)
}

/// Object `n`.
pub(super) fn o(n: u64) -> ObjectId {
    ObjectId::new(n)
}

/// A synthetic dungeon owned outside the game, with its qualities.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Outside {
    pub(super) dungeon: String,
    pub(super) qualities: Vec<String>,
}

/// The synthetic host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Host {
    pub(super) players: Vec<PlayerId>,
    pub(super) active: Option<PlayerId>,
    pub(super) turn: u64,
    pub(super) objects: BTreeMap<ObjectId, ObjectView>,
    pub(super) history: History,
    pub(super) day_night: DayNight,
    pub(super) monarch: Option<PlayerId>,
    pub(super) initiative: Option<PlayerId>,
    pub(super) speed: BTreeMap<PlayerId, i64>,
    pub(super) last_speed: BTreeMap<PlayerId, u64>,
    pub(super) ring_count: BTreeMap<PlayerId, i64>,
    pub(super) emblems: BTreeSet<PlayerId>,
    pub(super) bearers: BTreeMap<PlayerId, ObjectId>,
    pub(super) permanents: BTreeMap<PlayerId, i64>,
    pub(super) blessed: BTreeSet<PlayerId>,
    pub(super) progress: BTreeMap<PlayerId, DungeonProgress>,
    pub(super) outside: BTreeMap<PlayerId, Vec<Outside>>,
    pub(super) layouts: BTreeMap<String, DungeonLayout>,
    /// Whether a removed dungeon goes back outside the game (the host decides, issue #215).
    pub(super) completed_returns_outside: bool,
    pub(super) player_designations: BTreeMap<(PlayerId, String), DesignationValue>,
    pub(super) object_designations: BTreeMap<(ObjectId, String), DesignationValue>,
    pub(super) sourceless: SourcelessTriggers,
    pub(super) draws: Vec<(PlayerId, i64)>,
    pub(super) log: Vec<DesignationChange>,
    /// Setter calls, in order.
    pub(super) calls: Vec<String>,
}

impl Host {
    /// Two players, player 1 active, turn 1, nothing else.
    pub(super) fn new() -> Host {
        Host {
            players: vec![p(1), p(2)],
            active: Some(p(1)),
            turn: 1,
            objects: BTreeMap::new(),
            history: History::default(),
            day_night: DayNight::Neither,
            monarch: None,
            initiative: None,
            speed: BTreeMap::new(),
            last_speed: BTreeMap::new(),
            ring_count: BTreeMap::new(),
            emblems: BTreeSet::new(),
            bearers: BTreeMap::new(),
            permanents: BTreeMap::new(),
            blessed: BTreeSet::new(),
            progress: BTreeMap::new(),
            outside: BTreeMap::new(),
            layouts: BTreeMap::new(),
            completed_returns_outside: true,
            player_designations: BTreeMap::new(),
            object_designations: BTreeMap::new(),
            sourceless: SourcelessTriggers::new(),
            draws: Vec::new(),
            log: Vec::new(),
            calls: Vec::new(),
        }
    }

    /// Adds a synthetic 2/2 creature (`test.bear_2_2`) controlled and owned by `controller`.
    pub(super) fn creature(&mut self, id: u64, controller: PlayerId) {
        let mut v = ObjectView::new(o(id), Zone::Battlefield, controller, chars(&["Creature"]));
        v.controller = Some(controller);
        v.power = Some(2);
        v.toughness = Some(2);
        self.objects.insert(o(id), v);
    }

    /// Adds a synthetic noncreature artifact controlled by `controller`.
    pub(super) fn artifact(&mut self, id: u64, controller: PlayerId) {
        let mut v = ObjectView::new(o(id), Zone::Battlefield, controller, chars(&["Artifact"]));
        v.controller = Some(controller);
        self.objects.insert(o(id), v);
    }

    /// Gives `player` the dungeons outside the game, each with its qualities.
    pub(super) fn own_outside(&mut self, player: PlayerId, dungeons: &[(&str, &[&str])]) {
        self.outside.insert(
            player,
            dungeons
                .iter()
                .map(|(d, q)| Outside {
                    dungeon: (*d).to_owned(),
                    qualities: q.iter().map(|s| (*s).to_owned()).collect(),
                })
                .collect(),
        );
    }

    /// Registers a layout.
    pub(super) fn layout(&mut self, l: DungeonLayout) {
        self.layouts.insert(l.dungeon.clone(), l);
    }
}

/// A dungeon layout from `(room, exits)` pairs, topmost first.
pub(super) fn dungeon(id: &str, rooms: &[(&str, &[&str])]) -> DungeonLayout {
    DungeonLayout {
        dungeon: id.to_owned(),
        rooms: rooms
            .iter()
            .map(|(r, exits)| DungeonRoom {
                id: (*r).to_owned(),
                exits: exits.iter().map(|e| (*e).to_owned()).collect(),
            })
            .collect(),
    }
}

/// Synthetic characteristics with the given card types (R5: a neutral test name).
pub(super) fn chars(types: &[&str]) -> Characteristics {
    Characteristics {
        names: BTreeSet::from(["test.bear_2_2".to_owned()]),
        mana_cost: None,
        color_indicator: None,
        colors: ColorBitmask::NONE,
        supertypes: BTreeSet::new(),
        card_types: types.iter().map(|s| (*s).to_owned()).collect(),
        subtypes: BTreeSet::new(),
        rules_text: TextTokenStream::default(),
        abilities: Vec::new(),
        power: Some(ValueExpressionAST::Literal(2)),
        toughness: Some(ValueExpressionAST::Literal(2)),
        loyalty: None,
        defense: None,
        hand_modifier: None,
        life_modifier: None,
    }
}

impl Transactional for Host {
    fn state_hash(&self) -> Digest {
        leaf_digest(format!("{self:?}").as_bytes())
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
        self.players.clone()
    }
    fn active_player(&self) -> Option<PlayerId> {
        self.active
    }
    fn turn_number(&self) -> u64 {
        self.turn
    }
    fn objects_in(&self, zone: Zone) -> Vec<ObjectId> {
        self.objects
            .values()
            .filter(|v| v.zone == zone)
            .map(|v| v.id)
            .collect()
    }
    fn object(&self, id: ObjectId) -> Option<ObjectView> {
        self.objects.get(&id).cloned()
    }
    fn lki(&self, _id: ObjectId) -> Option<ObjectView> {
        None
    }
    fn player_stat(&self, player: PlayerId, stat: &PlayerStat) -> Option<i64> {
        match stat {
            PlayerStat::Speed => Some(self.speed.get(&player).copied().unwrap_or(0)),
            _ => None,
        }
    }
    fn devotion(&self, _player: PlayerId, _colors: &[String]) -> i64 {
        0
    }
    fn has_max_speed(&self, player: PlayerId) -> bool {
        self.speed.get(&player) == Some(&4)
    }
    fn history(&self) -> &History {
        &self.history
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

impl DesignationHost for Host {
    fn day_night(&self) -> DayNight {
        self.day_night
    }
    fn set_day_night(&mut self, to: DayNight) {
        self.calls.push(format!("set_day_night {to:?}"));
        self.day_night = to;
    }
    fn monarch(&self) -> Option<PlayerId> {
        self.monarch
    }
    fn set_monarch(&mut self, to: Option<PlayerId>) {
        self.calls.push(format!("set_monarch {to:?}"));
        self.monarch = to;
    }
    fn initiative(&self) -> Option<PlayerId> {
        self.initiative
    }
    fn set_initiative(&mut self, to: Option<PlayerId>) {
        self.calls.push(format!("set_initiative {to:?}"));
        self.initiative = to;
    }
    fn speed(&self, player: PlayerId) -> Option<i64> {
        self.speed.get(&player).copied()
    }
    fn set_speed(&mut self, player: PlayerId, to: Option<i64>) {
        self.calls.push(format!("set_speed {player:?} {to:?}"));
        match to {
            Some(s) => self.speed.insert(player, s),
            None => self.speed.remove(&player),
        };
    }
    fn last_speed_trigger_turn(&self, player: PlayerId) -> Option<u64> {
        self.last_speed.get(&player).copied()
    }
    fn set_last_speed_trigger_turn(&mut self, player: PlayerId, turn: u64) {
        self.last_speed.insert(player, turn);
    }
    fn ring_tempt_count(&self, player: PlayerId) -> i64 {
        self.ring_count.get(&player).copied().unwrap_or(0)
    }
    fn set_ring_tempt_count(&mut self, player: PlayerId, count: i64) {
        self.calls
            .push(format!("set_ring_tempt_count {player:?} {count}"));
        self.ring_count.insert(player, count);
    }
    fn has_ring_emblem(&self, player: PlayerId) -> bool {
        self.emblems.contains(&player)
    }
    fn give_ring_emblem(&mut self, player: PlayerId) {
        self.calls.push(format!("give_ring_emblem {player:?}"));
        self.emblems.insert(player);
    }
    fn ring_bearer(&self, player: PlayerId) -> Option<ObjectId> {
        self.bearers.get(&player).copied()
    }
    fn set_ring_bearer(&mut self, player: PlayerId, to: Option<ObjectId>) {
        self.calls
            .push(format!("set_ring_bearer {player:?} {to:?}"));
        match to {
            Some(x) => self.bearers.insert(player, x),
            None => self.bearers.remove(&player),
        };
    }
    fn creatures_controlled(&self, player: PlayerId) -> Vec<ObjectId> {
        self.objects
            .values()
            .filter(|v| {
                v.zone == Zone::Battlefield
                    && v.controller == Some(player)
                    && v.characteristics.card_types.contains("Creature")
            })
            .map(|v| v.id)
            .collect()
    }
    fn permanents_controlled(&self, player: PlayerId) -> i64 {
        self.permanents.get(&player).copied().unwrap_or(0)
    }
    fn has_citys_blessing(&self, player: PlayerId) -> bool {
        self.blessed.contains(&player)
    }
    fn set_citys_blessing(&mut self, player: PlayerId) {
        self.calls.push(format!("set_citys_blessing {player:?}"));
        self.blessed.insert(player);
    }
    fn dungeon_progress(&self, player: PlayerId) -> Option<DungeonProgress> {
        self.progress.get(&player).cloned()
    }
    fn dungeons_outside(&self, player: PlayerId, quality: Option<&str>) -> Vec<String> {
        let mut out: Vec<String> = self
            .outside
            .get(&player)
            .map(|v| {
                v.iter()
                    .filter(|d| quality.is_none_or(|q| d.qualities.iter().any(|x| x == q)))
                    .map(|d| d.dungeon.clone())
                    .collect()
            })
            .unwrap_or_default();
        out.sort();
        out.dedup();
        out
    }
    fn dungeon_layout(&self, dungeon: &str) -> Option<DungeonLayout> {
        self.layouts.get(dungeon).cloned()
    }
    fn put_dungeon(&mut self, player: PlayerId, dungeon: &str, room: &str) {
        self.calls
            .push(format!("put_dungeon {player:?} {dungeon} {room}"));
        if let Some(v) = self.outside.get_mut(&player)
            && let Some(i) = v.iter().position(|d| d.dungeon == dungeon)
        {
            v.remove(i);
        }
        self.progress.insert(
            player,
            DungeonProgress {
                dungeon: dungeon.to_owned(),
                room: room.to_owned(),
            },
        );
    }
    fn move_venture_marker(&mut self, player: PlayerId, room: &str) {
        self.calls
            .push(format!("move_venture_marker {player:?} {room}"));
        if let Some(pr) = self.progress.get_mut(&player) {
            room.clone_into(&mut pr.room);
        }
    }
    fn remove_dungeon_from_game(&mut self, player: PlayerId) {
        self.calls
            .push(format!("remove_dungeon_from_game {player:?}"));
        if let Some(pr) = self.progress.remove(&player)
            && self.completed_returns_outside
        {
            // The synthetic dungeons all carry the Undercity-like quality when returned.
            self.outside.entry(player).or_default().push(Outside {
                dungeon: pr.dungeon,
                qualities: vec![super::UNDERCITY.to_owned()],
            });
        }
    }
    fn set_player_designation(
        &mut self,
        player: PlayerId,
        key: &str,
        to: Option<DesignationValue>,
    ) {
        match to {
            Some(v) => self.player_designations.insert((player, key.to_owned()), v),
            None => self.player_designations.remove(&(player, key.to_owned())),
        };
    }
    fn set_object_designation(
        &mut self,
        object: ObjectId,
        key: &str,
        to: Option<DesignationValue>,
    ) {
        match to {
            Some(v) => self.object_designations.insert((object, key.to_owned()), v),
            None => self.object_designations.remove(&(object, key.to_owned())),
        };
    }
    fn sourceless_mut(&mut self) -> &mut SourcelessTriggers {
        &mut self.sourceless
    }
    fn draw_cards(
        &mut self,
        _choices: &mut ChoiceContext<'_>,
        player: PlayerId,
        count: i64,
    ) -> Result<(), Interrupt> {
        self.draws.push((player, count));
        Ok(())
    }
    fn record(&mut self, change: DesignationChange) {
        self.calls.push(format!("record {change:?}"));
        self.log.push(change);
    }
}

/// The outcome of a procedure run through a [`ChoiceSession`].
#[derive(Debug)]
pub(super) enum Run {
    /// Finished with this host state.
    Done(Box<Host>),
    /// Waiting on this request.
    Pending(Box<PendingChoiceRequest>),
    /// Failed with this error text.
    Failed(String),
}

impl Run {
    /// The finished state; panics otherwise.
    pub(super) fn done(self) -> Host {
        match self {
            Run::Done(h) => *h,
            other => panic!("expected done, got {other:?}"),
        }
    }

    /// The pending request; panics otherwise.
    pub(super) fn pending(self) -> PendingChoiceRequest {
        match self {
            Run::Pending(r) => *r,
            other => panic!("expected pending, got {other:?}"),
        }
    }

    /// The error text; panics otherwise.
    pub(super) fn failed(self) -> String {
        match self {
            Run::Failed(e) => e,
            other => panic!("expected an error, got {other:?}"),
        }
    }
}

/// Runs `proc` on a clone of `host` through a session, replaying `answers`.
pub(super) fn run<F>(host: &Host, answers: &[ChoiceResponse], proc: F) -> Run
where
    F: Fn(&mut Host, &mut ChoiceContext<'_>) -> Result<(), Interrupt>,
{
    match ChoiceSession::replay(host.clone(), proc, answers) {
        Ok(session) => match session.status() {
            Status::Done { state, .. } => Run::Done(Box::new(state.clone())),
            Status::Pending(r) => Run::Pending(Box::new(r.clone())),
        },
        Err(e) => Run::Failed(e.to_string()),
    }
}
