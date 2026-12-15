// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Live alternative spell faces and Room doors (REQ-OBJ-002).
use super::*;
use crate::layouts::actions::{UnlockTrigger, unlock_half, unlock_kind, unlock_triggers};
use crate::layouts::{RoomDoors, RoomLayout, RoomQuery};
use crate::objects::SplitHalf;
use crate::permanent::Permanent;
use crate::triggers::{EventField, TriggerEvent};
use fineprint_dsl::ability::{EventKind, FilterValue};
use fineprint_dsl::card::{CardFaceDSL, LayoutBehavior};

fn doors(p: Option<&Permanent>) -> RoomDoors {
    let open = |half| p.is_some_and(|p| p.designations().contains_key(unlock_kind(half)));
    RoomDoors {
        left_unlocked: open(SplitHalf::Left),
        right_unlocked: open(SplitHalf::Right),
    }
}

// CR 709.5: the controlled door designations determine the visible base.
pub(crate) fn room_base(
    def: &CardDefinitionDSL,
    zone: ZoneKind,
    back: bool,
    permanent: Option<&Permanent>,
    vocab: &RulesVocabulary,
) -> Option<crate::objects::Characteristics> {
    let mut query = RoomQuery::new(zone).with_doors(doors(permanent));
    if zone == ZoneKind::Stack {
        query = query.with_cast(if back {
            SplitHalf::Right
        } else {
            SplitHalf::Left
        });
    }
    RoomLayout.base_characteristics(def, &query, vocab).ok()
}

impl World {
    pub(super) fn room_half(&self, id: ObjectId, half: SplitHalf) -> Option<&CardFaceDSL> {
        let def = self.defs.get(&self.zones.object(id)?.card)?;
        if def.layout != LayoutBehavior::Room {
            return None;
        }
        def.faces.get(usize::from(half == SplitHalf::Right))
    }

    pub(super) fn active_faces(&self, id: ObjectId) -> Vec<&CardFaceDSL> {
        self.active_faces_with(id, |player| self.graveyard_abilities_lost(player))
    }

    pub(super) fn active_faces_with(
        &self,
        id: ObjectId,
        graveyard_suppressed: impl FnOnce(PlayerId) -> bool,
    ) -> Vec<&CardFaceDSL> {
        if let Some(p) = self.permanents.get(id) {
            if p.status().face_down {
                return vec![];
            }
            if !p.melded && !p.components.is_empty() {
                return p
                    .components
                    .iter()
                    .filter(|c| !p.hidden_parts.contains(c))
                    .filter_map(|card| {
                        let d = self.defs.get(card)?;
                        if p.transformed
                            && matches!(
                                d.layout,
                                LayoutBehavior::DfcNonmodal | LayoutBehavior::DfcToken
                            )
                        {
                            d.faces.get(1)
                        } else {
                            d.faces.first()
                        }
                    })
                    .collect();
            }
        }
        if let Some(ZoneId::Graveyard(p)) = self.zones.object(id).map(|o| o.zone)
            && graveyard_suppressed(p)
        {
            return Vec::new();
        }
        if self.room_half(id, SplitHalf::Left).is_none() {
            return self.face(id).into_iter().collect();
        }
        let d = doors(self.permanents.get(id));
        [SplitHalf::Left, SplitHalf::Right]
            .into_iter()
            .filter(|&h| d.is_unlocked(h))
            .filter_map(|h| self.room_half(id, h))
            .collect()
    }

    // CR 709.5e: timing and the stack check are supplied by the special-action registry.
    pub(super) fn may_unlock(&self, id: ObjectId, p: PlayerId, half: SplitHalf) -> bool {
        let Some(permanent) = self.permanents.get(id) else {
            return false;
        };
        if self.room_half(id, half).is_none()
            || permanent.status().phased_out
            || doors(Some(permanent)).is_unlocked(half)
        {
            return false;
        }
        use crate::memory::CharacteristicsProvider;
        let board = Board::of(self);
        let env = GameEnvironment::new(&self.game, &board);
        let provider = LayeredProvider::new(self.game.effects(), &env);
        provider
            .controller(id)
            .unwrap_or_else(|| permanent.controller())
            == p
    }

    // CR 709.5h, 709.5i: evaluate abilities only after changing the designation.
    pub(super) fn unlock_door(&mut self, id: ObjectId, half: SplitHalf) -> Result<(), Interrupt> {
        let change = unlock_half(doors(self.permanents.get(id)), half);
        self.permanents
            .set_designation(id, unlock_kind(half), crate::state::DesignationValue::Flag)
            .map_err(|e| failure(e.to_string()))?;
        let events: Vec<_> = unlock_triggers(&change)
            .into_iter()
            .map(|trigger| {
                let label = match trigger {
                    UnlockTrigger::Unlocked(side) => unlock_kind(side),
                    UnlockTrigger::FullyUnlocked => "FULLY_UNLOCKED",
                };
                TriggerEvent::new(vec![EventKind::DesignationGained])
                    .with_object(Some(id), Some(id))
                    .with_field("kind", EventField::Value(FilterValue::Name(label.into())))
            })
            .collect();
        self.detect_events(&events)
    }
}
