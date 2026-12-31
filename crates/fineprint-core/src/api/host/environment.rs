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

/// The designation of the card in a hand that its owner drew last this turn.
const LAST_DRAWN: &str = "lastCardDrawnThisTurn";

impl World {
    /// CR 106.3, 107.4h. How much mana from snow sources was spent to cast `id` that was of a color
    /// which `id` has.
    fn snow_of_its_colors(&self, id: ObjectId) -> i64 {
        let gone = self.lki.get(id).and_then(|r| r.memory().spell_history());
        let history = gone.or_else(|| self.memories.get(id)?.spell_history());
        let view = InterpEnv::object(self, id).or_else(|| InterpEnv::lki(self, id));
        let (Some(history), Some(view)) = (history, view) else {
            return 0;
        };
        let bits = view.characteristics.colors.bits();
        let colors = ["white", "blue", "black", "red", "green"];
        let of_color = |mana: &str| {
            let found = colors.iter().position(|c| *c == mana);
            found.is_some_and(|i| bits & (1 << i) != 0)
        };
        let spent = history.mana_spent.iter();
        spent
            .filter(|((mana, kind), _)| kind == "snow" && of_color(mana))
            .map(|(_, n)| n)
            .sum()
    }
    /// CR 121.1. The card that `player` drew last this turn, whether or not it is still in the hand.
    fn last_drawn_this_turn(&self, player: PlayerId) -> Option<ObjectId> {
        use crate::events::{GameEvent, HistoryQuery, HistoryScope, HistoryStat, Outcome};
        let drawn = self.events.history().query(&HistoryQuery {
            stat: HistoryStat::CardsDrawn,
            player: Some(player),
            scope: HistoryScope::Turn(self.game.turn().turn_number()),
        });
        if drawn <= 0 {
            return None;
        }
        // The last draw of the match is then one of this turn.
        let log = self.events.log().batches();
        let mut draws = log.iter().flat_map(|b| &b.events).filter_map(|event| {
            match (event.instance.event(), &event.outcome) {
                (GameEvent::Draw { player: who }, Outcome::ZoneChange(moved)) if *who == player => {
                    Some(moved.new)
                }
                _ => None,
            }
        });
        draws.next_back()
    }

    fn combat_designations(&self, view: &mut ObjectView) {
        if self.game.timestamps().stickered(view.id) {
            view.designations.insert("STICKERED".into());
        }
        // The printed layout of a card. A permanent or a spell can have copied another card, so
        // it doesn't have the designation.
        if !matches!(view.zone, Zone::Battlefield | Zone::Stack)
            && self.zones.object(view.id).is_some_and(|o| {
                self.defs.get(&o.card).is_some_and(|def| {
                    def.layout == fineprint_dsl::card::LayoutBehavior::Adventurer
                })
            })
        {
            view.designations.insert("ADVENTURE".into());
        }
        // CR 702.143c. Being foretold is public, unlike the card.
        if view.zone == Zone::Exile
            && let Some((_, _, how)) = self.play.exiled.get(&view.id)
            && how == "FORETELL"
        // guard-allow: card-branch (a keyword)
        {
            view.designations.insert("FORETOLD".into());
        }
        // CR 702.185a. A card in exile that its warp ability put there and left castable.
        if view.zone == Zone::Exile
            && let Some((_, _, how)) = self.play.exiled.get(&view.id)
            && how == "WARPED"
        // guard-allow: card-branch (a keyword)
        {
            view.designations.insert("WARPED".into());
        }
        // CR 903.3b-c. A merged permanent inherits this designation
        // from any component, even after control changes.
        if !self.play.command.leaders.is_empty()
            && self
                .parts(view.id)
                .iter()
                .any(|card| self.play.command.leaders.contains_key(card))
        {
            view.designations.insert("LEADER".into());
        }
        for key in crate::layers::statics::StaticFacts::marks(self, view.id) {
            view.designations.insert(key.into());
        }
        // CR 702.196b.
        if view.zone == Zone::Battlefield
            && (self.play.rules)
                .entries(fineprint_dsl::ability::RuleKind::ZoneRule)
                .iter()
                .any(|e| e.source == Some(view.id) && e.action() == Some(super::offers::NO_BEAM))
        {
            view.designations
                .insert(crate::keywords::CANT_BE_BEAMED_UP.into());
        }
        if view.zone == Zone::Hand
            && self.uses_turn_fact(LAST_DRAWN)
            && self.last_drawn_this_turn(view.owner) == Some(view.id)
        {
            view.designations.insert(LAST_DRAWN.into());
        }
        // CR 508.1b. A battle has a protector.
        if let Some(crate::permanent::AttackTarget::Permanent(target)) =
            self.permanents.attack_target(view.id)
            && self.sba_env.battle_protector(target).is_some()
            && self.uses_turn_fact("attackingBattle")
        {
            view.designations.insert("attackingBattle".into());
        }
        if self.play.attacked.contains(&view.id) {
            view.designations.insert(ATTACKED_THIS_TURN.into());
        }
        // CR 606.3. Kept for the permanent that it is, also as it last was.
        if self.play.loyalty.contains(&view.id) {
            view.designations.insert("loyaltyActivatedThisTurn".into());
        }
        // CR 601.2i. The place of the spell among those cast this turn; a copy has none.
        if view.zone == Zone::Stack
            && let Some(n) = self.play.cast.iter().position(|(_, s)| s.id == view.id)
        {
            let place = n.saturating_add(1);
            view.designations.insert(format!("spellOfTurn.{place}"));
        }
        // CR 106.6. A spell that mana from an artifact was spent on.
        if view.zone == Zone::Stack
            && self.uses_text(&["\"artifactManaSpent\""])
            && crate::interp::InterpEnv::mana_spent_from(self, view.id, "artifact") > 0
        {
            view.designations.insert("artifactManaSpent".into());
        }
        // CR 400.7d, 702.185a. The permanent and the spell that it was know the cost paid for it.
        if self
            .memories
            .get(view.id)
            .and_then(|m| m.spell_history())
            .is_some_and(|h| crate::keywords::was_cast_with(h, "warp"))
        {
            view.designations.insert("castForWarp".into());
        }
        for key in self.play.chronicle.designations(view.id, view.controller) {
            view.designations.insert(key.into());
        }
        // The copy of a card's prepare spell that is cast.
        if view.zone == Zone::Stack
            && (self.zones.object(view.id))
                .is_some_and(|o| self.events.markers().is_prepare_spell(o.card))
        {
            view.designations.insert("PREPARED_SPELL".into());
        }
        for (role, ids) in &self.play.combat_declarations {
            if ids.contains(&view.id) {
                view.designations.insert(role.clone());
            }
        }
    }
}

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
    fn departed_players(&self) -> Vec<PlayerId> {
        let seats = self.game.turn_order().iter().copied();
        let in_range = |p| {
            self.play.hooks.current.as_ref().is_none_or(|ctx| {
                let range = self.limited_influence(ctx.controller);
                crate::format::leave::within(self.game.turn_order(), ctx.controller, p, range)
            })
        };
        seats.filter(|&p| self.has_lost(p) && in_range(p)).collect()
    }
    fn active_player(&self) -> Option<PlayerId> {
        self.interp_env()
            .active_player()
            .filter(|&p| !self.has_lost(p))
    }
    fn first_in_order(&self) -> Option<PlayerId> {
        let active = self.game.turn().active_player()?;
        let seats = self.game.turn_order();
        let at = seats.iter().position(|&p| p == active)?;
        let players = InterpEnv::players(self);
        let mut order = seats[at..].iter().chain(&seats[..at]);
        order.find(|p| players.contains(p)).copied()
    }
    fn is_active(&self, id: PlayerId) -> bool {
        self.active_player().is_some_and(|active| {
            crate::format::paired::members(&self.game, active).any(|p| p == id)
        })
    }
    fn attacked_this_turn(&self, player: PlayerId) -> bool {
        self.play.attacking_players.contains(&player)
    }
    fn dilemmas_this_turn(&self, player: PlayerId) -> i64 {
        self.play.dilemmas.get(&player).copied().unwrap_or_default()
    }
    fn last_turn_max_spells(&self) -> i64 {
        self.play
            .previous_casts
            .values()
            .copied()
            .max()
            .unwrap_or(0)
    }
    fn spell_origin(&self, source: ObjectId) -> Option<ZoneId> {
        // Follow exactly one stack-to-battlefield change. A later blink
        // creates an unrelated identity, even for the same physical card.
        let stack = self
            .events
            .log()
            .batches()
            .iter()
            .rev()
            .flat_map(|batch| &batch.events)
            .find_map(|item| match item.outcome {
                crate::events::Outcome::ZoneChange(m) if m.new == source && m.new != m.old => {
                    Some(match (m.from, m.to) {
                        (_, ZoneId::Stack) => Some(source),
                        (ZoneId::Stack, ZoneId::Battlefield) => Some(m.old),
                        _ => None,
                    })
                }
                _ => None,
            })??;
        // CR 707.10. Copies can inherit costs but lack the physical
        // move onto the stack. A suspended or aborted cast is not a cast.
        let cast = self.play.cast.iter().any(|(_, spell)| spell.id == stack)
            || self
                .lki
                .get(stack)
                .is_some_and(|old| old.memory().spell_history().is_some());
        if !cast {
            return None;
        }
        self.recorded_cast_origin(stack)
    }

    fn condition_fact(&self, player: PlayerId, key: &str) -> Option<i64> {
        use crate::designations::DesignationHost;
        match key {
            "game.dayNight" => Some(crate::layers::statics::StaticFacts::day_night_fact(self)),
            "controller.boons"
            | "controller.spellsCastNotFromStartingDeck"
            | "controller.startingDeckSize"
            | "controller.unlockedDoors"
            | "controller.greatestLeaderManaValue"
            | "controller.dungeonsCompleted"
            | "controller.diceRolledThisTurn"
            | "controller.energyLostThisTurn"
            | "controller.graveyardAbilitiesThisTurn"
            | "controller.handAtTurnStart"
            | "activePlayer.untappedLandsAtTurnStart"
            | "game.playersLost" => {
                crate::layers::statics::StaticFacts::noted_fact(self, player, key)
            }
            "controller.startedGame" => {
                crate::layers::statics::StaticFacts::started_game(self, player)
            }
            // CR 500.1. Turns this player has begun, the current one included.
            "controller.turnsTaken" => {
                i64::try_from(self.play.turns.get(&player).copied().unwrap_or_default()).ok()
            }
            "controller.startingLife" => Some(crate::layers::statics::StaticFacts::starting_life(
                self, player,
            )),
            "turn.firstCombat" => Some(i64::from(
                self.events.phase() == Some(crate::events::Phase::Combat)
                    && !self.play.first_combat_finished,
            )),
            // CR 500.9. Whether this is the first upkeep or end step of the turn.
            "turn.firstUpkeep" | "turn.firstEnd" => {
                let end = key == "turn.firstEnd";
                let step = if end { Step::End } else { Step::Upkeep };
                let seen = self.play.chronicle.steps.get(&end).copied().unwrap_or(1);
                Some(i64::from(self.events.step() == Some(step) && seen == 1))
            }
            "controller.venuesVisitedThisTurn" => {
                let visited = &self.play.chronicle.venues;
                Some(visited.get(&player).copied().unwrap_or(0))
            }
            "controller.ringTempts" => Some(self.ring_tempt_count(player)),
            "turn.controllerUpkeep"
            | "turn.controllerDraw"
            | "turn.controllerEnd"
            | "turn.controllerCombat" => {
                let active = self.is_active(player);
                let window = match key {
                    "turn.controllerUpkeep" => {
                        self.events.step() == Some(crate::events::Step::Upkeep)
                    }
                    "turn.controllerDraw" => self.events.step() == Some(crate::events::Step::Draw),
                    "turn.controllerEnd" => self.events.step() == Some(crate::events::Step::End),
                    _ => self.events.phase() == Some(crate::events::Phase::Combat),
                };
                Some(i64::from(active && window))
            }
            "turn.number" => i64::try_from(self.game.turn().turn_number()).ok(),
            "turn.controllerMain" => Some(i64::from(
                matches!(
                    self.events.phase(),
                    Some(
                        crate::events::Phase::PrecombatMain | crate::events::Phase::PostcombatMain
                    )
                ) && self.is_active(player),
            )),
            // CR 508.6. Opponents of the player whom no creature is attacking.
            "controller.unattackedOpponents" => {
                use crate::permanent::AttackTarget;
                let attacked: std::collections::BTreeSet<_> = self
                    .permanents
                    .ids()
                    .into_iter()
                    .filter_map(|id| match self.permanents.attack_target(id)? {
                        AttackTarget::Player(p) => Some(p),
                        AttackTarget::Permanent(_) => None,
                    })
                    .collect();
                let players = InterpEnv::players(self).into_iter();
                let left = players.filter(|p| {
                    *p != player && self.opponents(player, *p) && !attacked.contains(p)
                });
                i64::try_from(left.count()).ok()
            }
            // CR 508.6. Whether the player was attacked by a declaration of this step.
            "controller.attackedThisStep" => Some(i64::from(
                self.events.step() == Some(Step::DeclareAttackers)
                    && self.play.combat.attacked_this_step.contains(&player),
            )),
            _ if key.starts_with("controller.attackedWith.") => self.attack_fact(player, key),
            _ if key.starts_with(crate::interp::COUNTERS_REMOVED) => self.deed_count(player, key),
            crate::interp::PILES_AND_GUESSES => {
                i64::try_from(self.play.chronicle.divisions.len()).ok()
            }
            _ if key.starts_with(crate::interp::ROLLED) => {
                crate::layers::statics::StaticFacts::noted_fact(self, player, key)
            }
            "controller.spellsCastThisGame"
            | "controller.turnedFaceUpThisTurn"
            | "controller.wasMonarchAtTurnStart"
            | super::past_events::LAST_CAST
            | super::past_events::LAST_ENTERED
            | "controller.venturesThisTurn"
            | "controller.cyclesThisTurn"
            | "controller.exploresThisTurn"
            | "controller.loyaltyActivationsThisTurn" => self.deed_count(player, key),
            _ if key.starts_with("controller.completedDungeon.")
                || key.starts_with("controller.spellsCastThisGame.")
                || key.starts_with("controller.cyclesThisGame.") =>
            {
                self.deed_count(player, key)
            }
            _ if super::TURN_DEEDS.contains(&key) => self.deed_count(player, key),
            "turn.attackers"
            | "combat.attackers"
            | "controller.declaredAttackers"
            | "controller.attackedOpponents"
            | "controller.attackingOpponents"
            | "combat.attackedPower"
            | "controller.attackedWithLeader"
            | "controller.attackedBy" => self.attack_fact(player, key),
            // CR 509.1. Whether the first declare blockers step of the turn has begun or can't
            // come any more.
            "turn.blockersDeclared" => {
                use crate::events::Phase;
                let past = match self.events.phase() {
                    Some(Phase::Combat) => {
                        self.play.first_combat_finished
                            || matches!(
                                self.events.step(),
                                Some(
                                    Step::DeclareBlockers
                                        | Step::FirstStrikeDamage
                                        | Step::CombatDamage
                                        | Step::EndOfCombat
                                )
                            )
                    }
                    Some(Phase::PostcombatMain | Phase::Ending) => true,
                    _ => self.play.first_combat_finished,
                };
                Some(i64::from(past))
            }
            "controller.castFromHand" => {
                let mut missing = false;
                for (_, spell) in self
                    .play
                    .cast
                    .iter()
                    .filter(|(caster, _)| *caster == player)
                {
                    match self.recorded_cast_origin(spell.id) {
                        Some(ZoneId::Hand(owner)) if owner == player => return Some(1),
                        None => missing = true,
                        _ => (),
                    }
                }
                (!missing).then_some(0)
            }
            "game.hasMonarch" => Some(i64::from(self.monarch().is_some())),
            "opponent.totalPoison" => Some(crate::layers::statics::poison_total(
                &self.game,
                InterpEnv::players(self)
                    .into_iter()
                    .filter(|p| self.opponents(player, *p)),
            )),
            "game.playerCounters" => Some(
                InterpEnv::players(self)
                    .into_iter()
                    .filter_map(|p| self.game.player(p))
                    .flat_map(|p| p.counters().values().copied())
                    .fold(0i64, i64::saturating_add),
            ),
            "opponent.maxPoison" => {
                let poison = PlayerStat::Counters("poison".into());
                Some(
                    InterpEnv::players(self)
                        .into_iter()
                        .filter(|p| self.opponents(player, *p))
                        .filter_map(|p| self.player_stat(p, &poison))
                        .max()
                        .unwrap_or(0),
                )
            }
            "controller.enduringStory" => Some(i64::from(
                self.game
                    .player(player)?
                    .designation("EnduringStory")
                    .is_some(),
            )),
            "controller.commandCasts" => Some(self.leader_cast_count(player)),
            "controller.landsPlayed" => Some(self.play.lands.get(&player).copied().unwrap_or(0)),
            "controller.crimeThisTurn" => Some(i64::from(self.play.crimes.contains(&player))),
            "controller.completedDungeon" => Some(i64::from(
                self.game
                    .player(player)?
                    .designation("completedDungeon")
                    .is_some(),
            )),
            "controller.lifeGainedThisGame" => {
                use crate::events::{HistoryQuery, HistoryScope, HistoryStat};
                Some(self.events.history().query(&HistoryQuery {
                    stat: HistoryStat::LifeGained,
                    player: Some(player),
                    scope: HistoryScope::Game,
                }))
            }
            "controller.citysBlessing" => Some(i64::from(self.has_citys_blessing(player))),
            // CR 702.185. An alternative cost must actually have been paid.
            // The cast record identifies the original spell, even after it moves.
            "turn.spellWarped" => Some(i64::from(self.play.cast.iter().any(|(_, spell)| {
                self.memory(spell.id)
                    .and_then(|memory| memory.spell_history())
                    .or_else(|| {
                        self.lki
                            .get(spell.id)
                            .and_then(|old| old.memory().spell_history())
                    })
                    .is_some_and(|h| crate::keywords::was_cast_with(h, "warp"))
            }))),
            "controller.monarch" => Some(i64::from(self.monarch() == Some(player))),
            "controller.initiative" => Some(i64::from(self.initiative() == Some(player))),
            "controller.defending" => Some(i64::from(self.is_defending(player))),
            "controller.controlsOwnLeader" | "controller.controlsLeader" => {
                let own = key == "controller.controlsOwnLeader";
                Some(i64::from(
                    !self.play.command.leaders.is_empty()
                        && self.permanents.ids().into_iter().any(|id| {
                            self.live_controller(id) == Some(player)
                                && self.parts(id).into_iter().any(|part| {
                                    self.play
                                        .command
                                        .leaders
                                        .get(&part)
                                        .is_some_and(|&owner| !own || owner == player)
                                })
                        }),
                ))
            }
            "controller.discardsThisTurn" => Some(crate::layers::statics::discards(
                self.events.log(),
                self.turn_number(),
                player,
            )),
            "controller.permanentLeft"
            | "controller.descended"
            | "controller.cardLeftGraveyard"
            | "turn.nonlandLeft"
            | "controller.creatureDied" => {
                // Only actual moves this turn. Use the departed and arriving
                // incarnations separately, even after the same card moves again.
                let happened =
                    self.events
                        .log()
                        .batches()
                        .iter()
                        .rev()
                        .take_while(|b| b.turn == self.turn_number())
                        .flat_map(|b| &b.events)
                        .any(|entry| {
                            let crate::events::Outcome::ZoneChange(m) = entry.outcome else {
                                return false;
                            };
                            if m.old == m.new {
                                return false;
                            }
                            if key == "controller.cardLeftGraveyard" {
                                return m.from == ZoneId::Graveyard(player)
                                    && m.to != m.from
                                    && self.lki(m.old).is_some_and(|o| !o.is_token);
                            }
                            if key == "turn.nonlandLeft" {
                                return m.from == ZoneId::Battlefield
                                    && m.to != ZoneId::Battlefield
                                    && self.lki(m.old).is_some_and(|o| {
                                        !o.characteristics.card_types.contains("Land")
                                    });
                            }
                            if key == "controller.creatureDied" {
                                return m.from == ZoneId::Battlefield
                                    && matches!(m.to, ZoneId::Graveyard(_))
                                    && self.lki(m.old).is_some_and(|o| {
                                        o.controller == Some(player)
                                            && o.characteristics.card_types.contains("Creature")
                                    });
                            }
                            if key == "controller.permanentLeft" {
                                return m.from == ZoneId::Battlefield
                                    && m.to != ZoneId::Battlefield
                                    && self.lki.get(m.old).and_then(|info| info.controller())
                                        == Some(player);
                            }
                            m.to == ZoneId::Graveyard(player)
                                && m.from != m.to
                                && self.object(m.new).or_else(|| self.lki(m.new)).is_some_and(
                                    |view| {
                                        !view.is_token
                                            && view.characteristics.card_types.iter().any(|kind| {
                                                matches!(
                                                    kind.as_str(),
                                                    "Creature"
                                                        | "Land"
                                                        | "Artifact"
                                                        | "Enchantment"
                                                        | "Battle"
                                                        | "Luminary"
                                                )
                                            })
                                    },
                                )
                        });
                Some(i64::from(happened))
            }
            "turn.extra" => Some(i64::from(self.play.extra_turns.now)),
            "controller.begunExtraTurn" => {
                Some(i64::from(self.play.extra_turns.begun.contains(&player)))
            }
            _ if key.starts_with("controller.leaderColor") => {
                crate::layers::statics::leader_color_fact(key, self.leader_identity(player))
            }
            "opponent.colorlessLands" => Some(self.opposing_colorless_lands(player)),
            "game.minCreatures" | "opponent.minCreatures" => {
                let mut totals: BTreeMap<PlayerId, i64> = InterpEnv::players(self)
                    .into_iter()
                    .filter(|p| key == "game.minCreatures" || self.opponents(player, *p))
                    .map(|p| (p, 0))
                    .collect();
                for id in self.objects_in(Zone::Battlefield) {
                    if let Some(o) = self.object(id)
                        && o.characteristics.card_types.contains("Creature")
                        && let Some(n) = o.controller.and_then(|p| totals.get_mut(&p))
                    {
                        *n = n.saturating_add(1);
                    }
                }
                Some(totals.into_values().min().unwrap_or(i64::MAX))
            }
            "game.maxCreatures"
            | "opponent.maxLands"
            | "opponent.maxNonbasicLands"
            | "opponent.maxCreatures"
            | "opponent.maxArtifacts" => {
                let ty = match key {
                    "opponent.maxLands" | "opponent.maxNonbasicLands" => "Land",
                    "game.maxCreatures" | "opponent.maxCreatures" => "Creature",
                    _ => "Artifact",
                };
                let mut totals = BTreeMap::<PlayerId, i64>::new();
                for id in self.objects_in(Zone::Battlefield) {
                    if let Some(o) = self.object(id)
                        && let Some(p) = o.controller
                        && (key == "game.maxCreatures" || self.opponents(player, p))
                        && o.characteristics.card_types.contains(ty)
                        && !(key == "opponent.maxNonbasicLands"
                            && o.characteristics.supertypes.contains("Basic"))
                    {
                        *totals.entry(p).or_default() += 1;
                    }
                }
                Some(totals.values().copied().max().unwrap_or(0))
            }
            _ => None,
        }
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
        self.combat_designations(&mut view);
        if view.zone == Zone::Library && self.revealed_library_top(view.owner) == Some(id) {
            let mark = crate::layers::statics::REVEALED_TOP;
            view.designations.insert(mark.into());
        }
        Some(view)
    }
    fn lki(&self, id: ObjectId) -> Option<ObjectView> {
        let mut view = self.interp_env().lki(id)?;
        self.combat_designations(&mut view);
        Some(view)
    }
    fn player_stat(&self, p: PlayerId, stat: &PlayerStat) -> Option<i64> {
        if let PlayerStat::UnspentMana(kind) = stat {
            return Some(self.unspent_mana(p, kind.as_deref()));
        }
        if *stat == PlayerStat::CommandCasts {
            return Some(self.leader_cast_count(p));
        }
        if *stat == PlayerStat::LifeAtTurnStart {
            return self.life_at_turn_start(p);
        }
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
    fn cards_moved_with(&self, id: ObjectId) -> &[ObjectId] {
        self.events.other_cards(id)
    }
    fn attached_to(&self, id: ObjectId) -> Option<Referent> {
        self.interp_env().attached_to(id)
    }
    fn last_attached_to(&self, id: ObjectId) -> Option<Referent> {
        self.interp_env().last_attached_to(id)
    }
    fn ability_controller(&self, id: ObjectId) -> Option<PlayerId> {
        crate::effects::EffectHost::stack_ability_controller(self, id)
            .or_else(|| self.play.hooks.flow.countered.get(&id).copied())
    }
    fn last_attachments(&self, id: ObjectId) -> Vec<ObjectId> {
        self.interp_env().last_attachments(id)
    }
    fn attack_target(&self, attacker: ObjectId) -> Option<Referent> {
        self.interp_env().attack_target(attacker)
    }
    fn blocks(&self, blocker: ObjectId, attacker: ObjectId) -> bool {
        self.permanents.blocks(blocker, attacker)
    }
    fn has_adventure(&self, object: ObjectId) -> bool {
        self.own_definition(object).is_some_and(|d| {
            d.faces
                .iter()
                .any(|f| f.face_kind == fineprint_dsl::card::FaceKind::Adventure)
        })
    }
    fn is_double_faced(&self, object: ObjectId) -> bool {
        self.own_definition(object)
            .is_some_and(|d| super::two_sided(d.layout))
            || self.parts(object).into_iter().any(|card| {
                self.defs
                    .get(&card)
                    .is_some_and(|d| super::two_sided(d.layout))
            })
    }
    fn could_produce(&self, land: ObjectId, symbol: &str) -> bool {
        super::cost_laws::mana_type(&symbol.into())
            .is_some_and(|mana| self.land_could_produce(land, mana))
    }
    fn player_counter_kinds(&self, player: PlayerId) -> Vec<String> {
        self.game.player(player).map_or_else(Vec::new, |p| {
            let held = p.counters().iter().filter(|(_, n)| **n > 0);
            held.map(|(kind, _)| kind.clone()).collect()
        })
    }
    fn could_enchant(&self, aura: ObjectId, candidate: Referent) -> bool {
        self.aura_could_enchant(aura, candidate)
    }
    fn could_target(&self, spell: ObjectId, candidate: ObjectId) -> bool {
        let target = crate::choice::ChoiceTarget::Object(candidate);
        self.play.stack.iter().any(|entry| {
            entry.id == spell
                && entry.targets.iter().all(|t| t.target != target)
                && crate::casting::could_be_every_target(self, spell, entry.controller, target)
        })
    }
    fn abilities_targeting(&self, object: ObjectId) -> Vec<ObjectId> {
        let target = crate::choice::ChoiceTarget::Object(object);
        let abilities = (self.play.stack.iter())
            .filter(|e| !matches!(e.kind, crate::resolve::EntryKind::Spell(_)))
            .filter(|e| e.targets.iter().any(|t| t.target == target));
        abilities.filter_map(|e| e.source).collect()
    }
    fn targets_on_stack(&self, spell: ObjectId) -> Vec<Referent> {
        use crate::choice::ChoiceTarget;
        let entry = self.play.stack.iter().find(|entry| entry.id == spell);
        let targets = entry.into_iter().flat_map(|entry| &entry.targets);
        targets
            .map(|t| match t.target {
                ChoiceTarget::Object(id) => Referent::Object(id),
                ChoiceTarget::Player(p) => Referent::Player(p),
            })
            .collect()
    }
    fn counters_put_by_effect(&self, object: ObjectId, kind: &str) -> i64 {
        use crate::events::CounterTarget;
        let log = self.events.log();
        let start = self.play.hooks.flow.effect_start.unwrap_or(log.len());
        let batches = log.batches_since(start as u64).iter();
        batches
            .flat_map(|batch| &batch.events)
            .map(|incident| match incident.instance.event() {
                GameEvent::AddCounters {
                    target: CounterTarget::Object(id),
                    kind: put,
                    amount,
                } if *id == object && put == kind => *amount,
                _ => 0,
            })
            .fold(0, i64::saturating_add)
    }
    fn activations_this_turn(&self, source: ObjectId, ability_id: &str) -> i64 {
        let key = self
            .activation_with_key(source, ability_id)
            .map_or_else(|| ability_id.to_owned(), |(_, _, key)| key);
        let uses = self.play.used_turn.get(&(source, key));
        i64::from(uses.copied().unwrap_or_default())
    }
    fn colorless_source(&self, view: &ObjectView) -> bool {
        self.is_colorless_source(view)
    }
    fn counts_as_named(&self, source: ObjectId, card: ObjectId, name: &str) -> bool {
        self.counts_as_named_for(source, card, name)
    }
    fn offers_paid(&self, ctx: &EvalContext, name: &str, host: bool) -> i64 {
        let Some(source) = ctx.source else {
            return 0;
        };
        let player = if host {
            match self.permanents.attached_to(source) {
                Some(crate::permanent::AttachTarget::Permanent(id)) => self.live_controller(id),
                _ => None,
            }
        } else {
            Some(ctx.controller)
        };
        player.map_or(0, |p| i64::from(self.payments_this_turn(source, name, p)))
    }
    fn unblocked(&self, attacker: ObjectId) -> bool {
        self.permanents.unblocked(attacker)
    }
    fn blocked(&self, attacker: ObjectId) -> bool {
        self.permanents.blocked(attacker)
    }
    fn blocker_count(&self, attacker: ObjectId) -> i64 {
        self.permanents.blocker_count(attacker)
    }
    fn banded_together(&self, one: ObjectId, other: ObjectId) -> bool {
        one != other && crate::combat::BlockState::attacking_band(self, one).contains(&other)
    }
    fn defending_player(&self, id: ObjectId) -> Option<PlayerId> {
        self.interp_env().defending_player(id)
    }
    fn base_size(&self, id: ObjectId) -> Option<(Option<i64>, Option<i64>)> {
        self.interp_env().base_size(id)
    }
    fn memory(&self, id: ObjectId) -> Option<&Memory> {
        // CR 608.2h. What an object noted before it left is last known information.
        self.memories
            .get(id)
            .or_else(|| self.lki.get(id).map(crate::memory::LkiRecord::memory))
    }
    fn spells_cast_this_turn(&self) -> Vec<(PlayerId, ObjectView)> {
        self.interp_env().spells_cast_this_turn()
    }
    fn permanents_sacrificed_this_turn(&self) -> &[ObjectView] {
        &self.play.sacrificed
    }
    fn permanents_entered_this_turn(&self) -> &[ObjectView] {
        &self.play.entered
    }
    fn permanents_entered_last_turn(&self) -> &[ObjectView] {
        &self.play.entered_last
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
    fn mana_spent_from(&self, id: ObjectId, source: &str) -> i64 {
        if source == fineprint_dsl::expr::SNOW_OF_ITS_COLORS {
            return self.snow_of_its_colors(id);
        }
        self.lki
            .get(id)
            .and_then(|r| r.memory().spell_history())
            .map_or_else(
                || self.interp_env().mana_spent_from(id, source),
                |h| h.mana_from(source),
            )
    }
    fn life_lost_this_way(&self) -> i64 {
        self.play.hooks.flow.life_lost
    }
    fn excess_damage_this_way(&self, creatures: bool) -> i64 {
        use crate::events::{DamageTarget, GameEvent, Outcome};
        let log = self.events.log();
        let start = self.play.hooks.flow.effect_start.unwrap_or(log.len());
        log.batches_since(start as u64)
            .iter()
            .flat_map(|b| &b.events)
            .filter_map(|e| match (e.instance.event(), e.outcome) {
                (
                    GameEvent::Damage {
                        target: DamageTarget::Object(id),
                        ..
                    },
                    Outcome::ExcessDamage { excess },
                ) if !creatures
                    || self
                        .object(*id)
                        .or_else(|| self.lki(*id))
                        .is_some_and(|v| v.characteristics.card_types.contains("Creature")) =>
                {
                    Some(excess)
                }
                _ => None,
            })
            .fold(0, i64::saturating_add)
    }
    fn chronicle(&self) -> Option<&crate::interp::Chronicle> {
        Some(&self.play.chronicle)
    }
    fn controlled_since_turn_began(&self, id: ObjectId) -> bool {
        self.permanents.get(id).is_some_and(|p| {
            p.controlled_continuously_since_start_of(self.game.turn().turn_number())
        })
    }
    fn controlled_since_turn(&self, id: ObjectId, turn: u64) -> bool {
        let permanent = self.permanents.get(id);
        permanent.is_some_and(|p| p.controlled_continuously_since_start_of(turn))
    }
    fn battle_protector(&self, battle: ObjectId) -> Option<PlayerId> {
        crate::sba::SbaEnvironment::battle_protector(&self.sba_env, battle)
    }
    fn banded_with(&self, attacker: ObjectId) -> Vec<ObjectId> {
        let band = crate::combat::BlockState::attacking_band(self, attacker);
        band.into_iter().filter(|id| *id != attacker).collect()
    }
    fn partner_of(&self, creature: ObjectId) -> Option<ObjectId> {
        self.paired_with(creature)
    }
    fn entered_turn(&self, id: ObjectId) -> Option<u64> {
        self.permanents.get(id).map(|p| p.entered_turn())
    }
    fn goaded(&self, id: ObjectId) -> bool {
        self.permanents.get(id).is_some() && self.goaded_by_anybody(id)
    }
    fn block_pairs_this_turn(&self) -> &[(ObjectView, ObjectView)] {
        &self.play.block_pairs
    }
    fn block_pairs_before_combat(&self) -> usize {
        if self.events.phase() == Some(crate::events::Phase::Combat) {
            self.play.chronicle.old_blocks
        } else {
            self.play.block_pairs.len()
        }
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
