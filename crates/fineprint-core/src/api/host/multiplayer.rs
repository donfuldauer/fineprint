// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Live multiplayer rules, REQ-FMT-001 and REQ-FMT-003.
use super::*;

impl World {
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

impl World {
    /// CR 800.4a-d. Lost designations for simultaneous departures have already
    /// been installed. Remove owned objects without zone-change triggers.
    pub(super) fn departures(&mut self) -> Result<(), Interrupt> {
        let seats = self.game.turn_order().to_vec();
        for &p in &seats {
            if !self.has_lost(p) || !self.play.departed.insert(p) {
                continue;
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
            if let Some(trigger) =
                crate::designations::player::transfer_on_exit(self, p, &next, |_| true)
            {
                self.play.inherent.push(trigger);
            }
            self.play.control.player_left(p);
            self.play.pools.remove(&p);
            let owned: Vec<_> = self
                .zones
                .all_object_ids()
                .into_iter()
                .filter(|&id| self.zones.object(id).is_some_and(|o| o.owner == p))
                .collect();
            for id in owned {
                self.pop_entry(id);
                if self.permanents.get(id).is_some() {
                    self.permanents
                        .leave(id)
                        .map_err(|e| failure(format!("departure: {e:?}")))?;
                }
                self.zones
                    .cease_to_exist(id)
                    .map_err(|e| failure(format!("departure: {e:?}")))?;
            }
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
        Ok(())
    }
    pub(in crate::api) fn eliminated(&self, p: PlayerId) -> bool {
        self.has_lost(p)
    }
    pub(in crate::api) fn lose_seat(&mut self, p: PlayerId) -> Result<(), Interrupt> {
        if let Some(mut state) = self.game.player_mut(p) {
            state.set_designation(LOST_THE_GAME, crate::state::DesignationValue::Flag);
        }
        self.departures()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::host::host_tests::world;
    use crate::api::test_support::{P1, P2};
    use crate::designations::{DesignationHost, become_monarch, take_initiative};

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
}
