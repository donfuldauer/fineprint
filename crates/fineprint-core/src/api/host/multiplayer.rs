// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Live multiplayer rules, REQ-FMT-001 and REQ-FMT-003.
use super::*;

impl World {
    /// CR 801.16. Players who draw leave without being counted as losers.
    pub(super) fn exit_loop_group(&mut self, first: u64) -> bool {
        if self.play.involved.is_empty() {
            return false;
        }
        let still_in: Vec<_> = self
            .game
            .turn_order()
            .iter()
            .copied()
            .filter(|&p| !self.has_lost(p))
            .collect();
        let exiting: Vec<_> = still_in
            .iter()
            .copied()
            .filter(|&p| {
                self.play
                    .involved
                    .iter()
                    .any(|(&source, &step)| step >= first && self.influence(source, p))
            })
            .collect();
        if exiting.is_empty() || exiting.len() == still_in.len() {
            return false;
        }
        for player in exiting {
            self.play.drawn.insert(player);
            if let Some(mut state) = self.game.player_mut(player) {
                state.set_designation(LOST_THE_GAME, crate::state::DesignationValue::Flag);
            }
        }
        self.play.involved.clear();
        if let Err(e) = self
            .departures()
            .and_then(|()| self.return_exiled_unprompted())
        {
            self.play.error = Some(e);
        }
        self.check_game_over();
        true
    }

    /// CR 800.4b-d, 801.10 and 801.13a. Check the final event after live
    /// redirections as well as the original instruction.
    pub(super) fn effect_in_scope(&self, event: &GameEvent) -> bool {
        use crate::events::{CounterTarget, DamageTarget};
        let source = self.play.hooks.current.as_ref().map(|c| c.controller);
        let in_game = |p| !self.has_lost(p);
        let seat = |p| source.map_or_else(|| in_game(p), |s| self.influence(s, p));
        let object = |id| {
            self.zones.object(id).is_none_or(|o| {
                seat(self.live_controller(id).unwrap_or(o.controller))
                    || self.sba_env.battle_protector(id).is_some_and(seat)
            })
        };
        match *event {
            GameEvent::CreateToken {
                owner, controller, ..
            } => seat(owner) && controller.is_none_or(seat),
            GameEvent::ZoneChange {
                object: id,
                request,
                ..
            } => object(id) && request.controller.is_none_or(seat),
            GameEvent::Damage {
                target: DamageTarget::Player(player),
                ..
            }
            | GameEvent::LifeChange { player, .. }
            | GameEvent::Draw { player }
            | GameEvent::AddCounters {
                target: CounterTarget::Player(player),
                ..
            }
            | GameEvent::RemoveCounters {
                target: CounterTarget::Player(player),
                ..
            } => seat(player),
            GameEvent::AddCounters {
                target: CounterTarget::Object(id),
                ..
            }
            | GameEvent::RemoveCounters {
                target: CounterTarget::Object(id),
                ..
            }
            | GameEvent::Damage {
                target: DamageTarget::Object(id),
                ..
            }
            | GameEvent::Tap { object: id }
            | GameEvent::Untap { object: id }
            | GameEvent::TurnFaceUp { object: id }
            | GameEvent::TurnFaceDown { object: id } => object(id),
            GameEvent::BecomeCopy { object: id, copied } => object(id) && object(copied),
            GameEvent::Attach { attachment, target } => {
                object(attachment)
                    && match target {
                        AttachTarget::Player(p) => seat(p),
                        AttachTarget::Permanent(id) | AttachTarget::Card(id) => object(id),
                    }
            }
            _ => true,
        }
    }

    /// REQ-API-002, REQ-FMT-003. CR 104.1, 104.2a-b, 104.3e, 104.3h,
    /// 104.4a, 801.14, 810.8a. A direct victory is distinct from defeating
    /// opponents. An effect that causes losses marks all affected seats
    /// before observing any departures or determining the surviving team.
    pub(super) fn result_effect(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        win: bool,
        mut players: Vec<PlayerId>,
    ) -> Result<(), Interrupt> {
        use crate::format::paired;
        use std::collections::BTreeSet;
        if self.game_over.is_some() {
            return Ok(());
        }
        players.retain(|&p| !self.has_lost(p));
        if win {
            let Some(&winner) = players.first() else {
                return Ok(());
            };
            if self.win_prohibited(winner)?
                || (if let Some(partner) = paired::partner(&self.game, winner) {
                    self.win_prohibited(partner)?
                } else {
                    false
                })
            {
                return Ok(());
            }
            if self.limited_influence(winner).is_none() {
                let winners = paired::members(&self.game, winner).collect();
                let losers = self
                    .game
                    .turn_order()
                    .iter()
                    .copied()
                    .filter(|p| self.has_lost(*p) && !self.play.drawn.contains(p))
                    .collect();
                self.finish_loss(winners, losers, GameOverReason::Effect);
                return Ok(());
            }
            players = self
                .game
                .turn_order()
                .iter()
                .copied()
                .filter(|&p| !paired::allied(&self.game, winner, p) && self.influence(winner, p))
                .collect();
        }
        let immune = self.loss_immunity()?;
        let mut lost = BTreeSet::new();
        for player in players {
            let mate = paired::partner(&self.game, player);
            if !immune.contains(&player) && mate.is_none_or(|p| !immune.contains(&p)) {
                lost.insert(player);
                lost.extend(mate);
            }
        }
        // CR 614.6. Something else happens instead, after the losses that aren't replaced.
        let mut instead = Vec::new();
        lost.retain(|&p| {
            let found = self.loss_followup(p);
            let replaced = found.is_some();
            instead.extend(found.flatten());
            !replaced
        });
        if lost.is_empty() {
            return self.finish_instead(choices, instead);
        }
        for &player in &lost {
            if let Some(mut seat) = self.game.player_mut(player) {
                seat.set_designation(LOST_THE_GAME, crate::state::DesignationValue::Flag);
            }
        }
        if self.game.player_count() > 2 && !paired::enabled(&self.format) {
            self.departures()?;
        } else {
            for player in lost {
                self.publish_loss(player);
            }
        }
        self.check_result_after_losses(GameOverReason::Effect);
        if self.game_over.is_none() {
            self.return_exiled_unprompted()?;
            self.finish_instead(choices, instead)?;
        }
        Ok(())
    }

    pub(super) fn apply_nested_losses(&mut self, index: u64) -> Result<(), Interrupt> {
        while let Some(&(at, seat)) = self.play.nested_departures.first() {
            if at > index {
                break;
            }
            self.play.nested_departures.remove(0);
            if !self.has_lost(seat) {
                self.lose_seat(seat)?;
            }
        }
        Ok(())
    }
    pub(super) fn limited_influence(&self, player: PlayerId) -> Option<u32> {
        self.format
            .players
            .seat_ranges
            .get(player.get().saturating_sub(1) as usize)
            .copied()
            .unwrap_or(self.format.players.range_of_influence)
    }

    /// CR 801.2c. A departure does not shorten distances until the next turn.
    pub(super) fn influence(&self, source: PlayerId, other: PlayerId) -> bool {
        let order = if self.play.seats_at_turn_start.is_empty() {
            self.game.turn_order()
        } else {
            &self.play.seats_at_turn_start
        };
        !self.has_lost(other)
            && crate::format::leave::within(order, source, other, self.limited_influence(source))
    }
}

/// CR 603.6c. A permanent that leaves the game leaves the battlefield for no other zone, so the
/// event has no `to` field and is neither a death nor an exile.
fn left_the_game(id: ObjectId) -> crate::triggers::TriggerEvent {
    use fineprint_dsl::ability::{EventKind, FilterValue};
    crate::triggers::TriggerEvent::new(vec![EventKind::ZoneChange, EventKind::LeavesBattlefield])
        .with_object(Some(id), None)
        .with_field(
            "from",
            crate::triggers::EventField::Value(FilterValue::Zone(
                fineprint_dsl::expr::Zone::Battlefield,
            )),
        )
}

impl World {
    /// CR 800.4a-d. Lost designations for simultaneous departures have already
    /// been installed. Removed permanents leave the battlefield but enter no other zone. End what
    /// lasts until one of them leaves the battlefield; the caller returns the exiled cards.
    pub(super) fn departures(&mut self) -> Result<(), Interrupt> {
        let seats = self.game.turn_order().to_vec();
        // CR 603.10a. The board just before the departures, with those players still in the game.
        let mut before = self.clone();
        for &p in &seats {
            if !self.play.departed.contains(&p)
                && let Some(mut state) = before.game.player_mut(p)
            {
                state.clear_designation(LOST_THE_GAME);
            }
        }
        // CR 800.4i. Snapshot simultaneous departures on the same board.
        for &p in &seats {
            if self.has_lost(p) && !self.play.departed.contains(&p) {
                self.disclose_faces(Some(p));
                self.remember_departing_player(p);
            }
        }
        let mut left = Vec::new();
        let mut losers = Vec::new();
        let mut unattached = Vec::new();
        for &p in &seats {
            if !self.has_lost(p) || !self.play.departed.insert(p) {
                continue;
            }
            if !self.play.drawn.contains(&p) {
                self.publish_loss(p);
                losers.push(p);
            }
            let active = self.game.turn().active_player().unwrap_or(p);
            let at = seats.iter().position(|&x| x == active).unwrap_or_default();
            let next: Vec<_> = seats
                .iter()
                .cycle()
                .skip(at)
                .take(seats.len())
                .copied()
                .filter(|&x| !self.has_lost(x))
                .collect();
            // CR 727.4. World::record already queues the inherent trigger
            // when the successor takes the initiative.
            crate::designations::player::transfer_on_exit(self, p, &next, |_| true);
            self.planar_departure(p, next.first().copied())?;
            self.play.control.player_left(p);
            self.play.pools.remove(&p);
            let owned: Vec<_> = self
                .zones
                .all_object_ids()
                .into_iter()
                .filter(|&id| self.zones.object(id).is_some_and(|o| o.owner == p))
                .collect();
            self.record_agendas(p);
            self.remember_departing_permanents(&before, &owned)?;
            for id in owned {
                self.pop_entry(id);
                let host = AttachTarget::Card(id);
                let links = self.permanents.attachments_of(host);
                self.end_links(
                    links.into_iter().map(|a| (a, host)).collect(),
                    &mut unattached,
                )?;
                if let Some(permanent) = self.permanents.get(id) {
                    left.push((id, permanent.status().phased_out));
                    let own = self.permanents.attached_to(id).map(|host| (id, host));
                    let host = AttachTarget::Permanent(id);
                    let others = self.permanents.attachments_of(host);
                    let links = own.into_iter().chain(others.into_iter().map(|a| (a, host)));
                    self.end_links(links.collect(), &mut unattached)?;
                    self.permanents
                        .leave(id)
                        .map_err(|e| failure(format!("departure: {e:?}")))?;
                }
                self.zones
                    .cease_to_exist(id)
                    .map_err(|e| failure(format!("departure: {e:?}")))?;
            }
            // CR 701.3d. What was attached to the player is not when that player leaves.
            let host = AttachTarget::Player(p);
            let links = self.permanents.attachments_of(host);
            self.end_links(
                links.into_iter().map(|a| (a, host)).collect(),
                &mut unattached,
            )?;
            self.expire_flow(None)?;
            let abilities: Vec<_> = self
                .play
                .stack
                .iter()
                .filter(|e| e.controller == p && self.zones.object(e.id).is_none())
                .map(|e| e.id)
                .collect();
            for id in abilities {
                self.pop_entry(id);
            }
            self.play.waiting.retain(|(t, _)| t.controller != p);
            self.play.inherent.retain(|t| t.controller != p);
            // CR 800.4d. What would trigger later never reaches the stack either.
            self.play.hooks.flow.delayed.player_left(p);
            self.play.delayed_costs.retain(|_, (by, _)| *by != p);
            for id in self.zones.all_object_ids() {
                let controller = self
                    .live_controller(id)
                    .or_else(|| self.zones.object(id)?.rules_controller());
                if controller == Some(p) {
                    self.pop_entry(id);
                    self.move_card(
                        id,
                        ZoneKind::Exile,
                        None,
                        crate::events::ZoneChangeCause::Exile,
                    )?;
                }
            }
        }
        // CR 611.3a. Static counts read neither the players who left nor their objects.
        self.refresh_statics(&[])?;
        // CR 603.6c, 610.3d. The simultaneous departures are one event. CR 702.26k: a phased-out
        // permanent triggers nothing.
        // CR 608.2h. The permanents that a player who lost controlled, as they last were.
        let mut theirs = BTreeMap::new();
        if self.asks_for(&["PLAYER_LOST"]) && self.asks_for(&["controlled"]) {
            for &p in &losers {
                let mut ids = before.permanents.ids();
                ids.retain(|&id| before.live_controller(id) == Some(p));
                theirs.insert(p, ids);
            }
        }
        let events: Vec<_> =
            left.iter()
                .filter(|(_, phased_out)| !phased_out)
                .map(|&(id, _)| left_the_game(id))
                // CR 603.10c, 701.3d.
                .chain(unattached.iter().map(crate::triggers::unattached_event))
                // CR 603.10f, 104.3a. Conceding is a loss too.
                .chain(losers.into_iter().map(|p| {
                    let kind = fineprint_dsl::ability::EventKind::PlayerLost;
                    let event = crate::triggers::TriggerEvent::new(vec![kind]).with_player(p);
                    match theirs.remove(&p) {
                        Some(ids) => event
                            .with_field("controlled", crate::triggers::EventField::Objects(ids)),
                        None => event,
                    }
                }))
                .collect();
        if !events.is_empty() && !self.play.suppress_triggers {
            self.observe(&before, &events)?;
            // CR 800.4d.
            let departed = &self.play.departed;
            self.play
                .waiting
                .retain(|(t, _)| !departed.contains(&t.controller));
        }
        for (id, phased_out) in left {
            let event = crate::effects::TurnEvent::LeftBattlefield(id);
            if phased_out {
                // CR 702.26f, 702.26k. It does not leave the battlefield, but
                // nothing can last for as long as it stays there.
                self.expire_grants_and_shields(|h| crate::effects::hook_expires(h, &event));
            } else {
                self.fire_hooks(event)?;
            }
        }
        self.play.knowledge.prune_reveals(&self.zones);
        self.prune_keyword_links();
        Ok(())
    }
    /// CR 701.3d, 800.4a. Ends the attachment `links` of a departure, each with its host, and
    /// reports them. CR 702.26k: a link of a phased-out permanent ends in silence.
    fn end_links(
        &mut self,
        links: Vec<(ObjectId, AttachTarget)>,
        unattached: &mut Vec<crate::events::UnattachRecord>,
    ) -> Result<(), Interrupt> {
        let phased_out = |w: &World, id| {
            let permanent = w.permanents.get(id);
            permanent.is_some_and(|p| p.status().phased_out)
        };
        for (attachment, host) in links {
            self.permanents
                .detach(attachment)
                .map_err(|e| failure(format!("departure: {e:?}")))?;
            if phased_out(self, attachment)
                || matches!(host, AttachTarget::Permanent(id) if phased_out(self, id))
            {
                continue;
            }
            self.publish(crate::view::OmniscientEvent::AttachmentChanged {
                attachment,
                from: Some(crate::api::domain::attachment(host)),
                to: None,
            });
            unattached.push(crate::events::UnattachRecord { attachment, host });
        }
        Ok(())
    }

    /// CR 608.2h. Keep the last known information of the phased-in permanents among `owned` from
    /// `before` the departures (CR 704.8: nothing that left with them has changed them yet).
    fn remember_departing_permanents(
        &mut self,
        before: &World,
        owned: &[ObjectId],
    ) -> Result<(), Interrupt> {
        let board = Board::of(before);
        let env = GameEnvironment::new(&before.game, &board);
        let provider = LayeredProvider::new(before.game.effects(), &env);
        for &id in owned {
            if before
                .permanents
                .get(id)
                .is_some_and(|p| !p.status().phased_out)
            {
                // No zone receives the object. Any destination but its own makes it a departure.
                crate::memory::capture_lki_on_move(
                    &before.zones,
                    &before.permanents,
                    &before.memories,
                    &provider,
                    &mut self.lki,
                    id,
                    &MoveRequest::new(ZoneKind::Exile),
                )
                .map_err(|e| failure(format!("departure: {e:?}")))?;
            }
        }
        Ok(())
    }

    // CR 708.9. Snapshot the identities before removing records, including
    // hidden components under a face-up top. No move or turn-up event occurs.
    pub(super) fn disclose_faces(&mut self, owner: Option<PlayerId>) {
        if let Some(p) = owner {
            if self.zones.players().contains(&p) {
                self.play
                    .knowledge
                    .on_player_leaves(&self.zones, p)
                    .expect("registered player");
            }
        } else {
            self.play.knowledge.on_game_end(&self.zones);
        }
        for zone in [ZoneId::Battlefield, ZoneId::Stack] {
            for object in self.zones.contents(zone) {
                let Some(record) = self.zones.object(object).copied() else {
                    continue;
                };
                if owner.is_some_and(|p| p != record.owner) {
                    continue;
                }
                for card in self.parts(object) {
                    let hidden = self
                        .permanents
                        .get(object)
                        .filter(|p| !p.components.is_empty())
                        .map_or(record.face_down, |p| p.hidden_parts.contains(&card));
                    if hidden && let Some(def) = self.defs.get(&card) {
                        self.publish(crate::view::OmniscientEvent::FaceDownRevealed {
                            object,
                            card_def_id: def.card_def_id.clone(),
                        });
                    }
                }
            }
        }
    }

    pub(super) fn publish_loss(&mut self, player: PlayerId) {
        self.publish(crate::view::OmniscientEvent::PlayerLeftGame {
            player,
            reason: crate::view::PlayerLeftReason::LostTheGame,
        });
    }
    pub(in crate::api) fn eliminated(&self, p: PlayerId) -> bool {
        self.has_lost(p)
    }
    pub(in crate::api) fn lose_seat(&mut self, p: PlayerId) -> Result<(), Interrupt> {
        if let Some(mut state) = self.game.player_mut(p) {
            state.set_designation(LOST_THE_GAME, crate::state::DesignationValue::Flag);
        }
        self.departures()?;
        self.return_exiled_unprompted()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::host::host_tests::world;
    use crate::api::test_support::{P1, P2};
    use crate::designations::{DesignationHost, become_monarch, take_initiative};
    use crate::interp::InterpEnv;

    #[test]
    fn req_fmt_001_003_sub_003_departure() {
        let (mut w, _) = world(0, 0);
        let third = w.game.add_player(20).expect("third");
        let fourth = w.game.add_player(20).expect("fourth");
        Arc::make_mut(&mut w.format).players.seat_ranges = vec![Some(1), None, None, Some(1)];
        w.game.set_active_player(Some(P1)).expect("active");
        w.play.seats_at_turn_start = w.game.turn_order().to_vec();
        assert!(w.influence(P1, fourth));
        assert!(!w.influence(P1, third));
        assert!(w.influence(third, P1));
        become_monarch(&mut w, P2);
        take_initiative(&mut w, P2);
        w.lose_seat(P2).expect("exit");
        assert_eq!(w.monarch(), Some(P1));
        assert_eq!(w.initiative(), Some(P1));
        assert_eq!(w.play.inherent.len(), 1);
        assert!(!w.influence(P1, third));
        w.lose_seat(P1).expect("active exit");
        assert_eq!(w.monarch(), Some(third));
        assert_eq!(w.initiative(), Some(third));
        assert!(!w.zones.all_object_ids().iter().any(|&id| {
            w.zones
                .object(id)
                .is_some_and(|o| o.owner == P1 || o.owner == P2)
        }));
    }

    /// REQ-FMT-001, REQ-FMT-003. Only the involved controller and its
    /// neighbours draw. The earlier controller was outside the loop.
    #[test]
    // CR 104.4f.
    fn req_fmt_001_departure_limited_loop() {
        let (mut w, _) = world(0, 0);
        for _ in 0..3 {
            w.game.add_player(20).unwrap();
        }
        Arc::make_mut(&mut w.format).players.range_of_influence = Some(1);
        w.play.involved.insert(P1, 4);
        w.play.involved.insert(PlayerId::new(3), 1);
        assert!(w.exit_loop_group(2));
        assert!(w.game_over.is_none());
        assert_eq!(
            w.play.drawn.into_iter().collect::<Vec<_>>(),
            vec![P1, P2, PlayerId::new(5)]
        );
    }

    /// Schedules the return of the first card of P2's library, now in exile, for the moment
    /// `jail` leaves the battlefield.
    fn exile_until(w: &mut World, jail: ObjectId) -> CardId {
        let card = w.library(P2)[0];
        let physical = w.zones.object(card).unwrap().card;
        let object = w
            .move_card(
                card,
                ZoneKind::Exile,
                None,
                crate::events::ZoneChangeCause::Exile,
            )
            .unwrap();
        w.play.hooks.returns.push((
            crate::effects::ExileReturn {
                object,
                owner: P2,
                return_to: ZoneKind::Battlefield,
                source: Some(jail),
                face_down: false,
            },
            crate::effects::ExpiryHook::SourceLeavesBattlefield(jail),
        ));
        physical
    }

    /// REQ-FMT-003, REQ-DSL-010. CR 603.6c, 610.3, 611.2b, 702.26k. What lasts while a
    /// permanent is on the battlefield ends with its owner's departure. A phased-out one does
    /// not leave the battlefield, so it returns no card.
    #[test]
    fn req_fmt_003_departure_ends_source_durations() {
        use crate::effects::{ExpiryHook, PlayPermission};
        for phased_out in [false, true] {
            let (mut w, jail) = world(5, 0);
            w.game.add_player(20).expect("third");
            let card = exile_until(&mut w, jail);
            let hook = ExpiryHook::SourceLeavesBattlefield(jail);
            let grant = |object| PlayPermission {
                limit: None,
                object,
                who: P2,
                source: Some(jail),
                granted_by: P1,
                also_as: None,
                exile_on_graveyard: false,
                until_next_grant: false,
                enters_tapped: false,
                only_if: None,
            };
            let kept = w.library(P2)[0];
            w.play.hooks.grants = vec![
                (grant(kept), hook.clone()),
                (grant(kept), ExpiryHook::Never),
            ];
            w.play.hooks.shields = vec![(fineprint_base::ids::EffectId::new(900), hook)];
            w.permanents.set_phased_out(jail, phased_out).unwrap();
            w.lose_seat(P1).expect("exit");
            assert_eq!(w.play.hooks.grants, [(grant(kept), ExpiryHook::Never)]);
            assert!(w.play.hooks.shields.is_empty());
            let now = w.zones.object_of_card(card).unwrap();
            let zone = w.zones.object(now).unwrap().zone;
            assert_eq!(zone == ZoneId::Battlefield, !phased_out, "{zone:?}");
        }
    }

    /// The controllers of the abilities that wait after P1 leaves. P1 owns two
    /// permanents; P1, P2 and the third player each control a watcher that sees any permanent.
    fn departure_triggers(edit: impl FnOnce(&mut World, [ObjectId; 2])) -> Vec<PlayerId> {
        let (mut w, first) = world(1, 0);
        let third = w.game.add_player(20).expect("third");
        let second = w.library(P1)[0];
        let second = w
            .move_card(
                second,
                ZoneKind::Battlefield,
                None,
                crate::events::ZoneChangeCause::Other,
            )
            .expect("second permanent");
        let ability: fineprint_dsl::ability::TriggeredAbilityAST =
            serde_json::from_value(serde_json::json!({"kind":"TRIGGERED","abilityId":"w",
                "trigger":{"mode":"EVENT","event":{"kind":"LEAVES_BATTLEFIELD",
                    "subject":{"pred":"IS_PERMANENT"}}},
                "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},
                    "amount":{"LITERAL":1}}]}))
            .expect("ability");
        for controller in [P1, P2, third] {
            w.play.injected.push(crate::triggers::TriggerRegistration {
                source: first,
                controller,
                ability: ability.clone(),
            });
        }
        edit(&mut w, [first, second]);
        w.lose_seat(P1).expect("exit");
        // CR 608.2h. What left the game keeps its last known information.
        assert!(w.object(first).is_none() && w.lki(first).is_some());
        // The order is chosen on placement (CR 603.3b); only the number for each player matters.
        let mut controllers: Vec<_> = w.play.waiting.iter().map(|(t, _)| t.controller).collect();
        controllers.sort_unstable();
        controllers
    }

    /// REQ-FMT-003, REQ-EVENT-002. CR 603.6c, 702.26k, 800.4d. Every phased-in permanent of the
    /// departed player triggers the abilities of the others only.
    #[test]
    fn req_fmt_003_departure_triggers_each_phased_in_permanent() {
        let third = PlayerId::new(3);
        assert_eq!(departure_triggers(|_, _| ()), [P2, P2, third, third]);
        let phased = departure_triggers(|w, [_, second]| {
            w.permanents.set_phased_out(second, true).expect("phase");
        });
        assert_eq!(phased, [P2, third]);
    }

    /// REQ-FMT-001, REQ-FMT-003. CR 603.6c, 801.7a. The departed player's permanents were within
    /// range of its neighbours just before it left.
    #[test]
    fn req_fmt_001_departure_triggers_within_range() {
        let seen = departure_triggers(|w, _| {
            Arc::make_mut(&mut w.format).players.seat_ranges = vec![None, Some(1), Some(0)];
        });
        assert_eq!(seen, [P2, P2]);
    }

    /// REQ-FMT-003. CR 610.3, 801.16. Leaving through a drawn loop also ends the exile.
    #[test]
    fn req_fmt_003_loop_departure_returns_exiled_card() {
        let (mut w, jail) = world(5, 0);
        w.game.add_player(20).expect("third");
        let card = exile_until(&mut w, jail);
        Arc::make_mut(&mut w.format).players.range_of_influence = Some(0);
        w.play.involved.insert(P1, 4);
        assert!(w.exit_loop_group(2));
        assert!(w.play.drawn.contains(&P1) && !w.play.drawn.contains(&P2));
        let now = w.zones.object_of_card(card).unwrap();
        assert_eq!(w.zones.object(now).unwrap().zone, ZoneId::Battlefield);
    }

    /// REQ-FMT-003. A later query reads sizes after all objects have gone.
    #[test]
    fn req_fmt_003_departure_zone_sizes() {
        use crate::interp::PlayerStat;
        let (mut w, _) = world(5, 2);
        w.game.add_player(20).expect("third");
        w.lose_seat(P1).expect("exit");
        assert_eq!(w.zones.len(ZoneId::Hand(P1)), 0);
        assert_eq!(w.zones.len(ZoneId::Library(P1)), 0);
        assert_eq!(w.player_stat(P1, &PlayerStat::HandSize), Some(2));
        assert_eq!(w.player_stat(P1, &PlayerStat::LibrarySize), Some(5));
        assert_eq!(w.player_stat(P2, &PlayerStat::LibrarySize), Some(5));
    }

    // REQ-NET-004, REQ-CORE-004. CR 708.9, 800.4a.
    #[test]
    fn req_net_004_departure_public_faces_only() {
        let (mut w, _) = world(1, 1);
        let mut face = |kind, owner| {
            let card = w.game.issue_card_id().unwrap();
            Arc::make_mut(&mut w.defs).insert(card, crate::api::test_support::defs().remove(0));
            w.zones
                .create_object(
                    &mut w.ids,
                    card,
                    owner,
                    MoveRequest {
                        face_down: true,
                        ..MoveRequest::new(kind)
                    },
                )
                .unwrap()
        };
        let permanent = face(ZoneKind::Battlefield, P1);
        let spell = face(ZoneKind::Stack, P1);
        let other = face(ZoneKind::Battlefield, P2);
        face(ZoneKind::Exile, P1);
        let revealed = |w: &World| {
            w.play
                .domain
                .iter()
                .filter_map(|(_, e)| match e {
                    crate::view::OmniscientEvent::FaceDownRevealed {
                        object,
                        card_def_id,
                    } => {
                        assert_eq!(card_def_id, crate::api::test_support::GREEN);
                        Some(*object)
                    }
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        w.lose_seat(P1).unwrap();
        assert_eq!(revealed(&w), [permanent, spell]);
        assert!(w.zones.object(permanent).is_none());
        assert!(w.zones.object(spell).is_none());
        assert_eq!(w.events.log().len(), 0);
        w.disclose_faces(None);
        assert_eq!(revealed(&w), [permanent, spell, other]);
    }
}
