// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Melding two cards that are not on the battlefield (CR 701.42, 713.6; REQ-OBJ-002). They enter
//! as one permanent with its combined back face up, so only that permanent enters, and only its
//! abilities see the entry.
use super::*;
use crate::effects::StateHost;
use crate::interp::{EvalContext, Referent};
use fineprint_dsl::card::FaceKind;
use fineprint_dsl::effect::Instruction;
use fineprint_dsl::expr::ObjectSelectorAST;
use serde_json::json;

const ENTRANT: &str = "$meldEntrant";

impl World {
    /// Whether `id` is about to enter as a melded permanent.
    pub(super) fn melds(&self, id: ObjectId) -> bool {
        self.play.melding.is_some_and(|(object, _)| object == id)
    }

    /// CR 701.42a, 713.1a. Makes the permanent `id` one object with the card `partner`.
    pub(super) fn unite(&mut self, id: ObjectId, partner: CardId) -> Result<(), Interrupt> {
        let card = self
            .zones
            .object(id)
            .ok_or_else(|| failure("missing melded permanent".into()))?
            .card;
        let p = self.permanents.get_mut(id).map_err(broken)?;
        p.melded = true;
        p.components = vec![card, partner];
        p.sync_top_face();
        Ok(())
    }

    /// `MELD`: the two selected cards enter as one permanent under the control of the effect's
    /// controller; `attacking`: tapped and attacking. Cards that can't be melded stay where they
    /// are (CR 701.42c).
    pub(super) fn meld_cards(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        objects: &ObjectSelectorAST,
        attacking: bool,
    ) -> Result<(), Interrupt> {
        let mut ids = crate::interp::select_objects(self, ctx, objects)
            .map_err(broken)?
            .items;
        ids.sort_unstable();
        let &[first, second] = ids.as_slice() else {
            return Ok(());
        };
        if ids.iter().any(|&id| self.permanents.get(id).is_some()) {
            let step = Instruction::Meld {
                objects: objects.clone(),
            };
            return crate::effects::execute_state_instruction(self, choices, ctx, &step);
        }
        if !self.can_meld(first, second) {
            return Ok(());
        }
        // The permanent keeps the card whose definition has the combined back face (CR 713.5c).
        let carries = self
            .own_definition(first)
            .is_some_and(|d| d.faces.iter().any(|f| f.face_kind == FaceKind::MeldResult));
        let (first, second) = if carries {
            (first, second)
        } else {
            (second, first)
        };
        let cards = [first, second].map(|id| self.zones.object(id).map(|o| o.card));
        let [Some(card), Some(partner)] = cards else {
            return Ok(());
        };
        let mut step = json!({"op":"MOVE","objects":{"ref":"BOUND","var":ENTRANT},
            "toZone":"BATTLEFIELD","underControlOf":{"ref":"CONTROLLER"}});
        if attacking {
            step["tapped"] = json!(true);
            step["attacking"] = json!(true);
        }
        let step: Instruction = serde_json::from_value(step).map_err(broken)?;
        let mut inner = ctx.clone();
        inner
            .bindings
            .insert(ENTRANT.into(), vec![Referent::Object(first)]);
        let before = self.clone();
        self.play.melding = Some((first, partner));
        // CR 603.6a. Nothing sees the entry before both cards are one permanent.
        let entered = self.assemble_entry(&before, |w| {
            let moved = w.move_action(choices, &inner, &step);
            w.play.melding = None;
            moved?;
            let new = w.zones.object_of_card(card);
            let Some(new) = new.filter(|&id| w.permanents.get(id).is_some()) else {
                return Ok(None);
            };
            w.zones.fold_component(second).map_err(broken)?;
            w.unite(new, partner)?;
            Ok(Some(new))
        });
        self.play.melding = None;
        let entered = entered?;
        self.place_entry_lore(choices)?;
        let Some(object) = entered else {
            return Ok(());
        };
        self.combine_stickers(object, second)?;
        self.note_keyword_action(crate::effects::KeywordAction::Melded { object })
            .map_err(Interrupt::Error)
    }
}
