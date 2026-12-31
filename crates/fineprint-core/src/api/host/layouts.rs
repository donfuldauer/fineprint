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

impl World {
    /// CR 709.5c. How many halves of the permanent `id` are unlocked.
    pub(super) fn open_doors(&self, id: ObjectId) -> usize {
        let open = doors(self.permanents.get(id));
        usize::from(open.left_unlocked) + usize::from(open.right_unlocked)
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
                        } else if play::shows_flipped(p, d) {
                            // CR 731.2h.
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
        // CR 709.3b, 709.4, 709.5: doors restrict abilities only on the battlefield.
        let zone = self.zones.object(id).map(|o| o.zone);
        let d = doors(self.permanents.get(id));
        [SplitHalf::Left, SplitHalf::Right]
            .into_iter()
            .filter(|&h| match zone {
                Some(ZoneId::Battlefield) => d.is_unlocked(h),
                Some(ZoneId::Stack) => {
                    (h == SplitHalf::Right) == self.play.back_faces.contains(&id)
                }
                _ => true,
            })
            .filter_map(|h| self.room_half(id, h))
            .collect()
    }

    /// CR 709.5c. The unlocked doors of the permanents that `p` controls.
    pub(super) fn unlocked_doors(&self, p: PlayerId) -> i64 {
        let open = |id: ObjectId| {
            let permanent = self.permanents.get(id).filter(|p| !p.status().phased_out);
            let d = doors(permanent);
            i64::from(d.left_unlocked) + i64::from(d.right_unlocked)
        };
        (self.permanents.ids().into_iter())
            .filter(|&id| open(id) > 0 && self.live_controller(id) == Some(p))
            .fold(0, |n, id| n.saturating_add(open(id)))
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

    /// CR 709.5f, 709.5g. `chooser` unlocks a locked half of the Room `id`, or with `locks` instead
    /// locks an unlocked one. Without such a half nothing happens.
    pub(super) fn turn_door(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        chooser: PlayerId,
        id: ObjectId,
        locks: bool,
    ) -> Result<(), Interrupt> {
        let Some(room) = self.permanents.get(id).filter(|p| !p.status().phased_out) else {
            return Ok(());
        };
        let now = doors(Some(room));
        let ways: Vec<(String, SplitHalf, bool)> = [SplitHalf::Left, SplitHalf::Right]
            .into_iter()
            .filter(|&half| self.room_half(id, half).is_some())
            .map(|half| (half, now.is_unlocked(half)))
            .filter(|(_, open)| locks || !open)
            .map(|(half, open)| {
                let way = unlock_kind(half);
                let word = if open {
                    way.trim_start_matches("UN").to_owned()
                } else {
                    way.to_owned()
                };
                (word, half, open)
            })
            .collect();
        let words: Vec<String> = ways.iter().map(|w| w.0.clone()).collect();
        let chosen = match words.as_slice() {
            [] => return Ok(()),
            [only] => only.clone(),
            _ => super::replacement::text(choices, chooser, id, "DOOR", words)?,
        };
        let Some(&(_, half, open)) = ways.iter().find(|w| w.0 == chosen) else {
            return Err(failure("expected a door of the Room".into()));
        };
        if !open {
            return self.unlock_door(id, half);
        }
        self.permanents
            .clear_designation(id, unlock_kind(half))
            .map_err(|e| failure(e.to_string()))?;
        self.refresh_statics(&[id])
    }

    // CR 709.5h, 709.5i: evaluate abilities only after changing the designation.
    pub(super) fn unlock_door(&mut self, id: ObjectId, half: SplitHalf) -> Result<(), Interrupt> {
        let change = unlock_half(doors(self.permanents.get(id)), half);
        self.permanents
            .set_designation(id, unlock_kind(half), crate::state::DesignationValue::Flag)
            .map_err(|e| failure(e.to_string()))?;
        self.refresh_statics(&[id])?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::host::host_tests::world;
    use crate::api::test_support::P1;
    use crate::events::ZoneChangeCause;
    use fineprint_dsl::card::FaceKind;
    use serde_json::json;

    #[test]
    // CR 709.3b, 709.4, 709.5, 113.6b.
    fn req_obj_002_room_zone_abilities() {
        let (mut w, id) = world(0, 0);
        let card = w.zones.object(id).unwrap().card;
        let def = Arc::make_mut(&mut w.defs).get_mut(&card).unwrap();
        def.layout = LayoutBehavior::Room;
        def.faces.push(def.faces[0].clone());
        def.faces[0].face_kind = FaceKind::LeftHalf;
        def.faces[0].name = "left".into();
        def.faces[1].face_kind = FaceKind::RightHalf;
        def.faces[1].name = "right".into();
        def.faces[1].abilities =
            vec![serde_json::from_value(json!({
            "kind":"TRIGGERED","abilityId":"grave","functionsIn":["GRAVEYARD"],
            "trigger":{"mode":"EVENT","event":{"kind":"PHASED_IN"}},
            "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":1}}]
        })).unwrap()];
        assert!(w.active_faces(id).is_empty());
        let grave = w
            .move_card(id, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
            .unwrap();
        assert_eq!(w.active_faces(grave).len(), 2);
        assert!(w.active_faces_with(grave, |_| true).is_empty());
        w.detect_events(&[TriggerEvent::new(vec![EventKind::PhasedIn])])
            .unwrap();
        assert_eq!(w.play.waiting.len(), 1);
        let spell = w
            .move_card(grave, ZoneKind::Stack, Some(P1), ZoneChangeCause::Other)
            .unwrap();
        assert_eq!(w.active_faces(spell).len(), 1);
        assert_eq!(w.active_faces(spell)[0].name, "left");
        w.play.back_faces.insert(spell);
        assert_eq!(w.active_faces(spell).len(), 1);
        assert_eq!(w.active_faces(spell)[0].name, "right");
    }
}
