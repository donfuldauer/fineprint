// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Optional pregame command layouts and public ante (REQ-OBJ-002, REQ-ZONE-001).
use super::*;
use crate::choice::{
    ChoiceOptions, ChoicePayload, ChoiceReason, ChoiceType, MAX_CARD_NAME_BYTES,
    PendingChoiceRequest, ValidatorContract, ValidatorRule,
};
use crate::layers::StampReason;
use crate::memory::ChoiceValue;
use crate::zones::OutsidePool;
use fineprint_dsl::card::LayoutBehavior;

fn err(e: impl std::fmt::Debug) -> Interrupt {
    failure(format!("optional setup: {e:?}"))
}

impl World {
    // CR 902.4, 902.5. Exactly one vanguard per player was checked at registration.
    pub(super) fn vanguard_modifiers(&self, p: PlayerId) -> (i32, i64) {
        if self.format.format_id != "vanguard" {
            return (0, 0);
        }
        self.zones
            .contents(ZoneId::Command)
            .into_iter()
            .find_map(|id| {
                let o = self.zones.object(id)?;
                let d = self.defs.get(&o.card)?;
                let f = d.faces.first()?;
                (o.owner == p && d.layout == LayoutBehavior::Vanguard).then_some((
                    i32::try_from(f.hand_modifier.unwrap_or_default()).unwrap_or_default(),
                    f.life_modifier.unwrap_or_default(),
                ))
            })
            .unwrap_or_default()
    }

    pub(super) fn setup_variants(&mut self, c: &mut ChoiceContext<'_>) -> Result<(), Interrupt> {
        if matches!(self.format.format_id.as_str(), "vanguard" | "conspiracy") {
            // CR 902.3, 905.4. Sideboard command layouts are selected at submission.
            for p in self.game.turn_order().to_vec() {
                for card in self.zones.outside_cards(p, OutsidePool::Sideboard) {
                    let Some(d) = self
                        .defs
                        .get(&card)
                        .filter(|d| crate::format::vanguard_conspiracy::supplementary(d))
                    else {
                        continue;
                    };
                    let face = d
                        .faces
                        .first()
                        .ok_or_else(|| failure("missing command face".into()))?;
                    let names = if d.layout != LayoutBehavior::Conspiracy {
                        0
                    } else if play::keyword(face, "DOUBLE_AGENDA") {
                        2
                    } else {
                        usize::from(play::keyword(face, "HIDDEN_AGENDA"))
                    };
                    let id = self
                        .zones
                        .enter_from_outside(
                            &mut self.ids,
                            p,
                            card,
                            OutsidePool::Sideboard,
                            MoveRequest {
                                face_down: names != 0,
                                ..MoveRequest::new(ZoneKind::Command)
                            },
                        )
                        .map_err(err)?;
                    self.game
                        .stamp_object(id, StampReason::GameStart)
                        .map_err(err)?;
                    if names != 0 {
                        self.play
                            .knowledge
                            .add_known(&self.zones, id, p)
                            .map_err(err)?;
                        self.choose_agenda(c, id, p, names)?;
                    }
                }
            }
        }
        if self.format.ante {
            // CR 407.2, 407.4. The owner contributes exactly one card after
            // choosing the starting player. No RNG draws in disabled formats.
            for p in self.game.turn_order().to_vec() {
                let library = self.zones.contents(ZoneId::Library(p));
                let index = self
                    .game
                    .prng_mut()
                    .next_bounded(library.len() as u64)
                    .and_then(|i| usize::try_from(i).ok())
                    .ok_or_else(|| failure("empty ante deck".into()))?;
                let old = library[index];
                let o = self
                    .zones
                    .object(old)
                    .copied()
                    .ok_or_else(|| failure("missing ante object".into()))?;
                if o.owner != p {
                    return Err(failure("only an owner may ante".into()));
                }
                let new = self.ids.issue().map_err(err)?;
                self.zones.fold_component(old).map_err(err)?;
                self.game.forget_object_stamps(old);
                self.game
                    .stamp_object(new, StampReason::EntersZone)
                    .map_err(err)?;
                self.play.ante.insert(new, o.card, p);
            }
        }
        Ok(())
    }

    // CR 702.106a-d. Keep the choice with the command object, never in a public log.
    fn choose_agenda(
        &mut self,
        c: &mut ChoiceContext<'_>,
        id: ObjectId,
        p: PlayerId,
        count: usize,
    ) -> Result<(), Interrupt> {
        let mut legal: std::collections::BTreeSet<_> = self
            .catalog
            .values()
            .filter(|d| !matches!(d.layout, LayoutBehavior::Token | LayoutBehavior::DfcToken))
            .flat_map(|d| d.faces.iter())
            .map(|face| face.name.clone())
            .filter(|n| {
                !n.trim().is_empty()
                    && n.len() <= MAX_CARD_NAME_BYTES as usize
                    && !n.chars().any(char::is_control)
            })
            .collect();
        for i in 0..count {
            let default = legal
                .first()
                .cloned()
                .ok_or_else(|| failure("not enough distinct card names".into()))?;
            let request = PendingChoiceRequest {
                request_id: c.next_request_id(),
                chooser: p,
                choice_type: ChoiceType::ChooseCardName,
                reason: ChoiceReason {
                    cr: "702.106a".into(),
                    source: Some(id),
                },
                min: 1,
                max: 1,
                hidden: true,
                reveal_to: vec![p],
                default_on_timeout: ChoiceResponse::SubmitCardName { name: default },
                options: ChoiceOptions::Validator(ValidatorContract {
                    min: 1,
                    max: 1,
                    rule: ValidatorRule::CardName {
                        max_bytes: MAX_CARD_NAME_BYTES,
                    },
                }),
                payload: ChoicePayload::ChooseCardName,
            };
            let ChoiceResponse::SubmitCardName { name } = c.ask(request)? else {
                return Err(failure("expected card name".into()));
            };
            if !legal.remove(&name) {
                return Err(failure("expected a distinct registered name".into()));
            }
            self.memories.get_mut_or_default(id).set_choice(
                if i == 0 { "chosenName" } else { "chosenName2" },
                ChoiceValue::CardName(name),
            );
        }
        Ok(())
    }

    pub(super) fn agenda(&self, id: ObjectId, p: PlayerId) -> bool {
        self.zones.object(id).is_some_and(|o| {
            o.zone == ZoneId::Command
                && o.owner == p
                && o.face_down
                && self
                    .defs
                    .get(&o.card)
                    .is_some_and(|d| d.layout == LayoutBehavior::Conspiracy)
        })
    }

    // CR 116.2j, 613.7j. No new zone object and no spell on the stack.
    pub(super) fn turn_agenda(&mut self, id: ObjectId, p: PlayerId) -> Result<(), Interrupt> {
        if !self.agenda(id, p) {
            return Err(failure("no hidden agenda".into()));
        }
        self.zones.reveal_command(id);
        self.game
            .stamp_object(id, StampReason::SpecialCardTurnedFaceUp)
            .map_err(err)?;
        self.play
            .knowledge
            .reveal_to_all(&self.zones, id)
            .map_err(err)
    }

    pub(in crate::api) fn ante_view(&self) -> Vec<crate::view::AnteCardView> {
        let winner = self
            .game_over
            .as_ref()
            .and_then(|g| match g.winners.as_slice() {
                [p] => Some(*p),
                _ => None,
            });
        self.play.ante.view(&self.defs, winner)
    }
}
