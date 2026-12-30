// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! What a card in an opening hand says about beginning the game on the battlefield, and the
//! delayed triggers of a revealed card (CR 103.6; REQ-FMT-001, REQ-EVENT-002).
use super::environment::context;
use super::*;
use crate::casting::CastState as _;
use crate::support::{OPENING_PLAYER, opening_entry, opening_per_opponent, opening_reveal};
use crate::triggers::EventField;
use fineprint_dsl::ability::AbilityAST;
use fineprint_dsl::effect::Instruction;
use serde_json::json;

const BEGIN: &str = "BEGIN_ON_BATTLEFIELD";

impl World {
    fn opening_marker(
        &self,
        id: ObjectId,
        name: &str,
    ) -> Option<&fineprint_dsl::ability::KeywordInstanceAST> {
        self.face(id)?.abilities.iter().find_map(|a| match a {
            AbilityAST::Keyword(k) if k.keyword == name => Some(k),
            _ => None,
        })
    }

    /// CR 103.6a. Whether the card `id` in `p`'s opening hand lets `p` do something now.
    pub(super) fn opening_eligible(&self, p: PlayerId, id: ObjectId) -> bool {
        self.opening_marker(id, "REVEAL_FROM_OPENING_HAND")
            .is_some()
            || self.opening_marker(id, BEGIN).is_some_and(|k| {
                opening_entry(k)
                    .is_ok_and(|terms| !terms.not_starting || self.starting_player != Some(p))
            })
    }

    /// CR 103.6a. `p` begins the game with `object` on the battlefield. Gives whether a card was
    /// exiled for it, which another choice of `p` may have named.
    pub(super) fn begin_on_battlefield(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        p: PlayerId,
        object: ObjectId,
    ) -> Result<bool, Interrupt> {
        let terms = match self.opening_marker(object, BEGIN) {
            Some(k) => opening_entry(k).map_err(failure)?,
            None => return Ok(false),
        };
        let you = json!({"ref":"CONTROLLER"});
        let entered = if let Some(kind) = terms.counter {
            let card = self.zones.object(object).map(|o| o.card);
            let mut counters = serde_json::Map::new();
            counters.insert(kind, json!({"LITERAL":1}));
            let step = json!({"op":"MOVE","objects":{"ref":"SELF"},"toZone":"BATTLEFIELD",
                "underControlOf":you,"entryCounters":counters});
            let step: Instruction = serde_json::from_value(step).map_err(broken)?;
            self.instruction(choices, &context(p, object), &step)?;
            card.and_then(|card| self.zones.object_of_card(card))
                .is_some_and(|new| self.permanents.get(new).is_some())
        } else {
            self.put_onto_battlefield(choices, p, object)?
        };
        if !entered || !terms.exile {
            return Ok(false);
        }
        let step = json!({"op":"MOVE","toZone":"EXILE",
            "objects":{"zones":["HAND"],"pred":"OWNED_BY","player":you},
            "choice":{"chooser":you,"kind":"OBJECTS","min":{"LITERAL":1},"max":{"LITERAL":1},
                "hidden":true}});
        let step: Instruction = serde_json::from_value(step).map_err(broken)?;
        self.instruction(choices, &context(p, object), &step)?;
        Ok(true)
    }

    /// CR 103.6b, 603.7. The delayed triggers that revealing `object` creates. One about each
    /// opponent's first spell of the game is one trigger for each of them, created before any
    /// spell is cast, so that the first one it sees is the first of the game.
    pub(super) fn opening_triggers(&mut self, p: PlayerId, object: ObjectId) -> Result<(), String> {
        let mut pending = Vec::new();
        for a in self.face(object).into_iter().flat_map(|f| &f.abilities) {
            if let AbilityAST::Keyword(k) = a
                && k.keyword == "REVEAL_FROM_OPENING_HAND"
                && let Some(action) = opening_reveal(k)?
            {
                pending.push((action, opening_per_opponent(k)));
            }
        }
        for (action, per_opponent) in pending {
            let about: Vec<_> = if per_opponent {
                let players = self.game.turn_order().to_vec();
                players
                    .into_iter()
                    .filter(|&q| self.are_opponents(p, q))
                    .map(|q| BTreeMap::from([(OPENING_PLAYER.to_owned(), EventField::Player(q))]))
                    .collect()
            } else {
                vec![BTreeMap::new()]
            };
            for captured in about {
                self.play
                    .hooks
                    .flow
                    .delayed
                    .register(object, p, action.clone(), captured, true);
            }
        }
        Ok(())
    }
}
