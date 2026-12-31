// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Native effects whose result lasts: creature types noted for a permanent, and a change of a
//! card's owner (REQ-DSL-010, REQ-DSL-012).
use super::replacement::text;
use super::*;
use crate::effects::{self, EffectHost};
use crate::events::{EventBatch, ZoneChangeCause};
use crate::interp::{self, EvalContext, InterpEnv};
use crate::memory::{ChoiceValue as Stored, NOTED_TYPE};
use fineprint_dsl::expr::{ObjectSelectorAST, PlayerSelectorAST, ReferenceAST, Zone};

type Params = std::collections::BTreeMap<String, serde_json::Value>;

fn invalid() -> Interrupt {
    broken("invalid parameter of a native effect")
}

/// One card whose owner changes, and where it goes then.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct NewOwner {
    card: ObjectSelectorAST,
    owner: PlayerSelectorAST,
    to: Option<Zone>,
}

impl World {
    /// `{objects}`: for each of the objects the controller notes one of its creature types that
    /// hasn't been noted for the source.
    pub(super) fn note_creature_type(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        params: &Params,
    ) -> Result<(), Interrupt> {
        let selector: ObjectSelectorAST = match params.get("objects") {
            Some(v) if params.len() == 1 => {
                serde_json::from_value(v.clone()).map_err(|_| invalid())?
            }
            _ => return Err(invalid()),
        };
        let objects = interp::select_objects(self, ctx, &selector)
            .map_err(|_| invalid())?
            .items;
        let Some(source) = ctx.source.filter(|id| self.permanents.get(*id).is_some()) else {
            return Ok(());
        };
        let vocab = RulesVocabulary::bundled().map_err(|_| invalid())?;
        for id in objects {
            let Some(view) = InterpEnv::object(self, id).or_else(|| InterpEnv::lki(self, id))
            else {
                continue;
            };
            let noted = |name: &String| {
                let memory = self.memories.get(source);
                memory.is_some_and(|m| m.choice(&format!("{NOTED_TYPE}{name}")).is_some())
            };
            let types: Vec<String> = view
                .characteristics
                .subtypes
                .iter()
                .filter(|name| vocab.is_subtype_of("Creature", name) && !noted(name))
                .cloned()
                .collect();
            let name = match types.as_slice() {
                [] => continue,
                [only] => only.clone(),
                _ => text(choices, ctx.controller, source, "CREATURE_TYPE", types)?,
            };
            let key = format!("{NOTED_TYPE}{name}");
            self.memories
                .get_mut_or_default(source)
                .set_choice(&key, Stored::CreatureType(name));
        }
        self.refresh_statics(&[source])
    }

    /// CR 108.3. `{cards:[{card, owner, to?}]}`: players become the owners of cards for good, all
    /// at once, and the cards are put where `to` says. `SELF` is the card of the source in whatever
    /// zone it is now. Nothing happens unless every card is found, as an exchange needs both.
    pub(super) fn change_owners(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        params: &Params,
    ) -> Result<(), Interrupt> {
        let wanted: Vec<NewOwner> = match params.get("cards") {
            Some(v) if params.len() == 1 => {
                serde_json::from_value(v.clone()).map_err(|_| invalid())?
            }
            _ => return Err(invalid()),
        };
        let mut found = std::collections::BTreeMap::new();
        for new in &wanted {
            if !matches!(
                new.to,
                None | Some(Zone::Hand | Zone::Graveyard | Zone::Exile)
            ) {
                return Err(invalid());
            }
            let cards = match &new.card {
                ObjectSelectorAST::Ref(ReferenceAST::SelfRef) => {
                    let card = ctx.source.and_then(|id| {
                        let live = self.zones.object(id).map(|o| o.card);
                        live.or_else(|| self.lki.get(id).map(|record| record.card()))
                    });
                    let id = card.and_then(|card| self.zones.object_of_card(card));
                    id.into_iter().collect()
                }
                other => {
                    interp::select_objects(self, ctx, other)
                        .map_err(|_| invalid())?
                        .items
                }
            };
            let owners = effects::players_of(self, ctx, &new.owner)?;
            let ([id], [owner]) = (cards.as_slice(), owners.as_slice()) else {
                return Ok(());
            };
            // CR 111.7. A token has no card that somebody could own afterwards.
            let real = self.zones.object(*id).is_some_and(|o| {
                !self.events.markers().is_token(o.card)
                    && !matches!(o.zone, ZoneId::Stack | ZoneId::Battlefield)
            });
            if !real || found.insert(*id, (*owner, new.to)).is_some() {
                return Ok(());
            }
        }
        if found.is_empty() {
            return Err(invalid());
        }
        let mut moves = Vec::new();
        for (id, (owner, to)) in found {
            let here = self.zones.object(id).map(|o| o.zone);
            self.zones
                .set_owner(id, owner)
                .map_err(|e| failure(e.to_string()))?;
            // CR 400.3. A card is in no hand, library or graveyard but its owner's.
            let kind = match (to, here) {
                (Some(Zone::Hand), _) | (None, Some(ZoneId::Hand(_))) => ZoneKind::Hand,
                (Some(Zone::Graveyard), _) | (None, Some(ZoneId::Graveyard(_))) => {
                    ZoneKind::Graveyard
                }
                (None, Some(ZoneId::Library(_))) => ZoneKind::Library,
                (Some(Zone::Exile), Some(zone)) if zone != ZoneId::Exile => ZoneKind::Exile,
                _ => continue,
            };
            if here != Some(ZoneId::of(kind, owner)) {
                moves.push(GameEvent::ZoneChange {
                    object: id,
                    request: MoveRequest::new(kind),
                    cause: ZoneChangeCause::Other,
                });
            }
        }
        if !moves.is_empty() {
            self.emit(choices, EventBatch::from_events(moves))?;
        }
        Ok(())
    }
}
