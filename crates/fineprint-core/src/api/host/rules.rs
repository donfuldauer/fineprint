// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Procedure-specific live rule queries (REQ-DSL-013, CR-052).

use super::*;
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
