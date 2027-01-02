// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Procedure-specific live rule queries (REQ-DSL-013, CR-052).

use super::*;
use crate::choice::{
    ChoiceOption, ChoiceOptions, ChoicePayload, ChoiceReason, ChoiceType, PendingChoiceRequest,
};
use crate::events::{HistoryQuery, HistoryScope, HistoryStat};
use crate::interp::InterpEnv;
use crate::keywords::PaymentMethod;
use crate::layers::RuleSet;
use fineprint_dsl::ability::{RuleKind, RuleModification};
use fineprint_dsl::vocab::COLOR_WORDS;
use std::collections::BTreeSet;

/// What a permanent has changed that turns every color word into the one chosen for it.
#[derive(Clone, Debug)]
pub(in crate::api) struct ColorWords {
    to: String,
    /// The permanents and spells that have the change.
    covered: BTreeSet<ObjectId>,
    effects: Vec<fineprint_base::ids::EffectId>,
}

crate::rename::rename_ids!(ColorWords { covered } keep { to, effects });

impl ColorWords {
    /// Puts the chosen word in the place of all others in an item of a definition.
    pub(super) fn reword<T>(&self, item: &mut T)
    where
        T: serde::Serialize + serde::de::DeserializeOwned,
    {
        let category = fineprint_dsl::text::RewritableCategory::ColorWord;
        for from in COLOR_WORDS.into_iter().filter(|from| *from != self.to) {
            crate::layers::reword(item, (category, from, self.to.as_str()));
        }
    }
}

/// Whether `rule` changes every color word to the one chosen for its source: a `ZONE_RULE` with the
/// action `COLOR_WORDS` and `chosenColor: true`.
pub(super) fn color_word_rule(rule: &RuleModification) -> bool {
    rule.kind == RuleKind::ZoneRule
        && rule
            .params
            .get("action")
            .is_some_and(|a| a == "COLOR_WORDS")
        && rule.params.get("chosenColor").is_some_and(|v| v == true)
        && rule.params.len() == 2
        && rule.cost.is_none()
}

impl RuleSet {
    pub(super) fn graveyard_abilities_lost(&self, p: PlayerId) -> bool {
        self.applying(RuleKind::ZoneRule, p)
            .any(|e| Self::removes_graveyard_abilities(&e.modification))
    }
}

/// The LIFE_RULE action of damage that leaves a certain life total, 1 without `floor`.
const DAMAGE_FLOOR: &str = "DAMAGE_LEAVES_ONE";

/// The LIFE_RULE action of damage that is dealt but costs no life.
pub(super) const NO_LOSS_FROM_DAMAGE: &str = "DAMAGE_COSTS_NO_LIFE";

/// REQ-ING-008. What keeps the `floor` of a LIFE_RULE from being read.
pub(super) fn life_floor_fault(rule: &fineprint_dsl::ability::RuleModification) -> Option<String> {
    let floor = rule.params.get("floor")?;
    let sound = rule.kind == RuleKind::LifeRule
        && rule.params.get("action").is_some_and(|a| a == DAMAGE_FLOOR)
        && floor.as_i64().is_some_and(|n| n > 0);
    (rule.kind == RuleKind::LifeRule && !sound)
        .then(|| "LIFE_RULE floor is a positive number, for DAMAGE_LEAVES_ONE".into())
}

/// The LIFE_RULE action by which players who pay life exile as many cards from the top of their
/// library instead, while it has that many.
const LIFE_FROM_LIBRARY: &str = "PAY_FROM_LIBRARY";

/// The action of a `ZONE_RULE` whose players reveal each card that they draw.
pub(super) const REVEAL_DRAWS: &str = "REVEAL_DRAWS";

/// The action of a `ZONE_RULE` whose players reveal the first card that they draw each turn.
pub(super) const REVEAL_FIRST_DRAW: &str = "REVEAL_FIRST_DRAW";
/// The action of a static ability that functions in the hand: any time its player could mulligan,
/// they may exile their hand and draw as many cards (CR 103.5).
const EXILE_HAND_TO_REDRAW: &str = "EXILE_HAND_TO_REDRAW";
/// The member of a `REVEAL_FIRST_DRAW` whose player may reveal the card instead of having to.
const MAY: &str = "may";

/// REQ-ING-008. What keeps a rule that raises a devotion from being counted: it applies all the
/// time while its source is on the battlefield, to the controller, with a fixed amount.
pub(super) fn devotion_fault(a: &fineprint_dsl::ability::StaticAbilityAST) -> Option<String> {
    let mut rules = a.effects.iter().filter_map(|e| match e {
        fineprint_dsl::ability::StaticEffect::Rule(rule)
            if rule
                .params
                .get("action")
                .is_some_and(|v| v == crate::interp::DEVOTION_PLUS) =>
        {
            Some(rule)
        }
        _ => None,
    });
    let own = serde_json::json!({"ref":"CONTROLLER"});
    let sound = |rule: &RuleModification| {
        rule.kind == RuleKind::ZoneRule
            && rule.cost.is_none()
            && rule.params.len() == 3
            && rule.params.get("players") == Some(&own)
            && (rule.params.get("amount").and_then(|n| n.as_i64()))
                .is_some_and(|n| (1..=64).contains(&n))
    };
    let plain = a.base.condition.is_none() && a.base.functions_in.is_none();
    rules
        .any(|rule| !plain || !sound(rule))
        .then(|| "DEVOTION_PLUS: an unconditional ZONE_RULE with CONTROLLER and an amount".into())
}
/// The LIFE_RULE by which a player gains the life that rad counters would cost.
pub(super) const RADIATION_GIVES_LIFE: &str = "RADIATION_GIVES_LIFE";

/// The member of an UNTAP_RULE with `nextUntap` for more than one untap step.
pub(super) const UNTAP_STEPS: &str = "steps";

/// Whether `rule` gives its players a draw in the draw step of each opponent.
fn along(rule: &RuleModification) -> bool {
    rule.kind == RuleKind::DrawRule
        && (rule.params.get("action")).is_some_and(|v| v == "OPPONENTS_DRAW_STEP")
}

/// REQ-ING-008. What keeps a rule about draws or about the choice of votes from being carried out.
pub(super) fn action_only_fault(rule: &RuleModification) -> Option<String> {
    let action = rule.params.get("action")?.as_str()?;
    let kind = match action {
        "OPPONENTS_DRAW_STEP" => RuleKind::DrawRule,
        LIFE_FROM_LIBRARY => RuleKind::LifeRule,
        REVEAL_DRAWS | REVEAL_FIRST_DRAW | CHOOSE_VOTES | COPY_ONCE_MORE | EXILE_HAND_TO_REDRAW => {
            RuleKind::ZoneRule
        }
        _ => return None,
    };
    let known = |k: &String| match k.as_str() {
        "action" | "players" => true,
        MAY => action == REVEAL_FIRST_DRAW && rule.params[MAY] == true,
        _ => false,
    };
    let sound = rule.kind == kind && rule.cost.is_none() && rule.params.keys().all(known);
    (!sound).then(|| {
        format!(
            "{action}: a {} with players and nothing else",
            kind.as_str()
        )
    })
}

/// The action of a `ZONE_RULE` whose controller chooses the votes of its players.
pub(super) const CHOOSE_VOTES: &str = "CHOOSE_VOTES";

/// The action of a `ZONE_RULE` whose players, whenever they would copy a spell, copy it once more.
pub(super) const COPY_ONCE_MORE: &str = "COPY_SPELLS_ONCE_MORE";
/// Whether the rule lets a player exchange the hand before a mulligan.
pub(super) fn hand_exchange(rule: &RuleModification) -> bool {
    (rule.params.get("action")).is_some_and(|v| v == EXILE_HAND_TO_REDRAW)
}

/// Whether a card with this face lets its player exchange the hand before a mulligan.
fn exchanges_hand(face: &fineprint_dsl::card::CardFaceDSL) -> bool {
    use fineprint_dsl::ability::{AbilityAST, StaticEffect};
    use fineprint_dsl::expr::Zone;
    face.abilities.iter().any(|a| {
        matches!(a, AbilityAST::Static(s)
            if s.base.functions_in.as_deref().is_some_and(|zones| zones.contains(&Zone::Hand))
                && s.effects.iter().any(|e| matches!(e, StaticEffect::Rule(rule)
                    if hand_exchange(rule))))
    })
}

/// The parameter of a resolved ban on casting that starts only after so many more spells.
pub(super) const MORE_SPELLS: &str = "moreSpells";

/// REQ-ING-008. What keeps `moreSpells` from being counted.
pub(super) fn further_spells_fault(
    rule: &fineprint_dsl::ability::RuleModification,
    resolved: bool,
) -> Option<String> {
    let more = rule.params.get(MORE_SPELLS)?;
    let sound = resolved
        && rule.kind == RuleKind::Prohibition
        && rule.cost.is_none()
        && more.as_u64().is_some_and(|n| n > 0)
        && rule.params.get("action").is_some_and(|a| a == "CAST")
        && rule.params.get("players") == Some(&serde_json::json!({"ref":"CONTROLLER"}))
        && rule.params.len() == 3;
    (!sound).then(|| {
        "moreSpells: a number above 0, in a resolved PROHIBITION of CAST with the CONTROLLER as \
         players"
            .into()
    })
}

/// The action of a rule by which players draw from the bottom of their library (CR 121.1).
pub(super) const DRAW_FROM_BOTTOM: &str = "DRAW_FROM_BOTTOM";
/// The action of a rule whose players search only the top `count` cards of a library (CR 614.1a).
pub(super) const SEARCH_TOP: &str = "SEARCH_TOP";
/// The action of a rule by which its controller creates the tokens of other players (CR 111.2).
pub(super) const TAKE_TOKENS: &str = "TAKE_TOKENS";
/// The action of a rule by which players face each villainous choice once more (CR 701.55c).
pub(super) const EXTRA_VILLAINOUS_CHOICE: &str = "EXTRA_VILLAINOUS_CHOICE";
/// The action of a rule by which searching players exile the cards that they find in their library.
/// Its `linkId` files them under the source of the rule.
pub(super) const EXILE_FOUND_CARDS: &str = "EXILE_FOUND_CARDS";
/// The action of a `ZONE_RULE` that notes the greatest mana value of the cards of its `players` that
/// were put into exile this turn, for its source under `key` (`turn.greatest.<name>`).
pub(super) const NOTE_EXILED: &str = "NOTE_EXILED";
/// The value of `causes` for what the triggered abilities of the player themself do.
pub(super) const OWN_TRIGGERS: &str = "OWN_TRIGGERS";
/// The action of a rule about lands among the cards exiled by cascade (CR 702.85a).
pub(super) const CASCADE_LAND: &str = "CASCADE_LAND";

impl World {
    /// CR 611.2a. Fixes the ban of a resolving effect to the spells cast before it.
    pub(super) fn fix_further_spells(
        &self,
        controller: PlayerId,
        rule: &mut fineprint_dsl::ability::RuleModification,
    ) {
        if let Some(more) = rule.params.get(MORE_SPELLS).and_then(|n| n.as_u64()) {
            let most = more.saturating_add(self.spells_cast_now(controller));
            let turn = self.game.turn().turn_number();
            let fixed = serde_json::json!([turn, most]);
            rule.params.insert(MORE_SPELLS.into(), fixed);
        }
    }

    /// Whether `player` has cast the last spell that a ban fixed by
    /// [`World::fix_further_spells`] allows.
    pub(super) fn further_spells_cast(&self, player: PlayerId, fixed: &serde_json::Value) -> bool {
        let part = |i: usize| fixed.get(i).and_then(serde_json::Value::as_u64);
        part(0) == Some(self.game.turn().turn_number())
            && part(1).is_some_and(|most| self.spells_cast_now(player) >= most)
    }

    fn spells_cast_now(&self, player: PlayerId) -> u64 {
        self.events.history().query(&HistoryQuery {
            stat: HistoryStat::SpellsCast,
            player: Some(player),
            scope: HistoryScope::Turn(self.game.turn().turn_number()),
        }) as u64
    }

    /// CR 614.1a, 707.10. How many copies `copier` makes in addition to those of the spell
    /// `original` that an instruction makes: one for each effect that says so, whatever the number.
    pub(super) fn more_copies(&self, copier: PlayerId, original: ObjectId) -> usize {
        let spell = (self.copy_entry(original))
            .is_some_and(|e| matches!(e.kind, crate::resolve::EntryKind::Spell(_)));
        if !spell || self.play.hooks.copies_held {
            return 0;
        }
        self.live_rules().map_or(0, |rules| {
            let own = rules.applying(RuleKind::ZoneRule, copier);
            own.filter(|e| e.action() == Some(COPY_ONCE_MORE)).count()
        })
    }

    /// CR 707.10c. Makes the copies of [`World::more_copies`]. Their targets can be new ones.
    pub(super) fn copy_once_more(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        copier: PlayerId,
        original: ObjectId,
    ) -> Result<(), Interrupt> {
        let more = self.more_copies(copier, original);
        self.reserve_objects(more)?;
        for _ in 0..more {
            let request = crate::casting::CopyRequest {
                original,
                copier,
                new_targets: crate::casting::NewTargets::MayChoose,
            };
            crate::casting::copy_spell_or_ability(self, choices, &request)?;
            self.check_action()?;
        }
        Ok(())
    }

    // CR 101.2, 122.6. This is a prohibition on placement, not
    // removal after the event. Check the current controller and attachment.
    pub(super) fn counter_placement_allowed(
        &self,
        target: crate::events::CounterTarget,
        kind: &str,
    ) -> bool {
        use crate::events::CounterTarget;
        self.live_rules().is_ok_and(|rules| {
            !rules.entries(RuleKind::Prohibition).iter().any(|entry| {
                entry.action() == Some("PUT_COUNTERS")
                    && entry
                        .modification
                        .params
                        .get("counterKind")
                        .is_none_or(|v| v == kind)
                    && match target {
                        CounterTarget::Object(id) => self.combat_selects(entry, "objects", id),
                        CounterTarget::Player(p) => {
                            !entry.modification.params.contains_key("objects")
                                && entry.players.contains(&p)
                        }
                    }
            })
        })
    }

    /// CR 101.2. Whether a PROHIBITION with `action` is about the permanent `id`, whatever causes
    /// the action. Its `players` name the controllers whose permanents it is about.
    pub(super) fn banned_for(&self, rules: &RuleSet, action: &str, id: ObjectId) -> bool {
        rules.entries(RuleKind::Prohibition).iter().any(|e| {
            e.action() == Some(action)
                && !e.modification.params.contains_key("causes")
                && self.live_controller(id).is_none_or(|p| e.applies_to(p))
                && self.combat_selects(e, "objects", id)
        })
    }

    /// CR 101.2. Whether an effect says that other players can't gain control of the permanent `id`,
    /// and `player` is one of them.
    pub(super) fn control_banned(&self, id: ObjectId, player: PlayerId) -> bool {
        self.live_rules().is_ok_and(|rules| {
            rules.entries(RuleKind::Prohibition).iter().any(|e| {
                e.action() == Some("GAIN_CONTROL")
                    && e.controller != player
                    && self.combat_selects(e, "objects", id)
            })
        })
    }

    /// CR 101.2, 732.1. Whether an effect says that it can't become night.
    pub(super) fn night_banned(&self) -> bool {
        self.live_rules().is_ok_and(|rules| {
            let bans = rules.entries(RuleKind::Prohibition);
            bans.iter().any(|e| e.action() == Some("BECOME_NIGHT"))
        })
    }

    /// CR 101.2, 702.26a. Whether the phased-out permanent `id` can't phase in. Nothing selects it
    /// while it is phased out (CR 702.26b), so a filter reads it as if it were there.
    pub(super) fn stays_phased_out(&self, rules: &RuleSet, id: ObjectId) -> bool {
        let bans = rules.entries(RuleKind::Prohibition);
        if !bans.iter().any(|e| e.action() == Some("PHASE_IN")) {
            return false;
        }
        let mut there = self.clone();
        there.permanents.set_phased_out(id, false).is_ok()
            && there.banned_for(rules, "PHASE_IN", id)
    }

    pub(super) fn permits_counter_event(&self, event: &GameEvent) -> bool {
        match event {
            GameEvent::AddCounters {
                target,
                kind,
                amount,
            } if *amount > 0 => self.counter_placement_allowed(*target, kind),
            GameEvent::Untap { object } => !self.banned_for(&self.play.rules, "UNTAP", *object),
            _ => true,
        }
    }

    pub(super) fn life_prohibited(&self, p: PlayerId, delta: i64) -> bool {
        let action = match delta.cmp(&0) {
            std::cmp::Ordering::Greater => "CANT_GAIN_LIFE",
            std::cmp::Ordering::Less => "CANT_LOSE_LIFE",
            std::cmp::Ordering::Equal => return false,
        };
        self.life_rule(p, action)
    }

    /// CR 119.3. Whether a LIFE_RULE with `action` applies to `p` or to a teammate, who shares the
    /// life total.
    pub(super) fn life_rule(&self, p: PlayerId, action: &str) -> bool {
        self.live_rules().is_ok_and(|rules| {
            std::iter::once(p)
                .chain(crate::format::paired::partner(&self.game, p))
                .any(|seat| {
                    rules
                        .applying(RuleKind::LifeRule, seat)
                        .any(|e| e.action() == Some(action))
                })
        })
    }

    /// CR 614.1a. The greatest number, not above `life`, at which a LIFE_RULE leaves the life total
    /// of `p` when damage would take it below that number.
    pub(super) fn damage_floor(&self, p: PlayerId, life: i64) -> Option<i64> {
        let rules = self.live_rules().ok()?;
        std::iter::once(p)
            .chain(crate::format::paired::partner(&self.game, p))
            .flat_map(|seat| rules.applying(RuleKind::LifeRule, seat).collect::<Vec<_>>())
            .filter(|e| e.action() == Some(DAMAGE_FLOOR))
            .map(|e| {
                let floor = e.modification.params.get("floor");
                floor.and_then(serde_json::Value::as_i64).unwrap_or(1)
            })
            .filter(|floor| *floor <= life)
            .max()
    }

    // CR 121.2b. Count completed draws, never proposals replaced by other events.
    pub(super) fn draw_prohibited(&self, p: PlayerId) -> bool {
        let drawn = self.events.history().query(&HistoryQuery {
            stat: HistoryStat::CardsDrawn,
            player: Some(p),
            scope: HistoryScope::Turn(self.game.turn().turn_number()),
        });
        self.live_rules().is_ok_and(|rules| {
            rules.applying(RuleKind::DrawRule, p).any(|e| {
                e.action() == Some("CANT_DRAW")
                    || e.modification
                        .params
                        .get("maxPerTurn")
                        .and_then(|v| v.as_u64())
                        .is_some_and(|limit| drawn as u64 >= limit)
            })
        })
    }

    /// CR 101.2, 726.3. Whether `p` can't become the monarch.
    pub(super) fn monarchy_prohibited(&self, p: PlayerId) -> bool {
        self.live_rules().is_ok_and(|rules| {
            rules
                .applying(RuleKind::Prohibition, p)
                .any(|e| e.action() == Some("BECOME_MONARCH"))
        })
    }

    /// CR 101.2, 701.49. Whether `p` has ventured into the dungeon as often as a rule allows.
    pub(super) fn venture_prohibited(&self, p: PlayerId) -> bool {
        let done = self.deed_count(p, super::past_events::VENTURES);
        let done = done.and_then(|n| u64::try_from(n).ok()).unwrap_or(0);
        self.live_rules().is_ok_and(|rules| {
            rules.applying(RuleKind::Prohibition, p).any(|e| {
                let most = e.modification.params.get("maxVenturesPerTurn");
                e.action() == Some("VENTURE")
                    && done >= most.and_then(serde_json::Value::as_u64).unwrap_or(0)
            })
        })
    }

    /// CR 101.2, 701.23. Whether `p` can't search libraries.
    pub(super) fn search_prohibited(&self, p: PlayerId) -> bool {
        self.live_rules().is_ok_and(|rules| {
            rules
                .applying(RuleKind::Prohibition, p)
                .any(|e| e.action() == Some("SEARCH_LIBRARY") && self.cause_matches(e, p))
        })
    }

    /// CR 121.1. Tells the events who draws from the bottom of their library now.
    pub(super) fn note_bottom_draws(&mut self) {
        let players = self.zones.players().into_iter().filter(|&p| {
            let mut own = self.play.rules.applying(RuleKind::ZoneRule, p);
            own.any(|e| e.action() == Some(DRAW_FROM_BOTTOM))
        });
        let players = players.collect();
        self.events.set_bottom_draws(players);
    }

    /// CR 111.2, 614.1. Who creates a token that `player` would create: the controller of the
    /// newest effect that takes the tokens over.
    pub(super) fn token_taker(&self, player: PlayerId) -> Option<PlayerId> {
        let rules = self.live_rules().ok()?;
        let newest = rules
            .applying(RuleKind::ZoneRule, player)
            .filter(|e| e.action() == Some(TAKE_TOKENS))
            .last()?;
        Some(newest.controller).filter(|&p| p != player)
    }

    /// CR 701.55c. How many more times the player who faces the villainous choice `i` faces it.
    pub(super) fn more_villainous_choices(
        &self,
        ctx: &crate::interp::EvalContext,
        i: &fineprint_dsl::effect::Instruction,
    ) -> usize {
        let fineprint_dsl::effect::Instruction::ChooseMode { chooser, modes, .. } = i else {
            return 0;
        };
        if (modes.first()).is_none_or(|m| m.id != crate::keywords::VILLAINOUS_A) {
            return 0;
        }
        let Ok(who) = crate::interp::resolve_players(self, ctx, chooser) else {
            return 0;
        };
        let (Some(&player), Ok(rules)) = (who.items.first(), self.live_rules()) else {
            return 0;
        };
        rules
            .applying(RuleKind::ZoneRule, player)
            .filter(|e| e.action() == Some(EXTRA_VILLAINOUS_CHOICE))
            .count()
    }

    /// Who makes the choices of `searcher` during a search: the controller of the newest effect.
    pub(super) fn controls_searches(&self, searcher: PlayerId) -> Option<PlayerId> {
        let rules = self.live_rules().ok()?;
        let newest = rules
            .applying(RuleKind::ZoneRule, searcher)
            .filter(|e| e.action() == Some("CONTROL_SEARCHES"))
            .last()?;
        Some(newest.controller).filter(|&p| p != searcher)
    }

    /// CR 614.1a. How many of the top cards of a library `searcher` searches instead of all of it.
    pub(super) fn searched_top(&self, searcher: PlayerId) -> Option<usize> {
        let rules = self.live_rules().ok()?;
        rules
            .applying(RuleKind::ZoneRule, searcher)
            .filter(|e| e.action() == Some(SEARCH_TOP))
            .filter_map(|e| usize::try_from(e.modification.params.get("count")?.as_u64()?).ok())
            .min()
    }

    /// Whether the rule covers what is resolving now. Without `causes` it covers everything.
    fn cause_matches(&self, entry: &crate::layers::RuleEntry, player: PlayerId) -> bool {
        let Some(causes) = entry.modification.params.get("causes") else {
            return true;
        };
        let Some(cause) = self.play.hooks.current.as_ref().map(|ctx| ctx.controller) else {
            return false;
        };
        match causes.as_str() {
            Some("OPPONENTS") => {
                cause != player && crate::interp::InterpEnv::opponents(self, cause, player)
            }
            Some("CONTROLLER") => cause == player,
            Some(OWN_TRIGGERS) => {
                cause == player
                    && self.play.hooks.resolving.is_some_and(|id| {
                        let mut stack = self.play.stack.iter();
                        stack.any(|e| {
                            e.id == id && matches!(e.kind, crate::resolve::EntryKind::Triggered(_))
                        })
                    })
            }
            _ => false,
        }
    }

    /// CR 101.2. Whether what is resolving now can't make `player` do `action`, to the permanent
    /// `object` or, without one, at all.
    pub(super) fn cause_prohibited(
        &self,
        action: &str,
        player: PlayerId,
        object: Option<ObjectId>,
    ) -> bool {
        self.play
            .rules
            .applying(RuleKind::Prohibition, player)
            .any(|e| {
                e.action() == Some(action)
                    && (e.modification.params.contains_key("causes") || action == "SACRIFICE")
                    && self.cause_matches(e, player)
                    && (!e.modification.params.contains_key("objects")
                        || object.is_some_and(|id| self.combat_selects(e, "objects", id)))
            })
    }

    /// CR 101.2, 122.1. Whether a rule keeps the counters of `kind` on the permanent `id`.
    pub(super) fn counters_locked(&self, id: ObjectId, kind: &str) -> bool {
        self.play
            .rules
            .entries(RuleKind::Prohibition)
            .iter()
            .any(|e| {
                e.action() == Some("REMOVE_COUNTERS")
                    && (e.modification.params.get("counterKind")).is_some_and(|k| k == kind)
                    && self.combat_selects(e, "objects", id)
            })
    }

    /// Tells the events which counters can't be removed now.
    pub(super) fn note_locked_counters(&mut self) {
        let kinds: std::collections::BTreeSet<String> = self
            .play
            .rules
            .entries(RuleKind::Prohibition)
            .iter()
            .filter(|e| e.action() == Some("REMOVE_COUNTERS"))
            .filter_map(|e| {
                Some(
                    e.modification
                        .params
                        .get("counterKind")?
                        .as_str()?
                        .to_owned(),
                )
            })
            .collect();
        let mut locked = std::collections::BTreeSet::new();
        for kind in kinds {
            for id in self.permanents.ids() {
                if self.counters_locked(id, &kind) {
                    locked.insert((id, kind.clone()));
                }
            }
        }
        self.events.set_locked_counters(locked);
    }

    /// CR 612.1, 613.1c. Every permanent and spell has the color word that was chosen for one of
    /// the permanents in the place of all others. Each of them gets the change once.
    pub(super) fn sync_color_words(&mut self) -> Result<(), Interrupt> {
        use crate::layers::{Affected, ContinuousEffect, EffectOrigin, LayerModification};
        let mut now = BTreeMap::new();
        for id in self.permanents.ids() {
            if let Some(word) = self.chosen_color_word(id) {
                now.insert(id, word);
            }
        }
        if now.is_empty() && self.play.color_words.is_empty() {
            return Ok(());
        }
        let mut known = std::mem::take(&mut self.play.color_words);
        known.retain(|id, change| {
            let kept = now.get(id) == Some(&change.to);
            if !kept {
                for effect in &change.effects {
                    self.game.remove_effect(*effect);
                }
            }
            kept
        });
        let mut objects: BTreeSet<ObjectId> = self.permanents.ids().into_iter().collect();
        let spells = self.play.stack.iter().map(|e| e.id);
        objects.extend(spells.filter(|id| self.zones.object(*id).is_some()));
        for (source, to) in now {
            let controller = self
                .live_controller(source)
                .ok_or_else(|| failure("missing controller".into()))?;
            let change = known.entry(source).or_insert_with(|| ColorWords {
                to,
                covered: BTreeSet::new(),
                effects: Vec::new(),
            });
            let new: BTreeSet<ObjectId> = objects.difference(&change.covered).copied().collect();
            if new.is_empty() {
                continue;
            }
            let timestamp = self
                .game
                .stamp_resolved_effect()
                .map_err(|e| failure(e.to_string()))?;
            for from in COLOR_WORDS.into_iter().filter(|from| *from != change.to) {
                let effect = ContinuousEffect {
                    source: Some(source),
                    controller,
                    timestamp,
                    layer: fineprint_dsl::ability::Layer::L3,
                    is_cda: false,
                    origin: EffectOrigin::Resolved,
                    affected: Affected::Objects(new.clone()),
                    modification: LayerModification::RewriteText {
                        category: fineprint_dsl::text::RewritableCategory::ColorWord,
                        from: from.into(),
                        to: change.to.clone(),
                    },
                };
                let id = self
                    .game
                    .register_effect(effect, None)
                    .map_err(|e| failure(e.to_string()))?;
                change.effects.push(id);
            }
            // A spell keeps its instructions and its targets on the stack.
            for entry in self.play.stack.iter_mut().filter(|e| new.contains(&e.id)) {
                change.reword(&mut entry.instructions);
                if let Some(slots) = self.play.slots.get_mut(&entry.id) {
                    change.reword(slots);
                }
            }
            change.covered.extend(new);
        }
        self.play.color_words = known;
        Ok(())
    }

    /// The color word chosen for the permanent `id`, if it changes all others to it.
    fn chosen_color_word(&self, id: ObjectId) -> Option<String> {
        use fineprint_dsl::ability::{AbilityAST, StaticEffect};
        let states = |abilities: &[AbilityAST]| {
            abilities.iter().any(|a| {
                matches!(a, AbilityAST::Static(a) if a.effects.iter().any(|e| {
                    matches!(e, StaticEffect::Rule(rule) if color_word_rule(rule))
                }))
            })
        };
        let def = self.defs.get(&self.zones.object(id)?.card)?;
        if self.permanents.get(id)?.status().phased_out
            || !def.faces.iter().any(|face| states(&face.abilities))
            || !states(&InterpEnv::object(self, id)?.characteristics.abilities)
        {
            return None;
        }
        let crate::memory::ChoiceValue::Color(chosen) =
            self.memories.get(id)?.choice("chosenColor")?
        else {
            return None;
        };
        // The choice is kept as the letter of the color.
        let at = ["W", "U", "B", "R", "G"].iter().position(|c| c == chosen)?;
        Some(COLOR_WORDS[at].into())
    }

    /// CR 614.1a, 701.23a. Exiles the cards that `searcher` found in their own library if a rule
    /// says so. Whether it did: nothing else happens to the cards then.
    pub(super) fn exile_found_cards(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        searcher: PlayerId,
        found: &[ObjectId],
    ) -> Result<bool, Interrupt> {
        use fineprint_dsl::effect::Instruction;
        let rules = self.live_rules()?;
        let rule = rules
            .applying(RuleKind::ZoneRule, searcher)
            .find(|e| e.action() == Some(EXILE_FOUND_CARDS) && e.source.is_some());
        let Some(rule) = rule.filter(|_| !found.is_empty()) else {
            return Ok(false);
        };
        let (Some(source), Some(link)) = (rule.source, rule.modification.params.get("linkId"))
        else {
            return Ok(false);
        };
        let exiled = serde_json::json!({"ref":"BOUND","var":"$exiled"});
        let mut body = serde_json::json!([{"op":"FOLLOW_MOVE","bind":"$exiled","body":[
            {"op":"MOVE","objects":{"ref":"BOUND","var":"$found"},"toZone":"EXILE"},
            {"op":"REMEMBER","into":"LINKED","key":link,"objects":exiled}]}]);
        // CR 611.2b. The permission lasts as long as the card is exiled, also without the source.
        if let Some(permission) = rule.modification.params.get("permission")
            && let Some(steps) = body[0]["body"].as_array_mut()
        {
            steps.push(
                serde_json::json!({"op":"PLAY_PERMISSION_GRANT","objects":exiled,
                "duration":{"kind":"PERMANENT"},"who":{"ref":"CONTROLLER"},"alsoAs":permission}),
            );
        }
        let body: Vec<Instruction> =
            serde_json::from_value(body).map_err(|e| failure(e.to_string()))?;
        let mut ctx = self.linked_context(rule.controller, source);
        ctx.that_player = Some(searcher);
        let found = found.iter().copied().map(crate::interp::Referent::Object);
        ctx.bindings.insert("$found".into(), found.collect());
        self.perform_replacement(choices, ctx, "rule.found", &body)?;
        Ok(true)
    }

    /// CR 202.3, 607.2. Notes the mana values of `exiled` for each permanent with a rule that says
    /// so ([`NOTE_EXILED`]). A face-down card has none.
    pub(super) fn note_exiled(&mut self, exiled: &[ObjectId]) -> Result<(), Interrupt> {
        if exiled.is_empty() || !self.asks_for(&[NOTE_EXILED]) {
            return Ok(());
        }
        let mut cards = Vec::new();
        for &id in exiled {
            let Some(record) = self.zones.object(id) else {
                continue;
            };
            let markers = self.events.markers();
            if !markers.is_token(record.card)
                && !markers.is_copy(record.card)
                && let Some(view) = InterpEnv::object(self, id)
            {
                cards.push((record.owner, view.mana_value));
            }
        }
        let rules = self.live_rules()?;
        for (owner, n) in cards {
            let n = u32::try_from(n.max(0)).unwrap_or(u32::MAX);
            for rule in rules.applying(RuleKind::ZoneRule, owner) {
                let key = rule.modification.params.get("key").and_then(|k| k.as_str());
                if rule.action() == Some(NOTE_EXILED)
                    && let (Some(source), Some(key)) = (rule.source, key)
                {
                    let noted = self.play.used_turn.entry((source, key.to_owned()));
                    let noted = noted.or_default();
                    *noted = n.max(*noted);
                }
            }
        }
        Ok(())
    }

    /// CR 504.1, 101.3. The draws that a `DRAW_RULE` with the action `OPPONENTS_DRAW_STEP` gives the
    /// opponents of the active player in the draw step, after the active player's own draw.
    pub(super) fn draw_along(
        &mut self,
        player: PlayerId,
        choices: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt> {
        if self.game.turn().active_player() != Some(player) {
            return Ok(());
        }
        let owed: Vec<_> = (self.game.turn_order().iter().copied())
            .filter(|&p| InterpEnv::opponents(self, player, p) && !self.has_lost(p))
            .map(|p| {
                let rules = self.play.rules.applying(RuleKind::DrawRule, p);
                (p, rules.filter(|r| along(&r.modification)).count())
            })
            .collect();
        for (p, times) in owed {
            for _ in 0..times {
                for _ in 0..self.whole_draw(p, 1) {
                    let draw = EventBatch::from_events(vec![GameEvent::Draw { player: p }]);
                    crate::effects::EffectHost::emit(self, choices, draw)?;
                }
            }
        }
        Ok(())
    }

    /// How many cards `player` drew in the batches of the log from number `from` on.
    pub(super) fn draws_from(&self, from: usize, player: PlayerId) -> i64 {
        let since = u64::try_from(from).unwrap_or(u64::MAX);
        let events = self
            .events
            .log()
            .batches_since(since)
            .into_iter()
            .flat_map(|b| &b.events);
        let drawn = events.filter(|e| {
            matches!(e.instance.event(), GameEvent::Draw { player: p } if *p == player)
                && matches!(e.outcome, crate::events::Outcome::ZoneChange(_))
        });
        drawn.count() as i64
    }

    /// CR 119.4, 614.1a. `player`, who can pay `n` life, exiles cards from the library instead if a
    /// rule says so. Whether that happened.
    pub(super) fn paid_from_library(
        &mut self,
        player: PlayerId,
        n: i64,
    ) -> Result<bool, Interrupt> {
        if n <= 0 || !self.life_rule(player, LIFE_FROM_LIBRARY) {
            return Ok(false);
        }
        let library = self.zones.contents(ZoneId::Library(player));
        let Some(top) = usize::try_from(n).ok().and_then(|n| library.get(..n)) else {
            return Ok(false);
        };
        let exile = |&object: &ObjectId| GameEvent::ZoneChange {
            object,
            request: MoveRequest::new(ZoneKind::Exile),
            cause: ZoneChangeCause::Exile,
        };
        self.execute(top.iter().map(exile).collect())?;
        Ok(true)
    }

    /// How many cards `player` has drawn this turn.
    pub(super) fn drawn_this_turn(&self, player: PlayerId) -> i64 {
        self.events.history().query(&HistoryQuery {
            stat: HistoryStat::CardsDrawn,
            player: Some(player),
            scope: HistoryScope::Turn(self.game.turn().turn_number()),
        })
    }

    /// Whether a rule makes `player` reveal the first card that they draw each turn, or with
    /// `may` lets them.
    pub(super) fn shows_first_draw(&self, player: PlayerId, may: bool) -> bool {
        (self.play.rules.applying(RuleKind::ZoneRule, player)).any(|r| {
            r.action() == Some(REVEAL_FIRST_DRAW) && r.modification.params.contains_key(MAY) == may
        })
    }

    /// CR 701.20a. Reveals the drawn card `id` if a rule lets `player` reveal every card drawn.
    /// `first` is whether it is the first card that the player draws this turn.
    pub(super) fn show_draw(
        &mut self,
        player: PlayerId,
        id: ObjectId,
        first: bool,
    ) -> Result<(), Interrupt> {
        let shown = (self.play.rules.applying(RuleKind::ZoneRule, player))
            .any(|r| r.action() == Some(REVEAL_DRAWS))
            || first && self.shows_first_draw(player, false)
            || self.play.hooks.shown_on_draw.contains(&id);
        if shown && self.zones.object(id).is_some() {
            self.play
                .knowledge
                .reveal_to_all(&self.zones, id)
                .map_err(|e| failure(format!("revealed draw: {e:?}")))?;
            self.publish(Domain::CardRevealed { object: id });
        }
        Ok(())
    }

    // CR 702.94a. The first card a player draws in a turn may be revealed as it is drawn.
    // The linked trigger reads the mark, so this comes before the draw is observed. The
    // reveal itself follows the move of the card into the hand.
    pub(super) fn reveal_first_draws(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        report: &crate::replacement::BusReport,
    ) -> Result<(), Interrupt> {
        let draws: Vec<_> = report
            .executed
            .iter()
            .flat_map(|batch| &batch.events)
            .filter_map(|event| match (event.instance.event(), &event.outcome) {
                (GameEvent::Draw { player }, crate::events::Outcome::ZoneChange(moved)) => {
                    Some((*player, moved.new))
                }
                _ => None,
            })
            .collect();
        let mut seen = std::collections::BTreeSet::new();
        for &(player, id) in &draws {
            if !seen.insert(player) {
                continue;
            }
            // Every player is asked about every first draw once a card of the match offers the
            // reveal: whether the question comes up must not depend on the hidden card.
            let may = self.may_reveal_draw(id);
            let show = self.shows_first_draw(player, true) && !self.shows_first_draw(player, false);
            if !may && !self.play.reveal_offers && !show {
                continue;
            }
            let here = draws.iter().filter(|(p, _)| *p == player).count() as i64;
            if self.drawn_this_turn(player) != here {
                continue;
            }
            let name = self.face(id).map(|f| f.name.clone()).unwrap_or_default();
            // CR 701.20a. A rule lets the player reveal it, whatever card it is.
            if show {
                let request = PendingChoiceRequest {
                    request_id: choices.next_request_id(),
                    chooser: player,
                    choice_type: ChoiceType::ChooseOptionalTrigger,
                    reason: ChoiceReason {
                        cr: "CR 701.20a".into(),
                        source: Some(id),
                    },
                    min: 1,
                    max: 1,
                    hidden: true,
                    reveal_to: vec![],
                    default_on_timeout: ChoiceResponse::No,
                    options: ChoiceOptions::Enumerated(vec![ChoiceOption::Yes, ChoiceOption::No]),
                    payload: ChoicePayload::ChooseOptionalTrigger {
                        description: format!("Reveal {name} as the first card drawn this turn"),
                    },
                };
                let answer = choices.ask(request.clone())?;
                request.validate(&answer).map_err(failure)?;
                if answer == ChoiceResponse::Yes {
                    self.play.hooks.shown_on_draw.insert(id);
                }
            }
            if !may && !self.play.reveal_offers {
                continue;
            }
            let request = PendingChoiceRequest {
                request_id: choices.next_request_id(),
                chooser: player,
                choice_type: ChoiceType::ChooseOptionalTrigger,
                reason: ChoiceReason {
                    cr: "CR 702.94a".into(),
                    source: Some(id),
                },
                // A maximum of 0: nothing to decide, asked only so that the asking tells nothing.
                min: u64::from(may),
                max: u64::from(may),
                // The question itself names a card in a hidden zone.
                hidden: true,
                reveal_to: vec![],
                default_on_timeout: ChoiceResponse::No,
                options: ChoiceOptions::Enumerated(if may {
                    vec![ChoiceOption::Yes, ChoiceOption::No]
                } else {
                    vec![ChoiceOption::No]
                }),
                payload: ChoicePayload::ChooseOptionalTrigger {
                    description: if may {
                        format!("Reveal the drawn card {name}")
                    } else {
                        format!("The drawn card {name} can't be revealed")
                    },
                },
            };
            let answer = choices.ask(request.clone())?;
            request.validate(&answer).map_err(failure)?;
            if answer == ChoiceResponse::Yes {
                self.play.hooks.revealed_on_draw.insert(id);
            }
        }
        Ok(())
    }

    /// CR 103.5. While a card in the hand lets its player exchange the hand, asks whether they do.
    /// If such a card is in the match, every player is asked, so that the question tells nothing.
    pub(in crate::api) fn offer_new_hand(
        &mut self,
        player: PlayerId,
        choices: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt> {
        let offers = |d: &CardDefinitionDSL| d.faces.first().is_some_and(exchanges_hand);
        if !self.defs.values().any(offers) {
            return Ok(());
        }
        loop {
            let hand = self.zones.contents(ZoneId::Hand(player));
            let with = hand
                .iter()
                .copied()
                .find(|&id| self.face(id).is_some_and(exchanges_hand));
            let request = PendingChoiceRequest {
                request_id: choices.next_request_id(),
                chooser: player,
                choice_type: ChoiceType::ChooseOptionalTrigger,
                reason: ChoiceReason {
                    cr: "CR 103.5".into(),
                    source: with,
                },
                // A maximum of 0: nothing to decide, asked only so that the asking tells nothing.
                min: u64::from(with.is_some()),
                max: u64::from(with.is_some()),
                hidden: true,
                reveal_to: vec![],
                default_on_timeout: ChoiceResponse::No,
                options: ChoiceOptions::Enumerated(if with.is_some() {
                    vec![ChoiceOption::Yes, ChoiceOption::No]
                } else {
                    vec![ChoiceOption::No]
                }),
                payload: ChoicePayload::ChooseOptionalTrigger {
                    description: "Exile your hand and draw as many cards".into(),
                },
            };
            let answer = choices.ask(request.clone())?;
            request.validate(&answer).map_err(failure)?;
            if answer != ChoiceResponse::Yes {
                return Ok(());
            }
            let exile = |&object: &ObjectId| GameEvent::ZoneChange {
                object,
                request: MoveRequest::new(ZoneKind::Exile),
                cause: ZoneChangeCause::Exile,
            };
            self.execute(hand.iter().map(exile).collect())?;
            for _ in &hand {
                self.execute_one(GameEvent::Draw { player })?;
            }
        }
    }

    // Whether a static ability of the card in hand offers the reveal of CR 702.94a.
    fn may_reveal_draw(&self, id: ObjectId) -> bool {
        self.zones
            .object(id)
            .is_some_and(|o| o.zone.kind() == ZoneKind::Hand)
            && (self.face(id).is_some_and(Self::offers_reveal)
                || !self.granted_miracles(id).is_empty())
    }

    /// Whether an ability of the face can give miracle to other cards.
    pub(in crate::api) fn gives_reveal(face: &fineprint_dsl::card::CardFaceDSL) -> bool {
        face.abilities
            .iter()
            .any(|a| serde_json::to_string(a).is_ok_and(|text| text.contains("\"MIRACLE\"")))
    }

    /// Whether a face has a static ability that offers the reveal of CR 702.94a.
    pub(in crate::api) fn offers_reveal(face: &fineprint_dsl::card::CardFaceDSL) -> bool {
        use fineprint_dsl::ability::{AbilityAST, StaticEffect};
        let offers = |ability: &AbilityAST| {
            matches!(ability, AbilityAST::Static(s) if s
                .base
                .functions_in
                .as_ref()
                .is_some_and(|zones| zones.contains(&fineprint_dsl::expr::Zone::Hand))
                && s.effects.iter().any(|effect| matches!(effect, StaticEffect::Rule(rule)
                    if rule.kind == RuleKind::DrawRule
                        && rule.params.get("reveal").and_then(|v| v.as_str()) == Some("MAY")
                        && rule.params.get("firstDrawThisTurn").and_then(|v| v.as_bool())
                            == Some(true))))
        };
        face.abilities.iter().any(|ability| match ability {
            AbilityAST::Keyword(k) => super::combat::ALL_KEYWORDS
                .expand(k)
                .is_ok_and(|e| e.abilities.iter().any(offers)),
            other => offers(other),
        })
    }

    pub(super) fn keep_mana(
        rules: &RuleSet,
        player: PlayerId,
        mana: Option<crate::mana::ManaType>,
    ) -> bool {
        rules.applying(RuleKind::ManaRule, player).any(|e| {
            e.action() == Some("KEEP_MANA")
                && e.modification.params.get("manaType").is_none_or(|v| {
                    let Some(mana) = mana else { return false };
                    let symbol = mana.color().map_or('C', |color| color.letter());
                    v.as_str().is_some_and(|s| s.chars().eq([symbol]))
                })
        })
    }

    /// CR 101.2, 104.2a-b. This only prevents a win by effect.
    pub(super) fn win_prohibited(&self, player: PlayerId) -> Result<bool, Interrupt> {
        Ok(self
            .live_rules()?
            .applying(RuleKind::WinLoseRule, player)
            .any(|e| e.action() == Some("CANT_WIN")))
    }

    pub(super) fn loss_immunity(&self) -> Result<std::collections::BTreeSet<PlayerId>, Interrupt> {
        Ok(self.exempt_players(&self.live_rules()?, "CANT_LOSE"))
    }

    pub(super) fn exempt_players(
        &self,
        rules: &RuleSet,
        action: &str,
    ) -> std::collections::BTreeSet<PlayerId> {
        self.game
            .turn_order()
            .iter()
            .copied()
            .filter(|&p| {
                rules
                    .applying(RuleKind::WinLoseRule, p)
                    .any(|e| e.action() == Some(action))
            })
            .collect()
    }

    pub(super) fn graveyard_abilities_lost(&self, p: PlayerId) -> bool {
        self.may_lose_graveyard_abilities()
            && self
                .live_rules()
                .is_ok_and(|rules| rules.graveyard_abilities_lost(p))
    }

    /// Whether a card of the match or an effect could make cards in graveyards lose their
    /// abilities. Without one, that needs no look at all rules in force.
    pub(super) fn may_lose_graveyard_abilities(&self) -> bool {
        let mut effects = self.play.hooks.flow.post.rule_effects();
        self.uses_text(&["\"LOSE_ABILITIES\""])
            || effects.any(|(_, e)| RuleSet::removes_graveyard_abilities(&e.modification))
    }

    /// Whether a card of the match or an effect could give spells an ability that triggers when
    /// they are cast. Without one, that needs no look at all rules in force either.
    pub(super) fn may_grant_cast_triggers(&self) -> bool {
        let mut effects = self.play.hooks.flow.post.rule_effects();
        self.uses_text(&["\"GRANT_CAST_TRIGGER\""])
            || effects.any(|(_, e)| {
                let action = e.modification.params.get("action");
                action.is_some_and(|v| v == "GRANT_CAST_TRIGGER")
            })
    }

    // CR 601.2a, 601.2h. Preview and payment test the same spell,
    // but only the latter has completed the move to the stack.
    fn matches_spell_grant(
        &self,
        entry: &crate::layers::RuleEntry,
        p: PlayerId,
        id: ObjectId,
    ) -> bool {
        self.object(id)
            .is_some_and(|view| self.matches_spell_view(entry, p, view))
    }

    /// Match the announced face, including after the zone transfer
    /// (CR 601.2a–b). A grant does not confer a casting permission.
    pub(super) fn matches_spell_view(
        &self,
        entry: &crate::layers::RuleEntry,
        p: PlayerId,
        view: crate::interp::ObjectView,
    ) -> bool {
        let id = view.id;
        if !self.describes_spell(entry, p, view) {
            return false;
        }
        // CR 601.2i. "The first ... each turn" counts the matching spells cast before this one.
        let Some(raw) = entry.modification.params.get("castOrdinal") else {
            return true;
        };
        let Some(ordinal @ (1 | 2)) = raw.as_u64() else {
            return false;
        };
        let earlier = self
            .play
            .cast
            .iter()
            .filter(|(caster, spell)| {
                *caster == p && spell.id != id && self.describes_spell(entry, p, spell.clone())
            })
            .take(ordinal as usize)
            .count();
        earlier + 1 == ordinal as usize
    }

    /// Whether `castOrigin` and `spells` of the entry describe the spell `view`.
    fn describes_spell(
        &self,
        entry: &crate::layers::RuleEntry,
        p: PlayerId,
        mut view: crate::interp::ObjectView,
    ) -> bool {
        use fineprint_dsl::expr::{ObjectSelectorAST, Zone};
        let params = &entry.modification.params;
        let id = view.id;
        if let Some(origin) = params.get("castOrigin") {
            // A spell cast earlier can have left the stack since.
            let from = match self.zones.object(id).map(|record| record.zone) {
                Some(ZoneId::Stack) | None => self.recorded_cast_origin(id),
                here => here,
            };
            if origin == "NOT_HAND" {
                if from.is_none_or(|zone| zone == ZoneId::Hand(p)) {
                    return false;
                }
            } else {
                let expected = match origin.as_str() {
                    Some("HAND") => ZoneId::Hand(p),
                    Some("GRAVEYARD") => ZoneId::Graveyard(p),
                    Some("EXILE") => ZoneId::Exile,
                    _ => return false,
                };
                if from != Some(expected) {
                    return false;
                }
            }
        }
        // CR 106.3. The spells that some mana from such a source was spent on.
        if let Some(quality) = params.get("manaFrom") {
            let history = self.memories.get(id).and_then(|m| m.spell_history());
            let quality = quality.as_str().unwrap_or_default();
            if history.is_none_or(|h| h.mana_from(quality) == 0) {
                return false;
            }
        }
        let Some(ObjectSelectorAST::Filter(filter)) = params
            .get("spells")
            .and_then(|v| serde_json::from_value(v.clone()).ok())
        else {
            return false;
        };
        if filter.zones.as_deref() != Some(&[Zone::Stack])
            || filter.count.is_some()
            || filter.ordering.is_some()
        {
            return false;
        }
        view.controller = Some(p);
        view.zone = Zone::Stack;
        filter.predicate.as_deref().is_none_or(|test| {
            crate::interp::eval_predicate_object(self, &Self::rule_context(entry), test, &view)
                .unwrap_or(false)
        })
    }

    // CR 601.2i, 702.40, 702.85. Each instance supplies a
    // separate trigger. A copy made directly on the stack is not cast.
    pub(super) fn granted_cast_triggers(
        &self,
        rules: &RuleSet,
        id: ObjectId,
        controller: PlayerId,
    ) -> Vec<fineprint_dsl::ability::AbilityAST> {
        use fineprint_dsl::ability::{AbilityAST, AbilityBase, KeywordInstanceAST};
        use fineprint_dsl::expr::Zone;
        let mut grants = Vec::new();
        for entry in rules.applying(RuleKind::ZoneRule, controller) {
            if entry.action() != Some("GRANT_CAST_TRIGGER")
                || !self.matches_spell_grant(entry, controller, id)
            {
                continue;
            }
            let params = &entry.modification.params;
            let Some(keyword) = params
                .get("keyword")
                .and_then(|s| s.as_str())
                .filter(|k| super::cast_grants::free_keyword(k))
            else {
                continue;
            };
            let count = match params.get("count") {
                None => 1,
                Some(n) if n == 2 => 2,
                _ => continue,
            };
            for _ in 0..count {
                grants.push(AbilityAST::Keyword(KeywordInstanceAST::new(
                    AbilityBase::new(format!("cast.grant.{}", grants.len())),
                    keyword.to_owned(),
                )));
            }
        }
        // CR 113.6b. The spell can have the keyword by a static ability of its own.
        let own = self.face(id).map_or(&[][..], |face| &face.abilities);
        for rule in own.iter().flat_map(|a| match a {
            AbilityAST::Static(_) => self.functioning_rules(a, id, controller, Zone::Stack),
            _ => vec![],
        }) {
            let keyword = rule.params.get("keyword").and_then(|k| k.as_str());
            if super::cast_grants::is_own_grant(&rule)
                && let Some(keyword) = keyword.filter(|k| super::cast_grants::free_keyword(k))
            {
                grants.push(AbilityAST::Keyword(KeywordInstanceAST::new(
                    AbilityBase::new(format!("cast.grant.{}", grants.len())),
                    keyword.to_owned(),
                )));
            }
        }
        grants.extend(self.granted_cost_triggers(rules, id, controller));
        grants
    }

    pub(super) fn granted_methods(&self, p: PlayerId, id: ObjectId) -> Vec<PaymentMethod> {
        let Ok(rules) = self.live_rules() else {
            return vec![];
        };
        rules
            .applying(RuleKind::PaymentMethod, p)
            .filter(|e| {
                if e.action() == Some("GRANT_SPELL_METHOD") {
                    self.matches_spell_grant(e, p, id)
                } else {
                    !e.modification.params.contains_key("spells")
                        || self.combat_selects(e, "spells", id)
                }
            })
            .filter_map(|e| {
                let params = &e.modification.params;
                if e.action() == Some("GRANT_SPELL_METHOD")
                    && params.get("method").is_some_and(|v| v == "assist")
                {
                    return Some(PaymentMethod::Assist);
                }
                if let Some(label) = params.get("method").and_then(|v| v.as_str()) {
                    return [
                        PaymentMethod::Convoke,
                        PaymentMethod::Delve,
                        PaymentMethod::Improvise,
                    ]
                    .into_iter()
                    .find(|m| m.label() == label);
                }
                PaymentMethod::from_keyword_id(params.get("keyword")?.as_str()?)
            })
            .collect()
    }

    /// CR 609.4. What an `ADD_POWER` rule adds: its number, or its value as its source sees it.
    pub(super) fn added_power(&self, e: &crate::layers::RuleEntry) -> i64 {
        let Some(raw) = e.modification.params.get("amount") else {
            return 0;
        };
        if let Some(n) = raw.as_u64() {
            return u32::try_from(n).map_or(0, i64::from);
        }
        serde_json::from_value(raw.clone())
            .ok()
            .and_then(|v| crate::interp::eval_value(self, &Self::rule_context(e), &v).ok())
            .map_or(0, |n| n.max(0))
    }

    // CR 702.184c. Read characteristics on resolution, falling back to last known information.
    pub(super) fn station_count(&self, p: PlayerId, tapped: ObjectId) -> Result<i64, Interrupt> {
        let Some(card) = self.object(tapped).or_else(|| self.lki(tapped)) else {
            return Ok(0);
        };
        let mut use_toughness = false;
        let mut bonus = 0_i64;
        for e in self.live_rules()?.applying(RuleKind::StationSubstitute, p) {
            let params = &e.modification.params;
            if let Some(raw) = params.get("creatures") {
                let matched = match serde_json::from_value(raw.clone()) {
                    Ok(fineprint_dsl::expr::ObjectSelectorAST::Filter(filter))
                        if !params.contains_key("bound:creatures") =>
                    {
                        let ctx = Self::rule_context(e);
                        crate::interp::select_filtered(self, &ctx, &filter, Some(&card))
                            .is_ok_and(|r| r.items.contains(&tapped))
                    }
                    _ => self.combat_selects(e, "creatures", tapped),
                };
                if !matched {
                    continue;
                }
            }
            if params
                .get("action")
                .is_some_and(|action| action == "ADD_POWER")
            {
                bonus = bonus.saturating_add(self.added_power(e));
            }
            match params.get("characteristic").and_then(|v| v.as_str()) {
                Some("TOUGHNESS") => use_toughness = true,
                Some("POWER") => use_toughness = false,
                _ => {}
            }
        }
        let count = if use_toughness {
            card.toughness.unwrap_or_default()
        } else {
            card.power.unwrap_or_default().saturating_add(bonus)
        };
        Ok(count.max(0))
    }
}
