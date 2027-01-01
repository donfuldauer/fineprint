// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Assist (REQ-CAST-001, CR 702.132a): another player may pay generic mana of a spell's total cost.
use super::*;
use crate::casting::{CastKind, CastRequest, LockedCost, ManaPart};
use crate::choice::{ChoicePayload, ChoiceResponse};
use crate::effects::EffectHost;
use crate::keywords::PaymentMethod;
use crate::memory::ChoiceValue;
use fineprint_dsl::ability::CostAST;
use fineprint_dsl::mana::{ManaCostDSL, ManaSymbol};

/// Where the memory of a spell has the other player who spent mana to cast it.
pub(super) const HELPER: &str = "assist.helper";
const CR: &str = "CR 702.132a";

impl World {
    /// Whether the spell `id` that `p` casts has assist, printed or given by an effect.
    fn has_assist(&self, p: PlayerId, id: ObjectId) -> bool {
        let hidden = |o: &crate::zones::ObjectRecord| o.face_down && o.zone != ZoneId::Exile;
        let printed = !self.zones.object(id).is_some_and(hidden)
            && self
                .face(id)
                .is_some_and(|f| play::keyword(f, PaymentMethod::Assist.keyword_id()));
        printed || self.granted_methods(p, id).contains(&PaymentMethod::Assist)
    }

    /// The other players who can make mana for the generic part of `total`, and how much each.
    fn helpers(&self, p: PlayerId, id: ObjectId, total: &LockedCost) -> Vec<(PlayerId, u64)> {
        let ManaPart::Payable(mana) = total.mana() else {
            return vec![];
        };
        if mana.generic == 0 || !self.has_assist(p, id) {
            return vec![];
        }
        let others = self.game.turn_order().iter().copied();
        others
            .filter(|&q| q != p && !self.has_lost(q))
            .map(|q| {
                (
                    q,
                    mana.generic.min(self.available_pool(q, None).len() as u64),
                )
            })
            .filter(|&(_, most)| most > 0)
            .collect()
    }

    /// CR 601.2f, 702.132a. What is left of `total` for the caster if the other player who can pay
    /// the most does so.
    pub(super) fn helped_total(&self, req: &CastRequest, total: &LockedCost) -> Option<LockedCost> {
        if !matches!(req.kind, CastKind::Spell { .. }) {
            return None;
        }
        let helpers = self.helpers(req.caster, req.object, total);
        let most = helpers.into_iter().map(|(_, most)| most).max()?;
        total.assisted(most)
    }

    /// CR 702.132a. Before `p` pays `total` for the spell `id`, `p` may choose another player, who
    /// may pay generic mana. Returns what is left to pay if that player does.
    pub(super) fn ask_for_assist(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        p: PlayerId,
        id: ObjectId,
        total: &LockedCost,
    ) -> Result<Option<LockedCost>, Interrupt> {
        let helpers = self.helpers(p, id, total);
        if helpers.is_empty() {
            return Ok(None);
        }
        // Choosing oneself is choosing nobody.
        let mut players: Vec<PlayerId> = helpers.iter().map(|(q, _)| *q).collect();
        players.push(p);
        players.sort_unstable();
        let payload = ChoicePayload::ChoosePlayer { players };
        let default = ChoiceResponse::SubmitPlayer { player: p };
        let answer = super::replacement::ask_with_reason(choices, p, id, payload, default, CR)?;
        let ChoiceResponse::SubmitPlayer { player: helper } = answer else {
            return Err(failure("expected a player".into()));
        };
        let Some(&(_, most)) = helpers.iter().find(|(q, _)| *q == helper) else {
            return Ok(None);
        };
        let offered: Vec<u32> = (0..=u32::try_from(most).unwrap_or(u32::MAX)).collect();
        let amount = Self::ask_number(choices, (helper, id), &offered, false)?;
        if amount == 0 {
            return Ok(None);
        }
        let mana = ManaCostDSL::new(vec![ManaSymbol::Generic(amount)])
            .map_err(|e| failure(format!("assist: {e:?}")))?;
        if !self.pay_unless_cost(choices, helper, &[CostAST::PayMana { mana }], Some(id))? {
            return Ok(None);
        }
        self.memories
            .get_mut_or_default(id)
            .set_choice(HELPER, ChoiceValue::Player(helper));
        Ok(total.assisted(u64::from(amount)))
    }

    /// The other player who spent mana to cast the spell `id`.
    pub(super) fn helper_of(&self, id: ObjectId) -> Option<PlayerId> {
        match self.memories.get(id)?.choice(HELPER)? {
            ChoiceValue::Player(p) => Some(*p),
            _ => None,
        }
    }
}
