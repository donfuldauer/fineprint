// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Interpreter data for selectors in casts, activations, triggers and instructions.
use super::*;
use crate::events::History;
use crate::interp::{EvalContext, InterpEnv, ObjectView, PlayerStat, Referent};
use crate::interp_env::StateInterpEnv;
pub(super) use crate::interp_env::zone;
use crate::memory::Memory;
use fineprint_dsl::expr::Zone;

pub(super) fn context(controller: PlayerId, object: ObjectId) -> EvalContext {
    let mut ctx = EvalContext::new(controller);
    ctx.source = Some(object);
    ctx
}

/// CR 800.4i. Player records retain life, speed and counters. Preserve
/// numeric information derived from objects before those objects leave.
#[derive(Clone, Debug)]
pub(super) struct LastPlayerInfo {
    hand: usize,
    library: usize,
    graveyard: usize,
    symbols: Vec<String>,
}

impl World {
    pub(super) fn remember_departing_player(&mut self, p: PlayerId) {
        let mut symbols = Vec::new();
        for id in self.permanents.ids() {
            if let Some(view) = self.object(id)
                && view.controller == Some(p)
                && let Some(cost) = view.characteristics.mana_cost
            {
                symbols.extend(cost.symbols().iter().map(ToString::to_string));
            }
        }
        self.play.last_players.insert(
            p,
            LastPlayerInfo {
                hand: self.zones.len(ZoneId::Hand(p)),
                library: self.zones.len(ZoneId::Library(p)),
                graveyard: self.zones.len(ZoneId::Graveyard(p)),
                symbols,
            },
        );
    }
}

impl World {
    pub(super) fn interp_env(&self) -> StateInterpEnv<'_, Board<'_>> {
        StateInterpEnv {
            game: &self.game,
            world: Board::of(self),
            zones: &self.zones,
            permanents: &self.permanents,
            events: &self.events,
            memories: &self.memories,
            lki: &self.lki,
            cast: &self.play.cast,
            died: &self.play.died,
        }
    }
}

use super::activated_keywords::ATTACKED_THIS_TURN;

impl InterpEnv for World {
    fn reports_definition_errors(&self) -> bool {
        true
    }
    // CR 107.2, 107.3j. The controller of a resolving object has chosen its X by now (107.3f).
    fn undetermined(&self) -> Option<i64> {
        Some(0)
    }
    fn opponents(&self, first: PlayerId, second: PlayerId) -> bool {
        !crate::format::paired::allied(&self.game, first, second)
    }
    fn players(&self) -> Vec<PlayerId> {
        self.interp_env()
            .players()
            .into_iter()
            .filter(|&p| {
                !self.has_lost(p)
                    && self
                        .play
                        .hooks
                        .current
                        .as_ref()
                        .is_none_or(|ctx| self.influence(ctx.controller, p))
            })
            .collect()
    }
    fn active_player(&self) -> Option<PlayerId> {
        self.interp_env()
            .active_player()
            .filter(|&p| !self.has_lost(p))
    }
    fn turn_number(&self) -> u64 {
        self.interp_env().turn_number()
    }
    fn objects_in(&self, z: Zone) -> Vec<ObjectId> {
        let mut ids = self.interp_env().objects_in(z);
        if let Some(ctx) = &self.play.hooks.current
            && self.limited_influence(ctx.controller).is_some()
        {
            ids.retain(|&id| {
                InterpEnv::object(self, id).is_some_and(|o| {
                    self.influence(ctx.controller, o.controller.unwrap_or(o.owner))
                })
            });
        }
        ids
    }
    fn object(&self, id: ObjectId) -> Option<ObjectView> {
        let mut view = self
            .interp_env()
            .object_with(id, |board| board.live_value(id))?;
        // CR 732.1. The game's own designation, which a condition reads through any object.
        if let Some(day) = match self.play.day_night {
            Some(crate::designations::DayNight::Day) => Some("dayNight.DAY"),
            Some(crate::designations::DayNight::Night) => Some("dayNight.NIGHT"),
            _ => None,
        } {
            view.designations.insert(day.into());
        }
        if self.play.attacked.contains(&id) {
            view.designations.insert(ATTACKED_THIS_TURN.into());
        }
        Some(view)
    }
    fn lki(&self, id: ObjectId) -> Option<ObjectView> {
        self.interp_env().lki(id)
    }
    fn player_stat(&self, p: PlayerId, stat: &PlayerStat) -> Option<i64> {
        if let Some(info) = self.play.last_players.get(&p) {
            match stat {
                PlayerStat::HandSize => return i64::try_from(info.hand).ok(),
                PlayerStat::LibrarySize => return i64::try_from(info.library).ok(),
                PlayerStat::GraveyardSize => return i64::try_from(info.graveyard).ok(),
                _ => {}
            }
        }
        self.interp_env().player_stat(p, stat)
    }
    fn devotion(&self, p: PlayerId, colors: &[String]) -> i64 {
        if let Some(info) = self.play.last_players.get(&p) {
            return info
                .symbols
                .iter()
                .filter(|s| colors.iter().any(|c| crate::interp::symbol_has_color(s, c)))
                .count() as i64;
        }
        self.interp_env().devotion(p, colors)
    }
    fn has_max_speed(&self, p: PlayerId) -> bool {
        self.interp_env().has_max_speed(p)
    }
    fn event_log(&self) -> Option<&crate::events::EventLog> {
        Some(self.events.log())
    }
    fn history(&self) -> &History {
        self.events.history()
    }
    fn attached_to(&self, id: ObjectId) -> Option<Referent> {
        self.interp_env().attached_to(id)
    }
    fn last_attached_to(&self, id: ObjectId) -> Option<Referent> {
        self.interp_env().last_attached_to(id)
    }
    fn defending_player(&self, id: ObjectId) -> Option<PlayerId> {
        self.interp_env().defending_player(id)
    }
    fn memory(&self, id: ObjectId) -> Option<&Memory> {
        self.memories.get(id)
    }
    fn spells_cast_this_turn(&self) -> Vec<(PlayerId, ObjectView)> {
        self.interp_env().spells_cast_this_turn()
    }
    fn creatures_died_this_turn(&self) -> Vec<ObjectView> {
        self.interp_env().creatures_died_this_turn()
    }
    fn mana_spent_to_cast(&self, id: ObjectId, color: Option<&str>) -> i64 {
        let key = color.map(crate::interp::mana_color_key);
        // CR 603.4. The spell can leave the stack before increment resolves.
        self.lki
            .get(id)
            .and_then(|r| r.memory().spell_history())
            .map_or_else(
                || self.interp_env().mana_spent_to_cast(id, color),
                |h| {
                    h.mana_spent
                        .iter()
                        .filter(|((c, _), _)| key.as_ref().is_none_or(|t| t == c))
                        .map(|(_, n)| n)
                        .sum()
                },
            )
    }
    fn life_lost_this_way(&self) -> i64 {
        self.play.hooks.flow.life_lost
    }
    fn left_during_effect(&self, id: ObjectId) -> bool {
        self.effect_moves().any(|m| m.old == id)
    }
    fn put_onto_battlefield(&self, id: ObjectId) -> Option<ObjectId> {
        self.moves_by_effect(id).1
    }
    fn text_token_value(&self, id: ObjectId, key: &str) -> Option<String> {
        self.interp_env().text_token_value(id, key)
    }
}

#[cfg(test)]
mod tests {
    use super::super::host_tests::world;
    use super::*;
    use crate::interp::{Ignored, eval_value, resolve_reference};
    use crate::permanent::{AttackState, AttackTarget};
    use fineprint_dsl::expr::{ReferenceAST, SelectorFilter, ValueExpressionAST};

    /// CR 508.5, 702.26b, 608.2h.
    /// REQ-DSL-003: the source can leave by a real event, phase out, or
    /// be explicitly removed. All three preserve the same defending player.
    #[test]
    fn req_dsl_003_previous_defender() {
        let (mut w, id) = world(1, 0);
        let (p1, p2) = (w.players()[0], w.players()[1]);
        let ctx = context(p1, id);
        let resolved = |w: &World| {
            resolve_reference(&w.interp_env(), &ctx, &ReferenceAST::DefendingPlayer)
                .unwrap()
                .items
        };
        assert!(resolved(&w).is_empty());
        w.permanents
            .set_attack(id, AttackState::Attacking(Some(AttackTarget::Player(p2))))
            .unwrap();
        assert_eq!(resolved(&w), vec![Referent::Player(p2)]);
        for removal in 0..3 {
            let mut state = w.clone();
            match removal {
                0 => state.permanents.remove_from_combat(id).unwrap(),
                1 => state.permanents.set_phased_out(id, true).unwrap(),
                _ => {
                    state
                        .execute_one(GameEvent::ZoneChange {
                            object: id,
                            request: MoveRequest::new(ZoneKind::Graveyard),
                            cause: ZoneChangeCause::Other,
                        })
                        .unwrap();
                    assert!(state.permanents.get(id).is_none());
                    assert!(state.lki(id).unwrap().attacking);
                }
            }
            assert_eq!(resolved(&state), vec![Referent::Player(p2)]);
            state.finish_combat();
            assert!(resolved(&state).is_empty());
        }
    }

    /// REQ-DSL-003, CR 107.4a: spell history is read by colour whichever form the definition
    /// uses, from the live spell and from its last known information.
    #[test]
    fn req_dsl_003_mana_spent_accepts_every_colour_word() {
        let (mut w, id) = world(1, 0);
        let mut history = crate::memory::SpellHistory::default();
        for (kind, n) in [("red", 2), ("colorless", 1)] {
            history.mana_spent.insert((kind.into(), "land".into()), n);
        }
        w.memories.get_mut_or_default(id).set_spell_history(history);
        let mut departed = w.clone();
        departed
            .execute_one(GameEvent::ZoneChange {
                object: id,
                request: MoveRequest::new(ZoneKind::Graveyard),
                cause: ZoneChangeCause::Other,
            })
            .unwrap();
        for state in [&w, &departed] {
            for (word, n) in [
                ("red", 2),
                ("Red", 2),
                ("R", 2),
                ("r", 2),
                ("green", 0),
                ("G", 0),
                ("colorless", 1),
            ] {
                assert_eq!(state.mana_spent_to_cast(id, Some(word)), n, "{word}");
            }
            assert_eq!(state.mana_spent_to_cast(id, None), 3);
        }
        assert_eq!(w.interp_env().mana_spent_to_cast(id, Some("R")), 2);
    }

    /// CR 508.5 supplies the previous defender recorded in the hash.
    /// REQ-CORE-006: two otherwise equal API worlds retain different combat
    /// histories up to, but not beyond, the end of combat.
    #[test]
    fn req_core_006_previous_defender_hash() {
        let (mut w, id) = world(1, 0);
        let mut other = w.clone();
        for (state, defender) in [(&mut w, PlayerId::new(1)), (&mut other, PlayerId::new(2))] {
            state
                .permanents
                .set_attack(
                    id,
                    AttackState::Attacking(Some(AttackTarget::Player(defender))),
                )
                .unwrap();
            state.permanents.remove_from_combat(id).unwrap();
        }
        assert_ne!(w.state_hash(), other.state_hash());
        w.finish_combat();
        other.finish_combat();
        assert_eq!(w.state_hash(), other.state_hash());
    }

    /// CR 702.26b, 702.26d, 608.2h.
    /// REQ-DSL-003: phasing changes current selection and target legality,
    /// never the already captured LKI record.
    #[test]
    fn req_dsl_003_phase_out_excludes_count_and_target_but_keeps_lki() {
        let (mut w, id) = world(1, 0);
        let mut ctx = context(w.players()[0], id);
        ctx.targets = vec![Some(Referent::Object(id))];
        let target = ReferenceAST::Target { slot: 0 };
        let count =
            ValueExpressionAST::Count(Box::new(ObjectSelectorAST::Filter(SelectorFilter {
                zones: Some(vec![Zone::Battlefield]),
                count: None,
                ordering: None,
                predicate: None,
            })));
        let snapshot = w.clone();
        let board = Board::of(&snapshot);
        let env = GameEnvironment::new(&snapshot.game, &board);
        let provider = LayeredProvider::new(snapshot.game.effects(), &env);
        assert!(
            crate::memory::capture_lki_on_move(
                &w.zones,
                &w.permanents,
                &w.memories,
                &provider,
                &mut w.lki,
                id,
                &MoveRequest::new(ZoneKind::Graveyard)
            )
            .unwrap()
        );
        let lki = w.lki(id).unwrap();
        assert_eq!(eval_value(&w, &ctx, &count), Ok(1));
        assert_eq!(
            resolve_reference(&w, &ctx, &target).unwrap().items,
            vec![Referent::Object(id)]
        );
        w.permanents.set_phased_out(id, true).unwrap();
        assert_eq!(eval_value(&w, &ctx, &count), Ok(0));
        assert!(w.object(id).is_none());
        assert_eq!(
            resolve_reference(&w, &ctx, &target).unwrap().ignored,
            vec![Ignored::Gone(Referent::Object(id))]
        );
        assert_eq!(w.lki(id), Some(lki));
        w.permanents.set_phased_out(id, false).unwrap();
        assert_eq!(eval_value(&w, &ctx, &count), Ok(1));
    }
}
