// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Discrete printed stickers (CR 123). Sheet and marker indices identify a
//! physical sticker even when two selected sheets have the same definition.

use super::*;
use crate::choice::{AllowedValues, ChoicePayload, ChoiceValue};
use crate::events::{CounterTarget, Outcome};
use crate::interp::{self, EvalContext, InterpEnv};
use crate::layers::{Affected, ContinuousEffect, EffectOrigin, LayerModification};
use crate::triggers::{EventField, TriggerEvent};
use fineprint_base::ids::EffectId;
use fineprint_dsl::ability::{AbilityAST, EventKind, Layer};
use fineprint_dsl::effect::StickerKind;

const STRIDE: u32 = 64;

#[derive(Debug, Clone)]
pub(super) struct Placement {
    pub(super) object: ObjectId,
    pub(super) after: u32,
    pub(super) effects: Vec<EffectId>,
}

crate::rename::rename_ids!(Placement { object } keep { after, effects });

/// The number of different vowels on the name sticker that the last PUT_STICKER of the source put.
const UNIQUE_VOWELS: &str = "action.sticker.uniqueVowels";

/// The number of different letters among a, e, i, o, u and y in `words`.
pub(super) fn unique_vowels(words: &str) -> usize {
    words
        .chars()
        .map(|c| c.to_ascii_lowercase())
        .filter(|c| "aeiouy".contains(*c))
        .collect::<std::collections::BTreeSet<_>>()
        .len()
}

#[derive(Debug, Clone)]
struct Sticker {
    slot: u32,
    kind: StickerKind,
    cost: u8,
    label: String,
    effects: Vec<(Layer, LayerModification)>,
}

fn choose(
    choices: &mut ChoiceContext<'_>,
    player: PlayerId,
    source: ObjectId,
    prompt: &str,
    options: Vec<String>,
) -> Result<usize, Interrupt> {
    if options.len() == 1 {
        return Ok(0);
    }
    let first = options
        .first()
        .ok_or_else(|| broken("no sticker options"))?
        .clone();
    let reply = replacement::ask_with_reason(
        choices,
        player,
        source,
        ChoicePayload::ChooseOptionOrValue {
            option_type: prompt.into(),
            allowed: AllowedValues::Texts(options.clone()),
        },
        ChoiceResponse::SubmitChoiceValue {
            value: ChoiceValue::Text(first),
        },
        "CR 123.3",
    )?;
    let ChoiceResponse::SubmitChoiceValue {
        value: ChoiceValue::Text(value),
    } = reply
    else {
        return Err(refused(choices, "choose a listed sticker option"));
    };
    options
        .iter()
        .position(|s| s == &value)
        .ok_or_else(|| refused(choices, "option unavailable"))
}

impl World {
    fn sticker(&self, owner: PlayerId, slot: u32, after: u32) -> Option<Sticker> {
        let id = self
            .play
            .chosen_sheets
            .get(&owner)?
            .get((slot / STRIDE) as usize)?;
        let def = self.catalog.get(id)?;
        let data = def.sticker_sheet.as_ref()?;
        let face = def.faces.first()?;
        let mut effects = vec![];
        let index = (slot % STRIDE) as usize;
        let (kind, cost, text) = match index {
            0..=2 => {
                let words = data.names[index].clone();
                effects.push((
                    Layer::L3,
                    LayerModification::InsertNameSticker {
                        after,
                        words: words.clone(),
                    },
                ));
                (StickerKind::Name, 0, words)
            }
            3..=4 => {
                let split = usize::from(data.ability_split);
                let abilities = if index == 3 {
                    face.abilities.get(..split)?
                } else {
                    face.abilities.get(split..)?
                };
                for (n, ability) in abilities.iter().enumerate() {
                    let mut gift = ability.clone();
                    let base = match &mut gift {
                        AbilityAST::Keyword(a) => &mut a.base,
                        AbilityAST::Static(a) => &mut a.base,
                        AbilityAST::Triggered(a) => &mut a.base,
                        AbilityAST::Activated(a) => &mut a.base,
                        AbilityAST::Replacement(a) => &mut a.base,
                        AbilityAST::Spell(_) => return None,
                    };
                    // Every grant has its own activation / trigger limits.
                    base.ability_id = format!("sticker.{slot}.{n}");
                    effects.push((Layer::L6, LayerModification::AddAbility(gift)));
                }
                (
                    StickerKind::Ability,
                    data.ability_costs[index - 3],
                    format!("Ability {}", index - 2),
                )
            }
            5..=6 => {
                let stats = &data.stats[index - 5];
                effects.push((
                    Layer::L7b,
                    LayerModification::SetPt {
                        power: Some(i64::from(stats.power)),
                        toughness: Some(i64::from(stats.toughness)),
                    },
                ));
                (
                    StickerKind::PowerToughness,
                    stats.tickets,
                    format!("{}/{}", stats.power, stats.toughness),
                )
            }
            i if i < 7 + usize::from(data.art_count) => {
                (StickerKind::Art, 0, format!("Art {}", i - 6))
            }
            _ => return None,
        };
        let label = format!(
            "Sheet {} · {} · {} · {} tickets",
            slot / STRIDE + 1,
            index + 1,
            text,
            cost
        );
        Some(Sticker {
            slot,
            kind,
            cost,
            label,
            effects,
        })
    }

    fn stick(
        &mut self,
        owner: PlayerId,
        sticker: Sticker,
        object: ObjectId,
        after: u32,
    ) -> Result<(), Interrupt> {
        let timestamp = self
            .game
            .stamp_sticker(object, sticker.slot)
            .map_err(broken)?;
        let mut effects = vec![];
        for (layer, modification) in sticker.effects {
            let effect = ContinuousEffect {
                source: None,
                controller: owner,
                timestamp,
                layer,
                is_cda: false,
                origin: EffectOrigin::Resolved,
                affected: Affected::Objects([object].into()),
                modification,
            };
            effects.push(self.game.register_effect(effect, None).map_err(broken)?);
        }
        self.play.stickers.insert(
            (owner, sticker.slot),
            Placement {
                object,
                after,
                effects,
            },
        );
        Ok(())
    }

    pub(super) fn place_sticker(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        objects: &ObjectSelectorAST,
        kind: Option<StickerKind>,
    ) -> Result<(), Interrupt> {
        let owner = ctx.controller;
        let tells = ctx.source.filter(|_| self.uses_turn_fact(UNIQUE_VOWELS));
        let tell = |w: &mut Self, n: usize| {
            if let Some(id) = tells {
                let n = crate::memory::ChoiceValue::Number(i64::try_from(n).unwrap_or_default());
                w.memories
                    .get_mut_or_default(id)
                    .set_choice(UNIQUE_VOWELS, n);
            }
        };
        tell(self, 0);
        let Some(sheets) = self.play.chosen_sheets.get(&owner) else {
            return Ok(());
        };
        let tickets = self.game.player(owner).map_or(0, |p| p.counter("ticket"));
        let available: Vec<_> = (0..sheets.len() as u32 * STRIDE)
            .filter(|&slot| !self.play.stickers.contains_key(&(owner, slot)))
            .filter_map(|slot| self.sticker(owner, slot, 0))
            .filter(|s| kind.is_none_or(|k| s.kind == k) && i64::from(s.cost) <= tickets)
            .collect();
        if available.is_empty() {
            return Ok(());
        }
        let candidates: Vec<_> = interp::select_objects(self, ctx, objects)
            .map_err(broken)?
            .items
            .into_iter()
            .filter(|&id| {
                self.zones
                    .object(id)
                    .is_some_and(|r| r.owner == owner && r.zone.kind().is_public())
            })
            .collect();
        let Some(&first) = candidates.first() else {
            return Ok(());
        };
        let source = ctx.source.unwrap_or(first);
        let i = choose(
            choices,
            owner,
            source,
            "Sticker recipient",
            candidates
                .iter()
                .map(|&id| crate::view::object_wire(id))
                .collect(),
        )?;
        let object = candidates[i];
        let i = choose(
            choices,
            owner,
            source,
            "Place sticker",
            available.iter().map(|s| s.label.clone()).collect(),
        )?;
        let selected = &available[i];
        let after = if selected.kind == StickerKind::Name {
            let view = self
                .object(object)
                .ok_or_else(|| broken("missing sticker host"))?;
            let count = view
                .characteristics
                .names
                .iter()
                .map(|name| {
                    name.split_whitespace()
                        .filter(|part| !part.bytes().all(|b| b == b'_'))
                        .count()
                })
                .max()
                .unwrap_or(0);
            choose(
                choices,
                view.controller.unwrap_or(owner),
                source,
                "Insert after word",
                (0..=count).map(|n| n.to_string()).collect(),
            )? as u32
        } else {
            0
        };
        if selected.cost > 0 {
            self.execute_one(GameEvent::RemoveCounters {
                target: CounterTarget::Player(owner),
                kind: "ticket".into(),
                amount: i64::from(selected.cost),
            })?;
        }
        let sticker = self
            .sticker(owner, selected.slot, after)
            .ok_or_else(|| broken("missing selected sticker"))?;
        let vowels = match sticker.effects.as_slice() {
            [(_, LayerModification::InsertNameSticker { words, .. })] => unique_vowels(words),
            _ => 0,
        };
        self.stick(owner, sticker, object, after)?;
        tell(self, vowels);
        self.rebuild_statics()?;
        let event = TriggerEvent::new(vec![EventKind::StickerPlaced])
            .with_object(Some(object), Some(object))
            .with_player(owner)
            .with_field("player", EventField::Player(owner))
            .with_field(
                "kind",
                EventField::Value(
                    fineprint_dsl::ability::FilterValue::name(selected.kind.as_str())
                        .map_err(failure)?,
                ),
            );
        self.detect_events(&[event])
    }

    // CR 613.7k. Entering, attaching, transforming or turning a
    // permanent face up/down can re-stamp every one of its stickers.
    pub(super) fn sync_sticker_timestamps(&mut self) -> Result<(), Interrupt> {
        for (&(_, slot), entry) in &self.play.stickers {
            let stamp = self.game.timestamps().sticker_timestamp(entry.object, slot);
            if let Some(ts) = stamp {
                for &id in &entry.effects {
                    if self
                        .game
                        .effects()
                        .get(id)
                        .is_some_and(|e| e.timestamp != ts)
                    {
                        self.game
                            .effects_mut()
                            .set_timestamp(id, ts)
                            .map_err(broken)?;
                    }
                }
            }
        }
        Ok(())
    }

    // CR 123.5, 613.7k. Consult each transition in order, so a hidden
    // interval releases the sticker even if its card already came back.
    pub(super) fn follow_stickers(&mut self, before: &World) -> Result<(), Interrupt> {
        if self.play.stickers.is_empty() {
            return Ok(());
        }
        let moves: Vec<_> = self
            .events
            .log()
            .batches_since(self.play.cursor as u64)
            .iter()
            .flat_map(|b| &b.events)
            .filter_map(|event| match event.outcome {
                Outcome::ZoneChange(m) if m.old != m.new => Some(m),
                _ => None,
            })
            .collect();
        let mut pending = vec![];
        for (&(owner, slot), entry) in &self.play.stickers {
            let stamp = self.game.timestamps().sticker_timestamp(entry.object, slot);
            if self.zones.object(entry.object).is_some() {
                continue;
            }
            let mut object = Some(entry.object);
            for m in &moves {
                if Some(m.old) == object {
                    object = m.to.kind().is_public().then_some(m.new);
                }
            }
            if object == Some(entry.object) {
                object = before
                    .zones
                    .object(entry.object)
                    .and_then(|o| self.zones.object_of_card(o.card));
            }
            let new = object.filter(|&id| {
                self.zones
                    .object(id)
                    .is_some_and(|o| o.zone.kind().is_public())
            });
            pending.push((stamp, owner, slot, new));
        }
        pending.sort_unstable();
        for (_, owner, slot, next) in pending {
            self.relocate_sticker(owner, slot, next)?;
        }
        Ok(())
    }
    fn relocate_sticker(
        &mut self,
        owner: PlayerId,
        slot: u32,
        next: Option<ObjectId>,
    ) -> Result<(), Interrupt> {
        let old = self
            .play
            .stickers
            .remove(&(owner, slot))
            .ok_or_else(|| broken("missing sticker placement"))?;
        self.game.timestamps_mut().clear_sticker(old.object, slot);
        for effect in old.effects {
            self.game.remove_effect(effect);
        }
        if let Some(object) = next {
            let sticker = self
                .sticker(owner, slot, old.after)
                .ok_or_else(|| broken("missing continued sticker"))?;
            self.stick(owner, sticker, object, old.after)?;
        }
        Ok(())
    }

    pub(in crate::api) fn placed_stickers(
        &self,
        owner: PlayerId,
    ) -> Vec<crate::view::PlacedStickerView> {
        self.play
            .stickers
            .range((owner, 0)..=(owner, u32::MAX))
            .map(|(&(_, slot), entry)| {
                let public = self.zones.is_public_info(entry.object) == Some(true);
                crate::view::PlacedStickerView {
                    sheet_index: slot / STRIDE,
                    marker_index: slot % STRIDE,
                    object: public.then(|| crate::view::object_wire(entry.object)),
                    after: (public && slot % STRIDE < 3).then_some(entry.after),
                }
            })
            .collect()
    }

    // CR 123.5a–b. A meld keeps relative order across both sets of
    // stickers. Transfer grants without charging again or firing a new event.
    pub(super) fn combine_stickers(
        &mut self,
        first: ObjectId,
        second: ObjectId,
    ) -> Result<(), Interrupt> {
        if !self.play.stickers.values().any(|p| p.object == second) {
            return Ok(());
        }
        let mut ordered: Vec<_> = self
            .play
            .stickers
            .iter()
            .filter(|(_, p)| p.object == first || p.object == second)
            .map(|(&(owner, slot), p)| {
                (
                    self.game.timestamps().sticker_timestamp(p.object, slot),
                    owner,
                    slot,
                )
            })
            .collect();
        ordered.sort_unstable();
        for (_, owner, slot) in ordered {
            self.relocate_sticker(owner, slot, Some(first))?;
        }
        Ok(())
    }

    // CR 123.5c. A real departure, including state-based actions,
    // produces all the new objects before the owner picks one.
    pub(super) fn split_stickers(
        &mut self,
        before: &World,
        c: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt> {
        if self.play.stickers.is_empty() {
            return Ok(());
        }
        let mut groups: BTreeMap<(PlayerId, ObjectId), Vec<_>> = BTreeMap::new();
        for (&(owner, slot), p) in &self.play.stickers {
            if self.zones.object(p.object).is_none() && before.parts(p.object).len() > 1 {
                let ts = self.game.timestamps().sticker_timestamp(p.object, slot);
                groups
                    .entry((owner, p.object))
                    .or_default()
                    .push((ts, slot));
            }
        }
        for ((owner, old), mut group) in groups {
            let parts: Vec<_> = before
                .parts(old)
                .into_iter()
                .filter_map(|card| self.zones.object_of_card(card))
                .filter(|&id| {
                    self.zones
                        .object(id)
                        .is_some_and(|o| o.zone.kind().is_public())
                })
                .collect();
            if parts.is_empty() {
                continue;
            }
            let labels = parts
                .iter()
                .enumerate()
                .map(|(n, &id)| {
                    if self.zones.is_public_info(id) == Some(true) {
                        crate::view::object_wire(id)
                    } else {
                        format!("Component {}", n + 1)
                    }
                })
                .collect();
            let index = choose(c, owner, old, "Component retaining stickers", labels)?;
            group.sort_unstable();
            for (_, slot) in group {
                self.relocate_sticker(owner, slot, Some(parts[index]))?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::host::host_tests::world;
    use crate::api::test_support::{P1, P2, defs};
    use crate::choice::{ChoiceSession, Status};
    use crate::layers::StampReason;
    use fineprint_dsl::card::{StatStickerDSL, StickerSheetDSL};
    use serde_json::json;

    fn sheet() -> (World, ObjectId) {
        let (mut w, object) = world(1, 0);
        w.game
            .stamp_object(object, StampReason::EntersZone)
            .unwrap();
        let mut def = defs().remove(0);
        def.card_def_id = "test.sticker".into();
        let key = def.card_def_id.clone();
        let names = ["Marked".into(), "Fixture".into(), "Third".into()];
        let face = &mut def.faces[0];
        face.name = names.join(" ");
        face.card_types = vec!["Stickers".into()];
        face.abilities = ["FLYING", "VIGILANCE"]
            .into_iter()
            .map(|name| {
                serde_json::from_value(json!({
                    "kind":"KEYWORD","abilityId":format!("test.{name}"),"keyword":name
                }))
                .unwrap()
            })
            .collect();
        def.sticker_sheet = Some(StickerSheetDSL {
            names,
            art_count: 3,
            ability_split: 1,
            ability_costs: [2, 2],
            stats: [
                StatStickerDSL {
                    tickets: 2,
                    power: 5,
                    toughness: 3,
                },
                StatStickerDSL {
                    tickets: 3,
                    power: 1,
                    toughness: 6,
                },
            ],
        });
        Arc::make_mut(&mut w.catalog).insert(key.clone(), def.seal().unwrap());
        w.play.sticker_sheets.insert(P1, vec![key.clone()]);
        w.play.chosen_sheets.insert(P1, vec![key]);
        w.rebuild_statics().unwrap();
        (w, object)
    }

    fn place(w: &mut World, owner: PlayerId, object: ObjectId, kind: &str) {
        let ctx = super::super::environment::context(owner, object);
        let i = serde_json::from_value(
            json!({"op":"PUT_STICKER","objects":{"ref":"SELF"},"kind":kind}),
        )
        .unwrap();
        w.instruction(&mut ChoiceContext::auto_default(), &ctx, &i)
            .unwrap();
    }

    // REQ-LAYER-005. CR 123.4, 611.3. No manual recount between
    // placing a sticker and the host leaving the battlefield.
    #[test]
    fn req_layer_005_sticker_count_follows_real_zone_changes() {
        let (mut w, source) = sheet();
        let card = w.zones.object(source).unwrap().card;
        let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
        face.abilities.push(
            serde_json::from_value(json!({
                "abilityId":"test.stickered","kind":"STATIC",
                "condition":{"pred":"COMPARE","cmp":"GE","lhs":{"COUNT":{
                    "zones":["BATTLEFIELD"],"pred":"HAS_DESIGNATION","kind":"STICKERED"}},
                    "rhs":{"LITERAL":1}},
                "effects":[{"type":"CHAR","layer":"7c","affected":{"ref":"SELF"},
                    "modification":{"op":"MODIFY_PT","power":2,"toughness":1}}]
            }))
            .unwrap(),
        );
        w.rebuild_statics().unwrap();
        let other = w
            .move_card(
                w.library(P1)[0],
                ZoneKind::Battlefield,
                Some(P1),
                ZoneChangeCause::Other,
            )
            .unwrap();
        assert_eq!(w.object(source).unwrap().power, Some(2));
        place(&mut w, P1, other, "ART");
        assert_eq!(w.object(source).unwrap().power, Some(4));
        let grave = w
            .move_card(other, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
            .unwrap();
        assert_eq!(w.object(source).unwrap().power, Some(2));
        assert!(w.game.timestamps().stickered(grave));
        let back = w
            .move_card(
                grave,
                ZoneKind::Battlefield,
                Some(P1),
                ZoneChangeCause::Other,
            )
            .unwrap();
        assert_eq!(w.object(source).unwrap().power, Some(4));
        w.move_card(back, ZoneKind::Hand, None, ZoneChangeCause::Other)
            .unwrap();
        assert_eq!(w.object(source).unwrap().power, Some(2));
        assert!(w.play.stickers.is_empty());
    }

    // REQ-LAYER-005, REQ-CORE-001. CR 123.3–5, 123.7–8.
    #[test]
    fn req_layer_005_sticker_prices_identity_and_zone_changes() {
        let (mut w, id) = sheet();
        w.play
            .chosen_sheets
            .insert(P2, w.play.chosen_sheets[&P1].clone());
        place(&mut w, P2, id, "ART");
        place(&mut w, P1, id, "ABILITY");
        assert!(w.play.stickers.is_empty());
        w.execute_one(GameEvent::AddCounters {
            target: CounterTarget::Player(P1),
            kind: "ticket".into(),
            amount: 7,
        })
        .unwrap();
        place(&mut w, P1, id, "ABILITY");
        place(&mut w, P1, id, "POWER_TOUGHNESS");
        assert_eq!(w.object(id).unwrap().power, Some(5));
        place(&mut w, P1, id, "POWER_TOUGHNESS");
        let current = w.object(id).unwrap();
        assert_eq!((current.power, current.toughness), (Some(1), Some(6)));
        assert!(
            current
                .characteristics
                .abilities
                .iter()
                .any(|a| matches!(a,AbilityAST::Keyword(k) if k.keyword=="FLYING"))
        );
        assert_eq!(w.game.player(P1).unwrap().counter("ticket"), 0);
        for _ in 0..4 {
            place(&mut w, P1, id, "ART");
        }
        assert_eq!(w.play.stickers.len(), 6);
        let grave = w
            .move_card(id, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
            .unwrap();
        assert!(!w.game.timestamps().stickered(id));
        assert!(w.game.timestamps().stickered(grave));
        assert_eq!(w.object(grave).unwrap().toughness, Some(6));
        // The new object gets the same ordered grants under new timestamps.
        w.game.stamp_object(grave, StampReason::EntersZone).unwrap();
        w.rebuild_statics().unwrap();
        for (&(_, slot), placement) in &w.play.stickers {
            for &id in &placement.effects {
                assert_eq!(
                    w.game.timestamps().sticker_timestamp(grave, slot),
                    w.game.effects().get(id).map(|e| e.timestamp)
                );
            }
        }
        let hand = w
            .move_card(grave, ZoneKind::Hand, None, ZoneChangeCause::Other)
            .unwrap();
        assert!(w.play.stickers.is_empty());
        assert!(!w.game.timestamps().stickered(hand));
        assert_eq!(w.object(hand).unwrap().toughness, Some(2));
    }

    /// REQ-EVENT-002, REQ-LAYER-005. Only initial placement fires.
    #[test]
    fn req_layer_005_sticker_art_triggers_once_and_reports_occupied_slots() {
        let (mut w, id) = sheet();
        let key = w.zones.object(id).unwrap().card;
        let face = &mut Arc::make_mut(&mut w.defs).get_mut(&key).unwrap().faces[0];
        face.abilities.push(serde_json::from_value(json!({
            "kind":"TRIGGERED","abilityId":"test.stickered",
            "trigger":{"mode":"EVENT","event":{"kind":"STICKER_PLACED","subject":{"ref":"SELF"}}},
            "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":1}}]
        })).unwrap());
        w.rebuild_statics().unwrap();
        place(&mut w, P1, id, "ART");
        assert_eq!(w.play.waiting.len(), 1);
        let markers = w.placed_stickers(P1);
        assert_eq!(markers.len(), 1);
        assert_eq!(markers[0].marker_index, 7);
        assert_eq!(markers[0].object, Some(crate::view::object_wire(id)));
        let next = w
            .move_card(id, ZoneKind::Exile, None, ZoneChangeCause::Other)
            .unwrap();
        assert_eq!(w.play.waiting.len(), 1);
        assert_eq!(
            w.placed_stickers(P1)[0].object,
            Some(crate::view::object_wire(next))
        );
    }

    /// REQ-LAYER-005. CR 123.5c. The owner chooses a single component
    /// for the complete set. A transition is neither a cost nor placement.
    #[test]
    fn req_layer_005_sticker_components_share_one_destination() {
        use crate::effects::EffectHost;
        let (mut w, id) = sheet();
        let other = w.zones.contents(ZoneId::Library(P1))[0];
        let other = w
            .move_card(other, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
            .unwrap();
        place(&mut w, P1, id, "ART");
        place(&mut w, P1, other, "ART");
        let a = w.zones.object(id).unwrap().card;
        let b = w.zones.object(other).unwrap().card;
        w.zones.fold_component(other).unwrap();
        w.permanents.get_mut(id).unwrap().components = vec![a, b];
        w.combine_stickers(id, other).unwrap();
        assert!(w.play.stickers.values().all(|p| p.object == id));
        let mut run = ChoiceSession::start(w, |w: &mut World, c: &mut ChoiceContext<'_>| {
            w.emit(
                c,
                EventBatch::from_events(vec![GameEvent::ZoneChange {
                    object: id,
                    request: MoveRequest::new(ZoneKind::Graveyard),
                    cause: ZoneChangeCause::Other,
                }]),
            )?;
            Ok::<_, Interrupt>(())
        })
        .unwrap();
        let req = run.pending().unwrap();
        let ChoicePayload::ChooseOptionOrValue {
            allowed: AllowedValues::Texts(options),
            ..
        } = &req.payload
        else {
            panic!("missing component selection")
        };
        assert_eq!(options.len(), 2);
        run.submit(
            req.request_id,
            ChoiceResponse::SubmitChoiceValue {
                value: ChoiceValue::Text(options[1].clone()),
            },
        )
        .unwrap();
        let Status::Done { state, .. } = run.status() else {
            panic!("more than one component choice")
        };
        let chosen = state.zones.object_of_card(b).unwrap();
        assert_eq!(state.play.stickers.len(), 2);
        assert!(state.play.stickers.values().all(|p| p.object == chosen));
    }

    // REQ-NET-003, REQ-CORE-006. CR 123.6b. The owner chooses the
    // sticker but the controller chooses its position.
    #[test]
    fn req_layer_005_sticker_name_position_and_replay() {
        let (mut w, object) = sheet();
        w.permanents.set_controller(object, P2, 1).unwrap();
        let run = |w: &mut World, c: &mut ChoiceContext<'_>| {
            let ctx = super::super::environment::context(P1, object);
            let i = serde_json::from_value(
                json!({"op":"PUT_STICKER","kind":"NAME","objects":{"ref":"SELF"}}),
            )
            .unwrap();
            w.instruction(c, &ctx, &i)
        };
        let mut session = ChoiceSession::start(w.clone(), run).unwrap();
        for chooser in [P1, P2] {
            let req = session.pending().expect("separate choices");
            assert_eq!(req.chooser, chooser);
            session.submit_default(req.request_id).unwrap();
        }
        let Status::Done { state, .. } = session.status() else {
            panic!("waiting after position")
        };
        let names = state.object(object).unwrap().characteristics.names;
        assert!(names.iter().any(|n| n.starts_with("Marked ")));
        let replayed = ChoiceSession::replay(w, run, session.answers()).unwrap();
        assert_eq!(replayed.state_hash(), session.state_hash());
    }
}
