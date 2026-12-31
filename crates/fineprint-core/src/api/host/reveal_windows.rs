// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! When a card revealed in a hand starts and stops being revealed (REQ-CORE-004, CR 701.20a,
//! 702.49b, 702.57b, 702.94b). [`crate::knowledge::Knowledge`] keeps the records and ends them
//! when the card leaves the hand.
use super::*;
use crate::events::Step;
use crate::knowledge::RevealedUntil;
use crate::layers::RuleSet;
use fineprint_dsl::ability::{Trigger, TriggeredAbilityAST};

/// The action of a `ZONE_RULE` for players who play with their hands revealed. With `objects` it
/// is about these cards in their hands only.
const REVEAL_HAND: &str = "REVEAL_HAND";

/// Whether the whole hand of `player` is revealed.
pub(super) fn shows_hand(rules: &RuleSet, player: PlayerId) -> bool {
    rules
        .applying(fineprint_dsl::ability::RuleKind::ZoneRule, player)
        .any(|e| e.action() == Some(REVEAL_HAND) && !e.modification.params.contains_key("objects"))
}

impl World {
    fn keep_revealed(&mut self, card: ObjectId, until: RevealedUntil) -> Result<(), Interrupt> {
        self.play
            .knowledge
            .reveal_until(&self.zones, card, until)
            .map_err(|e| failure(e.to_string()))
    }

    /// CR 701.20a. The single cards that `players` play with revealed stay so as long as a rule
    /// says it.
    pub(super) fn show_single_cards(&mut self, players: &[PlayerId]) -> Result<(), Interrupt> {
        let mut shown = std::collections::BTreeSet::new();
        for &p in players {
            let rules = self
                .play
                .rules
                .applying(fineprint_dsl::ability::RuleKind::ZoneRule, p)
                .filter(|e| {
                    e.action() == Some(REVEAL_HAND) && e.modification.params.contains_key("objects")
                });
            for rule in rules {
                let mut cards = self.zones.contents(ZoneId::Hand(p));
                cards.retain(|&id| self.combat_selects(rule, "objects", id));
                shown.extend(cards);
            }
        }
        for &card in &shown {
            self.keep_revealed(card, RevealedUntil::Ruled)?;
        }
        self.play.knowledge.keep_ruled(&shown);
        Ok(())
    }

    /// CR 702.49b, 702.57b. The ability `ability_id` of `source` was put onto the stack as
    /// `entry`. If that is forecast or ninjutsu from the hand of `player`, the card stays
    /// revealed.
    pub(super) fn begin_activation_reveal(
        &mut self,
        player: PlayerId,
        source: ObjectId,
        ability_id: &str,
        entry: ObjectId,
    ) -> Result<(), Interrupt> {
        let in_hand = |o: &crate::zones::ObjectRecord| o.zone == ZoneId::Hand(player);
        if !self.zones.object(source).is_some_and(in_hand) {
            return Ok(());
        }
        if self.is_keyword_activation(source, ability_id, "FORECAST") {
            self.keep_revealed(source, RevealedUntil::UpkeepEnds)?;
        }
        if self.is_keyword_activation(source, ability_id, "NINJUTSU") {
            self.keep_revealed(source, RevealedUntil::LeavesStack(entry))?;
        }
        Ok(())
    }

    /// CR 701.20a, 702.94a. `card` was revealed as it was drawn; the ability that this triggers
    /// is not on the stack yet.
    pub(super) fn begin_miracle_reveal(&mut self, card: ObjectId) -> Result<(), Interrupt> {
        self.keep_revealed(card, RevealedUntil::Placed)
    }

    /// CR 702.94b. The triggered `ability` of `source` is put onto the stack as `entry`. If the
    /// reveal of `source` triggered it, the card stays revealed until it leaves the stack.
    pub(super) fn begin_trigger_reveal(
        &mut self,
        source: ObjectId,
        ability: &TriggeredAbilityAST,
        entry: ObjectId,
    ) -> Result<(), Interrupt> {
        let by_reveal = matches!(&ability.trigger, Trigger::Event(m)
            if m.filters.as_ref().is_some_and(|f| f.contains_key("miracle")));
        let revealed = |w: &World| {
            w.play
                .knowledge
                .is_revealed_until(&w.zones, source, RevealedUntil::Placed)
        };
        if by_reveal && revealed(self) {
            self.keep_revealed(source, RevealedUntil::LeavesStack(entry))?;
        }
        Ok(())
    }

    /// CR 701.20a. A player is about to receive priority: what was not put onto the stack by now
    /// keeps no card revealed.
    pub(super) fn priority_nears(&mut self) {
        self.play
            .knowledge
            .end_reveals(|until| until == RevealedUntil::Placed);
        self.play.knowledge.prune_reveals(&self.zones);
        self.prune_keyword_links();
    }

    /// CR 701.20a. The ability `entry` left the stack, in any way.
    pub(super) fn end_stack_reveal(&mut self, entry: ObjectId) {
        self.play
            .knowledge
            .end_reveals(|until| until == RevealedUntil::LeavesStack(entry));
    }

    /// Everything left the stack at once.
    pub(super) fn end_stack_reveals(&mut self) {
        self.play
            .knowledge
            .end_reveals(|until| matches!(until, RevealedUntil::LeavesStack(_)));
    }

    /// CR 702.57b. A phase or `step` begins.
    pub(super) fn end_upkeep_reveals(&mut self, step: Option<Step>) {
        if step != Some(Step::Upkeep) {
            self.play
                .knowledge
                .end_reveals(|until| until == RevealedUntil::UpkeepEnds);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::host::host_tests::world;
    use crate::api::test_support::{P1, P2};
    use crate::permanent::{AttackState, AttackTarget};
    use crate::sandbox::{SandboxCommand, SandboxHost};
    use serde_json::json;

    /// Two cards in the hand of player 1, the first of them with `keyword`.
    fn holding(keyword: &str) -> (World, ObjectId, ObjectId) {
        let (mut w, attacker) = world(3, 2);
        let hand = GameStartHost::hand(&w, P1);
        let shown = hand[0];
        for (id, creature) in [(attacker, true), (shown, true), (hand[1], false)] {
            let card = w.zones.object(id).unwrap().card;
            let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
            face.abilities.clear();
            if creature {
                face.card_types = vec!["Creature".into()];
                face.power = Some(fineprint_dsl::expr::ValueExpressionAST::Literal(2));
                face.toughness = Some(fineprint_dsl::expr::ValueExpressionAST::Literal(2));
            }
            if id == shown {
                let free = json!({"cost": "PAY_MANA", "mana": "{0}"});
                let ability = json!({"kind": "ACTIVATED", "abilityId": "f", "cost": [free],
                    "effect": [{"op": "GAIN_LIFE", "player": {"ref": "CONTROLLER"},
                        "amount": {"LITERAL": 1}}]});
                let params = if keyword == "FORECAST" {
                    json!({"ability": ability})
                } else {
                    json!({"cost": free})
                };
                face.abilities = vec![
                    serde_json::from_value(json!({"kind": "KEYWORD", "abilityId": "k",
                        "keyword": keyword, "params": params}))
                    .unwrap(),
                ];
            }
        }
        w.game.set_active_player(Some(P1)).unwrap();
        w.game.set_turn_number(1);
        w.begin_turn(P1).unwrap();
        if keyword == "NINJUTSU" {
            w.begin_phase(Phase::Combat).unwrap();
            let target = AttackTarget::Player(P2);
            w.permanents
                .set_attack(attacker, AttackState::Attacking(Some(target)))
                .unwrap();
            w.begin_step(Step::DeclareBlockers).unwrap();
            w.permanents.set_blocked(attacker, false).unwrap();
        } else {
            w.begin_phase(Phase::Beginning).unwrap();
            w.begin_step(Step::Upkeep).unwrap();
        }
        (w, shown, hand[1])
    }
    fn activate(w: &mut World, shown: ObjectId) -> ObjectId {
        let action = ChoiceResponse::Activate {
            object: shown,
            ability_id: "k.k0".into(),
        };
        assert!(w.priority_actions(P1).contains(&action));
        w.take_action(P1, &action, &mut ChoiceContext::auto_default())
            .unwrap();
        w.play.stack.last().unwrap().id
    }
    fn draws_miracle() -> (World, ObjectId) {
        let (mut w, shown, _) = holding("MIRACLE");
        w.begin_miracle_reveal(shown).unwrap();
        (w, shown)
    }
    /// Whether the card stays revealed, as the match checkpoint has it.
    fn open(w: &World) -> bool {
        let mut out = vec![];
        w.play.encode(&w.permanents, &mut out);
        out.windows(14).any(|b| b == b"revealed-until")
    }

    // REQ-CORE-004, REQ-NFR-006. CR 702.57b: any phase, and any step but an upkeep step.
    #[test]
    fn req_core_004_forecast_reveal_ends_with_the_upkeep() {
        let (mut w, shown, _) = holding("FORECAST");
        assert!(!open(&w));
        let entry = activate(&mut w, shown);
        assert!(open(&w));
        w.pop_entry(entry);
        w.priority_nears();
        w.begin_step(Step::Upkeep).unwrap();
        assert!(open(&w), "only an upkeep step began");
        let before = w.clone();
        w.begin_step(Step::Draw).unwrap();
        assert!(!open(&w));
        let mut w = before.clone();
        w.begin_phase(Phase::PrecombatMain).unwrap();
        assert!(!open(&w));
        for (phase, step, ends) in [
            (Phase::Beginning, Some(Step::Upkeep), false),
            (Phase::Beginning, Some(Step::Draw), true),
            (Phase::PostcombatMain, None, true),
        ] {
            let mut w = before.clone();
            SandboxHost::apply(
                &mut w,
                &SandboxCommand::JumpToPhaseStep {
                    phase,
                    step,
                    clear_stack: true,
                    clear_combat: false,
                },
            )
            .unwrap();
            assert_eq!(open(&w), !ends, "{phase:?} {step:?}");
        }
    }

    // REQ-CORE-004. CR 702.49b, 701.20a.
    #[test]
    fn req_core_004_ninjutsu_reveal_ends_when_the_ability_leaves_the_stack() {
        let (mut w, shown, _) = holding("NINJUTSU");
        let entry = activate(&mut w, shown);
        assert!(open(&w));
        w.begin_step(Step::CombatDamage).unwrap();
        w.priority_nears();
        assert!(open(&w));
        let mut cleared = w.clone();
        cleared.play.stack.clear();
        cleared.end_stack_reveals();
        assert!(!open(&cleared));
        let mut left = w.clone();
        left.pop_entry(entry);
        assert!(!open(&left));
        assert!(
            left.play
                .knowledge
                .can_identify(&left.zones, P2, shown)
                .unwrap()
        );
        w.resolve_top(&mut ChoiceContext::auto_default()).unwrap();
        assert!(!open(&w), "it entered");
    }

    // REQ-CORE-004. CR 701.20a, 702.94b: until the trigger leaves the stack, or at once if it is
    // not there when a player would receive priority.
    #[test]
    fn req_core_004_miracle_reveal_waits_for_its_ability() {
        let (mut w, _) = draws_miracle();
        assert!(open(&w));
        w.priority_nears();
        assert!(!open(&w), "never placed");

        let (mut w, shown) = draws_miracle();
        let card = w.zones.object(shown).unwrap().card;
        let abilities = w.defs[&card].faces[0].abilities.clone();
        let trigger = abilities
            .iter()
            .filter_map(|a| match a {
                fineprint_dsl::ability::AbilityAST::Keyword(k) => {
                    super::super::combat::ALL_KEYWORDS.expand(k).ok()
                }
                _ => None,
            })
            .flat_map(|e| e.abilities)
            .find_map(|a| match a {
                fineprint_dsl::ability::AbilityAST::Triggered(t) => Some(t),
                _ => None,
            })
            .expect("the linked trigger");
        let (one, two) = (ObjectId::new(901), ObjectId::new(902));
        w.begin_trigger_reveal(shown, &trigger, one).unwrap();
        w.begin_trigger_reveal(shown, &trigger, two).unwrap();
        w.priority_nears();
        assert!(open(&w));
        w.pop_entry(one);
        assert!(open(&w), "the other is still on the stack");
        w.pop_entry(two);
        assert!(!open(&w));
        // Another ability of the card that triggers later keeps nothing revealed.
        w.begin_trigger_reveal(shown, &trigger, one).unwrap();
        assert!(!open(&w));
    }

    // REQ-CORE-004. CR 800.4a: the card leaves the game with its owner.
    #[test]
    fn req_core_004_reveal_ends_when_its_player_leaves() {
        let (mut w, shown, _) = holding("FORECAST");
        activate(&mut w, shown);
        assert!(open(&w));
        w.game.player_mut(P1).unwrap().set_designation(
            crate::sba::LOST_THE_GAME,
            crate::state::DesignationValue::Flag,
        );
        w.departures().unwrap();
        assert!(!open(&w));
    }
}
