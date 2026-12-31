// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Writes the [`crate::interp::Chronicle`] of the match (REQ-DSL-003, REQ-EVENT-002), and refuses
//! event filters that nothing would ever fulfil (REQ-ING-008).
use super::*;
use crate::effects::VoteChoice;
use crate::events::GameEvent;
use crate::interp::{BLOCKED, InterpEnv, ROLLED, Referent, STRUGGLED};
use crate::triggers::{EventField, TriggerEvent};
use fineprint_dsl::ability::{EventKind, EventMatcher, FilterValue, RuleKind};
use std::collections::BTreeSet;

/// The filter for the first such event of an object in a turn.
pub(super) const FIRST_THIS_TURN: &str = "firstThisTurn";

/// The start of the memory key for a completed dungeon, before its name.
const COMPLETED: &str = "controller.completedDungeon.";

/// The start of the memory key for the spells with one name that the player cast this game.
const CAST_NAMED: &str = "controller.spellsCastThisGame.";
/// The same for the cards with one name that the player cycled this game (CR 702.29a).
const CYCLED_NAMED: &str = "controller.cyclesThisGame.";
/// The memory key for the cards in a player's hand as the turn began.
const HAND_AT_START: &str = "controller.handAtTurnStart";

/// The memory key for the untapped lands of the active player as the turn began.
const LANDS_AT_START: &str = "activePlayer.untappedLandsAtTurnStart";

/// The memory key for the activated abilities of cards in graveyards this turn.
const GRAVE_ABILITIES: &str = "controller.graveyardAbilitiesThisTurn";

/// What is counted for each player, with the memory key. One that doesn't end in `ThisTurn` counts
/// over the whole match.
const DEEDS: [(EventKind, &str); 9] = [
    (EventKind::TurnedFaceUp, "controller.turnedFaceUpThisTurn"),
    (EventKind::Venture, VENTURES),
    (EventKind::Cast, "controller.spellsCastThisGame"),
    (EventKind::Cycled, "controller.cyclesThisTurn"),
    (EventKind::Explore, "controller.exploresThisTurn"),
    (
        EventKind::Activated,
        "controller.loyaltyActivationsThisTurn",
    ),
    (
        EventKind::Activated,
        "controller.exhaustActivationsThisTurn",
    ),
    (
        EventKind::CardPlayed,
        "controller.cardsPlayedOutsideHandThisTurn",
    ),
    (
        EventKind::CardPlayed,
        "controller.cardsPlayedFromExileThisTurn",
    ),
];

/// How often a player has ventured into the dungeon this turn. The rule that limits it reads this.
pub(super) const VENTURES: &str = "controller.venturesThisTurn";
/// Whether a player has flipped a coin this turn.
const FLIPS: &str = "controller.flipsThisTurn";
/// The change of FLIPPED_COIN for the first coins of a turn.
pub(super) const FIRST_HEADS: &str = "firstComeUpHeads";
/// Whether a player was the monarch as the turn began.
const REIGNED: &str = "controller.wasMonarchAtTurnStart";

/// How many spells a player cast during the last turn of their own.
pub(super) const LAST_CAST: &str = "controller.spellsCastLastOwnTurn";
/// How many permanents that aren't tokens entered under a player's control during the last turn of
/// their own.
pub(super) const LAST_ENTERED: &str = "controller.nontokensEnteredLastOwnTurn";

/// The designation of a creature that could have been declared as an attacker this turn.
const ABLE_TO_ATTACK: &str = "ableToAttackThisTurn";

fn truth(b: bool) -> EventField {
    EventField::Value(FilterValue::Bool(b))
}

impl World {
    /// Whether a card of the match has one of `keys` in an ability.
    pub(super) fn asks_for(&self, keys: &[&str]) -> bool {
        let quoted: Vec<String> = keys.iter().map(|key| format!("\"{key}\"")).collect();
        self.uses_text(&quoted.iter().map(String::as_str).collect::<Vec<_>>())
    }

    /// CR 608.2i. The turn ends: keep what its players did for the question about their last turn.
    fn record_own_turn(&mut self) {
        let asked = [
            "affected.spellsCastLastOwnTurn",
            "affected.nontokensEnteredLastOwnTurn",
        ];
        if !self.asks_for(&asked) {
            return;
        }
        let Some(active) = self.game.turn().active_player() else {
            return;
        };
        let team: Vec<_> = crate::format::paired::members(&self.game, active).collect();
        for p in team {
            let cast = self.play.cast.iter().filter(|(by, _)| *by == p).count();
            let entered = self.play.entered.iter();
            let entered = entered.filter(|o| !o.is_token && o.controller == Some(p));
            for (key, n) in [(LAST_CAST, cast), (LAST_ENTERED, entered.count())] {
                let n = i64::try_from(n).unwrap_or(i64::MAX);
                let ever = &mut self.play.chronicle.deeds_ever;
                ever.insert((p, key.to_owned()), n);
            }
        }
    }

    /// CR 608.2i. The turn ends: keep the attacks of its players for their next turn.
    pub(super) fn end_chronicle_turn(&mut self) {
        self.play.chronicle.begin_turn();
        if self.asks_for(&["LIFE_AT_TURN_START"]) {
            let life = self.game.players().map(|p| (p.id(), p.life())).collect();
            self.play.chronicle.life = life;
        }
        self.count_turn_start();
        self.record_own_turn();
        if self.asks_for(&[REIGNED])
            && let Some(p) = crate::designations::DesignationHost::monarch(self)
        {
            let deeds = &mut self.play.chronicle.deeds;
            deeds.insert((p, REIGNED.to_owned()), 1);
        }
        if !self.asks_for(&["attackedLastTurn", "ATTACKED_LAST_TURN"]) {
            return;
        }
        let Some(active) = self.game.turn().active_player() else {
            return;
        };
        let team: Vec<_> = crate::format::paired::members(&self.game, active).collect();
        for p in team {
            let attacks: crate::interp::Attacks = self
                .play
                .attack_history
                .iter()
                .filter(|(_, by, _)| *by == p)
                .map(|(id, _, to)| (*id, *to))
                .collect();
            if attacks.is_empty() {
                self.play.chronicle.attacks.remove(&p);
            } else {
                self.play.chronicle.attacks.insert(p, attacks);
            }
        }
    }

    /// CR 508.1. The players whose turn it is are about to declare attackers in a new combat.
    fn forget_last_combat(&mut self) {
        if !self.asks_for(&["lastCombat"]) {
            return;
        }
        if let Some(active) = self.game.turn().active_player() {
            let team: Vec<_> = crate::format::paired::members(&self.game, active).collect();
            let last = &mut self.play.chronicle.last_combat;
            last.extend(team.into_iter().map(|p| (p, crate::interp::Attacks::new())));
        }
    }

    /// CR 601.2i. `p` cast the spell `id`.
    pub(super) fn record_late_cast(&mut self, p: PlayerId, id: ObjectId) {
        if self.asks_for(&["SPELLS_CAST_SINCE_YOUR_LAST_TURN"]) {
            let turn = self.game.turn().turn_number();
            self.play.chronicle.casts.insert((turn, p, id));
        }
    }

    /// CR 702.143. The card, now the object `id` in exile, was foretold.
    pub(super) fn record_foretold(&mut self, id: ObjectId) {
        if self.asks_for(&["source.turnsSinceForetold"]) {
            let turn = self.game.turn().turn_number();
            self.play.chronicle.foretold.insert(id, turn);
        }
    }

    /// CR 508.1. Who attacks whom by `declaration`, and who attacks with a leader.
    pub(super) fn record_attacks_now(&mut self, declaration: &crate::combat::Declaration) {
        use crate::permanent::AttackTarget;
        if !declaration.is_empty() && self.asks_for(&["ATTACKS_THIS_TURN"]) {
            for &id in declaration.keys() {
                let n = self.play.chronicle.attack_counts.entry(id).or_default();
                *n = n.saturating_add(1);
            }
            if let Err(e) = self.refresh_counts() {
                self.play.error = Some(e);
            }
        }
        if self.asks_for(&["lastCombat"]) {
            for (&id, &target) in declaration {
                let to = match target {
                    AttackTarget::Player(p) => Some(p),
                    AttackTarget::Permanent(_) => None,
                };
                if let Some(by) = self.live_controller(id) {
                    let last = &mut self.play.chronicle.last_combat;
                    last.entry(by).or_default().insert((id, to));
                }
            }
        }
        if self.asks_for(&[crate::triggers::ATTACKED_BY]) {
            for (&id, &target) in declaration {
                if let (AttackTarget::Player(p), Some(view)) = (target, InterpEnv::object(self, id))
                {
                    self.play.assailants.push((p, view));
                }
            }
        }
        let (defenders, led) = (
            self.asks_for(&["ATTACKED_THIS_TURN", "ATTACKED_BY"]),
            self.asks_for(&["controller.attackedWithLeader"]),
        );
        if self.asks_for(&["source.attackedForYouThisTurn"]) {
            for &id in declaration.keys() {
                if let Some(by) = self.live_controller(id) {
                    self.play.chronicle.attacked_for.insert((id, by));
                }
            }
        }
        if self.asks_for(&["attackedBattleThisTurn"]) {
            let of_battles = declaration.iter().filter(|(_, target)| {
                matches!(target, AttackTarget::Permanent(o)
                    if self.sba_env.battle_protector(*o).is_some())
            });
            let of_battles: Vec<_> = of_battles.map(|(id, _)| *id).collect();
            self.play.chronicle.attacked_battle.extend(of_battles);
        }
        if self.asks_for(&["source.attacksThisGame"]) {
            for &id in declaration.keys() {
                let n = self.play.chronicle.attacks_ever.entry(id).or_default();
                *n = n.saturating_add(1);
            }
        }
        if self.asks_for(&["hadToAttack"]) {
            let forced: Vec<_> = declaration
                .keys()
                .copied()
                .filter(|&id| self.had_to_attack(id))
                .collect();
            let marks = &mut self.play.combat_declarations;
            marks
                .entry("hadToAttack".into())
                .or_default()
                .extend(forced);
        }
        if !defenders && !led {
            return;
        }
        for (&id, &target) in declaration {
            let Some(by) = self.live_controller(id) else {
                continue;
            };
            if led {
                let leaders = &self.play.command.leaders;
                if self.parts(id).iter().any(|c| leaders.contains_key(c)) {
                    self.play.chronicle.led.insert(by);
                }
            }
            let to = match target {
                AttackTarget::Player(p) => Some((p, false)),
                AttackTarget::Permanent(o) => self
                    .combat_object(o)
                    .filter(|e| e.characteristics.card_types.contains("Luminary"))
                    .and_then(|e| Some((e.controller?, true))),
            };
            if let Some((p, indirect)) = to.filter(|_| defenders) {
                self.play
                    .chronicle
                    .attacks_now
                    .insert((id, by, (p, indirect)));
            }
        }
    }

    /// CR 508.1a. The creatures that can be declared as attackers now are able to attack this turn.
    pub(super) fn record_able_attackers(&mut self, ids: impl Iterator<Item = ObjectId>) {
        if self.asks_for(&[ABLE_TO_ATTACK]) {
            let ids: Vec<_> = ids.collect();
            let marks = &mut self.play.combat_declarations;
            marks.entry(ABLE_TO_ATTACK.into()).or_default().extend(ids);
        }
    }

    /// CR 508.1. The total power of the creatures that each player attacks with by `declaration`,
    /// after the greatest such total of an earlier combat of this turn (0 without one).
    pub(super) fn attack_powers(
        &mut self,
        declaration: &crate::combat::Declaration,
    ) -> std::collections::BTreeMap<PlayerId, (i64, i64)> {
        use crate::triggers::{FIRST_ATTACK_POWER, MIN_ATTACK_POWER};
        let mut out = std::collections::BTreeMap::<PlayerId, (i64, i64)>::new();
        if !self.asks_for(&[FIRST_ATTACK_POWER, MIN_ATTACK_POWER]) {
            return out;
        }
        for &id in declaration.keys() {
            if let Some(by) = self.live_controller(id) {
                let power = InterpEnv::object(self, id).and_then(|view| view.power);
                let total = &mut out.entry(by).or_default().1;
                *total = total.saturating_add(power.unwrap_or_default());
            }
        }
        for (by, (before, now)) in &mut out {
            let key = (*by, crate::triggers::ATTACK_POWER.to_owned());
            let kept = self.play.chronicle.deeds.entry(key).or_default();
            *before = *kept;
            *kept = (*kept).max(*now);
        }
        out
    }

    /// CR 119. The life total of `player` as this turn began. During the first turn it is the
    /// starting life total.
    pub(super) fn life_at_turn_start(&self, player: PlayerId) -> Option<i64> {
        let kept = self.play.chronicle.life.get(&player).copied();
        kept.or_else(|| InterpEnv::condition_fact(self, player, "controller.startingLife"))
    }

    /// CR 702.110b. `source` exploited `victim`.
    pub(super) fn record_exploit(&mut self, source: ObjectId, victim: ObjectId) {
        if self.asks_for(&["EXPLOITED_BY"]) {
            self.play.chronicle.exploited.insert((source, victim));
        }
    }

    /// CR 508.1, 509.1. `ids` are declared as attackers or blockers.
    pub(super) fn record_struggles(&mut self, ids: impl Iterator<Item = ObjectId>) {
        if !self.asks_for(&[STRUGGLED]) {
            return;
        }
        let ids: Vec<_> = ids.collect();
        for p in self.zones.players() {
            let since = self.play.chronicle.struggles.entry(p).or_default();
            since.0.extend(ids.iter().copied());
        }
    }

    /// CR 509.1. The creatures that block and those that become blocked by `events`.
    pub(super) fn record_blocks(&mut self, events: &crate::combat::BlockEvents) {
        if !self.asks_for(&[BLOCKED]) {
            return;
        }
        for p in self.zones.players() {
            let since = self.play.chronicle.blocks.entry(p).or_default();
            since.0.extend(events.blocks.iter().copied());
            since.0.extend(events.becomes_blocked.iter().copied());
        }
    }

    /// CR 700.2. The modes of the ability `key` of `source` were chosen now, for a choice that
    /// counts until the next combat of its controller is over.
    pub(super) fn note_combat_choice(&mut self, source: ObjectId, key: String) {
        let now = self.events.phase() == Some(Phase::Combat) && self.in_own_turn(source);
        self.play
            .chronicle
            .combat_choices
            .insert((source, key), now);
    }

    fn in_own_turn(&self, source: ObjectId) -> bool {
        self.live_controller(source)
            .is_some_and(|p| InterpEnv::is_active(self, p))
    }

    /// CR 700.2, 511.3. A combat ends. Its choices are those of the last combat from now on, and an
    /// ability of the active player that made none has none.
    pub(super) fn end_combat_choices(&mut self) {
        for ((source, key), now) in std::mem::take(&mut self.play.chronicle.combat_choices) {
            if self.live_controller(source).is_none() {
                continue;
            }
            if !now && self.in_own_turn(source) {
                let made = &mut self.play.chosen_modes;
                made.retain(|(id, ability, _), _| *id != source || *ability != key);
                continue;
            }
            let choices = &mut self.play.chronicle.combat_choices;
            choices.insert((source, key), false);
        }
    }

    /// CR 502.1. What the players have as the turn begins, for the memory keys that ask for it.
    fn count_turn_start(&mut self) {
        if self.uses_turn_fact(HAND_AT_START) {
            for p in self.zones.players() {
                let n = self.zones.contents(ZoneId::Hand(p)).len();
                self.set_turn_start(p, HAND_AT_START, n);
            }
        }
        if self.uses_turn_fact(LANDS_AT_START) {
            for p in self.zones.players() {
                let ids = self.zones.contents(ZoneId::Battlefield).into_iter();
                let n = ids
                    .filter(|&id| {
                        let state = self.permanents.get(id);
                        state.is_some_and(|state| !state.status().tapped)
                    })
                    .filter_map(|id| self.combat_object(id))
                    .filter(|o| {
                        o.controller == Some(p) && o.characteristics.card_types.contains("Land")
                    })
                    .count();
                self.set_turn_start(p, LANDS_AT_START, n);
            }
        }
    }

    fn set_turn_start(&mut self, player: PlayerId, key: &str, n: usize) {
        let n = i64::try_from(n).unwrap_or(i64::MAX);
        let at = (player, key.to_owned());
        self.play.chronicle.deeds.insert(at, n);
    }

    /// The number that the turn keeps for `player` under `key`, without a check of the key.
    pub(super) fn turn_start_count(&self, player: PlayerId, key: &str) -> i64 {
        let at = (player, key.to_owned());
        let deeds = &self.play.chronicle.deeds;
        deeds.get(&at).copied().unwrap_or(0)
    }

    /// CR 602.2. `player` activates an ability of `source`, which can have left its zone as a cost.
    pub(super) fn record_ability_use(&mut self, player: PlayerId, source: ObjectId) {
        if !self.asks_for(&[GRAVE_ABILITIES, "activationOrdinal"]) {
            return;
        }
        let zone = (self.zones.object(source).map(|o| o.zone))
            .or_else(|| self.lki.get(source).map(|old| old.zone()))
            .or_else(|| {
                let turn = self.game.turn().turn_number();
                let batches = self.events.log().batches().iter().rev();
                let mut moves = batches
                    .take_while(|batch| batch.turn == turn)
                    .flat_map(|batch| &batch.events);
                moves.find_map(|record| match record.outcome {
                    crate::events::Outcome::ZoneChange(m) if m.old == source => Some(m.from),
                    _ => None,
                })
            });
        let buried = matches!(zone, Some(ZoneId::Graveyard(_)));
        let all = &mut self.play.chronicle.activations;
        let n = all.entry((player, source, buried)).or_default();
        *n = n.saturating_add(1);
    }

    /// Lets the past facts that the card on trial asks for hold for everything in the trial.
    pub(super) fn deem_past_facts(&mut self) {
        for kind in crate::interp::PAST_FACTS {
            if self.asks_for(&[kind]) {
                self.play.chronicle.deemed.insert(kind.to_owned());
            }
        }
    }

    /// CR 508.1d, 701.15b. Whether a requirement asks the creature to attack.
    fn had_to_attack(&self, id: ObjectId) -> bool {
        !crate::combat::AttackHost::goaded_by(self, id).is_empty()
            || self
                .play
                .combat
                .rules
                .entries(RuleKind::AttackRequirement)
                .iter()
                .any(|r| {
                    let params = &r.modification.params;
                    params.contains_key("attackers")
                        && !params.contains_key("ifAttacking")
                        && self.combat_selects(r, "attackers", id)
                })
    }

    /// CR 701.8a. Whether `event` is a destruction by a spell or ability, and a card asks whose.
    pub(super) fn destroyed_by_effect(&self, event: &TriggerEvent) -> bool {
        event.kinds.contains(&EventKind::Destroyed)
            && self.asks_for(&["byPlayer"])
            && event.subject_pre.is_some_and(|id| {
                let mut records = self.events.log().batches().iter().rev();
                let moved = records.next().into_iter().flat_map(|batch| &batch.events);
                !moved.into_iter().any(|record| {
                    matches!(record.instance.event(), crate::events::GameEvent::ZoneChange {
                        object, cause: crate::events::ZoneChangeCause::StateBasedDestroy, ..
                    } if *object == id)
                })
            })
    }

    /// CR 502.3. The permanents that are untapped as the turn starts.
    pub(super) fn record_untapped_start(&mut self) {
        if !self.asks_for(&["startedTurnUntapped"]) {
            return;
        }
        let mut untapped = self.permanents.ids();
        untapped.retain(|id| self.permanents.get(*id).is_some_and(|p| !p.status().tapped));
        let marks = &mut self.play.combat_declarations;
        marks.insert("startedTurnUntapped".into(), untapped.into_iter().collect());
    }

    /// Lets the helper `id` of a trial have done this turn what the card on trial may ask for.
    pub(super) fn trial_deeds(&mut self, id: ObjectId) {
        if self.asks_for(&["foughtThisTurn"]) {
            self.play.chronicle.fought.insert(id);
        }
        if self.asks_for(&["SURVEIL"]) {
            self.play.chronicle.surveilled.insert(id);
        }
        if self.asks_for(&["loyaltyActivatedThisTurn"]) {
            self.play.loyalty.insert(id);
        }
        if let Some(by) = self.live_controller(id)
            && self.asks_for(&["ATTACKED_THIS_TURN", "ATTACKED_BY"])
        {
            for p in self.zones.players() {
                self.play.chronicle.attacks_now.insert((id, by, (p, false)));
            }
        }
    }

    /// CR 509.1g. Lets every creature of a trial have blocked every other this turn, if the card on
    /// trial compares a target with the creatures that an earlier one blocked.
    pub(super) fn trial_blocks(&mut self) {
        if !self.asks_for(&["blockedByIt"]) {
            return;
        }
        let ids = self.zones.contents(ZoneId::Battlefield);
        let mut creatures: Vec<_> = (ids.into_iter())
            .filter_map(|id| InterpEnv::object(self, id))
            .collect();
        creatures.retain(|o| o.characteristics.card_types.contains("Creature"));
        for (i, attacker) in creatures.iter().enumerate() {
            for (j, blocker) in creatures.iter().enumerate() {
                if i != j {
                    let pair = (attacker.clone(), blocker.clone());
                    self.play.block_pairs.push(pair);
                }
            }
        }
    }

    /// Lets every player have attacked the others this turn, with `id`, if the card on trial asks.
    pub(super) fn trial_attacks(&mut self, id: ObjectId) {
        if !self.asks_for(&["ATTACKED_THIS_TURN"]) {
            return;
        }
        let players = self.zones.players();
        for &by in &players {
            for &p in players.iter().filter(|&&p| p != by) {
                self.play.chronicle.attacks_now.insert((id, by, (p, false)));
            }
        }
    }

    /// Makes the trial's spell `id` the turn's spell of the number that the card on trial asks for.
    pub(super) fn trial_cast_order(&mut self, id: ObjectId) {
        let asked = (1..=9_usize).find(|n| self.asks_for(&[&format!("spellOfTurn.{n}")]));
        let (Some(n), Some(spell)) = (asked, InterpEnv::object(self, id)) else {
            return;
        };
        // The trial of a spell that only targets spells has no permanent: the spell itself serves.
        let mut others = self.zones.contents(ZoneId::Battlefield);
        others.extend(self.zones.contents(ZoneId::Stack));
        let other = others.into_iter().find(|&o| o != id);
        let Some(other) = other.and_then(|o| InterpEnv::object(self, o)) else {
            return;
        };
        self.play.cast.clear();
        let others = std::iter::repeat_n((spell.controller.unwrap_or(spell.owner), other), n - 1);
        self.play.cast.extend(others);
        self.play
            .cast
            .push((spell.controller.unwrap_or(spell.owner), spell));
    }

    /// CR 706.3. The number of the die that `event` rolls among those its player rolled this turn.
    pub(super) fn count_die(&mut self, event: &mut TriggerEvent) {
        let Some(p) = event.subject_player else {
            return;
        };
        // CR 706.3. The result with every modifier.
        if event.kinds.contains(&EventKind::RolledDie)
            && self.uses_fact_prefix(ROLLED)
            && let Some(EventField::Value(FilterValue::Int(result))) = event.fields.get("result")
        {
            let key = (p, format!("{ROLLED}{result}"));
            let n = self.play.chronicle.deeds.entry(key).or_default();
            *n = n.saturating_add(1);
        }
        if event.kinds.contains(&EventKind::RolledDie)
            && self.asks_for(&[super::replacement::ENTRY_ROLLED])
            && let Some(EventField::Value(FilterValue::Int(result))) = event.fields.get("result")
        {
            let key = (p, super::replacement::ENTRY_ROLLED.to_owned());
            let sum = self.play.chronicle.deeds.entry(key).or_default();
            *sum = sum.saturating_add(*result);
        }
        let numbered = self.asks_for(&["turnOrdinal"]);
        if !event.kinds.contains(&EventKind::RolledDie) || !(numbered || self.reads_dice()) {
            return;
        }
        let n = self.play.chronicle.dice.entry(p).or_default();
        *n = n.saturating_add(1);
        let n = EventField::Value(FilterValue::Int(*n));
        if numbered {
            event.fields.insert("turnOrdinal".into(), n);
        }
    }

    /// The total of the dice that `player` rolled this turn, if something asks for it.
    pub(super) fn rolled_total(&self, player: PlayerId) -> i64 {
        let key = (player, super::replacement::ENTRY_ROLLED.to_owned());
        self.play.chronicle.deeds.get(&key).copied().unwrap_or(0)
    }

    /// Whether a card of the match asks how many dice its controller has rolled this turn.
    fn reads_dice(&self) -> bool {
        self.asks_for(&["controller.diceRolledThisTurn"])
    }

    /// CR 500.9. Counts the upkeep and end steps of the turn as they begin.
    pub(super) fn count_step(&mut self, step: crate::events::Step) {
        use crate::events::Step;
        let end = step == Step::End;
        if step == Step::DeclareAttackers {
            self.forget_last_combat();
        }
        if step == Step::Upkeep
            && let Some(active) = self.game.turn().active_player()
        {
            let team: Vec<_> = crate::format::paired::members(&self.game, active).collect();
            for p in team {
                if let Some((since, before)) = self.play.chronicle.struggles.get_mut(&p) {
                    *before = std::mem::take(since);
                }
                if let Some((since, before)) = self.play.chronicle.blocks.get_mut(&p) {
                    *before = std::mem::take(since);
                }
            }
        }
        if (end || step == Step::Upkeep) && self.asks_for(&["turn.firstUpkeep", "turn.firstEnd"]) {
            let n = self.play.chronicle.steps.entry(end).or_default();
            *n = n.saturating_add(1);
        }
    }

    /// CR 706. Works out again what depends on the number of dice, after [`World::count_die`].
    pub(super) fn refresh_dice(&mut self, events: &[TriggerEvent]) -> Result<(), Interrupt> {
        let rolled = |e: &TriggerEvent| e.kinds.contains(&EventKind::RolledDie);
        if events.iter().any(rolled) && (self.reads_dice() || self.uses_fact_prefix(ROLLED)) {
            self.refresh_counts()?;
        }
        Ok(())
    }

    /// CR 107.14. The energy counters that `player` paid or lost this turn.
    pub(super) fn energy_lost(&self, player: PlayerId) -> i64 {
        use crate::events::{CounterTarget, Outcome};
        let turn = self.game.turn().turn_number();
        let batches = self.events.log().batches().iter().rev();
        batches
            .take_while(|batch| batch.turn == turn)
            .flat_map(|batch| &batch.events)
            .filter_map(|record| match (record.instance.event(), &record.outcome) {
                (
                    GameEvent::RemoveCounters {
                        target: CounterTarget::Player(p),
                        kind,
                        ..
                    },
                    Outcome::CountersRemoved { removed },
                ) if *p == player && kind == "energy" => Some(*removed),
                _ => None,
            })
            .fold(0, i64::saturating_add)
    }

    /// CR 120.1. The sources of the damage in the log from `cursor` on.
    pub(super) fn record_dealt_damage(&mut self, cursor: usize) {
        let batches = self.events.log().batches().iter().skip(cursor);
        let dealt: Vec<(ObjectId, bool)> = batches
            .flat_map(|batch| &batch.events)
            .filter_map(|record| match *record.instance.event() {
                GameEvent::Damage {
                    source: Some(id),
                    amount,
                    combat,
                    ..
                } if amount > 0 => Some((id, combat)),
                _ => None,
            })
            .collect();
        if !dealt.is_empty() && self.asks_for(&["dealtDamage", "dealtCombatDamage"]) {
            self.play.chronicle.dealt.extend(dealt);
        }
    }

    /// CR 122.6. Records the counters that `event` put on an object, and says whether they are the
    /// first of the turn. `true` if a record was made.
    pub(super) fn record_counters(&mut self, event: &mut TriggerEvent) -> bool {
        if !event.kinds.contains(&EventKind::CountersPut)
            || !self.asks_for(&["COUNTERS_PUT_THIS_TURN", FIRST_THIS_TURN])
        {
            return false;
        }
        let Some(id) = event.subject_post else {
            return false;
        };
        let (
            Some(EventField::Value(FilterValue::Name(kind))),
            Some(EventField::Value(FilterValue::Int(amount))),
        ) = (event.fields.get("kind"), event.fields.get("amount"))
        else {
            return false;
        };
        if *amount <= 0 {
            return false;
        }
        let by = match event.fields.get("byPlayer") {
            Some(EventField::Player(p)) => Some(*p),
            _ => None,
        };
        let record = &mut self.play.chronicle;
        let first = record.counters_on(id, None, None) == 0;
        let first_of_kind = record.counters_on(id, Some(kind), None) == 0;
        let n = record.counters.entry((id, kind.clone(), by)).or_default();
        *n = n.saturating_add(*amount);
        event.fields.insert(FIRST_THIS_TURN.into(), truth(first));
        event
            .fields
            .insert("firstOfKindThisTurn".into(), truth(first_of_kind));
        true
    }

    /// CR 502.3, 508.1f. Who tapped the permanent of `event`, and whether it was to attack.
    pub(super) fn note_who_tapped(&self, event: &mut TriggerEvent) {
        if !event.kinds.contains(&EventKind::Tapped) {
            return;
        }
        let hooks = &self.play.hooks;
        let declaring = hooks.tap_actor.is_some_and(|(_, declaring)| declaring);
        event
            .fields
            .insert("declaringAttack".into(), truth(declaring));
        if hooks.teamwork {
            let keyword = FilterValue::Name(TEAMWORK.into());
            event
                .fields
                .insert("forCost".into(), EventField::Value(keyword));
        }
        let actor = hooks.tap_actor.map(|(p, _)| p);
        if let Some(p) = actor.or_else(|| Some(hooks.current.as_ref()?.controller)) {
            event
                .fields
                .insert("byPlayer".into(), EventField::Player(p));
        }
    }

    /// CR 701.26. Adds to `event` whether its permanent becomes tapped for the first time this turn.
    pub(super) fn first_tap(&mut self, event: &mut TriggerEvent) {
        if event.kinds.contains(&EventKind::Tapped)
            && let Some(id) = event.subject_post
            && self.uses_turn_fact(FIRST_THIS_TURN)
        {
            let first = self.play.chronicle.tapped.insert(id);
            event.fields.insert(FIRST_THIS_TURN.into(), truth(first));
        }
    }

    /// CR 608.2. Remembers whose spell, ability or cost exiled the card of `event`.
    fn record_exiler(&mut self, event: &TriggerEvent) {
        let Some(id) = event.subject_post else {
            return;
        };
        if !event.kinds.contains(&EventKind::Exiled) || !self.asks_for(&["EXILED_BY"]) {
            return;
        }
        let by = if let Some(ctx) = &self.play.hooks.current {
            let resolving = self.play.hooks.resolving;
            let entry = self.play.stack.iter().find(|e| Some(e.id) == resolving);
            let spell =
                entry.is_some_and(|e| matches!(e.kind, crate::resolve::EntryKind::Spell(_)));
            Some((ctx.controller, !spell))
        } else {
            // CR 118.3. The player who pays for the ability that is being activated.
            let source = self.play.activating.as_ref().map(|(id, _, _)| *id);
            let payer = source.and_then(|id| {
                self.live_controller(id)
                    .or_else(|| self.lki(id).map(|o| o.controller.unwrap_or(o.owner)))
            });
            payer.map(|p| (p, false))
        };
        if let Some(by) = by {
            self.play.chronicle.exilers.insert(id, by);
        }
    }

    /// CR 608.2i. Counts what the players did in `events`, for the memory keys that ask for it.
    pub(super) fn count_deeds(&mut self, events: &[TriggerEvent]) {
        for event in events {
            self.record_exiler(event);
            // CR 116.2b, 708.7. A permanent is turned face up by its controller.
            let by = event.subject_player.or_else(|| {
                let turned = event.kinds.contains(&EventKind::TurnedFaceUp);
                self.live_controller(event.subject_post.filter(|_| turned)?)
            });
            let Some(player) = by else {
                continue;
            };
            if event.kinds.contains(&EventKind::Cast) && self.uses_fact_prefix(CAST_NAMED) {
                self.count_name(CAST_NAMED, player, event.subject_post);
            }
            if event.kinds.contains(&EventKind::Cycled) && self.uses_fact_prefix(CYCLED_NAMED) {
                let card = event.subject_post.or(event.subject_pre);
                self.count_name(CYCLED_NAMED, player, card);
            }
            for (kind, key) in DEEDS {
                let counts =
                    event.kinds.contains(&kind) && super::event_details::counts_for(event, key);
                let read = || {
                    self.uses_turn_fact(key)
                        || key == VENTURES && self.uses_turn_fact("maxVenturesPerTurn")
                };
                if counts && read() {
                    let record = &mut self.play.chronicle;
                    let all = if key.ends_with("ThisTurn") {
                        &mut record.deeds
                    } else {
                        &mut record.deeds_ever
                    };
                    let n = all.entry((player, key.to_owned())).or_default();
                    *n = n.saturating_add(1);
                }
            }
        }
    }

    /// CR 201.2, 601.2i. Counts the card for the keys that begin with `prefix` and end with one of
    /// its names.
    fn count_name(&mut self, prefix: &str, player: PlayerId, card: Option<ObjectId>) {
        let seen = |id| InterpEnv::object(self, id).or_else(|| self.lki(id));
        let Some(view) = card.and_then(seen) else {
            return;
        };
        for name in view.characteristics.names {
            let key = format!("{prefix}{name}");
            if self.uses_turn_fact(&key) {
                let n = self.play.chronicle.deeds_ever.entry((player, key));
                let n = n.or_default();
                *n = n.saturating_add(1);
            }
        }
    }

    /// CR 705.1. Notes that `player` flips coins, and says whether an effect makes these coins, the
    /// first of the turn, come up heads.
    pub(super) fn first_flip_is_heads(&mut self, player: PlayerId) -> bool {
        if !self.uses_turn_fact(FIRST_HEADS) {
            return false;
        }
        let key = (player, FLIPS.to_owned());
        let first = self.play.chronicle.deeds.insert(key, 1).is_none();
        first && self.first_coins_are_heads(player)
    }

    /// CR 115.1. Records the objects that the spell or activated ability `by` targets, for the
    /// prices that count the earlier ones with such a target.
    pub(super) fn record_aims(
        &mut self,
        caster: PlayerId,
        by: ObjectId,
        targets: &std::collections::BTreeSet<ObjectId>,
    ) {
        use crate::resolve::EntryKind;
        if !self.asks_for(&["ifTargetMatches"]) {
            return;
        }
        let entry = self.play.stack.iter().find(|e| e.id == by);
        let spell = match entry.map(|e| &e.kind) {
            Some(EntryKind::Triggered(_)) | None => return,
            Some(EntryKind::Spell(_)) => true,
            Some(EntryKind::Activated) => false,
        };
        let aims = targets.iter().map(|t| (by, (caster, spell), *t));
        self.play.chronicle.aims.extend(aims);
    }

    /// CR 309.7. `player` has completed the dungeon `name`.
    pub(super) fn record_dungeon(&mut self, player: PlayerId, name: &str) {
        let key = format!("{COMPLETED}{name}");
        if self.uses_turn_fact(&key) || self.uses_turn_fact("controller.dungeonsCompleted") {
            let n = self.play.chronicle.deeds_ever.entry((player, key));
            let n = n.or_default();
            *n = n.saturating_add(1);
        }
    }

    /// CR 309.7. How many dungeons with different names `player` has completed.
    pub(super) fn dungeons_completed(&self, player: PlayerId) -> i64 {
        let done = self.play.chronicle.deeds_ever.keys();
        let named = done.filter(|(p, key)| *p == player && key.starts_with(COMPLETED));
        i64::try_from(named.count()).unwrap_or(i64::MAX)
    }

    /// The number that [`World::count_deeds`] or [`World::record_dungeon`] keeps under `key`.
    pub(super) fn deed_count(&self, player: PlayerId, key: &str) -> Option<i64> {
        let named = [
            COMPLETED,
            CAST_NAMED,
            CYCLED_NAMED,
            crate::interp::COUNTERS_REMOVED,
        ]
        .iter()
        .any(|start| key.starts_with(start));
        if !named
            && DEEDS.iter().all(|(_, known)| *known != key)
            && !super::TURN_DEEDS.contains(&key)
            && !matches!(key, REIGNED | LAST_CAST | LAST_ENTERED)
        {
            return None;
        }
        let record = &self.play.chronicle;
        let at = (player, key.to_owned());
        let n = record.deeds.get(&at).or_else(|| record.deeds_ever.get(&at));
        Some(n.copied().unwrap_or(0))
    }

    /// CR 702.122, 702.171. `creatures` were tapped to crew or saddle `source`.
    pub(super) fn record_crew(
        &mut self,
        source: ObjectId,
        creatures: &[ObjectId],
    ) -> Result<(), Interrupt> {
        if !self.uses_turn_fact("CREWED_THIS_TURN") {
            return Ok(());
        }
        let pairs = creatures.iter().map(|&id| (source, id));
        self.play.chronicle.crewed.extend(pairs);
        self.refresh_counts()
    }

    /// Adds to `event` whether it is the first crew or saddle ability of `source` this turn.
    pub(super) fn first_crew(&mut self, source: ObjectId, event: TriggerEvent) -> TriggerEvent {
        if !self.uses_turn_fact(FIRST_THIS_TURN) {
            return event;
        }
        let first = self.play.chronicle.crews_resolved.insert(source);
        event.with_field(FIRST_THIS_TURN, truth(first))
    }

    /// CR 115.1. Adds to `event` whether `target` becomes a target for the first time this turn.
    pub(super) fn first_target(&mut self, target: ObjectId, event: &mut TriggerEvent) {
        if self.uses_turn_fact(FIRST_THIS_TURN) {
            let first = self.play.chronicle.targeted.insert(target);
            event.fields.insert(FIRST_THIS_TURN.into(), truth(first));
        }
    }

    /// CR 701.22, 701.25. `players` scried, or surveilled.
    pub(super) fn record_looks(
        &mut self,
        players: &[PlayerId],
        surveil: bool,
    ) -> Result<(), Interrupt> {
        if !self.uses_turn_fact("SCRIED_OR_SURVEILLED_THIS_TURN") {
            return Ok(());
        }
        for &p in players {
            let n = self.play.chronicle.looks.entry((p, surveil)).or_default();
            *n = n.saturating_add(1);
        }
        self.refresh_counts()
    }

    /// CR 400.7, 701.25a. Notes which of the cards that were `looked` at to surveil are in a graveyard
    /// now, if a card of the match asks for it.
    pub(super) fn record_surveilled(&mut self, looked: &[Referent]) {
        if !self.asks_for(&["SURVEIL"]) {
            return;
        }
        let turn = self.game.turn().turn_number();
        let batches = self.events.log().batches().iter().rev();
        let moved: Vec<ObjectId> = batches
            .take_while(|batch| batch.turn == turn)
            .flat_map(|batch| &batch.events)
            .filter_map(|record| match record.outcome {
                crate::events::Outcome::ZoneChange(m)
                    if m.to.kind() == ZoneKind::Graveyard
                        && looked.iter().any(|r| {
                            *r == Referent::Object(m.old) || *r == Referent::Object(m.new)
                        }) =>
                {
                    Some(m.new)
                }
                _ => None,
            })
            .collect();
        self.play.chronicle.surveilled.extend(moved);
    }

    /// CR 106.12. `player` has tapped a land for mana.
    pub(super) fn record_land_tapped(&mut self, player: PlayerId) -> Result<(), Interrupt> {
        if !self.uses_turn_fact(crate::interp::LANDS_TAPPED) {
            return Ok(());
        }
        let deed = (player, crate::interp::LANDS_TAPPED.to_owned());
        let n = self.play.chronicle.deeds.entry(deed).or_default();
        *n = n.saturating_add(1);
        self.refresh_counts()
    }

    /// CR 702.140d. The permanent has mutated once more.
    pub(super) fn record_mutation(&mut self, object: ObjectId) {
        if self.uses_turn_fact("source.mutations") {
            let n = self.play.chronicle.mutations.entry(object).or_default();
            *n = n.saturating_add(1);
        }
    }

    /// CR 701.15b. Whether anybody goads the permanent, by a designation or by an effect that
    /// applies now. An effect whose own filters ask for goaded creatures doesn't count, since it
    /// can't be what makes them goaded.
    pub(super) fn goaded_by_anybody(&self, id: ObjectId) -> bool {
        if !crate::combat::AttackHost::goaded_by(self, id).is_empty() {
            return true;
        }
        self.live_rules().is_ok_and(|rules| {
            rules.entries(RuleKind::AttackRequirement).iter().any(|r| {
                let params = &r.modification.params;
                params.get("goaded").and_then(|v| v.as_bool()) == Some(true)
                    && !serde_json::to_string(params).is_ok_and(|text| text.contains("GOADED"))
                    && self.combat_selects(r, "attackers", id)
            })
        })
    }

    /// CR 701.38. One occurrence for each player as a vote ends, with the opponents who voted for
    /// a choice that the player voted for, and those who voted for another one.
    pub(super) fn detect_vote(
        &mut self,
        votes: &[(PlayerId, VoteChoice)],
    ) -> Result<(), Interrupt> {
        let players: Vec<_> = self
            .game
            .turn_order()
            .iter()
            .copied()
            .filter(|&p| !self.has_lost(p))
            .collect();
        let events: Vec<_> = players
            .into_iter()
            .map(|p| {
                let own: Vec<_> = votes.iter().filter(|(v, _)| *v == p).collect();
                let (mut same, mut other) = (BTreeSet::new(), BTreeSet::new());
                for (voter, vote) in votes {
                    if crate::interp::InterpEnv::opponents(self, p, *voter) {
                        let agrees = own.iter().any(|(_, mine)| mine == vote);
                        if agrees { &mut same } else { &mut other }.insert(*voter);
                    }
                }
                TriggerEvent::new(vec![EventKind::Voted])
                    .with_player(p)
                    .with_field("sameVote", EventField::Players(same.into_iter().collect()))
                    .with_field(
                        "otherVote",
                        EventField::Players(other.into_iter().collect()),
                    )
            })
            .collect();
        self.detect_events(&events)
    }

    /// The permanents whose abilities left the stack since it held `before`.
    pub(super) fn countered_sources(&self, before: &[(ObjectId, ObjectId)]) -> Vec<ObjectId> {
        let gone = before
            .iter()
            .filter(|(id, _)| self.play.stack.iter().all(|e| e.id != *id))
            .map(|(_, source)| *source)
            .filter(|source| {
                self.permanents
                    .get(*source)
                    .is_some_and(|p| !p.status().phased_out)
            });
        gone.collect::<BTreeSet<_>>().into_iter().collect()
    }

    /// The abilities on the stack that have a source, with it.
    pub(super) fn ability_sources(&self) -> Vec<(ObjectId, ObjectId)> {
        self.play
            .stack
            .iter()
            .filter(|e| !matches!(e.kind, crate::resolve::EntryKind::Spell(_)))
            .filter_map(|e| Some((e.id, e.source?)))
            .collect()
    }
}

/// The step that the filter `duringStep` calls `name`.
pub(super) fn step_named(step: &str) -> Option<Step> {
    Some(match step {
        "UPKEEP" => Step::Upkeep,
        "DRAW" => Step::Draw,
        "BEGINNING_OF_COMBAT" => Step::BeginningOfCombat,
        "DECLARE_ATTACKERS" => Step::DeclareAttackers,
        "DECLARE_BLOCKERS" => Step::DeclareBlockers,
        "COMBAT_DAMAGE" => Step::CombatDamage,
        "END_OF_COMBAT" => Step::EndOfCombat,
        "END" => Step::End,
        _ => return None,
    })
}

/// The cost that the filter `forCost` of TAPPED names (CR 702.194a).
const TEAMWORK: &str = "TEAMWORK";

/// The qualities of a source of mana that the event of an activated ability tells.
pub(super) fn activation_quality(from: &str) -> bool {
    from != fineprint_dsl::expr::SNOW_OF_ITS_COLORS
        && fineprint_dsl::expr::MANA_SOURCES.contains(&from)
}

/// REQ-ING-008. Why a filter of `matcher` could never hold.
pub(super) fn filter_fault(matcher: &EventMatcher) -> Option<String> {
    use EventKind as K;
    let filters = matcher.filters.as_ref()?;
    let truth = |v: &FilterValue| matches!(v, FilterValue::Bool(_));
    let faulty = |(key, value): (&String, &FilterValue)| match key.as_str() {
        FIRST_THIS_TURN => {
            !truth(value)
                || match matcher.kind {
                    K::CountersPut | K::BecameTarget | K::Tapped | K::Investigated => false,
                    K::Resolved => !filters.contains_key("keyword"),
                    _ => true,
                }
        }
        "duringStep" => !matches!(value, FilterValue::Name(name) if step_named(name).is_some()),
        "duringUntapStep" => !truth(value) || matcher.kind != K::Untapped,
        "ownEffect" => !truth(value) || matcher.kind != K::Shuffled,
        "unpaidUpkeep" => value != &FilterValue::Bool(true) || matcher.kind != K::Sacrificed,
        "revealed" => value != &FilterValue::Bool(true) || matcher.kind != K::Drawn,
        "championedWith" => matcher.kind != K::Exiled,
        "paid" => value != &FilterValue::Bool(true) || matcher.kind != K::LifeLost,
        "gained" => value != &FilterValue::Bool(true) || matcher.kind != K::ControlChanged,
        "declaringAttack" => !truth(value) || matcher.kind != K::Tapped,
        "forCost" => {
            !matches!(value, FilterValue::Name(cost) if cost == TEAMWORK)
                || matcher.kind != K::Tapped
        }
        "sourceZone" => !matches!(value, FilterValue::Zone(_)) || matcher.kind != K::Activated,
        "costHasX" => !truth(value) || matcher.kind != K::Activated,
        crate::triggers::MIN_ATTACK_POWER | crate::triggers::FIRST_ATTACK_POWER => {
            !matches!(value, FilterValue::Int(1..)) || matcher.kind != K::Attacks
        }
        crate::triggers::ATTACKED_BY => {
            !matches!(value, FilterValue::Predicate(_)) || matcher.kind != K::PlayerLost
        }
        "manaFrom" => {
            !matches!(value, FilterValue::Name(from) if activation_quality(from))
                || matcher.kind != K::Activated
        }
        super::keyword_links::EMERGE_COST => {
            value != &FilterValue::Bool(true) || matcher.kind != K::Sacrificed
        }
        "damagedBySourceThisTurn" => {
            matches!(value, FilterValue::Name(name) if name != "ATTACHED") // guard-allow: card-branch (a role)
                || matcher.kind != K::Dies
        }
        _ => super::event_details::detail_fault(matcher.kind, key, value),
    };
    let (key, _) = filters.iter().find(|entry| faulty(*entry))?;
    Some(format!(
        "a trigger on {} can't have this filter {key}",
        matcher.kind.as_str()
    ))
}

/// CR 701.15b. A static ability is itself read to find out what is goaded, so it can't ask.
pub(super) fn goaded_fault(ability: &fineprint_dsl::ability::StaticAbilityAST) -> Option<String> {
    // The creatures that a restriction on blocks names are looked up only as blockers are declared.
    let mut ability = ability.clone();
    for effect in &mut ability.effects {
        if let fineprint_dsl::ability::StaticEffect::Rule(rule) = effect
            && rule.kind == RuleKind::BlockRestriction
        {
            rule.params.remove("blockers");
            rule.params.remove("attackers");
        }
    }
    serde_json::to_string(&ability)
        .is_ok_and(|text| text.contains("\"GOADED\""))
        .then(|| "a static ability can't ask for goaded creatures".into())
}
