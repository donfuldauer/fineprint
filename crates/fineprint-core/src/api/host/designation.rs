// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Player and game designations, including live dungeon progression (REQ-SUB-003).
use super::*;
use crate::designations::*;
use crate::interp::InterpEnv;
use crate::state::DesignationValue::{self, Flag, Int, Text};
use crate::triggers::{
    PendingTrigger, SourcelessTriggers, TriggerEvent, TriggerOrigin, WaitingTrigger,
};
use crate::zones::OutsidePool;
use fineprint_dsl::ability::{AbilityAST, EventKind};
use fineprint_dsl::card::LayoutBehavior;

pub(super) const PAIRED: &str = "PAIRED";
const ROOM: &str = "ventureMarker";
/// The first ability of the Ring emblem, which tells it from other emblems.
const RING_ABILITY: &str = "ring.1";

/// CR 701.54c. The first `unlocked` abilities of the Ring emblem.
fn ring_emblem(unlocked: u8) -> Result<Vec<AbilityAST>, Interrupt> {
    use serde_json::json;
    let bearer = json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[
        {"pred":"HAS_DESIGNATION","kind":RING_BEARER},
        {"pred":"CONTROLLED_BY","player":{"ref":"CONTROLLER"}}]});
    let blocker = json!({"ref":"BOUND","var":"$ringBlocker"});
    let one = json!({"LITERAL":1});
    let when = |id: &str, event, effect| {
        json!({"kind":"TRIGGERED","abilityId":id,"functionsIn":["COMMAND"],
            "trigger":{"mode":"EVENT","event":event},"effect":effect})
    };
    let all = [
        json!({"kind":"STATIC","abilityId":RING_ABILITY,"functionsIn":["COMMAND"],"effects":[
            {"type":"CHAR","layer":"4","affected":bearer,
                "modification":{"op":"ADD_TYPES","supertypes":["Legendary"]}},
            {"type":"RULE","kind":"EVASION","attackers":bearer,
                "blockedOnlyBy":{"zones":["BATTLEFIELD"],"pred":"POWER","cmp":"LE",
                    "value":{"ATTR":{"ref":"BOUND","var":super::combat::ATTACKER,"attr":"POWER"}}}}]}),
        when(
            "ring.2",
            json!({"kind":"ATTACKS","subject":bearer}),
            json!([{"op":"DRAW","player":{"ref":"CONTROLLER"},"count":one},
                {"op":"DISCARD","player":{"ref":"CONTROLLER"},"count":one}]),
        ),
        when(
            "ring.3",
            json!({"kind":"BECOMES_BLOCKED","subject":bearer,"batch":"EACH",
                "filters":{"by":{"pred":"IS_CREATURE"}},"bind":{"by":"$ringBlocker"}}),
            json!([{"op":"CREATE_DELAYED_TRIGGER","oneShot":true,"captures":{"$ringBlocker":blocker},
                "trigger":{"mode":"PHASE_STEP","step":"END_OF_COMBAT",
                    "whose":{"players":"ALL_PLAYERS"}},
                "effect":[{"op":"SACRIFICE","player":{"ref":"CONTROLLER_OF","of":blocker},
                    "selector":blocker,"count":one}]}]),
        ),
        when(
            "ring.4",
            json!({"kind":"DAMAGE_DEALT","subject":bearer,
                "filters":{"combat":true,"recipient":{"pred":"IS_PLAYER"}}}),
            json!([{"op":"LOSE_LIFE","player":{"ref":"EACH_OPPONENT"},"amount":{"LITERAL":3}}]),
        ),
    ];
    all.into_iter()
        .take(usize::from(unlocked))
        .map(|a| serde_json::from_value(a).map_err(|e| failure(e.to_string())))
        .collect()
}

impl World {
    /// CR 701.54c. The Ring emblem of `p` has as many abilities as `count` temptations unlock.
    fn unlock_ring_abilities(&mut self, p: PlayerId, count: i64) -> Result<(), Interrupt> {
        let emblem = self
            .zones
            .contents(ZoneId::Command)
            .into_iter()
            .find_map(|id| {
                let object = self.zones.object(id).filter(|o| o.owner == p)?;
                let face = self.defs.get(&object.card)?.faces.first()?;
                let first = face.abilities.first()?;
                (face.name.is_empty() && first.base().ability_id == RING_ABILITY)
                    .then(|| (object.card, face.clone()))
            });
        let Some((card, mut face)) = emblem else {
            return Ok(());
        };
        let unlocked = ring_abilities_unlocked(count);
        if face.abilities.len() != usize::from(unlocked) {
            face.abilities = ring_emblem(unlocked)?;
            let def = super::tokens::definition(LayoutBehavior::Normal, face, None)
                .map_err(Interrupt::Error)?;
            Arc::make_mut(&mut self.defs).insert(card, def);
        }
        Ok(())
    }

    // CR 702.95a–e. Save both original controller and partner incarnation in
    // the permanent designation. Changing control of BOTH also ends the pair.
    fn pair_link(&self, id: ObjectId) -> Option<(PlayerId, ObjectId)> {
        crate::layers::statics::pair_link(&self.permanents, id)
    }

    fn controlled_creature(&self, id: ObjectId, controller: PlayerId) -> bool {
        self.combat_object(id).is_some_and(|view| {
            view.controller == Some(controller)
                && view.characteristics.card_types.contains("Creature")
        })
    }

    // CR 702.95b, 702.95e, 702.26f. Never expose a one-sided or expired link.
    pub(super) fn paired_with(&self, id: ObjectId) -> Option<ObjectId> {
        let (controller, other) = self.pair_link(id)?;
        (other != id
            && self.pair_link(other) == Some((controller, id))
            && self.controlled_creature(id, controller)
            && self.controlled_creature(other, controller))
        .then_some(other)
    }

    // CR 702.95e. Recheck at the event or layer transition, before more
    // abilities can trigger or a later instruction can restore eligibility.
    pub(super) fn expire_pairs(&mut self) {
        for id in self.permanents.ids() {
            if self
                .permanents
                .get(id)
                .is_some_and(|p| p.designation(PAIRED).is_some())
                && self.paired_with(id).is_none()
            {
                self.set_object_designation(id, PAIRED, None);
            }
        }
    }

    // CR 702.95a–d, 608.2d. Resolution has already checked the intervening
    // condition and asked "may". Count is the number to choose, not a
    // truncation of the candidates. The bound entry keeps its exact identity.
    pub(super) fn pair_creatures(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        controller: PlayerId,
        source: ObjectId,
        trigger: &PendingTrigger,
        selector: &ObjectSelectorAST,
    ) -> Result<(), Interrupt> {
        let mut ctx = super::environment::context(controller, source);
        super::triggers::bind_fields(&mut ctx, &trigger.bindings);
        let mut all = selector.clone();
        if let ObjectSelectorAST::Filter(filter) = &mut all {
            filter.count = None;
        }
        let eligible = |id| {
            self.controlled_creature(id, controller)
                && self
                    .permanents
                    .get(id)
                    .is_some_and(|p| p.designation(PAIRED).is_none())
        };
        if !eligible(source) {
            return Ok(());
        }
        let candidates = crate::interp::select_objects(self, &ctx, &all)
            .map_err(broken)?
            .items
            .into_iter()
            .filter(|&id| id != source && eligible(id))
            .collect();
        let Some(other) = choose_object(choices, &ctx, controller, candidates, "CR 702.95a")?
        else {
            return Ok(());
        };
        for (id, partner) in [(source, other), (other, source)] {
            self.set_object_designation(
                id,
                PAIRED,
                Some(Text(format!("{}:{}", controller.get(), partner.get()))),
            );
        }
        self.refresh_counts()?;
        self.check_action()?;
        self.detect_events(&[source, other].map(|id| {
            TriggerEvent::new(vec![EventKind::DesignationGained]).with_object(Some(id), Some(id))
        }))
    }

    // CR-047: layout data is part of the definition hash and the session catalog.
    pub(in crate::api) fn dungeon_data(d: &CardDefinitionDSL) -> Option<DungeonLayout> {
        if d.layout != LayoutBehavior::Dungeon {
            return None;
        }
        let rooms = d
            .faces
            .first()?
            .abilities
            .iter()
            .find_map(|a| match a {
                AbilityAST::Keyword(k) if k.keyword == "DUNGEON_LAYOUT" => {
                    k.params.as_ref()?.get("rooms")
                }
                _ => None,
            })?
            .as_array()?
            .iter()
            .map(|r| {
                Some(DungeonRoom {
                    id: r.get("id")?.as_str()?.into(),
                    exits: r
                        .get("exits")?
                        .as_array()?
                        .iter()
                        .map(|v| v.as_str().map(str::to_owned))
                        .collect::<Option<_>>()?,
                })
            })
            .collect::<Option<Vec<_>>>()?;
        let data = DungeonLayout {
            dungeon: d.card_def_id.clone(),
            rooms,
        };
        data.validate().ok()?;
        Some(data)
    }

    fn active_dungeon(&self, p: PlayerId) -> Option<ObjectId> {
        self.zones
            .contents(ZoneId::Command)
            .into_iter()
            .find(|&id| {
                self.zones.object(id).is_some_and(|o| {
                    o.owner == p
                        && self
                            .defs
                            .get(&o.card)
                            .is_some_and(|d| d.layout == LayoutBehavior::Dungeon)
                })
            })
    }

    // CR 704.5t: wait both before and after APNAP placement.
    pub(super) fn refresh_dungeons(&mut self) {
        self.sba_env
            .bottommost_dungeons
            .retain(|&id| self.zones.object(id).is_some());
        self.sba_env.room_pending = self
            .sba_env
            .bottommost_dungeons
            .iter()
            .copied()
            .filter(|id| {
                self.play.waiting.iter().any(|(t, _)| t.source == Some(*id))
                    || self.play.stack.iter().any(|s| s.source == Some(*id))
            })
            .collect();
    }

    fn room_trigger(&mut self, player: PlayerId, room: &str) {
        let Some(source) = self.active_dungeon(player) else {
            return;
        };
        let Some(a) = self.face(source).and_then(|f| {
            f.abilities.iter().find_map(|a| match a {
                AbilityAST::Triggered(t) if t.base.ability_id == room => Some(t.clone()),
                _ => None,
            })
        }) else {
            return;
        };
        let waiting = WaitingTrigger {
            controller: player,
            source,
            ability_id: room.into(),
            look_back: None,
            event_indices: vec![],
            bindings: BTreeMap::new(),
        };
        let pending = PendingTrigger::from_waiting(waiting, &a, TriggerOrigin::Event);
        // CR 603.2d. It triggers once more for each rule that says so.
        for _ in 0..=self.extra_rooms(player) {
            self.play.waiting.push((pending.clone(), a.clone()));
        }
    }
    fn holder(&self, key: &str) -> Option<PlayerId> {
        self.game
            .turn_order()
            .iter()
            .copied()
            .find(|&p| self.flag(p, key))
    }
    fn exclusive(&mut self, key: &str, to: Option<PlayerId>) {
        if let Some(p) = self.holder(key) {
            self.set_player_designation(p, key, None);
        }
        if let Some(p) = to {
            self.set_player_designation(p, key, Some(Flag));
        }
    }
    fn flag(&self, p: PlayerId, key: &str) -> bool {
        self.game
            .player(p)
            .is_some_and(|s| s.designation(key).is_some())
    }
    fn designation_number(&self, p: PlayerId, key: &str) -> Option<i64> {
        match self.game.player(p)?.designation(key)? {
            Int(n) => Some(*n),
            _ => None,
        }
    }
}

impl World {
    /// CR 702.145b-g. What daybound and nightbound do as soon as it can happen, outside
    /// state-based actions: it becomes day or night while it is neither, and each permanent
    /// whose face belongs to the other designation transforms.
    pub(super) fn apply_daybound(
        &mut self,
        choices: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt> {
        use crate::effects::StateHost;
        const KEYWORD: &str = "DAYBOUND_AND_NIGHTBOUND";
        let printed = |d: &fineprint_dsl::card::CardDefinitionDSL| {
            d.faces.iter().any(|f| super::play::keyword(f, KEYWORD))
        };
        if self.play.hooks.assembling_entry || !self.defs.values().any(printed) {
            return Ok(());
        }
        // (permanent, whether its back face is up)
        let bound: Vec<(ObjectId, bool)> = self
            .permanents
            .ids()
            .into_iter()
            .filter_map(|id| {
                let p = self.permanents.get(id)?;
                (!p.status().face_down
                    && self
                        .combat_object(id)?
                        .characteristics
                        .abilities
                        .iter()
                        .any(|a| matches!(a, AbilityAST::Keyword(k) if k.keyword == KEYWORD)))
                .then_some((id, p.transformed))
            })
            .collect();
        if bound.is_empty() {
            return Ok(());
        }
        let daybound = bound.iter().any(|&(_, back)| !back);
        let nightbound = bound.iter().any(|&(_, back)| back);
        let to = daybound_nightbound_check(self.day_night(), daybound, nightbound, daybound);
        if to != self.day_night() {
            set_day_night_to(self, to)?;
        }
        for (id, back) in bound {
            // CR 702.145c, 702.145f, 701.27d.
            let turns = back == (to == DayNight::Day);
            if turns
                && self
                    .double_faced(id)
                    .is_some_and(|d| !d.other_face_is_instant_or_sorcery)
            {
                self.flip_face(id, false).map_err(Interrupt::Error)?;
                // CR 614.1e. What it does as it transforms, however it does.
                self.as_transformed(choices, id, false)?;
            }
        }
        self.check_action()
    }
}

impl DesignationHost for World {
    fn day_night(&self) -> DayNight {
        self.play.day_night.unwrap_or(DayNight::Neither)
    }
    fn day_night_prohibited(&self, to: DayNight) -> bool {
        to == DayNight::Night && self.night_banned()
    }
    fn set_day_night(&mut self, to: DayNight) {
        self.play.day_night = Some(to);
    }
    fn monarch(&self) -> Option<PlayerId> {
        self.holder(MONARCH)
    }
    fn may_become_monarch(&self, player: PlayerId) -> bool {
        !self.monarchy_prohibited(player)
    }
    fn may_venture(&self, player: PlayerId) -> bool {
        !self.venture_prohibited(player)
    }
    fn set_monarch(&mut self, to: Option<PlayerId>) {
        self.exclusive(MONARCH, to);
    }
    fn initiative(&self) -> Option<PlayerId> {
        self.holder(INITIATIVE)
    }
    fn set_initiative(&mut self, to: Option<PlayerId>) {
        self.exclusive(INITIATIVE, to);
    }
    fn speed(&self, p: PlayerId) -> Option<i64> {
        self.designation_number(p, "speed")
    }
    fn set_speed(&mut self, p: PlayerId, to: Option<i64>) {
        self.set_player_designation(p, "speed", to.map(Int));
    }
    fn last_speed_trigger_turn(&self, p: PlayerId) -> Option<u64> {
        self.play.speed_turn.get(&p).copied()
    }
    fn set_last_speed_trigger_turn(&mut self, p: PlayerId, turn: u64) {
        self.play.speed_turn.insert(p, turn);
    }
    fn ring_tempt_count(&self, p: PlayerId) -> i64 {
        self.designation_number(p, RING_TEMPT_COUNT)
            .unwrap_or_default()
    }
    fn set_ring_tempt_count(&mut self, p: PlayerId, n: i64) {
        self.set_player_designation(p, RING_TEMPT_COUNT, Some(Int(n)));
        if let Err(e) = self.unlock_ring_abilities(p, n) {
            self.play.error = Some(e);
        }
    }
    fn has_ring_emblem(&self, p: PlayerId) -> bool {
        self.flag(p, "ringEmblem")
    }
    fn give_ring_emblem(&mut self, p: PlayerId) {
        self.set_player_designation(p, "ringEmblem", Some(Flag));
        let given = ring_emblem(1).and_then(|abilities| self.give_emblems(&[p], &abilities));
        if let Err(e) = given {
            self.play.error = Some(e);
        }
    }
    fn ring_bearer(&self, p: PlayerId) -> Option<ObjectId> {
        self.permanents.ids().into_iter().find(|&id| {
            self.permanents
                .get(id)
                .is_some_and(|s| s.controller() == p && s.designation(RING_BEARER).is_some())
        })
    }
    fn set_ring_bearer(&mut self, p: PlayerId, to: Option<ObjectId>) {
        if let Some(id) = self.ring_bearer(p) {
            self.set_object_designation(id, RING_BEARER, None);
        }
        if let Some(id) = to {
            self.set_object_designation(id, RING_BEARER, Some(Flag));
        }
    }
    fn creatures_controlled(&self, p: PlayerId) -> Vec<ObjectId> {
        self.permanents
            .ids()
            .into_iter()
            .filter(|&id| {
                self.permanents
                    .get(id)
                    .is_some_and(|s| !s.status().phased_out)
                    && self.object(id).is_some_and(|s| {
                        s.controller == Some(p) && s.characteristics.card_types.contains("Creature")
                    })
            })
            .collect()
    }
    fn permanents_controlled(&self, p: PlayerId) -> i64 {
        self.permanents
            .ids()
            .into_iter()
            .filter(|&id| {
                self.permanents
                    .get(id)
                    .is_some_and(|s| !s.status().phased_out)
                    && self.live_controller(id) == Some(p)
            })
            .count()
            .try_into()
            .unwrap_or(i64::MAX)
    }
    fn has_citys_blessing(&self, p: PlayerId) -> bool {
        self.flag(p, CITYS_BLESSING)
    }
    fn set_citys_blessing(&mut self, p: PlayerId) {
        self.set_player_designation(p, CITYS_BLESSING, Some(Flag));
    }
    fn dungeon_progress(&self, p: PlayerId) -> Option<DungeonProgress> {
        let o = self.zones.object(self.active_dungeon(p)?)?;
        let Text(room) = self.game.player(p)?.designation(ROOM)? else {
            return None;
        };
        Some(DungeonProgress {
            dungeon: self.defs.get(&o.card)?.card_def_id.clone(),
            room: room.clone(),
        })
    }
    fn dungeons_outside(&self, p: PlayerId, q: Option<&str>) -> Vec<String> {
        let mut ids = self
            .zones
            .outside_cards(p, OutsidePool::Dungeon)
            .into_iter()
            .filter_map(|card| {
                let d = self.defs.get(&card)?;
                let f = d.faces.first()?;
                q.is_none_or(|quality| quality == f.name || f.subtypes.iter().any(|v| v == quality))
                    .then(|| d.card_def_id.clone())
            })
            .collect::<Vec<_>>();
        ids.sort();
        ids.dedup();
        ids
    }
    fn dungeon_layout(&self, id: &str) -> Option<DungeonLayout> {
        Self::dungeon_data(self.catalog.get(id)?)
    }
    fn put_dungeon(&mut self, p: PlayerId, dungeon: &str, room: &str) {
        let Some(card) = self
            .zones
            .outside_cards(p, OutsidePool::Dungeon)
            .into_iter()
            .find(|id| self.defs.get(id).is_some_and(|d| d.card_def_id == dungeon))
        else {
            self.play.error = Some(failure("missing dungeon".into()));
            return;
        };
        match self.zones.enter_from_outside(
            &mut self.ids,
            p,
            card,
            OutsidePool::Dungeon,
            MoveRequest::new(ZoneKind::Command),
        ) {
            Ok(id) => {
                if let Err(e) = self
                    .game
                    .stamp_object(id, crate::layers::StampReason::EntersZone)
                {
                    self.play.error = Some(failure(e.to_string()));
                }
                self.move_venture_marker(p, room);
            }
            Err(e) => self.play.error = Some(failure(e.to_string())),
        }
    }
    fn move_venture_marker(&mut self, p: PlayerId, room: &str) {
        self.set_player_designation(p, ROOM, Some(Text(room.into())));
        if let Some(id) = self.active_dungeon(p)
            && self
                .dungeon_progress(p)
                .and_then(|d| self.dungeon_layout(&d.dungeon))
                .is_some_and(|d| d.bottommost().is_some_and(|r| r.id == room))
        {
            self.sba_env.bottommost_dungeons.insert(id);
        }
    }
    fn remove_dungeon_from_game(&mut self, p: PlayerId) {
        if let Some(id) = self.active_dungeon(p) {
            if let Err(e) = self.zones.send_outside(id, OutsidePool::Dungeon) {
                self.play.error = Some(failure(e.to_string()));
                return;
            }
            self.set_player_designation(p, ROOM, None);
            self.refresh_dungeons();
        }
    }
    fn set_player_designation(&mut self, p: PlayerId, key: &str, to: Option<DesignationValue>) {
        if let Some(mut s) = self.game.player_mut(p) {
            if let Some(value) = to {
                s.set_designation(key, value);
            } else {
                s.clear_designation(key);
            }
        }
        if matches!(
            key,
            "EnduringStory"
                | "citysBlessing"
                | "completedDungeon"
                | "monarch"
                | "initiative"
                | "speed"
        ) && let Err(e) = self.refresh_counts()
        {
            self.play.error = Some(e);
        }
    }
    fn set_object_designation(&mut self, id: ObjectId, key: &str, to: Option<DesignationValue>) {
        // CR 101.2, 701.60a. A permanent that can't become suspected doesn't.
        if key == "Suspected"
            && to.is_some()
            && self
                .live_rules()
                .is_ok_and(|rules| self.banned_for(&rules, "SUSPECT", id))
        {
            return;
        }
        let result = if let Some(value) = to {
            // CR 701.37c. Store the actual announced value on this
            // incarnation, independent of counter replacements and removal.
            let value = match value {
                Text(marker) if key == "Monstrous" && marker == "X" => Int(self
                    .play
                    .hooks
                    .current
                    .as_ref()
                    .and_then(|c| c.x)
                    .unwrap_or(0)),
                other => other,
            };
            self.permanents.set_designation(id, key, value)
        } else {
            self.permanents.clear_designation(id, key).map(|_| ())
        };
        if let Err(e) = result {
            self.play.error = Some(failure(format!("{e:?}")));
        } else if matches!(
            key,
            "Monstrous"
                | "Renowned"
                | "Suspected"
                | "Harnessed"
                | "solved"
                | "class.level.2"
                | "class.level.3"
                | RING_BEARER
        ) && let Err(e) = self.refresh_counts()
        {
            self.play.error = Some(e);
        }
    }
    fn sourceless_mut(&mut self) -> &mut SourcelessTriggers {
        &mut self.play.sourceless
    }
    fn draw_cards(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        player: PlayerId,
        count: i64,
    ) -> Result<(), Interrupt> {
        for _ in 0..count {
            self.draw_card(player, choices)?;
        }
        Ok(())
    }
    fn record(&mut self, change: DesignationChange) {
        use DesignationChange::*;
        let gained = TriggerEvent::new(vec![EventKind::DesignationGained]);
        let named = |label: &str| {
            gained.clone().with_field(
                "kind",
                crate::triggers::EventField::Value(fineprint_dsl::ability::FilterValue::Name(
                    label.into(),
                )),
            )
        };
        let e = match change {
            Venture { player } => TriggerEvent::new(vec![EventKind::Venture]).with_player(player),
            DungeonEntered { player, room, .. } => {
                self.room_trigger(player, &room);
                return;
            }
            DungeonCompleted { player, dungeon } => {
                self.record_dungeon(player, &dungeon);
                self.set_player_designation(player, "completedDungeon", Some(Flag));
                // CR 309. A second completion is its own event even
                // though the persistent designation was already set.
                TriggerEvent::new(vec![EventKind::DungeonCompleted]).with_player(player)
            }
            Monarch { to, .. } => {
                // CR 610.3. What lasted until then ends now.
                if let Err(e) = self.fire_hooks(crate::effects::TurnEvent::BecameMonarch(to)) {
                    self.play.error = Some(e);
                }
                named("Monarch").with_player(to)
            }
            InitiativeTaken { to, .. } => {
                if let Some(t) = self.play.sourceless.fire(
                    to,
                    to,
                    crate::triggers::SourcelessAbility::InitiativeTaken,
                ) {
                    self.play.inherent.push(t);
                }
                named("InitiativeTaken").with_player(to)
            }
            RingBearer { player, object } => named("RingBearer")
                .with_player(player)
                .with_object(Some(object), Some(object)),
            SpeedChanged { player, .. } => named("SpeedChanged").with_player(player),
            RingTempted { player, .. } => named("RingTempted").with_player(player),
            CitysBlessing { player } => named("CitysBlessing").with_player(player),
            DayNight { from, to } => {
                use crate::designations::DayNight::{Day, Night};
                let flag = |value| {
                    crate::triggers::EventField::Value(fineprint_dsl::ability::FilterValue::Bool(
                        value,
                    ))
                };
                // CR 732.1a. Becoming day from neither is not a switch.
                named("DayNight")
                    .with_field(
                        "transition",
                        flag(matches!((from, to), (Day, Night) | (Night, Day))),
                    )
                    .with_field("toNight", flag(to == Night))
            }
            Other { value: None, .. } => return,
            Other { subject, key, .. } => {
                let mut event = match subject {
                    DesignationSubject::Object(id) => gained.with_object(Some(id), Some(id)),
                    DesignationSubject::Player(p) => gained.with_player(p),
                };
                event.fields.insert(
                    "kind".into(),
                    crate::triggers::EventField::Value(fineprint_dsl::ability::FilterValue::Name(
                        key,
                    )),
                );
                event
            }
        };
        if let Err(e) = self.detect_events(&[e]) {
            self.play.error = Some(e);
        }
    }
}

impl World {
    // CR 726.2, 727.2, 702.179d. These use the same APNAP placement as
    // printed triggers, but have no battlefield source to rediscover.
    pub(super) fn designation_events(&mut self, before: &World, events: &[TriggerEvent]) {
        use crate::triggers::EventField;
        use fineprint_dsl::ability::FilterValue;
        self.expire_pairs();
        let mut combat: BTreeMap<PlayerId, Vec<PlayerId>> = BTreeMap::new();
        for e in events {
            // CR 702.179d, 805.4a. Each member of the active team has its own ability, and
            // a teammate is no opponent.
            if e.kinds.contains(&EventKind::LifeLost)
                && let Some(active) = self.active_player()
                && let Some(loser) = e.subject_player
            {
                for p in crate::format::paired::members(&self.game, active) {
                    if crate::casting::CastState::are_opponents(self, p, loser)
                        && let Some(t) = speed_trigger(self, p)
                    {
                        self.play.inherent.push(t);
                    }
                }
            }
            if e.kinds.contains(&EventKind::DamageDealt)
                && e.fields.get("combat") == Some(&EventField::Value(FilterValue::Bool(true)))
                && let Some(EventField::Player(p)) = e.fields.get("recipient")
                && let Some(source) = e.subject_pre
                && let Some(card) = before.object(source).or_else(|| self.lki(source))
                && card.characteristics.card_types.contains("Creature")
                && let Some(controller) = card.controller
            {
                combat.entry(*p).or_default().push(controller);
            }
        }
        for (damaged, players) in combat {
            let monarch = monarch_combat_damage_triggers(self, damaged, &players);
            let initiative = initiative_combat_damage_triggers(self, damaged, &players);
            self.play.inherent.extend(monarch);
            self.play.inherent.extend(initiative);
        }
    }

    pub(super) fn resolve_designation(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        t: &PendingTrigger,
    ) -> Result<(), Interrupt> {
        use crate::triggers::{EventField, SourcelessAbility::*};
        let p = t.controller;
        let TriggerOrigin::Sourceless(ability) = t.origin else {
            return Ok(());
        };
        match ability {
            Travel => self.travel(false)?,
            MonarchEndStep => resolve_monarch_end_step(self, choices, p)?,
            InitiativeUpkeep | InitiativeTaken => {
                resolve_initiative_venture(self, choices, &crate::interp::EvalContext::new(p), p)?
            }
            Speed => {
                resolve_speed_trigger(self, p);
            }
            MonarchCombatDamage | InitiativeCombatDamage => {
                let Some(EventField::Player(taker)) = t.bindings.get("creatureController") else {
                    return Err(failure("missing combat controller".into()));
                };
                if ability == MonarchCombatDamage {
                    resolve_monarch_combat_damage(self, *taker);
                } else {
                    resolve_initiative_combat_damage(self, *taker);
                }
            }
            // CR 603.4. The number of counters is read, and checked, on resolution.
            RadCounters => crate::effects::resolve_rad_counters(self, choices, p)?,
        }
        self.check_action()
    }
}
