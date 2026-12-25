// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Opt-in physical card actions, EXT-DIGITAL 1.0 (REQ-FMT-004).
use super::*;
use crate::choice::{
    AllowedValues, ChoiceOptions, ChoicePayload, ChoiceReason, ChoiceValue, PendingChoiceRequest,
    ValidatorContract, ValidatorRule,
};
use crate::effects::{EffectHost, PlayPermission};
use crate::format::{
    digital_1::Edit,
    digital_2::{Action, Destination},
};
use crate::interp::{self, EvalContext, InterpEnv};
use crate::native::NativeOutput;
use fineprint_dsl::effect::DurationAST;
use serde_json::Value;

#[derive(Default, Clone, Debug)]
pub(super) struct Digital {
    base: BTreeMap<CardId, CardDefinitionDSL>,
    edits: BTreeMap<CardId, Edit>,
    changed: BTreeMap<CardId, String>,
    specialized: std::collections::BTreeSet<CardId>,
    /// REQ-API-005. The pins of the definitions that this game had before a specialization or a
    /// restart replaced some of them, for the header of a replay. It is a note next to the state:
    /// never encoded or hashed.
    replaced: Arc<BTreeMap<String, String>>,
}

impl Digital {
    /// What a restarted game keeps: only the note of the replaced definitions.
    pub(super) fn restarted(&self) -> Digital {
        Digital {
            replaced: Arc::clone(&self.replaced),
            ..Digital::default()
        }
    }
    pub(super) fn encode(&self, out: &mut Vec<u8>) {
        if self.changed.is_empty() {
            return;
        }
        out.extend_from_slice(b"ext.digital@1");
        self.changed.encode_canonical(out);
        self.specialized.encode_canonical(out);
        for (card, edit) in &self.edits {
            card.encode_canonical(out);
            edit.intensity.map(i64::from).encode_canonical(out);
        }
    }
}
fn invalid() -> Interrupt {
    broken("invalid digital instruction")
}

fn pick(
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    label: &str,
    values: Vec<String>,
) -> Result<usize, Interrupt> {
    let default = ChoiceResponse::SubmitChoiceValue {
        value: ChoiceValue::Text(values.first().ok_or_else(invalid)?.clone()),
    };
    let answer = choices.ask(PendingChoiceRequest {
        request_id: choices.next_request_id(),
        chooser: ctx.controller,
        choice_type: default.choice_type(),
        reason: ChoiceReason {
            cr: "EXT-DIGITAL 1.0".into(),
            source: ctx.source,
        },
        min: 1,
        max: 1,
        hidden: true,
        reveal_to: vec![ctx.controller],
        default_on_timeout: default,
        options: ChoiceOptions::Validator(ValidatorContract {
            min: 1,
            max: 1,
            rule: ValidatorRule::Payload,
        }),
        payload: ChoicePayload::ChooseOptionOrValue {
            option_type: label.into(),
            allowed: AllowedValues::Texts(values.clone()),
        },
    })?;
    let ChoiceResponse::SubmitChoiceValue {
        value: ChoiceValue::Text(s),
    } = answer
    else {
        return Err(failure("expected a digital choice".into()));
    };
    values.iter().position(|v| v == &s).ok_or_else(invalid)
}

impl World {
    /// Notes the definitions of the game before some of them are replaced (REQ-API-005).
    pub(super) fn note_definitions(&mut self) {
        let mut pins = BTreeMap::new();
        self.add_pins(&mut pins);
        self.play.digital.replaced = Arc::new(pins);
    }
    /// The pins of the definitions that [`Self::note_definitions`] saw.
    pub(in crate::api) fn replaced_definitions(&self) -> &BTreeMap<String, String> {
        &self.play.digital.replaced
    }
    pub(super) fn digital_residency(&mut self, id: ObjectId) {
        if let Some(card) = self.zones.object(id).map(|o| o.card)
            && let Some(value) = self.play.digital.edits.get(&card).and_then(|e| e.intensity)
        {
            self.memories.get_mut_or_default(id).set_choice(
                "intensity",
                crate::memory::ChoiceValue::Number(i64::from(value)),
            );
        }
    }
    /// A sampled slot starts from its new definition, never the old
    /// specialization, intensity, or perpetual edits of that physical card.
    pub(in crate::api) fn prune_digital(&mut self, sampled: &std::collections::BTreeSet<CardId>) {
        let digital = &mut self.play.digital;
        let keep = |card: &CardId| self.defs.contains_key(card) && !sampled.contains(card);
        for card in digital.edits.keys().filter(|c| !keep(c)) {
            if let Some(id) = self.zones.object_of_card(*card) {
                self.memories.clear_transient_choice(id, "intensity");
            }
        }
        digital.base.retain(|card, _| keep(card));
        digital.edits.retain(|card, _| keep(card));
        digital.changed.retain(|card, _| keep(card));
        digital.specialized.retain(keep);
    }

    pub(in crate::api) fn printed_card(&self, card: CardId) -> Option<&CardDefinitionDSL> {
        self.play
            .digital
            .base
            .get(&card)
            .or_else(|| self.defs.get(&card))
    }

    fn digital_base(&self, card: CardId) -> Result<CardDefinitionDSL, Interrupt> {
        self.printed_card(card).cloned().ok_or_else(invalid)
    }
    fn digital_edit(
        &mut self,
        card: CardId,
        update: impl FnOnce(&mut Edit),
    ) -> Result<(), Interrupt> {
        let original = self.digital_base(card)?;
        let digital = &mut self.play.digital;
        let edit = digital.edits.entry(card).or_default();
        update(edit);
        let changed = edit.apply(original.clone()).ok_or_else(invalid)?;
        digital.base.insert(card, original);
        digital
            .changed
            .insert(card, changed.definition_hash.clone());
        if let Some(value) = edit.intensity
            && let Some(object) = self.zones.object_of_card(card)
        {
            self.memories.get_mut_or_default(object).set_choice(
                "intensity",
                crate::memory::ChoiceValue::Number(i64::from(value)),
            );
        }
        Arc::make_mut(&mut self.defs).insert(card, changed);
        self.rebuild_statics()
    }
    pub(super) fn digital_clear(
        &mut self,
        c: &mut ChoiceContext<'_>,
        id: ObjectId,
    ) -> Result<(), Interrupt> {
        if !self
            .format
            .leader
            .as_ref()
            .is_some_and(|f| f.remove_perpetual_on_command_zone)
        {
            return Ok(());
        }
        let o = self.zones.object(id).ok_or_else(invalid)?;
        let card = o.card;
        if self.play.digital.edits.contains_key(&card)
            && replacement::ask(
                c,
                o.owner,
                id,
                ChoicePayload::ChooseOptionalTrigger {
                    description: "Remove perpetual changes?".into(),
                },
                ChoiceResponse::No,
            )? == ChoiceResponse::Yes
        {
            let original = self.digital_base(card)?;
            self.play.digital.edits.remove(&card);
            self.play
                .digital
                .changed
                .insert(card, original.definition_hash.clone());
            Arc::make_mut(&mut self.defs).insert(card, original);
        }
        Ok(())
    }
    fn digital_move(
        &mut self,
        out: &mut NativeOutput,
        c: &mut ChoiceContext<'_>,
        object: ObjectId,
        to: ZoneKind,
    ) -> Result<ObjectId, Interrupt> {
        self.digital_request(out, c, object, MoveRequest::new(to))
    }
    fn digital_request(
        &mut self,
        out: &mut NativeOutput,
        c: &mut ChoiceContext<'_>,
        object: ObjectId,
        request: MoveRequest,
    ) -> Result<ObjectId, Interrupt> {
        let card = self.zones.object(object).ok_or_else(invalid)?.card;
        out.bus.push(self.emit(
            c,
            EventBatch::from_events(vec![GameEvent::ZoneChange {
                object,
                request,
                cause: ZoneChangeCause::Other,
            }]),
        )?);
        self.zones.object_of_card(card).ok_or_else(invalid)
    }
    fn conjure(
        &mut self,
        out: &mut NativeOutput,
        c: &mut ChoiceContext<'_>,
        p: PlayerId,
        def: CardDefinitionDSL,
        destination: Destination,
    ) -> Result<CardId, Interrupt> {
        let card = self.game.issue_card_id().map_err(|_| invalid())?;
        self.play
            .digital
            .changed
            .insert(card, def.definition_hash.clone());
        Arc::make_mut(&mut self.defs).insert(card, def);
        let to = match destination {
            Destination::Hand | Destination::Battlefield => ZoneKind::Hand,
            Destination::Library => ZoneKind::Library,
            Destination::Graveyard => ZoneKind::Graveyard,
            Destination::Exile => ZoneKind::Exile,
        };
        let id = self
            .zones
            .create_object(&mut self.ids, card, p, MoveRequest::new(to))
            .map_err(|_| invalid())?;
        if to == ZoneKind::Library {
            self.play
                .knowledge
                .on_library_changed(&self.zones, p)
                .map_err(|_| invalid())?;
        }
        if matches!(destination, Destination::Battlefield) {
            self.digital_move(out, c, id, ZoneKind::Battlefield)?;
        }
        Ok(card)
    }
    pub(super) fn digital_action(
        &mut self,
        out: &mut NativeOutput,
        c: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        params: &BTreeMap<String, Value>,
    ) -> Result<(), Interrupt> {
        if !self.format.digital_extensions.enabled {
            return Err(invalid());
        }
        let action: Action =
            serde_json::from_value(Value::Object(params.clone().into_iter().collect()))
                .map_err(|_| invalid())?;
        let p = ctx.controller;
        let selected = |w: &World, s: &ObjectSelectorAST| -> Result<Vec<CardId>, Interrupt> {
            Ok(interp::select_objects(w, ctx, s)
                .map_err(|_| invalid())?
                .items
                .into_iter()
                .filter_map(|id| w.zones.object(id).map(|o| o.card))
                .collect())
        };
        match action {
            Action::Conjure { definition, zone } => {
                let def = self.catalog.get(&definition).cloned().ok_or_else(invalid)?;
                self.reserve_objects(1)?;
                self.conjure(out, c, p, def, zone.unwrap_or_default())?;
            }
            Action::Duplicate { objects, zone } => {
                let cards = selected(self, &objects)?;
                self.reserve_objects(cards.len())?;
                for card in cards {
                    self.conjure(
                        out,
                        c,
                        p,
                        self.digital_base(card)?,
                        zone.unwrap_or_default(),
                    )?;
                }
            }
            Action::Seek { objects } => {
                let library = self.library(p);
                let mut candidates = library.clone();
                if let Some(filter) = objects {
                    let matched = interp::select_objects(self, ctx, &filter)
                        .map_err(|_| invalid())?
                        .items;
                    candidates.retain(|id| matched.contains(id));
                }
                if !candidates.is_empty() {
                    let old = candidates[self.random_below(candidates.len() as u64) as usize];
                    let index = library
                        .iter()
                        .position(|&id| id == old)
                        .ok_or_else(invalid)?;
                    let before = self.play.knowledge.clone();
                    let zones = self.zones.clone();
                    self.digital_move(out, c, old, ZoneKind::Hand)?;
                    for viewer in self.zones.players() {
                        for (i, id) in before.position_known(&zones, viewer, p) {
                            if i < index && self.library(p).get(i) == Some(&id) {
                                self.play
                                    .knowledge
                                    .set_position_known(&self.zones, viewer, p, i, id)
                                    .map_err(|_| invalid())?;
                            }
                        }
                    }
                }
            }
            Action::Draft {
                spellbook,
                mut pool,
            } => {
                if spellbook.is_empty() || pool.iter().any(|k| !self.catalog.contains_key(k)) {
                    return Err(invalid());
                }
                // Before the random generator moves: it is never rewound.
                self.reserve_objects(1)?;
                pool.sort();
                pool.dedup();
                self.game.prng_mut().shuffle(&mut pool);
                pool.truncate(3);
                let chosen = pick(c, ctx, &spellbook, pool.clone())?;
                self.conjure(
                    out,
                    c,
                    p,
                    self.catalog[&pool[chosen]].clone(),
                    Destination::Hand,
                )?;
            }
            Action::Specialize { objects, variants } => {
                self.note_definitions();
                for card in selected(self, &objects)? {
                    if self.play.digital.specialized.contains(&card) {
                        continue;
                    }
                    let i = pick(c, ctx, "Specialize", variants.keys().cloned().collect())?;
                    let def = variants
                        .values()
                        .nth(i)
                        .and_then(|k| self.catalog.get(k))
                        .ok_or_else(invalid)?
                        .clone();
                    self.play.digital.base.insert(card, def);
                    self.play.digital.specialized.insert(card);
                    self.digital_edit(card, |_| {})?;
                }
            }
            Action::DoubleTeam => {
                let Some(card) = ctx
                    .source
                    .and_then(|id| self.zones.object(id))
                    .map(|o| o.card)
                else {
                    return Ok(());
                };
                if !self.events.markers().is_token(card)
                    && !self
                        .play
                        .digital
                        .edits
                        .get(&card)
                        .is_some_and(|e| e.team_spent)
                {
                    self.reserve_objects(1)?;
                    let other =
                        self.conjure(out, c, p, self.digital_base(card)?, Destination::Hand)?;
                    for id in [card, other] {
                        self.digital_edit(id, |e| e.team_spent = true)?;
                    }
                }
            }
            Action::Perpetual {
                objects,
                power,
                toughness,
            } => {
                for card in selected(self, &objects)? {
                    self.digital_edit(card, |e| {
                        e.power = e.power.saturating_add(power);
                        e.toughness = e.toughness.saturating_add(toughness);
                    })?;
                }
            }
            Action::Incorporate {
                objects,
                mana,
                power,
                toughness,
            } => {
                for card in selected(self, &objects)? {
                    self.digital_edit(card, |e| {
                        e.power = e.power.saturating_add(power);
                        e.toughness = e.toughness.saturating_add(toughness);
                        e.mana.push(mana.clone());
                    })?;
                }
            }
            Action::Intensity {
                objects,
                initial,
                delta,
            } => {
                for card in selected(self, &objects)? {
                    self.digital_edit(card, |e| {
                        e.intensity = Some(e.intensity.unwrap_or(initial).saturating_add(delta))
                    })?;
                }
            }
            Action::Heist { player } => {
                for victim in interp::resolve_players(self, ctx, &player)
                    .map_err(|_| invalid())?
                    .items
                {
                    if !self.opponents(p, victim) {
                        continue;
                    }
                    let mut cards = self.library(victim);
                    cards.retain(|id| {
                        self.object(*id)
                            .is_some_and(|o| !o.characteristics.card_types.contains("Land"))
                    });
                    if cards.is_empty() {
                        continue;
                    }
                    self.game.prng_mut().shuffle(&mut cards);
                    cards.truncate(3);
                    let labels = cards
                        .iter()
                        .enumerate()
                        .map(|(i, id)| {
                            let card = self.zones.object(*id).ok_or_else(invalid)?.card;
                            Ok(format!(
                                "{} {}",
                                i + 1,
                                self.defs.get(&card).ok_or_else(invalid)?.card_def_id
                            ))
                        })
                        .collect::<Result<_, Interrupt>>()?;
                    let i = pick(c, ctx, "Heist", labels)?;
                    // The choice is private, so the card stays face down. CR 406.3: its
                    // chooser may keep looking at it.
                    let request = MoveRequest {
                        face_down: true,
                        ..MoveRequest::new(ZoneKind::Exile)
                    };
                    let object = self.digital_request(out, c, cards[i], request)?;
                    if let Some(exiled) = self
                        .zones
                        .object(object)
                        .copied()
                        .filter(|o| o.zone == ZoneId::Exile)
                    {
                        if exiled.face_down {
                            self.play
                                .knowledge
                                .grant_look(&self.zones, object, p)
                                .map_err(|_| invalid())?;
                        }
                        self.grant_play_permission(
                            PlayPermission {
                                object,
                                who: p,
                                also_as: None,
                                source: ctx.source,
                                granted_by: p,
                            },
                            &DurationAST::Permanent,
                        )?;
                    }
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::host_tests::{left_out, with_choices, world};
    use super::*;
    use crate::api::test_support::{P1, P2};
    use fineprint_dsl::expr::ValueExpressionAST;
    use serde_json::json;

    fn act(
        w: &mut World,
        c: &mut ChoiceContext<'_>,
        source: ObjectId,
        p: PlayerId,
        params: Value,
    ) -> Result<(), Interrupt> {
        let ctx = super::super::environment::context(p, source);
        let instruction = serde_json::from_value(
            json!({"op":"NATIVE_EFFECT","id":"native.digital","version":1,"params":params}),
        )
        .unwrap();
        w.instruction(c, &ctx, &instruction)
    }

    /// REQ-FMT-004, digital extension (docs/EXT-DIGITAL.md).
    #[test]
    fn req_api_004_digital_assignments() {
        let (mut w, known_id) = world(1, 0);
        let id = w.library(P2)[0];
        let hidden = w.zones.object(id).unwrap().card;
        let known = w.zones.object(known_id).unwrap().card;
        for card in [hidden, known] {
            w.digital_edit(card, |edit| edit.intensity = Some(3))
                .unwrap();
            w.play.digital.specialized.insert(card);
        }
        let mut replacement = w.defs[&hidden].clone();
        replacement.card_def_id = "test.replacement".into();
        Arc::make_mut(&mut w.defs).insert(hidden, replacement.clone());
        w.prune_digital(&std::collections::BTreeSet::from([hidden]));
        assert_eq!(w.digital_base(hidden).unwrap(), replacement);
        assert!(w.memories.get(id).is_none());
        assert!(
            w.memories
                .get(known_id)
                .unwrap()
                .choice("intensity")
                .is_some()
        );
        let digital = &w.play.digital;
        for card in [hidden, known] {
            assert_eq!(digital.changed.contains_key(&card), card == known);
            assert_eq!(digital.edits.contains_key(&card), card == known);
            assert_eq!(digital.specialized.contains(&card), card == known);
        }
    }

    #[test]
    fn req_fmt_004_seek_keeps_order_and_gate() {
        let (mut w, source) = world(6, 0);
        with_choices(w.clone(), move |w, c| {
            assert!(left_out(w, |w| act(
                w,
                c,
                source,
                P1,
                json!({"kind":"SEEK"})
            )))
        });
        w.format = Arc::new(crate::format::digital_1::preset());
        with_choices(w, move |w, c| {
            let mut original = w.library(P1);
            for (i, &o) in original.iter().enumerate() {
                w.play
                    .knowledge
                    .set_position_known(&w.zones, P2, P1, i, o)
                    .unwrap();
            }
            act(w, c, source, P1, json!({"kind":"SEEK"})).unwrap();
            let hand = w.zones.contents(ZoneId::Hand(P1));
            assert_eq!(hand.len(), 1);
            let card = w.zones.object(hand[0]).unwrap().card;
            let index = original
                .iter()
                .position(|o| w.zones.object(*o).is_none())
                .unwrap();
            original.remove(index);
            assert_eq!(w.library(P1), original);
            assert_eq!(
                w.play.knowledge.position_known(&w.zones, P2, P1).len(),
                index
            );
            assert!(!w.events.markers().is_token(card));
        });
    }

    /// REQ-FMT-004, digital extension (docs/EXT-DIGITAL.md).
    #[test]
    fn req_fmt_004_physical_changes_and_new_cards() {
        let (mut w, id) = world(3, 0);
        w.format = Arc::new(crate::format::digital_1::preset());
        let original = w.zones.object(id).unwrap().card;
        let mut d = w.defs[&original].clone();
        d.faces[0].power = Some(ValueExpressionAST::Literal(2));
        d.faces[0].toughness = Some(ValueExpressionAST::Literal(3));
        Arc::make_mut(&mut w.defs).insert(original, d.clone());
        Arc::make_mut(&mut w.catalog).insert("candidate".into(), d);
        with_choices(w, move |w, c| {
            let s = json!({"ref":"SELF"});
            act(
                w,
                c,
                id,
                P1,
                json!({"kind":"PERPETUAL","objects":s,"power":2,"toughness":1}),
            )
            .unwrap();
            act(
                w,
                c,
                id,
                P1,
                json!({"kind":"INCORPORATE","objects":s,"mana":"{U}"}),
            )
            .unwrap();
            act(
                w,
                c,
                id,
                P1,
                json!({"kind":"INTENSITY","objects":s,"initial":2,"delta":1}),
            )
            .unwrap();
            assert_eq!(w.play.digital.edits[&original].intensity, Some(3));
            act(w, c, id, P1, json!({"kind":"DUPLICATE","objects":s})).unwrap();
            act(
                w,
                c,
                id,
                P1,
                json!({"kind":"CONJURE","definition":"candidate"}),
            )
            .unwrap();
            for obj in w.zones.contents(ZoneId::Hand(P1)) {
                let card = w.zones.object(obj).unwrap().card;
                assert_ne!(card, original);
                assert!(!w.events.markers().is_token(card));
                assert_eq!(
                    w.defs[&card].faces[0].power,
                    Some(ValueExpressionAST::Literal(2))
                );
            }
            assert_eq!(w.zones.contents(ZoneId::Hand(P1)).len(), 2);
            let new = w
                .digital_move(&mut NativeOutput::default(), c, id, ZoneKind::Graveyard)
                .unwrap();
            assert_eq!(w.zones.object(new).unwrap().card, original);
            assert_eq!(
                w.defs[&original].faces[0].power,
                Some(ValueExpressionAST::Literal(4))
            );
            assert!(w.memories.get(new).unwrap().choice("intensity").is_some());
        });
    }

    /// REQ-FMT-004, digital extension (docs/EXT-DIGITAL.md).
    #[test]
    fn req_fmt_004_private_spellbook_and_irreversible_variant() {
        use crate::choice::{ChoiceSession, Status};
        let (mut w, id) = world(2, 0);
        w.format = Arc::new(crate::format::digital_1::preset());
        let source = w.zones.object(id).unwrap().card;
        for key in ["one", "two", "three", "four"] {
            let mut def = w.defs[&source].clone();
            def.card_def_id = key.into();
            Arc::make_mut(&mut w.catalog).insert(key.into(), def.seal().unwrap());
        }
        let mut session=ChoiceSession::start(w,move |w,c|{
act(w,c,id,P2,json!({"kind":"DRAFT","spellbook":"survey","pool":["one","two","three","four"]}))?;
let switch=json!({"kind":"SPECIALIZE","objects":{"ref":"SELF"},"variants":{"U":"one","W":"two"}});
act(w,c,id,P1,switch.clone())?;
act(w,c,id,P1,switch)?;
Ok::<(),Interrupt>(())
}).unwrap();
        let req = session.pending().unwrap().clone();
        assert_eq!(req.chooser, P2);
        assert!(req.hidden);
        assert_eq!(req.reveal_to, [P2]);
        assert!(
            matches!(req.payload,ChoicePayload::ChooseOptionOrValue {allowed:AllowedValues::Texts(ref v),..} if v.len()==3)
        );
        assert!(
            session
                .submit(
                    req.request_id,
                    ChoiceResponse::SubmitChoiceValue {
                        value: ChoiceValue::Text("unavailable".into())
                    }
                )
                .is_err()
        );
        assert_eq!(session.pending().unwrap(), &req);
        session.submit_default(req.request_id).unwrap();
        let next = session.pending().unwrap();
        assert_eq!(next.chooser, P1);
        session
            .submit(
                next.request_id,
                ChoiceResponse::SubmitChoiceValue {
                    value: ChoiceValue::Text("W".into()),
                },
            )
            .unwrap();
        let Status::Done { state, .. } = session.status() else {
            panic!("specialization prompted twice")
        };
        assert_eq!(state.defs[&source].card_def_id, "two");
        assert_eq!(state.zones.contents(ZoneId::Hand(P2)).len(), 1);
    }

    /// REQ-FMT-004, digital extension (docs/EXT-DIGITAL.md).
    #[test]
    fn req_fmt_004_double_team_once_and_malformed_actions() {
        let (mut w, id) = world(2, 0);
        w.format = Arc::new(crate::format::digital_1::preset());
        with_choices(w, move |w, c| {
            for args in [
                json!({"kind":"UNKNOWN"}),
                json!({"kind":"DRAFT","spellbook":"empty","pool":[]}),
                json!({"kind":"SEEK","unexpected":true}),
                json!({"kind":"CONJURE","definition":"missing"}),
            ] {
                assert!(left_out(w, |w| act(w, c, id, P1, args)));
            }
            for _ in 0..2 {
                act(w, c, id, P1, json!({"kind":"DOUBLE_TEAM"})).unwrap();
            }
            assert_eq!(w.zones.contents(ZoneId::Hand(P1)).len(), 1);
            assert_eq!(w.play.digital.edits.len(), 2);
            assert!(w.play.digital.edits.values().all(|e| e.team_spent));
        });
    }

    /// REQ-FMT-004, digital extension (docs/EXT-DIGITAL.md).
    #[test]
    fn req_fmt_004_heist_private_nonland_offer() {
        use crate::choice::{ChoiceSession, Status};
        let (mut w, id) = world(4, 0);
        w.format = Arc::new(crate::format::digital_1::preset());
        let library = w.library(P2);
        let top = w.zones.object(library[0]).unwrap().card;
        for obj in library {
            let card = w.zones.object(obj).unwrap().card;
            let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
            face.card_types = if card == top {
                vec!["Land".into()]
            } else {
                vec!["Instant".into()]
            };
        }
        let mut session = ChoiceSession::start(w, move |w, c| {
            act(
                w,
                c,
                id,
                P1,
                json!({"kind":"HEIST","player":{"ref":"EACH_OPPONENT"}}),
            )
        })
        .unwrap();
        let req = session.pending().unwrap();
        assert!(req.hidden);
        assert_eq!(req.chooser, P1);
        assert!(
            matches!(req.payload,ChoicePayload::ChooseOptionOrValue{allowed:AllowedValues::Texts(ref values),..} if values.len()==3)
        );
        session.submit_default(req.request_id).unwrap();
        let Status::Done { state, .. } = session.status() else {
            panic!("unfinished")
        };
        let exile = state.zones.contents(ZoneId::Exile);
        assert_eq!(exile.len(), 1);
        let stolen = state.zones.object(exile[0]).unwrap();
        assert_eq!(stolen.owner, P2);
        assert_ne!(stolen.card, top);
        assert_eq!(state.play.hooks.grants[0].0.object, exile[0]);
        assert_eq!(state.play.hooks.grants[0].0.who, P1);
    }

    // REQ-FMT-004. EXT-DIGITAL 1.0. A stale static must expire on return from the stack.
    #[test]
    fn req_fmt_004_clear_stack_leader_statics() {
        use crate::choice::{ChoiceSession, Status};
        use crate::layers::{Affected, ContinuousEffect, EffectOrigin, LayerModification};
        use fineprint_dsl::ability::Layer;
        let (mut w, id) = world(0, 0);
        let mut format = crate::format::leader();
        format
            .leader
            .as_mut()
            .unwrap()
            .remove_perpetual_on_command_zone = true;
        w.format = Arc::new(format);
        let card = w.zones.object(id).unwrap().card;
        w.play.command.leaders.insert(card, P1);
        let spell = w
            .move_card(id, ZoneKind::Stack, Some(P1), ZoneChangeCause::Other)
            .unwrap();
        w.digital_edit(card, |edit| edit.power = 1).unwrap();
        let timestamp = w.game.stamp_resolved_effect().unwrap();
        let stale = w
            .game
            .register_effect(
                ContinuousEffect {
                    source: None,
                    controller: P1,
                    origin: EffectOrigin::Static { granted_at: None },
                    timestamp,
                    layer: Layer::L6,
                    is_cda: false,
                    affected: Affected::Objects([spell].into_iter().collect()),
                    modification: LayerModification::RemoveAllAbilities,
                },
                None,
            )
            .unwrap();
        let session = ChoiceSession::replay(
            w,
            |w: &mut World, c: &mut ChoiceContext<'_>| {
                w.digital_clear(c, spell)?;
                w.move_card(spell, ZoneKind::Command, None, ZoneChangeCause::Other)?;
                Ok::<_, Interrupt>(())
            },
            &[ChoiceResponse::Yes],
        )
        .unwrap();
        let Status::Done { state, .. } = session.status() else {
            panic!("unexpected choice")
        };
        assert!(!state.play.digital.edits.contains_key(&card));
        assert!(state.game.effects().get(stale).is_none());
    }
}
