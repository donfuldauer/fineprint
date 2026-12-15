// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Shared synthetic host for the `fineprint_core::designations` spec tests (REQ-SUB-003,
//! REQ-EVENT-002, REQ-CORE-006). Black-box: written from the #62 FP-060 brief only.
//!
//! [`DHost`] implements the pinned `DesignationHost` seam (and `InterpEnv`) in memory. Every
//! setter call and every `record` call is appended, in order, to one log ([`Call`]) so tests can
//! assert order; the dungeon queries the engine makes through `dungeons_outside` are logged
//! separately (the seam read is `&self`). Each `spec_designations_*.rs` test file includes this
//! file as a module; on its own it is an empty test target. Every id here is synthetic (R5).

#![allow(dead_code, unused_imports)]

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

pub use fineprint_base::hash::{Digest, sha256};
pub use fineprint_base::ids::{ObjectId, PlayerId};
pub use fineprint_core::choice::{
    ChoiceContext, ChoiceError, ChoicePayload, ChoiceResponse, ChoiceSession, ChoiceValue,
    Interrupt, PendingChoiceRequest, Status,
};
pub use fineprint_core::designations::{
    self as dz, DayNight, DesignationChange, DesignationHost, DesignationSubject, DungeonLayout,
    DungeonProgress, DungeonRoom,
};
use fineprint_core::events::History;
pub use fineprint_core::interp::{EvalContext, InterpEnv, ObjectView, PlayerStat, Referent};
use fineprint_core::memory::Memory;
use fineprint_core::objects::Characteristics;
pub use fineprint_core::state::DesignationValue;
pub use fineprint_core::triggers::{
    EventField, PendingTrigger, SourcelessAbility, SourcelessKind, SourcelessTriggers,
    TriggerOrigin,
};
use fineprint_core::txn::Transactional;
pub use fineprint_dsl::ability::EventSubject;
use fineprint_dsl::card::{ColorBitmask, TextTokenStream};
pub use fineprint_dsl::effect::{DesignationValue as DslDesignationValue, Instruction};
pub use fineprint_dsl::expr::{
    ObjectSelectorAST, PlayerGroup, PlayerSelectorAST, ReferenceAST, ValueExpressionAST, Zone,
};

// ---------------------------------------------------------------------------------------------
// ids and synthetic data
// ---------------------------------------------------------------------------------------------

pub const P1: PlayerId = PlayerId::new(1);
pub const P2: PlayerId = PlayerId::new(2);
pub const P3: PlayerId = PlayerId::new(3);
pub const P4: PlayerId = PlayerId::new(4);

/// The synthetic dungeon with a fork (rooms `room_1` -> {`room_2`, `room_3`} -> `room_4`).
pub const DUNGEON_A: &str = "test.dungeon_a";
/// The synthetic dungeon with the Undercity quality (rooms `room_1` -> `room_2`).
pub const UNDERCITY_LIKE: &str = "test.undercity_like";

pub fn oid(n: u64) -> ObjectId {
    ObjectId::new(n)
}

/// A room list from `(id, exits)` pairs, topmost first.
pub fn rooms(spec: &[(&str, &[&str])]) -> Vec<(String, Vec<String>)> {
    spec.iter()
        .map(|(id, exits)| {
            (
                (*id).to_owned(),
                exits.iter().map(|e| (*e).to_owned()).collect(),
            )
        })
        .collect()
}

/// The layout of [`DUNGEON_A`]: a fork at `room_1`, joined again at the bottommost `room_4`.
pub fn layout_a() -> Vec<(String, Vec<String>)> {
    rooms(&[
        ("room_1", &["room_2", "room_3"]),
        ("room_2", &["room_4"]),
        ("room_3", &["room_4"]),
        ("room_4", &[]),
    ])
}

/// The layout of [`UNDERCITY_LIKE`]: two rooms in a line.
pub fn layout_u() -> Vec<(String, Vec<String>)> {
    rooms(&[("room_1", &["room_2"]), ("room_2", &[])])
}

// ---------------------------------------------------------------------------------------------
// the host log
// ---------------------------------------------------------------------------------------------

/// One seam call that changes the host, or one `record`, in call order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Call {
    SetDayNight(DayNight),
    SetMonarch(Option<PlayerId>),
    SetInitiative(Option<PlayerId>),
    SetSpeed(PlayerId, Option<i64>),
    SetLastSpeedTurn(PlayerId, u64),
    SetRingCount(PlayerId, i64),
    GiveEmblem(PlayerId),
    SetRingBearer(PlayerId, Option<ObjectId>),
    SetBlessing(PlayerId),
    PutDungeon(PlayerId, String, String),
    MoveMarker(PlayerId, String),
    RemoveDungeon(PlayerId),
    SetPlayerDesignation(PlayerId, String, Option<DesignationValue>),
    SetObjectDesignation(ObjectId, String, Option<DesignationValue>),
    Draw(PlayerId, i64),
    Record(DesignationChange),
}

/// The synthetic in-memory designation host.
#[derive(Clone, Debug)]
pub struct DHost {
    pub players: Vec<PlayerId>,
    pub active: Option<PlayerId>,
    pub turn: u64,
    pub day_night: DayNight,
    pub monarch: Option<PlayerId>,
    pub initiative: Option<PlayerId>,
    pub speed: BTreeMap<PlayerId, i64>,
    pub last_speed_turn: BTreeMap<PlayerId, u64>,
    pub ring_count: BTreeMap<PlayerId, i64>,
    pub emblem: BTreeSet<PlayerId>,
    pub bearer: BTreeMap<PlayerId, ObjectId>,
    /// Creatures on the battlefield and their controllers.
    pub creatures: BTreeMap<ObjectId, PlayerId>,
    /// Noncreature permanents per controller (count only).
    pub other_permanents: BTreeMap<PlayerId, i64>,
    pub blessed: BTreeSet<PlayerId>,
    /// `(dungeon, room)` per player.
    pub progress: BTreeMap<PlayerId, (String, String)>,
    /// Dungeon cards each player owns outside the game.
    pub outside: BTreeMap<PlayerId, BTreeSet<String>>,
    /// The qualities of each dungeon card.
    pub qualities: BTreeMap<String, BTreeSet<String>>,
    /// Room lists (topmost first) per dungeon.
    pub layouts: BTreeMap<String, Vec<(String, Vec<String>)>>,
    pub player_designations: BTreeMap<(PlayerId, String), DesignationValue>,
    pub object_designations: BTreeMap<(ObjectId, String), DesignationValue>,
    pub sourceless: SourcelessTriggers,
    pub history: History,
    /// Every changing seam call and every `record`, in order.
    pub log: Vec<Call>,
    /// Every `dungeons_outside(player, quality)` query, in order.
    pub outside_queries: RefCell<Vec<(PlayerId, Option<String>)>>,
}

impl Default for DHost {
    fn default() -> DHost {
        DHost::new(&[P1, P2])
    }
}

impl DHost {
    /// A host with these players in seat order, the first active, turn 1, no designations;
    /// each player owns [`DUNGEON_A`] and [`UNDERCITY_LIKE`] outside the game.
    pub fn new(players: &[PlayerId]) -> DHost {
        let mut outside = BTreeMap::new();
        for p in players {
            outside.insert(
                *p,
                [DUNGEON_A.to_owned(), UNDERCITY_LIKE.to_owned()]
                    .into_iter()
                    .collect::<BTreeSet<_>>(),
            );
        }
        let mut qualities = BTreeMap::new();
        qualities.insert(DUNGEON_A.to_owned(), BTreeSet::new());
        qualities.insert(
            UNDERCITY_LIKE.to_owned(),
            ["Undercity".to_owned()].into_iter().collect(),
        );
        let mut layouts = BTreeMap::new();
        layouts.insert(DUNGEON_A.to_owned(), layout_a());
        layouts.insert(UNDERCITY_LIKE.to_owned(), layout_u());
        DHost {
            players: players.to_vec(),
            active: players.first().copied(),
            turn: 1,
            day_night: DayNight::Neither,
            monarch: None,
            initiative: None,
            speed: BTreeMap::new(),
            last_speed_turn: BTreeMap::new(),
            ring_count: BTreeMap::new(),
            emblem: BTreeSet::new(),
            bearer: BTreeMap::new(),
            creatures: BTreeMap::new(),
            other_permanents: BTreeMap::new(),
            blessed: BTreeSet::new(),
            progress: BTreeMap::new(),
            outside,
            qualities,
            layouts,
            player_designations: BTreeMap::new(),
            object_designations: BTreeMap::new(),
            sourceless: SourcelessTriggers::new(),
            history: History::default(),
            log: Vec::new(),
            outside_queries: RefCell::new(Vec::new()),
        }
    }

    /// Only these dungeons (by id) are outside the game for `player`.
    pub fn with_outside(mut self, player: PlayerId, dungeons: &[&str]) -> DHost {
        self.outside
            .insert(player, dungeons.iter().map(|d| (*d).to_owned()).collect());
        self
    }

    /// Puts `player`'s venture marker on `room` of `dungeon` (setup, not logged); the dungeon
    /// leaves the outside list.
    pub fn at(mut self, player: PlayerId, dungeon: &str, room: &str) -> DHost {
        self.progress
            .insert(player, (dungeon.to_owned(), room.to_owned()));
        if let Some(o) = self.outside.get_mut(&player) {
            o.remove(dungeon);
        }
        self
    }

    /// Adds a creature controlled by `controller` (setup, not logged).
    pub fn add_creature(&mut self, id: u64, controller: PlayerId) -> ObjectId {
        self.creatures.insert(oid(id), controller);
        oid(id)
    }

    /// Sets the noncreature permanent count of `player` (setup).
    pub fn set_other_permanents(&mut self, player: PlayerId, n: i64) {
        self.other_permanents.insert(player, n);
    }

    /// The log entries after the first `from`.
    pub fn log_since(&self, from: usize) -> Vec<Call> {
        self.log[from..].to_vec()
    }

    /// The `record` calls only.
    pub fn records(&self) -> Vec<DesignationChange> {
        self.log
            .iter()
            .filter_map(|c| match c {
                Call::Record(r) => Some(r.clone()),
                _ => None,
            })
            .collect()
    }

    /// The `dungeons_outside` queries made so far.
    pub fn queries(&self) -> Vec<(PlayerId, Option<String>)> {
        self.outside_queries.borrow().clone()
    }

    /// The host state without the log and the query list (for "nothing changed" checks).
    pub fn world(&self) -> String {
        let mut c = self.clone();
        c.log.clear();
        c.outside_queries = RefCell::new(Vec::new());
        format!("{c:?}")
    }

    /// The registered holders of `kind`.
    pub fn holders(&self, kind: SourcelessKind) -> Vec<PlayerId> {
        self.sourceless.players_with(kind)
    }
}

impl Transactional for DHost {
    fn state_hash(&self) -> Digest {
        sha256(format!("{self:?}").as_bytes())
    }

    fn priority_player(&self) -> Option<PlayerId> {
        self.active
    }

    fn carry_durable(restored: Self, _before: &Self, _after: &Self) -> Self {
        restored
    }
}

fn chars(name: &str, types: &[&str]) -> Characteristics {
    Characteristics {
        names: [name.to_owned()].into_iter().collect(),
        mana_cost: None,
        color_indicator: None,
        colors: ColorBitmask::NONE,
        supertypes: BTreeSet::new(),
        card_types: types.iter().map(|t| (*t).to_owned()).collect(),
        subtypes: BTreeSet::new(),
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

impl InterpEnv for DHost {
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
        if zone == Zone::Battlefield {
            self.creatures.keys().copied().collect()
        } else {
            Vec::new()
        }
    }

    fn object(&self, id: ObjectId) -> Option<ObjectView> {
        let controller = *self.creatures.get(&id)?;
        let mut v = ObjectView::new(
            id,
            Zone::Battlefield,
            controller,
            chars(&format!("test.creature_{}", id.get()), &["Creature"]),
        );
        v.controller = Some(controller);
        Some(v)
    }

    fn lki(&self, _id: ObjectId) -> Option<ObjectView> {
        None
    }

    fn player_stat(&self, player: PlayerId, _stat: &PlayerStat) -> Option<i64> {
        self.players.contains(&player).then_some(0)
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

impl DesignationHost for DHost {
    fn day_night(&self) -> DayNight {
        self.day_night
    }

    fn set_day_night(&mut self, to: DayNight) {
        self.log.push(Call::SetDayNight(to));
        self.day_night = to;
    }

    fn monarch(&self) -> Option<PlayerId> {
        self.monarch
    }

    fn set_monarch(&mut self, to: Option<PlayerId>) {
        self.log.push(Call::SetMonarch(to));
        self.monarch = to;
    }

    fn initiative(&self) -> Option<PlayerId> {
        self.initiative
    }

    fn set_initiative(&mut self, to: Option<PlayerId>) {
        self.log.push(Call::SetInitiative(to));
        self.initiative = to;
    }

    fn speed(&self, player: PlayerId) -> Option<i64> {
        self.speed.get(&player).copied()
    }

    fn set_speed(&mut self, player: PlayerId, to: Option<i64>) {
        self.log.push(Call::SetSpeed(player, to));
        match to {
            Some(v) => self.speed.insert(player, v),
            None => self.speed.remove(&player),
        };
    }

    fn last_speed_trigger_turn(&self, player: PlayerId) -> Option<u64> {
        self.last_speed_turn.get(&player).copied()
    }

    fn set_last_speed_trigger_turn(&mut self, player: PlayerId, turn: u64) {
        self.log.push(Call::SetLastSpeedTurn(player, turn));
        self.last_speed_turn.insert(player, turn);
    }

    fn ring_tempt_count(&self, player: PlayerId) -> i64 {
        self.ring_count.get(&player).copied().unwrap_or(0)
    }

    fn set_ring_tempt_count(&mut self, player: PlayerId, count: i64) {
        self.log.push(Call::SetRingCount(player, count));
        self.ring_count.insert(player, count);
    }

    fn has_ring_emblem(&self, player: PlayerId) -> bool {
        self.emblem.contains(&player)
    }

    fn give_ring_emblem(&mut self, player: PlayerId) {
        self.log.push(Call::GiveEmblem(player));
        self.emblem.insert(player);
    }

    fn ring_bearer(&self, player: PlayerId) -> Option<ObjectId> {
        self.bearer.get(&player).copied()
    }

    fn set_ring_bearer(&mut self, player: PlayerId, to: Option<ObjectId>) {
        self.log.push(Call::SetRingBearer(player, to));
        match to {
            Some(o) => self.bearer.insert(player, o),
            None => self.bearer.remove(&player),
        };
    }

    fn creatures_controlled(&self, player: PlayerId) -> Vec<ObjectId> {
        self.creatures
            .iter()
            .filter(|(_, c)| **c == player)
            .map(|(o, _)| *o)
            .collect()
    }

    fn permanents_controlled(&self, player: PlayerId) -> i64 {
        let creatures = i64::try_from(self.creatures_controlled(player).len()).unwrap_or(i64::MAX);
        creatures.saturating_add(self.other_permanents.get(&player).copied().unwrap_or(0))
    }

    fn has_citys_blessing(&self, player: PlayerId) -> bool {
        self.blessed.contains(&player)
    }

    fn set_citys_blessing(&mut self, player: PlayerId) {
        self.log.push(Call::SetBlessing(player));
        self.blessed.insert(player);
    }

    fn dungeon_progress(&self, player: PlayerId) -> Option<DungeonProgress> {
        self.progress
            .get(&player)
            .map(|(dungeon, room)| DungeonProgress {
                dungeon: dungeon.clone(),
                room: room.clone(),
            })
    }

    fn dungeons_outside(&self, player: PlayerId, quality: Option<&str>) -> Vec<String> {
        self.outside_queries
            .borrow_mut()
            .push((player, quality.map(str::to_owned)));
        self.outside
            .get(&player)
            .map(|set| {
                set.iter()
                    .filter(|d| match quality {
                        None => true,
                        Some(q) => self.qualities.get(*d).is_some_and(|qs| qs.contains(q)),
                    })
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    fn dungeon_layout(&self, dungeon: &str) -> Option<DungeonLayout> {
        self.layouts.get(dungeon).map(|rs| DungeonLayout {
            dungeon: dungeon.to_owned(),
            rooms: rs
                .iter()
                .map(|(id, exits)| DungeonRoom {
                    id: id.clone(),
                    exits: exits.clone(),
                })
                .collect(),
        })
    }

    fn put_dungeon(&mut self, player: PlayerId, dungeon: &str, room: &str) {
        self.log.push(Call::PutDungeon(
            player,
            dungeon.to_owned(),
            room.to_owned(),
        ));
        if let Some(o) = self.outside.get_mut(&player) {
            o.remove(dungeon);
        }
        self.progress
            .insert(player, (dungeon.to_owned(), room.to_owned()));
    }

    fn move_venture_marker(&mut self, player: PlayerId, room: &str) {
        self.log.push(Call::MoveMarker(player, room.to_owned()));
        if let Some(p) = self.progress.get_mut(&player) {
            p.1 = room.to_owned();
        }
    }

    fn remove_dungeon_from_game(&mut self, player: PlayerId) {
        self.log.push(Call::RemoveDungeon(player));
        if let Some((dungeon, _)) = self.progress.remove(&player) {
            self.outside.entry(player).or_default().insert(dungeon);
        }
    }

    fn set_player_designation(
        &mut self,
        player: PlayerId,
        key: &str,
        to: Option<DesignationValue>,
    ) {
        self.log.push(Call::SetPlayerDesignation(
            player,
            key.to_owned(),
            to.clone(),
        ));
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
        self.log.push(Call::SetObjectDesignation(
            object,
            key.to_owned(),
            to.clone(),
        ));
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
        self.log.push(Call::Draw(player, count));
        Ok(())
    }

    fn record(&mut self, change: DesignationChange) {
        self.log.push(Call::Record(change));
    }
}

// ---------------------------------------------------------------------------------------------
// driving procedures that may ask
// ---------------------------------------------------------------------------------------------

/// The upper bound of questions one test run may ask.
pub const MAX_REQUESTS: usize = 32;

/// How a test answers a request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ans {
    /// Choose this string candidate (a dungeon or room id).
    Text(String),
    /// Choose this object.
    Object(ObjectId),
    /// Submit exactly this response.
    Raw(ChoiceResponse),
}

pub fn text(s: &str) -> Ans {
    Ans::Text(s.to_owned())
}

/// The string candidates a request offers, in the order offered (a `ChooseModes` label list or
/// a `ChooseOptionOrValue` text list).
pub fn string_candidates(req: &PendingChoiceRequest) -> Vec<String> {
    match &req.payload {
        ChoicePayload::ChooseModes { labels, .. } => labels.clone(),
        ChoicePayload::ChooseOptionOrValue {
            allowed: fineprint_core::choice::AllowedValues::Texts(t),
            ..
        } => t.clone(),
        other => panic!("expected a string choice, got {other:?}"),
    }
}

/// The object candidates of an OBJECTS request.
pub fn object_candidates(req: &PendingChoiceRequest) -> Vec<ObjectId> {
    match &req.payload {
        ChoicePayload::SelectObjectsFromZone { candidates } => candidates.clone(),
        other => panic!("expected an object choice, got {other:?}"),
    }
}

/// The response choosing the string `s` of `req`: the brief pins string answers (dungeon and
/// room ids) as `SubmitChoiceValue { Text }`, so that is the only form submitted.
pub fn text_response(_req: &PendingChoiceRequest, s: &str) -> ChoiceResponse {
    ChoiceResponse::SubmitChoiceValue {
        value: ChoiceValue::Text(s.to_owned()),
    }
}

fn response(req: &PendingChoiceRequest, a: &Ans) -> ChoiceResponse {
    match a {
        Ans::Text(s) => text_response(req, s),
        Ans::Object(o) => ChoiceResponse::SubmitObjectSelection { objects: vec![*o] },
        Ans::Raw(r) => r.clone(),
    }
}

/// The outcome of a procedure: its value or the error it ended with.
pub type Out<O> = Result<O, ChoiceError>;

/// The result of one driven run.
pub struct Run<O> {
    pub before: DHost,
    pub after: DHost,
    pub requests: Vec<PendingChoiceRequest>,
    pub out: Out<O>,
}

impl<O: std::fmt::Debug> Run<O> {
    /// Panics unless the procedure succeeded; returns its value.
    pub fn value(&self) -> &O {
        match &self.out {
            Ok(v) => v,
            Err(e) => panic!("expected success, got {e:?}"),
        }
    }

    /// The log entries this run added.
    pub fn calls(&self) -> Vec<Call> {
        self.after.log_since(self.before.log.len())
    }

    /// The `dungeons_outside` queries of this run.
    pub fn queries(&self) -> Vec<(PlayerId, Option<String>)> {
        self.after.queries()[self.before.queries().len()..].to_vec()
    }
}

/// Drives `proc_` on `base` through a `ChoiceSession`, answering the `i`-th request with
/// `answer(i, request)`. An `Interrupt::Error` becomes `out`.
pub fn drive_fn<O, F>(
    base: DHost,
    proc_: F,
    mut answer: impl FnMut(usize, &PendingChoiceRequest) -> Ans,
) -> Run<O>
where
    O: Clone + std::fmt::Debug,
    F: Fn(&mut DHost, &mut ChoiceContext<'_>) -> Result<O, Interrupt>,
{
    let before = base.clone();
    let wrapped = move |h: &mut DHost, c: &mut ChoiceContext<'_>| -> Result<Out<O>, Interrupt> {
        match proc_(h, c) {
            Ok(v) => Ok(Ok(v)),
            Err(Interrupt::Pending(p)) => Err(Interrupt::Pending(p)),
            Err(Interrupt::Error(e)) => Ok(Err(e)),
        }
    };
    let mut session = match ChoiceSession::start(base, wrapped) {
        Ok(s) => s,
        Err(e) => panic!("session start failed: {e:?}"),
    };
    let mut requests = Vec::new();
    while let Some(req) = session.pending().cloned() {
        assert!(requests.len() < MAX_REQUESTS, "too many requests");
        let a = answer(requests.len(), &req);
        let r = response(&req, &a);
        if let Err(e) = session.submit(req.request_id, r.clone()) {
            panic!("answer {r:?} to {req:?} rejected: {e:?}");
        }
        requests.push(req);
    }
    match session.status() {
        Status::Done { state, output } => Run {
            before,
            after: state.clone(),
            requests,
            out: output.clone(),
        },
        Status::Pending(_) => unreachable!("the loop ends only when done"),
    }
}

/// Drives `proc_` on `base`, answering the requests with `answers` in order (exactly that many
/// requests are expected).
pub fn drive<O, F>(base: DHost, proc_: F, answers: &[Ans]) -> Run<O>
where
    O: Clone + std::fmt::Debug,
    F: Fn(&mut DHost, &mut ChoiceContext<'_>) -> Result<O, Interrupt>,
{
    let r = drive_fn(base, proc_, |i, req| match answers.get(i) {
        Some(a) => a.clone(),
        None => panic!("unexpected request #{i}: {req:?}"),
    });
    assert_eq!(r.requests.len(), answers.len(), "number of requests");
    r
}

/// What happened when a test submitted a bad answer.
pub struct BadAnswer {
    /// The result of `ChoiceSession::submit` for the bad answer.
    pub submit: Result<(), ChoiceError>,
    /// The procedure's output and final state, if the session finished.
    pub done: Option<(Out<()>, DHost)>,
}

impl BadAnswer {
    /// The bad answer gave an error (rejected by the session, or the procedure failed).
    pub fn is_error(&self) -> bool {
        self.submit.is_err() || matches!(&self.done, Some((Err(_), _)))
    }
}

/// Starts `proc_` on `base`, answers the first requests with `answers`, then submits `bad` to
/// the next request.
pub fn submit_bad<F>(base: DHost, proc_: F, answers: &[Ans], bad: ChoiceResponse) -> BadAnswer
where
    F: Fn(&mut DHost, &mut ChoiceContext<'_>) -> Result<(), Interrupt>,
{
    let wrapped = move |h: &mut DHost, c: &mut ChoiceContext<'_>| -> Result<Out<()>, Interrupt> {
        match proc_(h, c) {
            Ok(v) => Ok(Ok(v)),
            Err(Interrupt::Pending(p)) => Err(Interrupt::Pending(p)),
            Err(Interrupt::Error(e)) => Ok(Err(e)),
        }
    };
    let mut session = ChoiceSession::start(base, wrapped).expect("session starts");
    for a in answers {
        let req = session.pending().cloned().expect("a request is pending");
        let r = response(&req, a);
        session
            .submit(req.request_id, r)
            .expect("good answer accepted");
    }
    let req = session.pending().cloned().expect("a request is pending");
    let submit = session.submit(req.request_id, bad);
    let done = match session.status() {
        Status::Pending(_) => None,
        Status::Done { state, output } => Some((output.clone(), state.clone())),
    };
    BadAnswer { submit, done }
}

/// Runs `venture(host, choices, ctx, player, quality)`.
pub fn venture_run(
    base: DHost,
    player: PlayerId,
    quality: Option<&str>,
    answers: &[Ans],
) -> Run<()> {
    let q = quality.map(str::to_owned);
    drive(
        base,
        move |h: &mut DHost, c: &mut ChoiceContext<'_>| {
            dz::venture(h, c, &EvalContext::new(player), player, q.as_deref())
        },
        answers,
    )
}

/// Runs `ring_tempts(host, choices, ctx, player)`.
pub fn tempt_run(base: DHost, player: PlayerId, answers: &[Ans]) -> Run<()> {
    drive(
        base,
        move |h: &mut DHost, c: &mut ChoiceContext<'_>| {
            dz::ring_tempts(h, c, &EvalContext::new(player), player)
        },
        answers,
    )
}

/// Runs `execute_designation_instruction(host, choices, ctx, instr)`.
pub fn instr_run(base: DHost, ctx: &EvalContext, instr: &Instruction, answers: &[Ans]) -> Run<()> {
    let ctx = ctx.clone();
    let instr = instr.clone();
    drive(
        base,
        move |h: &mut DHost, c: &mut ChoiceContext<'_>| {
            dz::execute_designation_instruction(h, c, &ctx, &instr)
        },
        answers,
    )
}

/// The procedure error message (`ChoiceError::Procedure`) of `out`; panics otherwise.
pub fn procedure_error<O: std::fmt::Debug>(out: &Out<O>) -> String {
    match out {
        Err(ChoiceError::Procedure(m)) => m.clone(),
        other => panic!("expected a ChoiceError::Procedure, got {other:?}"),
    }
}

// ---------------------------------------------------------------------------------------------
// builders
// ---------------------------------------------------------------------------------------------

pub fn set_designation(
    kind: &str,
    value: DslDesignationValue,
    to: Option<EventSubject>,
) -> Instruction {
    Instruction::SetDesignation {
        kind: kind.to_owned(),
        value,
        to,
    }
}

pub fn flag(b: bool) -> DslDesignationValue {
    DslDesignationValue::Flag(b)
}

pub fn name(s: &str) -> DslDesignationValue {
    DslDesignationValue::Name(s.to_owned())
}

/// `{"players": "ALL_PLAYERS"}`.
pub fn all_players() -> Option<EventSubject> {
    Some(EventSubject::Players(PlayerGroup::AllPlayers))
}

/// `{"players": "TEAMMATES"}` (empty without team formats).
pub fn teammates() -> Option<EventSubject> {
    Some(EventSubject::Players(PlayerGroup::Teammates))
}

/// `BOUND($x)` as an event subject.
pub fn bound_x() -> Option<EventSubject> {
    Some(EventSubject::Object(ObjectSelectorAST::Ref(
        ReferenceAST::Bound {
            var: "$x".to_owned(),
        },
    )))
}

/// A context for `controller` binding `$x` to `objects` (in the given order).
pub fn ctx_x(controller: PlayerId, objects: &[ObjectId]) -> EvalContext {
    let mut c = EvalContext::new(controller);
    c.bindings.insert(
        "$x".to_owned(),
        objects.iter().map(|o| Referent::Object(*o)).collect(),
    );
    c
}

pub fn increase_speed_i(player: PlayerSelectorAST, amount: Option<i64>) -> Instruction {
    Instruction::IncreaseSpeed {
        player,
        amount: amount.map(ValueExpressionAST::Literal),
    }
}

/// The expected sourceless trigger: `holder` bound as `"player"`, plus `extra` bindings.
pub fn expected_trigger(
    ability: SourcelessAbility,
    holder: PlayerId,
    controller: PlayerId,
    extra: &[(&str, PlayerId)],
) -> PendingTrigger {
    let mut bindings = BTreeMap::new();
    bindings.insert("player".to_owned(), EventField::Player(holder));
    for (k, p) in extra {
        bindings.insert((*k).to_owned(), EventField::Player(*p));
    }
    PendingTrigger {
        snapshot: None,
        occurrences: Vec::new(),
        origin: TriggerOrigin::Sourceless(ability),
        controller,
        source: None,
        ability_id: ability.ability_id().to_owned(),
        bindings,
        optional: false,
        responds_to_trigger: false,
        targets: Vec::new(),
        modes: None,
    }
}

/// A deterministic 64-bit LCG (fixed seed per test) for the generated property loops.
#[derive(Clone, Debug)]
pub struct Lcg(pub u64);

impl Lcg {
    pub fn step(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }

    pub fn below(&mut self, n: u64) -> u64 {
        self.step() % n.max(1)
    }
}
