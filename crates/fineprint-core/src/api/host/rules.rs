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
use fineprint_dsl::ability::RuleKind;

impl RuleSet {
    pub(super) fn graveyard_abilities_lost(&self, p: PlayerId) -> bool {
        self.applying(RuleKind::ZoneRule, p)
            .any(|e| Self::removes_graveyard_abilities(&e.modification))
    }
}

impl World {
    pub(super) fn life_prohibited(&self, p: PlayerId, delta: i64) -> bool {
        let action = match delta.cmp(&0) {
            std::cmp::Ordering::Greater => "CANT_GAIN_LIFE",
            std::cmp::Ordering::Less => "CANT_LOSE_LIFE",
            std::cmp::Ordering::Equal => return false,
        };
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
            if !may && !self.play.reveal_offers {
                continue;
            }
            let here = draws.iter().filter(|(p, _)| *p == player).count() as i64;
            let total = self.events.history().query(&HistoryQuery {
                stat: HistoryStat::CardsDrawn,
                player: Some(player),
                scope: HistoryScope::Turn(self.game.turn().turn_number()),
            });
            if total != here {
                continue;
            }
            let name = self.face(id).map(|f| f.name.clone()).unwrap_or_default();
            let request = PendingChoiceRequest {
                request_id: choices.next_request_id(),
                chooser: player,
                choice_type: ChoiceType::ChooseOptionalTrigger,
                reason: ChoiceReason {
                    cr: "CR 702.94a".into(),
                    source: Some(id),
                },
                min: 1,
                max: 1,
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

    // Whether a static ability of the card in hand offers the reveal of CR 702.94a.
    fn may_reveal_draw(&self, id: ObjectId) -> bool {
        self.zones
            .object(id)
            .is_some_and(|o| o.zone.kind() == ZoneKind::Hand)
            && self.face(id).is_some_and(Self::offers_reveal)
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

    pub(super) fn keep_mana(rules: &RuleSet, player: PlayerId) -> bool {
        rules
            .applying(RuleKind::ManaRule, player)
            .any(|e| e.action() == Some("KEEP_MANA"))
    }

    pub(super) fn loss_immunity(&self) -> Result<std::collections::BTreeSet<PlayerId>, Interrupt> {
        let rules = self.live_rules()?;
        Ok(self
            .game
            .turn_order()
            .iter()
            .copied()
            .filter(|&p| {
                rules
                    .applying(RuleKind::WinLoseRule, p)
                    .any(|e| e.action() == Some("CANT_LOSE"))
            })
            .collect())
    }

    pub(super) fn graveyard_abilities_lost(&self, p: PlayerId) -> bool {
        self.live_rules()
            .is_ok_and(|rules| rules.graveyard_abilities_lost(p))
    }

    pub(super) fn granted_methods(&self, p: PlayerId, id: ObjectId) -> Vec<PaymentMethod> {
        let Ok(rules) = self.live_rules() else {
            return vec![];
        };
        rules
            .applying(RuleKind::PaymentMethod, p)
            .filter(|e| {
                !e.modification.params.contains_key("spells")
                    || self.combat_selects(e, "spells", id)
            })
            .filter_map(|e| {
                let params = &e.modification.params;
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

    // CR 702.184c. Read characteristics on resolution, falling back to last known information.
    pub(super) fn station_count(&self, p: PlayerId, tapped: ObjectId) -> Result<i64, Interrupt> {
        let Some(card) = self.object(tapped).or_else(|| self.lki(tapped)) else {
            return Ok(0);
        };
        let mut count = card.power;
        for e in self.live_rules()?.applying(RuleKind::StationSubstitute, p) {
            let params = &e.modification.params;
            if let Some(raw) = params.get("creatures") {
                let matched = match serde_json::from_value(raw.clone()) {
                    Ok(fineprint_dsl::expr::ObjectSelectorAST::Filter(filter))
                        if !params.contains_key("bound:creatures") =>
                    {
                        let mut ctx = crate::interp::EvalContext::new(e.controller);
                        ctx.source = e.source;
                        crate::interp::select_filtered(self, &ctx, &filter, Some(&card))
                            .is_ok_and(|r| r.items.contains(&tapped))
                    }
                    _ => self.combat_selects(e, "creatures", tapped),
                };
                if !matched {
                    continue;
                }
            }
            match params.get("characteristic").and_then(|v| v.as_str()) {
                Some("TOUGHNESS") => count = card.toughness,
                Some("POWER") => count = card.power,
                _ => {}
            }
        }
        Ok(count.unwrap_or(0).max(0))
    }
}
