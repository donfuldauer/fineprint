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

const ROOM: &str = "ventureMarker";

impl World {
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
        self.play.waiting.push((
            PendingTrigger::from_waiting(waiting, &a, TriggerOrigin::Event),
            a,
        ));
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

impl DesignationHost for World {
    fn day_night(&self) -> DayNight {
        self.play.day_night.unwrap_or(DayNight::Neither)
    }
    fn set_day_night(&mut self, to: DayNight) {
        self.play.day_night = Some(to);
    }
    fn monarch(&self) -> Option<PlayerId> {
        self.holder(MONARCH)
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
    }
    fn has_ring_emblem(&self, p: PlayerId) -> bool {
        self.flag(p, "ringEmblem")
    }
    fn give_ring_emblem(&mut self, p: PlayerId) {
        self.set_player_designation(p, "ringEmblem", Some(Flag));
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
                    .is_some_and(|s| s.controller() == p && !s.status().phased_out)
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
    }
    fn set_object_designation(&mut self, id: ObjectId, key: &str, to: Option<DesignationValue>) {
        let result = if let Some(value) = to {
            self.permanents.set_designation(id, key, value)
        } else {
            self.permanents.clear_designation(id, key).map(|_| ())
        };
        if let Err(e) = result {
            self.play.error = Some(failure(format!("{e:?}")));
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
        let e = match change {
            Venture { player } => TriggerEvent::new(vec![EventKind::Venture]).with_player(player),
            DungeonEntered { player, room, .. } => {
                self.room_trigger(player, &room);
                return;
            }
            DungeonCompleted { player, .. } => {
                self.set_player_designation(player, "completedDungeon", Some(Flag));
                return;
            }
            Monarch { to, .. } => gained.with_player(to),
            InitiativeTaken { to, .. } => {
                if let Some(t) = self.play.sourceless.fire(
                    to,
                    to,
                    crate::triggers::SourcelessAbility::InitiativeTaken,
                ) {
                    self.play.inherent.push(t);
                }
                gained.with_player(to)
            }
            RingBearer { player, object } => gained
                .with_player(player)
                .with_object(Some(object), Some(object)),
            SpeedChanged { player, .. } | RingTempted { player, .. } | CitysBlessing { player } => {
                gained.with_player(player)
            }
            DayNight { .. } => gained,
            Other { value: None, .. } => return,
            Other {
                subject: DesignationSubject::Object(id),
                ..
            } => gained.with_object(Some(id), Some(id)),
            Other {
                subject: DesignationSubject::Player(p),
                ..
            } => gained.with_player(p),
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
        let mut combat: BTreeMap<PlayerId, Vec<PlayerId>> = BTreeMap::new();
        for e in events {
            if e.kinds.contains(&EventKind::LifeLost)
                && let Some(active) = self.active_player()
                && e.subject_player.is_some_and(|p| p != active)
                && let Some(t) = speed_trigger(self, active)
            {
                self.play.inherent.push(t);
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
            Planeswalk => self.planeswalk(false)?,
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
            RadCounters => return Err(failure("unexpected rad registration".into())),
        }
        self.check_action()
    }
}
