// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Permissions to play the cards that are in a zone of another player at the time, and static
//! permissions that depend on the top card of a library (REQ-DSL-010; CR 401.5, 601.3).
use super::shared_natives::{Params, invalid, only, read, read_opt};
use super::*;
use crate::effects::{ExpiryHook, PlayPermission};
use crate::interp::{self, EvalContext, InterpEnv};
use fineprint_dsl::ability::{RuleKind, RuleModification};
use fineprint_dsl::effect::DurationAST;
use fineprint_dsl::expr::{PredicateAST, Zone};

/// A zone of `owner` whose cards `who` may play for a while.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct OpenZone {
    who: PlayerId,
    owner: PlayerId,
    /// The hand; otherwise the top card of the library.
    hand: bool,
    /// Mana of any color can be spent to cast these spells.
    any_color: bool,
    source: Option<ObjectId>,
}

crate::rename::rename_ids!(OpenZone { source } keep { who, owner, hand, any_color });

impl OpenZone {
    pub(super) fn encode(&self, out: &mut Vec<u8>) {
        self.who.encode_canonical(out);
        self.owner.encode_canonical(out);
        self.hand.encode_canonical(out);
        self.any_color.encode_canonical(out);
        self.source.encode_canonical(out);
    }

    fn grant(&self, object: ObjectId) -> PlayPermission {
        PlayPermission {
            object,
            who: self.who,
            also_as: Some(
                if self.any_color {
                    "PLAY:ANY_COLOR"
                } else {
                    "PLAY"
                }
                .to_owned(),
            ),
            exile_on_graveyard: false,
            source: self.source,
            granted_by: self.who,
            limit: None,
            until_next_grant: false,
            enters_tapped: false,
            only_if: None,
        }
    }
}

/// The parameter with a test of the top card of the library, without which a rule doesn't apply.
pub(super) const TOP_CARD: &str = "topCard";

/// The test that `rule` makes of the top card, if it is sound.
pub(super) fn top_card_test(rule: &RuleModification) -> Option<PredicateAST> {
    let library = rule.params.get("zone").is_some_and(|z| z == "LIBRARY");
    let kind = matches!(
        rule.kind,
        RuleKind::CastPermission | RuleKind::PlayPermission
    ) || rule.kind == RuleKind::ZoneRule
        && rule
            .params
            .get("action")
            .is_some_and(|a| a == "LOOK_AT_TOP");
    if !library || !kind {
        return None;
    }
    serde_json::from_value(rule.params.get(TOP_CARD)?.clone()).ok()
}

/// Whether one of these abilities functions while its card is in a library.
pub(super) fn works_in_library(abilities: &[fineprint_dsl::ability::AbilityAST]) -> bool {
    abilities.iter().any(|a| {
        matches!(a, fineprint_dsl::ability::AbilityAST::Static(s)
            if s.base.functions_in.as_ref().is_some_and(|z| z.contains(&Zone::Library)))
    })
}

impl World {
    /// Whether the top card of the library of `p` meets the test of `rule`.
    pub(super) fn top_card_meets(
        &self,
        rule: &RuleModification,
        p: PlayerId,
        source: ObjectId,
    ) -> bool {
        let (Some(test), Some(&top)) = (top_card_test(rule), self.library(p).first()) else {
            return false;
        };
        let ctx = self.linked_context(p, source);
        InterpEnv::object(self, top)
            .is_some_and(|o| interp::eval_predicate_object(self, &ctx, &test, &o) == Ok(true))
    }

    // CR 601.3, 611.2c. The permission is about whatever card is there at the time.
    pub(super) fn open_zone(
        &mut self,
        ctx: &EvalContext,
        params: &Params,
    ) -> Result<(), Interrupt> {
        only(params, &["players", "zone", "duration", "anyColor"])?;
        let zone: String = read(params, "zone")?;
        let hand = zone == "HAND";
        if !hand && zone != "LIBRARY_TOP" {
            return Err(invalid());
        }
        let any_color = read_opt::<bool>(params, "anyColor")?.unwrap_or(false);
        let duration: DurationAST = read(params, "duration")?;
        let hook: ExpiryHook = self.hook(&duration)?;
        for owner in self.native_players(ctx, params)? {
            let zone = OpenZone {
                who: ctx.controller,
                owner,
                hand,
                any_color,
                source: ctx.source,
            };
            self.play.hooks.open_zones.push((zone, hook.clone()));
        }
        self.refresh_rules()
    }

    /// Brings the permissions of open zones up to date with the cards that are there now. Only
    /// what the player knows is offered: the top card is shown to them, a hand is not.
    pub(super) fn follow_open_zones(&mut self) -> Result<(), Interrupt> {
        for (zone, hook) in self.play.hooks.open_zones.clone() {
            let cards = if zone.hand {
                let mut cards = self.zones.contents(ZoneId::Hand(zone.owner));
                cards.retain(|&id| {
                    self.play.knowledge.can_identify(&self.zones, zone.who, id) == Ok(true)
                });
                cards
            } else {
                let top = self.library(zone.owner).first().copied();
                if let Some(top) = top {
                    self.play
                        .knowledge
                        .set_position_known(&self.zones, zone.who, zone.owner, 0, top)
                        .map_err(|e| failure(format!("library top: {e:?}")))?;
                }
                top.into_iter().collect()
            };
            let grants = &mut self.play.hooks.grants;
            grants.retain(|(g, h)| {
                *h != hook || cards.contains(&g.object) || *g != zone.grant(g.object)
            });
            for id in cards {
                let new = (zone.grant(id), hook.clone());
                if !grants.contains(&new) {
                    grants.push(new);
                }
            }
        }
        Ok(())
    }
}
